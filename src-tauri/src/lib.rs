// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

use atomicwrites::{AllowOverwrite, AtomicFile};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
use sysinfo::{
    CpuRefreshKind, Disks, MemoryRefreshKind, Networks, ProcessRefreshKind, ProcessesToUpdate,
    System, UpdateKind,
};
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_updater::UpdaterExt;
use tungstenite::Message;

#[cfg(target_os = "macos")]
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeHTML, NSPasteboardTypeString};
#[cfg(target_os = "macos")]
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};
#[cfg(target_os = "macos")]
use objc2_user_notifications::{
    UNNotificationDefaultActionIdentifier, UNNotificationResponse, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};

const MAX_FILE_BYTES: u64 = 500_000;
const MAX_IMAGE_BYTES: u64 = 10_000_000;
const DIRECTORY_PAGE_SIZE: usize = 250;
const MAX_GIT_CHANGES: usize = 500;
const MAX_GIT_DIFF_BYTES: u64 = 1_000_000;
const MAX_SSH_OUTPUT_BYTES: u64 = 2_000_000;
const SSH_COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
const SSH_GIT_BASE: &str = "if git -C \"$repository\" rev-parse --verify HEAD >/dev/null 2>&1; then base=HEAD; else base=$(git hash-object -t tree /dev/null) || exit; fi;";
const MISSING_DIRECTORY: &str = "The selected folder no longer exists";
const CODEX_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
// Requests stay bounded so an app server that never answers surfaces an error instead of a stuck tab.
const CODEX_REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const CODEX_NOTIFICATION_ARGS: [&str; 7] = [
    // Per-launch overrides require embedded mode; select it explicitly instead of warning on fallback.
    "--no-daemon",
    "-c",
    r#"tui.notification_method="osc9""#,
    "-c",
    r#"tui.notification_condition="always""#,
    "-c",
    r#"tui.terminal_title=["session-id","thread","status","fast-mode"]"#,
];
const AGENTS: [&str; 5] = ["claude", "codex", "gemini", "kimi", "qwen"];
const SUPPORTED_KEYS: [&str; 8] = [
    "claude",
    "codex",
    "deepseek",
    "zai",
    "mimo",
    "openrouter",
    "gemini",
    "kimi",
];

#[derive(Default)]
struct PendingNotification(Mutex<Option<String>>);

// The one harness installer that may run at a time, held here so a cancel can reach it. A cancel
// that lands before the installer registers is kept, so registration can honor it.
#[derive(Default)]
enum InstallSlot {
    #[default]
    Idle,
    Cancelled,
    Running(std::process::Child),
}

// The second lock is held for a whole install or GitHub setup, so only one runs at a time.
#[derive(Default)]
struct Installer(Mutex<InstallSlot>, Mutex<()>);

impl Installer {
    // A turn starts from an idle slot, so a cancel that landed after the last turn cannot stop this one.
    fn turn(&self) -> Result<std::sync::MutexGuard<'_, ()>, String> {
        let turn = self
            .1
            .try_lock()
            .map_err(|_| "Wait for the install that is running to finish".to_owned())?;
        *self.0.lock().map_err(|error| error.to_string())? = InstallSlot::Idle;
        Ok(turn)
    }
}

// Installers run pipelines and CLI wrappers can start a server as a child. Stop the whole group.
fn spawn_group(command: &mut Command) -> std::io::Result<std::process::Child> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command.spawn()
}

fn stop_group(mut child: std::process::Child) {
    #[cfg(unix)]
    let _ = Command::new("kill")
        .args(["-KILL", "--", &format!("-{}", child.id())])
        .status();
    #[cfg(windows)]
    let _ = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &child.id().to_string()])
        .status();
    let _ = child.kill();
    // A child running as root through pkexec ignores Lite's kill, so its end is awaited off this thread.
    thread::spawn(move || {
        let _ = child.wait();
    });
}

#[cfg(target_os = "macos")]
objc2::define_class!(
    #[unsafe(super(NSObject))]
    #[ivars = AppHandle]
    struct NotificationDelegate;

    unsafe impl NSObjectProtocol for NotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        #[allow(non_snake_case)]
        fn userNotificationCenter_didReceiveNotificationResponse_withCompletionHandler(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion_handler: &block2::DynBlock<dyn Fn()>,
        ) {
            use objc2::DefinedClass;

            let action = response.actionIdentifier();
            // SAFETY: UserNotifications provides this immutable framework identifier.
            if &*action == unsafe { UNNotificationDefaultActionIdentifier } {
                let session_id = response.notification().request().identifier().to_string();
                *self
                    .ivars()
                    .state::<PendingNotification>()
                    .0
                    .lock()
                    .unwrap() = Some(session_id);
                let _ = self.ivars().emit("notification-clicked", ());
            }
            completion_handler.call(());
        }
    }
);

#[cfg(target_os = "macos")]
impl NotificationDelegate {
    fn new(app: AppHandle) -> objc2::rc::Retained<Self> {
        use objc2::AnyThread;

        let this = Self::alloc().set_ivars(app);
        unsafe { objc2::msg_send![super(this), init] }
    }
}

#[cfg(target_os = "macos")]
static NOTIFICATION_DELEGATE: std::sync::OnceLock<objc2::rc::Retained<NotificationDelegate>> =
    std::sync::OnceLock::new();

#[cfg(target_os = "macos")]
fn install_notification_delegate(app: &AppHandle) {
    use objc2::runtime::ProtocolObject;

    if !notifications_supported() {
        return;
    }

    let delegate = NOTIFICATION_DELEGATE.get_or_init(|| NotificationDelegate::new(app.clone()));
    UNUserNotificationCenter::currentNotificationCenter()
        .setDelegate(Some(ProtocolObject::from_ref(&**delegate)));
}

#[tauri::command]
fn notifications_supported() -> bool {
    macos_app_bundle()
}

fn macos_app_bundle() -> bool {
    cfg!(target_os = "macos")
        && std::env::current_exe().is_ok_and(|executable| {
            executable
                .ancestors()
                .any(|path| path.extension().is_some_and(|extension| extension == "app"))
        })
}

#[tauri::command]
fn notification_session(pending: State<'_, PendingNotification>) -> Option<String> {
    pending.0.lock().unwrap().take()
}

#[cfg(target_os = "macos")]
#[tauri::command]
async fn request_notification_permission() -> Result<bool, String> {
    use objc2_user_notifications::{UNAuthorizationOptions, UNUserNotificationCenter};

    let (sender, receiver) = std::sync::mpsc::channel();
    UNUserNotificationCenter::currentNotificationCenter()
        .requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
            &block2::RcBlock::new(move |granted: objc2::runtime::Bool, _| {
                let _ = sender.send(granted.as_bool());
            }),
        );
    tauri::async_runtime::spawn_blocking(move || receiver.recv())
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

#[cfg(not(target_os = "macos"))]
#[tauri::command]
fn request_notification_permission() -> bool {
    false
}

#[cfg(target_os = "macos")]
#[tauri::command]
fn send_notification(session_name: String, session_id: String) {
    use objc2_foundation::NSString;
    use objc2_user_notifications::{
        UNMutableNotificationContent, UNNotificationRequest, UNUserNotificationCenter,
    };

    if !notifications_supported() {
        return;
    }
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str("Ready"));
    content.setBody(&NSString::from_str(&session_name));
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(&session_id),
        &content,
        None,
    );
    UNUserNotificationCenter::currentNotificationCenter()
        .addNotificationRequest_withCompletionHandler(&request, None);
}

#[cfg(not(target_os = "macos"))]
#[tauri::command]
fn send_notification(_session_name: String, _session_id: String) {}

// The number of sessions waiting on the user, on the Dock or taskbar icon, where someone who has
// switched to another app will see it. Windows has no badge count; it keeps the notification alone.
#[tauri::command]
fn set_attention_badge(app: AppHandle, count: u32) -> Result<(), String> {
    let window = app.get_webview_window("main").ok_or("No main window")?;
    #[cfg(windows)]
    {
        let _ = (window, count);
        Ok(())
    }
    #[cfg(not(windows))]
    window
        .set_badge_count((count > 0).then_some(i64::from(count)))
        .map_err(|error| error.to_string())
}

// A model a provider serves and Codex has no catalog entry for.
struct CodexModel {
    slug: &'static str,
    // What the new-session picker calls this model, short enough to sit beside its siblings.
    label: &'static str,
    display_name: &'static str,
    description: &'static str,
    images: bool,
}

#[derive(Clone, Copy)]
struct CodexProvider {
    id: &'static str,
    // The name Codex knows this provider by: the `model_providers` key, the profile file beside
    // `config.toml`, and the value of `model_provider`. It is the spelling the provider documents, so it
    // is not always Lite's own id.
    codex_key: &'static str,
    name: &'static str,
    base_url: &'static str,
    env_key: &'static str,
    // The model a launch uses when the user has chosen none; `models` lists it first, so the picker and a
    // launch agree on the default.
    model: &'static str,
    // Each thinking level Codex offers here and the wording Codex shows beside it, both as the provider
    // itself declares them.
    levels: &'static [(&'static str, &'static str)],
    // How the provider measures the output it truncates, either "tokens" or "bytes".
    truncation: &'static str,
    // DeepSeek serves Lite its default model alone today, so its picker shows the pair but takes no choice.
    model_choice: bool,
    // The tool surface the provider declares: the shell tool Codex offers it, the tool mode it accepts,
    // and whether it needs the trimmed Responses shape.
    shell_type: &'static str,
    tool_mode: Option<&'static str>,
    responses_lite: bool,
    models: &'static [CodexModel],
    setup_url: &'static str,
}

const CODEX_PROVIDERS: [CodexProvider; 4] = [
    CodexProvider {
        id: "deepseek",
        model_choice: false,
        codex_key: "deepseek",
        name: "DeepSeek",
        base_url: "https://api.deepseek.com/",
        env_key: "DEEPSEEK_API_KEY",
        model: "deepseek-flash",
        levels: &[
            ("low", "Fast responses with lighter reasoning"),
            ("high", "Extra high reasoning depth for complex problems"),
            ("max", "Maximum reasoning depth for the hardest problems"),
        ],
        truncation: "tokens",
        shell_type: "shell_command",
        tool_mode: None,
        responses_lite: false,
        models: &[
            CodexModel {
                slug: "deepseek-flash",
                label: "Flash",
                display_name: "DeepSeek-V4.1-Flash",
                description: "DeepSeek V4.1 Flash, served by the DeepSeek API.",
                images: true,
            },
            CodexModel {
                slug: "deepseek-v4-pro",
                label: "Pro",
                display_name: "DeepSeek-V4-Pro",
                description: "DeepSeek V4 Pro, served by the DeepSeek API.",
                images: false,
            },
        ],
        setup_url: "https://api-docs.deepseek.com/quick_start/agent_integrations/codex",
    },
    CodexProvider {
        id: "zai",
        model_choice: true,
        codex_key: "ZAI",
        name: "Z.ai",
        base_url: "https://api.z.ai/api/v1",
        env_key: "ZAI_API_KEY",
        model: "glm-5.3-flash",
        levels: &[
            ("low", "Light reasoning"),
            ("high", "Enhanced reasoning"),
            ("max", "Deep reasoning"),
        ],
        truncation: "bytes",
        shell_type: "shell_command",
        tool_mode: None,
        responses_lite: false,
        models: &[
            CodexModel {
                slug: "glm-5.3-flash",
                label: "Flash",
                display_name: "GLM-5.3-Flash",
                description: "Z.ai GLM-5.3 Flash, served by the Z.ai API.",
                images: true,
            },
            CodexModel {
                slug: "glm-5.3",
                label: "GLM-5.3",
                display_name: "GLM-5.3",
                description: "Z.ai GLM-5.3, served by the Z.ai API.",
                images: false,
            },
        ],
        setup_url: "https://docs.z.ai/devpack/tool/codex",
    },
    CodexProvider {
        id: "mimo",
        model_choice: true,
        codex_key: "mimo",
        name: "Xiaomi MiMo",
        base_url: "https://api.xiaomimimo.com/v1",
        env_key: "MIMO_API_KEY",
        model: "mimo-v2.6-flash",
        levels: &[
            ("low", "Fast responses with lighter reasoning"),
            (
                "medium",
                "Balances speed and reasoning depth for everyday tasks",
            ),
            ("high", "Greater reasoning depth for complex problems"),
        ],
        truncation: "tokens",
        // MiMo drives its tools through code and rejects custom tools outside the lite Responses shape.
        shell_type: "unified_exec",
        tool_mode: Some("code_mode_only"),
        responses_lite: true,
        models: &[
            CodexModel {
                slug: "mimo-v2.6-flash",
                label: "Flash",
                display_name: "MiMo-V2.6-Flash",
                description: "Xiaomi MiMo-V2.6-Flash, served by the MiMo API.",
                images: true,
            },
            CodexModel {
                slug: "mimo-v2.6-pro",
                label: "Pro",
                display_name: "MiMo-V2.6-Pro",
                description: "Xiaomi MiMo-V2.6-Pro, served by the MiMo API.",
                images: true,
            },
        ],
        setup_url: "https://mimo.mi.com/docs/en-US/tokenplan/integration/codex-configuration",
    },
    CodexProvider {
        id: "openrouter",
        model_choice: false,
        codex_key: "openrouter",
        name: "OpenRouter",
        base_url: "https://openrouter.ai/api/v1",
        env_key: "OPENROUTER_API_KEY",
        model: "~openai/gpt-latest",
        levels: &[],
        truncation: "",
        shell_type: "",
        tool_mode: None,
        responses_lite: false,
        models: &[],
        setup_url: "https://openrouter.ai/docs/cookbook/coding-agents/codex-cli",
    },
];

struct PtySession {
    child: Box<dyn Child + Send + Sync>,
    master: Box<dyn MasterPty + Send>,
    // Shared so a write takes only this session's lock: a paste into a busy child blocks on the tty,
    // and holding the whole session table for that would stall every other tab's resize and stop.
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    // Where output goes: the channel of the launch that opened the session, or of a later page that
    // found it still running and reattached.
    output: Arc<Mutex<Channel<InvokeResponseBody>>>,
    run_id: String,
    alive: Arc<AtomicBool>,
    backlog: Arc<Backlog>,
    agent_watch: Arc<AtomicU64>,
    // The processes of the agent `watch_shell_agent` found the shell running, while it runs.
    agent_processes: Arc<Mutex<Vec<sysinfo::Pid>>>,
}

// Output the page has been sent but not yet drawn. Kept under the page's own replay buffer, so a
// terminal that mounts late still draws, and so acknowledges, everything it was sent.
const MAX_BACKLOG: usize = 512 * 1024;

#[derive(Default)]
struct Backlog {
    bytes: Mutex<usize>,
    drained: Condvar,
}

impl Backlog {
    fn acknowledge(&self, count: usize) {
        if let Ok(mut bytes) = self.bytes.lock() {
            *bytes = bytes.saturating_sub(count);
        }
        self.drained.notify_one();
    }

    fn reset(&self) {
        self.acknowledge(usize::MAX);
    }

    // Taken under the lock the reader checks liveness in, so a stop can't land between its check and
    // its wait and be missed.
    fn wake(&self) {
        let _bytes = self.bytes.lock();
        self.drained.notify_one();
    }
}

// Reading stops while the page is behind, so a flood blocks the program on its own tty instead of
// piling up in the page, and an interrupt is seen as soon as the page catches up.
fn forward_output(
    mut reader: impl Read,
    backlog: &Backlog,
    alive: &AtomicBool,
    mut send: impl FnMut(&[u8]),
) {
    let mut buffer = [0_u8; 8192];
    while let Ok(count) = reader.read(&mut buffer) {
        if count == 0 {
            break;
        }
        // Counted before it is sent, so an acknowledgment can never arrive for bytes not yet owed, and
        // released while it is sent: with Tauri's tracing feature, eval waits on the main thread,
        // where acknowledge_output takes this lock.
        let Ok(mut bytes) = backlog.bytes.lock() else {
            break;
        };
        *bytes += count;
        drop(bytes);
        send(&buffer[..count]);
        let Ok(mut bytes) = backlog.bytes.lock() else {
            break;
        };
        while *bytes > MAX_BACKLOG && alive.load(Ordering::Relaxed) {
            let Ok(next) = backlog.drained.wait(bytes) else {
                return;
            };
            bytes = next;
        }
    }
}

// A page that reloaded while the child ran takes over its output from here. Whatever the old page
// left undrawn is never acknowledged, so the new one starts owing nothing.
fn reattach_output(
    output: &Mutex<Channel<InvokeResponseBody>>,
    backlog: &Backlog,
    channel: Channel<InvokeResponseBody>,
) -> Result<(), String> {
    *output.lock().map_err(|error| error.to_string())? = channel;
    backlog.reset();
    Ok(())
}

fn stop_pty(session: &mut PtySession) -> Result<(), String> {
    let running = session
        .child
        .try_wait()
        .map_err(|error| error.to_string())?
        .is_none();
    let kill_error = running
        .then(|| session.child.kill().err().map(|error| error.to_string()))
        .flatten();
    session
        .child
        .wait()
        .map_err(|error| kill_error.unwrap_or_else(|| error.to_string()))?;
    session.alive.store(false, Ordering::Relaxed);
    session.backlog.wake();
    Ok(())
}

#[derive(Default)]
struct Sessions(Mutex<HashMap<String, PtySession>>);

#[cfg(target_os = "macos")]
struct PlatformWakeLock(u32);

#[cfg(target_os = "macos")]
impl PlatformWakeLock {
    fn new() -> Result<Self, String> {
        use objc2_core_foundation::CFString;
        use objc2_io_kit::{IOPMAssertionCreateWithName, kIOPMAssertionLevelOn, kIOReturnSuccess};

        let mut id = 0;
        let result = unsafe {
            IOPMAssertionCreateWithName(
                Some(&CFString::from_static_str("PreventUserIdleDisplaySleep")),
                kIOPMAssertionLevelOn,
                Some(&CFString::from_static_str("Lite has active sessions")),
                &mut id,
            )
        };
        (result == kIOReturnSuccess)
            .then_some(Self(id))
            .ok_or_else(|| format!("Could not keep the system awake: IOKit error {result}"))
    }
}

#[cfg(target_os = "macos")]
impl Drop for PlatformWakeLock {
    fn drop(&mut self) {
        objc2_io_kit::IOPMAssertionRelease(self.0);
    }
}

#[cfg(target_os = "windows")]
struct PlatformWakeLock(isize);

#[cfg(target_os = "windows")]
impl PlatformWakeLock {
    fn new() -> Result<Self, String> {
        use windows::Win32::System::Power::{
            PowerCreateRequest, PowerRequestDisplayRequired, PowerRequestSystemRequired,
            PowerSetRequest,
        };
        use windows::Win32::System::Threading::{
            POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0,
        };
        use windows::core::PWSTR;

        let mut reason: Vec<u16> = "Lite has active sessions"
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let context = REASON_CONTEXT {
            Version: 0,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 {
                SimpleReasonString: PWSTR(reason.as_mut_ptr()),
            },
        };
        let handle = unsafe { PowerCreateRequest(&context) }.map_err(|error| error.to_string())?;
        let wake_lock = Self(handle.0 as isize);
        unsafe {
            PowerSetRequest(handle, PowerRequestSystemRequired)
                .and_then(|_| PowerSetRequest(handle, PowerRequestDisplayRequired))
                .map_err(|error| error.to_string())?;
        }
        Ok(wake_lock)
    }
}

#[cfg(target_os = "windows")]
impl Drop for PlatformWakeLock {
    fn drop(&mut self) {
        let handle = windows::Win32::Foundation::HANDLE(self.0 as *mut _);
        unsafe {
            let _ = windows::Win32::System::Power::PowerClearRequest(
                handle,
                windows::Win32::System::Power::PowerRequestSystemRequired,
            );
            let _ = windows::Win32::System::Power::PowerClearRequest(
                handle,
                windows::Win32::System::Power::PowerRequestDisplayRequired,
            );
            let _ = windows::Win32::Foundation::CloseHandle(handle);
        }
    }
}

#[cfg(target_os = "linux")]
struct PlatformWakeLock {
    session: dbus::blocking::Connection,
    cookie: u32,
    _system: dbus::blocking::Connection,
    _idle: dbus::arg::OwnedFd,
}

#[cfg(target_os = "linux")]
impl PlatformWakeLock {
    fn new() -> Result<Self, String> {
        let system = dbus::blocking::Connection::new_system().map_err(|error| error.to_string())?;
        let (idle,) = system
            .with_proxy(
                "org.freedesktop.login1",
                "/org/freedesktop/login1",
                Duration::from_secs(5),
            )
            .method_call(
                "org.freedesktop.login1.Manager",
                "Inhibit",
                ("idle", "Lite", "Lite has active sessions", "block"),
            )
            .map_err(|error| format!("Could not keep the system awake: {error}"))?;
        let session =
            dbus::blocking::Connection::new_session().map_err(|error| error.to_string())?;
        let (cookie,) = session
            .with_proxy(
                "org.freedesktop.ScreenSaver",
                "/org/freedesktop/ScreenSaver",
                Duration::from_secs(5),
            )
            .method_call(
                "org.freedesktop.ScreenSaver",
                "Inhibit",
                ("com.ultralytics.lite", "Lite has active sessions"),
            )
            .map_err(|error| format!("Could not keep the display awake: {error}"))?;
        Ok(Self {
            session,
            cookie,
            _system: system,
            _idle: idle,
        })
    }
}

#[cfg(target_os = "linux")]
impl Drop for PlatformWakeLock {
    fn drop(&mut self) {
        let _: Result<(), _> = self
            .session
            .with_proxy(
                "org.freedesktop.ScreenSaver",
                "/org/freedesktop/ScreenSaver",
                Duration::from_secs(5),
            )
            .method_call("org.freedesktop.ScreenSaver", "UnInhibit", (self.cookie,));
    }
}

#[derive(Default)]
struct WakeLock(Mutex<Option<PlatformWakeLock>>, AtomicU64);

fn update_keep_awake(wake_lock: &WakeLock, enabled: bool, generation: u64) -> Result<(), String> {
    let mut platform_lock = wake_lock.0.lock().map_err(|error| error.to_string())?;
    if generation != wake_lock.1.load(Ordering::SeqCst) {
        return Ok(());
    }
    if enabled && platform_lock.is_none() {
        match PlatformWakeLock::new() {
            Ok(next) if generation == wake_lock.1.load(Ordering::SeqCst) => {
                *platform_lock = Some(next);
            }
            Ok(_) => {}
            Err(error) if generation == wake_lock.1.load(Ordering::SeqCst) => return Err(error),
            Err(_) => {}
        }
    } else if !enabled {
        *platform_lock = None;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[tauri::command]
async fn set_keep_awake(app: AppHandle, enabled: bool) -> Result<(), String> {
    let generation = app.state::<WakeLock>().1.fetch_add(1, Ordering::SeqCst) + 1;
    tauri::async_runtime::spawn_blocking(move || {
        update_keep_awake(&app.state::<WakeLock>(), enabled, generation)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(not(target_os = "linux"))]
#[tauri::command]
fn set_keep_awake(wake_lock: State<WakeLock>, enabled: bool) -> Result<(), String> {
    let generation = wake_lock.1.fetch_add(1, Ordering::SeqCst) + 1;
    update_keep_awake(&wake_lock, enabled, generation)
}

#[derive(Clone, Deserialize, Serialize)]
struct SshRoot {
    host: String,
    path: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(untagged)]
enum WorkspaceRoot {
    Local(PathBuf),
    Ssh(SshRoot),
}

#[derive(Default)]
struct Roots(Mutex<HashMap<String, WorkspaceRoot>>);

#[derive(Default)]
struct FileBrowserSettings {
    hide_hidden: AtomicBool,
}

#[derive(Default)]
struct ProviderSessions(Mutex<HashMap<String, String>>);

impl ProviderSessions {
    fn get(&self, session_id: &str) -> Result<Option<String>, String> {
        Ok(self
            .0
            .lock()
            .map_err(|error| error.to_string())?
            .get(session_id)
            .cloned())
    }
}

struct CodexServer(Mutex<CodexServerState>);

struct CodexServerState {
    home: Option<PathBuf>,
    child: Option<std::process::Child>,
    endpoint: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PtyExit {
    session_id: String,
    run_id: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ShellAgent {
    session_id: String,
    run_id: String,
    agent: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DirectoryGrant {
    id: String,
    path: String,
    host: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReleaseInfo {
    version: String,
    notes: String,
    available: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FileEntry {
    name: String,
    path: String,
    is_directory: bool,
    is_symlink: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct DirectoryCursor {
    name: String,
    path: String,
    is_directory: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DirectoryListing {
    entries: Vec<FileEntry>,
    next_cursor: Option<DirectoryCursor>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TextFile {
    contents: String,
    baseline: Option<String>,
}

fn directory_key(name: &str, path: &str, is_directory: bool) -> (u8, String, String) {
    (
        u8::from(!is_directory),
        name.to_lowercase(),
        path.to_owned(),
    )
}

fn page_directory_entry(
    page: &mut BTreeMap<(u8, String, String), FileEntry>,
    has_more: &mut bool,
    after: &Option<(u8, String, String)>,
    entry: FileEntry,
) {
    let key = directory_key(&entry.name, &entry.path, entry.is_directory);
    if after.as_ref().is_some_and(|after| key <= *after) {
        return;
    }
    page.insert(key, entry);
    if page.len() > DIRECTORY_PAGE_SIZE {
        page.pop_last();
        *has_more = true;
    }
}

fn directory_listing(
    page: BTreeMap<(u8, String, String), FileEntry>,
    has_more: bool,
) -> DirectoryListing {
    let entries = page.into_values().collect::<Vec<_>>();
    let next_cursor = has_more.then(|| {
        let entry = entries.last().expect("a truncated page is not empty");
        DirectoryCursor {
            name: entry.name.clone(),
            path: entry.path.clone(),
            is_directory: entry.is_directory,
        }
    });
    DirectoryListing {
        entries,
        next_cursor,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GitStatus {
    branch: String,
    worktree: String,
    changes: Vec<GitChange>,
    line_diffs: BTreeMap<String, LineDiff>,
    changes_truncated: bool,
    #[serde(flatten)]
    head: BranchHead,
}

// Where the branch stands: against its upstream, absent on a detached HEAD and without an upstream until
// the branch is first pushed, and its newest commit, absent before the first one.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BranchHead {
    sync: Option<BranchSync>,
    last_commit: Option<LastCommit>,
}

#[derive(Serialize)]
struct BranchSync {
    upstream: Option<String>,
    ahead: u64,
    behind: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LastCommit {
    subject: String,
    committed_at: String,
}

// Reads what `rev-parse --abbrev-ref @{upstream}`, `rev-list --left-right --count @{upstream}...HEAD`
// and `log -1 --format=%cI%n%s` printed, each empty when Git had nothing to say, so the local and SSH
// paths share one reading.
fn branch_head(branch: &str, upstream: &str, counts: &str, log: &str) -> BranchHead {
    let mut counts = counts
        .split_whitespace()
        .map(|count| count.parse().unwrap_or(0));
    let behind = counts.next().unwrap_or(0);
    let ahead = counts.next().unwrap_or(0);
    BranchHead {
        sync: (!branch.is_empty()).then(|| BranchSync {
            upstream: (!upstream.is_empty()).then(|| upstream.to_owned()),
            ahead,
            behind,
        }),
        last_commit: log
            .split_once('\n')
            .map(|(committed_at, subject)| LastCommit {
                subject: subject.to_owned(),
                committed_at: committed_at.to_owned(),
            }),
    }
}

fn git_status_result(
    worktree: String,
    branch: String,
    mut changes: Vec<GitChange>,
    mut line_diffs: BTreeMap<String, LineDiff>,
    changes_truncated: bool,
    scope: &Path,
    head: BranchHead,
) -> GitStatus {
    changes.retain(|change| Path::new(&change.path).starts_with(scope));
    line_diffs.retain(|path, _| Path::new(path).starts_with(scope));
    GitStatus {
        branch: if branch.is_empty() {
            "Detached HEAD".into()
        } else {
            branch
        },
        worktree,
        changes,
        line_diffs,
        changes_truncated,
        head,
    }
}

#[derive(Serialize)]
struct GitChange {
    status: String,
    path: String,
}

#[derive(Serialize)]
struct LineDiff {
    additions: u64,
    deletions: u64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageWindow {
    label: String,
    used_percent: f64,
    resets_at: Option<u64>,
    window_minutes: Option<u64>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSnapshot {
    identity: Option<AccountIdentity>,
    model: Option<String>,
    reasoning: Option<String>,
    service_tier: Option<String>,
    context_used_percent: Option<f64>,
    context_window: Option<u64>,
    context_tokens: Option<u64>,
    // Where on the whole window the CLI compacts the conversation, when that comes before its end.
    context_compact_percent: Option<f64>,
    cost_usd: Option<f64>,
    lifetime_tokens: Option<u64>,
    // Limit resets the account holds and has yet to use, absent when it holds none.
    banked_resets: Option<u64>,
    #[serde(default)]
    banked_reset_expiries: Vec<Option<u64>>,
    windows: Vec<UsageWindow>,
    // The Claude conversation the snapshot came from, kept for `claude_launch_id`.
    conversation: Option<String>,
}

impl UsageSnapshot {
    fn current(mut self) -> Option<Self> {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs());
        self.windows
            .retain(|window| window.resets_at.is_none_or(|reset| reset > now));
        // A count recorded before a reset expired no longer holds.
        if self
            .banked_reset_expiries
            .iter()
            .flatten()
            .any(|&expiry| expiry <= now)
        {
            self.banked_resets = None;
        }
        self.has_data().then_some(self)
    }

    fn has_data(&self) -> bool {
        self.model.is_some()
            || self.service_tier.is_some()
            || self.context_used_percent.is_some()
            || self.context_tokens.is_some_and(|tokens| tokens > 0)
            || self.cost_usd.is_some_and(|cost| cost > 0.0)
            || self.lifetime_tokens.is_some()
            || self.banked_resets.is_some()
            || !self.windows.is_empty()
    }
}

fn path_text(path: &Path) -> String {
    let path = path.to_string_lossy();
    #[cfg(windows)]
    {
        if let Some(path) = path.strip_prefix("\\\\?\\UNC\\") {
            return format!("\\\\{path}");
        }
        if let Some(path) = path.strip_prefix("\\\\?\\") {
            return path.to_owned();
        }
    }
    path.into_owned()
}

fn root_path(roots: &Roots, root_id: &str) -> Result<PathBuf, String> {
    let roots = roots.0.lock().map_err(|error| error.to_string())?;
    let WorkspaceRoot::Local(root) = roots
        .get(root_id)
        .ok_or("Folder permission is no longer available")?
    else {
        return Err("This workspace is on an SSH host".into());
    };
    fs::canonicalize(root).map_err(|_| MISSING_DIRECTORY.to_owned())
}

fn ssh_root(roots: &Roots, root_id: &str) -> Result<Option<SshRoot>, String> {
    Ok(roots
        .0
        .lock()
        .map_err(|error| error.to_string())?
        .get(root_id)
        .and_then(|root| match root {
            WorkspaceRoot::Ssh(root) => Some(root.clone()),
            WorkspaceRoot::Local(_) => None,
        }))
}

fn posix_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn ssh_command(host: &str) -> Result<Command, String> {
    if host.is_empty()
        || host.starts_with('-')
        || host
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err("Enter an SSH host or user@host from your SSH config".into());
    }
    let ssh = resolve_executable("ssh").ok_or("Could not find SSH in your PATH")?;
    let mut command = Command::new(ssh);
    command.args(["-o", "ConnectTimeout=10"]);
    Ok(command)
}

fn ssh_script(script: &str) -> String {
    format!("exec sh -c {}", posix_quote(script))
}

fn ssh_stream(
    root: &SshRoot,
    script: &str,
    input: Option<&[u8]>,
    mut receive: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let mut command = ssh_command(&root.host)?;
    command
        .args(["-o", "BatchMode=yes", "--", &root.host])
        .arg(ssh_script(script))
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let write = input.map(|input| {
        let mut stdin = child.stdin.take().expect("SSH input requested a pipe");
        let input = input.to_vec();
        thread::spawn(move || stdin.write_all(&input).map_err(|error| error.to_string()))
    });
    let mut stdout = child.stdout.take().ok_or("Could not read SSH output")?;
    let mut stderr = child.stderr.take().ok_or("Could not read SSH errors")?;
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let output = thread::spawn(move || {
        let mut buffer = [0_u8; 8192];
        loop {
            match stdout.read(&mut buffer) {
                Ok(0) => return,
                Ok(count) => {
                    if sender.send(Ok(buffer[..count].to_vec())).is_err() {
                        return;
                    }
                }
                Err(error) => {
                    let _ = sender.send(Err(error.to_string()));
                    return;
                }
            }
        }
    });
    let errors = thread::spawn(move || {
        let mut output = Vec::new();
        let mut buffer = [0_u8; 4096];
        while let Ok(count) = stderr.read(&mut buffer) {
            if count == 0 {
                break;
            }
            output.extend_from_slice(&buffer[..count]);
            if output.len() > 16_384 {
                output.drain(..output.len() - 16_384);
            }
        }
        output
    });
    let started = Instant::now();
    let mut status = None;
    let mut output_open = true;
    let status = loop {
        if started.elapsed() >= SSH_COMMAND_TIMEOUT {
            break Err("SSH command timed out after 30 seconds".into());
        }
        if output_open {
            match receiver.recv_timeout(Duration::from_millis(25)) {
                Ok(Ok(chunk)) => {
                    if let Err(error) = receive(&chunk) {
                        break Err(error);
                    }
                }
                Ok(Err(error)) => break Err(error),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => output_open = false,
            }
        } else {
            thread::sleep(Duration::from_millis(25));
        }
        if status.is_none() {
            match child.try_wait() {
                Ok(Some(exit)) => status = Some(exit),
                Ok(None) => {}
                Err(error) => break Err(error.to_string()),
            }
        }
        if !output_open && let Some(status) = status {
            break Ok(status);
        }
    };
    if status.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    drop(receiver);
    let _ = output.join();
    let write = write.map(|write| {
        write
            .join()
            .map_err(|_| "Could not write to SSH".to_owned())
            .and_then(|result| result)
    });
    let errors = errors.join().unwrap_or_default();
    let status = status?;
    if status.success() {
        if let Some(write) = write {
            write?;
        }
        Ok(())
    } else {
        let detail = String::from_utf8_lossy(&errors).trim().to_owned();
        Err(if detail.is_empty() {
            format!("SSH command exited with {status}")
        } else {
            detail
        })
    }
}

fn ssh_output(root: &SshRoot, script: &str) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    ssh_stream(root, script, None, |chunk| {
        if output.len() + chunk.len() > MAX_SSH_OUTPUT_BYTES as usize {
            return Err("SSH output is too large; inspect it in the terminal".into());
        }
        output.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(output)
}

fn ssh_text(root: &SshRoot, script: &str) -> Result<String, String> {
    String::from_utf8(ssh_output(root, script)?)
        .map(|output| output.strip_suffix('\n').unwrap_or(&output).to_owned())
        .map_err(|_| "SSH command returned non-UTF-8 text".into())
}

fn remote_path(root: &SshRoot, path: &str) -> Result<String, String> {
    let root_path = if root.path == "/" {
        "/"
    } else {
        root.path.trim_end_matches('/')
    };
    let path = if path == "/" {
        "/"
    } else {
        path.trim_end_matches('/')
    };
    if root_path == "/" && path.starts_with('/') {
        return Ok(path.to_owned());
    }
    if path == root_path || path.starts_with(&format!("{root_path}/")) {
        Ok(path.to_owned())
    } else {
        Err("Path is outside the selected folder".into())
    }
}

fn ssh_scope_guard(root: &str, variable: &str, message: &str) -> String {
    if root == "/" {
        return String::new();
    }
    let root = posix_quote(root.trim_end_matches('/'));
    format!(
        "case \"${variable}\" in {root}|{root}/*) ;; *) printf '%s\\n' {} >&2; exit 1;; esac; ",
        posix_quote(message)
    )
}

// Opening and saving a file follow its path wherever it leads, because agents report files in sibling
// worktrees and scratch folders that the session's terminal already reaches. Browsing and deleting stay
// inside the selected folder.
fn ssh_file_script(path: &str, command: &str) -> String {
    format!(
        "path=$(realpath -- {}) || exit; {command}",
        posix_quote(path)
    )
}

fn scoped_ssh_script(root: &SshRoot, path: &str, command: &str) -> Result<String, String> {
    let path = remote_path(root, path)?;
    let scope = ssh_scope_guard(&root.path, "path", "Path is outside the selected folder");
    Ok(ssh_file_script(&path, &format!("{scope}{command}")))
}

// Deletion scopes the selected entry through its canonical parent rather than canonicalizing the
// entry itself: following a symlink here would delete its target instead of the link the user chose.
fn scoped_entry(root: &Path, path: &str) -> Result<PathBuf, String> {
    let path = Path::new(path);
    let Some(std::path::Component::Normal(name)) = path.components().next_back() else {
        return Err("Path is outside the selected folder".into());
    };
    let parent = path.parent().ok_or("Path is outside the selected folder")?;
    let parent = fs::canonicalize(parent).map_err(|error| error.to_string())?;
    if !parent.starts_with(root) {
        return Err("Path is outside the selected folder".into());
    }
    Ok(parent.join(name))
}

fn remove_entry(path: &Path) -> Result<(), String> {
    let file_type = fs::symlink_metadata(path)
        .map_err(|error| error.to_string())?
        .file_type();
    if file_type.is_dir() {
        fs::remove_dir_all(path).map_err(|error| error.to_string())
    } else if file_type.is_file() || file_type.is_symlink() {
        fs::remove_file(path).map_err(|error| error.to_string())
    } else {
        Err("Only files and folders can be deleted".into())
    }
}

fn command_output(git: &Path, directory: &Path, args: &[&str]) -> Result<String, String> {
    command_text(
        Command::new(git)
            .arg("-C")
            .arg(path_text(directory))
            .args(args),
    )
}

// A command's trimmed output, or what it printed to stderr when it failed.
fn command_text(command: &mut Command) -> Result<String, String> {
    let output = command.output().map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

fn roots_path<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join("roots.json"))
}

fn provider_sessions_path<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join("provider-sessions"))
}

fn last_directory_path<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join("last-directory"))
}

fn repositories_record_path<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join("repositories-directory"))
}

fn hide_hidden_path<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join("hide-hidden-files"))
}

fn load_file_browser_settings<R: Runtime>(app: &AppHandle<R>) -> FileBrowserSettings {
    FileBrowserSettings {
        hide_hidden: AtomicBool::new(hide_hidden_path(app).is_ok_and(|path| path.is_file())),
    }
}

fn read_roots(path: &Path) -> HashMap<String, WorkspaceRoot> {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn load_roots<R: Runtime>(app: &AppHandle<R>) -> Roots {
    Roots(Mutex::new(
        roots_path(app)
            .as_deref()
            .map(read_roots)
            .unwrap_or_default(),
    ))
}

// The worktrees Lite created, one file per grant id like provider sessions: two copies of Lite
// never share a file to race over, and a shell session's grant following its cd never touches
// them, so cleanup can only ever remove the exact folder Lite made for that grant.
fn worktrees_path<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join("worktrees"))
}

// What Lite records about each worktree it creates: the folder, the branch it made for it, the
// main checkout it belongs to, its administrative git folder, and the commit the branch started at —
// all used at removal time and none trusted to the caller again. The administrative folder and the
// repository's info folder carry Lite's marks: a folder or repository that merely sits at a recorded
// path never has them.
#[derive(Clone, Deserialize, Serialize)]
struct WorktreeRecord {
    path: String,
    branch: String,
    main: String,
    admin: String,
    head: String,
}

fn record_worktree<R: Runtime>(
    app: &AppHandle<R>,
    root_id: &str,
    worktree: &Path,
    branch: &str,
    main: &Path,
    admin: &Path,
    head: &str,
) -> Result<(), String> {
    uuid::Uuid::parse_str(root_id).map_err(|_| "Invalid grant ID")?;
    let directory = worktrees_path(app)?;
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let record = WorktreeRecord {
        path: path_text(worktree),
        branch: branch.to_owned(),
        main: path_text(main),
        admin: path_text(admin),
        head: head.to_owned(),
    };
    write_atomic(
        &directory.join(root_id),
        serde_json::to_vec(&record)
            .map_err(|error| error.to_string())?
            .as_slice(),
    )
}

fn read_worktree_record(record: &Path) -> Option<WorktreeRecord> {
    fs::read(record)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

// Lite's mark on the repository itself, written at creation into git's own place for repo-local
// metadata. The worktree's mark dies with the worktree, so this is what a branch deletion asks
// for once the folder is gone: a replacement repository at the same path has no mark.
fn repo_mark_present(git: &Path, main: &Path, root_id: &str, branch: &str) -> bool {
    let Ok(main_git) = command_output(git, main, &["rev-parse", "--absolute-git-dir"]) else {
        return false;
    };
    fs::read_to_string(
        PathBuf::from(main_git)
            .join("info")
            .join(format!("lite-{root_id}")),
    )
    .map(|content| content.trim() == branch)
    .unwrap_or(false)
}

// The repository's mark goes when nothing Lite owns is left; a stale one is inert.
fn remove_repo_mark(git: &Path, main: &Path, root_id: &str) {
    if let Ok(main_git) = command_output(git, main, &["rev-parse", "--absolute-git-dir"]) {
        let _ = fs::remove_file(
            PathBuf::from(main_git)
                .join("info")
                .join(format!("lite-{root_id}")),
        );
    }
}

// A grant id proves its session is the one asking; where the grant points is irrelevant, since
// the recorded path — never the grant's — is what removal targets.
fn grant_known(roots: &Roots, root_id: &str) -> Result<(), String> {
    let roots = roots.0.lock().map_err(|error| error.to_string())?;
    if roots.contains_key(root_id) {
        Ok(())
    } else {
        Err("Folder permission is no longer available".into())
    }
}

// The user chose to keep a worktree Lite made: Lite forgets it made it. From here the folder is
// the user's own worktree, never offered for deletion again.
#[tauri::command]
async fn forget_worktree<R: Runtime>(
    app: AppHandle<R>,
    roots: State<'_, Roots>,
    root_id: String,
) -> Result<(), String> {
    uuid::Uuid::parse_str(&root_id).map_err(|_| "Invalid grant ID")?;
    grant_known(&roots, &root_id)?;
    let record = worktrees_path(&app)?.join(&root_id);
    // The folder is the user's now, and Lite's marks go with the record: nothing says the
    // worktree or its repository was ever Lite's to remove. Prune is safe here — it only drops
    // registrations whose folders are missing, so a kept worktree that is still in place keeps
    // its registration, while a manually deleted one stops claiming the branch.
    if let Some(recorded) = read_worktree_record(&record) {
        let _ = fs::remove_file(PathBuf::from(&recorded.admin).join("lite"));
        let git = resolve_executable("git").unwrap_or_else(|| "git".into());
        let main = PathBuf::from(&recorded.main);
        remove_repo_mark(&git, &main, &root_id);
        let _ = command_output(&git, &main, &["worktree", "prune"]);
    }
    forget_record(&record)
}

// worktree add has already run when these are reached, so a failure after it puts the folder and
// newly made branch back rather than leaving an orphan nothing can clean up. A branch that survived
// a missing worktree is preserved, and a rollback that fails says where the folder may remain.
fn undo_worktree(
    git: &Path,
    repo: &Path,
    worktree: &Path,
    branch: &str,
    delete_branch: bool,
) -> Result<(), String> {
    let target = path_text(worktree);
    let removed = command_output(git, repo, &["worktree", "remove", "--force", &target]);
    if delete_branch {
        let branch_gone = command_output(git, repo, &["branch", "-D", branch]);
        removed.and(branch_gone).map(|_| ())
    } else {
        removed.map(|_| ())
    }
}

// On a clean rollback the repository's mark goes too: nothing is left to prove. On a failed one
// it stays — the worktree and branch are still there, and the mark is the only way a later
// attempt can prove they are Lite's.
fn fail_with_rollback(
    error: String,
    git: &Path,
    repo: &Path,
    worktree: &Path,
    branch: &str,
    root_id: &str,
    rollback: Option<(bool, bool)>,
) -> String {
    let Some((delete_branch, remove_mark)) = rollback else {
        return error;
    };
    match undo_worktree(git, repo, worktree, branch, delete_branch) {
        Ok(()) => {
            if remove_mark {
                remove_repo_mark(git, repo, root_id);
            }
            error
        }
        Err(rollback) => format!(
            "{error}; rollback also failed ({rollback}); the worktree or branch may remain from {}",
            path_text(worktree)
        ),
    }
}

// Codex threads are UUIDs and Kimi sessions are short opaque ids, so both are held to a safe file-name charset.
fn is_provider_session_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
        })
}

fn load_provider_sessions<R: Runtime>(app: &AppHandle<R>) -> ProviderSessions {
    let mut sessions = HashMap::new();
    if let Ok(entries) = provider_sessions_path(app)
        .and_then(|path| fs::read_dir(path).map_err(|error| error.to_string()))
    {
        for entry in entries.flatten() {
            let Some(session_id) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if uuid::Uuid::parse_str(&session_id).is_err() {
                continue;
            }
            if let Ok(provider_session_id) = fs::read_to_string(entry.path()) {
                let provider_session_id = provider_session_id.trim();
                if is_provider_session_id(provider_session_id) {
                    sessions.insert(session_id, provider_session_id.to_owned());
                }
            }
        }
    }
    ProviderSessions(Mutex::new(sessions))
}

fn ssh_provider_home(agent: &str, account: Option<&str>) -> Result<String, String> {
    let (variable, fallback) = provider_home_parts(agent).ok_or("Unknown session type")?;
    Ok(match account {
        Some(account) => format!("home=\"$HOME/{}\"", account_folder(agent, account)?),
        None => format!("home=${{{variable}:-$HOME/{fallback}}}"),
    })
}

fn ssh_provider_session_ids(
    root: &SshRoot,
    agent: &str,
    account: Option<&str>,
) -> Result<HashSet<String>, String> {
    let cwd = serde_json::to_string(&root.path).map_err(|error| error.to_string())?;
    let home_agent = agent.strip_suffix("-current").unwrap_or(agent);
    let home = ssh_provider_home(home_agent, account)?;
    let script = match agent {
        "codex" => format!(
            "{home}; test -d \"$home/sessions\" || exit 0; find \"$home/sessions\" -type f -name 'rollout-*.jsonl' | sed -n {}",
            posix_quote(r"s/.*-\([0-9a-fA-F-]\{36\}\)\.jsonl$/\1/p"),
        ),
        "kimi" | "kimi-current" => {
            let newest = if agent == "kimi-current" {
                "-printf '%T@ %f\\n' | sort -n | tail -n 1 | sed 's/^[^ ]* //'"
            } else {
                "-printf '%f\\n'"
            };
            format!(
                "{home}; index=\"$home/workspaces.json\"; test -f \"$index\" || exit 0; workspace=$(tr -d '\\n' < \"$index\" | sed 's/\"\\(wd_[a-z0-9._-]*_[0-9a-f]\\{{12\\}}\\)\"[[:space:]]*:/\\n\"\\1\":/g; s/\"root\"[[:space:]]*:[[:space:]]*/\"root\":/g' | grep -F -- {} | sed -n {} | head -n 1); sessions=\"$home/sessions/$workspace\"; test -n \"$workspace\" && test -d \"$sessions\" || exit 0; find \"$sessions\" -mindepth 1 -maxdepth 1 -type d {newest}",
                posix_quote(&format!("\"root\":{cwd}")),
                posix_quote(r#"s/^"\(wd_[a-z0-9._-]*_[0-9a-f]\{12\}\)"[[:space:]]*:.*/\1/p"#),
            )
        }
        _ => return Ok(HashSet::new()),
    };
    Ok(ssh_text(root, &script)?
        .lines()
        .filter(|id| is_provider_session_id(id))
        .map(str::to_owned)
        .collect())
}

enum RemoteSessionState {
    Missing,
    Marker,
    Ready,
}

fn ssh_native_session_state(
    root: &SshRoot,
    agent: &str,
    account: Option<&str>,
    id: &str,
) -> Result<RemoteSessionState, String> {
    if !is_provider_session_id(id) {
        return Ok(RemoteSessionState::Missing);
    }
    let home = ssh_provider_home(agent, account)?;
    let script = match agent {
        "claude" => format!(
            "{home}; file=$(find -H \"$home/projects\" -type f -name {} -print -quit 2>/dev/null); if test -z \"$file\"; then printf 0; elif grep -m 1 -E -q -- '\"type\"[[:space:]]*:[[:space:]]*\"(user|assistant|system)\"' \"$file\"; then printf 2; else printf 1; fi",
            posix_quote(&format!("{id}.jsonl")),
        ),
        "qwen" => format!(
            "{home}; find \"$home/projects\" -type f -path {} -print -quit 2>/dev/null | grep -q . && printf 1 || printf 0",
            posix_quote(&format!("*/chats/{id}.jsonl")),
        ),
        // A rollout holds a conversation once a turn starts, or in older ones, once the assistant replies.
        "codex" => format!(
            "{home}; file=$(find \"$home/sessions\" -type f -name {} -print -quit 2>/dev/null); test -n \"$file\" && grep -m 1 -E -q '\"type\":\"turn_context\"|\"role\":\"assistant\"' \"$file\" && printf 1 || printf 0",
            posix_quote(&format!("rollout-*-{id}.jsonl")),
        ),
        _ => return Ok(RemoteSessionState::Missing),
    };
    match ssh_text(root, &script)?.as_str() {
        "0" => Ok(RemoteSessionState::Missing),
        "1" if agent == "claude" => Ok(RemoteSessionState::Marker),
        "1" | "2" => Ok(RemoteSessionState::Ready),
        _ => Err("Could not inspect the remote session".into()),
    }
}

fn load_codex_server<R: Runtime>(app: &AppHandle<R>) -> Result<CodexServer, String> {
    let endpoint = if cfg!(unix) {
        let home = std::env::var_os("CODEX_HOME")
            .filter(|home| !home.is_empty())
            .map(PathBuf::from)
            .map(|home| home.canonicalize().map_err(|error| error.to_string()))
            .unwrap_or_else(|| {
                app.path()
                    .home_dir()
                    .map(|home| home.join(".codex"))
                    .map_err(|error| error.to_string())
            })?;
        format!(
            "unix://{}",
            path_text(&home.join("app-server-control/app-server-control.sock"))
        )
    } else {
        String::new()
    };
    Ok(CodexServer(Mutex::new(CodexServerState {
        home: None,
        child: None,
        endpoint,
    })))
}

fn write_atomic(path: &Path, contents: &[u8]) -> Result<(), String> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    }
    AtomicFile::new(path, AllowOverwrite)
        .write(|file| file.write_all(contents))
        .map_err(|error| error.to_string())
}

fn update_roots<R: Runtime>(
    app: &AppHandle<R>,
    roots: &Roots,
    update: impl FnOnce(&mut HashMap<String, WorkspaceRoot>),
) -> Result<(), String> {
    let path = roots_path(app)?;
    let mut roots = roots.0.lock().map_err(|error| error.to_string())?;
    // A second copy of Lite writes this same file — a shell session inside Lite that launches the app
    // is enough to make two. Writing this process's map alone would drop every grant the other one has
    // made since startup, and the sessions holding them would be told their folder is no longer theirs.
    // So the change is made against the file rather than against the map this copy loaded at startup,
    // and only the one grant it is adding or removing goes with it: re-asserting the rest would hand
    // back the grants another copy has since revoked, which is the opposite of closing a session.
    let mut next = read_roots(&path);
    update(&mut next);
    write_atomic(
        &path,
        &serde_json::to_vec(&next).map_err(|error| error.to_string())?,
    )?;
    *roots = next;
    Ok(())
}

fn update_provider_session<R: Runtime>(
    app: &AppHandle<R>,
    sessions: &ProviderSessions,
    session_id: &str,
    provider_session_id: Option<String>,
) -> Result<bool, String> {
    uuid::Uuid::parse_str(session_id).map_err(|_| "Invalid session ID")?;
    let directory = provider_sessions_path(app)?;
    let path = directory.join(session_id);
    let mut sessions = sessions.0.lock().map_err(|error| error.to_string())?;
    if let Some(provider_session_id) = provider_session_id {
        if !is_provider_session_id(&provider_session_id) {
            return Err("Invalid provider session ID".into());
        }
        if let Some(existing) = sessions.get(session_id)
            && existing == &provider_session_id
        {
            return Ok(true);
        }
        // Claiming under the lock lets concurrent discoveries run without one stealing the other's session.
        if sessions
            .iter()
            .any(|(owner, claimed)| owner != session_id && claimed == &provider_session_id)
        {
            return Ok(false);
        }
        write_atomic(&path, provider_session_id.as_bytes())?;
        sessions.insert(session_id.to_owned(), provider_session_id);
    } else {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
        sessions.remove(session_id);
    }
    Ok(true)
}

fn grant_directory<R: Runtime>(
    app: &AppHandle<R>,
    roots: &Roots,
    path: PathBuf,
    root_id: Option<String>,
) -> Result<DirectoryGrant, String> {
    let path = fs::canonicalize(path).map_err(|error| error.to_string())?;
    let id = root_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    update_roots(app, roots, |roots| {
        roots.insert(id.clone(), WorkspaceRoot::Local(path.clone()));
    })?;
    Ok(DirectoryGrant {
        id,
        path: path_text(&path),
        host: None,
    })
}

async fn grant_ssh_directory<R: Runtime>(
    app: &AppHandle<R>,
    roots: &Roots,
    host: String,
    script: String,
    root_id: Option<String>,
) -> Result<DirectoryGrant, String> {
    let probe = SshRoot {
        host: host.clone(),
        path: String::new(),
    };
    let path = tauri::async_runtime::spawn_blocking(move || ssh_text(&probe, &script))
        .await
        .map_err(|error| error.to_string())??;
    if !path.starts_with('/') {
        return Err("The SSH server did not return an absolute folder path".into());
    }
    let id = root_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    update_roots(app, roots, |roots| {
        roots.insert(
            id.clone(),
            WorkspaceRoot::Ssh(SshRoot {
                host: host.clone(),
                path: path.clone(),
            }),
        );
    })?;
    Ok(DirectoryGrant {
        id,
        path,
        host: Some(host),
    })
}

fn default_directory_path<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    let path = last_directory_path(app)
        .and_then(|path| fs::read_to_string(path).map_err(|error| error.to_string()))
        .ok()
        .map(PathBuf::from)?;
    path.is_dir().then_some(path)
}

fn typed_path<R: Runtime>(app: &AppHandle<R>, path: &str) -> Result<PathBuf, String> {
    let path = match path.trim().strip_prefix('~') {
        Some(rest) => app
            .path()
            .home_dir()
            .map_err(|error| error.to_string())?
            .join(rest.trim_start_matches(['/', '\\'])),
        None => PathBuf::from(path.trim()),
    };
    if path.is_absolute() {
        Ok(path)
    } else {
        std::env::current_dir()
            .map(|current| current.join(path))
            .map_err(|error| error.to_string())
    }
}

#[cfg(unix)]
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(windows)]
fn shell_quote(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\\\""))
}

// Files dropped on a terminal are pasted as the platform's terminal pastes them: quoted on Windows,
// and elsewhere with each shell special escaped, as Terminal does. Claude Code reads an image path
// back from that escaped form but not from a single-quoted one holding an apostrophe. A path with a
// control character is ignored: no quoting carries a newline or an escape through a paste, and an
// escape could end a bracketed paste early and type the rest of the name as input.
#[tauri::command]
fn quote_dropped_paths(paths: Vec<String>) -> String {
    let quote = |path: &String| {
        if cfg!(windows) {
            return format!("{} ", shell_quote(path));
        }
        let mut escaped = String::with_capacity(path.len());
        for character in path.chars() {
            if !character.is_alphanumeric() && !"_/.,:@%+=-".contains(character) {
                escaped.push('\\');
            }
            escaped.push(character);
        }
        escaped.push(' ');
        escaped
    };
    paths
        .iter()
        .filter(|path| !path.chars().any(char::is_control))
        .map(quote)
        .collect()
}

fn provider_home_parts(agent: &str) -> Option<(&'static str, &'static str)> {
    match agent {
        "claude" => Some(("CLAUDE_CONFIG_DIR", ".claude")),
        "codex" => Some(("CODEX_HOME", ".codex")),
        "gemini" => Some(("ANTIGRAVITY_GEMINI_DIR", ".gemini")),
        "kimi" => Some(("KIMI_CODE_HOME", ".kimi-code")),
        "qwen" => Some(("QWEN_HOME", ".qwen")),
        _ => None,
    }
}

fn provider_home<R: Runtime>(
    app: &AppHandle<R>,
    agent: &str,
    account: Option<&str>,
) -> Result<PathBuf, String> {
    let (variable, fallback) = provider_home_parts(agent).ok_or("Unknown session type")?;
    if let Some(account) = account {
        let folder = account_folder(agent, account)?;
        return app
            .path()
            .home_dir()
            .map(|home| home.join(folder))
            .map_err(|error| error.to_string());
    }
    std::env::var_os(variable)
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .map_or_else(
            || {
                app.path()
                    .home_dir()
                    .map(|home| home.join(fallback))
                    .map_err(|error| error.to_string())
            },
            Ok,
        )
}

// Account names become folder names both locally and inside quoted SSH commands.
fn account_folder(agent: &str, account: &str) -> Result<String, String> {
    if !matches!(agent, "codex" | "claude" | "gemini") {
        return Err("This provider does not support named accounts".into());
    }
    let mut characters = account.chars();
    if account.len() <= 32
        && characters
            .next()
            .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
        && characters.all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || "-_".contains(character)
        })
    {
        Ok(format!(".{agent}-{account}"))
    } else {
        Err("An account name uses lowercase letters, digits, - and _".into())
    }
}

// Codex writes settings through its active native profile. An existing account's base config
// stays in place underneath it, including its sign-in restrictions and provider configuration.
const ACCOUNT_PROFILE: &str = "lite-accounts";
const ACCOUNT_PROFILE_FILE: &str = "lite-accounts.config.toml";
const ACCOUNT_BINDINGS: &[&str] = &[
    "forced_chatgpt_workspace_id",
    "forced_login_method",
    "profile",
    "model_provider",
    "model_catalog_json",
    "openai_base_url",
    "chatgpt_base_url",
    "cli_auth_credentials_store",
];

// Only portable preferences seed a new profile. The provider owns all credentials and routing.
const MEMORY_MODEL_KEYS: [&str; 2] = ["extract_model", "consolidation_model"];
const CODEX_PERMISSIONS: &[&str] = &[
    "approval_policy",
    "approvals_reviewer",
    "sandbox_mode",
    "sandbox_workspace_write",
    "default_permissions",
    "permissions",
    "projects",
    "memories",
];

fn shared_entries(agent: &str) -> &'static [&'static str] {
    match agent {
        "claude" => &[
            "settings.json",
            "CLAUDE.md",
            "rules",
            "keybindings.json",
            "agents",
            "commands",
            "skills",
            "output-styles",
            "plugins",
            "projects",
            "history.jsonl",
            "file-history",
            "plans",
            "todos",
        ],
        "codex" => &[
            ACCOUNT_PROFILE_FILE,
            "AGENTS.md",
            "AGENTS.override.md",
            "rules",
            "skills",
            "agents",
            "themes",
            "prompts",
        ],
        "gemini" => &[
            "config",
            "antigravity-cli/settings.json",
            "antigravity-cli/keybindings.json",
            "antigravity-cli/themes",
            "antigravity-cli/conversations",
            "antigravity-cli/brain",
            "antigravity-cli/history.jsonl",
            "antigravity-cli/annotations",
            "antigravity-cli/implicit",
            "antigravity-cli/knowledge",
            "antigravity-cli/memories",
            "antigravity-cli/computer_knowledge",
            "antigravity-cli/media_cas",
        ],
        _ => &[],
    }
}

fn prepare_account_home<R: Runtime>(
    app: &AppHandle<R>,
    agent: &str,
    account: &str,
) -> Result<PathBuf, String> {
    let home = provider_home(app, agent, Some(account))?;
    let shared = provider_home(app, agent, None)?;
    fs::create_dir_all(&home).map_err(|error| error.to_string())?;
    let codex = agent == "codex";
    if codex {
        fs::create_dir_all(&shared).map_err(|e| e.to_string())?;
        if home.canonicalize().ok() == shared.canonicalize().ok() {
            return Err("The default and named Codex homes are the same directory".into());
        }
    }
    for &name in shared_entries(agent) {
        let link = home.join(name);
        let mut source = shared.join(name);
        let directory = codex && name != ACCOUNT_PROFILE_FILE && !name.ends_with(".md");
        if name == ACCOUNT_PROFILE_FILE {
            let Some(profile) = codex_profile_source(&shared)? else {
                if link.is_symlink()
                    && let Err(e) = fs::remove_file(&link)
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    return Err(e.to_string());
                }
                continue;
            };
            source = profile;
        } else if directory {
            fs::create_dir_all(&source).map_err(|e| e.to_string())?;
        }
        if let Some(parent) = link.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        if fs::symlink_metadata(&link).is_ok() {
            // Only the Lite-specific profile may change target when the default gains an account binding.
            // Existing instructions, agents and skills keep their customizations as they do for Claude.
            if name == "rules" && codex && link.canonicalize().ok() != source.canonicalize().ok() {
                let backup = home.join(format!(
                    "rules.before-lite-sharing-{}",
                    uuid::Uuid::new_v4()
                ));
                if let Err(error) = fs::rename(&link, backup)
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    return Err(error.to_string());
                }
            } else if name == ACCOUNT_PROFILE_FILE
                && fs::read_link(&link).is_ok_and(|p| p != source)
                && (source.canonicalize().is_err()
                    || link.canonicalize().ok() != source.canonicalize().ok())
            {
                if let Err(error) = fs::remove_file(&link)
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    return Err(error.to_string());
                }
            } else {
                continue;
            }
        }
        if !codex && !source.exists() {
            continue;
        }
        #[cfg(unix)]
        let result = std::os::unix::fs::symlink(&source, &link);
        #[cfg(windows)]
        let result = if directory || source.is_dir() {
            junction::create(&source, &link)
        } else {
            std::os::windows::fs::symlink_file(&source, &link).or_else(|e| {
                if name != ACCOUNT_PROFILE_FILE && source.is_file() {
                    fs::hard_link(&source, &link).or(Err(e))
                } else {
                    Err(e)
                }
            })
        };
        if let Err(e) = result
            && codex
            && e.kind() != std::io::ErrorKind::AlreadyExists
        {
            #[cfg(windows)]
            if e.raw_os_error() == Some(1314) {
                continue;
            }
            return Err(format!("Could not share {}: {e}", source.display()));
        }
    }
    Ok(home)
}

// A portable base can be edited directly. A bound base seeds a separate profile once, so Codex
// never enforces another sign-in's workspace or sends its model to another provider.
fn codex_profile_source(shared: &Path) -> Result<Option<PathBuf>, String> {
    let profile = shared.join(ACCOUNT_PROFILE_FILE);
    let base = shared.join("config.toml");
    let path = if profile.is_file() { &profile } else { &base };
    if !path.exists() {
        return Ok(Some(base));
    }
    let mut contents = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_end(&mut contents))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if contents.len() > MAX_FILE_BYTES as usize {
        return Ok((path == &base).then_some(profile));
    }
    let Some(mut doc) = std::str::from_utf8(&contents)
        .ok()
        .and_then(|s| s.parse::<toml_edit::DocumentMut>().ok())
    else {
        return Ok((path == &base).then_some(profile));
    };
    let bound = ACCOUNT_BINDINGS.iter().any(|&key| {
        doc.get(key)
            .is_some_and(|value| key != "model_provider" || value.as_str() != Some("openai"))
    });
    if !bound {
        return Ok(Some(path.clone()));
    }
    if path == &profile {
        return Ok(None);
    }
    doc.as_table_mut()
        .retain(|key, _| CODEX_PERMISSIONS.contains(&key));
    if let Some(memory) = doc
        .get_mut("memories")
        .and_then(toml_edit::Item::as_table_like_mut)
    {
        for key in MEMORY_MODEL_KEYS {
            memory.remove(key);
        }
    }
    match AtomicFile::new(&profile, atomicwrites::DisallowOverwrite)
        .write(|file| file.write_all(doc.to_string().as_bytes()))
    {
        Ok(()) => Ok(Some(profile)),
        Err(atomicwrites::Error::Internal(e)) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            Ok(Some(profile))
        }
        Err(e) => Err(e.to_string()),
    }
}

// Claude's global config holds MCP servers and cached plan usage alongside unrelated project history.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ClaudeConfig {
    mcp_servers: serde_json::Value,
    oauth_account: serde_json::Value,
    cached_usage_utilization: serde_json::Value,
}

fn claude_global_config<R: Runtime>(
    app: &AppHandle<R>,
    account: Option<&str>,
) -> Option<(PathBuf, ClaudeConfig)> {
    let directory = if account.is_some() {
        provider_home(app, "claude", account).ok()?
    } else {
        std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|home| !home.is_empty())
            .map(PathBuf::from)
            .or_else(|| app.path().home_dir().ok())?
    };
    let path = directory.join(".claude.json");
    let config = serde_json::from_reader(BufReader::new(fs::File::open(&path).ok()?)).ok()?;
    Some((path, config))
}

// Claude's account cache carries its weekly meters: the account's own week, which the new-session dialog
// shows before any session reports, and a model's week, such as Fable's, which the status line omits.
fn claude_week(config: &ClaudeConfig, model: Option<&str>) -> Option<UsageWindow> {
    let cache = &config.cached_usage_utilization;
    if cache["accountUuid"].as_str()? != config.oauth_account["accountUuid"].as_str()? {
        return None;
    }
    let limit = cache
        .pointer("/utilization/limits")?
        .as_array()?
        .iter()
        .find(|limit| {
            limit["kind"]
                == if model.is_some() {
                    "weekly_scoped"
                } else {
                    "weekly_all"
                }
                && limit["scope"]["model"]["display_name"].as_str() == model
        })?;
    let used_percent = limit["percent"].as_f64()?;
    // The cache stamps an hour's reset a fraction of a second early ("00:59:59.815"), where the status line
    // gives the hour itself, so it rounds to the nearest second to land on the same minute.
    let resets_at = limit["resets_at"]
        .as_str()
        .and_then(|reset| chrono::DateTime::parse_from_rfc3339(reset).ok())
        .and_then(|reset| ((reset.timestamp_millis() + 500) / 1000).try_into().ok());
    Some(UsageWindow {
        label: model.map_or_else(|| "Week".into(), |model| format!("{model} · Week")),
        used_percent,
        resets_at,
        window_minutes: Some(10080),
    })
}

// A Claude started from a shell has no status line to report its context, so the newest main-thread
// response in its transcript does. Claude names each running process's conversation in a file per pid,
// under the config folder that process's own environment chose.
fn claude_shell_context<R: Runtime>(
    app: &AppHandle<R>,
    processes: &[sysinfo::Pid],
) -> Option<UsageSnapshot> {
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(processes),
        true,
        ProcessRefreshKind::nothing()
            .with_environ(UpdateKind::OnlyIfNotSet)
            .without_tasks(),
    );
    let (home, id) = processes.iter().find_map(|pid| {
        let home = system
            .process(*pid)?
            .environ()
            .iter()
            .find_map(|variable| {
                variable
                    .to_str()?
                    .strip_prefix("CLAUDE_CONFIG_DIR=")
                    .filter(|home| !home.is_empty())
                    .map(PathBuf::from)
            })
            .or_else(|| provider_home(app, "claude", None).ok())?;
        let bytes = fs::read(home.join("sessions").join(format!("{pid}.json"))).ok()?;
        let process: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        let id = uuid::Uuid::parse_str(process.get("sessionId")?.as_str()?).ok()?;
        Some((home, id))
    })?;
    let path = fs::read_dir(home.join("projects"))
        .ok()?
        .flatten()
        .map(|project| project.path().join(format!("{id}.jsonl")))
        .find(|path| path.is_file())?;
    file_tail(&path)?
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find_map(|record| {
            if record["type"] != "assistant" || record["isSidechain"] == true {
                return None;
            }
            let message = &record["message"];
            let tokens = [
                "input_tokens",
                "cache_creation_input_tokens",
                "cache_read_input_tokens",
                "output_tokens",
            ]
            .iter()
            .filter_map(|key| message["usage"][key].as_u64())
            .sum();
            (tokens > 0).then(|| UsageSnapshot {
                model: message["model"].as_str().map(str::to_owned),
                context_tokens: Some(tokens),
                ..UsageSnapshot::default()
            })
        })
}

fn claude_transcript_has_messages(path: &Path) -> bool {
    fs::File::open(path)
        .map(|file| BufReader::new(file).lines().map_while(Result::ok))
        .into_iter()
        .flatten()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(&line).ok())
        .any(|record| {
            matches!(
                record.get("type").and_then(serde_json::Value::as_str),
                Some("user" | "assistant" | "system")
            )
        })
}

// The id to launch and whether it names a conversation to resume. The status line records the one the
// tab last showed, which a `/resume` changes; a tab that has reported none, or one that is not `free`
// for it to take, keeps the id it was given.
fn claude_launch_id<R: Runtime>(
    app: &AppHandle<R>,
    account: Option<&str>,
    session_id: &str,
    known: Option<&str>,
    free: impl Fn(&str) -> bool,
) -> (String, bool) {
    let reported = usage_directory(app, "claude", account)
        .ok()
        .and_then(|directory| fs::read(directory.join(format!("usage-{session_id}.json"))).ok())
        .and_then(|usage| serde_json::from_slice::<UsageSnapshot>(&usage).ok())
        .and_then(|usage| usage.conversation)
        .filter(|id| uuid::Uuid::parse_str(id).is_ok() && free(id));
    let projects: Vec<PathBuf> = provider_home(app, "claude", account)
        .ok()
        .and_then(|home| fs::read_dir(home.join("projects")).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|project| project.path())
        .collect();
    let transcript = |id: &str| {
        projects
            .iter()
            .map(|project| project.join(format!("{id}.jsonl")))
            .find(|path| path.is_file())
    };
    let known = known.unwrap_or(session_id);
    for id in reported.iter().map(String::as_str).chain([known]) {
        if transcript(id).is_some_and(|path| claude_transcript_has_messages(&path)) {
            return (id.to_owned(), true);
        }
    }
    // An id whose transcript holds no message is taken, so a new conversation needs another.
    match transcript(known) {
        Some(_) => (uuid::Uuid::new_v4().to_string(), false),
        None => (known.to_owned(), false),
    }
}

// Claude's newest status-line report of each account-wide limit, the five hours and the week, with when it
// was written, across every session that reported for this account.
fn claude_reports(directory: &Path) -> [Option<(SystemTime, UsageWindow)>; 2] {
    let mut latest = [None, None];
    let Ok(entries) = fs::read_dir(directory) else {
        return latest;
    };
    for (modified, window) in entries
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with("usage-") && name.ends_with(".json"))
        })
        .filter_map(|entry| {
            let modified = entry.metadata().ok()?.modified().ok()?;
            let snapshot: UsageSnapshot =
                serde_json::from_slice(&fs::read(entry.path()).ok()?).ok()?;
            Some((modified, snapshot.windows))
        })
        .flat_map(|(modified, windows)| windows.into_iter().map(move |window| (modified, window)))
    {
        let index = match window.window_minutes {
            Some(300) => 0,
            Some(10080) => 1,
            _ => continue,
        };
        if latest[index]
            .as_ref()
            .is_none_or(|(current, _)| modified > *current)
        {
            latest[index] = Some((modified, window));
        }
    }
    latest
}

fn wait_with_timeout(
    child: &mut std::process::Child,
    limit: Duration,
) -> Option<std::process::ExitStatus> {
    let started = Instant::now();
    loop {
        match child.try_wait().ok()? {
            Some(status) => return Some(status),
            None if started.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => thread::sleep(Duration::from_millis(25)),
        }
    }
}

fn cached_account<T: Clone + Default>(
    cache: &Mutex<BTreeMap<Option<String>, (Instant, SystemTime, T)>>,
    account: Option<&str>,
    fresh: bool,
    newer_than: Option<SystemTime>,
    fetch: impl FnOnce() -> Option<T>,
) -> T {
    let key = account.map(str::to_owned);
    if let Ok(mut map) = cache.lock() {
        if let Some(since) = newer_than {
            return map
                .get(&key)
                .filter(|(_, fetched, _)| *fetched > since)
                .map(|(_, _, value)| value.clone())
                .unwrap_or_default();
        }
        if !fresh
            && let Some((at, _, value)) = map.get(&key)
            && at.elapsed() < Duration::from_secs(60)
        {
            return value.clone();
        }
        let prev = map
            .get(&key)
            .map(|(_, fetched, value)| (*fetched, value.clone()))
            .unwrap_or((SystemTime::UNIX_EPOCH, T::default()));
        map.insert(key.clone(), (Instant::now(), prev.0, prev.1));
    }
    let Some(value) = fetch() else {
        return T::default();
    };
    if let Ok(mut map) = cache.lock() {
        map.insert(key, (Instant::now(), SystemTime::now(), value.clone()));
    }
    value
}

// Claude refreshes its account cache only when something asks for plan usage, as `/usage` does, so between
// asks a model's week stands still however much of it is used. Lite asks through the CLI's own control
// request, at most once a minute for an account: Claude answers a sooner ask from the same cache, and an
// ask that fails leaves the cache as old as it was. No turn runs, so hooks, MCP servers and a transcript
// stay out of it, and only an account that is signed in has plan usage to ask about.
fn refresh_claude_usage<R: Runtime>(app: &AppHandle<R>, account: Option<&str>, fresh: bool) {
    static ASKED: Mutex<BTreeMap<Option<String>, (Instant, SystemTime, ())>> =
        Mutex::new(BTreeMap::new());
    cached_account(&ASKED, account, fresh, None, || {
        let (_, config) = claude_global_config(app, account)?;
        config.oauth_account["accountUuid"].as_str()?;
        let mut child = agent_cli(app, "claude", account)?
            .args(["-p", "--verbose", "--strict-mcp-config"])
            .args([
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
            ])
            .args([
                "--no-session-persistence",
                "--settings",
                r#"{"disableAllHooks":true}"#,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .ok()?;
        // Claude answers what it has read once its input ends, then exits.
        let request = r#"{"type":"control_request","request_id":"lite","request":{"subtype":"get_usage","skip_behaviors":true}}"#;
        let _ = writeln!(child.stdin.take()?, "{request}");
        wait_with_timeout(&mut child, Duration::from_secs(5)).map(|_| ())
    });
}

// Claude's account-wide limits, for the usage panel and the new-session dialog alike: the five hours and
// the week, then a model's week. Lite's newest status-line report and Claude's own cache each go stale
// while the other is refreshed, so the newer week wins.
fn claude_limits<R: Runtime>(app: &AppHandle<R>, account: Option<&str>) -> Vec<UsageWindow> {
    let cache = claude_global_config(app, account);
    let cached = |model| {
        let (_, config) = cache.as_ref()?;
        let fetched = config.cached_usage_utilization["fetchedAtMs"].as_u64()?;
        Some((
            SystemTime::UNIX_EPOCH + Duration::from_millis(fetched),
            claude_week(config, model)?,
        ))
    };
    let [five_hours, week] = usage_directory(app, "claude", account)
        .map(|directory| claude_reports(&directory))
        .unwrap_or_default();
    let week = week
        .into_iter()
        .chain(cached(None))
        .max_by_key(|(written, _)| *written);
    five_hours
        .into_iter()
        .chain(week)
        .chain(cached(Some("Fable")))
        .map(|(_, window)| window)
        .collect()
}

// Each named account's sessions report into a folder of its own so accounts and harnesses never mix.
fn usage_directory<R: Runtime>(
    app: &AppHandle<R>,
    agent: &str,
    account: Option<&str>,
) -> Result<PathBuf, String> {
    let directory = app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?;
    match account {
        Some(account) => Ok(directory
            .join("accounts")
            .join(account_folder(agent, account)?)),
        None => Ok(directory),
    }
}

fn claude_settings<R: Runtime>(
    app: &AppHandle<R>,
    account: Option<&str>,
    session_id: &str,
    run_id: &str,
) -> Result<PathBuf, String> {
    let directory = app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?;
    let settings_path = directory.join(format!("claude-{session_id}.json"));
    let usage_directory = usage_directory(app, "claude", account)?;
    fs::create_dir_all(&usage_directory).map_err(|error| error.to_string())?;
    let usage_path = usage_directory.join(format!("usage-{session_id}.json"));
    let activity_directory = directory.join(format!("activity-{session_id}"));
    if activity_directory.exists() {
        fs::remove_dir_all(&activity_directory).map_err(|error| error.to_string())?;
    }
    let activity_path = activity_directory.join(run_id);
    fs::create_dir_all(&activity_path).map_err(|error| error.to_string())?;
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let status = format!(
        "{} --claude-statusline {} {}",
        shell_quote(&path_text(&executable)),
        shell_quote(&path_text(&usage_path)),
        shell_quote(&path_text(&activity_path))
    );
    let activity = format!(
        "{} --claude-activity {}",
        shell_quote(&path_text(&executable)),
        shell_quote(&path_text(&activity_path))
    );
    write_atomic(
        &settings_path,
        serde_json::json!({
            "preferredNotifChannel": "iterm2",
            "statusLine": { "type": "command", "command": status, "refreshInterval": 1 },
            "hooks": {
                "SubagentStart": [{ "hooks": [{ "type": "command", "command": activity }] }],
                "SubagentStop": [{ "hooks": [{ "type": "command", "command": activity }] }]
            }
        })
        .to_string()
        .as_bytes(),
    )?;
    Ok(settings_path)
}

fn activity_key(input: &serde_json::Value) -> Option<&str> {
    input
        .get("agent_id")
        .and_then(serde_json::Value::as_str)
        .filter(|value| {
            value.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
            })
        })
}

pub fn capture_claude_activity(path: &str) -> Result<(), String> {
    let input: serde_json::Value =
        serde_json::from_reader(std::io::stdin()).map_err(|error| error.to_string())?;
    let directory = Path::new(path);
    if !directory.is_dir() {
        return Ok(());
    }
    let event = input
        .get("hook_event_name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    match event {
        "SubagentStart" => {
            if let Some(key) = activity_key(&input) {
                fs::write(directory.join(key), []).map_err(|error| error.to_string())?;
            }
        }
        "SubagentStop" => {
            if let Some(key) = activity_key(&input)
                && let Err(error) = fs::remove_file(directory.join(key))
                && error.kind() != std::io::ErrorKind::NotFound
            {
                return Err(error.to_string());
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn capture_claude_status(path: &str, activity_path: &str) -> Result<(), String> {
    let input: serde_json::Value =
        serde_json::from_reader(std::io::stdin()).map_err(|error| error.to_string())?;
    let snapshot = write_usage_snapshot(&input, path, true)?;
    let working = fs::read_dir(activity_path).is_ok_and(|mut entries| entries.next().is_some());
    let activity = if working { "working" } else { "idle" };
    if let Some(percent) = snapshot.context_used_percent {
        println!("\x1b]6973;lite-{activity}\x07Lite · {percent:.0}% context");
    } else {
        println!("\x1b]6973;lite-{activity}\x07Lite");
    }
    Ok(())
}

fn antigravity_quota_window(
    key: &str,
    entry: &serde_json::Value,
    resets_at: Option<u64>,
) -> Option<UsageWindow> {
    let remaining = entry["remaining_fraction"]
        .as_f64()
        .filter(|_| entry["disabled"] != true)?;
    let (family, window) = key.rsplit_once('-').unwrap_or((key, ""));
    let family = match family {
        "3p" => "Claude and GPT".into(),
        "gemini" => "Gemini".into(),
        // A model's own limit, such as "gemini-argon-wtu-weekly", reads as "Gemini argon".
        other => other
            .trim_end_matches("-wtu")
            .replacen("gemini", "Gemini", 1)
            .replace('-', " "),
    };
    Some(UsageWindow {
        label: format!("{family} · {}", window.replace("weekly", "Week")),
        used_percent: (1.0 - remaining) * 100.0,
        resets_at,
        window_minutes: None,
    })
}

// Claude's status line and Antigravity's title command share the model and context fields, so one
// writer keeps the snapshot `read_usage` serves for both.
fn write_usage_snapshot(
    input: &serde_json::Value,
    path: &str,
    claude: bool,
) -> Result<UsageSnapshot, String> {
    let context = input
        .get("context_window")
        .unwrap_or(&serde_json::Value::Null);
    let input_tokens = context
        .get("total_input_tokens")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let output_tokens = context
        .get("total_output_tokens")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let mut windows = Vec::new();
    for (key, minutes) in [("five_hour", 300), ("seven_day", 10080)] {
        if let Some(window) = input.get("rate_limits").and_then(|limits| limits.get(key))
            && let Some(used_percent) = window
                .get("used_percentage")
                .and_then(serde_json::Value::as_f64)
        {
            windows.push(UsageWindow {
                label: limit_label(Some(minutes)),
                used_percent,
                resets_at: window.get("resets_at").and_then(serde_json::Value::as_u64),
                window_minutes: Some(minutes),
            });
        }
    }
    // Antigravity reports each account quota as the fraction left and when it refills, keyed by model
    // family and window ("gemini-5h", "3p-weekly"). It carries no window length, which keeps it out of
    // Claude's account-wide merge.
    if let Some(quota) = input.get("quota").and_then(serde_json::Value::as_object) {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs());
        // Keys sort Claude and GPT before Gemini, so the reversed order leads with Gemini's limits.
        for (key, entry) in quota.iter().rev() {
            let resets_at = entry["reset_in_seconds"].as_u64().map(|s| now + s);
            if let Some(window) = antigravity_quota_window(key, entry, resets_at) {
                windows.push(window);
            }
        }
    }
    // Claude Code and Antigravity measure `used_percentage` against their auto-compact ceiling,
    // which they do not report, so the share of the whole window comes from the tokens, and its
    // two shares place the compaction. Antigravity's `total_input_tokens` already holds the full
    // prompt context (including prior responses) while `total_output_tokens` accumulates across turns.
    let reported = context
        .get("used_percentage")
        .and_then(serde_json::Value::as_f64);
    let window = context
        .get("context_window_size")
        .and_then(serde_json::Value::as_u64)
        .filter(|&window| window > 0);
    let share = |tokens: u64| window.map(|window| tokens as f64 / window as f64 * 100.0);
    let context_tokens = if claude {
        input_tokens + output_tokens
    } else {
        input_tokens
    };
    // Claude reports an effort level only for models that take one, and thinking for every model.
    let thinking = input
        .pointer("/thinking/enabled")
        .and_then(serde_json::Value::as_bool);
    let snapshot = UsageSnapshot {
        identity: input
            .get("email")
            .and_then(serde_json::Value::as_str)
            .filter(|email| !email.is_empty())
            .map(|email| AccountIdentity {
                email: Some(email.to_owned()),
                organization: None,
                plan: input
                    .get("plan_tier")
                    .and_then(serde_json::Value::as_str)
                    .filter(|plan| !plan.is_empty())
                    .map(str::to_owned),
            }),
        model: input
            .pointer("/model/display_name")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        reasoning: match thinking {
            Some(false) => Some("off".into()),
            _ => input
                .pointer("/effort/level")
                .or_else(|| input.pointer("/model/effort"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .or_else(|| thinking.map(|_| "on".into())),
        },
        service_tier: if input["fast_mode"] == true {
            Some("Fast".into())
        } else {
            input["service_tier"]
                .as_str()
                .or_else(|| context["current_usage"]["service_tier"].as_str())
                .map(str::to_owned)
        },
        context_used_percent: reported.map(|reported| share(context_tokens).unwrap_or(reported)),
        context_window: window,
        context_tokens: Some(context_tokens),
        context_compact_percent: reported
            .filter(|&reported| reported > 0.0)
            .zip(share(input_tokens))
            .and_then(|(reported, whole)| {
                (whole > 0.0 && whole.round() < reported.round()).then(|| whole / reported * 100.0)
            }),
        cost_usd: input
            .pointer("/cost/total_cost_usd")
            .or_else(|| input.pointer("/cost/total_usd"))
            .and_then(serde_json::Value::as_f64),
        banked_resets: input
            .pointer("/banked_resets/total_remaining")
            .and_then(serde_json::Value::as_u64)
            .filter(|&held| held > 0),
        // Antigravity dates only the reset that expires first.
        banked_reset_expiries: input
            .pointer("/banked_resets/soonest_expire_time")
            .and_then(serde_json::Value::as_str)
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.timestamp().try_into().ok())
            .into_iter()
            .collect(),
        windows,
        conversation: input
            .get("session_id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        ..UsageSnapshot::default()
    };
    let usage = serde_json::to_vec(&snapshot).map_err(|error| error.to_string())?;
    if !fs::read(path).is_ok_and(|current| current == usage) {
        write_atomic(Path::new(path), &usage)?;
    }
    Ok(snapshot)
}

// Antigravity sends its active conversation and context to its per-session title command. Both reach
// Lite even when the terminal is in the background, without reading the CLI's account or history. The
// title goes out before the snapshot is written because resume depends on it, and a session launched
// without a snapshot path keeps its title.
pub fn antigravity_title() -> Result<(), String> {
    let input: serde_json::Value =
        serde_json::from_reader(std::io::stdin()).map_err(|error| error.to_string())?;
    let active = input["task_count"].as_u64().unwrap_or(0) > 0
        || input["subagents"]
            .as_array()
            .is_some_and(|s| s.iter().any(|item| item["status"] == "running"))
        || matches!(input["agent_state"].as_str(), Some("working" | "tool_use"));
    let waiting = input["tool_confirmation_pending"] == true
        || input["agent_state"].as_str() == Some("reviewing");
    let state = if active && !waiting {
        "working"
    } else {
        "idle"
    };
    let id = input["conversation_id"]
        .as_str()
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        .unwrap_or_default();
    let title = input["conversation_title"].as_str().unwrap_or_default();
    println!("lite-agy:{id} | {state} | {title}");
    std::env::var("LITE_USAGE_PATH").map_or(Ok(()), |path| {
        write_usage_snapshot(&input, &path, false).map(drop)
    })
}

#[tauri::command]
fn default_directory<R: Runtime>(
    app: AppHandle<R>,
    roots: State<Roots>,
    path: Option<String>,
) -> Result<Option<DirectoryGrant>, String> {
    path.map(PathBuf::from)
        .filter(|path| path.is_dir())
        .or_else(|| default_directory_path(&app))
        .map(|path| grant_directory(&app, &roots, path, None))
        .transpose()
}

// The folder the user picks, canonical, starting from `start` when there is one; nothing if they cancel.
fn pick_folder(
    app: &AppHandle,
    title: &str,
    start: Option<PathBuf>,
) -> Result<Option<PathBuf>, String> {
    let mut dialog = app.dialog().file().set_title(title);
    if let Some(path) = start {
        dialog = dialog.set_directory(path);
    }
    let Some(path) = dialog.blocking_pick_folder() else {
        return Ok(None);
    };
    fs::canonicalize(path.into_path().map_err(|error| error.to_string())?)
        .map(Some)
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn choose_directory(
    app: AppHandle,
    roots: State<'_, Roots>,
) -> Result<Option<DirectoryGrant>, String> {
    let start = default_directory_path(&app).or_else(|| {
        repositories_directory_path(&app)
            .ok()
            .filter(|path| path.is_dir())
    });
    let Some(path) = pick_folder(&app, "Choose a project", start)? else {
        return Ok(None);
    };
    write_atomic(&last_directory_path(&app)?, path_text(&path).as_bytes())?;
    grant_directory(&app, &roots, path, None).map(Some)
}

// A typed path is a folder like any other and goes through the same grant. The field tells the user
// before submit when a missing folder will be created; an existing non-folder remains invalid.
#[tauri::command]
async fn use_directory<R: Runtime>(
    app: AppHandle<R>,
    roots: State<'_, Roots>,
    path: String,
) -> Result<DirectoryGrant, String> {
    let path = typed_path(&app, &path)?;
    if !path.exists() {
        fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    }
    if !path.is_dir() {
        return Err("That path is not a folder".into());
    }
    let path = fs::canonicalize(path).map_err(|error| error.to_string())?;
    write_atomic(&last_directory_path(&app)?, path_text(&path).as_bytes())?;
    grant_directory(&app, &roots, path, None)
}

#[tauri::command]
async fn use_ssh_directory<R: Runtime>(
    app: AppHandle<R>,
    roots: State<'_, Roots>,
    host: String,
    path: String,
) -> Result<DirectoryGrant, String> {
    let host = host.trim().to_owned();
    let path = path.trim();
    if path.is_empty() {
        return Err("Enter a folder on the SSH host".into());
    }
    if path.starts_with('~') && path != "~" && !path.starts_with("~/") {
        return Err("Use ~ or ~/ for your home folder".into());
    }
    let requested = if path == "~" {
        "\"$HOME\"".to_owned()
    } else if let Some(path) = path.strip_prefix("~/") {
        format!("\"$HOME\"/{}", posix_quote(path))
    } else if path.starts_with('-') {
        posix_quote(&format!("./{path}"))
    } else {
        posix_quote(path)
    };
    grant_ssh_directory(
        &app,
        &roots,
        host,
        format!("mkdir -p -- {requested} && cd {requested} && pwd -P"),
        None,
    )
    .await
}

#[tauri::command]
async fn follow_directory<R: Runtime>(
    app: AppHandle<R>,
    roots: State<'_, Roots>,
    root_id: String,
    path: String,
) -> Result<DirectoryGrant, String> {
    if let Some(root) = ssh_root(&roots, &root_id)? {
        return grant_ssh_directory(
            &app,
            &roots,
            root.host,
            format!("realpath -- {}", posix_quote(&path)),
            Some(root_id),
        )
        .await;
    }
    root_path(&roots, &root_id)?;
    grant_directory(&app, &roots, PathBuf::from(path), Some(root_id))
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CheckSummary {
    state: String,
    passed: u64,
    failed: u64,
    pending: u64,
    total: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GitHubItem {
    url: String,
    title: Option<String>,
    state: Option<String>,
    occurred_at: Option<String>,
    updated_at: Option<String>,
    additions: Option<u64>,
    deletions: Option<u64>,
    head_branch: Option<String>,
    checks: Option<CheckSummary>,
}

fn parse_check_summary(item: &serde_json::Value) -> Option<CheckSummary> {
    let rollup = item["commits"]["nodes"]
        .as_array()?
        .first()?
        .get("commit")?
        .get("statusCheckRollup")?;
    if rollup.is_null() {
        return None;
    }
    let contexts = &rollup["contexts"];
    let mut passed = 0_u64;
    let mut failed = 0_u64;
    let mut pending = 0_u64;
    for key in ["checkRunCountsByState", "statusContextCountsByState"] {
        if let Some(entries) = contexts[key].as_array() {
            for entry in entries {
                let count = entry["count"].as_u64().unwrap_or(0);
                if count == 0 {
                    continue;
                }
                match entry["state"].as_str().unwrap_or_default() {
                    "SUCCESS" => passed += count,
                    "FAILURE" | "ERROR" | "TIMED_OUT" | "STARTUP_FAILURE" | "ACTION_REQUIRED"
                    | "CANCELLED" => failed += count,
                    "PENDING" | "QUEUED" | "IN_PROGRESS" | "EXPECTED" | "REQUESTED" | "WAITING" => {
                        pending += count
                    }
                    _ => {}
                }
            }
        }
    }
    let total = passed + failed + pending;
    if total == 0 {
        return None;
    }
    let state = if failed > 0 {
        "failure"
    } else if pending > 0 {
        "pending"
    } else {
        "success"
    };
    Some(CheckSummary {
        state: state.to_owned(),
        passed,
        failed,
        pending,
        total,
    })
}

// The repository and number a GitHub work-item link names, or nothing if the link is not one. Owner
// and name are embedded in a GraphQL query, so only the characters GitHub itself allows in them pass,
// and the number has to fit the Int the API takes.
fn github_item_parts(url: &str) -> Option<(String, String, String)> {
    let mut parts = url.strip_prefix("https://github.com/")?.split('/');
    let owner = parts.next().filter(|part| !part.is_empty())?;
    let repository = parts.next().filter(|part| !part.is_empty())?;
    if github_name(owner).is_err() || github_name(repository).is_err() {
        return None;
    }
    if !matches!(parts.next()?, "pull" | "issues") {
        return None;
    }
    // A leading zero would also make the number an invalid GraphQL Int literal, poisoning the batch.
    let number = parts.next()?;
    if !matches!(number.chars().next(), Some('1'..='9'))
        || number.len() > 9
        || !number.chars().all(|digit| digit.is_ascii_digit())
    {
        return None;
    }
    Some((owner.to_owned(), repository.to_owned(), number.to_owned()))
}

// An explicit reference waiting on GitHub's answer.
struct Lookup {
    owner: String,
    repository: String,
    number: String,
    url: String,
}

// The number of references one GitHub GraphQL request comfortably carries.
const CHECKED_GITHUB_ITEMS: usize = 100;

// gh carries the user's sign-in without Lite reading it. References share bounded GraphQL requests,
// because a process and network round trip per item would make the panel wait. A reference is dropped
// only when GitHub confirms the repository exists and the item does not; otherwise an unavailable or
// private item remains visible as the command or link named it.
fn check_github_items(urls: Vec<String>) -> Vec<GitHubItem> {
    let mut lookups: Vec<Lookup> = Vec::new();
    let mut seen = HashSet::new();
    for url in urls {
        let Some((owner, repository, number)) = github_item_parts(&url) else {
            continue;
        };
        // Repository identity is case-insensitive, and an issue and pull request cannot share a
        // number, so repeated command and URL forms collapse to one item.
        if seen.insert((
            owner.to_lowercase(),
            repository.to_lowercase(),
            number.clone(),
        )) {
            lookups.push(Lookup {
                owner,
                repository,
                number,
                url,
            });
        }
    }
    if lookups.is_empty() {
        return Vec::new();
    }
    let mut repo_groups: Vec<(String, String, Vec<usize>)> = Vec::new();
    let mut repo_index: HashMap<(String, String), usize> = HashMap::new();
    for (index, lookup) in lookups.iter().enumerate() {
        let key = (
            lookup.owner.to_lowercase(),
            lookup.repository.to_lowercase(),
        );
        let group = *repo_index.entry(key).or_insert_with(|| {
            let next = repo_groups.len();
            repo_groups.push((lookup.owner.clone(), lookup.repository.clone(), Vec::new()));
            next
        });
        repo_groups[group].2.push(index);
    }

    let answer = resolve_executable("gh").and_then(|gh| {
        let mut query = String::from("query {\n");
        for (repo_idx, (owner, repository, indices)) in repo_groups.iter().enumerate() {
            query.push_str(&format!(
                "r{repo_idx}: repository(owner: \"{owner}\", name: \"{repository}\") {{\n"
            ));
            for &index in indices {
                let number = &lookups[index].number;
                query.push_str(&format!(
                    "  q{index}: issueOrPullRequest(number: {number}) {{ ...f }}\n"
                ));
            }
            query.push_str("}\n");
        }
        query.push_str(
            "}\nfragment f on IssueOrPullRequest {\n__typename\n... on Issue { title state createdAt updatedAt closedAt }\n... on PullRequest { title state isDraft createdAt updatedAt closedAt mergedAt additions deletions headRefName isCrossRepository commits(last: 1) { nodes { commit { statusCheckRollup { state contexts { checkRunCountsByState { state count } statusContextCountsByState { state count } } } } } } }\n}",
        );
        let output = Command::new(gh)
            .args(["api", "graphql", "-f", &format!("query={query}")])
            .output()
            .ok()?;
        // GraphQL answers what it could resolve and lists the rest as errors in the same body, and gh
        // prints that body either way; only a body that never arrived is no answer at all.
        serde_json::from_slice::<serde_json::Value>(&output.stdout).ok()
    });
    // Dropping a reference takes GitHub's word for it: a NOT_FOUND filed against either the repository
    // alias or the item alias under it.
    let mut missing_repos = HashSet::new();
    let mut missing_items = HashSet::new();
    if let Some(errors) = answer.as_ref().and_then(|body| body["errors"].as_array()) {
        for error in errors {
            if error["type"].as_str() != Some("NOT_FOUND") {
                continue;
            }
            let Some(path) = error["path"].as_array() else {
                continue;
            };
            match path.as_slice() {
                [repo] => {
                    if let Some(alias) = repo.as_str() {
                        missing_repos.insert(alias);
                    }
                }
                [_, item] => {
                    if let Some(alias) = item.as_str() {
                        missing_items.insert(alias);
                    }
                }
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    for (repo_idx, (_, _, indices)) in repo_groups.iter().enumerate() {
        let repo_alias = format!("r{repo_idx}");
        let repository = answer
            .as_ref()
            .map(|body| &body["data"][repo_alias.as_str()]);
        for &index in indices {
            let lookup = &lookups[index];
            let item_alias = format!("q{index}");
            let item = repository.map(|repo| &repo[item_alias.as_str()]);
            match item {
                Some(item) if item.is_object() => {
                    let state = match item["state"].as_str() {
                        Some("MERGED") => "merged",
                        Some("CLOSED") => "closed",
                        _ if item["isDraft"].as_bool() == Some(true) => "draft",
                        _ => "open",
                    };
                    let occurred_at = item[match state {
                        "merged" => "mergedAt",
                        "closed" => "closedAt",
                        _ => "createdAt",
                    }]
                    .as_str()
                    .map(str::to_owned);
                    let kind = if item["__typename"].as_str() == Some("PullRequest") {
                        "pull"
                    } else {
                        "issues"
                    };
                    found.push(GitHubItem {
                        url: format!(
                            "https://github.com/{}/{}/{kind}/{}",
                            lookup.owner, lookup.repository, lookup.number
                        ),
                        title: item["title"].as_str().map(str::to_owned),
                        state: Some(state.to_owned()),
                        occurred_at,
                        updated_at: item["updatedAt"].as_str().map(str::to_owned),
                        additions: item["additions"].as_u64(),
                        deletions: item["deletions"].as_u64(),
                        head_branch: (item["isCrossRepository"].as_bool() == Some(false))
                            .then(|| item["headRefName"].as_str().map(str::to_owned))
                            .flatten(),
                        checks: (kind == "pull")
                            .then(|| parse_check_summary(item))
                            .flatten(),
                    });
                }
                _ if missing_repos.contains(repo_alias.as_str())
                    || missing_items.contains(item_alias.as_str()) => {}
                _ => found.push(GitHubItem {
                    url: lookup.url.clone(),
                    title: None,
                    state: None,
                    occurred_at: None,
                    updated_at: None,
                    additions: None,
                    deletions: None,
                    head_branch: None,
                    checks: None,
                }),
            }
        }
    }
    found
}

// The check waits on a process and a network round trip, so the run is moved off the runtime the rest
// of Lite's commands share rather than holding one of its workers for the length of it.
#[tauri::command]
async fn github_items(urls: Vec<String>) -> Vec<GitHubItem> {
    // A run that never finished answered nothing, and nothing is not evidence that a link names
    // nothing, so the links come back the way they were printed rather than as an empty panel.
    let unanswered: Vec<GitHubItem> = urls
        .iter()
        .filter(|url| github_item_parts(url).is_some())
        .map(|url| GitHubItem {
            url: url.clone(),
            title: None,
            state: None,
            occurred_at: None,
            updated_at: None,
            additions: None,
            deletions: None,
            head_branch: None,
            checks: None,
        })
        .collect();
    tauri::async_runtime::spawn_blocking(move || {
        let batches: Vec<Vec<String>> = urls
            .chunks(CHECKED_GITHUB_ITEMS)
            .map(|batch| batch.to_vec())
            .collect();
        if batches.len() <= 1 {
            return batches.into_iter().flat_map(check_github_items).collect();
        }
        thread::scope(|scope| {
            let handles: Vec<_> = batches
                .into_iter()
                .map(|batch| scope.spawn(move || check_github_items(batch)))
                .collect();
            handles
                .into_iter()
                .flat_map(|handle| handle.join().unwrap_or_default())
                .collect()
        })
    })
    .await
    .unwrap_or(unanswered)
}

// Where Lite keeps the repositories it clones. The user may move it; otherwise it is `lite` in the home
// folder, which every platform has.
fn repositories_directory_path<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    match fs::read_to_string(repositories_record_path(app)?) {
        Ok(path) => Ok(PathBuf::from(path)),
        Err(_) => Ok(app
            .path()
            .home_dir()
            .map_err(|error| error.to_string())?
            .join("lite")),
    }
}

#[tauri::command]
fn repositories_directory(app: AppHandle) -> Result<String, String> {
    repositories_directory_path(&app).map(|path| path_text(&path))
}

#[tauri::command]
async fn choose_repositories_directory(
    app: AppHandle,
    reset: bool,
) -> Result<Option<String>, String> {
    if reset {
        forget_record(&repositories_record_path(&app)?)?;
        return repositories_directory(app).map(Some);
    }
    let current = repositories_directory_path(&app)?;
    let Some(path) = pick_folder(
        &app,
        "Choose where Lite keeps repositories",
        current.is_dir().then_some(current),
    )?
    else {
        return Ok(None);
    };
    write_atomic(
        &repositories_record_path(&app)?,
        path_text(&path).as_bytes(),
    )?;
    Ok(Some(path_text(&path)))
}

// An owner or repository name as GitHub allows it. Names are embedded in GraphQL queries and become
// folder names under the repositories folder, so the dot names that mean "here" and "up" are refused
// along with every separator.
fn github_name(name: &str) -> Result<&str, String> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || !name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "-._".contains(character))
    {
        return Err(format!("“{name}” is not a GitHub name"));
    }
    Ok(name)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GitHubRepository {
    owner: String,
    name: String,
    private: bool,
    pushed_at: Option<String>,
    language: Option<String>,
    color: Option<String>,
    // A clone Lite already knows, so starting a session fetches there instead of cloning again.
    local: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GitHubRepositories {
    // False when gh is missing or nobody is signed in to it: the one failure the dialog can fix.
    signed_in: bool,
    repositories: Vec<GitHubRepository>,
}

// The user's own repositories, most recently pushed first, or GitHub's matches for a search. gh
// carries the sign-in, so Lite never reads a token; a failed request asks gh whether anyone is
// signed in at all, which is the one failure the dialog can fix.
fn list_github_repositories(
    root: &Path,
    query: &str,
    known: &[String],
) -> Result<GitHubRepositories, String> {
    let Some(gh) = resolve_executable("gh") else {
        return Ok(GitHubRepositories {
            signed_in: false,
            repositories: Vec::new(),
        });
    };
    let fields = "name owner { login } isPrivate pushedAt primaryLanguage { name color }";
    let query = query.trim();
    let mut command = Command::new(&gh);
    command.args(["api", "graphql"]);
    if query.is_empty() {
        command.args(["-f", &format!(
            "query=query {{ viewer {{ repositories(first: 50, orderBy: {{field: PUSHED_AT, direction: DESC}}, affiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER], ownerAffiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER]) {{ nodes {{ {fields} }} }} }} }}"
        )]);
    } else {
        // "owner/partial" narrows to one owner; anything else searches repository names.
        let search = match query.split_once('/') {
            Some((owner, rest)) => format!("user:{owner} {rest} in:name"),
            None => format!("{query} in:name"),
        };
        command.args([
            "-f",
            &format!("query=query($q: String!) {{ search(query: $q, type: REPOSITORY, first: 20) {{ nodes {{ ... on Repository {{ {fields} }} }} }} }}"),
            "-f",
            &format!("q={search}"),
        ]);
    }
    let output = command.output().map_err(|error| error.to_string())?;
    if !output.status.success() {
        let signed_in = Command::new(&gh)
            .args(["auth", "status"])
            .output()
            .is_ok_and(|status| status.status.success());
        if !signed_in {
            return Ok(GitHubRepositories {
                signed_in: false,
                repositories: Vec::new(),
            });
        }
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let body: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let nodes = if query.is_empty() {
        &body["data"]["viewer"]["repositories"]["nodes"]
    } else {
        &body["data"]["search"]["nodes"]
    };
    // The clones Lite already knows — the folders its sessions ran in — by the GitHub repository each came
    // from. Lite never looks further than that: it does not search the disk for repositories.
    let git = resolve_executable("git").unwrap_or_else(|| "git".into());
    let clones: HashMap<String, &String> = known
        .iter()
        .filter_map(|path| {
            let url = origin_url(&git, Path::new(path))?;
            Some((
                url.strip_prefix("https://github.com/")?.to_lowercase(),
                path,
            ))
        })
        .collect();
    // The folders those clones sit in are where the user keeps repositories, so a repository is also
    // looked for by name beside them, and in the repositories folder.
    // The user's own folders come first, so their clone is found before a copy Lite made.
    let mut homes: Vec<PathBuf> = Vec::new();
    for home in known
        .iter()
        .filter_map(|path| Path::new(path).parent())
        .chain([root])
    {
        if !homes.iter().any(|seen| seen == home) {
            homes.push(home.to_path_buf());
        }
    }
    let repositories = nodes
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|node| {
            let owner = node["owner"]["login"].as_str()?;
            let name = node["name"].as_str()?;
            let full = format!("{owner}/{name}").to_lowercase();
            Some(GitHubRepository {
                owner: owner.to_owned(),
                name: name.to_owned(),
                private: node["isPrivate"].as_bool().unwrap_or(false),
                pushed_at: node["pushedAt"].as_str().map(str::to_owned),
                language: node["primaryLanguage"]["name"].as_str().map(str::to_owned),
                color: node["primaryLanguage"]["color"].as_str().map(str::to_owned),
                local: clones.get(&full).map(|path| path.to_string()).or_else(|| {
                    github_name(name).ok()?;
                    homes
                        .iter()
                        .map(|home| home.join(name))
                        .find(|path| {
                            path.join(".git").exists()
                                && origin_url(&git, path).is_some_and(|url| {
                                    url.strip_prefix("https://github.com/").is_some_and(
                                        |repository| repository.eq_ignore_ascii_case(&full),
                                    )
                                })
                        })
                        .map(|path| path_text(&path))
                }),
            })
        })
        .collect();
    Ok(GitHubRepositories {
        signed_in: true,
        repositories,
    })
}

#[tauri::command]
async fn github_repositories<R: Runtime>(
    app: AppHandle<R>,
    query: String,
    known: Vec<String>,
) -> Result<GitHubRepositories, String> {
    let root = repositories_directory_path(&app)?;
    tauri::async_runtime::spawn_blocking(move || list_github_repositories(&root, &query, &known))
        .await
        .map_err(|error| error.to_string())?
}

// The repository's local clone: one the user already has, used as it is so a launch never waits on the
// network, or Lite's own under the repositories folder, cloned whole on first use so later checkouts
// and agents never fetch contents on demand without gh's sign-in. gh clones with the user's own sign-in
// and sets up a fork's upstream. A folder already at
// the path must be this repository's clone: Lite never adopts or overwrites anything else.
fn prepare_repository_path(
    root: &Path,
    owner: &str,
    name: &str,
    local: Option<PathBuf>,
) -> Result<PathBuf, String> {
    let (owner, name) = (github_name(owner)?, github_name(name)?);
    // A clone the user already has is used where it is. Otherwise Lite keeps one folder per repository
    // name, and a same-named repository of another owner is refused below rather than sharing it.
    let path = local.unwrap_or_else(|| root.join(name));
    if path.exists() {
        let git = resolve_executable("git").unwrap_or_else(|| "git".into());
        let expected = format!("https://github.com/{owner}/{name}");
        let remote = origin_url(&git, &path);
        if remote.as_ref().map(|url| url.to_lowercase()) != Some(expected.to_lowercase()) {
            return Err(format!(
                "{} holds {}, not {expected}",
                path_text(&path),
                remote.as_deref().unwrap_or("something else")
            ));
        }
        return Ok(path);
    }
    let gh = resolve_executable("gh").ok_or("Could not find gh in your PATH")?;
    fs::create_dir_all(root).map_err(|error| error.to_string())?;
    let mut clone = Command::new(&gh);
    clone.args([
        "repo",
        "clone",
        &format!("{owner}/{name}"),
        &path_text(&path),
    ]);
    // gh runs git itself, and a launched app's bare PATH does not reach it.
    if let Some(path) = user_path() {
        clone.env("PATH", path);
    }
    command_text(&mut clone)?;
    Ok(path)
}

#[tauri::command]
async fn prepare_repository<R: Runtime>(
    app: AppHandle<R>,
    roots: State<'_, Roots>,
    owner: String,
    name: String,
    local: Option<String>,
) -> Result<DirectoryGrant, String> {
    let root = repositories_directory_path(&app)?;
    let path = tauri::async_runtime::spawn_blocking(move || {
        prepare_repository_path(&root, &owner, &name, local.map(PathBuf::from))
    })
    .await
    .map_err(|error| error.to_string())??;
    grant_directory(&app, &roots, path, None)
}

// Brings a clone up to date once a session has started in it, so the next worktree starts from what
// GitHub has without any launch waiting on the network. The fetch moves the branches; set-head follows a
// default branch GitHub has since changed. Both sign in the way gh's clone did, with gh as Git's
// credential helper.
#[tauri::command]
async fn refresh_repository(roots: State<'_, Roots>, root_id: String) -> Result<(), String> {
    let path = root_path(&roots, &root_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let git = resolve_executable("git").unwrap_or_else(|| "git".into());
        let gh = resolve_executable("gh").ok_or("Could not find gh in your PATH")?;
        let helper = format!(
            "credential.https://github.com.helper=!\"{}\" auth git-credential",
            path_text(&gh)
        );
        for args in [
            &["fetch", "--quiet", "origin"][..],
            &["remote", "set-head", "origin", "--auto"],
        ] {
            let mut command = Command::new(&git);
            command
                .arg("-C")
                .arg(&path)
                .args(["-c", "credential.https://github.com.helper=", "-c", &helper])
                .args(args);
            if let Some(path) = user_path() {
                command.env("PATH", path);
            }
            command_text(&mut command)?;
        }
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn revoke_directory<R: Runtime>(
    app: AppHandle<R>,
    roots: State<Roots>,
    root_id: String,
) -> Result<(), String> {
    update_roots(&app, &roots, |roots| {
        roots.remove(&root_id);
    })
}

fn codex_exchange<S: Read + Write, F: FnOnce(&S) -> Result<(), String>>(
    mut socket: tungstenite::WebSocket<S>,
    requests: &[(u64, &str, serde_json::Value)],
    extend_read_timeout: F,
) -> Result<HashMap<u64, serde_json::Value>, String> {
    socket
        .send(Message::Text(
            serde_json::json!({"method":"initialize","id":0,"params":{"clientInfo":{"name":"ultralytics_lite","title":"Lite","version":env!("CARGO_PKG_VERSION")}}})
                .to_string()
                .into(),
        ))
        .map_err(|error| error.to_string())?;
    loop {
        let message = socket.read().map_err(|error| error.to_string())?;
        let Ok(message) = message.to_text() else {
            continue;
        };
        let response: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        if response.get("id").and_then(serde_json::Value::as_u64) == Some(0) {
            if let Some(error) = response.get("error") {
                return Err(format!("Codex app server rejected initialization: {error}"));
            }
            break;
        }
    }
    extend_read_timeout(socket.get_ref())?;
    socket
        .send(Message::Text(
            serde_json::json!({"method":"initialized","params":{}})
                .to_string()
                .into(),
        ))
        .map_err(|error| error.to_string())?;
    let request = |(id, method, params): &(u64, &str, serde_json::Value)| {
        Message::Text(
            serde_json::json!({"method":method,"id":id,"params":params})
                .to_string()
                .into(),
        )
    };
    for call in requests {
        socket
            .send(request(call))
            .map_err(|error| error.to_string())?;
    }

    let mut responses = HashMap::new();
    let mut retried_usage = false;
    while responses.len() < requests.len() {
        let message = socket.read().map_err(|error| error.to_string())?;
        let Ok(message) = message.to_text() else {
            continue;
        };
        let message: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        let Some(id) = message.get("id").and_then(serde_json::Value::as_u64) else {
            continue;
        };
        let Some(call @ (_, method, params)) = requests.iter().find(|call| call.0 == id) else {
            continue;
        };
        if let Some(error) = message.get("error") {
            let missing_thread = *method == "thread/read"
                && error["code"] == -32600
                && params["threadId"].as_str().is_some_and(|thread| {
                    error["message"] == format!("thread not loaded: {thread}")
                });
            // Only the lifetime token total needs this profile. Retry it once on the same connection,
            // then leave the total absent so the session context and plan limits still reach the panel.
            let usage_timeout = *method == "account/usage/read"
                && error["code"] == -32603
                && error["message"] == "token usage profile fetch timed out";
            if usage_timeout && !retried_usage {
                retried_usage = true;
                socket
                    .send(request(call))
                    .map_err(|error| error.to_string())?;
                continue;
            }
            if !missing_thread && !usage_timeout {
                return Err(format!("Codex app server request failed: {error}"));
            }
        }
        responses.insert(id, message.get("result").cloned().unwrap_or_default());
    }
    Ok(responses)
}

fn codex_requests_once(
    endpoint: &str,
    requests: &[(u64, &str, serde_json::Value)],
) -> Result<HashMap<u64, serde_json::Value>, String> {
    // Each platform opens the stream itself so there is something for the read timeouts to apply to.
    // Handing the address straight to the websocket leaves the stream out of reach, and a server that
    // stops answering then holds the session tab open with nothing left to time it out.
    #[cfg(unix)]
    let (address, stream) = (
        "ws://localhost/",
        std::os::unix::net::UnixStream::connect(
            endpoint
                .strip_prefix("unix://")
                .ok_or("Invalid Codex endpoint")?,
        )
        .map_err(|error| error.to_string())?,
    );
    #[cfg(windows)]
    let (address, stream) = (
        endpoint,
        std::net::TcpStream::connect(
            endpoint
                .strip_prefix("ws://")
                .ok_or("Invalid Codex endpoint")?,
        )
        .map_err(|error| error.to_string())?,
    );
    stream
        .set_read_timeout(Some(CODEX_CONNECT_TIMEOUT))
        .map_err(|error| error.to_string())?;
    let (socket, _) = tungstenite::client(address, stream).map_err(|error| error.to_string())?;
    codex_exchange(socket, requests, |stream| {
        stream
            .set_read_timeout(Some(CODEX_REQUEST_TIMEOUT))
            .map_err(|error| error.to_string())
    })
}

fn ensure_codex_server(server: &CodexServer) -> Result<(), String> {
    let mut server = server.0.lock().map_err(|error| error.to_string())?;
    let endpoint = server.endpoint.clone();
    if let Some(child) = server.child.as_mut() {
        if child
            .try_wait()
            .map_err(|error| error.to_string())?
            .is_none()
            && codex_requests_once(&endpoint, &[]).is_ok()
        {
            return Ok(());
        }
        let _ = child.kill();
        let _ = child.wait();
        server.child = None;
    }
    if !server.endpoint.is_empty() && codex_requests_once(&server.endpoint, &[]).is_ok() {
        return Ok(());
    }

    #[cfg(windows)]
    {
        let listener =
            std::net::TcpListener::bind("127.0.0.1:0").map_err(|error| error.to_string())?;
        server.endpoint = format!(
            "ws://{}",
            listener.local_addr().map_err(|error| error.to_string())?
        );
        drop(listener);
    }
    let codex = resolve_executable("codex")
        .ok_or("Could not find the Codex CLI in your PATH. Install it, then reopen this tab.")?;
    let mut command = Command::new(codex);
    if let Some(home) = &server.home {
        command.env("CODEX_HOME", home);
    }
    command.args(["app-server", "--listen", &server.endpoint]);
    if let Some(path) = user_path() {
        command.env("PATH", path);
    }
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("Could not start Codex app server: {error}"))?;
    server.child = Some(child);
    for _ in 0..100 {
        let ready = codex_requests_once(&server.endpoint, &[]).is_ok();
        let exited = server
            .child
            .as_mut()
            .expect("stored above")
            .try_wait()
            .map_err(|error| error.to_string())?
            .is_some();
        if ready {
            if exited {
                server.child = None;
            }
            return Ok(());
        }
        if exited {
            server.child = None;
            return Err("Codex app server exited before it was ready".into());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("Codex app server did not become ready".into())
}

fn codex_requests(
    server: &CodexServer,
    requests: &[(u64, &str, serde_json::Value)],
) -> Result<HashMap<u64, serde_json::Value>, String> {
    ensure_codex_server(server)?;
    let endpoint = server
        .0
        .lock()
        .map_err(|error| error.to_string())?
        .endpoint
        .clone();
    codex_requests_once(&endpoint, requests)
}

fn file_tail(path: &Path) -> Option<String> {
    const TAIL_BYTES: u64 = 256 * 1024;
    let mut file = fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(TAIL_BYTES)))
        .ok()?;
    let mut tail = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut tail).ok()?;
    Some(String::from_utf8_lossy(&tail).into_owned())
}

// Codex defines context as raw total tokens, including reasoning, less its discounted baseline.
fn codex_context(path: &Path) -> Option<UsageSnapshot> {
    const BASELINE_TOKENS: u64 = 12_000;
    let (tokens, window) = file_tail(path)?
        .lines()
        .rev()
        .filter(|line| line.contains("token_count"))
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find_map(|event| {
            let info = event.pointer("/payload/info")?;
            Some((
                info.pointer("/last_token_usage/total_tokens")
                    .and_then(serde_json::Value::as_u64)?,
                info.get("model_context_window")
                    .and_then(serde_json::Value::as_u64)?,
            ))
        })?;
    let effective = window
        .checked_sub(BASELINE_TOKENS)
        .filter(|effective| *effective > 0)?;
    Some(UsageSnapshot {
        context_used_percent: Some(
            (tokens.saturating_sub(BASELINE_TOKENS) as f64 / effective as f64 * 100.0)
                .clamp(0.0, 100.0),
        ),
        context_window: Some(window),
        context_tokens: Some(tokens),
        ..UsageSnapshot::default()
    })
}

fn qwen_context(path: &Path) -> Option<UsageSnapshot> {
    file_tail(path)?
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find_map(|record| {
            let tokens = (record["type"] == "assistant")
                .then(|| record.pointer("/usageMetadata/promptTokenCount")?.as_u64())??;
            let window = record["contextWindowSize"].as_u64()?;
            (tokens > 0 && window > 0).then(|| UsageSnapshot {
                model: record["model"].as_str().map(str::to_owned),
                context_used_percent: Some(
                    (tokens as f64 / window as f64 * 100.0).clamp(0.0, 100.0),
                ),
                context_window: Some(window),
                context_tokens: Some(tokens),
                ..UsageSnapshot::default()
            })
        })
}

// Harnesses name a limit differently, so Lite names it for the window it measures.
fn limit_label(window_minutes: Option<u64>) -> String {
    match window_minutes {
        Some(10080) => "Week".into(),
        Some(minutes) if minutes % 60 == 0 => format!("{}h", minutes / 60),
        Some(minutes) => format!("{minutes}m"),
        None => "Limit".into(),
    }
}

fn with_codex_server<R: Runtime, T>(
    app: &AppHandle<R>,
    account: Option<&str>,
    fresh_login: bool,
    read: impl FnOnce(&CodexServer) -> Result<T, String>,
) -> Result<T, String> {
    if account.is_none() && !fresh_login {
        return read(&app.state::<CodexServer>());
    }
    let home = account
        .map(|name| provider_home(app, "codex", Some(name)))
        .transpose()?;
    // Token refresh on a shared server refuses workspace changes. A fresh process reads
    // the current login without Lite accessing credentials or disturbing active sessions.
    #[cfg(unix)]
    let socket_directory = {
        use std::os::unix::fs::DirBuilderExt;
        let directory = Path::new("/tmp")
            .canonicalize()
            .map_err(|error| error.to_string())?
            .join(format!("lite-{}", uuid::Uuid::new_v4()));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .map_err(|error| error.to_string())?;
        directory
    };
    #[cfg(unix)]
    let socket_path = socket_directory.join("usage.sock");
    #[cfg(unix)]
    let endpoint = format!("unix://{}", path_text(&socket_path));
    #[cfg(windows)]
    let endpoint = String::new();
    let account_server = CodexServer(Mutex::new(CodexServerState {
        home,
        child: None,
        endpoint,
    }));
    let result = read(&account_server);
    stop_codex_server(&account_server);
    #[cfg(unix)]
    let _ = fs::remove_dir_all(socket_directory);
    result
}

// Codex's rate limits as meters: the account-wide bucket's, then each model's, named for that model.
fn codex_windows(rates: Option<&serde_json::Value>) -> Vec<UsageWindow> {
    let mut windows = Vec::new();
    if let Some(buckets) = rates
        .and_then(|value| value.get("rateLimitsByLimitId"))
        .and_then(serde_json::Value::as_object)
    {
        for bucket in buckets.values() {
            // The account-wide bucket has no name; others name the model their quota covers.
            let name = bucket.get("limitName").and_then(serde_json::Value::as_str);
            for key in ["primary", "secondary"] {
                if let Some(window) = bucket.get(key).filter(|value| !value.is_null())
                    && let Some(used_percent) = window
                        .get("usedPercent")
                        .and_then(serde_json::Value::as_f64)
                {
                    let window_minutes = window
                        .get("windowDurationMins")
                        .and_then(serde_json::Value::as_u64);
                    let label = limit_label(window_minutes);
                    windows.push(UsageWindow {
                        label: match name {
                            Some(name) => format!("{name} · {label}"),
                            None => label,
                        },
                        used_percent,
                        resets_at: window.get("resetsAt").and_then(serde_json::Value::as_u64),
                        window_minutes,
                    });
                }
            }
        }
    } else if let Some(window) = rates.and_then(|value| value.pointer("/rateLimits/primary"))
        && let Some(used_percent) = window
            .get("usedPercent")
            .and_then(serde_json::Value::as_f64)
    {
        let window_minutes = window
            .get("windowDurationMins")
            .and_then(serde_json::Value::as_u64);
        windows.push(UsageWindow {
            label: limit_label(window_minutes),
            used_percent,
            resets_at: window.get("resetsAt").and_then(serde_json::Value::as_u64),
            window_minutes,
        });
    }
    windows
}

fn codex_usage<R: Runtime>(
    app: &AppHandle<R>,
    thread_id: Option<&str>,
    openai: bool,
    account: Option<&str>,
) -> Result<UsageSnapshot, String> {
    let mut requests = Vec::new();
    if openai {
        requests.push((4, "account/read", serde_json::json!({})));
    }
    if let Some(thread_id) = thread_id {
        requests.push((
            3,
            "thread/read",
            serde_json::json!({"threadId": thread_id, "includeTurns": false}),
        ));
    }
    let responses = with_codex_server(app, account, openai, |server| {
        let mut responses = codex_requests(server, &requests)?;
        // Only a ChatGPT sign-in has plan limits; an API key still reads local thread context.
        let has_plan = openai
            && responses.get(&4).is_some_and(|response| {
                matches!(codex_identity(response).0, Some(CliAuthMethod::Provider))
            });
        if has_plan {
            responses.extend(codex_requests(
                server,
                &[
                    (1, "account/rateLimits/read", serde_json::json!({})),
                    (2, "account/usage/read", serde_json::json!({})),
                ],
            )?);
        }
        Ok(responses)
    })?;
    let rates = responses.get(&1);
    let summary = responses.get(&2);

    let windows = codex_windows(rates);
    let thread = responses
        .get(&3)
        .and_then(|response| response.get("thread"));
    let text = |key| {
        thread?
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    let context = thread
        .and_then(|thread| thread.get("path"))
        .and_then(serde_json::Value::as_str)
        .and_then(|path| codex_context(Path::new(path)));
    let mut banked_reset_expiries: Vec<_> = rates
        .and_then(|value| value.pointer("/rateLimitResetCredits/credits"))
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|credit| {
            credit.get("status").and_then(serde_json::Value::as_str) == Some("available")
        })
        .map(|credit| credit.get("expiresAt").and_then(serde_json::Value::as_u64))
        .collect();
    banked_reset_expiries.sort_by_key(|expiry| expiry.unwrap_or(u64::MAX));
    Ok(UsageSnapshot {
        // Codex reports the model and effort the thread is configured with now, not those of a past turn.
        identity: responses
            .get(&4)
            .and_then(|response| codex_identity(response).1),
        model: text("model"),
        reasoning: text("reasoningEffort"),
        lifetime_tokens: summary
            .and_then(|value| value.pointer("/summary/lifetimeTokens"))
            .and_then(serde_json::Value::as_u64),
        banked_resets: rates
            .and_then(|value| value.pointer("/rateLimitResetCredits/availableCount"))
            .and_then(serde_json::Value::as_u64)
            .filter(|&held| held > 0),
        banked_reset_expiries,
        windows,
        ..context.unwrap_or_default()
    })
}

fn codex_thread_ids(server: &CodexServer, prefix: &str) -> Result<HashSet<String>, String> {
    // A UUIDv7 embeds its creation time. Older history cannot contain this thread,
    // so an ephemeral thread need not scan every saved conversation on each status change.
    let created_at = uuid::Uuid::parse_str(&format!("{:0<32}", prefix.replace('-', "")))
        .ok()
        .filter(|id| id.get_version_num() == 7)
        .and_then(|id| id.get_timestamp())
        .map(|timestamp| timestamp.to_unix().0);
    let mut ids = HashSet::new();
    let mut cursor = serde_json::Value::Null;
    loop {
        let responses = codex_requests(
            server,
            &[(
                3,
                "thread/list",
                serde_json::json!({"cursor": cursor, "limit": 100, "modelProviders": [], "sortKey": "created_at", "sortDirection": "desc"}),
            )],
        )?;
        let page = responses
            .get(&3)
            .and_then(|response| response.get("data"))
            .and_then(serde_json::Value::as_array);
        ids.extend(
            page.into_iter()
                .flatten()
                .filter_map(|thread| thread.get("id").and_then(serde_json::Value::as_str))
                .filter(|id| id.starts_with(prefix))
                .map(str::to_owned),
        );
        cursor = responses
            .get(&3)
            .and_then(|response| response.get("nextCursor"))
            .cloned()
            .unwrap_or_default();
        let oldest = page
            .and_then(|page| page.last())
            .and_then(|thread| thread.get("createdAt"))
            .and_then(serde_json::Value::as_u64);
        if cursor.is_null()
            || created_at
                .zip(oldest)
                .is_some_and(|(created, oldest)| oldest < created)
        {
            return Ok(ids);
        }
    }
}

// A terminal title identifies the visible thread, which can be ephemeral (/btw) or
// an unsaved fork. Only persisted threads can replace the session's resume target.
#[tauri::command]
async fn record_codex_session(
    app: AppHandle,
    session_id: String,
    run_id: String,
    root_id: String,
    title: String,
    account: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let identity = title
            .split_once(" | ")
            .map_or(title.as_str(), |(identity, _)| identity);
        let prefix = identity.strip_suffix("...").unwrap_or(identity);
        if !(20..=36).contains(&prefix.len())
            || !prefix
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
        {
            return Err("Invalid Codex thread title".into());
        }
        let provider_sessions = app.state::<ProviderSessions>();
        if provider_sessions
            .0
            .lock()
            .map_err(|error| error.to_string())?
            .get(&session_id)
            .is_some_and(|id| id.starts_with(prefix))
        {
            return Ok(());
        }
        let id = {
            let roots = app.state::<Roots>();
            let ids = if let Some(root) = ssh_root(&roots, &root_id)? {
                ssh_provider_session_ids(&root, "codex", account.as_deref())?
            } else {
                with_codex_server(&app, account.as_deref(), false, |server| {
                    codex_thread_ids(server, prefix)
                })?
            };
            let mut matching = ids.iter().filter(|id| id.starts_with(prefix));
            let Some(id) = matching.next() else {
                return Ok(());
            };
            if matching.next().is_some() {
                return Err("Codex reported an ambiguous conversation ID".into());
            }
            id.clone()
        };
        // Serialize the association with stopping/replacing its owning PTY.
        let sessions = app.state::<Sessions>();
        let running = sessions.0.lock().map_err(|error| error.to_string())?;
        if running
            .get(&session_id)
            .is_some_and(|session| session.run_id == run_id)
        {
            update_provider_session(&app, &provider_sessions, &session_id, Some(id))?;
        }
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn record_antigravity_session<R: Runtime>(
    app: AppHandle<R>,
    sessions: State<'_, Sessions>,
    provider_sessions: State<'_, ProviderSessions>,
    session_id: String,
    run_id: String,
    provider_session_id: String,
) -> Result<(), String> {
    uuid::Uuid::parse_str(&provider_session_id).map_err(|_| "Invalid conversation ID")?;
    let running = sessions.0.lock().map_err(|error| error.to_string())?;
    if running
        .get(&session_id)
        .is_some_and(|session| session.run_id == run_id)
    {
        update_provider_session(
            &app,
            &provider_sessions,
            &session_id,
            Some(provider_session_id),
        )?;
    }
    Ok(())
}

fn codex_thread<R: Runtime>(
    app: &AppHandle<R>,
    account: Option<&str>,
    thread_id: &str,
) -> Result<Option<serde_json::Value>, String> {
    with_codex_server(app, account, false, |server| {
        codex_requests(
            server,
            &[(
                4,
                "thread/read",
                serde_json::json!({"threadId": thread_id, "includeTurns": false}),
            )],
        )
    })
    .map(|mut responses| {
        let thread = responses.get_mut(&4)?.get_mut("thread")?;
        // The Codex index can outlive the rollout. Only a confirmed absence rules out resume.
        if let Some(path) = thread["path"].as_str()
            && matches!(Path::new(path).try_exists(), Ok(false))
        {
            return None;
        }
        matches!(thread["source"].as_str(), Some("cli" | "vscode")).then(|| thread.take())
    })
}

// A collapsed command may never reach xterm. Only pass GitHub lines from recent tool
// calls and results to the same parser as terminal output, never prompts or reasoning.
fn transcript_github_lines(path: &Path, agent: &str) -> Option<String> {
    let mut lines = String::new();
    let github = |line: &&str| {
        line.contains("github.com/")
            || line.contains("gh pr ")
            || line.contains("gh issue ")
            || line.contains("gh api ")
    };
    let mut append = |text: &str| {
        for line in text.lines().filter(github) {
            lines.push_str(line);
            lines.push('\n');
        }
    };
    for line in file_tail(path)?.lines().filter(github) {
        let Ok(event) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if agent == "gemini" {
            match event["type"].as_str() {
                Some("PLANNER_RESPONSE") => {
                    for call in event["tool_calls"].as_array().into_iter().flatten() {
                        if call["name"] == "run_command" {
                            append(call["args"]["CommandLine"].as_str().unwrap_or_default());
                        }
                    }
                }
                Some("GENERIC") => append(event["content"].as_str().unwrap_or_default()),
                _ => {}
            }
            continue;
        }
        let item = &event["payload"];
        match item["type"].as_str() {
            Some("function_call") => {
                if let Some(args) = item["arguments"]
                    .as_str()
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
                {
                    append(args["cmd"].as_str().unwrap_or_default());
                }
            }
            Some("custom_tool_call") if item["name"] == "exec" => {
                append(item["input"].as_str().unwrap_or_default())
            }
            Some("function_call_output" | "custom_tool_call_output") => {
                if let Some(parts) = item["output"].as_array() {
                    for part in parts {
                        append(part["text"].as_str().unwrap_or_default());
                    }
                } else {
                    append(item["output"].as_str().unwrap_or_default());
                }
            }
            _ => {}
        }
    }
    Some(lines)
}

#[tauri::command]
async fn session_github_output<R: Runtime>(
    app: AppHandle<R>,
    session_id: String,
    agent: String,
    account: Option<String>,
) -> Result<Option<String>, String> {
    let id = app.state::<ProviderSessions>().get(&session_id)?;
    let Some(id) = id else { return Ok(None) };
    tauri::async_runtime::spawn_blocking(move || {
        let path = match agent.as_str() {
            "codex" => codex_thread(&app, account.as_deref(), &id)?
                .and_then(|thread| thread["path"].as_str().map(PathBuf::from)),
            "gemini" => {
                uuid::Uuid::parse_str(&id).map_err(|_| "Invalid conversation ID")?;
                Some(
                    provider_home(&app, "gemini", account.as_deref())?
                        .join("antigravity-cli/brain")
                        .join(id)
                        .join(".system_generated/logs/transcript.jsonl"),
                )
            }
            _ => None,
        };
        Ok(path.and_then(|path| transcript_github_lines(&path, &agent)))
    })
    .await
    .map_err(|error| error.to_string())?
}

// The saved conversation a fork of this tab copies, checked before the fork's tab exists. Codex names
// a thread before its first message but saves nothing to fork until then.
#[tauri::command]
async fn fork_source<R: Runtime>(
    app: AppHandle<R>,
    session_id: String,
    agent: String,
    account: Option<String>,
    root_id: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let remote = ssh_root(&app.state::<Roots>(), &root_id)?;
        let known = app.state::<ProviderSessions>().get(&session_id)?;
        let saved = match (agent.as_str(), remote) {
            ("claude", None) => {
                let known = known.as_deref();
                let (id, saved) =
                    claude_launch_id(&app, account.as_deref(), &session_id, known, |_| true);
                saved.then_some(id)
            }
            ("claude" | "codex", Some(root)) => {
                let id = known.unwrap_or(session_id);
                matches!(
                    ssh_native_session_state(&root, &agent, account.as_deref(), &id)?,
                    RemoteSessionState::Ready
                )
                .then_some(id)
            }
            ("codex", None) => match known {
                Some(thread) if codex_thread(&app, account.as_deref(), &thread)?.is_some() => {
                    Some(thread)
                }
                _ => None,
            },
            _ => return Err("This session's CLI cannot fork a conversation.".into()),
        };
        saved.ok_or_else(|| "This session has no conversation to fork yet.".into())
    })
    .await
    .map_err(|error| error.to_string())?
}

// A session moving to another account resumes its conversation there, returned for Claude. Claude accounts
// share projects, but the conversation a tab last resumed is reported per account. Codex finds a thread by
// ID in its own home, and a fork or an undo continues the earlier rollout its first record names, so each
// is hard-linked to the same place in the new home and both accounts append to one conversation.
#[tauri::command]
async fn carry_conversation<R: Runtime>(
    app: AppHandle<R>,
    session_id: String,
    agent: String,
    from: Option<String>,
    to: Option<String>,
) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let known = app.state::<ProviderSessions>().get(&session_id)?;
        if agent == "claude" {
            let (id, saved) =
                claude_launch_id(&app, from.as_deref(), &session_id, known.as_deref(), |_| {
                    true
                });
            let stale = usage_directory(&app, "claude", to.as_deref())?
                .join(format!("usage-{session_id}.json"));
            let _ = fs::remove_file(stale);
            return Ok(saved.then_some(id));
        }
        if agent == "gemini" {
            if let Some(account) = to.as_deref() {
                prepare_account_home(&app, "gemini", account)?;
            }
            let stale = usage_directory(&app, "gemini", to.as_deref())?
                .join(format!("usage-{session_id}.json"));
            let _ = fs::remove_file(stale);
            return Ok(known);
        }
        let Some(mut path) = known
            .map(|thread| codex_thread(&app, from.as_deref(), &thread))
            .transpose()?
            .flatten()
            .and_then(|thread| thread["path"].as_str().map(PathBuf::from))
        else {
            return Ok(None);
        };
        let source = provider_home(&app, "codex", from.as_deref())?
            .canonicalize()
            .map_err(|error| error.to_string())?;
        let target = match to.as_deref() {
            Some(account) => prepare_account_home(&app, "codex", account)?,
            None => provider_home(&app, "codex", None)?,
        };
        let mut first = true;
        loop {
            path = path.canonicalize().map_err(|error| error.to_string())?;
            let link = target.join(
                path.strip_prefix(&source)
                    .map_err(|_| "The conversation is outside its Codex home")?,
            );
            let parent = link.parent().ok_or("Invalid Codex conversation path")?;
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            // The thread's own file replaces an older copy; an earlier rollout already there is the same file.
            if first || !link.exists() {
                let temporary = parent.join(format!(".lite-{}", uuid::Uuid::new_v4()));
                fs::hard_link(&path, &temporary)
                    .and_then(|()| fs::rename(&temporary, &link))
                    .map_err(|error| {
                        format!("Could not link the conversation into the other account: {error}")
                    })?;
                let _ = fs::remove_file(&temporary);
            }
            let mut line = String::new();
            BufReader::new(fs::File::open(&path).map_err(|error| error.to_string())?)
                .take(MAX_FILE_BYTES)
                .read_line(&mut line)
                .map_err(|error| error.to_string())?;
            let Some(base) = serde_json::from_str::<serde_json::Value>(&line)
                .ok()
                .and_then(|record| {
                    record["payload"]["history_base"]["thread_id"]
                        .as_str()
                        .map(|id| format!("-{id}.jsonl"))
                })
            else {
                return Ok(None);
            };
            path = codex_rollout(&source, &base)
                .ok_or("An earlier part of this Codex conversation is missing")?;
            first = false;
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

// Codex files rollouts under sessions/ by date, and archived ones under archived_sessions/.
fn codex_rollout(home: &Path, suffix: &str) -> Option<PathBuf> {
    fn find(directory: &Path, suffix: &str) -> Option<PathBuf> {
        fs::read_dir(directory).ok()?.flatten().find_map(|entry| {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if entry.file_type().ok()?.is_dir() {
                find(&path, suffix)
            } else {
                (name.starts_with("rollout-") && name.ends_with(suffix)).then_some(path)
            }
        })
    }
    ["sessions", "archived_sessions"]
        .iter()
        .find_map(|directory| find(&home.join(directory), suffix))
}

fn stop_codex_server(server: &CodexServer) {
    let Ok(mut server) = server.0.lock() else {
        return;
    };
    let Some(mut child) = server.child.take() else {
        return;
    };
    #[cfg(unix)]
    {
        // Runs while Lite quits, so the grace is short: two seconds for a clean exit, then a kill.
        let _ = Command::new("kill")
            .args(["-TERM", &child.id().to_string()])
            .status();
        for _ in 0..40 {
            if child.try_wait().ok().flatten().is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    #[cfg(windows)]
    {
        let _ = child.kill();
        let _ = child.wait();
    }
}

// An interactive login shell is what loads the configuration that puts version-manager directories on
// PATH, so it is the only lookup that finds a CLI installed through nvm. Bash reads its login profile
// instead of its rc file when it is both, and nvm installs into the rc file, so Bash sources that file
// itself. NULs fence the PATH off from whatever startup files print ahead of it and exit traps print
// after it.
#[cfg(unix)]
fn shell_path(shell: &str) -> Option<String> {
    Command::new(shell)
        .args([
            "-lic",
            "[ -n \"$BASH_VERSION\" ] && [ -f \"$HOME/.bashrc\" ] && . \"$HOME/.bashrc\"; printf '\\0%s\\0' \"$PATH\"",
        ])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| {
            let text = String::from_utf8_lossy(&output.stdout);
            text.split('\0')
                .nth(1)
                .filter(|path| !path.is_empty())
                .map(str::to_owned)
        })
}

// Claude's installer puts its CLI in ~/.local/bin and leaves PATH to the user, so on a fresh account
// nothing finds what Lite just installed. That directory is searched last, after the user's own PATH.
fn user_path() -> Option<String> {
    let path = path_cache().lock().ok().and_then(|path| path.clone());
    #[cfg(windows)]
    let path = path.or_else(|| std::env::var("PATH").ok());
    // An empty entry means the current folder, which must never supply a CLI.
    let mut directories: Vec<_> = std::env::split_paths(&path?)
        .filter(|directory| !directory.as_os_str().is_empty())
        .collect();
    if let Some(local) = std::env::home_dir().map(|home| home.join(".local").join("bin"))
        && !directories.contains(&local)
    {
        directories.push(local);
    }
    std::env::join_paths(directories).ok()?.into_string().ok()
}

// An account shell that does not speak this command leaves nothing usable, so the search falls back to
// the POSIX shell rather than losing every provider CLI.
// Asking costs a login shell, so the answer is cached until Lite itself installs a CLI that changes it.
#[cfg(unix)]
fn path_cache() -> &'static Mutex<Option<String>> {
    static PATH: std::sync::OnceLock<Mutex<Option<String>>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        Mutex::new(
            shell_path(&CommandBuilder::new_default_prog().get_shell())
                .or_else(|| shell_path("/bin/sh")),
        )
    })
}

#[cfg(unix)]
fn refresh_user_path() {
    let refreshed = shell_path(&CommandBuilder::new_default_prog().get_shell())
        .or_else(|| shell_path("/bin/sh"));
    if let Ok(mut path) = path_cache().lock() {
        *path = refreshed;
    }
}

#[cfg(windows)]
fn path_cache() -> &'static Mutex<Option<String>> {
    static PATH: std::sync::OnceLock<Mutex<Option<String>>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| Mutex::new(None))
}

// Git's installer adds itself to the machine PATH, which Lite did not start with.
#[cfg(windows)]
fn refresh_user_path() {
    let refreshed = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "[Environment]::GetEnvironmentVariable('Path','User') + ';' + [Environment]::GetEnvironmentVariable('Path','Machine')",
        ])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|path| path.trim().to_owned())
        .filter(|path| !path.is_empty());
    if let Some(refreshed) = refreshed
        && let Ok(mut path) = path_cache().lock()
    {
        *path = Some(format!(
            "{refreshed};{}",
            std::env::var("PATH").unwrap_or_default()
        ));
    }
}

// Keys live in one owner-only file beside Lite's other local state, which is what the Codex and Kimi
// CLIs already do with their own credentials, and it survives updates because the updater replaces the
// bundle and not the data directory. A key is handed to a session through the environment variable its
// CLI already reads, so nothing is copied into provider configuration.
// Codex only knows the models in its own catalog, and it warns and guesses the limits for any other
// one. It reads a replacement catalog from a file, so the bundled catalog is read back and this
// provider's models appended to it: cloning an entry keeps whatever shape that Codex version expects,
// and keeping the built-in models leaves the rest of Codex working. The bundled catalog is asked for by
// name so a launch never waits on Codex refreshing its models over the network. Every failure here
// returns None and leaves the warning in place, because a catalog Codex cannot parse would stop it from
// starting.
fn codex_catalog<R: Runtime>(app: &AppHandle<R>, provider: &CodexProvider) -> Option<PathBuf> {
    let mut probe = agent_cli(app, "codex", None)?;
    probe.args(["debug", "models", "--bundled"]);
    let output = probe
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let mut catalog: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let models = catalog.get_mut("models")?.as_array_mut()?;
    let template = models.first()?.clone();
    let mut changed = false;
    for model in provider.models {
        if models
            .iter()
            .any(|entry| entry.get("slug").and_then(serde_json::Value::as_str) == Some(model.slug))
        {
            continue;
        }
        let mut entry = template.clone();
        let fields = entry.as_object_mut()?;
        for (key, value) in [
            ("slug", serde_json::json!(model.slug)),
            ("display_name", serde_json::json!(model.display_name)),
            ("description", serde_json::json!(model.description)),
            ("context_window", serde_json::json!(1_048_576)),
            ("max_context_window", serde_json::json!(1_048_576)),
            ("effective_context_window_percent", serde_json::json!(95)),
            ("default_reasoning_level", serde_json::json!("high")),
            ("visibility", serde_json::json!("list")),
            (
                "input_modalities",
                if model.images {
                    serde_json::json!(["text", "image"])
                } else {
                    serde_json::json!(["text"])
                },
            ),
            (
                "truncation_policy",
                serde_json::json!({"mode": provider.truncation, "limit": 10000}),
            ),
            // How the provider itself declares the tools Codex offers it.
            ("apply_patch_tool_type", serde_json::json!("freeform")),
            ("shell_type", serde_json::json!(provider.shell_type)),
            ("web_search_tool_type", serde_json::json!("text")),
            ("supports_reasoning_summaries", serde_json::json!(true)),
            ("default_reasoning_summary", serde_json::json!("none")),
            (
                "supports_image_detail_original",
                serde_json::json!(model.images),
            ),
            // Capabilities and cache keys that belong to the model this entry was cloned from.
            ("comp_hash", serde_json::Value::Null),
            ("availability_nux", serde_json::Value::Null),
            ("upgrade", serde_json::Value::Null),
            ("tool_mode", serde_json::json!(provider.tool_mode)),
            ("multi_agent_version", serde_json::Value::Null),
            ("multi_agent_reasoning_effort", serde_json::Value::Null),
            (
                "use_responses_lite",
                serde_json::json!(provider.responses_lite),
            ),
            ("supports_search_tool", serde_json::json!(false)),
            (
                "supports_reasoning_summary_parameter",
                serde_json::json!(false),
            ),
            ("support_verbosity", serde_json::json!(false)),
            ("default_verbosity", serde_json::Value::Null),
            (
                "include_skills_usage_instructions",
                serde_json::json!(false),
            ),
            (
                "include_plugin_usage_instructions",
                serde_json::json!(false),
            ),
            ("include_apps_usage_instructions", serde_json::json!(false)),
            ("additional_speed_tiers", serde_json::json!([])),
            ("service_tiers", serde_json::json!([])),
        ] {
            if fields.contains_key(key) {
                fields.insert(key.to_owned(), value);
            }
        }
        // Reasoning levels describe the provider, not the model this entry was cloned from.
        fields.insert(
            "supported_reasoning_levels".to_owned(),
            serde_json::Value::Array(
                provider
                    .levels
                    .iter()
                    .map(|(effort, description)| {
                        serde_json::json!({"effort": effort, "description": description})
                    })
                    .collect(),
            ),
        );
        models.push(entry);
        changed = true;
    }
    changed.then_some(())?;
    let path = app
        .path()
        .app_data_dir()
        .ok()?
        .join(format!("codex-models-{}.json", provider.id));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).ok()?;
    }
    let text = serde_json::to_string(&catalog).ok()?;
    AtomicFile::new(&path, AllowOverwrite)
        .write(|file| file.write_all(text.as_bytes()))
        .ok()?;
    Some(path)
}

fn api_keys_path<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join("api-keys.json"))
}

// The new-session picker's own view of a provider. Every model and level it can offer comes from
// CODEX_PROVIDERS, so a slug or level the picker shows is one the catalog handed Codex already carries.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CodexPicker {
    id: &'static str,
    models: Vec<(&'static str, &'static str)>,
    levels: Vec<&'static str>,
    model_choice: bool,
}

#[tauri::command]
fn codex_pickers() -> Vec<CodexPicker> {
    CODEX_PROVIDERS
        .iter()
        .filter(|provider| !provider.models.is_empty())
        .map(|provider| CodexPicker {
            id: provider.id,
            models: provider
                .models
                .iter()
                .map(|model| (model.slug, model.label))
                .collect(),
            levels: provider.levels.iter().map(|(level, _)| *level).collect(),
            model_choice: provider.model_choice,
        })
        .collect()
}

fn codex_provider(id: Option<&str>) -> Option<CodexProvider> {
    CODEX_PROVIDERS
        .iter()
        .copied()
        .find(|provider| Some(provider.id) == id)
}

fn api_key_env(agent: &str, provider: Option<&str>) -> Option<(&'static str, &'static str)> {
    if agent == "codex"
        && let Some(provider) = codex_provider(provider)
    {
        return Some((provider.id, provider.env_key));
    }
    match (agent, provider) {
        ("claude", _) => Some(("claude", "ANTHROPIC_API_KEY")),
        ("codex", _) => Some(("codex", "OPENAI_API_KEY")),
        ("gemini", _) => Some(("gemini", "GEMINI_API_KEY")),
        ("kimi", _) => Some(("kimi", "MOONSHOT_API_KEY")),
        _ => None,
    }
}

fn saved_api_key<R: Runtime>(
    app: &AppHandle<R>,
    agent: &str,
    provider: Option<&str>,
) -> Option<String> {
    let (name, _) = api_key_env(agent, provider)?;
    load_api_keys(app).remove(name)
}

fn load_api_keys<R: Runtime>(app: &AppHandle<R>) -> HashMap<String, String> {
    api_keys_path(app)
        .ok()
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

// The file is created owner-only rather than made so afterwards, so no save leaves it readable for a
// moment between the rename and the change of mode.
fn write_api_keys<R: Runtime>(
    app: &AppHandle<R>,
    keys: &HashMap<String, String>,
) -> Result<(), String> {
    let path = api_keys_path(app)?;
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    }
    let contents = serde_json::to_vec(keys).map_err(|error| error.to_string())?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    AtomicFile::new(&path, AllowOverwrite)
        .write_with_options(|file| file.write_all(&contents), options)
        .map_err(|error| error.to_string())
}

// One email can sign in to several workspaces.
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct AccountIdentity {
    email: Option<String>,
    organization: Option<String>,
    plan: Option<String>,
}

// A CLI as an account's sessions run it, for non-interactive status and usage checks.
fn agent_cli<R: Runtime>(
    app: &AppHandle<R>,
    agent: &str,
    account: Option<&str>,
) -> Option<Command> {
    let mut command = Command::new(resolve_executable(agent_executable(agent)?)?);
    command
        .env("PATH", user_path()?)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    if let Some(account) = account {
        let home = provider_home(app, agent, Some(account)).ok()?;
        if agent == "gemini" {
            command
                .args(["--gemini_dir", &path_text(&home)])
                .env("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "1");
        } else {
            command.env(provider_home_parts(agent)?.0, home);
        }
    }
    Some(command)
}

// Claude Code reports its own sign-in, per config folder, so a named account is asked the same way as
// the default one and Lite never looks where either keeps its credentials. Signed in through a key, Claude
// names no one, so the identity inside is only there for an account sign-in.
fn claude_identity<R: Runtime>(
    app: &AppHandle<R>,
    account: Option<&str>,
    fresh: bool,
) -> Option<Option<AccountIdentity>> {
    static CACHE: Mutex<
        BTreeMap<Option<String>, (Instant, SystemTime, Option<Option<AccountIdentity>>)>,
    > = Mutex::new(BTreeMap::new());
    cached_account(&CACHE, account, fresh, None, || {
        let mut command = agent_cli(app, "claude", account)?;
        command.args(["auth", "status", "--json"]);
        // Signed out exits with an error, still printing the same summary.
        let status: serde_json::Value =
            serde_json::from_slice(&command.output().ok()?.stdout).ok()?;
        let text = |key: &str| status[key].as_str().map(str::to_owned);
        Some((status["loggedIn"] == true).then(|| {
            let plan = text("subscriptionType");
            // On a personal Claude plan orgName repeats the user's name.
            let organization = match plan.as_deref() {
                Some("team" | "enterprise") | None => text("orgName"),
                _ => None,
            };
            Some(AccountIdentity {
                email: Some(text("email")?),
                organization,
                plan,
            })
        }))
    })
}

fn codex_identity(
    response: &serde_json::Value,
) -> (Option<CliAuthMethod>, Option<AccountIdentity>) {
    let account = &response["account"];
    match account["type"].as_str() {
        Some("chatgpt") => (
            Some(CliAuthMethod::Provider),
            Some(AccountIdentity {
                email: account["email"].as_str().map(str::to_owned),
                organization: account["workspaceName"].as_str().map(str::to_owned),
                plan: account["planType"].as_str().map(str::to_owned),
            }),
        ),
        Some("apiKey") => (Some(CliAuthMethod::ApiKey), None),
        _ => (None, None),
    }
}

fn antigravity_identity<R: Runtime>(
    app: &AppHandle<R>,
    account: Option<&str>,
) -> Option<Option<AccountIdentity>> {
    let output = agent_cli(app, "gemini", account)?
        .args(["login", "--status"])
        .output()
        .ok()?;
    let stdout = output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout))?;
    let line = stdout
        .lines()
        .find_map(|l| l.trim().strip_prefix("Signed in as "))?
        .trim_end_matches('.');
    let (email, plan) = line
        .rsplit_once(" (")
        .map_or((line.trim(), None), |(e, p)| {
            let plan = p
                .strip_suffix(')')
                .map(str::trim)
                .filter(|m| !m.eq_ignore_ascii_case("Google OAuth"));
            (e.trim(), plan.map(str::to_owned))
        });
    Some((!email.is_empty()).then(|| AccountIdentity {
        email: Some(email.to_owned()),
        organization: None,
        plan,
    }))
}

fn quota_reset(value: &serde_json::Value) -> Option<u64> {
    value
        .as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.timestamp().max(0) as u64)
}

fn antigravity_limits<R: Runtime>(
    app: &AppHandle<R>,
    account: Option<&str>,
    fresh: bool,
    newer_than: Option<SystemTime>,
) -> Vec<UsageWindow> {
    static CACHE: Mutex<BTreeMap<Option<String>, (Instant, SystemTime, Vec<UsageWindow>)>> =
        Mutex::new(BTreeMap::new());
    cached_account(&CACHE, account, fresh, newer_than, || {
        let mut child = agent_cli(app, "gemini", account)?
            .args(["usage", "--json"])
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        let mut stdout = Vec::new();
        let windows: Vec<_> = wait_with_timeout(&mut child, Duration::from_secs(5))
            .filter(|s| s.success())
            .and_then(|_| child.stdout.take()?.read_to_end(&mut stdout).ok())
            .and_then(|_| serde_json::from_slice::<serde_json::Value>(&stdout).ok())
            .and_then(|r| r.pointer("/command/data/groups")?.as_array().cloned())
            .into_iter()
            .flatten()
            .flat_map(|g| g["buckets"].as_array().cloned().unwrap_or_default())
            .filter_map(|b| {
                antigravity_quota_window(b["id"].as_str()?, &b, quota_reset(&b["reset_time"]))
            })
            .collect();
        (!windows.is_empty()).then_some(windows)
    })
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
enum CliAuthMethod {
    Provider,
    ApiKey,
}

// A key's first characters, as Platform shows them: enough to tell which vendor's key it is, never its
// last four and never more than eleven.
fn key_hint(key: &str) -> String {
    let key = key.trim();
    key.chars()
        .take(key.chars().count().saturating_sub(4).min(11))
        .collect()
}

// Only the presence of Kimi's sign-in is checked. Custom providers have no Kimi plan.
fn kimi_signed_in<R: Runtime>(app: &AppHandle<R>) -> bool {
    provider_home(app, "kimi", None)
        .is_ok_and(|home| home.join("credentials/kimi-code.json").is_file())
}

fn http_client(timeout: Duration) -> reqwest::blocking::ClientBuilder {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::blocking::Client::builder().timeout(timeout)
}

// Kimi prints a single ready line with a loopback port and a token valid only for this server.
fn kimi_quota(stdout: std::process::ChildStdout) -> Option<serde_json::Value> {
    let mut line = String::new();
    BufReader::new(stdout.take(4096))
        .read_line(&mut line)
        .ok()?;
    let ready: serde_json::Value = serde_json::from_str(&line).ok()?;
    let port: u16 = ready["origin"]
        .as_str()?
        .strip_prefix("http://127.0.0.1:")?
        .parse()
        .ok()?;
    let response = http_client(Duration::from_secs(5))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?
        .get(format!("http://127.0.0.1:{port}/api/v1/oauth/usage"))
        .bearer_auth(ready["token"].as_str()?)
        .send()
        .ok()?
        .error_for_status()
        .ok()?;
    serde_json::from_reader(BufReader::new(response.take(65_536))).ok()
}

// Refresh can overlap a read. Quitting takes all in-flight servers and closes the set to new ones.
static KIMI_SERVERS: Mutex<Option<BTreeMap<u32, std::process::Child>>> =
    Mutex::new(Some(BTreeMap::new()));

fn kimi_limits<R: Runtime>(app: &AppHandle<R>, fresh: bool) -> Vec<UsageWindow> {
    static CACHE: Mutex<BTreeMap<Option<String>, (Instant, SystemTime, Vec<UsageWindow>)>> =
        Mutex::new(BTreeMap::new());
    cached_account(&CACHE, None, fresh, None, || {
        let mut command = agent_cli(app, "kimi", None)?;
        command
            .args(["web", "--json", "--port", "0"])
            // A starting server would otherwise refresh every configured provider's models and save changes.
            .env("KIMI_CODE_MODEL_CATALOG_REFRESH_ON_START", "0")
            .env("KIMI_DISABLE_TELEMETRY", "1")
            .stdout(Stdio::piped());
        let (pid, stdout) = {
            let mut running = KIMI_SERVERS.lock().ok()?;
            let servers = running.as_mut()?;
            let mut child = spawn_group(&mut command).ok()?;
            let stdout = child.stdout.take().expect("Kimi output requested a pipe");
            let pid = child.id();
            servers.insert(pid, child);
            (pid, stdout)
        };
        // Bound startup as well as the request, and reap the server even if it never reports ready.
        let (send, receive) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let _ = send.send(kimi_quota(stdout));
        });
        let result = receive.recv_timeout(Duration::from_secs(5));
        let mut running = KIMI_SERVERS.lock().ok()?;
        stop_group(running.as_mut()?.remove(&pid)?);
        drop(running);
        let response = result.ok()??;
        let usages = response.pointer("/data/quota/usages")?;
        Some(
            [("limit5h", 300), ("limit7d", 10080)]
                .into_iter()
                .filter_map(|(key, minutes)| {
                    let limit = &usages[key];
                    Some(UsageWindow {
                        label: limit_label(Some(minutes)),
                        used_percent: limit["usedRatio"].as_f64()? * 100.0,
                        resets_at: quota_reset(&limit["resetAt"]),
                        window_minutes: Some(minutes),
                    })
                })
                .collect(),
        )
    })
}

fn kimi_custom_auth<R: Runtime>(app: &AppHandle<R>) -> Option<CliAuthMethod> {
    let home = provider_home(app, "kimi", None).ok()?;
    if !home.join("config.toml").is_file() {
        return None;
    }
    // Ask the CLI for its public summary; its configuration and credentials stay its own.
    let output = agent_cli(app, "kimi", None)?
        .args(["provider", "list"])
        .output()
        .ok()?;
    (output.status.success()
        && String::from_utf8_lossy(&output.stdout)
            .lines()
            .any(|line| line.contains("  type=") && !line.contains("  source=oauth")))
    .then_some(CliAuthMethod::Provider)
}

fn codex_provider_configured<R: Runtime>(app: &AppHandle<R>, provider: &CodexProvider) -> bool {
    codex_profile_exists(app, provider.codex_key)
        || codex_declares_provider(app, provider.codex_key)
}

fn cli_auth<R: Runtime>(app: &AppHandle<R>, name: &str) -> Option<CliAuthMethod> {
    if let Some(provider) = codex_provider(Some(name)) {
        return codex_provider_configured(app, &provider).then_some(CliAuthMethod::ApiKey);
    }
    match name {
        "kimi" => kimi_custom_auth(app),
        "qwen" => provider_home(app, "qwen", None)
            .is_ok_and(|home| home.join("oauth_creds.json").is_file())
            .then_some(CliAuthMethod::Provider),
        _ => None,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProviderAuth {
    name: String,
    // None identifies the default sign-in.
    account: Option<String>,
    key_hint: Option<String>,
    cli_auth_method: Option<CliAuthMethod>,
    identity: Option<AccountIdentity>,
    // The account's own week, for the meter on its new-session card and in its account menu.
    week: Option<UsageWindow>,
}

#[tauri::command]
async fn provider_auth<R: Runtime>(
    app: AppHandle<R>,
    accounts: HashMap<String, Vec<String>>,
) -> Result<Vec<ProviderAuth>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let keys = load_api_keys(&app);
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs());
        let entry = |name: &'static str, account: Option<String>| {
            // Only the key's first characters travel to the interface, and never for a named account,
            // which does not use the key.
            let hint = keys
                .get(name)
                .filter(|_| account.is_none())
                .map(|key| key_hint(key));
            let ((cli_auth_method, identity), week) = if name == "claude" {
                let identity = claude_identity(&app, account.as_deref(), true);
                (
                    (
                        identity.is_some().then_some(CliAuthMethod::Provider),
                        identity.flatten(),
                    ),
                    // A key saved in Lite runs the sessions, so the subscription's week is not theirs.
                    claude_limits(&app, account.as_deref())
                        .into_iter()
                        .find(|window| hint.is_none() && window.label == "Week"),
                )
            } else if name == "codex" {
                with_codex_server(&app, account.as_deref(), true, |server| {
                    let responses =
                        codex_requests(server, &[(1, "account/read", serde_json::json!({}))])?;
                    let (method, identity) =
                        responses.get(&1).map(codex_identity).unwrap_or_default();
                    // Only a ChatGPT sign-in has rate limits, and failing to read them leaves the
                    // sign-in standing.
                    let week = (hint.is_none() && matches!(method, Some(CliAuthMethod::Provider)))
                        .then(|| {
                            codex_requests(
                                server,
                                &[(1, "account/rateLimits/read", serde_json::json!({}))],
                            )
                            .ok()
                        })
                        .flatten()
                        .and_then(|responses| {
                            codex_windows(responses.get(&1))
                                .into_iter()
                                .find(|window| window.label == "Week")
                        });
                    Ok(((method, identity), week))
                })
                .unwrap_or_default()
            } else if name == "gemini" {
                let identity = antigravity_identity(&app, account.as_deref());
                let week = (hint.is_none() && identity.is_some())
                    .then(|| {
                        let windows = antigravity_limits(&app, account.as_deref(), true, None);
                        windows
                            .iter()
                            .find(|window| window.label == "Gemini · Week")
                            .or_else(|| {
                                windows
                                    .iter()
                                    .find(|window| window.label.ends_with(" · Week"))
                            })
                            .cloned()
                    })
                    .flatten();
                (
                    (
                        identity.is_some().then_some(CliAuthMethod::Provider),
                        identity.flatten(),
                    ),
                    week,
                )
            } else if name == "kimi" && kimi_signed_in(&app) {
                let week = hint
                    .is_none()
                    .then(|| kimi_limits(&app, false))
                    .into_iter()
                    .flatten()
                    .find(|window| window.label == "Week");
                ((Some(CliAuthMethod::Provider), None), week)
            } else {
                ((cli_auth(&app, name), None), None)
            };
            ProviderAuth {
                name: name.to_owned(),
                key_hint: hint,
                account,
                cli_auth_method,
                identity,
                // A cached week that has reset says nothing of the new one.
                week: week.filter(|week| week.resets_at.is_none_or(|reset| reset > now)),
            }
        };
        // Several of these ask a CLI, so they run side by side.
        thread::scope(|scope| {
            SUPPORTED_KEYS
                .iter()
                .copied()
                .chain(["qwen"])
                .map(|name| (name, None))
                .chain(["claude", "codex", "gemini"].into_iter().flat_map(|name| {
                    accounts
                        .get(name)
                        .into_iter()
                        .flatten()
                        .cloned()
                        .map(move |account| (name, Some(account)))
                }))
                .map(|(name, account)| scope.spawn(|| entry(name, account)))
                .collect::<Vec<_>>()
                .into_iter()
                .map(|check| {
                    check
                        .join()
                        .map_err(|_| "Could not check sign-ins".to_owned())
                })
                .collect()
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn save_api_key<R: Runtime>(
    app: AppHandle<R>,
    name: String,
    key: String,
) -> Result<(), String> {
    let key = key.trim().to_owned();
    if key.is_empty() {
        return Err("Enter an API key".into());
    }
    if !SUPPORTED_KEYS.contains(&name.as_str()) {
        return Err("Unknown provider".into());
    }
    let mut keys = load_api_keys(&app);
    keys.insert(name, key);
    write_api_keys(&app, &keys)
}

#[tauri::command]
async fn delete_api_key(app: AppHandle, name: String) -> Result<(), String> {
    let mut keys = load_api_keys(&app);
    if keys.remove(&name).is_some() {
        return write_api_keys(&app, &keys);
    }
    Ok(())
}

// A launched app inherits a bare PATH, and the PATH given to a child is not used to find the program
// itself, so anything Lite runs has to be located in the user's own PATH first and run by full path.
fn resolve_executable(name: &str) -> Option<PathBuf> {
    let path = user_path()?;
    std::env::split_paths(&path).find_map(|directory| {
        #[cfg(windows)]
        {
            ["exe", "cmd", "bat"]
                .iter()
                .map(|extension| directory.join(format!("{name}.{extension}")))
                .find(|candidate| candidate.is_file())
        }
        #[cfg(unix)]
        {
            let candidate = directory.join(name);
            candidate.is_file().then_some(candidate)
        }
    })
}

fn executable_exists(name: &str) -> bool {
    resolve_executable(name).is_some()
}

fn agent_executable(agent: &str) -> Option<&'static str> {
    match agent {
        "claude" => Some("claude"),
        "codex" => Some("codex"),
        "gemini" => Some("agy"),
        "kimi" => Some("kimi"),
        "qwen" => Some("qwen"),
        _ => None,
    }
}

fn agent_builder(agent: &str) -> Result<CommandBuilder, String> {
    let executable = agent_executable(agent).ok_or("Unknown session type")?;
    let path = resolve_executable(executable)
        .ok_or_else(|| format!("Could not find {executable} in your PATH"))?;
    Ok(CommandBuilder::new(path))
}

fn session_arguments(launch: &SessionCommand<'_>) -> Result<Vec<String>, String> {
    let SessionCommand {
        agent,
        resume,
        session_id,
        provider_session_id,
        fork,
        pick,
        ..
    } = *launch;
    // A fork copies a saved conversation and then starts as a new one would.
    let fork = match (agent, fork) {
        ("claude", Some(parent)) => vec!["--resume".into(), parent.into(), "--fork-session".into()],
        ("codex", Some(parent)) => vec!["fork".into(), parent.into()],
        _ => Vec::new(),
    };
    match agent {
        // `/resume` as the opening prompt lists the saved conversations, after any trust prompt.
        "claude" => Ok([
            if resume { "--resume" } else { "--session-id" }.into(),
            provider_session_id.unwrap_or(session_id).into(),
        ]
        .into_iter()
        .chain(pick.then(|| "/resume".into()))
        .collect()),
        "qwen" => Ok(vec![
            if resume { "--resume" } else { "--session-id" }.into(),
            session_id.into(),
        ]),
        "gemini" => Ok(provider_session_id
            .map(|id| vec!["--conversation".into(), id.into()])
            .unwrap_or_default()),
        // `resume` without an id lists the saved conversations.
        "codex" => Ok(match provider_session_id {
            Some(id) => vec!["resume".into(), id.into()],
            None if pick => vec!["resume".into()],
            None => Vec::new(),
        }),
        "kimi" => Ok(provider_session_id
            .map(|id| vec!["--session".into(), id.into()])
            .unwrap_or_default()),
        "shell" => Ok(Vec::new()),
        _ => Err("Unknown session type".into()),
    }
    .map(|arguments| [fork, arguments].concat())
}

// Flags the user typed for a session, split as a shell would. A flag that takes control of which
// conversation starts or resumes, or replaces the settings and title Lite reads usage and resume from,
// is refused; a shell ignores the field.
fn session_flags(agent: &str, flags: Option<&str>) -> Result<Vec<String>, String> {
    let Some(flags) = flags.filter(|_| agent != "shell") else {
        return Ok(Vec::new());
    };
    let flags =
        shell_words::split(flags).map_err(|error| format!("Could not read the flags: {error}"))?;
    let conflict = |flag: &String| {
        format!(
            "{flag} conflicts with how Lite starts and tracks this session. Remove it from the flags."
        )
    };
    let refused = match agent {
        "claude" | "gemini" | "kimi" | "qwen" => {
            const COMMON: &[&str] = &["--resume", "-r", "--continue", "-c"];
            let (blocked, shorts): (&[&str], &[char]) = match agent {
                "claude" => (
                    &[
                        "--session-id",
                        "--settings",
                        "--fork-session",
                        "--from-pr",
                        "--teleport",
                        "--cloud",
                        "--bg",
                        "--background",
                        "--worktree",
                        "--bare",
                        "--no-session-persistence",
                        "--environment",
                    ],
                    &['c', 'r', 'w'],
                ),
                "gemini" => (
                    &["--conversation", "--settings", "--gemini_dir"],
                    &['c', 'r'],
                ),
                "kimi" => (
                    &[
                        "--session",
                        "-S",
                        "-C",
                        "--work-dir",
                        "-w",
                        "--agent",
                        "--agent-file",
                    ],
                    &['S', 'c', 'C', 'r', 'w'],
                ),
                _ => (&["--session-id"], &['c', 'r']),
            };
            flags.iter().find_map(|flag| {
                let name = flag.split('=').next().unwrap_or_default();
                if COMMON.contains(&name) || blocked.contains(&name) {
                    Some(conflict(flag))
                } else if flag
                    .strip_prefix('-')
                    .is_some_and(|s| !s.starts_with('-') && s.contains(shorts))
                {
                    // Short options combine and take attached values; session and worktree selectors
                    // must not replace the conversation or workspace Lite owns.
                    Some(format!(
                        "{flag} can change the conversation or workspace through a short option. Write attached values separately, for example -n mycar."
                    ))
                } else {
                    None
                }
            })
        }
        "codex" => {
            // A config override is the word after `-c` or `--config`, or the text attached to
            // either. Only its key is checked: a `tui` table replaces the whole table, so it drops
            // Lite's title as surely as naming `terminal_title`.
            let mut after_config = false;
            flags
                .iter()
                .find(|flag| {
                    let setting = if after_config {
                        Some(flag.as_str())
                    } else {
                        flag.strip_prefix("--config=")
                            .or_else(|| {
                                flag.strip_prefix("-c")
                                    .map(|rest| rest.strip_prefix('=').unwrap_or(rest))
                            })
                            .filter(|setting| !setting.is_empty())
                    };
                    after_config = matches!(flag.as_str(), "-c" | "--config");
                    let key = setting
                        .and_then(|setting| setting.split('=').next())
                        .map(str::trim);
                    matches!(flag.as_str(), "resume" | "fork")
                        || matches!(
                            flag.split('=').next(),
                            Some("--remote" | "--cd" | "--worktree")
                        )
                        || flag.starts_with("-C")
                        || key.is_some_and(|key| key == "tui" || key.contains("terminal_title"))
                })
                .map(conflict)
        }
        _ if flags.is_empty() => None,
        _ => return Err("Unknown session type".into()),
    };
    refused.map_or(Ok(flags), Err)
}

// The dialog asks before it clones or creates anything, so a refused flag is corrected there rather
// than left in a session that cannot start.
#[tauri::command]
fn check_session_flags(agent: String, flags: String) -> Result<(), String> {
    session_flags(&agent, Some(&flags)).map(drop)
}

// Whether Codex's own configuration states something, asked line by line so the file is never parsed
// and never held in memory. Only section headers and key names are ever looked for; provider
// credentials in that file are never read.
fn codex_config_states(path: &Path, stated: impl Fn(&str) -> bool) -> bool {
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .any(|line| stated(&line))
}

fn codex_declares_provider<R: Runtime>(app: &AppHandle<R>, provider: &str) -> bool {
    let Ok(home) = provider_home(app, "codex", None) else {
        return false;
    };
    let header = format!("[model_providers.{provider}]");
    codex_config_states(&home.join("config.toml"), |line| line.trim() == header)
}

// A catalog is a replacement rather than a merge, so one the user configured is left to win. A profile
// carries its catalog only for a launch that names it, so its file is asked only then.
fn codex_declares_catalog<R: Runtime>(app: &AppHandle<R>, provider: &str, profile: bool) -> bool {
    let Ok(home) = provider_home(app, "codex", None) else {
        return false;
    };
    std::iter::once(home.join("config.toml"))
        .chain(profile.then(|| home.join(format!("{provider}.config.toml"))))
        .any(|path| {
            codex_config_states(&path, |line| {
                line.trim_start().starts_with("model_catalog_json")
            })
        })
}

fn codex_profile_exists<R: Runtime>(app: &AppHandle<R>, provider: &str) -> bool {
    provider_home(app, "codex", None)
        .is_ok_and(|home| home.join(format!("{provider}.config.toml")).is_file())
}

fn qwen_session_path<R: Runtime>(app: &AppHandle<R>, session_id: &str) -> Option<PathBuf> {
    let projects = provider_home(app, "qwen", None)
        .and_then(|home| fs::read_dir(home.join("projects")).map_err(|error| error.to_string()))
        .ok()?;
    let expected = format!("{session_id}.jsonl");
    projects.flatten().take(512).find_map(|project| {
        let path = project.path().join("chats").join(&expected);
        path.is_file().then_some(path)
    })
}

fn kimi_context<R: Runtime>(app: &AppHandle<R>, session_id: &str) -> Option<UsageSnapshot> {
    let path = fs::read_dir(provider_home(app, "kimi", None).ok()?.join("sessions"))
        .ok()?
        .flatten()
        .take(512)
        .map(|w| w.path().join(session_id).join("agents/main/wire.jsonl"))
        .find(|path| path.is_file())?;
    let tail = file_tail(&path)?;
    let records = || {
        tail.lines()
            .rev()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
    };
    // Every request names the model and thinking effort it ran with, so the newest names the current pair.
    let request = records().find(|r| r["type"] == "llm.request");
    let tokens: u64 = records().find_map(|r| {
        (r["type"] == "usage.record" && r["usageScope"] == "turn").then(|| {
            [
                "inputOther",
                "inputCacheRead",
                "inputCacheCreation",
                "output",
            ]
            .iter()
            .filter_map(|k| r["usage"][k].as_u64())
            .sum()
        })
    })?;
    (tokens > 0).then(|| UsageSnapshot {
        model: request
            .as_ref()
            .and_then(|r| r["model"].as_str())
            .map(str::to_owned),
        reasoning: request
            .as_ref()
            .and_then(|r| r["thinkingEffort"].as_str())
            .map(str::to_owned),
        context_tokens: Some(tokens),
        ..UsageSnapshot::default()
    })
}

// Kimi groups sessions under an opaque per-directory key that its workspace index maps back to a path.
fn kimi_workspace_key<R: Runtime>(app: &AppHandle<R>, cwd: &Path) -> Option<String> {
    let bytes = fs::read(
        provider_home(app, "kimi", None)
            .ok()?
            .join("workspaces.json"),
    )
    .ok()?;
    let index: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    index
        .get("workspaces")?
        .as_object()?
        .iter()
        .find(|(key, workspace)| {
            is_provider_session_id(key)
                && workspace
                    .get("root")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|root| fs::canonicalize(root).ok())
                    .is_some_and(|root| root == cwd)
        })
        .map(|(key, _)| key.clone())
}

// Launching Kimi without an id attaches to whatever session the directory already has rather than making
// one, so the session a tab is showing is that directory's most recent, and a tab records it by claiming
// it. A second tab there attaches to the same session until `/new` gives it one of its own to claim.
fn kimi_current_session<R: Runtime>(app: &AppHandle<R>, cwd: &Path) -> Option<String> {
    let key = kimi_workspace_key(app, cwd)?;
    let home = provider_home(app, "kimi", None).ok()?;
    fs::read_dir(home.join("sessions").join(key))
        .ok()?
        .flatten()
        .filter_map(|session| {
            let name = session.file_name().to_str()?.to_owned();
            if !session.file_type().ok()?.is_dir() || !is_provider_session_id(&name) {
                return None;
            }
            Some((session.metadata().ok()?.modified().ok()?, name))
        })
        .max_by(|left, right| left.0.cmp(&right.0))
        .map(|(_, name)| name)
}

// Only this directory's group is read, so a Kimi session started elsewhere is never claimed by this tab.
fn kimi_session_ids<R: Runtime>(app: &AppHandle<R>, cwd: &Path) -> HashSet<String> {
    let mut ids = HashSet::new();
    let Some(key) = kimi_workspace_key(app, cwd) else {
        return ids;
    };
    let Ok(home) = provider_home(app, "kimi", None) else {
        return ids;
    };
    let Ok(sessions) = fs::read_dir(home.join("sessions").join(key)) else {
        return ids;
    };
    for session in sessions.flatten() {
        if !session.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        if let Some(name) = session.file_name().to_str()
            && is_provider_session_id(name)
        {
            ids.insert(name.to_owned());
        }
    }
    ids
}

struct SessionCommand<'a> {
    agent: &'a str,
    provider: Option<&'a str>,
    // The named account the session signs in with; the default account has none.
    account: Option<&'a str>,
    model: Option<&'a str>,
    reasoning_effort: Option<&'a str>,
    flags: &'a [String],
    resume: bool,
    session_id: &'a str,
    provider_session_id: Option<&'a str>,
    fork: Option<&'a str>,
    // The new session opens on the CLI's own list of saved conversations.
    pick: bool,
}

fn antigravity_settings(title: &str, api_key: bool) -> String {
    let mut settings = serde_json::json!({
        "title": { "type": "command", "command": title, "enabled": true }
    });
    if api_key {
        settings["modelProvider"] = "gemini".into();
    }
    settings.to_string()
}

impl SessionCommand<'_> {
    fn uses_account_profile(&self) -> bool {
        self.agent == "codex"
            && self.account.is_some()
            && !self.flags.iter().any(|flag| {
                flag == "--profile" || flag.starts_with("--profile=") || flag.starts_with("-p")
            })
    }
}

fn apply_account_home(
    command: &mut CommandBuilder,
    agent: &str,
    home: &Path,
) -> Result<(), String> {
    if agent == "gemini" {
        command.args(["--gemini_dir", &path_text(home)]);
        command.env("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "1");
    } else {
        let (variable, _) = provider_home_parts(agent).ok_or("Unknown session type")?;
        command.env(variable, home);
    }
    Ok(())
}

fn agent_command<R: Runtime>(
    app: &AppHandle<R>,
    launch: &SessionCommand<'_>,
) -> Result<CommandBuilder, String> {
    let agent = launch.agent;
    let provider = launch.provider;
    let model = launch.model;
    let reasoning_effort = launch.reasoning_effort;
    let session_id = launch.session_id;
    let account_home = launch
        .account
        .map(|account| prepare_account_home(app, agent, account))
        .transpose()?;
    let mut command = match agent {
        "claude" | "gemini" | "kimi" | "qwen" => {
            let mut command = agent_builder(agent)?;
            if let Some(home) = &account_home {
                apply_account_home(&mut command, agent, home)?;
            }
            // Kimi only resumes an exact id: `--continue` would make two tabs in one directory share
            // its latest session and leave neither able to discover which session it is showing.
            command.args(session_arguments(launch)?);
            command
        }
        "codex" => {
            let mut command = agent_builder(agent)?;
            // Codex otherwise suppresses notifications while its terminal is focused and its automatic
            // method falls back to BEL for Lite's generic TERM. Keep the override local to this launch.
            command.args(CODEX_NOTIFICATION_ARGS);
            // Show local link targets to the terminal instead of hiding them behind Codex sidebar previews.
            command.args(["-c", "features.tui_workspace=false"]);
            // Providers are selected per launch so the user's default Codex provider stays untouched.
            if let Some(provider) = codex_provider(provider) {
                let key = saved_api_key(app, agent, Some(provider.id)).is_some();
                let model_selected = model.is_some();
                let model = match model {
                    Some(selected)
                        if provider.models.iter().any(|entry| entry.slug == selected) =>
                    {
                        selected
                    }
                    _ => provider.model,
                };
                // A thinking level this provider does not offer would be rejected, so an unknown one falls
                // back to high.
                let reasoning_effort = match reasoning_effort {
                    Some(effort) if provider.levels.iter().any(|(level, _)| level == &effort) => {
                        Some(effort)
                    }
                    Some(_) if !provider.levels.is_empty() => Some("high"),
                    _ => None,
                };
                // A profile the user wrote owns the provider only for a launch that names it, which is a
                // launch Lite holds no key for.
                let profile = !key && codex_profile_exists(app, provider.codex_key);
                // Without a catalog of its own Codex warns about every model it cannot find and guesses
                // the limits, so Lite hands over one unless the user has already configured their own. A
                // provider serving only its own default model has nothing to declare.
                let catalog = (!provider.models.is_empty()
                    && !codex_declares_catalog(app, provider.codex_key, profile))
                .then(|| codex_catalog(app, &provider))
                .flatten()
                .map(|catalog| {
                    // A Windows path is full of backslashes, which TOML reads as escapes.
                    path_text(&catalog)
                        .replace('\\', "\\\\")
                        .replace('"', "\\\"")
                });
                // Resuming, picking, or forking a saved thread keeps any model or effort switched in-session.
                let resuming = (launch.resume && launch.provider_session_id.is_some())
                    || launch.pick
                    || launch.fork.is_some();
                if profile {
                    // A model chosen for this session overrides the profile's default without changing it.
                    command.args(["--profile", provider.codex_key]);
                    if model_selected && !resuming {
                        command.args(["-c", &format!("model=\"{model}\"")]);
                    }
                } else {
                    if key {
                        // A key held by Lite defines the provider inline and is read from the
                        // environment, so no Codex configuration file has to exist or be written.
                        for override_value in [
                            format!(
                                "model_providers.{}.name=\"{}\"",
                                provider.codex_key, provider.name
                            ),
                            format!(
                                "model_providers.{}.base_url=\"{}\"",
                                provider.codex_key, provider.base_url
                            ),
                            format!(
                                "model_providers.{}.wire_api=\"responses\"",
                                provider.codex_key
                            ),
                            format!(
                                "model_providers.{}.env_key=\"{}\"",
                                provider.codex_key, provider.env_key
                            ),
                        ] {
                            command.args(["-c", &override_value]);
                        }
                    }
                    command.args(["-c", &format!("model_provider=\"{}\"", provider.codex_key)]);
                    if !resuming {
                        command.args(["-c", &format!("model=\"{model}\"")]);
                    }
                }
                if let Some(catalog) = catalog {
                    command.args(["-c", &format!("model_catalog_json=\"{catalog}\"")]);
                }
                if !resuming && let Some(reasoning_effort) = reasoning_effort {
                    command.args([
                        "-c",
                        &format!("model_reasoning_effort=\"{reasoning_effort}\""),
                    ]);
                }
            } else if launch.uses_account_profile()
                && account_home
                    .as_ref()
                    .is_some_and(|home| home.join(ACCOUNT_PROFILE_FILE).is_symlink())
            {
                command.args(["--profile", ACCOUNT_PROFILE]);
            }
            command.args(session_arguments(launch)?);
            command
        }
        "shell" => {
            let mut command = CommandBuilder::new_default_prog();
            if cfg!(target_os = "macos") {
                command.env("TERM_PROGRAM", "Apple_Terminal");
                command.env("TERM_SESSION_ID", session_id);
            }
            command
        }
        _ => return Err("Unknown session type".into()),
    };
    if let Some(path) = user_path() {
        command.env("PATH", path);
    }
    // A named account is there for its own sign-in, so the key Lite holds stays with the default account.
    if agent == "codex"
        && let Some(home) = &account_home
    {
        apply_account_home(&mut command, agent, home)?;
    }
    let key = api_key_env(agent, provider)
        .filter(|_| launch.account.is_none())
        .and_then(|(_, variable)| saved_api_key(app, agent, provider).map(|key| (variable, key)));
    if agent == "gemini" {
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let title = format!(
            "{} --antigravity-title",
            shell_quote(&path_text(&executable))
        );
        command.args(["--settings", &antigravity_settings(&title, key.is_some())]);
        // The title command inherits the snapshot path: a second quoted argument breaks Windows `cmd /c`.
        let usage_dir = usage_directory(app, "gemini", launch.account)?;
        fs::create_dir_all(&usage_dir).map_err(|error| error.to_string())?;
        let usage = usage_dir.join(format!("usage-{session_id}.json"));
        command.env("LITE_USAGE_PATH", usage);
    }
    // The key reaches the CLI through the variable it already reads, and only for this session.
    if let Some((variable, key)) = key {
        command.env(variable, key);
    }
    Ok(command)
}

// Each CLI owns its sign-in and opens the browser itself, so Lite only runs the command and shows it.
// A shell sign-in is GitHub's: the GitHub CLI owns the sign-in Lite's repository list and clones use.
fn login_command<R: Runtime>(
    app: &AppHandle<R>,
    agent: &str,
    account: Option<&str>,
) -> Result<CommandBuilder, String> {
    let mut command = match agent {
        "shell" => {
            CommandBuilder::new(resolve_executable("gh").ok_or("Could not find gh in your PATH")?)
        }
        _ => agent_builder(agent)?,
    };
    if let Some(account) = account {
        let home = prepare_account_home(app, agent, account)?;
        apply_account_home(&mut command, agent, &home)?;
    }
    command.args(match agent {
        "claude" | "shell" => vec!["auth", "login"],
        "codex" | "kimi" | "gemini" => vec!["login"],
        "qwen" => Vec::new(),
        _ => return Err("This provider signs in with an API key".into()),
    });
    if let Some(path) = user_path() {
        command.env("PATH", path);
    }
    Ok(command)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Availability {
    available: bool,
    installable: bool,
    detail: String,
}

#[tauri::command]
async fn agent_availability<R: Runtime>(
    app: AppHandle<R>,
    agent: String,
    provider: Option<String>,
) -> Result<Availability, String> {
    let status = |available, installable, detail: String| {
        Ok(Availability {
            available,
            installable,
            detail,
        })
    };
    let missing = match agent.as_str() {
        "claude" => "Install the Claude Code CLI, then sign in with `claude`.",
        "codex" => "Install the Codex CLI, then sign in with `codex login`.",
        "gemini" => "Install Antigravity CLI, then run `agy` to sign in.",
        "kimi" => "Install Kimi Code, then run `kimi`.",
        "qwen" => "Install Qwen Code, then run `qwen`.",
        "shell" => return status(true, false, String::new()),
        _ => return Err("Unknown session type".into()),
    };
    if !agent_executable(&agent).is_some_and(executable_exists) {
        return status(false, true, missing.into());
    }
    if agent == "codex"
        && let Some(codex_provider) = codex_provider(provider.as_deref())
        && saved_api_key(&app, &agent, provider.as_deref()).is_none()
        && !codex_provider_configured(&app, &codex_provider)
    {
        return status(
            false,
            false,
            format!(
                "Save a {} key in Lite’s settings, or add a {} provider to your Codex configuration.",
                codex_provider.name, codex_provider.name
            ),
        );
    }
    status(true, false, String::new())
}

// What a CLI prints for `--version`, which also shows that it starts.
fn agent_version(agent: &str) -> Result<String, String> {
    let executable = agent_executable(agent).ok_or("Unknown session type")?;
    let path = resolve_executable(executable)
        .ok_or_else(|| format!("Could not find {executable} in your PATH"))?;
    let mut command = Command::new(path);
    command.arg("--version");
    if let Some(path) = user_path() {
        command.env("PATH", path);
    }
    let output = command.output().map_err(|error| error.to_string())?;
    let trim = |bytes| String::from_utf8_lossy(bytes).trim().to_owned();
    output
        .status
        .success()
        .then(|| trim(&output.stdout))
        .ok_or_else(|| {
            let error = trim(&output.stderr);
            if error.is_empty() {
                format!("{executable} exited with {}", output.status)
            } else {
                error
            }
        })
}

// Only these characters count, so a version is safe to hand an install script.
fn version_number(output: &str) -> Option<String> {
    let allowed =
        |character: char| character.is_ascii_alphanumeric() || ['.', '-', '+'].contains(&character);
    output.split_whitespace().find_map(|word| {
        let word = word.trim_matches(|character| !allowed(character));
        (word.contains('.')
            && word.starts_with(|character: char| character.is_ascii_digit())
            && word.chars().all(allowed))
        .then(|| word.to_owned())
    })
}

// Resolves to no version when the install was cancelled, which is not a failure to report.
#[tauri::command]
async fn install_agent<R: Runtime>(
    app: AppHandle<R>,
    agent: String,
) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let installer = app.state::<Installer>();
        let _turn = installer.turn()?;
        let executable = agent_executable(&agent).ok_or("Unknown session type")?;
        // An update goes through whoever owns the installed CLI: an install script refuses to replace
        // a Homebrew link, or leaves a Homebrew or npm copy shadowing the new one, so each upgrades its own.
        let installed = resolve_executable(executable);
        let homebrew = installed
            .as_ref()
            .and_then(|path| fs::canonicalize(path).ok())
            .and_then(|path| {
                let parts: Vec<_> = path.iter().collect();
                let room = parts
                    .iter()
                    .position(|part| *part == "Caskroom" || *part == "Cellar")?;
                let brew = parts[..room].iter().collect::<PathBuf>().join("bin/brew");
                Some((
                    brew,
                    parts[room] == "Caskroom",
                    parts.get(room + 1)?.to_os_string(),
                ))
            });
        // A script links its CLI from its own folder. Any other Codex or Qwen came from npm, often through
        // a version manager's shim, so it updates in place there; a fresh install needs no Node.js.
        #[cfg(unix)]
        let script = std::env::home_dir().map(|home| home.join(".local").join("bin"));
        #[cfg(windows)]
        let script = std::env::var_os("LOCALAPPDATA").map(|local| {
            PathBuf::from(local).join(if agent == "codex" {
                r"Programs\OpenAI\Codex\bin"
            } else {
                r"qwen-code\bin"
            })
        });
        let npm = match agent.as_str() {
            "codex" => Some("@openai/codex"),
            "qwen" => Some("@qwen-code/qwen-code"),
            _ => None,
        }
        .filter(|_| {
            installed
                .as_ref()
                .is_some_and(|path| path.parent() != script.as_deref())
        });
        // Installs the given version, or the latest without one. False means it was cancelled.
        let install = |version: Option<&str>| -> Result<bool, String> {
            let command = if let Some((brew, cask, name)) = &homebrew {
                let mut command = Command::new(brew);
                command.arg("upgrade");
                if *cask {
                    command.arg("--cask");
                }
                command.arg(name);
                command
            } else if agent == "gemini" && let Some(agy) = resolve_executable("agy") {
                let mut command = Command::new(agy);
                command.arg("update");
                command
            } else if let Some(package) = npm {
                let npm = resolve_executable("npm").ok_or_else(|| {
                    format!("Could not find npm to update {executable}. Update it the way you installed it")
                })?;
                let mut command = Command::new(npm);
                command.args([
                    "install",
                    "-g",
                    &format!("{package}@{}", version.unwrap_or("latest")),
                ]);
                command
            } else {
                // Each official script installs a self-contained CLI, so a new user needs no Node.js.
                let url = match agent.as_str() {
                    "kimi" => "https://code.kimi.com/kimi-code/install",
                    "gemini" => "https://antigravity.google/cli/install",
                    "codex" => "https://chatgpt.com/codex/install",
                    "qwen" => {
                        "https://qwen-code-assets.oss-cn-hangzhou.aliyuncs.com/installation/install-qwen-standalone"
                    }
                    _ => "https://claude.ai/install",
                };
                // Claude's script takes its version as an argument and the others from the environment.
                let argument = if agent == "claude" {
                    version.unwrap_or_default()
                } else {
                    ""
                };
                #[cfg(windows)]
                let mut command = installer_shell(&if argument.is_empty() {
                    format!("irm {url}.ps1 | iex")
                } else {
                    format!("& ([scriptblock]::Create((irm {url}.ps1))) '{argument}'")
                })?;
                // A pipe reports only bash's status, and bash given nothing succeeds, so the script
                // is downloaded first and a failed download fails the install.
                #[cfg(unix)]
                let mut command = installer_shell(&format!(
                    "script=$($fetch {url}.sh) && printf '%s\\n' \"$script\" | bash -s -- {argument}"
                ))?;
                let variable = match agent.as_str() {
                    "kimi" => Some("KIMI_VERSION"),
                    "codex" => Some("CODEX_RELEASE"),
                    "qwen" => Some("QWEN_INSTALL_VERSION"),
                    _ => None,
                };
                if let (Some(variable), Some(version)) = (variable, version) {
                    command.env(variable, version);
                }
                // Codex offers to start itself, and reading the terminal would stop this process group.
                if agent == "codex" {
                    command.env("CODEX_NON_INTERACTIVE", "1");
                }
                command
            };
            run_installer(&app, command, executable)
        };
        // Agents run Git on nearly every task, and a new computer does not have it. A failed Git install
        // still lets the agent's own install go ahead; a cancel stops both.
        if installed.is_none()
            && let Ok(false) = install_git(&app)
        {
            return Ok(None);
        }
        // A release can publish without the files it needs to start. Homebrew and Antigravity's
        // updater do not install a selected version, so only the other installers can roll back.
        let previous = (homebrew.is_none() && agent != "gemini")
            .then(|| agent_version(&agent).ok())
            .flatten()
            .and_then(|output| version_number(&output));
        if !install(None)? {
            return Ok(None);
        }
        refresh_user_path();
        let error = match agent_version(&agent) {
            Ok(version) => return Ok(Some(version)),
            Err(error) => error,
        };
        let Some(previous) = previous else {
            return Err(format!("Installed {executable}, but it cannot run: {error}"));
        };
        Err(
            if install(Some(&previous)).is_ok_and(|done| done) && agent_version(&agent).is_ok() {
                format!("The new {executable} could not start, so Lite reinstalled {previous}")
            } else {
                format!("The new {executable} could not start, and reinstalling {previous} failed")
            },
        )
    })
    .await
    .map_err(|error| format!("Could not finish the install: {error}"))?
}

#[tauri::command]
fn cancel_install(installer: State<'_, Installer>) -> Result<(), String> {
    let mut slot = installer.0.lock().map_err(|error| error.to_string())?;
    if let InstallSlot::Running(child) = std::mem::replace(&mut *slot, InstallSlot::Cancelled) {
        drop(slot);
        stop_group(child);
    }
    Ok(())
}

// An install script runs in PowerShell on Windows and in sh elsewhere, where $fetch downloads with curl
// or, on a new Linux computer that has only wget, with wget.
fn installer_shell(script: &str) -> Result<Command, String> {
    #[cfg(windows)]
    let command = {
        let powershell =
            resolve_executable("powershell").ok_or("Could not find PowerShell in your PATH")?;
        let mut command = Command::new(powershell);
        command.args(["-NoProfile", "-Command", script]);
        command
    };
    #[cfg(unix)]
    let command = {
        let mut command = Command::new("/bin/sh");
        command.arg("-c").arg(format!(
            "fetch='curl -fsSL'; command -v curl >/dev/null || fetch='wget -qO-'; {script}"
        ));
        command
    };
    Ok(command)
}

// Runs one installer where Cancel can stop it. False means it was cancelled.
fn run_installer<R: Runtime>(
    app: &AppHandle<R>,
    mut command: Command,
    name: &str,
) -> Result<bool, String> {
    if let Some(path) = user_path() {
        command.env("PATH", path);
    }
    // No one can answer a prompt, so an installer that asks (sudo, a confirmation) fails
    // instead of waiting forever.
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = spawn_group(&mut command)
        .map_err(|error| format!("Could not run the {name} installer: {error}"))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or("Could not read installer errors")?;
    let installer = app.state::<Installer>();
    let mut slot = installer.0.lock().map_err(|error| error.to_string())?;
    if matches!(*slot, InstallSlot::Cancelled) {
        stop_group(child);
        return Ok(false);
    }
    *slot = InstallSlot::Running(child);
    drop(slot);
    let mut detail = Vec::with_capacity(16_384);
    let mut buffer = [0_u8; 4096];
    while let Ok(count) = stderr.read(&mut buffer) {
        if count == 0 {
            break;
        }
        detail.extend_from_slice(&buffer[..count]);
        if detail.len() > 16_384 {
            detail.drain(..detail.len() - 16_384);
        }
    }
    let mut slot = installer.0.lock().map_err(|error| error.to_string())?;
    let InstallSlot::Running(mut child) = std::mem::take(&mut *slot) else {
        return Ok(false);
    };
    drop(slot);
    let status = child
        .wait()
        .map_err(|error| format!("Could not finish the installer: {error}"))?;
    if status.success() {
        return Ok(true);
    }
    let detail = String::from_utf8_lossy(&detail);
    let detail = detail.trim();
    Err(if detail.is_empty() {
        format!("The {name} installer exited with {status}")
    } else {
        detail.to_owned()
    })
}

// A new computer has no Git: macOS has only a stub until Apple's Command Line Tools are installed,
// Windows has none, and Linux leaves it to the package manager. Each system's own installer adds it,
// asking for the administrator's approval in its own window. False means it was cancelled.
fn install_git<R: Runtime>(app: &AppHandle<R>) -> Result<bool, String> {
    // Apple's installer runs on its own once asked, and can be declined, so Lite does not wait for it.
    #[cfg(target_os = "macos")]
    {
        let _ = app;
        if !Command::new("/usr/bin/xcode-select")
            .arg("-p")
            .output()
            .is_ok_and(|output| output.status.success())
        {
            let _ = Command::new("/usr/bin/xcode-select")
                .arg("--install")
                .output();
        }
        Ok(true)
    }
    #[cfg(target_os = "linux")]
    {
        if executable_exists("git") {
            return Ok(true);
        }
        let pkexec = resolve_executable("pkexec")
            .ok_or("Install Git with your package manager, for example `sudo apt install git`")?;
        let mut command = Command::new(pkexec);
        command.args([
            "/bin/sh",
            "-c",
            "if command -v apt-get >/dev/null; then apt-get update -qq; exec apt-get install -y git; elif command -v dnf >/dev/null; then exec dnf install -y git; elif command -v zypper >/dev/null; then exec zypper --non-interactive install git; elif command -v pacman >/dev/null; then exec pacman -S --noconfirm git; fi; echo 'Could not find a package manager to install Git with.' >&2; exit 1",
        ]);
        let done = run_installer(app, command, "Git")?;
        refresh_user_path();
        Ok(done)
    }
    // Git installed while Lite runs is not on the PATH Lite started with, so that PATH is read again.
    #[cfg(windows)]
    {
        refresh_user_path();
        if executable_exists("git") {
            return Ok(true);
        }
        let command = installer_shell(
            "if (-not (Get-Command winget -ErrorAction SilentlyContinue)) { throw 'Install Git for Windows from https://git-scm.com, then try again.' }; winget install --id Git.Git --exact --source winget --silent --accept-package-agreements --accept-source-agreements; if ($LASTEXITCODE) { throw 'Could not install Git for Windows.' }",
        )?;
        let done = run_installer(app, command, "Git")?;
        refresh_user_path();
        Ok(done)
    }
}

// Lite lists and clones repositories through the GitHub CLI's own sign-in, and its clones run Git, so
// a new computer gets both first. The CLI is GitHub's release build, unpacked into ~/.local/bin with no
// administrator needed. False means it was cancelled.
#[tauri::command]
async fn prepare_github(app: AppHandle) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let installer = app.state::<Installer>();
        let _turn = installer.turn()?;
        // Signing in needs only gh, so a failed Git install leaves it to go ahead; a cancel stops it.
        if let Ok(false) = install_git(&app) {
            return Ok(false);
        }
        if executable_exists("gh") {
            return Ok(true);
        }
        // The latest release redirects to its tag, which GitHub's API would ration by network address.
        let release = http_client(Duration::from_secs(10))
            .build()
            .map_err(|error| error.to_string())?
            .get("https://github.com/cli/cli/releases/latest")
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .map_err(|error| format!("Could not find the latest GitHub CLI: {error}"))?;
        let version = release
            .url()
            .path_segments()
            .and_then(|mut tag| version_number(tag.next_back()?.trim_start_matches('v')))
            .ok_or("Could not read the latest GitHub CLI version")?;
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "amd64"
        };
        let base = format!("https://github.com/cli/cli/releases/download/v{version}/gh_{version}");
        #[cfg(windows)]
        let command = installer_shell(&format!(
            r#"$ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue'; $d = Join-Path $env:TEMP ([guid]::NewGuid()); Invoke-WebRequest '{base}_windows_{arch}.zip' -OutFile "$d.zip" -UseBasicParsing; Expand-Archive "$d.zip" $d; New-Item -ItemType Directory -Force "$HOME\.local\bin" | Out-Null; Move-Item -Force "$d\bin\gh.exe" "$HOME\.local\bin\gh.exe"; Remove-Item -Recurse -Force $d, "$d.zip""#
        ))?;
        #[cfg(unix)]
        let command = installer_shell(&format!(
            r#"d=$(mktemp -d) && $fetch {base}_{} > "$d/gh" && tar -xf "$d/gh" -C "$d" && mkdir -p "$HOME/.local/bin" && mv -f "$d"/gh_*/bin/gh "$HOME/.local/bin/gh"; status=$?; rm -rf "$d"; exit $status"#,
            if cfg!(target_os = "macos") {
                format!("macOS_{arch}.zip")
            } else {
                format!("linux_{arch}.tar.gz")
            }
        ))?;
        run_installer(&app, command, "GitHub CLI")
    })
    .await
    .map_err(|error| format!("Could not set up GitHub: {error}"))?
}

#[tauri::command]
async fn agent_update_available(agent: String) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let executable = agent_executable(&agent).ok_or("Unknown session type")?;
        if resolve_executable(executable).is_none() {
            return Ok(false);
        }
        let antigravity_manifest = if agent == "gemini" {
            let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
                ("macos", "aarch64") => "darwin_arm64",
                ("macos", "x86_64") => "darwin_amd64",
                ("linux", "aarch64") => "linux_arm64",
                ("linux", "x86_64") => "linux_amd64",
                ("windows", "aarch64") => "windows_arm64",
                ("windows", "x86_64") => "windows_amd64",
                _ => return Err("Unsupported Antigravity platform".into()),
            };
            format!("https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/{platform}.json")
        } else {
            String::new()
        };
        let (latest_url, version_field) = match agent.as_str() {
            "claude" => (
                "https://downloads.claude.ai/claude-code-releases/latest",
                false,
            ),
            "codex" => ("https://registry.npmjs.org/@openai%2Fcodex/latest", true),
            "gemini" => (antigravity_manifest.as_str(), true),
            "kimi" => ("https://code.kimi.com/kimi-code/latest", false),
            "qwen" => (
                "https://registry.npmjs.org/@qwen-code%2Fqwen-code/latest",
                true,
            ),
            _ => return Err("Unknown session type".into()),
        };
        let current = version_number(&agent_version(&agent)?)
            .ok_or("Could not read the installed version")?;
        let response = http_client(Duration::from_secs(5))
            .build()
            .map_err(|error| error.to_string())?
            .get(latest_url)
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .map_err(|error| error.to_string())?
            .text()
            .map_err(|error| error.to_string())?;
        let latest = if version_field {
            serde_json::from_str::<serde_json::Value>(&response)
                .ok()
                .and_then(|value| value.get("version")?.as_str().map(str::to_owned))
        } else {
            version_number(&response)
        }
        .ok_or("Could not read the latest version")?;
        Ok(current != latest)
    })
    .await
    .map_err(|error| format!("Could not check for updates: {error}"))?
}

#[tauri::command]
async fn open_setup_docs(agent: String, provider: Option<String>) -> Result<(), String> {
    if agent == "codex"
        && let Some(provider) = codex_provider(provider.as_deref())
    {
        return open_external(provider.setup_url);
    }
    let url = match (agent.as_str(), provider.as_deref()) {
        ("claude", _) => "https://code.claude.com/docs/en/setup",
        ("codex", _) => "https://learn.chatgpt.com/docs/codex/cli",
        ("gemini", _) => "https://antigravity.google/docs/getting-started?tab=cli",
        ("kimi", _) => {
            "https://www.kimi.com/code/docs/en/kimi-code-cli/guides/getting-started.html"
        }
        ("qwen", _) => "https://qwenlm.github.io/qwen-code-docs/en/",
        _ => return Err("No setup guide for this session type".into()),
    };
    open_external(url)
}

// Only SSH paths return to Lite's editor. The system opens local files, directories and web links.
#[tauri::command]
async fn open_url(
    url: String,
    root_id: Option<String>,
    reveal: Option<bool>,
    app: AppHandle,
) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if url.starts_with("https://") || url.starts_with("http://") {
            return open_external(&url).map(|_| None);
        }
        // The registered root owns whether this terminal is local or remote.
        let root_id = root_id.ok_or("File links require a workspace")?;
        if let Some(root) = ssh_root(&app.state::<Roots>(), &root_id)? {
            if url.starts_with("file:") || url.starts_with("~/") {
                return Err("Use an absolute path for files on an SSH host".into());
            }
            return Ok(Some(if url.starts_with('/') {
                url
            } else {
                format!("{}/{url}", root.path.trim_end_matches('/'))
            }));
        }
        let root = root_path(&app.state::<Roots>(), &root_id)?;
        let path = if url.starts_with("file:") {
            let parsed = reqwest::Url::parse(&url).map_err(|error| error.to_string())?;
            if parsed.host_str().is_some_and(|host| host != "localhost") {
                return Err("Only local file links can be opened".into());
            }
            parsed
                .to_file_path()
                .map_err(|_| "Invalid local file link")?
        } else if let Some(relative) = url.strip_prefix("~/") {
            app.path()
                .home_dir()
                .map_err(|error| error.to_string())?
                .join(relative)
        } else {
            root.join(&url)
        };
        if reveal == Some(true) {
            // Show a symlink where it lives, even when what it points to is gone.
            let entry = match (path.parent().map(fs::canonicalize), path.file_name()) {
                (Some(Ok(parent)), Some(name)) => Ok(parent.join(name)),
                _ => fs::canonicalize(&path),
            };
            return entry
                .and_then(|entry| fs::symlink_metadata(&entry).map(|_| entry))
                .map_err(|error| error.to_string())
                .and_then(|entry| reveal_path(&entry))
                .map(|_| None);
        }
        let path =
            fs::canonicalize(path).map_err(|error| format!("Could not open the path: {error}"))?;
        if !path.is_file() && !path.is_dir() {
            return Err("The link must name a file or directory".into());
        }
        // Pass paths directly to Explorer on Windows, never through cmd.exe.
        #[cfg(target_os = "windows")]
        return Command::new("explorer.exe")
            .arg(path_text(&path))
            .spawn()
            .map(|_| None)
            .map_err(|error| format!("Could not open the path: {error}"));
        #[cfg(not(target_os = "windows"))]
        open_external(&path_text(&path)).map(|_| None)
    })
    .await
    .map_err(|error| error.to_string())?
}

// A session root has already been chosen by the user and registered with Lite. Resolve that grant
// again here so the interface cannot ask the operating system to open an arbitrary path.
#[tauri::command]
fn open_directory(root_id: String, roots: State<'_, Roots>) -> Result<(), String> {
    let path = root_path(&roots, &root_id)?;
    open_external(&path_text(&path))
}

// Shows an entry in the system file manager, selected where the system can select it. Linux has no
// one file manager to ask, so there it opens the folder that holds the entry.
fn reveal_path(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return Command::new("open")
        .arg("-R")
        .arg(path)
        .status()
        .map(|_| ())
        .map_err(|error| format!("Could not show the file: {error}"));
    // Explorer reads the path after the comma whole only when it is quoted, which Command would
    // not do for a path without spaces, and a Windows path cannot hold a quote of its own.
    #[cfg(target_os = "windows")]
    return {
        use std::os::windows::process::CommandExt;
        Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{}\"", path_text(path)))
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("Could not show the file: {error}"))
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    open_external(&path_text(path.parent().unwrap_or(path)))
}

fn open_external(url: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = Command::new("cmd");
        command.args(["/c", "start", ""]);
        command
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = Command::new("xdg-open");
    command
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|_| ())
        .map_err(|error| format!("Could not open the link: {error}"))
}

fn configure_session_command(
    command: &mut CommandBuilder,
    cwd: Option<&Path>,
    theme: Option<&str>,
) {
    if let Some(cwd) = cwd {
        command.cwd(path_text(cwd));
    }
    command.env("TERM", "xterm-256color");
    // Keep Claude output in native scrollback so terminal search can see the conversation, including
    // Claude launched from a shell. Fullscreen rendering only sends the visible frame.
    command.env("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN", "1");
    // A launched app inherits no locale, so a session copies its own UTF-8 as Mac Roman: `─` as `‚îÄ`.
    #[cfg(target_os = "macos")]
    command.env("LC_CTYPE", "UTF-8");
    // The conventional hint for which way a terminal is shaded, so a CLI picks a readable palette.
    command.env(
        "COLORFGBG",
        if theme == Some("light") {
            "0;15"
        } else {
            "15;0"
        },
    );
}

fn ssh_session_command(
    root: &SshRoot,
    launch: &SessionCommand<'_>,
    initial_prompt: Option<&str>,
) -> Result<CommandBuilder, String> {
    let remote = if launch.agent == "shell" {
        format!(
            "cd {} && exec \"${{SHELL:-/bin/sh}}\" -l",
            posix_quote(&root.path)
        )
    } else {
        let executable = agent_executable(launch.agent).ok_or("Unknown session type")?;
        let mut args = vec![executable.to_owned()];
        if launch.agent == "codex" {
            if codex_provider(launch.provider).is_some() {
                return Err(
                    "Lite-managed Codex providers are available in local workspaces only".into(),
                );
            }
            // A remote transcript is unavailable to the Git panel. Keep commands in scrollback.
            args.extend(["-c".into(), r#"tui.alternate_screen="never""#.into()]);
            args.extend(CODEX_NOTIFICATION_ARGS.map(str::to_owned));
            args.extend(session_arguments(launch)?);
        } else {
            args.extend(session_arguments(launch)?);
            if launch.agent == "claude" {
                args.extend([
                    "--settings".into(),
                    r#"{"preferredNotifChannel":"iterm2"}"#.into(),
                ]);
                if let Some(prompt) = initial_prompt {
                    args.push(prompt.into());
                }
            } else if launch.agent == "gemini" {
                // The remote host has no Lite executable. Extract the CLI's UUID using its POSIX shell.
                let title = r#"sed -n 's/.*"conversation_id"[[:space:]]*:[[:space:]]*"\([0-9a-fA-F-]\{36\}\)".*/lite-agy:\1/p'"#;
                args.extend(["--settings".into(), antigravity_settings(title, false)]);
            }
        }
        args.extend_from_slice(launch.flags);
        let mut command = args
            .iter()
            .map(|argument| posix_quote(argument))
            .collect::<Vec<_>>();
        // A login profile may set the default home. Select the account after the profile runs.
        let mut setup = String::new();
        if let Some(account) = launch.account {
            let agent = launch.agent;
            let folder = account_folder(agent, account)?;
            let (variable, fallback) = provider_home_parts(agent).ok_or("Unknown session type")?;
            setup = format!(
                "d=\"${{{variable}:-$HOME/{fallback}}}\"; a=\"$HOME/{folder}\"; mkdir -p \"$a\" || exit 1; "
            );
            if agent == "codex" {
                let bindings = posix_quote(&format!(
                    r#"^[[:space:]]*(['"]?({})['"]?|"[a-z_]*\\[uU][^"]*")[[:space:]]*="#,
                    ACCOUNT_BINDINGS.join("|")
                ));
                let openai = posix_quote(
                    r#"^[[:space:]]*['"]?model_provider['"]?[[:space:]]*=[[:space:]]*('openai'|"openai")[[:space:]]*(#.*)?$"#,
                );
                // Hosts without tomllib conservatively isolate a possible binding.
                setup.push_str(&format!(r#"bound() {{
    [ -f "$1" ] || return 1
    [ "$(wc -c < "$1")" -le {limit} ] || return 0
    grep -E {bindings} "$1" | grep -qvE {openai} || return 1
    ! python3 -c 'import sys, tomllib
with open(sys.argv[1], "rb") as f: config = tomllib.load(f)
sys.exit(any(k in config and (k != "model_provider" or config[k] != "openai") for k in sys.argv[2:]))' "$1" {binding_keys} 2>/dev/null
}}
mkdir -p "$d" && d=$(CDPATH= cd -- "$d" && pwd -P) || exit 1
[ "$d" != "$(CDPATH= cd -- "$a" && pwd -P)" ] || {{ echo "The default and named Codex homes are the same directory" >&2; exit 1; }}
for n in {entries}; do
    src="$d/$n"; dst="$a/$n"
    case "$n" in
        {profile}) if [ ! -f "$src" ] && ! bound "$d/config.toml"; then src="$d/config.toml"
            elif [ ! -e "$src" ]; then
                if command -v python3 >/dev/null && [ "$(wc -c < "$d/config.toml")" -le {limit} ]; then
                    tmp=$(mktemp "$d/.lite-permissions.XXXXXXXX") || exit 1
                    if python3 - "$d/config.toml" {permissions} > "$tmp" <<'PYCODEX'
import json, sys
try: import tomllib
except ImportError: sys.exit(1)
def literal(v):
    if isinstance(v, dict): return "{{" + ", ".join(json.dumps(k, ensure_ascii=False) + " = " + literal(x) for k, x in v.items()) + "}}"
    if isinstance(v, list): return "[" + ", ".join(map(literal, v)) + "]"
    return json.dumps(v, ensure_ascii=False, allow_nan=False)
with open(sys.argv[1], "rb") as f: config = tomllib.load(f)
for k in "{memory_models}".split(): config.get("memories", {{}}).pop(k, None)
for k in sys.argv[2:]:
    if k in config: print(k, "=", literal(config[k]))
PYCODEX
                    then ln "$tmp" "$src" 2>/dev/null || [ -f "$src" ] || exit 1; fi
                    rm -f "$tmp"
                fi
            elif bound "$src"; then
                if [ -L "$dst" ]; then rm -f "$dst" || exit 1; fi
                continue
            fi
            if [ -L "$dst" ] && [ "$(readlink "$dst")" != "$src" ] && ! [ "$dst" -ef "$src" ]; then rm -f "$dst" || exit 1; fi;;
        *.md) ;;
        *) [ -d "$src" ] || mkdir -p "$src" || exit 1;;
    esac
    if [ "$n" = rules ] && {{ [ -e "$dst" ] || [ -L "$dst" ]; }} && ! [ "$dst" -ef "$src" ]; then
        backup=$(mktemp -d "$a/.before-lite-sharing.XXXXXXXX") && mv "$dst" "$backup/rules" || [ ! -e "$dst" ] || [ "$dst" -ef "$src" ] || exit 1
    fi
    if [ ! -e "$dst" ] && [ ! -L "$dst" ]; then
        if [ "$n" = {profile} ]; then ln -s "$src" "$dst" || [ "$dst" -ef "$src" ] || exit 1
        else (cd "$a" && ln -s "$src" .) || [ "$dst" -ef "$src" ] || exit 1; fi
    fi
done
"#, entries = shared_entries(agent).join(" "), profile = ACCOUNT_PROFILE_FILE, binding_keys = ACCOUNT_BINDINGS.join(" "), permissions = CODEX_PERMISSIONS.join(" "), memory_models = MEMORY_MODEL_KEYS.join(" "), limit = MAX_FILE_BYTES));
            } else {
                setup.push_str(&format!(
                    "for n in {}; do [ -e \"$d/$n\" ] && ! [ -e \"$a/$n\" ] && ! [ -L \"$a/$n\" ] && mkdir -p \"$(dirname \"$a/$n\")\" && ln -s \"$d/$n\" \"$a/$n\"; done; ",
                    shared_entries(agent).join(" ")
                ));
                if agent == "gemini" {
                    setup.push_str("export AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1; ");
                    command.insert(1, "--gemini_dir".into());
                    command.insert(2, "\"$a\"".into());
                } else {
                    command.insert(1, "\"$@\"".into());
                    setup.push_str("g=\"${CLAUDE_CONFIG_DIR:-$HOME}/.claude.json\"; set --; grep -q '^  \"mcpServers\": {' \"$g\" 2>/dev/null && set -- --mcp-config \"$g\"; ");
                }
            }
            if agent != "gemini" {
                setup.push_str(&format!("export {variable}=\"$a\"; "));
            }
        }
        if launch.uses_account_profile() {
            command.insert(1, "\"$@\"".into());
            setup.push_str(&format!("set --; [ -L \"${{CODEX_HOME:-$HOME/.codex}}/{ACCOUNT_PROFILE_FILE}\" ] && set -- --profile {ACCOUNT_PROFILE}; "));
        }
        format!(
            "cd {} && exec \"${{SHELL:-/bin/sh}}\" -lc {}",
            posix_quote(&root.path),
            posix_quote(&format!("{setup}exec {}", command.join(" ")))
        )
    };
    // SSH does not forward the local PTY environment to the remote shell.
    let remote = ssh_script(&format!(
        "export CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1; {remote}"
    ));
    let command = ssh_command(&root.host)?;
    let argv = std::iter::once(command.get_program().to_os_string())
        .chain(command.get_args().map(ToOwned::to_owned))
        .collect();
    let mut builder = CommandBuilder::from_argv(argv);
    builder.args(["-tt", "--", &root.host, &remote]);
    Ok(builder)
}

// Everything the interface decides about a session launch; Tauri supplies the rest of spawn_session.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionLaunch {
    session_id: String,
    run_id: String,
    root_id: String,
    cwd: String,
    host: Option<String>,
    provider_session_id: Option<String>,
    agent: String,
    provider: Option<String>,
    account: Option<String>,
    model: Option<String>,
    reasoning_effort: Option<String>,
    flags: Option<String>,
    mode: Option<String>,
    initial_prompt: Option<String>,
    theme: Option<String>,
    resume: bool,
    // The conversation `fork_source` found for this new session to copy.
    fork: Option<String>,
    pick: bool,
    cols: u16,
    rows: u16,
}

#[tauri::command]
async fn spawn_session<R: Runtime>(
    app: AppHandle<R>,
    sessions: State<'_, Sessions>,
    roots: State<'_, Roots>,
    provider_sessions: State<'_, ProviderSessions>,
    output: Channel<InvokeResponseBody>,
    launch: SessionLaunch,
) -> Result<Option<String>, String> {
    let SessionLaunch {
        session_id,
        run_id,
        root_id,
        cwd,
        host,
        mut provider_session_id,
        agent,
        provider,
        account,
        model,
        reasoning_effort,
        flags,
        mode,
        initial_prompt,
        theme,
        resume,
        fork,
        pick,
        cols,
        rows,
    } = launch;
    if account.is_some()
        && !matches!(
            (agent.as_str(), provider.as_deref()),
            ("claude" | "gemini", _) | ("codex", None | Some("openai"))
        )
    {
        return Err(
            "Named accounts require Claude Code, Antigravity CLI, or Codex with OpenAI".into(),
        );
    }
    let flags = session_flags(&agent, flags.as_deref())?;
    // A provider login runs locally without a project or a folder grant.
    let signing_in = mode.as_deref() == Some("login");
    let (ssh, cwd) = if signing_in {
        let home = app.path().home_dir().map_err(|error| error.to_string())?;
        (None, home)
    } else {
        let known = roots
            .0
            .lock()
            .map_err(|error| error.to_string())?
            .contains_key(&root_id);
        if !known {
            uuid::Uuid::parse_str(&root_id).map_err(|_| "Invalid folder permission")?;
            if let Some(host) = &host {
                if !cwd.starts_with('/') {
                    return Err("The remote workspace permission is no longer available".into());
                }
                let script = format!("realpath -- {}", posix_quote(&cwd));
                grant_ssh_directory(&app, &roots, host.clone(), script, Some(root_id.clone()))
                    .await?;
            } else {
                let path = fs::canonicalize(&cwd).map_err(|_| MISSING_DIRECTORY)?;
                update_roots(&app, &roots, |roots| {
                    roots.insert(root_id.clone(), WorkspaceRoot::Local(path));
                })?;
            }
        }
        let ssh = ssh_root(&roots, &root_id)?;
        if ssh.as_ref().map(|root| &root.host) != host.as_ref() {
            return Err("The remote workspace permission is no longer available".into());
        }
        let cwd = match &ssh {
            Some(root) => PathBuf::from(&root.path),
            None => root_path(&roots, &root_id)?,
        };
        (ssh, cwd)
    };
    // A tab whose provider history was removed starts again instead of becoming permanently unusable.
    let claude_launch = (resume && !signing_in && agent == "claude" && ssh.is_none()).then(|| {
        let held = provider_sessions.0.lock();
        claude_launch_id(
            &app,
            account.as_deref(),
            &session_id,
            provider_session_id.as_deref(),
            |id| {
                !held
                    .iter()
                    .flat_map(|held| held.iter())
                    .any(|(tab, claimed)| tab != &session_id && claimed == id)
            },
        )
    });
    let mut resume = resume
        && match agent.as_str() {
            "claude" if ssh.is_none() => claude_launch.as_ref().is_some_and(|(_, resume)| *resume),
            "qwen" if ssh.is_none() => qwen_session_path(&app, &session_id).is_some(),
            _ => true,
        };
    if resume
        && let Some(root) = ssh.clone()
        && matches!(agent.as_str(), "claude" | "qwen")
    {
        let remote_agent = agent.clone();
        let remote_account = account.clone();
        let remote_id = provider_session_id
            .as_deref()
            .unwrap_or(&session_id)
            .to_owned();
        if let Ok(Ok(state)) = tauri::async_runtime::spawn_blocking(move || {
            ssh_native_session_state(&root, &remote_agent, remote_account.as_deref(), &remote_id)
        })
        .await
        {
            match state {
                RemoteSessionState::Ready => {}
                RemoteSessionState::Missing => resume = false,
                RemoteSessionState::Marker => {
                    resume = false;
                    let fresh = uuid::Uuid::new_v4().to_string();
                    update_provider_session(
                        &app,
                        &provider_sessions,
                        &session_id,
                        Some(fresh.clone()),
                    )?;
                    provider_session_id = Some(fresh);
                }
            }
        }
    }
    // The tab keeps the id it was given so the next launch reopens the same conversation, and a
    // conversation another tab already owns is left to it rather than written by both. Its own id
    // needs recording only in place of another it held.
    if let Some((claude_id, _)) =
        claude_launch.filter(|(id, _)| id != &session_id || provider_session_id.is_some())
    {
        let claimed = update_provider_session(
            &app,
            &provider_sessions,
            &session_id,
            Some(claude_id.clone()),
        )?;
        provider_session_id = Some(if claimed {
            claude_id
        } else {
            resume = false;
            uuid::Uuid::new_v4().to_string()
        });
    }
    if !signing_in
        && matches!(agent.as_str(), "codex" | "gemini" | "kimi")
        && let Some(saved_provider_session_id) = provider_sessions.get(&session_id)?
    {
        provider_session_id = Some(saved_provider_session_id);
    }
    // An id the tab already holds is recorded here too, so no other tab claims that same session.
    if let Some(known) = provider_session_id.as_deref() {
        let _ = update_provider_session(
            &app,
            &provider_sessions,
            &session_id,
            Some(known.to_owned()),
        );
    }
    let stale = {
        let mut running = sessions.0.lock().map_err(|error| error.to_string())?;
        if let Some(session) = running.get_mut(&session_id) {
            if session
                .child
                .try_wait()
                .map_err(|error| error.to_string())?
                .is_none()
            {
                // Its run id names the events that follow, the exit included.
                reattach_output(&session.output, &session.backlog, output)?;
                session.run_id = run_id;
                return Ok(provider_session_id);
            }
            running.remove(&session_id)
        } else {
            None
        }
    };
    if let Some(mut session) = stale {
        stop_pty(&mut session)?;
    }
    // Claude opens a conversation it is still running in the background on a bare `--resume`. It refuses
    // one that configures the session, as Lite's settings and flags do, and would hand the prompt to a
    // session that never stopped. One it lists without a process has stopped, and resumes as any other.
    let id = provider_session_id.as_deref().unwrap_or(&session_id);
    let background = resume
        && agent == "claude"
        && ssh.is_none()
        && agent_cli(&app, "claude", account.as_deref())
            .and_then(|mut claude| claude.args(["agents", "--json"]).output().ok())
            .and_then(|listed| {
                serde_json::from_slice::<Vec<serde_json::Value>>(&listed.stdout).ok()
            })
            .into_iter()
            .flatten()
            .any(|session| {
                session["kind"] == "background"
                    && session["pid"].is_number()
                    && session["sessionId"] == id
            });

    // A deleted conversation starts fresh. If the check fails, let the CLI try the saved id.
    if !signing_in
        && matches!(agent.as_str(), "codex" | "kimi")
        && let Some(known) = provider_session_id.clone()
    {
        let (check_app, ssh, agent, account, cwd) = (
            app.clone(),
            ssh.clone(),
            agent.clone(),
            account.clone(),
            cwd.clone(),
        );
        let missing = tauri::async_runtime::spawn_blocking(move || {
            if let Some(root) = ssh {
                ssh_provider_session_ids(&root, &agent, account.as_deref())
                    .is_ok_and(|ids| !ids.contains(&known))
            } else if agent == "codex" {
                matches!(
                    codex_thread(&check_app, account.as_deref(), &known),
                    Ok(None)
                )
            } else {
                !kimi_session_ids(&check_app, &cwd).contains(&known)
            }
        })
        .await
        .map_err(|error| error.to_string())?;
        if missing {
            update_provider_session(&app, &provider_sessions, &session_id, None)?;
            provider_session_id = None;
        }
    }

    let output = Arc::new(Mutex::new(output));
    let alive = Arc::new(AtomicBool::new(true));
    let backlog = Arc::new(Backlog::default());
    let pair = native_pty_system()
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| error.to_string())?;
    let launch = SessionCommand {
        agent: &agent,
        provider: provider.as_deref(),
        account: account.as_deref(),
        model: model.as_deref(),
        reasoning_effort: reasoning_effort.as_deref(),
        flags: &flags,
        resume,
        session_id: &session_id,
        provider_session_id: provider_session_id.as_deref(),
        fork: fork.as_deref(),
        pick,
    };
    let mut command = if let Some(root) = ssh.as_ref() {
        ssh_session_command(root, &launch, initial_prompt.as_deref())?
    } else if signing_in {
        login_command(&app, &agent, account.as_deref())?
    } else if mode.as_deref() == Some("rebuild") {
        #[cfg(unix)]
        let mut command = {
            let mut command = CommandBuilder::new("/bin/sh");
            command.args(["-c", "git pull --ff-only origin main && bun run local; printf '\\033]6973;lite-rebuild-finished\\007'; exec \"${SHELL:-/bin/sh}\" -l"]);
            command
        };
        #[cfg(windows)]
        let mut command = {
            let mut command = CommandBuilder::new(
                std::env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into()),
            );
            command.args(["/C", "(git pull --ff-only origin main && bun run local) & echo \x1b]6973;lite-rebuild-finished\x07 & cmd /K"]);
            command
        };
        if let Some(path) = user_path() {
            command.env("PATH", path);
        }
        command
    } else {
        agent_command(&app, &launch)?
    };
    if ssh.is_none() && !signing_in && agent == "claude" && !background {
        // Lite's `--settings` always follows, ending this option's list of files.
        if account.is_some()
            && let Some((config, contents)) = claude_global_config(&app, None)
            && contents.mcp_servers.is_object()
        {
            command.args(["--mcp-config", &path_text(&config)]);
        }
        let settings = claude_settings(&app, account.as_deref(), &session_id, &run_id)?;
        command.args(["--settings", &path_text(&settings)]);
        if let Some(prompt) = initial_prompt {
            command.arg(prompt);
        }
    }
    // The user's flags come last, so a `--` or a flag taking several values cannot swallow the resume
    // id, settings, or prompt that Lite passes before them.
    if ssh.is_none() && !background {
        command.args(&flags);
    }
    configure_session_command(
        &mut command,
        ssh.is_none().then_some(cwd.as_path()),
        theme.as_deref(),
    );
    let mut child = match pair.slave.spawn_command(command) {
        Ok(child) => child,
        Err(error) => {
            return Err(if agent == "shell" {
                error.to_string()
            } else {
                let executable = agent_executable(&agent).unwrap_or(&agent);
                format!(
                    "Could not start {executable}. Install its CLI and make sure it is available in your PATH. {error}"
                )
            });
        }
    };
    drop(pair.slave);
    let reader = match pair.master.try_clone_reader() {
        Ok(reader) => reader,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error.to_string());
        }
    };
    let writer = match pair.master.take_writer() {
        Ok(writer) => writer,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error.to_string());
        }
    };
    let mut running = match sessions.0.lock() {
        Ok(running) => running,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error.to_string());
        }
    };
    running.insert(
        session_id.clone(),
        PtySession {
            child,
            master: pair.master,
            writer: Arc::new(Mutex::new(writer)),
            output: output.clone(),
            run_id: run_id.clone(),
            alive: Arc::clone(&alive),
            backlog: Arc::clone(&backlog),
            agent_watch: Arc::new(AtomicU64::new(0)),
            agent_processes: Arc::default(),
        },
    );
    drop(running);

    let event_session_id = session_id.clone();
    let event_run_id = run_id.clone();
    let event_alive = Arc::clone(&alive);
    let output_app = app.clone();
    thread::spawn(move || {
        // Bytes go to the page as bytes over the session's channel; an event would spell each one
        // out as a JSON number.
        forward_output(reader, &backlog, &event_alive, |bytes| {
            if let Ok(channel) = output.lock().map(|channel| channel.clone()) {
                // A page reload drops its callback before the next page reattaches. Losing output
                // during that gap must not turn into a process stop; spawn_session replaces this channel.
                let _ = channel.send(InvokeResponseBody::Raw(bytes.to_vec()));
            }
        });
        let completed = output_app
            .state::<Sessions>()
            .0
            .lock()
            .ok()
            .and_then(|mut sessions| {
                // The entry is this thread's own only while it still holds this launch's liveness
                // flag; a restart under the same id has replaced it and is left alone.
                if sessions
                    .get(&event_session_id)
                    .is_some_and(|session| Arc::ptr_eq(&session.alive, &event_alive))
                {
                    sessions.remove(&event_session_id)
                } else {
                    None
                }
            });
        let run_id = completed
            .as_ref()
            .map_or(event_run_id, |session| session.run_id.clone());
        if let Some(mut session) = completed {
            let _ = stop_pty(&mut session);
        }
        let _ = output_app.emit(
            "pty-exit",
            PtyExit {
                session_id: event_session_id,
                run_id,
            },
        );
    });

    if !signing_in && provider_session_id.is_none() && agent == "kimi" {
        let discovery_app = app.clone();
        let discovery_session_id = session_id.clone();
        let discovery_ssh = ssh.clone();
        thread::spawn(move || {
            // The id appears with the first turn, which may be minutes away, so an idle tab is asked
            // less and less often rather than every second for as long as it stays open.
            let mut wait = Duration::from_secs(1);
            loop {
                let current = if let Some(root) = discovery_ssh.as_ref() {
                    ssh_provider_session_ids(root, "kimi-current", None)
                } else {
                    Ok(kimi_current_session(&discovery_app, &cwd)
                        .into_iter()
                        .collect::<HashSet<_>>())
                };
                // Whatever another tab already claimed is skipped, so overlapping launches settle apart.
                if let Ok(candidates) = current
                    && candidates.iter().any(|provider_session_id| {
                        update_provider_session(
                            &discovery_app,
                            &discovery_app.state::<ProviderSessions>(),
                            &discovery_session_id,
                            Some(provider_session_id.clone()),
                        )
                        .unwrap_or(false)
                    })
                {
                    break;
                }
                let running = discovery_app
                    .state::<Sessions>()
                    .0
                    .lock()
                    .is_ok_and(|sessions| sessions.contains_key(&discovery_session_id));
                if !running {
                    break;
                }
                thread::sleep(wait);
                let maximum = if discovery_ssh.is_some() { 60 } else { 10 };
                wait = (wait * 2).min(Duration::from_secs(maximum));
            }
        });
    }

    Ok(provider_session_id)
}

fn is_agent_process(process: &sysinfo::Process, agent: &str) -> bool {
    let executable_name = agent_executable(agent).unwrap_or(agent);
    let name = process.name().to_string_lossy().to_ascii_lowercase();
    if name.strip_suffix(".exe").unwrap_or(&name) == executable_name {
        return true;
    }
    process.cmd().iter().any(|argument| {
        let argument = argument.to_string_lossy().to_ascii_lowercase();
        let executable = Path::new(&argument)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        executable.strip_suffix(".exe").unwrap_or(executable) == executable_name
            || (agent == "codex" && executable == "codex.js")
            || (agent == "kimi" && argument.contains("kimi-code"))
            || (agent == "qwen" && argument.contains("qwen-code"))
    })
}

fn ancestor_pids(system: &System, start: sysinfo::Pid) -> impl Iterator<Item = sysinfo::Pid> + '_ {
    std::iter::successors(Some(start), move |pid| {
        let child = system.process(*pid)?;
        let parent_pid = child.parent()?;
        let parent = system.process(parent_pid)?;
        // Windows reuses PIDs, so reject a stale parent link that started after its child.
        (parent.start_time() <= child.start_time()).then_some(parent_pid)
    })
    .skip(1)
    .take(64)
}

fn agent_descendants(system: &System, root: sysinfo::Pid, agent: &str) -> Vec<sysinfo::Pid> {
    system
        .processes()
        .iter()
        .filter_map(|(pid, process)| {
            (is_agent_process(process, agent) && ancestor_pids(system, *pid).any(|p| p == root))
                .then_some(*pid)
        })
        .collect()
}

// An agent can leave a command running after its turn ends, and a shell started that way prints
// nothing. Every harness runs commands through a shell it starts itself with a command argument, so
// such a shell whose parent is the agent is work still in progress; a shell running a script, as an
// MCP server's launcher does, is not. cmd.exe is left out because Windows MCP servers run through it.
// Windows reuses a process id without checking its children, so a parent chain can loop.
#[tauri::command]
async fn agent_shells(sessions: State<'_, Sessions>, session_id: String) -> Result<bool, String> {
    let root = sessions
        .0
        .lock()
        .map_err(|error| error.to_string())?
        .get(&session_id)
        .and_then(|session| session.child.process_id());
    let Some(root) = root else {
        return Ok(false);
    };
    tauri::async_runtime::spawn_blocking(move || {
        let root = sysinfo::Pid::from_u32(root);
        let mut system = System::new();
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_cmd(UpdateKind::OnlyIfNotSet)
                .without_tasks(),
        );
        system.processes().values().any(|process| {
            let name = process.name().to_string_lossy().to_ascii_lowercase();
            matches!(
                name.strip_suffix(".exe").unwrap_or(&name),
                "sh" | "bash" | "zsh" | "fish" | "dash" | "ksh" | "nu" | "pwsh" | "powershell"
            ) && process.cmd().iter().any(|argument| {
                matches!(
                    argument.to_string_lossy().to_ascii_lowercase().as_str(),
                    "-c" | "-lc" | "-command" | "-encodedcommand"
                )
            }) && process
                .parent()
                .and_then(|parent| system.process(parent))
                .is_some_and(|parent| {
                    AGENTS.iter().any(|agent| is_agent_process(parent, agent))
                        && (parent.pid() == root
                            || ancestor_pids(&system, parent.pid()).any(|pid| pid == root))
                })
        })
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
fn watch_shell_agent<R: Runtime>(
    app: AppHandle<R>,
    sessions: State<Sessions>,
    session_id: String,
    agent: String,
) -> Result<(), String> {
    if !AGENTS.contains(&agent.as_str()) {
        return Err("Unknown agent".into());
    }
    let (root, alive, agent_watch, agent_processes) = {
        let sessions = sessions.0.lock().map_err(|error| error.to_string())?;
        let session = sessions.get(&session_id).ok_or("Session is not running")?;
        let root = session
            .child
            .process_id()
            .ok_or("Session has no process id")?;
        (
            sysinfo::Pid::from_u32(root),
            Arc::clone(&session.alive),
            Arc::clone(&session.agent_watch),
            Arc::clone(&session.agent_processes),
        )
    };
    thread::spawn(move || {
        // The run id is read when an event goes out, since a page that reattached has renamed it.
        let run_id = |app: &AppHandle<R>| {
            app.state::<Sessions>()
                .0
                .lock()
                .ok()
                .and_then(|sessions| {
                    sessions
                        .get(&session_id)
                        .map(|session| session.run_id.clone())
                })
                .unwrap_or_default()
        };
        let discover = ProcessRefreshKind::nothing()
            .with_cmd(UpdateKind::OnlyIfNotSet)
            .without_tasks();
        let mut system = System::new();
        let mut processes = Vec::new();
        for _ in 0..10 {
            if !alive.load(Ordering::Relaxed) {
                return;
            }
            system.refresh_processes_specifics(ProcessesToUpdate::All, true, discover);
            processes = agent_descendants(&system, root, &agent);
            if !processes.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(500));
        }
        if processes.is_empty() || !alive.load(Ordering::Relaxed) {
            return;
        }
        let watch = agent_watch.fetch_add(1, Ordering::Relaxed) + 1;
        if let Ok(mut running) = agent_processes.lock() {
            running.clone_from(&processes);
        }
        let _ = app.emit(
            "shell-agent",
            ShellAgent {
                session_id: session_id.clone(),
                run_id: run_id(&app),
                agent: Some(agent),
            },
        );
        // Discovery is brief; a long-running agent retains and refreshes only its matching child PIDs.
        system = System::new();
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&processes),
            true,
            ProcessRefreshKind::nothing().without_tasks(),
        );
        loop {
            thread::sleep(Duration::from_secs(1));
            if !alive.load(Ordering::Relaxed) || agent_watch.load(Ordering::Relaxed) != watch {
                return;
            }
            system.refresh_processes_specifics(
                ProcessesToUpdate::Some(&processes),
                true,
                ProcessRefreshKind::nothing().without_tasks(),
            );
            processes.retain(|pid| system.process(*pid).is_some());
            if processes.is_empty() {
                if let Ok(mut running) = agent_processes.lock() {
                    running.clear();
                }
                let _ = app.emit(
                    "shell-agent",
                    ShellAgent {
                        run_id: run_id(&app),
                        session_id,
                        agent: None,
                    },
                );
                return;
            }
        }
    });
    Ok(())
}

#[tauri::command]
async fn write_session(
    sessions: State<'_, Sessions>,
    session_id: String,
    data: Vec<u8>,
) -> Result<(), String> {
    let writer = {
        let sessions = sessions.0.lock().map_err(|error| error.to_string())?;
        sessions
            .get(&session_id)
            .ok_or("Session is not running")?
            .writer
            .clone()
    };
    // A full tty blocks the write until the child reads, so it runs off the async workers.
    tauri::async_runtime::spawn_blocking(move || {
        let mut writer = writer.lock().map_err(|error| error.to_string())?;
        writer.write_all(&data).map_err(|error| error.to_string())?;
        writer.flush().map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn resize_session(
    sessions: State<Sessions>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let sessions = sessions.0.lock().map_err(|error| error.to_string())?;
    let session = sessions.get(&session_id).ok_or("Session is not running")?;
    session
        .master
        .resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn acknowledge_output(sessions: State<Sessions>, session_id: String, bytes: usize) {
    if let Some(backlog) = sessions.0.lock().ok().and_then(|sessions| {
        sessions
            .get(&session_id)
            .map(|session| Arc::clone(&session.backlog))
    }) {
        backlog.acknowledge(bytes);
    }
}

#[tauri::command]
fn stop_session(sessions: State<Sessions>, session_id: String) -> Result<(), String> {
    let mut sessions = sessions.0.lock().map_err(|error| error.to_string())?;
    if let Some(session) = sessions.get_mut(&session_id) {
        stop_pty(session)?;
        sessions.remove(&session_id);
    }
    Ok(())
}

#[tauri::command]
fn delete_session_data<R: Runtime>(
    app: AppHandle<R>,
    provider_sessions: State<ProviderSessions>,
    session_id: String,
    agent: String,
    account: Option<String>,
) -> Result<(), String> {
    uuid::Uuid::parse_str(&session_id).map_err(|_| "Invalid session ID")?;
    let directory = app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?;
    for path in [
        directory.join(format!("claude-{session_id}.json")),
        usage_directory(&app, &agent, account.as_deref())?.join(format!("usage-{session_id}.json")),
    ] {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    if let Err(error) = fs::remove_dir_all(directory.join(format!("activity-{session_id}")))
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error.to_string());
    }
    update_provider_session(&app, &provider_sessions, &session_id, None).map(|_| ())
}

#[tauri::command]
async fn list_directory(
    settings: State<'_, FileBrowserSettings>,
    roots: State<'_, Roots>,
    root_id: String,
    path: String,
    after: Option<DirectoryCursor>,
) -> Result<DirectoryListing, String> {
    if let Some(root) = ssh_root(&roots, &root_id)? {
        let hide_hidden = settings.hide_hidden.load(Ordering::Relaxed);
        return tauri::async_runtime::spawn_blocking(move || {
            let after =
                after.map(|cursor| directory_key(&cursor.name, &cursor.path, cursor.is_directory));
            let mut page = BTreeMap::new();
            let mut has_more = false;
            let mut pending = Vec::new();
            let mut fields = Vec::new();
            ssh_stream(
                &root,
                &scoped_ssh_script(
                    &root,
                    &path,
                    "find \"$path\" -mindepth 1 -maxdepth 1 -printf '%f\\0%p\\0%y\\0'",
                )?,
                None,
                |chunk| {
                    pending.extend_from_slice(chunk);
                    let mut consumed = 0;
                    while let Some(end) = pending[consumed..].iter().position(|byte| *byte == 0) {
                        let end = consumed + end;
                        fields.push(pending[consumed..end].to_vec());
                        consumed = end + 1;
                        if fields.len() != 3 {
                            continue;
                        }
                        let record = std::mem::take(&mut fields);
                        let name = String::from_utf8_lossy(&record[0]).into_owned();
                        if hide_hidden && name.starts_with('.') {
                            continue;
                        }
                        let entry = FileEntry {
                            name,
                            path: String::from_utf8_lossy(&record[1]).into_owned(),
                            is_directory: record[2] == b"d",
                            is_symlink: record[2] == b"l",
                        };
                        page_directory_entry(&mut page, &mut has_more, &after, entry);
                    }
                    pending.drain(..consumed);
                    Ok(())
                },
            )?;
            if !pending.is_empty() || !fields.is_empty() {
                return Err("Could not read remote directory".into());
            }
            Ok(directory_listing(page, has_more))
        })
        .await
        .map_err(|error| error.to_string())?;
    }
    let root = root_path(&roots, &root_id)?;
    let hide_hidden = settings.hide_hidden.load(Ordering::Relaxed);
    tauri::async_runtime::spawn_blocking(move || {
        let path = fs::canonicalize(path).map_err(|error| error.to_string())?;
        if !path.starts_with(&root) {
            return Err("Path is outside the selected folder".into());
        }
        let after =
            after.map(|cursor| directory_key(&cursor.name, &cursor.path, cursor.is_directory));
        let mut page = BTreeMap::new();
        let mut has_more = false;
        for entry in fs::read_dir(path).map_err(|error| error.to_string())? {
            let Ok(entry) = entry else { continue };
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if hide_hidden && name.starts_with('.') {
                continue;
            }
            let entry = FileEntry {
                name,
                path: path_text(&entry.path()),
                is_directory: file_type.is_dir(),
                is_symlink: file_type.is_symlink(),
            };
            page_directory_entry(&mut page, &mut has_more, &after, entry);
        }
        Ok(directory_listing(page, has_more))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn read_text_file(
    roots: State<'_, Roots>,
    root_id: String,
    path: String,
) -> Result<TextFile, String> {
    let (bytes, baseline) = if let Some(root) = ssh_root(&roots, &root_id)? {
        tauri::async_runtime::spawn_blocking(move || {
            let marker = format!("lite-file-{}", uuid::Uuid::new_v4());
            let separator = format!("\0{marker}\0");
            let output = ssh_output(
                &root,
                &ssh_file_script(
                    &path,
                    &format!(
                        "head -c {} -- \"$path\" || exit; printf '\\0%s\\0' {}; parent=${{path%/*}}; repository=$(git -C \"$parent\" rev-parse --show-toplevel 2>/dev/null) || {{ printf '0\\0'; exit 0; }}; case \"$path\" in \"$repository\"/*) pathspec=${{path#\"$repository\"/}};; *) printf '0\\0'; exit 0;; esac; if ! git -C \"$repository\" --literal-pathspecs ls-files --error-unmatch -- \"$pathspec\" >/dev/null 2>&1; then git -C \"$repository\" check-ignore -q -- \"$pathspec\"; ignored=$?; if test \"$ignored\" = 1; then printf '1\\0'; else printf '0\\0'; fi; exit 0; fi; {SSH_GIT_BASE} object=$base:$pathspec; if ! git -C \"$repository\" cat-file -e \"$object\" 2>/dev/null; then printf '1\\0'; exit 0; fi; baseline=$(mktemp) || {{ printf '0\\0'; exit 0; }}; code=$(mktemp) || {{ rm -f -- \"$baseline\"; printf '0\\0'; exit 0; }}; trap 'rm -f -- \"$baseline\" \"$code\"' EXIT; {{ git -C \"$repository\" cat-file --filters \"--path=$pathspec\" \"$object\"; printf '%s' $? > \"$code\"; }} | head -c {} > \"$baseline\"; result=$(cat \"$code\"); size=$(wc -c < \"$baseline\"); if test \"$result\" = 0 && test \"$size\" -le {MAX_FILE_BYTES}; then printf '1\\0'; cat -- \"$baseline\"; else printf '0\\0'; fi; rm -f -- \"$baseline\" \"$code\"; trap - EXIT",
                        MAX_FILE_BYTES + 1,
                        posix_quote(&marker),
                        MAX_FILE_BYTES + 1,
                    ),
                ),
            )?;
            let separator = separator.as_bytes();
            let split = output
                .windows(separator.len())
                .position(|window| window == separator)
                .ok_or_else(|| "Could not read remote file".to_owned())?;
            let (contents, rest) = output.split_at(split);
            let rest = &rest[separator.len()..];
            let Some(status) = rest.first() else {
                return Err("Could not read remote file".to_owned());
            };
            if rest.get(1) != Some(&0) {
                return Err("Could not read remote file".to_owned());
            }
            Ok::<(Vec<u8>, Option<Vec<u8>>), String>((
                contents.to_vec(),
                (*status == b'1').then(|| rest[2..].to_vec()),
            ))
        })
        .await
        .map_err(|error| error.to_string())??
    } else {
        tauri::async_runtime::spawn_blocking(move || {
            let path = fs::canonicalize(path).map_err(|error| error.to_string())?;
            let mut bytes = Vec::new();
            fs::File::open(&path)
                .and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes))
                .map_err(|error| error.to_string())?;
            let baseline = (|| {
                let git = resolve_executable("git")?;
                let repository = fs::canonicalize(
                    command_output(&git, path.parent()?, &["rev-parse", "--show-toplevel"]).ok()?,
                )
                .ok()?;
                let pathspec = path
                    .strip_prefix(&repository)
                    .ok()?
                    .components()
                    .map(|component| component.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                if command_output(
                    &git,
                    &repository,
                    &[
                        "--literal-pathspecs",
                        "ls-files",
                        "--error-unmatch",
                        "--",
                        &pathspec,
                    ],
                )
                .is_err()
                {
                    let ignored = Command::new(&git)
                        .arg("-C")
                        .arg(&repository)
                        .args(["check-ignore", "-q", "--", &pathspec])
                        .status()
                        .ok()?;
                    return (ignored.code() == Some(1)).then(Vec::new);
                }
                let base = git_diff_base(&git, &repository).ok()?;
                let object = format!("{base}:{pathspec}");
                if command_output(&git, &repository, &["cat-file", "-e", &object]).is_err() {
                    return Some(Vec::new());
                }
                let mut child = Command::new(git)
                    .arg("-C")
                    .arg(repository)
                    .args(["cat-file", "--filters"])
                    .arg(format!("--path={pathspec}"))
                    .arg(object)
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()?;
                let mut output = Vec::new();
                if child
                    .stdout
                    .take()?
                    .take(MAX_FILE_BYTES + 1)
                    .read_to_end(&mut output)
                    .is_err()
                {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                if output.len() > MAX_FILE_BYTES as usize {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                child.wait().ok()?.success().then_some(output)
            })();
            Ok::<(Vec<u8>, Option<Vec<u8>>), String>((bytes, baseline))
        })
        .await
        .map_err(|error| error.to_string())??
    };
    Ok(TextFile {
        contents: file_text(bytes)?,
        baseline: baseline.and_then(|bytes| file_text(bytes).ok()),
    })
}

// The sidebar shows a file only as UTF-8 text within MAX_FILE_BYTES.
fn file_text(bytes: Vec<u8>) -> Result<String, String> {
    if bytes.len() > MAX_FILE_BYTES as usize {
        return Err("File is larger than 500 KB".into());
    }
    if bytes.contains(&0) {
        return Err("Binary files cannot be previewed".into());
    }
    String::from_utf8(bytes).map_err(|_| "File is not UTF-8 text".into())
}

#[tauri::command]
async fn read_image_file(
    roots: State<'_, Roots>,
    root_id: String,
    path: String,
) -> Result<tauri::ipc::Response, String> {
    let bytes = if let Some(root) = ssh_root(&roots, &root_id)? {
        tauri::async_runtime::spawn_blocking(move || {
            let script = format!("head -c {} -- {}", MAX_IMAGE_BYTES + 1, posix_quote(&path));
            let mut bytes = Vec::new();
            ssh_stream(&root, &script, None, |chunk| {
                if bytes.len() + chunk.len() > MAX_IMAGE_BYTES as usize {
                    return Err("Image is larger than 10 MB".into());
                }
                bytes.extend_from_slice(chunk);
                Ok(())
            })?;
            Ok::<Vec<u8>, String>(bytes)
        })
        .await
        .map_err(|error| error.to_string())??
    } else {
        tauri::async_runtime::spawn_blocking(move || {
            let mut bytes = Vec::new();
            fs::File::open(path)
                .and_then(|file| file.take(MAX_IMAGE_BYTES + 1).read_to_end(&mut bytes))
                .map_err(|error| error.to_string())?;
            if bytes.len() > MAX_IMAGE_BYTES as usize {
                return Err("Image is larger than 10 MB".into());
            }
            Ok::<Vec<u8>, String>(bytes)
        })
        .await
        .map_err(|error| error.to_string())??
    };
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
async fn write_text_file(
    roots: State<'_, Roots>,
    root_id: String,
    path: String,
    contents: String,
    original: String,
) -> Result<(), String> {
    if contents.len() > MAX_FILE_BYTES as usize || original.len() > MAX_FILE_BYTES as usize {
        return Err("File is larger than 500 KB".into());
    }
    if let Some(root) = ssh_root(&roots, &root_id)? {
        return tauri::async_runtime::spawn_blocking(move || {
            let script = ssh_file_script(
                &path,
                &format!("set -e; test -f \"$path\" || {{ printf '%s\\n' 'Only files can be edited' >&2; exit 1; }}; parent=${{path%/*}}; test -n \"$parent\" || parent=/; tmp=$(mktemp \"$parent\"/.lite.XXXXXX); trap 'rm -f -- \"$tmp\" \"$input\"' EXIT; input=$(mktemp \"$parent\"/.lite.XXXXXX); cat > \"$input\"; tail -c +{} \"$input\" > \"$tmp\"; head -c {} \"$input\" | cmp -s - \"$path\" || {{ printf '%s\\n' 'The file changed on disk. Copy your draft before reopening it to compare changes.' >&2; exit 1; }}; chmod --reference=\"$path\" \"$tmp\"; mv -- \"$tmp\" \"$path\"", original.len() + 1, original.len()),
            );
            let mut input = original.into_bytes();
            input.extend_from_slice(contents.as_bytes());
            ssh_stream(&root, &script, Some(&input), |_| Ok(()))
        })
        .await
        .map_err(|error| error.to_string())?;
    }
    tauri::async_runtime::spawn_blocking(move || {
        let path = fs::canonicalize(path).map_err(|error| error.to_string())?;
        if !path.is_file() {
            return Err("Only files can be edited".into());
        }
        let mut current = Vec::new();
        fs::File::open(&path)
            .and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_end(&mut current))
            .map_err(|error| error.to_string())?;
        if current != original.as_bytes() {
            return Err(
                "The file changed on disk. Copy your draft before reopening it to compare changes."
                    .into(),
            );
        }
        let permissions = fs::metadata(&path)
            .map_err(|error| error.to_string())?
            .permissions();
        write_atomic(&path, contents.as_bytes())?;
        fs::set_permissions(path, permissions).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn delete_entry(
    roots: State<'_, Roots>,
    root_id: String,
    path: String,
) -> Result<(), String> {
    if let Some(root) = ssh_root(&roots, &root_id)? {
        return tauri::async_runtime::spawn_blocking(move || {
            let path = remote_path(&root, &path)?;
            if path.trim_end_matches('/') == root.path.trim_end_matches('/') {
                return Err("The selected folder cannot be deleted".into());
            }
            let (parent, name) = path
                .rsplit_once('/')
                .ok_or("Path is outside the selected folder")?;
            if name.is_empty() || matches!(name, "." | "..") {
                return Err("Path is outside the selected folder".into());
            }
            let script = scoped_ssh_script(
                &root,
                if parent.is_empty() { "/" } else { parent },
                &format!("rm -rf -- \"$path\"/{}", posix_quote(name)),
            )?;
            ssh_text(&root, &script).map(|_| ())
        })
        .await
        .map_err(|error| error.to_string())?;
    }
    let root = root_path(&roots, &root_id)?;
    let path = scoped_entry(&root, &path)?;
    remove_entry(&path)
}

// The installed families whose letters share one width, the ones a terminal can use. Each font file is read
// directly, only as far as the check needs, so every platform answers the same way without a font library.
// macOS hides its interface faces behind names that begin with a period.
#[tauri::command]
async fn monospace_fonts<R: Runtime>(app: AppHandle<R>) -> Result<Vec<String>, String> {
    let home = app.path().home_dir().map_err(|error| error.to_string())?;
    let data = app
        .path()
        .local_data_dir()
        .map_err(|error| error.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut folders: Vec<PathBuf> = if cfg!(target_os = "macos") {
            vec![
                "/System/Library/Fonts".into(),
                "/Library/Fonts".into(),
                home.join("Library/Fonts"),
            ]
        } else if cfg!(windows) {
            let windows = std::env::var_os("WINDIR").map_or("C:\\Windows".into(), PathBuf::from);
            vec![windows.join("Fonts"), data.join("Microsoft/Windows/Fonts")]
        } else {
            // fontconfig's default folders.
            vec![
                "/usr/share/fonts".into(),
                "/usr/local/share/fonts".into(),
                data.join("fonts"),
                home.join(".fonts"),
            ]
        };
        let mut families = BTreeSet::new();
        let mut seen = HashSet::new();
        while let Some(folder) = folders.pop() {
            // Linked folders are followed, as fontconfig follows them, but each real folder is read once so a
            // link back up the tree cannot loop.
            if !fs::canonicalize(&folder).is_ok_and(|real| seen.insert(real)) {
                continue;
            }
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                // Only regular files are opened, since opening a named pipe would wait forever.
                if path.is_dir() {
                    folders.push(path);
                } else if path.is_file()
                    && let Ok(mut file) = fs::File::open(path)
                {
                    families.extend(monospace_families(&mut file));
                }
            }
        }
        let mut families: Vec<String> = families
            .into_iter()
            .filter(|family| !family.starts_with('.'))
            .collect();
        families.sort_by_key(|family| family.to_lowercase());
        families
    })
    .await
    .map_err(|error| error.to_string())
}

// A font file's monospaced families: a collection holds several faces, any other font file one. Collections are
// read to far more faces than any real one holds (Sarasa Gothic's holds about 420), so a crafted file with
// thousands of faces cannot repeat the work without end.
fn monospace_families(file: &mut fs::File) -> Vec<String> {
    let header = font_bytes(file, 0, 12).unwrap_or_default();
    let faces: Vec<u32> = match header.get(..4) {
        Some(b"ttcf") => font_number(&header, 8, 4)
            .and_then(|count| font_bytes(file, 12, 4 * count.min(1024)))
            .unwrap_or_default()
            .chunks(4)
            .filter_map(|offset| font_number(offset, 0, 4))
            .collect(),
        Some([0, 1, 0, 0] | b"OTTO" | b"true") => vec![0],
        _ => Vec::new(),
    };
    faces
        .into_iter()
        .filter_map(|face| monospace_family(file, face.into()))
        .collect()
}

// A face's family when its 'i' and 'M' share one advance, as every monospaced face's letters do and no
// proportional face's do. Emoji, symbol, and bitmap faces have no such letters to compare.
fn monospace_family(file: &mut fs::File, face: u64) -> Option<String> {
    let count = font_number(&font_bytes(file, face, 12)?, 4, 2)?;
    let tables = font_bytes(file, face + 12, 16 * count)?;
    let table = |tag: &[u8]| {
        let entry = tables.chunks(16).find(|entry| entry.starts_with(tag))?;
        Some((
            u64::from(font_number(entry, 8, 4)?),
            font_number(entry, 12, 4)?,
        ))
    };
    let (cmap, length) = table(b"cmap")?;
    let cmap = font_bytes(file, cmap, length)?;
    let metrics = font_number(&font_bytes(file, table(b"hhea")?.0 + 34, 2)?, 0, 2)?;
    let hmtx = table(b"hmtx")?.0;
    // Glyphs past the last horizontal metric share its advance.
    let mut advance = |letter| {
        let glyph = font_glyph(&cmap, letter)?.min(metrics.checked_sub(1)?);
        font_number(&font_bytes(file, hmtx + 4 * u64::from(glyph), 2)?, 0, 2)
            .filter(|&width| width > 0)
    };
    if advance('i')? != advance('M')? {
        return None;
    }
    let (name, length) = table(b"name")?;
    font_family(&font_bytes(file, name, length)?)
}

// The glyph a letter maps to through the font's first format 4 character map, the Unicode map text fonts carry
// for compatibility. Only that one is read, so a crafted font cannot make the lookup repeat.
fn font_glyph(cmap: &[u8], letter: char) -> Option<u32> {
    let code = u32::from(letter);
    let at = (0..font_number(cmap, 2, 2)? as usize).find_map(|index| {
        let at = font_number(cmap, 8 + 8 * index, 4)? as usize;
        (font_number(cmap, at, 2)? == 4).then_some(at)
    })?;
    // Four parallel arrays, each a segment of two bytes: end codes, start codes, deltas, range offsets.
    let size = font_number(cmap, at + 6, 2)? as usize;
    let segment = (0..size)
        .step_by(2)
        .find(|&segment| font_number(cmap, at + 14 + segment, 2).is_some_and(|end| end >= code))?;
    let start = font_number(cmap, at + 16 + size + segment, 2)?;
    let delta = font_number(cmap, at + 16 + 2 * size + segment, 2)?;
    let range_at = at + 16 + 3 * size + segment;
    let glyph = match font_number(cmap, range_at, 2)? as usize {
        _ if code < start => return None,
        0 => code,
        range => font_number(cmap, range_at + range + 2 * (code - start) as usize, 2)
            .filter(|&glyph| glyph > 0)?,
    };
    Some((glyph + delta) & 0xFFFF).filter(|&glyph| glyph > 0)
}

// The family a face goes by in CSS: its typographic family over its legacy one, in English when it has several.
// Records are ranked by their headers alone, so only the chosen name is ever decoded.
fn font_family(name: &[u8]) -> Option<String> {
    let strings = font_number(name, 4, 2)? as usize;
    let (_, platform, text) = (0..font_number(name, 2, 2)? as usize)
        .filter_map(|index| {
            let record = name.get(6 + 12 * index..18 + 12 * index)?;
            let field = |at| font_number(record, at, 2);
            let (platform, encoding, language, id) = (field(0)?, field(2)?, field(4)?, field(6)?);
            let at = strings + field(10)? as usize;
            let text = name.get(at..at + field(8)? as usize)?;
            let english = matches!((platform, language), (0, _) | (1, 0) | (3, 0x409));
            (matches!(id, 1 | 16) && matches!((platform, encoding), (0 | 3, _) | (1, 0)))
                .then_some(((id == 16, english), platform, text))
        })
        .max_by_key(|(rank, ..)| *rank)?;
    // Unicode and Windows names are UTF-16; Apple's own faces name themselves only in Mac Roman, whose family
    // names are ASCII.
    let text = if platform == 1 {
        text.iter().map(|&byte| char::from(byte)).collect()
    } else {
        char::decode_utf16(
            text.chunks_exact(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]])),
        )
        .collect::<Result<String, _>>()
        .ok()?
    };
    // The name goes into a quoted CSS font-family, so one that could end the quote is not used.
    (!text.is_empty() && !text.contains(['"', '\\']) && !text.contains(char::is_control))
        .then_some(text)
}

// A big-endian number, as font tables store them.
fn font_number(bytes: &[u8], at: usize, size: usize) -> Option<u32> {
    Some(
        bytes
            .get(at..at + size)?
            .iter()
            .fold(0, |number, &byte| number << 8 | u32::from(byte)),
    )
}

// A span of a font file, read without trusting its length: a short file ends the read, and no span is read past
// 1 MiB, far more than any real table (the largest on macOS is about 320 KB), so a file claiming gigabytes costs
// no more than one that does not.
fn font_bytes(file: &mut fs::File, at: u64, length: u32) -> Option<Vec<u8>> {
    let length = length.min(1 << 20);
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut bytes = Vec::new();
    Read::by_ref(file)
        .take(length.into())
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() == length as usize).then_some(bytes)
}

#[tauri::command]
fn hide_hidden_files(settings: State<'_, FileBrowserSettings>) -> bool {
    settings.hide_hidden.load(Ordering::Relaxed)
}

#[tauri::command]
fn set_hide_hidden_files<R: Runtime>(
    app: AppHandle<R>,
    settings: State<'_, FileBrowserSettings>,
    hide: bool,
) -> Result<(), String> {
    let path = hide_hidden_path(&app)?;
    if hide {
        write_atomic(&path, b"")?;
    } else {
        forget_record(&path)?;
    }
    settings.hide_hidden.store(hide, Ordering::Relaxed);
    Ok(())
}

fn git_change(record: &[u8]) -> Result<Option<GitChange>, String> {
    if record.len() < 4 || record[2] != b' ' {
        return Ok(None);
    }
    Ok(Some(GitChange {
        status: String::from_utf8_lossy(&record[..2]).into_owned(),
        path: String::from_utf8(record[3..].to_vec())
            .map_err(|_| "Git status contains a non-UTF-8 path")?,
    }))
}

fn git_line_diffs(output: &[u8]) -> BTreeMap<String, LineDiff> {
    output
        .split(|byte| *byte == 0)
        .filter_map(|record| {
            let mut fields = record.splitn(3, |byte| *byte == b'\t');
            let additions = String::from_utf8_lossy(fields.next()?).parse().ok()?;
            let deletions = String::from_utf8_lossy(fields.next()?).parse().ok()?;
            let path = fields.next().filter(|path| !path.is_empty())?;
            Some((
                String::from_utf8_lossy(path).into_owned(),
                LineDiff {
                    additions,
                    deletions,
                },
            ))
        })
        .collect()
}

fn parse_git_changes(mut reader: impl BufRead) -> Result<(Vec<GitChange>, bool), String> {
    let mut changes = Vec::new();
    loop {
        let mut record = Vec::new();
        if reader
            .read_until(0, &mut record)
            .map_err(|error| error.to_string())?
            == 0
        {
            break;
        }
        record.pop();
        let Some(change) = git_change(&record)? else {
            continue;
        };
        // Porcelain v1 -z puts a rename's destination first and its source in the next record.
        if change
            .status
            .bytes()
            .any(|byte| matches!(byte, b'R' | b'C'))
        {
            let mut source = Vec::new();
            reader
                .read_until(0, &mut source)
                .map_err(|error| error.to_string())?;
        }
        changes.push(change);
        if changes.len() > MAX_GIT_CHANGES {
            break;
        }
    }
    let truncated = changes.len() > MAX_GIT_CHANGES;
    changes.truncate(MAX_GIT_CHANGES);
    Ok((changes, truncated))
}

fn truncate_to_record(output: &mut Vec<u8>) {
    if output.last() != Some(&0) {
        output.truncate(
            output
                .iter()
                .rposition(|byte| *byte == 0)
                .map_or(0, |position| position + 1),
        );
    }
}

fn bounded_git_changes(
    git: &Path,
    path: &Path,
    args: &[&str],
) -> Result<(Vec<GitChange>, bool), String> {
    let mut child = Command::new(git)
        .arg("-C")
        .arg(path_text(path))
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())?;
    let stdout = child.stdout.take().ok_or("Could not read Git status")?;
    let (changes, truncated) = match parse_git_changes(BufReader::new(stdout)) {
        Ok(result) => result,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
    };
    if truncated {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|error| error.to_string())?;
    if !status.success() && !truncated {
        return Err("Could not read Git status".into());
    }
    Ok((changes, truncated))
}

fn bounded_git_output(
    git: &Path,
    directory: &Path,
    args: &[&str],
    accepted_codes: &[i32],
) -> Result<String, String> {
    let mut child = Command::new(git)
        .arg("-C")
        .arg(path_text(directory))
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())?;
    let stdout = child.stdout.take().ok_or("Could not read Git diff")?;
    let mut output = Vec::new();
    stdout
        .take(MAX_GIT_DIFF_BYTES + 1)
        .read_to_end(&mut output)
        .map_err(|error| error.to_string())?;
    if output.len() > MAX_GIT_DIFF_BYTES as usize {
        let _ = child.kill();
        let _ = child.wait();
        return Err("Diff is larger than 1 MB; inspect it with Git in the terminal".into());
    }
    let status = child.wait().map_err(|error| error.to_string())?;
    if !status
        .code()
        .is_some_and(|code| accepted_codes.contains(&code))
    {
        return Err("Could not read Git diff; refresh Git and try again".into());
    }
    Ok(String::from_utf8_lossy(&output).into_owned())
}

fn ssh_git_diff(root: &SshRoot, path: &str) -> Result<String, String> {
    let scope = ssh_scope_guard(
        &root.path,
        "ancestor",
        "This change is outside the selected folder; start a session from the repository root to view it",
    );
    let mut output = Vec::new();
    ssh_stream(
        root,
        &format!(
            "root={}; pathspec={}; repository=$(git -C \"$root\" rev-parse --show-toplevel) || exit; file=\"${{repository%/}}/$pathspec\"; ancestor=\"$file\"; while ! test -e \"$ancestor\" && ! test -L \"$ancestor\"; do parent=${{ancestor%/*}}; ancestor=${{parent:-/}}; done; ancestor=$(realpath -- \"$ancestor\") || exit; {scope}if git -C \"$repository\" --literal-pathspecs ls-files --others --exclude-standard -- \"$pathspec\" | grep -q .; then git -C \"$repository\" diff --no-index --no-ext-diff --no-textconv --no-renames --no-color -- /dev/null \"$file\" || test $? -eq 1; else {SSH_GIT_BASE} git -C \"$repository\" --literal-pathspecs diff --no-ext-diff --no-textconv --no-renames --no-color \"$base\" -- \"$pathspec\"; fi",
            posix_quote(&root.path),
            posix_quote(path),
        ),
        None,
        |chunk| {
            if output.len() + chunk.len() > MAX_GIT_DIFF_BYTES as usize {
                return Err("Diff is larger than 1 MB; inspect it with Git in the terminal".into());
            }
            output.extend_from_slice(chunk);
            Ok(())
        },
    )?;
    Ok(String::from_utf8_lossy(&output).into_owned())
}

fn git_diff_base(git: &Path, repository: &Path) -> Result<String, String> {
    command_output(git, repository, &["rev-parse", "--verify", "HEAD"])
        .map(|_| "HEAD".into())
        .or_else(|_| {
            command_output(
                git,
                repository,
                &[
                    "hash-object",
                    "-t",
                    "tree",
                    if cfg!(windows) { "NUL" } else { "/dev/null" },
                ],
            )
        })
}

#[tauri::command]
async fn git_diff(
    roots: State<'_, Roots>,
    root_id: String,
    path: String,
) -> Result<String, String> {
    let relative = Path::new(&path);
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(
            "This change is outside the selected folder; start a session from the repository root to view it"
                .into(),
        );
    }
    if let Some(root) = ssh_root(&roots, &root_id)? {
        return tauri::async_runtime::spawn_blocking(move || ssh_git_diff(&root, &path))
            .await
            .map_err(|error| error.to_string())?;
    }
    let granted = root_path(&roots, &root_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let relative = Path::new(&path);
        let git = resolve_executable("git").unwrap_or_else(|| "git".into());
        let repository = fs::canonicalize(command_output(
            &git,
            &granted,
            &["rev-parse", "--show-toplevel"],
        )?)
        .map_err(|error| error.to_string())?;
        let file = relative
            .components()
            .fold(repository.clone(), |mut file, component| {
                if let Component::Normal(part) = component {
                    file.push(part);
                }
                file
            });
        let mut ancestor = file.as_path();
        while !ancestor.exists() {
            ancestor = ancestor
                .parent()
                .ok_or("This change is outside the selected folder")?;
        }
        let ancestor = fs::canonicalize(ancestor).map_err(|error| error.to_string())?;
        if !ancestor.starts_with(&granted) {
            return Err(
                "This change is outside the selected folder; start a session from the repository root to view it"
                    .into(),
            );
        }
        let pathspec = path_text(relative);
        let file = path_text(&file);
        let untracked = !bounded_git_output(
            &git,
            &repository,
            &[
                "--literal-pathspecs",
                "ls-files",
                "--others",
                "--exclude-standard",
                "-z",
                "--",
                &pathspec,
            ],
            &[0],
        )?
        .is_empty();
        if untracked {
            let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
            return bounded_git_output(
                &git,
                &repository,
                &[
                    "diff",
                    "--no-index",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--no-renames",
                    "--no-color",
                    "--",
                    null,
                    &file,
                ],
                &[0, 1],
            );
        }
        let base = git_diff_base(&git, &repository)?;
        let mut args = vec![
            "--literal-pathspecs",
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--no-color",
        ];
        args.push(&base);
        args.extend(["--", &pathspec]);
        bounded_git_output(&git, &repository, &args, &[0])
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn git_status(roots: State<'_, Roots>, root_id: String) -> Result<Option<GitStatus>, String> {
    if let Some(root) = ssh_root(&roots, &root_id)? {
        return tauri::async_runtime::spawn_blocking(move || {
            let marker = format!("lite-git-{}", uuid::Uuid::new_v4());
            let separator = format!("\0{marker}\0");
            let status_limit = 900_000;
            let output = ssh_output(
                &root,
                &format!(
                    "root={}; repository=$(git -C \"$root\" rev-parse --show-toplevel 2>/dev/null) || {{ printf '%s\\0\\0\\0' {}; exit 0; }}; case \"$root\" in \"$repository\") scope=.;; \"$repository\"/*) scope=${{root#\"$repository\"/}};; *) printf '%s\\n' 'The selected folder is outside the Git repository' >&2; exit 1;; esac; branch=$(git -C \"$root\" branch --show-current) || exit; upstream=; counts=; test -n \"$branch\" && upstream=$(git -C \"$root\" rev-parse --abbrev-ref --symbolic-full-name '@{{upstream}}' 2>/dev/null) && counts=$(git -C \"$root\" rev-list --left-right --count '@{{upstream}}...HEAD' 2>/dev/null); last=$(git -C \"$root\" log -1 --format=%cI%n%s 2>/dev/null); {SSH_GIT_BASE} code=$(mktemp) || exit; trap 'rm -f -- \"$code\"' EXIT; printf '%s\\0%s\\0%s\\0%s\\0%s\\0%s\\0' {} \"$repository\" \"$branch\" \"$upstream\" \"$counts\" \"$last\"; {{ git -C \"$repository\" --literal-pathspecs status --porcelain=v1 -z --no-renames --untracked-files=all -- \"$scope\"; printf '%s' $? > \"$code\"; }} | head -z -n {} | head -c {status_limit}; result=$(cat \"$code\"); test \"$result\" = 0 || test \"$result\" = 141 || exit \"$result\"; printf '\\0%s\\0' {}; {{ git -C \"$repository\" --literal-pathspecs diff --no-ext-diff --no-textconv --no-renames --numstat -z \"$base\" -- \"$scope\"; printf '%s' $? > \"$code\"; }} | head -c {MAX_GIT_DIFF_BYTES}; result=$(cat \"$code\"); test \"$result\" = 0 || test \"$result\" = 141 || exit \"$result\"; rm -f -- \"$code\"; trap - EXIT",
                    posix_quote(&root.path),
                    posix_quote(&marker),
                    posix_quote(&marker),
                    MAX_GIT_CHANGES + 1,
                    posix_quote(&marker),
                ),
            )?;
            let mut header = output.splitn(7, |byte| *byte == 0);
            if header.next() != Some(marker.as_bytes()) {
                return Err("Could not read remote Git status".into());
            }
            let repository = String::from_utf8(header.next().unwrap_or_default().to_vec())
                .map_err(|_| "Git returned a non-UTF-8 repository path")?;
            if repository.is_empty() {
                return Ok(None);
            }
            let branch = String::from_utf8(header.next().unwrap_or_default().to_vec())
                .map_err(|_| "Git returned a non-UTF-8 branch")?;
            let [upstream, counts, log] = [(); 3]
                .map(|()| String::from_utf8_lossy(header.next().unwrap_or_default()).into_owned());
            let head = branch_head(&branch, &upstream, &counts, log.trim_end());
            let body = header.next().ok_or("Could not read remote Git status")?;
            let separator = separator.as_bytes();
            let split = body
                .windows(separator.len())
                .position(|window| window == separator)
                .ok_or("Could not read remote Git status")?;
            let mut status = body[..split].to_vec();
            let byte_truncated = status.len() == status_limit;
            if byte_truncated {
                truncate_to_record(&mut status);
            }
            let (changes, record_truncated) = parse_git_changes(std::io::Cursor::new(status))?;
            let changes_truncated = byte_truncated || record_truncated;
            let scope = root
                .path
                .strip_prefix(&repository)
                .ok_or("The selected folder is outside the Git repository")?
                .trim_start_matches('/');
            let mut diffs = body[split + separator.len()..].to_vec();
            truncate_to_record(&mut diffs);
            Ok(Some(git_status_result(
                repository,
                branch,
                changes,
                git_line_diffs(&diffs),
                changes_truncated,
                Path::new(scope),
                head,
            )))
        })
        .await
        .map_err(|error| error.to_string())?;
    }
    let path = root_path(&roots, &root_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        // Locating Git runs a login shell, so one refresh resolves it once rather than once per command.
        let git = resolve_executable("git").unwrap_or_else(|| "git".into());
        let root = match command_output(&git, &path, &["rev-parse", "--show-toplevel"]) {
            Ok(root) => root,
            Err(_) => return Ok(None),
        };
        let repository = fs::canonicalize(&root).map_err(|error| error.to_string())?;
        let scope = path
            .strip_prefix(&repository)
            .map_err(|_| "The selected folder is outside the Git repository")?;
        let scope_text = if scope.as_os_str().is_empty() {
            ".".into()
        } else {
            path_text(scope)
        };
        // Run branch/upstream/log queries concurrently with the working-tree status scan, and skip
        // `git diff --numstat` altogether when there are no tracked modifications.
        let (branch, head, (changes, changes_truncated), line_diffs) = thread::scope(|scope| {
            let meta = scope.spawn(|| -> Result<(String, BranchHead), String> {
                let branch = command_output(&git, &path, &["branch", "--show-current"])?;
                let upstream = if branch.is_empty() {
                    String::new()
                } else {
                    command_output(
                        &git,
                        &path,
                        &[
                            "rev-parse",
                            "--abbrev-ref",
                            "--symbolic-full-name",
                            "@{upstream}",
                        ],
                    )
                    .unwrap_or_default()
                };
                let counts = if upstream.is_empty() {
                    String::new()
                } else {
                    command_output(
                        &git,
                        &path,
                        &["rev-list", "--left-right", "--count", "@{upstream}...HEAD"],
                    )
                    .unwrap_or_default()
                };
                let log = command_output(&git, &path, &["log", "-1", "--format=%cI%n%s"])
                    .unwrap_or_default();
                let head = branch_head(&branch, &upstream, &counts, &log);
                Ok((branch, head))
            });

            let status_result = bounded_git_changes(
                &git,
                &repository,
                &[
                    "--literal-pathspecs",
                    "status",
                    "--porcelain=v1",
                    "-z",
                    "--no-renames",
                    "--untracked-files=all",
                    "--",
                    &scope_text,
                ],
            )?;
            let has_tracked_changes = status_result.0.iter().any(|change| change.status != "??");
            let line_diffs = if has_tracked_changes {
                let base = git_diff_base(&git, &repository)?;
                Command::new(&git)
                    .arg("-C")
                    .arg(path_text(&repository))
                    .args([
                        "--literal-pathspecs",
                        "diff",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--no-renames",
                        "--numstat",
                        "-z",
                        &base,
                        "--",
                        &scope_text,
                    ])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()
                    .and_then(|mut child| {
                        let stdout = child.stdout.take()?;
                        let mut output = Vec::new();
                        if stdout
                            .take(MAX_GIT_DIFF_BYTES + 1)
                            .read_to_end(&mut output)
                            .is_err()
                        {
                            let _ = child.kill();
                            let _ = child.wait();
                            return None;
                        }
                        if output.len() > MAX_GIT_DIFF_BYTES as usize {
                            output.truncate(MAX_GIT_DIFF_BYTES as usize);
                            let _ = child.kill();
                            let _ = child.wait();
                        } else if !child.wait().ok()?.success() {
                            return None;
                        }
                        truncate_to_record(&mut output);
                        Some(output)
                    })
                    .map(|output| git_line_diffs(&output))
                    .unwrap_or_default()
            } else {
                BTreeMap::new()
            };
            let (branch, head) = meta
                .join()
                .map_err(|_| "Git metadata thread panicked".to_string())??;
            Ok::<_, String>((branch, head, status_result, line_diffs))
        })?;
        Ok(Some(git_status_result(
            root,
            branch,
            changes,
            line_diffs,
            changes_truncated,
            scope,
            head,
        )))
    })
    .await
    .map_err(|error| error.to_string())?
}

// A remote is stored the way the repository was cloned, and only its https form opens in a browser.
// Anything else is left alone rather than guessed at, so a link is offered only when it will work.
fn browse_url(remote: &str) -> Option<String> {
    let remote = remote.trim().trim_end_matches('/');
    let remote = remote.strip_suffix(".git").unwrap_or(remote);
    // The scp form names a user, and not everyone's is git.
    if !remote.contains("://") {
        let (authority, repository) = remote.split_once(':')?;
        let host = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        return Some(format!("https://{host}/{repository}"));
    }
    let ssh = remote.strip_prefix("ssh://");
    let rest = ssh.or_else(|| remote.strip_prefix("https://"))?;
    let (authority, repository) = rest.split_once('/')?;
    // Whatever the clone was made with — a token, an account name — is Git's business and has none in a
    // link, still less in a browser's address bar and history. An ssh port reaches nothing a browser
    // can read, where an https one is the site itself.
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if ssh.is_some() && host.contains(':') {
        return None;
    }
    Some(format!("https://{host}/{repository}"))
}

// The repository a folder was cloned from, asked for on its own: naming it costs one git call, where
// the full status reads the whole worktree.
#[tauri::command]
async fn git_remote(roots: State<'_, Roots>, root_id: String) -> Result<Option<String>, String> {
    if let Some(root) = ssh_root(&roots, &root_id)? {
        return tauri::async_runtime::spawn_blocking(move || {
            Ok(ssh_text(
                &root,
                &format!("git -C {} remote get-url origin", posix_quote(&root.path)),
            )
            .ok()
            .and_then(|remote| browse_url(&remote)))
        })
        .await
        .map_err(|error| error.to_string())?;
    }
    let path = root_path(&roots, &root_id)?;
    let git = resolve_executable("git").unwrap_or_else(|| "git".into());
    Ok(origin_url(&git, &path))
}

fn origin_url(git: &Path, path: &Path) -> Option<String> {
    command_output(git, path, &["remote", "get-url", "origin"])
        .ok()
        .and_then(|remote| browse_url(&remote))
}

// The repository that owns a path's worktrees, reached from any of them: a normal repository's
// common git dir is its main checkout's .git, so the checkout is the owner and this — not the
// path's own toplevel — is the identity sessions sharing a repository agree on. A bare
// repository has no checkout, so the common dir itself is the owner and git commands run there.
fn main_checkout(git: &Path, path: &Path) -> Result<PathBuf, String> {
    let common = command_output(git, path, &["rev-parse", "--git-common-dir"])?;
    let common = match Path::new(&common).is_absolute() {
        true => PathBuf::from(common),
        false => path.join(common),
    };
    let common = fs::canonicalize(common).map_err(|error| error.to_string())?;
    if common.file_name() == Some(std::ffi::OsStr::new(".git")) {
        return common
            .parent()
            .map(|parent| parent.to_path_buf())
            .ok_or("The repository’s git folder has no parent".into());
    }
    Ok(common)
}

struct WorktreeCandidate {
    path: PathBuf,
    branch: String,
}

fn next_worktree(git: &Path, repo: &Path, checkout: &Path) -> Result<WorktreeCandidate, String> {
    let parent = checkout
        .parent()
        .ok_or("The repository root has no parent folder")?;
    let name = checkout
        .file_name()
        .ok_or("The repository root names no folder")?
        .to_string_lossy();
    let registered = command_output(git, repo, &["worktree", "list", "--porcelain"])?;
    let branches: HashSet<String> = command_output(
        git,
        repo,
        &[
            "for-each-ref",
            "--format=%(refname:short)",
            "refs/heads/lite/worktree-*",
        ],
    )?
    .lines()
    .map(str::to_owned)
    .collect();
    for index in 1.. {
        let candidate = parent.join(format!("{name}-worktree-{index}"));
        let registration = format!("worktree {}", path_text(&candidate));
        let branch = format!("lite/worktree-{index}");
        if !candidate.exists()
            && !registered.lines().any(|line| line == registration)
            && !branches.contains(&branch)
        {
            return Ok(WorktreeCandidate {
                path: candidate,
                branch,
            });
        }
    }
    unreachable!()
}

fn owned_worktree(git: &Path, repo: &Path, root_id: &str, branch: &str) -> Option<PathBuf> {
    command_output(git, repo, &["worktree", "list", "--porcelain"])
        .ok()?
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .map(PathBuf::from)
        .find(|worktree| {
            command_output(git, worktree, &["symbolic-ref", "--short", "HEAD"])
                .is_ok_and(|current| current == branch)
                && command_output(git, worktree, &["rev-parse", "--absolute-git-dir"])
                    .ok()
                    .and_then(|admin| fs::read_to_string(PathBuf::from(admin).join("lite")).ok())
                    .is_some_and(|owner| owner.trim() == root_id)
        })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Repository {
    branch: String,
    root: String,
    worktree: String,
    // Where the folder was cloned from, as a link, when it is a host a browser can open.
    remote: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DirectoryProbe {
    exists: bool,
    is_directory: bool,
    repository: Option<Repository>,
}

// Whether a folder sits inside a repository, where its main checkout is, and the next sibling path
// available for a Lite worktree. The new-session dialog asks before it has granted anything, so this
// takes the bare path — the same folder the grant would name — and only reads from it.
#[tauri::command]
async fn directory_probe<R: Runtime>(
    app: AppHandle<R>,
    path: String,
) -> Result<DirectoryProbe, String> {
    let path = typed_path(&app, &path)?;
    // Several folders are probed at once when the Local tab opens, each through a few git calls, so they
    // wait off the runtime other commands share.
    tauri::async_runtime::spawn_blocking(move || {
        if !path.is_dir() {
            return Ok(DirectoryProbe {
                exists: path.exists(),
                is_directory: false,
                repository: None,
            });
        }
        // Canonicalized like the grant's path would be, so the root can be compared with session cwds.
        let path = fs::canonicalize(path).map_err(|error| error.to_string())?;
        let git = resolve_executable("git").unwrap_or_else(|| "git".into());
        let Ok(root) = main_checkout(&git, &path) else {
            return Ok(DirectoryProbe {
                exists: true,
                is_directory: true,
                repository: None,
            });
        };
        let checkout = command_output(&git, &path, &["rev-parse", "--show-toplevel"])
            .map(PathBuf::from)
            .unwrap_or_else(|_| root.clone());
        let candidate = next_worktree(&git, &root, &checkout)?;
        Ok(DirectoryProbe {
            exists: true,
            is_directory: true,
            repository: Some(Repository {
                worktree: path_text(&candidate.path),
                branch: candidate.branch,
                root: path_text(&root),
                remote: origin_url(&git, &path),
            }),
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

// A session that shares its project with another gets the next numbered sibling folder. A missing
// worktree this grant already owns is recreated here too, through the same marks and transaction.
#[tauri::command]
async fn create_worktree<R: Runtime>(
    app: AppHandle<R>,
    roots: State<'_, Roots>,
    root_id: String,
    branch: String,
    upstream: bool,
) -> Result<DirectoryGrant, String> {
    grant_known(roots.inner(), &root_id)?;
    // Checking out a worktree writes the whole tree, so it waits off the runtime other commands share.
    tauri::async_runtime::spawn_blocking(move || {
        create_worktree_inner(
            &app,
            app.state::<Roots>().inner(),
            root_id,
            branch,
            upstream,
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

// `upstream` starts the branch from the remote's default branch as last fetched instead of the folder's
// commit, which in a clone Lite or the user keeps may sit on any branch; a clone without one starts from
// its commit.
fn create_worktree_inner<R: Runtime>(
    app: &AppHandle<R>,
    roots: &Roots,
    root_id: String,
    branch: String,
    upstream: bool,
) -> Result<DirectoryGrant, String> {
    let (folder, recovery) = match root_path(roots, &root_id) {
        Ok(folder) => (folder, None),
        Err(error) => {
            let record = worktrees_path(app)?.join(&root_id);
            let recorded = read_worktree_record(&record).ok_or(error)?;
            (PathBuf::from(&recorded.main), Some(recorded))
        }
    };
    let restoring = recovery.is_some();
    let git = resolve_executable("git").unwrap_or_else(|| "git".into());
    // Anchored at the main checkout even when the session's folder is itself a linked worktree.
    let repo = main_checkout(&git, &folder)?;
    let candidate = match recovery.as_ref() {
        Some(recorded) => {
            if !repo_mark_present(&git, &repo, &root_id, &recorded.branch) {
                return Err(
                    "Lite cannot prove this repository is the one it created the worktree in; nothing is restored"
                        .into(),
                );
            }
            let path = PathBuf::from(&recorded.path);
            if !path.is_dir() && worktree_registered(&git, &repo, &path)? {
                return Err(
                    "Git still registers this missing worktree; repair or remove it with Git before restoring the session"
                        .into(),
                );
            }
            WorktreeCandidate {
                path,
                branch: recorded.branch.clone(),
            }
        }
        None => {
            let checkout = command_output(&git, &folder, &["rev-parse", "--show-toplevel"])
                .map(PathBuf::from)
                .unwrap_or_else(|_| repo.clone());
            next_worktree(&git, &repo, &checkout)?
        }
    };
    let branch = match recovery.as_ref() {
        Some(_) => candidate.branch.as_str(),
        None => match branch.trim() {
            "" => candidate.branch.as_str(),
            branch => branch,
        },
    };
    command_output(&git, &repo, &["check-ref-format", "--branch", branch])
        .map_err(|_| format!("“{branch}” is not a valid branch name"))?;
    // A retry resumes the worktree this grant already marked; a new create takes the next free
    // numbered sibling. Nothing else at a candidate path is ever adopted.
    let owned = owned_worktree(&git, &repo, &root_id, branch);
    if restoring && owned.as_ref().is_some_and(|path| path != &candidate.path) {
        return Err(
            "Git registers this worktree at a different path; move it back or remove it with Git before restoring the session"
                .into(),
        );
    }
    let created = owned.is_none();
    let worktree = match owned.as_ref() {
        Some(worktree) => worktree.clone(),
        None => candidate.path,
    };
    // A new branch starts where the selected folder is, not where the main checkout happens to
    // be: a worktree made from a feature worktree keeps the feature's commits. An empty
    // repository has no HEAD; current git starts the unborn branch without a start point, older
    // git needs --orphan for the same start, and the record simply has no ancestor to check later.
    let head = match recovery.as_ref() {
        Some(recorded) => (!recorded.head.is_empty()).then(|| recorded.head.clone()),
        None if upstream => {
            command_output(&git, &folder, &["rev-parse", "refs/remotes/origin/HEAD"])
                .or_else(|_| command_output(&git, &folder, &["rev-parse", "HEAD"]))
                .ok()
        }
        None => command_output(&git, &folder, &["rev-parse", "HEAD"]).ok(),
    };
    let delete_branch = !restoring || !branch_exists(&git, &repo, branch)?;
    let rollback = created.then_some((delete_branch, !restoring));
    let target = path_text(&worktree);
    let mut args = vec!["worktree", "add", "-b", branch, &target];
    if let Some(head) = head.as_deref() {
        args.push(head);
    }
    if owned.is_none() {
        match command_output(&git, &repo, &args) {
            Ok(_) => {}
            // A previous attempt created the branch and lost everything after it — folder,
            // worktree mark, record. The repository's mark vouches for the name, and a branch
            // checked out nowhere is resumed directly instead of failing on it.
            Err(error)
                if branch_exists(&git, &repo, branch)?
                    && repo_mark_present(&git, &repo, &root_id, branch)
                    && !command_output(&git, &repo, &["worktree", "list", "--porcelain"])?
                        .lines()
                        .any(|line| line == format!("branch refs/heads/{branch}")) =>
            {
                if command_output(&git, &repo, &["worktree", "add", &target, branch]).is_err() {
                    return Err(error);
                }
            }
            Err(error) if head.is_none() => {
                if command_output(
                    &git,
                    &repo,
                    &["worktree", "add", "--orphan", "-b", branch, &target],
                )
                .is_err()
                {
                    return Err(error);
                }
            }
            Err(error) => return Err(error),
        }
    }
    // Lite marks the worktrees it makes inside their administrative folder, where git status
    // cannot see it, and the repository itself in its info folder — git's own place for
    // repo-local metadata. Removal asks for these marks: whatever else comes to sit at a
    // recorded path — a main checkout, a planted worktree, a re-clone's — has neither.
    let admin = match command_output(&git, &worktree, &["rev-parse", "--absolute-git-dir"]) {
        Ok(admin) => PathBuf::from(admin),
        Err(error) => {
            return Err(fail_with_rollback(
                error, &git, &repo, &worktree, branch, &root_id, rollback,
            ));
        }
    };
    if let Err(error) = fs::write(admin.join("lite"), &root_id) {
        return Err(fail_with_rollback(
            error.to_string(),
            &git,
            &repo,
            &worktree,
            branch,
            &root_id,
            rollback,
        ));
    }
    let main_git = match command_output(&git, &repo, &["rev-parse", "--absolute-git-dir"]) {
        Ok(main_git) => PathBuf::from(main_git),
        Err(error) => {
            return Err(fail_with_rollback(
                error, &git, &repo, &worktree, branch, &root_id, rollback,
            ));
        }
    };
    if let Err(error) = write_atomic(
        &main_git.join("info").join(format!("lite-{root_id}")),
        branch.as_bytes(),
    ) {
        return Err(fail_with_rollback(
            error, &git, &repo, &worktree, branch, &root_id, rollback,
        ));
    }
    if let Err(error) = record_worktree(
        app,
        &root_id,
        &worktree,
        branch,
        &repo,
        &admin,
        head.as_deref().unwrap_or(""),
    ) {
        return Err(fail_with_rollback(
            error, &git, &repo, &worktree, branch, &root_id, rollback,
        ));
    }
    match grant_directory(app, roots, worktree.clone(), Some(root_id.clone())) {
        Ok(grant) => Ok(grant),
        Err(error) => {
            if !restoring
                && created
                && let Ok(directory) = worktrees_path(app)
            {
                let _ = forget_record(&directory.join(&root_id));
            }
            Err(fail_with_rollback(
                error, &git, &repo, &worktree, branch, &root_id, rollback,
            ))
        }
    }
}

#[tauri::command]
async fn restore_worktree<R: Runtime>(
    app: AppHandle<R>,
    roots: State<'_, Roots>,
    root_id: String,
    owned_only: bool,
) -> Result<Option<DirectoryGrant>, String> {
    uuid::Uuid::parse_str(&root_id).map_err(|_| "Invalid grant ID")?;
    if !roots
        .0
        .lock()
        .map_err(|error| error.to_string())?
        .contains_key(&root_id)
    {
        return Ok(None);
    }
    let current = match root_path(roots.inner(), &root_id) {
        Ok(path) => Some(path),
        Err(error) if error == MISSING_DIRECTORY => None,
        Err(error) => return Err(error),
    };
    let record = worktrees_path(&app)?.join(&root_id);
    let Some(recorded) = read_worktree_record(&record) else {
        return current.map_or_else(|| Err(MISSING_DIRECTORY.into()), |_| Ok(None));
    };
    let path = PathBuf::from(&recorded.path);
    if current
        .as_ref()
        .is_some_and(|current| fs::canonicalize(&path).ok().as_ref() != Some(current))
    {
        return Ok(None);
    }
    // A running shell may have left its healthy owned tree and lost only the folder it cd'd into;
    // live recovery leaves that process alone, while startup returns it to the tree it can launch in.
    if path.is_dir() {
        let git = resolve_executable("git").unwrap_or_else(|| "git".into());
        let main = PathBuf::from(&recorded.main);
        let owner = command_output(&git, &path, &["rev-parse", "--absolute-git-dir"])
            .ok()
            .and_then(|admin| fs::read_to_string(PathBuf::from(admin).join("lite")).ok());
        if !repo_mark_present(&git, &main, &root_id, &recorded.branch)
            || !worktree_registered(&git, &main, &path)?
            || owner.as_deref().map(str::trim) != Some(root_id.as_str())
        {
            return Err(
                "The folder at the recorded path is not the worktree Lite created; nothing is restored"
                    .into(),
            );
        }
        if owned_only {
            return Ok(None);
        }
        return grant_directory(&app, roots.inner(), path, Some(root_id)).map(Some);
    }
    create_worktree_inner(&app, roots.inner(), root_id, String::new(), false).map(Some)
}

// What closing a worktree session needs to know before it asks. recorded is false when Lite has
// no record for the grant — nothing Lite can clean up, the folder is the user's. gone is true
// when the worktree folder is verified deleted, so only metadata is left to prune. force says
// removal will need --force; changes counts the real changes in the way — ignored files and
// submodules only force removal, but are nothing to warn about losing. damaged says the folder's
// git data could not be read: keeping needs no git, but deletion then runs without force so
// git's own checks are the gate. The explicit flags keep user status configuration from hiding
// untracked or ignored files.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WorktreeState {
    recorded: bool,
    gone: bool,
    force: bool,
    changes: usize,
    changes_truncated: bool,
    damaged: bool,
    branch: String,
    // The removal target itself, so the close dialog names the folder deletion would actually
    // take: a shell session's cwd may have moved anywhere since the worktree was made.
    path: String,
}

// The state of the recorded worktree — the removal target — not of wherever the session's grant
// points now. Answers for the close dialog; the removal itself re-validates regardless.
#[tauri::command]
async fn worktree_state<R: Runtime>(
    app: AppHandle<R>,
    roots: State<'_, Roots>,
    root_id: String,
) -> Result<WorktreeState, String> {
    const EMPTY: WorktreeState = WorktreeState {
        recorded: false,
        gone: false,
        force: false,
        changes: 0,
        changes_truncated: false,
        damaged: false,
        branch: String::new(),
        path: String::new(),
    };
    uuid::Uuid::parse_str(&root_id).map_err(|_| "Invalid grant ID")?;
    grant_known(&roots, &root_id)?;
    let record = worktrees_path(&app)?.join(&root_id);
    let Some(recorded) = read_worktree_record(&record) else {
        return Ok(EMPTY);
    };
    // An unborn branch has no immutable ancestor with which Lite can prove ownership, so the
    // dialog names only the folder deletion and the branch is intentionally preserved.
    let branch = if recorded.head.is_empty() {
        String::new()
    } else {
        recorded.branch.clone()
    };
    if !PathBuf::from(&recorded.path).is_dir() {
        return Ok(WorktreeState {
            recorded: true,
            gone: true,
            branch,
            path: recorded.path,
            ..EMPTY
        });
    }
    let path = PathBuf::from(&recorded.path);
    let git = resolve_executable("git").unwrap_or_else(|| "git".into());
    let (entries, changes_truncated) = match bounded_git_changes(
        &git,
        &path,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignored=matching",
        ],
    ) {
        Ok(result) => result,
        // A folder whose git data cannot be read has nothing to report — but keeping it needs
        // no git, so the close dialog still gets the record.
        Err(_) => {
            return Ok(WorktreeState {
                recorded: true,
                damaged: true,
                branch,
                path: recorded.path,
                ..EMPTY
            });
        }
    };
    let changes = entries.iter().filter(|entry| entry.status != "!!").count();
    let ignored = entries.iter().any(|entry| entry.status == "!!");
    let submodules = !command_output(&git, &path, &["submodule", "status"])
        .unwrap_or_default()
        .is_empty();
    Ok(WorktreeState {
        recorded: true,
        gone: false,
        force: changes > 0 || ignored || submodules,
        changes,
        changes_truncated,
        damaged: false,
        branch,
        path: recorded.path,
    })
}

// Whether the branch exists, asked structurally rather than read from an error message: git
// localizes those. Only exit 1 means absent; a repository that cannot answer is reported.
fn branch_exists(git: &Path, main: &Path, branch: &str) -> Result<bool, String> {
    let reference = format!("refs/heads/{branch}");
    let status = Command::new(git)
        .arg("-C")
        .arg(path_text(main))
        .args(["show-ref", "--verify", "--quiet", &reference])
        .status()
        .map_err(|error| error.to_string())?;
    match status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(format!(
            "Could not check whether branch {branch} exists: {status}"
        )),
    }
}

// Deleting Lite's branch: the name alone is not proof, so the tip is validated first — it must
// exist and still descend from the commit Lite started it at (an agent's own commits on top are
// descendants and go with it as intended). A branch started in an empty repository is retained
// because it has no immutable ancestor to prove ownership. The deletion itself is compare-and-delete:
// the branch goes only if it still points at the tip that was just validated, so a repoint or
// recreation in between is never taken with it. An already-gone or foreign branch is skipped, not
// an error; a validation that cannot answer is reported.
fn delete_branch(git: &Path, main: &Path, branch: &str, head: &str) -> Result<(), String> {
    if branch.is_empty() || head.is_empty() {
        return Ok(());
    }
    let reference = format!("refs/heads/{branch}");
    let tip = match command_output(git, main, &["rev-parse", "--verify", &reference]) {
        Ok(tip) => tip,
        Err(_) => return Ok(()),
    };
    if !head.is_empty()
        && command_output(git, main, &["merge-base", "--is-ancestor", head, &tip]).is_err()
    {
        return Ok(());
    }
    // A branch checked out in another worktree — say, Lite's own worktree moved elsewhere by
    // hand — is not deleted: the record keeps a way back, and the close dialog offers keep.
    let worktrees = command_output(git, main, &["worktree", "list", "--porcelain"])?;
    let checked_out = format!("branch refs/heads/{branch}");
    if worktrees.lines().any(|line| line == checked_out) {
        return Err(format!(
            "Branch {branch} is checked out in a worktree; it is left in place"
        ));
    }
    command_output(git, main, &["update-ref", "-d", &reference, &tip]).map(|_| ())
}

// Whether the repository still registers the path as a worktree. A manual folder deletion
// leaves the registration until it is pruned; Lite's own removal takes it.
fn worktree_registered(git: &Path, main: &Path, path: &Path) -> Result<bool, String> {
    let list = command_output(git, main, &["worktree", "list", "--porcelain"])?;
    let target = format!("worktree {}", path_text(path));
    Ok(list.lines().any(|line| line == target))
}

fn forget_record(record: &Path) -> Result<(), String> {
    match fs::remove_file(record) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

// Removing a worktree is the mirror of creating one, guarded by things the caller cannot shape.
// Everything removal touches — folder, branch, main checkout — comes from the record Lite wrote
// at creation, never from arguments: the caller names only the grant, and the path the grant
// holds now (which a shell session's cd may have moved anywhere) is never a target. The folder
// must carry Lite's mark in its administrative git folder, and the repository Lite's mark in its
// info folder, so anything merely sitting at a recorded path is refused no matter which session
// asks. Force is only as broad as the confirmation it came from, and the tree answers here —
// not from renderer state sampled earlier. An already-gone or recreated branch is no failure;
// any other deletion error is reported.
#[tauri::command]
async fn remove_worktree<R: Runtime>(
    app: AppHandle<R>,
    roots: State<'_, Roots>,
    root_id: String,
    force: bool,
    dirty_covered: bool,
) -> Result<(), String> {
    uuid::Uuid::parse_str(&root_id).map_err(|_| "Invalid grant ID")?;
    grant_known(&roots, &root_id)?;
    let record = worktrees_path(&app)?.join(&root_id);
    let recorded = read_worktree_record(&record)
        .ok_or("This session’s worktree is not one Lite created".to_owned())?;
    let path = PathBuf::from(&recorded.path);
    let git = resolve_executable("git").unwrap_or_else(|| "git".into());
    if !path.is_dir() {
        // The folder went away, and the worktree's own mark went with it, so every destructive
        // step below first asks the repository for Lite's other mark: a replacement repository
        // at the same path has none, and nothing is removed without it.
        let main = PathBuf::from(&recorded.main);
        if !repo_mark_present(&git, &main, &root_id, &recorded.branch) {
            return Err(
                "Lite cannot prove this repository is the one it created the worktree in; nothing is removed"
                    .into(),
            );
        }
        if worktree_registered(&git, &main, &path)? {
            // A filesystem move and a manual deletion both leave this registration behind. Lite
            // cannot distinguish them, so pruning could break a moved worktree that still uses
            // the branch. Retain every ownership record until Git no longer registers the path.
            let owner =
                fs::read_to_string(PathBuf::from(&recorded.admin).join("lite")).map_err(|_| {
                    "The recorded worktree is no longer one Lite can prove it created".to_owned()
                })?;
            if owner.trim() != root_id {
                return Err(
                    "The recorded worktree is no longer one Lite can prove it created".into(),
                );
            }
            return Err(
                "Git still registers this missing worktree; repair or remove it with Git before closing the session"
                    .into(),
            );
        } else if !branch_exists(&git, &main, &recorded.branch)? {
            // Neither registration nor branch: only the record — and the mark — are left.
            remove_repo_mark(&git, &main, &root_id);
            return forget_record(&record);
        }
        // Only the branch, the mark, and the record are left either way, and the branch goes
        // first so a failure can retry.
        delete_branch(&git, &main, &recorded.branch, &recorded.head)?;
        remove_repo_mark(&git, &main, &root_id);
        return forget_record(&record);
    }
    let git_dir = PathBuf::from(command_output(
        &git,
        &path,
        &["rev-parse", "--absolute-git-dir"],
    )?);
    // Only the worktree git made for this grant carries its mark. The folder's own git dir is
    // asked rather than the record, so a main checkout or a planted worktree sitting at the
    // recorded path — neither of which has the mark — is refused no matter what the caller says.
    let owner = fs::read_to_string(git_dir.join("lite")).map_err(|_| {
        "The folder at the recorded path is not the worktree Lite created".to_owned()
    })?;
    if owner.trim() != root_id {
        return Err("The folder at the recorded path is not the worktree Lite created".into());
    }
    // Force is only as broad as the confirmation it came from, and the tree answers here — not
    // from renderer state sampled earlier — so changes written after a narrower approval are
    // never taken. A tree that cannot answer is not force-removed at all.
    if force {
        let status = command_output(
            &git,
            &path,
            &[
                "status",
                "--porcelain",
                "--untracked-files=all",
                "--ignored=matching",
            ],
        )?;
        if !dirty_covered && status.lines().any(|line| !line.starts_with("!!")) {
            return Err(
                "The worktree has changes the confirmation did not cover; close the session again to re-confirm"
                    .into(),
            );
        }
    }
    // Cleanup runs against the owner recorded at creation: the main checkout for a normal
    // repository, the bare directory itself for a bare one.
    let main = PathBuf::from(&recorded.main);
    let target = path_text(&path);
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&target);
    command_output(&git, &main, &args)?;
    // The worktree's mark died with it, so before the branch goes the repository proves itself
    // again with its own mark: a replacement at the same path keeps its branch, and the
    // surviving record lets a retry through the gone path finish the work.
    if !repo_mark_present(&git, &main, &root_id, &recorded.branch) {
        return Err(
            "Lite cannot prove this repository is the one it created the worktree in; the branch is left in place"
                .into(),
        );
    }
    delete_branch(&git, &main, &recorded.branch, &recorded.head)?;
    remove_repo_mark(&git, &main, &root_id);
    forget_record(&record)
}

#[tauri::command]
async fn read_usage<R: Runtime>(
    app: AppHandle<R>,
    provider_sessions: State<'_, ProviderSessions>,
    agent: String,
    provider: Option<String>,
    account: Option<String>,
    session_id: String,
    host: Option<String>,
    fresh: Option<bool>,
) -> Result<Option<UsageSnapshot>, String> {
    if host.is_some() {
        return Ok(None);
    }
    let fresh = fresh.unwrap_or(false);
    let provider_session_id = if agent == "codex" || agent == "kimi" {
        provider_sessions.get(&session_id)?
    } else {
        None
    };
    // A Claude a shell runs without Lite's status line reports through its transcript.
    let shell_agent = if agent == "claude" {
        app.state::<Sessions>()
            .0
            .lock()
            .map_err(|error| error.to_string())?
            .get(&session_id)
            .map(|session| Arc::clone(&session.agent_processes))
    } else {
        None
    };
    tauri::async_runtime::spawn_blocking(move || {
        // A Lite-saved API key on the default account replaces subscription sign-in for usage and identity.
        let uses_account = account.is_some() || saved_api_key(&app, &agent, None).is_none();
        match agent.as_str() {
            "claude" | "gemini" => {
                // Asking Claude can take a second, so it comes before this session's snapshot is read:
                // a read that waited then never returns older numbers than one that answered before it.
                if agent == "claude" && uses_account {
                    refresh_claude_usage(&app, account.as_deref(), fresh);
                }
                let directory = usage_directory(&app, &agent, account.as_deref())?;
                let path = directory.join(format!("usage-{session_id}.json"));
                let shell_pids = shell_agent
                    .as_ref()
                    .and_then(|processes| processes.lock().ok().map(|pids| pids.clone()))
                    .unwrap_or_default();
                let mut usage = match fs::read(&path) {
                    Ok(bytes) => {
                        serde_json::from_slice(&bytes).map_err(|error| error.to_string())?
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        claude_shell_context(&app, &shell_pids).unwrap_or_default()
                    }
                    Err(error) => return Err(error.to_string()),
                };
                if !uses_account {
                    // Drop any subscription limits or identity cached before an API key was saved.
                    usage.identity = None;
                    usage.windows.clear();
                    usage.banked_resets = None;
                } else if agent == "claude" {
                    // Account limits are account-wide, while context and cost belong to this session.
                    usage.windows = claude_limits(&app, account.as_deref());
                    if shell_pids.is_empty() && usage.identity.is_none() {
                        usage.identity = claude_identity(&app, account.as_deref(), fresh).flatten();
                    }
                } else if agent == "gemini" {
                    let newer_than = (!fresh && !usage.windows.is_empty())
                        .then(|| fs::metadata(&path).ok()?.modified().ok())
                        .flatten();
                    let windows = antigravity_limits(&app, account.as_deref(), fresh, newer_than);
                    if !windows.is_empty() {
                        usage.windows = windows;
                    }
                }
                Ok(usage.current())
            }
            "codex" => {
                // Custom providers and API-key sessions have local thread context without OpenAI plan limits.
                let openai = codex_provider(provider.as_deref()).is_none() && uses_account;
                if !openai && provider_session_id.is_none() {
                    return Ok(None);
                }
                let usage = codex_usage(
                    &app,
                    provider_session_id.as_deref(),
                    openai,
                    account.as_deref(),
                )?;
                Ok(usage.has_data().then_some(usage))
            }
            "qwen" => Ok(qwen_session_path(&app, &session_id).and_then(|path| qwen_context(&path))),
            "kimi" => {
                let mut usage = provider_session_id
                    .as_deref()
                    .and_then(|id| kimi_context(&app, id))
                    .unwrap_or_default();
                if uses_account && kimi_signed_in(&app) {
                    usage.windows = kimi_limits(&app, fresh);
                }
                Ok(usage.current())
            }
            "shell" => Ok(None),
            _ => Err("Unknown session type".into()),
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Connections {
    established: usize,
    pending: usize,
    total: usize,
}

impl Connections {
    fn add(&mut self, other: &Connections) {
        self.established += other.established;
        self.pending += other.pending;
        self.total += other.total;
    }

    fn record_tcp_state(&mut self, established: bool, pending: bool) {
        self.total += 1;
        if established {
            self.established += 1;
        }
        if pending {
            self.pending += 1;
        }
    }
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Load {
    cpu: f64,
    memory: u64,
    disk_read: f64,
    disk_written: f64,
    received: Option<f64>,
    sent: Option<f64>,
    connections: Option<Connections>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProcessLoad {
    pid: u32,
    command: String,
    #[serde(flatten)]
    load: Load,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionLoad {
    id: String,
    #[serde(flatten)]
    load: Load,
    processes: Vec<ProcessLoad>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Activity {
    host: Load,
    host_name: Option<String>,
    os_version: Option<String>,
    uptime: u64,
    cpu_model: Option<String>,
    cpu_count: usize,
    memory_total: u64,
    disk_total: Option<u64>,
    disk_available: Option<u64>,
    sessions: Vec<SessionLoad>,
}

#[derive(Clone, Copy, Default)]
struct ProcessBaseline {
    cpu_ms: u64,
    disk_read: u64,
    disk_written: u64,
}

#[derive(Default)]
struct NetworkSnapshot {
    host_connections: Connections,
    by_pid_connections: HashMap<u32, Connections>,
    by_socket_bytes: Option<HashMap<String, (u32, u64, u64)>>,
}

impl NetworkSnapshot {
    fn record_connection(&mut self, pid: Option<u32>, established: bool, pending: bool) {
        self.host_connections.record_tcp_state(established, pending);
        if let Some(pid) = pid {
            self.by_pid_connections
                .entry(pid)
                .or_default()
                .record_tcp_state(established, pending);
        }
    }
}

struct Sampler {
    system: System,
    networks: Networks,
    disks: Disks,
    host_name: Option<String>,
    os_version: Option<String>,
    cpu_model: Option<String>,
    previous_at: Instant,
    slow_refresh_at: Instant,
    previous_unix_secs: u64,
    previous_processes: HashMap<(u32, u64), ProcessBaseline>,
    previous_sockets: HashMap<String, (u64, u64)>,
    previous_host_net: (u64, u64),
}

#[derive(Default)]
struct ActivitySampler(Mutex<Option<Sampler>>);

const ACTIVITY_STALE_WINDOW: Duration = Duration::from_secs(10);
const ACTIVITY_PRIMER_WAIT: Duration = Duration::from_millis(500);
const ACTIVITY_SLOW_REFRESH: Duration = Duration::from_secs(30);

fn unix_secs_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn activity_process_refresh() -> ProcessRefreshKind {
    ProcessRefreshKind::nothing()
        .with_cpu()
        .with_memory()
        .with_disk_usage()
        .with_cmd(UpdateKind::OnlyIfNotSet)
        .without_tasks()
}

fn is_physical_interface(name: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        name.starts_with("en")
    }
    #[cfg(target_os = "linux")]
    {
        Path::new("/sys/class/net")
            .join(name)
            .join("device")
            .exists()
    }
    #[cfg(target_os = "windows")]
    {
        let lower = name.to_ascii_lowercase();
        !lower.contains("loopback")
            && !lower.contains("vethernet")
            && !lower.contains("teredo")
            && !lower.contains("isatap")
            && !lower.contains("tailscale")
            && !lower.contains("wireguard")
            && !lower.contains("netbird")
            && !lower.contains("wintun")
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = name;
        true
    }
}

fn host_network_totals(networks: &Networks) -> (u64, u64) {
    let mut physical = (0_u64, 0_u64);
    let mut fallback = (0_u64, 0_u64);
    let mut matched = false;
    for (name, data) in networks.list() {
        let rx = data.total_received();
        let tx = data.total_transmitted();
        if is_physical_interface(name) {
            matched = true;
            physical = (physical.0.saturating_add(rx), physical.1.saturating_add(tx));
        } else {
            let lower = name.to_ascii_lowercase();
            if lower != "lo" && lower != "lo0" && !lower.contains("loopback") {
                fallback = (fallback.0.saturating_add(rx), fallback.1.saturating_add(tx));
            }
        }
    }
    if matched { physical } else { fallback }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_nettop_output(output: &str) -> NetworkSnapshot {
    let mut snapshot = NetworkSnapshot::default();
    let mut by_socket_bytes: HashMap<String, (u32, u64, u64)> = HashMap::new();
    let mut current_pid: Option<u32> = None;

    for raw in output.lines() {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() || line.starts_with(',') {
            continue;
        }
        let trimmed = line.strip_suffix(',').unwrap_or(line);
        let mut parts = trimmed.rsplitn(4, ',');
        let (Some(out_str), Some(in_str), Some(state), Some(name)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if !name.contains("<->") && state.is_empty() {
            current_pid = name
                .rsplit_once('.')
                .and_then(|(_, pid)| pid.parse::<u32>().ok());
            continue;
        }
        if !name.contains("<->") {
            continue;
        }
        let rx = in_str.parse::<u64>().unwrap_or(0);
        let tx = out_str.parse::<u64>().unwrap_or(0);
        if let Some(pid) = current_pid {
            // Per-socket counters avoid nettop's process totals dropping when a connection closes.
            let key = if name.starts_with("tcp") {
                name.to_string()
            } else {
                format!("{pid}:{name}")
            };
            by_socket_bytes.entry(key).or_insert((pid, rx, tx));
        }
        let Some((established, pending)) = (match state {
            "Established" => Some((true, false)),
            "SynSent" | "SynReceived" => Some((false, true)),
            "FinWait1" | "FinWait2" | "CloseWait" | "Closing" | "LastAck" => Some((false, false)),
            _ => None,
        }) else {
            continue;
        };
        snapshot.record_connection(current_pid, established, pending);
    }

    snapshot.by_socket_bytes = Some(by_socket_bytes);
    snapshot
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn is_loopback_endpoint(endpoint: &str) -> bool {
    let host = endpoint
        .rsplit_once(':')
        .map_or(endpoint, |(addr, _)| addr)
        .trim_matches(['[', ']']);
    host == "::1"
        || host.starts_with("127.")
        || host.to_ascii_lowercase().starts_with("::ffff:127.")
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_ss_output(output: &str) -> NetworkSnapshot {
    let mut snapshot = NetworkSnapshot::default();
    let mut by_socket_bytes: HashMap<String, (u32, u64, u64)> = HashMap::new();
    let mut records: Vec<String> = Vec::new();
    for raw in output.lines() {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        if line.starts_with(char::is_whitespace) {
            if let Some(last) = records.last_mut() {
                last.push(' ');
                last.push_str(line.trim());
            }
        } else {
            records.push(line.to_string());
        }
    }

    let parse_kv = |record: &str, key: &str| -> Option<u64> {
        record
            .split_whitespace()
            .find_map(|token| token.strip_prefix(key)?.parse::<u64>().ok())
    };

    for record in records {
        let mut fields = record.split_whitespace();
        let (Some(state), Some(_rq), Some(_sq), Some(local), Some(peer)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
        if is_loopback_endpoint(local) && is_loopback_endpoint(peer) {
            continue;
        }
        let Some((established, pending)) = (match state {
            "ESTAB" => Some((true, false)),
            "SYN-SENT" | "SYN-RECV" => Some((false, true)),
            "FIN-WAIT-1" | "FIN-WAIT-2" | "CLOSE-WAIT" | "CLOSING" | "LAST-ACK" => {
                Some((false, false))
            }
            _ => None,
        }) else {
            continue;
        };
        let pid = record.find("users:(").and_then(|start| {
            let tail = &record[start..];
            let pid_idx = tail.find("pid=")?;
            let digits: String = tail[pid_idx + 4..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            digits.parse::<u32>().ok()
        });
        snapshot.record_connection(pid, established, pending);
        if let Some(pid) = pid {
            let rx = parse_kv(&record, "bytes_received:").unwrap_or(0);
            let tx = parse_kv(&record, "bytes_sent:")
                .or_else(|| parse_kv(&record, "bytes_acked:"))
                .unwrap_or(0);
            by_socket_bytes
                .entry(format!("{local}<->{peer}"))
                .or_insert((pid, rx, tx));
        }
    }

    snapshot.by_socket_bytes = Some(by_socket_bytes);
    snapshot
}

#[cfg(target_os = "macos")]
fn collect_network_snapshot() -> Option<NetworkSnapshot> {
    let output = Command::new("/usr/bin/nettop")
        .args([
            "-x",
            "-n",
            "-L",
            "1",
            "-t",
            "external",
            "-J",
            "state,bytes_in,bytes_out",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(parse_nettop_output(&String::from_utf8_lossy(
        &output.stdout,
    )))
}

#[cfg(target_os = "linux")]
fn collect_network_snapshot() -> Option<NetworkSnapshot> {
    let run = |args: &[&str]| {
        Command::new("ss")
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|out| out.status.success())
    };
    let output = run(&["-H", "-t", "-a", "-n", "-p", "-i", "-O"])
        .or_else(|| run(&["-H", "-t", "-a", "-n", "-p", "-i"]))?;
    Some(parse_ss_output(&String::from_utf8_lossy(&output.stdout)))
}

#[cfg(target_os = "windows")]
fn collect_network_snapshot() -> Option<NetworkSnapshot> {
    use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
    use windows::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP_STATE_CLOSE_WAIT, MIB_TCP_STATE_CLOSING, MIB_TCP_STATE_ESTAB,
        MIB_TCP_STATE_FIN_WAIT1, MIB_TCP_STATE_FIN_WAIT2, MIB_TCP_STATE_LAST_ACK,
        MIB_TCP_STATE_SYN_RCVD, MIB_TCP_STATE_SYN_SENT, MIB_TCP6ROW_OWNER_PID,
        MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
        TCP_TABLE_OWNER_PID_ALL,
    };

    const AF_INET: u32 = 2;
    const AF_INET6: u32 = 23;

    let classify = |state: u32| -> Option<(bool, bool)> {
        if state == MIB_TCP_STATE_ESTAB.0 as u32 {
            Some((true, false))
        } else if state == MIB_TCP_STATE_SYN_SENT.0 as u32
            || state == MIB_TCP_STATE_SYN_RCVD.0 as u32
        {
            Some((false, true))
        } else if state == MIB_TCP_STATE_FIN_WAIT1.0 as u32
            || state == MIB_TCP_STATE_FIN_WAIT2.0 as u32
            || state == MIB_TCP_STATE_CLOSE_WAIT.0 as u32
            || state == MIB_TCP_STATE_CLOSING.0 as u32
            || state == MIB_TCP_STATE_LAST_ACK.0 as u32
        {
            Some((false, false))
        } else {
            None
        }
    };

    let fetch = |family: u32| -> Option<Vec<u64>> {
        let mut size = 0_u32;
        for _ in 0..3 {
            let mut buf = vec![0_u64; (size as usize).div_ceil(8).max(1)];
            let ptr = (size > 0).then(|| buf.as_mut_ptr().cast());
            // SAFETY: `ptr` is either `None` (size query) or points to `buf` with at least `size` bytes.
            let code = unsafe {
                GetExtendedTcpTable(ptr, &mut size, false, family, TCP_TABLE_OWNER_PID_ALL, 0)
            };
            if code == NO_ERROR.0 && size > 0 {
                return Some(buf);
            }
            if code != ERROR_INSUFFICIENT_BUFFER.0 {
                return None;
            }
        }
        None
    };

    fn visit_rows<T, R>(
        buf: &[u64],
        rows_offset: usize,
        num_entries: impl FnOnce(&T) -> u32,
        mut visit: impl FnMut(&R),
    ) {
        let bytes = buf.len() * std::mem::size_of::<u64>();
        if bytes < std::mem::size_of::<T>() {
            return;
        }
        // SAFETY: `buf` is 8-byte aligned and sized for `T`; derive row slice directly from `buf`.
        let count = unsafe { num_entries(&*(buf.as_ptr().cast::<T>())) } as usize;
        let max_count = bytes.saturating_sub(rows_offset) / std::mem::size_of::<R>();
        // SAFETY: `rows_offset` is aligned for `R` and `count.min(max_count)` rows fit in `buf`.
        let rows = unsafe {
            let start = buf.as_ptr().cast::<u8>().add(rows_offset).cast::<R>();
            std::slice::from_raw_parts(start, count.min(max_count))
        };
        for row in rows {
            visit(row);
        }
    }

    let mut snapshot = NetworkSnapshot::default();
    let mut record = |state: u32, pid: u32| {
        if let Some((established, pending)) = classify(state) {
            snapshot.record_connection(Some(pid), established, pending);
        }
    };
    let mut ok = false;

    if let Some(buf) = fetch(AF_INET) {
        ok = true;
        visit_rows::<MIB_TCPTABLE_OWNER_PID, MIB_TCPROW_OWNER_PID>(
            &buf,
            std::mem::offset_of!(MIB_TCPTABLE_OWNER_PID, table),
            |table| table.dwNumEntries,
            |row| {
                if row.dwLocalAddr.to_ne_bytes()[0] == 127
                    && row.dwRemoteAddr.to_ne_bytes()[0] == 127
                {
                    return;
                }
                record(row.dwState, row.dwOwningPid);
            },
        );
    }

    if let Some(buf) = fetch(AF_INET6) {
        ok = true;
        let is_v6_loopback = |addr: [u8; 16]| {
            addr == [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]
                || (addr[..12] == [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff] && addr[12] == 127)
        };
        visit_rows::<MIB_TCP6TABLE_OWNER_PID, MIB_TCP6ROW_OWNER_PID>(
            &buf,
            std::mem::offset_of!(MIB_TCP6TABLE_OWNER_PID, table),
            |table| table.dwNumEntries,
            |row| {
                if is_v6_loopback(row.ucLocalAddr) && is_v6_loopback(row.ucRemoteAddr) {
                    return;
                }
                record(row.dwState, row.dwOwningPid);
            },
        );
    }

    ok.then_some(snapshot)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn collect_network_snapshot() -> Option<NetworkSnapshot> {
    None
}

fn process_command(process: &sysinfo::Process) -> String {
    let mut parts = process
        .cmd()
        .iter()
        .map(|arg| arg.to_string_lossy())
        .filter(|arg| !arg.is_empty());
    let text = match parts.next() {
        Some(first) => {
            let program = Path::new(first.as_ref())
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(first.as_ref());
            let rest: Vec<_> = parts.take(6).collect();
            if rest.is_empty() {
                program.to_string()
            } else {
                format!("{program} {}", rest.join(" "))
            }
        }
        None => process.name().to_string_lossy().into_owned(),
    };
    if text.chars().count() > 120 {
        let truncated: String = text.chars().take(119).collect();
        format!("{truncated}…")
    } else {
        text
    }
}

fn primary_disk_space(disks: &Disks) -> (Option<u64>, Option<u64>) {
    let pick = |target: &Path| {
        disks
            .list()
            .iter()
            .find(|disk| disk.mount_point() == target && disk.total_space() > 0)
    };
    #[cfg(target_os = "macos")]
    let chosen = pick(Path::new("/System/Volumes/Data")).or_else(|| pick(Path::new("/")));
    #[cfg(target_os = "windows")]
    let chosen = {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
        let prefix = drive.to_ascii_lowercase();
        disks
            .list()
            .iter()
            .find(|disk| {
                disk.total_space() > 0
                    && disk
                        .mount_point()
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .starts_with(&prefix)
            })
            .or_else(|| disks.list().iter().find(|disk| disk.total_space() > 0))
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let chosen =
        pick(Path::new("/")).or_else(|| disks.list().iter().find(|disk| disk.total_space() > 0));
    chosen.map_or((None, None), |disk| {
        (Some(disk.total_space()), Some(disk.available_space()))
    })
}

impl Sampler {
    fn baseline(session_roots: &[(String, u32)]) -> Self {
        sysinfo::set_open_files_limit(0);
        let mut system = System::new();
        system.refresh_cpu_all();
        system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
        let networks = Networks::new_with_refreshed_list();
        let disks = Disks::new_with_refreshed_list();
        let net = collect_network_snapshot();
        let host_name = System::host_name()
            .map(|name| {
                name.strip_suffix(".local")
                    .unwrap_or(&name)
                    .trim()
                    .to_string()
            })
            .filter(|name| !name.is_empty());
        let os_version = System::long_os_version()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let cpu_model = system
            .cpus()
            .first()
            .map(|cpu| cpu.brand().trim().to_string())
            .filter(|brand| !brand.is_empty());
        let now = Instant::now();

        let mut sampler = Self {
            previous_processes: HashMap::new(),
            previous_sockets: Self::capture_socket_baselines(net.as_ref()),
            previous_host_net: host_network_totals(&networks),
            system,
            networks,
            disks,
            host_name,
            os_version,
            cpu_model,
            previous_at: now,
            slow_refresh_at: now,
            previous_unix_secs: unix_secs_now(),
        };
        let owned = sampler.refresh_session_processes(session_roots);
        sampler.previous_processes = sampler.capture_process_baselines(&owned);
        sampler
    }

    // Two-pass process refresh: scan only parent/start_time links across all processes, then read
    // CPU, memory, disk I/O, and command lines exclusively for processes owned by running sessions.
    fn refresh_session_processes(
        &mut self,
        session_roots: &[(String, u32)],
    ) -> Vec<(sysinfo::Pid, usize)> {
        if session_roots.is_empty() {
            return Vec::new();
        }
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing(),
        );
        let root_to_session: HashMap<u32, usize> = session_roots
            .iter()
            .enumerate()
            .map(|(index, (_, pid))| (*pid, index))
            .collect();
        let owned: Vec<(sysinfo::Pid, usize)> = self
            .system
            .processes()
            .values()
            .filter_map(|process| {
                let pid = process.pid();
                let mut owner = root_to_session.get(&pid.as_u32()).copied().or_else(|| {
                    ancestor_pids(&self.system, pid)
                        .find_map(|ancestor| root_to_session.get(&ancestor.as_u32()).copied())
                });
                #[cfg(unix)]
                if owner.is_none() {
                    if let Some(sid) = process.session_id() {
                        owner = root_to_session.get(&sid.as_u32()).copied();
                    }
                }
                owner.map(|index| (pid, index))
            })
            .collect();
        if !owned.is_empty() {
            let pids: Vec<sysinfo::Pid> = owned.iter().map(|(pid, _)| *pid).collect();
            self.system.refresh_processes_specifics(
                ProcessesToUpdate::Some(&pids),
                false,
                activity_process_refresh(),
            );
        }
        owned
    }

    fn capture_process_baselines(
        &self,
        owned: &[(sysinfo::Pid, usize)],
    ) -> HashMap<(u32, u64), ProcessBaseline> {
        owned
            .iter()
            .filter_map(|(pid, _)| {
                let process = self.system.process(*pid)?;
                let disk = process.disk_usage();
                Some((
                    (pid.as_u32(), process.start_time()),
                    ProcessBaseline {
                        cpu_ms: process.accumulated_cpu_time(),
                        disk_read: disk.total_read_bytes,
                        disk_written: disk.total_written_bytes,
                    },
                ))
            })
            .collect()
    }

    fn capture_socket_baselines(net: Option<&NetworkSnapshot>) -> HashMap<String, (u64, u64)> {
        net.and_then(|snap| snap.by_socket_bytes.as_ref())
            .map(|socks| {
                socks
                    .iter()
                    .map(|(key, &(_, rx, tx))| (key.clone(), (rx, tx)))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn sample(&mut self, session_roots: Vec<(String, u32)>) -> Activity {
        self.system
            .refresh_cpu_specifics(CpuRefreshKind::nothing().with_cpu_usage());
        self.system
            .refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
        let owned = self.refresh_session_processes(&session_roots);
        let now = Instant::now();
        if now.duration_since(self.slow_refresh_at) >= ACTIVITY_SLOW_REFRESH {
            self.networks.refresh(true);
            self.disks.refresh(false);
            self.slow_refresh_at = now;
        } else {
            self.networks.refresh(false);
        }
        let net = collect_network_snapshot();
        let unix_now = unix_secs_now();
        let elapsed = now
            .duration_since(self.previous_at)
            .as_secs_f64()
            .max(0.001);
        let elapsed_ms = elapsed * 1000.0;
        let cpu_count = self.system.cpus().len().max(1);

        let current_processes = self.capture_process_baselines(&owned);
        let current_sockets = Self::capture_socket_baselines(net.as_ref());
        let current_host_net = host_network_totals(&self.networks);

        // Per-socket byte deltas; newly opened sockets count from zero so short requests are measured.
        let pid_net_rates: Option<HashMap<u32, (f64, f64)>> = net
            .as_ref()
            .and_then(|snap| snap.by_socket_bytes.as_ref())
            .map(|sock_bytes| {
                let mut rates: HashMap<u32, (f64, f64)> = HashMap::new();
                for (sock_key, &(pid, rx, tx)) in sock_bytes {
                    let prev = self
                        .previous_sockets
                        .get(sock_key)
                        .copied()
                        .unwrap_or((0, 0));
                    let entry = rates.entry(pid).or_default();
                    entry.0 += rx.saturating_sub(prev.0) as f64 / elapsed;
                    entry.1 += tx.saturating_sub(prev.1) as f64 / elapsed;
                }
                rates
            });

        let has_per_process_bytes = pid_net_rates.is_some();
        let has_connections = net.is_some();

        let mut sessions: Vec<SessionLoad> = session_roots
            .iter()
            .map(|(id, _)| SessionLoad {
                id: id.clone(),
                load: Load {
                    received: has_per_process_bytes.then_some(0.0),
                    sent: has_per_process_bytes.then_some(0.0),
                    connections: has_connections.then(Connections::default),
                    ..Load::default()
                },
                processes: Vec::new(),
            })
            .collect();

        let mut lite_disk_read = 0.0_f64;
        let mut lite_disk_written = 0.0_f64;

        for &(sys_pid, session_index) in &owned {
            let Some(process) = self.system.process(sys_pid) else {
                continue;
            };
            let pid = sys_pid.as_u32();
            let start_time = process.start_time();
            let key = (pid, start_time);
            let cur = current_processes.get(&key).copied().unwrap_or_default();
            // Processes started since the last sample count from zero so short-lived compile/test runs show up.
            let prev =
                self.previous_processes.get(&key).copied().or_else(|| {
                    (start_time >= self.previous_unix_secs).then(ProcessBaseline::default)
                });
            let (cpu, disk_read, disk_written) = match prev {
                Some(prev) => (
                    (cur.cpu_ms.saturating_sub(prev.cpu_ms) as f64
                        / (elapsed_ms * cpu_count as f64)
                        * 100.0)
                        .clamp(0.0, 100.0),
                    cur.disk_read.saturating_sub(prev.disk_read) as f64 / elapsed,
                    cur.disk_written.saturating_sub(prev.disk_written) as f64 / elapsed,
                ),
                None => (0.0, 0.0, 0.0),
            };
            lite_disk_read += disk_read;
            lite_disk_written += disk_written;

            let (received, sent) = match &pid_net_rates {
                Some(rates) => {
                    let (rx, tx) = rates.get(&pid).copied().unwrap_or((0.0, 0.0));
                    (Some(rx), Some(tx))
                }
                None => (None, None),
            };
            let connections = net.as_ref().map(|snap| {
                snap.by_pid_connections
                    .get(&pid)
                    .cloned()
                    .unwrap_or_default()
            });

            let proc_load = Load {
                cpu,
                memory: process.memory(),
                disk_read,
                disk_written,
                received,
                sent,
                connections: connections.clone(),
            };

            let session = &mut sessions[session_index];
            session.load.cpu = (session.load.cpu + proc_load.cpu).min(100.0);
            session.load.memory = session.load.memory.saturating_add(proc_load.memory);
            session.load.disk_read += proc_load.disk_read;
            session.load.disk_written += proc_load.disk_written;
            if let (Some(total), Some(delta)) = (&mut session.load.received, proc_load.received) {
                *total += delta;
            }
            if let (Some(total), Some(delta)) = (&mut session.load.sent, proc_load.sent) {
                *total += delta;
            }
            if let (Some(total), Some(delta)) = (&mut session.load.connections, &connections) {
                total.add(delta);
            }
            session.processes.push(ProcessLoad {
                pid,
                command: process_command(process),
                load: proc_load,
            });
        }

        let host_rx = current_host_net.0.saturating_sub(self.previous_host_net.0) as f64 / elapsed;
        let host_tx = current_host_net.1.saturating_sub(self.previous_host_net.1) as f64 / elapsed;
        let memory_total = self.system.total_memory();
        let host = Load {
            cpu: (self.system.global_cpu_usage() as f64).clamp(0.0, 100.0),
            memory: self.system.used_memory().min(memory_total),
            disk_read: lite_disk_read,
            disk_written: lite_disk_written,
            received: Some(host_rx),
            sent: Some(host_tx),
            connections: net.map(|snap| snap.host_connections),
        };

        self.previous_at = now;
        self.previous_unix_secs = unix_now;
        self.previous_processes = current_processes;
        self.previous_sockets = current_sockets;
        self.previous_host_net = current_host_net;

        let (disk_total, disk_available) = primary_disk_space(&self.disks);

        Activity {
            host,
            host_name: self.host_name.clone(),
            os_version: self.os_version.clone(),
            uptime: System::uptime(),
            cpu_model: self.cpu_model.clone(),
            cpu_count,
            memory_total,
            disk_total,
            disk_available,
            sessions,
        }
    }
}

#[tauri::command]
async fn read_activity<R: Runtime>(app: AppHandle<R>) -> Result<Activity, String> {
    let mut session_roots: Vec<(String, u32)> = app
        .state::<Sessions>()
        .0
        .lock()
        .map_err(|error| error.to_string())?
        .iter()
        .filter_map(|(id, session)| Some((id.clone(), session.child.process_id()?)))
        .collect();
    session_roots.sort_by(|left, right| left.0.cmp(&right.0));

    tauri::async_runtime::spawn_blocking(move || {
        let sampler_state = app.state::<ActivitySampler>();
        let mut guard = sampler_state.0.lock().map_err(|error| error.to_string())?;
        let needs_baseline = guard
            .as_ref()
            .is_none_or(|sampler| sampler.previous_at.elapsed() > ACTIVITY_STALE_WINDOW);
        if needs_baseline {
            *guard = Some(Sampler::baseline(&session_roots));
            drop(guard);
            thread::sleep(ACTIVITY_PRIMER_WAIT);
            guard = sampler_state.0.lock().map_err(|error| error.to_string())?;
        }
        let sampler = guard.get_or_insert_with(|| Sampler::baseline(&session_roots));
        Ok(sampler.sample(session_roots))
    })
    .await
    .map_err(|error| error.to_string())?
}

fn stop_runtime(app: &AppHandle) {
    let sessions = app
        .state::<Sessions>()
        .0
        .lock()
        .map(|mut sessions| {
            sessions
                .drain()
                .map(|(_, session)| session)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for mut session in sessions {
        let _ = stop_pty(&mut session);
    }
    if let Ok(mut running) = KIMI_SERVERS.lock()
        && let Some(servers) = running.take()
    {
        for child in servers.into_values() {
            stop_group(child);
        }
    }
    stop_codex_server(&app.state::<CodexServer>());
}

// A local build names the commit it came from instead of the release version it would otherwise be
// mistaken for. It follows main directly so fixes can be used before release assets exist.
#[tauri::command]
async fn local_update() -> Result<Option<String>, String> {
    let built = option_env!("LITE_COMMIT").ok_or("This is not a local build")?;
    let repo = option_env!("LITE_REPO").ok_or("This build did not record where it came from")?;
    // The fetch goes to the network, so it runs off the async workers as well as off the UI thread.
    tauri::async_runtime::spawn_blocking(move || {
        let git = resolve_executable("git").unwrap_or_else(|| "git".into());
        command_output(
            &git,
            Path::new(repo),
            &["fetch", "--quiet", "origin", "main"],
        )
        .map_err(|_| "Could not fetch origin/main".to_string())?;
        let head = command_output(
            &git,
            Path::new(repo),
            &["rev-parse", "--short", "origin/main"],
        )
        .map_err(|_| format!("Could not read {repo}"))?;
        Ok((head != built).then_some(head))
    })
    .await
    .map_err(|error| error.to_string())?
}

// When this build was made, which for a release is the day it was published.
#[tauri::command]
fn build_date() -> Option<&'static str> {
    option_env!("LITE_DATE")
}

#[tauri::command]
fn local_commit() -> Option<&'static str> {
    option_env!("LITE_COMMIT")
}

// The tree a local build came from, which is the one place a rebuild of it can be run.
#[tauri::command]
fn local_repo() -> Option<&'static str> {
    option_env!("LITE_REPO")
}

// That same tree, opened for the one thing Lite does with it. It deliberately bypasses the last folder
// preference because rebuilding Lite is not the same as choosing a workspace.
#[tauri::command]
async fn grant_repo(app: AppHandle, roots: State<'_, Roots>) -> Result<DirectoryGrant, String> {
    let repo = option_env!("LITE_REPO").ok_or("This build did not record where it came from")?;
    grant_directory(&app, &roots, PathBuf::from(repo), None)
}

#[tauri::command]
async fn check_update(app: AppHandle) -> Result<Option<ReleaseInfo>, String> {
    app.updater_builder()
        // The latest release still owns useful notes when this version is current. Asking the updater
        // to retain an equal version lets one request answer both the update and release-note questions.
        .version_comparator(|current, release| release.version >= current)
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|error| error.to_string())?
        .check()
        .await
        .map(|update| {
            update.map(|update| ReleaseInfo {
                available: update.version != update.current_version,
                version: update.version,
                notes: update.body.unwrap_or_default(),
            })
        })
        .map_err(|error| error.to_string())
}

// macOS runs a downloaded app that Finder never moved from a read-only copy, which no update can replace.
// Lite copies itself where dragging it would have put it and lifts the download mark, so the copy opens in
// place, as apps that offer to move themselves to Applications do. A Lite already there is opened instead,
// so nothing the user has is replaced; it can update itself.
#[cfg(target_os = "macos")]
fn move_to_applications(bundle: &Path) -> Result<PathBuf, String> {
    let name = bundle.file_name().ok_or("Could not read Lite's location")?;
    let unquarantine = |target: &Path| {
        Command::new("/usr/bin/xattr")
            .args(["-dr", "com.apple.quarantine"])
            .arg(target)
            .status()
            .is_ok_and(|status| status.success())
    };
    let mut folders = vec![PathBuf::from("/Applications")];
    folders.extend(std::env::home_dir().map(|home| home.join("Applications")));
    for folder in folders {
        let target = folder.join(name);
        if target.exists() {
            unquarantine(&target);
            return Ok(target);
        }
        let _ = fs::create_dir_all(&folder);
        if Command::new("/usr/bin/ditto")
            .arg(bundle)
            .arg(&target)
            .status()
            .is_ok_and(|status| status.success())
            && unquarantine(&target)
        {
            return Ok(target);
        }
        let _ = fs::remove_dir_all(&target);
    }
    Err("Drag Lite into your Applications folder, open it from there, and update again".into())
}

#[tauri::command]
async fn install_update(app: AppHandle) -> Result<(), String> {
    // Lite reopens from where it can be updated, and the update is offered there again.
    #[cfg(target_os = "macos")]
    if let Some(bundle) = std::env::current_exe()
        .ok()
        .and_then(|executable| executable.ancestors().nth(3).map(Path::to_path_buf))
        .filter(|bundle| bundle.to_string_lossy().contains("/AppTranslocation/"))
    {
        tauri::async_runtime::spawn_blocking(move || {
            let moved = move_to_applications(&bundle)?;
            if Command::new("/usr/bin/open")
                .arg("-n")
                .arg(&moved)
                .status()
                .is_ok_and(|status| status.success())
            {
                return Ok(());
            }
            Err(format!(
                "Lite is in {}, but could not open it there. Open it from that folder and update again",
                path_text(&moved)
            ))
        })
        .await
        .map_err(|error| error.to_string())??;
        app.exit(0);
        return Ok(());
    }
    let cleanup_app = app.clone();
    let update = app
        .updater_builder()
        .on_before_exit(move || {
            stop_runtime(&cleanup_app);
            cleanup_app.cleanup_before_exit();
        })
        .build()
        .map_err(|error| error.to_string())?
        .check()
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "No update is available".to_string())?;
    // The download reports every chunk it receives, which is thousands of messages for a bar with a
    // hundred steps it can show, so only a percent the dialog has not already been given is worth
    // sending. A server that never said how large the update is says nothing rather than filling a
    // bar against a size nobody knows, and the dialog keeps its spinner for that download.
    let progress_app = app.clone();
    let mut downloaded = 0u64;
    let mut sent = 0;
    update
        .download_and_install(
            move |chunk_length, total| {
                downloaded += chunk_length as u64;
                let Some(total) = total.filter(|total| *total > 0) else {
                    return;
                };
                let percent = (downloaded * 100 / total).min(100);
                if percent == sent {
                    return;
                }
                sent = percent;
                let _ = progress_app.emit("update-progress", percent);
            },
            || {},
        )
        .await
        .map_err(|error| error.to_string())?;
    app.restart()
}

#[tauri::command]
fn startup_ready(app: AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
    }
    if let Some(window) = app.get_webview_window("splash") {
        let _ = window.close();
        // Tauri restarts bundles with `open -g`. Launch Services can activate that background
        // launch once the workspace is ready. Opening a bare executable starts another Lite in Terminal.
        #[cfg(target_os = "macos")]
        if macos_app_bundle() {
            use objc2_app_kit::{NSRunningApplication, NSWorkspace};
            let running = NSRunningApplication::currentApplication();
            if !running.isActive()
                && let Some(url) = running.bundleURL()
            {
                NSWorkspace::sharedWorkspace().openURL(&url);
            }
        }
    }
}

// Clipboard writes stay synchronous because AppKit pasteboard access belongs on the main thread.
#[cfg(target_os = "macos")]
#[tauri::command]
fn write_clipboard(text: String, html: Option<String>) -> Result<(), String> {
    let pasteboard = NSPasteboard::generalPasteboard();
    // SAFETY: AppKit owns these immutable process-lifetime constants.
    let (text_type, html_type) = unsafe { (NSPasteboardTypeString, NSPasteboardTypeHTML) };
    pasteboard.clearContents();
    (pasteboard.setString_forType(&NSString::from_str(&text), text_type)
        && html
            .is_none_or(|html| pasteboard.setString_forType(&NSString::from_str(&html), html_type)))
    .then_some(())
    .ok_or("Could not write to the clipboard".into())
}

// Native editing preserves selection, Undo, and xterm's bracketed-paste handling.
#[tauri::command]
async fn paste_clipboard(window: tauri::WebviewWindow) -> Result<bool, String> {
    let (sender, mut receiver) = tauri::async_runtime::channel(1);
    window
        .with_webview(move |webview| {
            #[cfg(target_os = "macos")]
            let result = {
                // SAFETY: Tauri supplies a live WKWebView on the main thread.
                unsafe {
                    let view = webview.inner().cast::<objc2::runtime::AnyObject>();
                    let _: () = objc2::msg_send![view, paste: std::ptr::null::<objc2::runtime::AnyObject>()];
                }
                Ok(false)
            };
            #[cfg(target_os = "linux")]
            let result = {
                use gtk::prelude::WidgetExt;
                use webkit2gtk::WebViewExt;
                let view = webview.inner();
                let clipboard = view.clipboard(&gtk::gdk::SELECTION_CLIPBOARD);
                // WebKitGTK can omit image data from paste events (WebKit bug 325114).
                // Ask GTK for the formats only; the CLI reads the image itself.
                let image = !clipboard.wait_is_text_available() && clipboard.wait_is_image_available();
                if !image {
                    view.execute_editing_command("Paste");
                }
                Ok(image)
            };
            #[cfg(target_os = "windows")]
            // SAFETY: Tauri supplies the live WebView2 controller on its owning thread.
            let result = unsafe {
                webview.controller().CoreWebView2().and_then(|view| {
                    view.CallDevToolsProtocolMethod(
                        windows::core::w!("Input.dispatchKeyEvent"),
                        windows::core::w!(r#"{"type":"keyDown","commands":["Paste"]}"#),
                        None,
                    )
                })
            }
            .map(|_| false)
            .map_err(|error| error.to_string());
            let _ = sender.try_send(result);
        })
        .map_err(|error| error.to_string())?;
    receiver
        .recv()
        .await
        .ok_or("The webview closed before pasting")?
}

// Tauri fills the About panel from the bundle config, which reaches it with only a name and version,
// so the panel read as bare. macOS only: it is the one platform Tauri gives an application menu, and
// setting one on Windows or Linux would put a native menu bar on a window that draws its own chrome.
// Those platforms carry the same details in the installer metadata from tauri.conf.json instead.
//
// Only the fields NSAboutPanel actually renders are set. It ignores authors, comments, license and
// website, so setting those here would look thorough and show nothing.
#[cfg(target_os = "macos")]
fn describe_app(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    use tauri::menu::{AboutMetadata, Menu, MenuItem, MenuItemKind, PredefinedMenuItem};

    let about = AboutMetadata {
        name: Some("Lite".into()),
        version: Some(app.package_info().version.to_string()),
        copyright: Some("© 2026 Ultralytics Inc.".into()),
        // Credits are a plain NSAttributedString in a short scroll view: no link attributes, so a URL
        // is dead text, and more than a line or two becomes a wall behind a scrollbar. The panel
        // already states the name, version and copyright, so this only says what Lite is. The
        // clickable way to the repository is the logomark in the top bar.
        credits: Some("A fast, local workspace for AI coding agents.".into()),
        ..Default::default()
    };

    let menu = Menu::default(app)?;
    // About is the first item of the application submenu, which is the first submenu on macOS.
    if let Some(MenuItemKind::Submenu(app_menu)) = menu.items()?.first() {
        app_menu.remove_at(0)?;
        app_menu.insert(&PredefinedMenuItem::about(app, None, Some(about))?, 0)?;
        // The stock Quit is last. It terminates the app without a close request, skipping the
        // running-session and unsaved-file checks, so Quit closes the windows as the close button
        // does. All of them: closing only the workspace during startup would leave the splash open.
        app_menu.remove_at(app_menu.items()?.len() - 1)?;
        app_menu.append(&MenuItem::with_id(
            app,
            "quit",
            "Quit Lite",
            true,
            Some("Cmd+Q"),
        )?)?;
    }
    app.on_menu_event(|app, event| {
        if event.id() == "quit" {
            for window in app.webview_windows().into_values() {
                let _ = window.close();
            }
        }
    });
    app.set_menu(menu)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(Sessions::default())
        .manage(ActivitySampler::default())
        .manage(WakeLock::default())
        .manage(PendingNotification::default())
        .manage(Installer::default())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            app.manage(load_roots(app.handle()));
            app.manage(load_provider_sessions(app.handle()));
            app.manage(load_codex_server(app.handle())?);
            app.manage(load_file_browser_settings(app.handle()));
            #[cfg(target_os = "macos")]
            {
                describe_app(app.handle())?;
                install_notification_delegate(app.handle());
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            #[cfg(target_os = "macos")]
            write_clipboard,
            paste_clipboard,
            set_attention_badge,
            quote_dropped_paths,
            check_session_flags,
            choose_directory,
            follow_directory,
            github_items,
            session_github_output,
            use_directory,
            use_ssh_directory,
            default_directory,
            revoke_directory,
            spawn_session,
            codex_pickers,
            record_codex_session,
            record_antigravity_session,
            fork_source,
            carry_conversation,
            write_session,
            watch_shell_agent,
            agent_shells,
            resize_session,
            acknowledge_output,
            stop_session,
            set_keep_awake,
            delete_session_data,
            list_directory,
            read_text_file,
            read_image_file,
            write_text_file,
            delete_entry,
            monospace_fonts,
            hide_hidden_files,
            set_hide_hidden_files,
            git_status,
            git_diff,
            git_remote,
            directory_probe,
            create_worktree,
            github_repositories,
            prepare_repository,
            refresh_repository,
            repositories_directory,
            choose_repositories_directory,
            restore_worktree,
            worktree_state,
            remove_worktree,
            forget_worktree,
            read_usage,
            read_activity,
            agent_availability,
            agent_update_available,
            cancel_install,
            install_agent,
            prepare_github,
            open_setup_docs,
            open_url,
            open_directory,
            provider_auth,
            save_api_key,
            delete_api_key,
            notifications_supported,
            notification_session,
            request_notification_permission,
            send_notification,
            check_update,
            install_update,
            local_commit,
            grant_repo,
            local_repo,
            build_date,
            local_update,
            startup_ready
        ])
        .build(tauri::generate_context!())
        .expect("error while building Lite")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                stop_runtime(app);
            }
        });
}

#[cfg(test)]
mod tests;
