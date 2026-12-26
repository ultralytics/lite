// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

use super::*;
use std::ffi::OsStr;
use std::sync::atomic::AtomicUsize;
#[cfg(not(windows))]
use tauri::{Listener, async_runtime::block_on, ipc::IpcResponse};

#[test]
fn antigravity_restores_the_recorded_conversation() {
    let mut launch = SessionCommand {
        agent: "gemini",
        provider: None,
        account: None,
        model: None,
        reasoning_effort: None,
        flags: &[],
        resume: false,
        session_id: "lite-session",
        provider_session_id: None,
        fork: None,
        pick: false,
    };
    assert!(session_arguments(&launch).unwrap().is_empty());
    launch.resume = true;
    launch.provider_session_id = Some("12345678-abcd-ef01-2345-6789abcdef01");
    assert_eq!(
        session_arguments(&launch).unwrap(),
        ["--conversation", "12345678-abcd-ef01-2345-6789abcdef01"]
    );
    let settings: serde_json::Value =
        serde_json::from_str(&antigravity_settings(Some("title command"), true)).unwrap();
    assert_eq!(settings["modelProvider"], "gemini");
    assert_eq!(settings["title"]["command"], "title command");
    let account: serde_json::Value =
        serde_json::from_str(&antigravity_settings(Some("title command"), false)).unwrap();
    assert!(account.get("modelProvider").is_none());
    let acp: serde_json::Value = serde_json::from_str(&antigravity_settings(None, true)).unwrap();
    assert_eq!(acp["modelProvider"], "gemini");
    assert!(acp.get("title").is_none());
}

#[test]
fn claude_flags_preserve_lites_session_and_workspace() {
    let accepted = [
        "--bg",
        "--background",
        "--worktree",
        "-wother",
        "--bare",
        "--no-session-persistence",
        "--environment cloud",
    ]
    .into_iter()
    .filter(|flags| check_session_flags("claude".into(), (*flags).into()).is_ok())
    .collect::<Vec<_>>();
    assert!(
        accepted.is_empty(),
        "accepted {accepted:?}; Claude bypasses Lite's session or workspace"
    );
}

#[test]
fn codex_refuses_a_tui_table_that_drops_the_title() {
    let accepted = [
        "-c 'tui={notification_condition=\"always\"}'",
        "--config='tui={notification_condition=\"always\"}'",
        "-c'tui={notification_condition=\"always\"}'",
        "-c='tui={notification_condition=\"always\"}'",
    ]
    .into_iter()
    .filter(|flags| check_session_flags("codex".into(), (*flags).into()).is_ok())
    .collect::<Vec<_>>();
    assert!(accepted.is_empty(), "accepted {accepted:?}");
    // Only a config key can move the title; other values may name `tui` or `terminal_title`.
    let refused = [
        "--add-dir tui=workspace",
        "--add-dir /tmp/terminal_title",
        "-c 'model=\"terminal_title\"'",
    ]
    .into_iter()
    .filter(|flags| check_session_flags("codex".into(), (*flags).into()).is_err())
    .collect::<Vec<_>>();
    assert!(refused.is_empty(), "refused {refused:?}");
}

#[test]
fn codex_flags_preserve_lites_server_and_workspace() {
    let accepted = [
        "--remote ws://127.0.0.1:4500",
        "--remote=ws://127.0.0.1:4500",
        "--cd /tmp",
        "--cd=/tmp",
        "-C/tmp",
        "-C /tmp",
        "--worktree",
    ]
    .into_iter()
    .filter(|flags| check_session_flags("codex".into(), (*flags).into()).is_ok())
    .collect::<Vec<_>>();
    assert!(accepted.is_empty(), "accepted {accepted:?}");
    assert!(check_session_flags("codex".into(), "--remote-auth-token-env TOKEN".into()).is_ok());
    assert!(check_session_flags("gemini".into(), "--settings {}".into()).is_err());
    assert!(check_session_flags("gemini".into(), "--gemini_dir /tmp/g".into()).is_err());
    assert!(check_session_flags("gemini".into(), "--mode auto --effort high".into()).is_ok());
}

#[test]
fn github_names_stay_one_folder_deep() {
    assert_eq!(github_name("ultralytics"), Ok("ultralytics"));
    assert_eq!(github_name("lite.js-2_x"), Ok("lite.js-2_x"));
    for name in ["", ".", "..", "a/b", "a\\b", "~", "name with space"] {
        assert!(github_name(name).is_err(), "{name:?} passed");
    }
}

// An account name lands in paths and in the shell scripts SSH runs, so nothing else may get through.
#[test]
fn account_names_stay_one_plain_folder() {
    for agent in ["claude", "codex", "gemini"] {
        assert_eq!(
            account_folder(agent, "work-2_x"),
            Ok(format!(".{agent}-work-2_x"))
        );
    }
    for name in ["", "-x", "Work", "a/b", "..", "$(id)", "a b", "a\"b"] {
        assert!(account_folder("codex", name).is_err(), "{name:?} passed");
    }
}

#[test]
fn session_locale_is_utf8_only_on_macos() {
    let mut command = CommandBuilder::new("test");
    command.env_clear();

    configure_session_command(&mut command, Some(Path::new(".")), None);

    assert_eq!(
        command.get_env("LC_CTYPE"),
        cfg!(target_os = "macos").then_some(OsStr::new("UTF-8"))
    );
}

#[test]
fn dropped_paths_skip_control_characters() {
    let safe = quote_dropped_paths(vec!["/tmp/a b.png".into()]);

    assert!(safe.ends_with(' '));
    assert_eq!(
        quote_dropped_paths(vec![
            "/tmp/a\nb.png".into(),
            "/tmp/a b.png".into(),
            "/tmp/x\x1b[201~y.png".into(),
        ]),
        safe
    );
    assert_eq!(quote_dropped_paths(vec!["/tmp/\x1b[201~.png".into()]), "");
}

#[test]
fn ssh_root_keeps_filesystem_root() {
    let root = SshRoot {
        host: "server".into(),
        path: "/".into(),
    };

    assert_eq!(remote_path(&root, "/").unwrap(), "/");
    assert_eq!(remote_path(&root, "/project").unwrap(), "/project");
}

#[cfg(unix)]
#[test]
fn scoped_entry_keeps_a_symlink_as_the_deletion_target() {
    use std::os::unix::fs::symlink;

    let base = std::env::temp_dir().join(format!("lite-scoped-entry-{}", uuid::Uuid::new_v4()));
    let root = base.join("root");
    let outside = base.join("outside.txt");
    fs::create_dir_all(&root).unwrap();
    fs::write(&outside, "keep").unwrap();
    let link = root.join("link.txt");
    symlink(&outside, &link).unwrap();

    let root = fs::canonicalize(root).unwrap();
    let entry = scoped_entry(&root, link.to_str().unwrap()).unwrap();
    fs::remove_dir_all(base).unwrap();
    assert_eq!(entry, root.join("link.txt"));
}

#[test]
fn unborn_diff_includes_staged_and_worktree_content() {
    let root = std::env::temp_dir().join(format!("lite-git-diff-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let git = Path::new("git");
    command_output(git, &root, &["init"]).unwrap();
    fs::write(root.join("file.txt"), "staged").unwrap();
    command_output(git, &root, &["add", "file.txt"]).unwrap();
    fs::write(root.join("file.txt"), "stagedworking").unwrap();

    let base = git_diff_base(git, &root).unwrap();
    let diff = bounded_git_output(
        git,
        &root,
        &[
            "--literal-pathspecs",
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--no-color",
            &base,
            "--",
            "file.txt",
        ],
        &[0],
    )
    .unwrap();
    fs::remove_dir_all(root).unwrap();

    assert!(diff.contains("+stagedworking"));
}

#[cfg(target_os = "linux")]
#[test]
fn git_changes_reject_non_utf8_paths() {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};

    let root = std::env::temp_dir().join(format!("lite-git-status-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join(OsString::from_vec(vec![b'f', 0xff])), "change").unwrap();
    assert!(
        Command::new("git")
            .arg("init")
            .arg(&root)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    );

    let error = bounded_git_changes(
        Path::new("git"),
        &root,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    )
    .err()
    .unwrap();
    fs::remove_dir_all(root).unwrap();

    assert_eq!(error, "Git status contains a non-UTF-8 path");
}

fn counting_channel() -> (Channel<InvokeResponseBody>, Arc<AtomicUsize>) {
    let received = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&received);
    let channel = Channel::new(move |body| {
        if let InvokeResponseBody::Raw(bytes) = body {
            count.fetch_add(bytes.len(), Ordering::Relaxed);
        }
        Ok(())
    });
    (channel, received)
}

type Flood = (
    Arc<Mutex<Channel<InvokeResponseBody>>>,
    Arc<Backlog>,
    Arc<AtomicBool>,
    thread::JoinHandle<()>,
);

// Floods a reader with far more output than the page could ever owe.
fn flood(channel: Channel<InvokeResponseBody>) -> Flood {
    let output = Arc::new(Mutex::new(channel));
    let backlog = Arc::new(Backlog::default());
    let alive = Arc::new(AtomicBool::new(true));
    let reader = thread::spawn({
        let output = Arc::clone(&output);
        let backlog = Arc::clone(&backlog);
        let alive = Arc::clone(&alive);
        move || {
            forward_output(
                std::io::repeat(b'x').take(64 << 20),
                &backlog,
                &alive,
                |bytes| {
                    let channel = output.lock().unwrap().clone();
                    let _ = channel.send(InvokeResponseBody::Raw(bytes.to_vec()));
                },
            )
        }
    });
    (output, backlog, alive, reader)
}

// Nothing acknowledges in these tests, so once a page has been sent more than the limit the
// reader cannot send it another byte: it has paused.
fn wait_past(received: &AtomicUsize, bytes: usize) -> usize {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let sent = received.load(Ordering::Relaxed);
        if sent > bytes {
            return sent;
        }
        assert!(Instant::now() < deadline, "only {sent} bytes arrived");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn output_waits_for_the_page_to_draw_what_it_was_sent() {
    let (channel, received) = counting_channel();
    let (_output, backlog, alive, reader) = flood(channel);
    let first = wait_past(&received, MAX_BACKLOG);
    assert!(
        first <= MAX_BACKLOG + 8192,
        "sent {first} bytes nobody drew"
    );

    backlog.acknowledge(first);
    wait_past(&received, first);

    alive.store(false, Ordering::Relaxed);
    backlog.wake();
    reader.join().unwrap();
}

#[test]
fn reattaching_mid_flood_moves_output_to_the_new_page() {
    let (old, old_received) = counting_channel();
    let (output, backlog, alive, reader) = flood(old);
    let stalled = wait_past(&old_received, MAX_BACKLOG);

    // The old page never acknowledges what it left undrawn, so only reattaching can resume.
    let (new, new_received) = counting_channel();
    reattach_output(&output, &backlog, new).unwrap();
    let resumed = wait_past(&new_received, MAX_BACKLOG);
    assert!(
        resumed <= MAX_BACKLOG + 8192,
        "sent {resumed} bytes to the new page"
    );
    assert_eq!(old_received.load(Ordering::Relaxed), stalled);

    alive.store(false, Ordering::Relaxed);
    backlog.wake();
    reader.join().unwrap();
}

// A mock app holding a real folder under the grant id "root", with the app's data in a sibling folder
// rather than the real app data folder. Worktrees land beside `root`, inside `base`.
// Not on Windows: a test binary built with Tauri's mock runtime exits there with STATUS_ENTRYPOINT_NOT_FOUND.
#[cfg(not(windows))]
struct Workspace {
    app: tauri::App<tauri::test::MockRuntime>,
    base: PathBuf,
    root: PathBuf,
}

// Stands in for the CLI it is named after: it answers what Lite asks a CLI, and a session prints its
// arguments, homes and keys, then waits for a line so the PTY delivers all of it.
#[cfg(not(windows))]
const FAKE_CLI: &str = r#"#!/bin/sh
case "${0##*/} $*" in
"claude auth status --json") echo '{"loggedIn":true,"email":"lite@example.com"}' ;;
"agy login --status") echo 'Signed in as agy@example.com (Google OAuth).' ;;
"agy --gemini_dir "*" login --status") echo 'Signed in as work@example.com (Google Workspace).' ;;
"agy usage --json"|"agy --gemini_dir "*" usage --json") echo '{"command":{"name":"usage","data":{"groups":[{"buckets":[{"id":"gemini-weekly","remaining_fraction":0.7,"reset_time":"2099-01-01T00:00:00Z"},{"id":"gemini-5h","remaining_fraction":0.9}]}]}}}' ;;
"claude -p --verbose --input-format stream-json"*)
    while IFS= read -r line; do
        case "$line" in
        *'"lite-init"'*) echo '{"type":"control_response","response":{"request_id":"lite-init","subtype":"success","response":{"current_permission_mode":"auto","models":[{"value":"default","resolvedModel":"claude-opus-5-6","displayName":"Default (recommended)","supportedEffortLevels":["low","high"]},{"value":"opus","resolvedModel":"claude-opus-5-6","displayName":"Opus 5.6","supportedEffortLevels":["low","high"]},{"value":"fable","resolvedModel":"claude-fable-5-2","displayName":"Fable 5.2","supportedEffortLevels":["low","high","max"]}]}}}' ;;
        *'"type":"user"'*)
            echo '{"type":"system","subtype":"init","session_id":"cl-1","model":"claude-opus-5-6","permissionMode":"auto"}'
            echo '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"hi"}}}'
            echo '{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}' ;;
        *'"control_response"'*|*'"interrupt"'*) echo '{"type":"result","session_id":"cl-1","is_error":false}' ;;
        esac
    done ;;
"codex app-server --listen stdio://"*)
    while IFS= read -r line; do
        case "$line" in
        *'"method":"initialize"'*) echo '{"id":1,"result":{}}' ;;
        *'"method":"model/list"'*) echo '{"id":2,"result":{"data":[{"id":"gpt-6","displayName":"GPT-6","hidden":false,"supportedReasoningEfforts":[{"reasoningEffort":"low"}],"defaultReasoningEffort":"low"},{"id":"secret","displayName":"Secret","hidden":true}]}}' ;;
        *'"method":"thread/start"'*) echo '{"id":3,"result":{"thread":{"id":"th-1"},"model":"gpt-6","approvalPolicy":"on-request","sandbox":{"type":"workspaceWrite"}}}' ;;
        *'"method":"turn/start"'*)
            echo '{"method":"turn/started","params":{"turn":{"id":"tu-1"}}}'
            echo '{"method":"item/agentMessage/delta","params":{"delta":"ok"}}'
            echo '{"method":"turn/completed","params":{"turn":{"status":"completed"}}}' ;;
        esac
    done ;;
"agy acp --stdio"*)
    while IFS= read -r line; do
        case "$line" in
        *'"method":"initialize"'*) echo '{"id":1,"result":{"protocolVersion":1}}' ;;
        *'"method":"session/new"'*) echo '{"id":2,"result":{"sessionId":"acp-1","models":{"currentModelId":"gemini-4-neon-high","availableModels":[{"modelId":"gemini-4-neon-high","name":"Gemini Neon (High)"}]},"modes":{"currentModeId":"default","availableModes":[{"id":"default","name":"Default"},{"id":"plan","name":"Plan"}]},"configOptions":[{"id":"model","currentValue":"gemini-4-neon","options":[{"value":"gemini-4-neon","name":"Gemini Neon"},{"value":"gemini-4-carbon","name":"Gemini Carbon"}]},{"id":"thought_level","currentValue":"high","options":[{"value":"low","name":"Low"},{"value":"high","name":"High"}]},{"id":"mode","currentValue":"default","options":[{"value":"default","name":"Default"},{"value":"plan","name":"Plan"}]}]}}' ;;
        *'"method":"session/set_config_option"'*) printf '%s\n' "$line" >> "$HOME/acp-calls" ;;
        *'"method":"session/prompt"'*)
            echo '{"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"yo"}}}}'
            id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
            echo "{\"id\":$id,\"result\":{\"stopReason\":\"end_turn\"}}" ;;
        esac
    done ;;
"codex app-server --listen unix://"*)
    ln -s "$HOME/.codex/app-server-control/app-server-control.sock" "${3#unix://}" && exec sleep 60 ;;
"codex debug models --bundled") echo '{"models":[{"slug":"gpt-5.5","display_name":"GPT-5.5"}]}' ;;
"gh api graphql "*issueOrPullRequest*)
    echo '{"data":{"q0":{"issueOrPullRequest":{"__typename":"PullRequest","state":"MERGED","headRefName":"fix","isCrossRepository":false,"commits":{"nodes":[{"commit":{"statusCheckRollup":{"contexts":{"checkRunCountsByState":[{"state":"SUCCESS","count":5},{"state":"SKIPPED","count":1}],"statusContextCountsByState":[{"state":"FAILURE","count":2}]}}}}]}}}},"errors":[{"type":"NOT_FOUND","path":["q1"]}]}' ;;
"gh api graphql "*) echo '{"data":{"viewer":{"repositories":{"nodes":[{"name":"lite","owner":{"login":"ultralytics"}}]}}}}' ;;
"gh repo clone "*) git init -q "$4" && git -C "$4" remote add origin "https://github.com/$3" ;;
*) echo "${0##*/} $*" >> "$HOME/calls"; printf '%s' "${0##*/}"; printf ' [%s]' "$@"; echo; env | grep -E '^[A-Z_]+_(HOME|DIR|KEY|STORAGE)='; echo ran; read -r _ || true ;;
esac
"#;

#[cfg(not(windows))]
const CODEX_THREAD: &str = "5f0c6d2e-0000-4000-8000-000000000001";

// Every test runs Lite in one stand-in home, so no developer's sign-ins, settings or CLIs reach a test and
// nothing a test writes lands in a real home. Its shell profiles put the stand-in CLIs first on the login
// shell's PATH, where Lite looks, and a stand-in Codex app server listens where Lite expects the shared
// one. A Unix socket's path is short, so the home is in /tmp, and each run removes those it outlived.
#[cfg(not(windows))]
struct Home {
    path: PathBuf,
    // The account's own home, where CI set up the key of the real SSH test.
    #[cfg(target_os = "linux")]
    real: PathBuf,
}

#[cfg(not(windows))]
fn home() -> &'static Home {
    use std::os::unix::fs::{PermissionsExt, symlink};
    static HOME: std::sync::OnceLock<Home> = std::sync::OnceLock::new();
    HOME.get_or_init(|| {
        let tmp = fs::canonicalize("/tmp").unwrap();
        for entry in fs::read_dir(&tmp).unwrap().flatten() {
            let name = entry.file_name().into_string().unwrap_or_default();
            let Some(pid) = name.strip_prefix("lite-home-") else {
                continue;
            };
            let alive = Command::new("kill")
                .args(["-0", pid])
                .stderr(Stdio::null())
                .status();
            if !alive.unwrap().success() {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        let path = tmp.join(format!("lite-home-{}", std::process::id()));
        let bin = path.join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("cli"), FAKE_CLI).unwrap();
        fs::set_permissions(bin.join("cli"), fs::Permissions::from_mode(0o755)).unwrap();
        for name in ["claude", "codex", "agy", "kimi", "qwen", "gh", "npm"] {
            symlink("cli", bin.join(name)).unwrap();
        }
        let profile = format!("export PATH={}:\"$PATH\"\n", posix_quote(&path_text(&bin)));
        fs::write(path.join(".profile"), profile).unwrap();
        #[cfg(target_os = "linux")]
        let real = std::env::home_dir().unwrap();
        // SAFETY: every test that reaches the environment other than through std builds a Workspace, which
        // waits here first; std's own reads, process spawns included, are serialized with these writes.
        unsafe {
            // A POSIX login shell reads the profile above, where another shell may read some other file
            std::env::set_var("HOME", &path);
            std::env::set_var("SHELL", "/bin/sh");
            for variable in [
                "ZDOTDIR",
                "CLAUDE_CONFIG_DIR",
                "CODEX_HOME",
                "KIMI_CODE_HOME",
                "QWEN_HOME",
            ] {
                std::env::remove_var(variable);
            }
        }
        refresh_user_path();
        // A real CLI must never run, least of all its installer
        assert!(resolve_executable("npm").is_some_and(|npm| npm.starts_with(&bin)));
        serve_codex(&path);
        Home {
            path,
            #[cfg(target_os = "linux")]
            real,
        }
    })
}

// The Codex app server answers a ChatGPT sign-in with its week, and one saved thread.
#[cfg(not(windows))]
fn serve_codex(home: &Path) {
    use serde_json::json;
    let socket = home.join(".codex/app-server-control/app-server-control.sock");
    fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
    let thread = path_text(&home.join("thread.jsonl"));
    let answer = move |method: Option<&str>| match method {
        Some("account/read") => {
            json!({ "account": { "type": "chatgpt", "email": "lite@example.com" } })
        }
        Some("account/rateLimits/read") => {
            json!({ "rateLimits": { "primary": { "usedPercent": 40.0, "windowDurationMins": 10080 } } })
        }
        Some("thread/read") => {
            json!({ "thread": { "model": "gpt-5.5", "source": "cli", "path": thread } })
        }
        _ => json!({}),
    };
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let answer = answer.clone();
            thread::spawn(move || {
                let Ok(mut socket) = tungstenite::accept(stream) else {
                    return;
                };
                while let Ok(message) = socket.read() {
                    let request: serde_json::Value =
                        serde_json::from_str(message.to_text().unwrap_or("{}")).unwrap_or_default();
                    let reply = json!({ "id": request["id"], "result": answer(request["method"].as_str()) });
                    if request["id"].is_u64()
                        && socket.send(Message::text(reply.to_string())).is_err()
                    {
                        return;
                    }
                }
            });
        }
    });
}

#[cfg(not(windows))]
fn write_home(relative: &str, contents: &str) {
    let path = home().path.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

#[cfg(not(windows))]
impl Workspace {
    fn new(name: &str) -> Self {
        home();
        let base = std::env::temp_dir().join(format!("lite-{name}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(base.join("root")).unwrap();
        let base = fs::canonicalize(base).unwrap();
        let root = base.join("root");
        let mut context = tauri::test::mock_context(tauri::test::noop_assets());
        context.config_mut().app.app_directories_override = Some(
            tauri::utils::config::AppDirectoriesOverride::Root(base.join("data")),
        );
        let app = tauri::test::mock_builder()
            .manage(Roots::default())
            .manage(FileBrowserSettings::default())
            .manage(Sessions::default())
            .manage(chat::ChatSessions::default())
            .manage(ActivitySampler::default())
            .manage(ProviderSessions::default())
            .manage(Installer::default())
            .build(context)
            .unwrap();
        app.manage(load_codex_server(app.handle()).unwrap());
        app.state::<Roots>()
            .0
            .lock()
            .unwrap()
            .insert("root".into(), WorkspaceRoot::Local(root.clone()));
        Self { app, base, root }
    }

    fn handle(&self) -> AppHandle<tauri::test::MockRuntime> {
        self.app.handle().clone()
    }

    fn roots(&self) -> State<'_, Roots> {
        self.app.state()
    }

    fn sessions(&self) -> State<'_, Sessions> {
        self.app.state()
    }

    fn data(&self) -> PathBuf {
        self.app.path().app_data_dir().unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        let mut command = vec!["-c", "user.name=Lite", "-c", "user.email=lite@example.com"];
        command.extend_from_slice(args);
        command_output(Path::new("git"), &self.root, &command).unwrap()
    }

    fn path(&self, relative: &str) -> String {
        path_text(&self.root.join(relative))
    }

    fn write(&self, relative: &str, contents: &str) {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn commit(&self) {
        self.git(&["init", "-b", "main"]);
        self.write("tracked.txt", "one\ntwo\n");
        self.write(".gitignore", "ignored.txt\n");
        // Windows runners convert line endings by default, which would rewrite the committed text
        self.write(".gitattributes", "* -text\n");
        self.git(&["add", "."]);
        self.git(&["commit", "-m", "First commit"]);
    }

    // A committed, a changed, an ignored and a new file, read the way the Git and Files tabs read them.
    // Local and SSH workspaces must agree on every answer.
    fn check_repository(&self, id: &str) {
        self.git(&[
            "remote",
            "add",
            "origin",
            "git@github.com:ultralytics/lite.git",
        ]);
        self.write("tracked.txt", "one\nthree\nfour\n");
        self.write("dir/a -> b.txt", "fresh\n");
        self.write("ignored.txt", "hidden");
        let roots = || self.roots();
        let settings = self.app.state::<FileBrowserSettings>();
        let listing = block_on(list_directory(
            settings,
            roots(),
            id.into(),
            self.path(""),
            None,
        ));
        let names: Vec<_> = listing
            .unwrap()
            .entries
            .into_iter()
            .map(|entry| entry.name)
            .collect();
        let expected = [
            ".git",
            "dir",
            ".gitattributes",
            ".gitignore",
            "ignored.txt",
            "tracked.txt",
        ];
        assert_eq!(names, expected);
        let status = block_on(git_status(roots(), id.into())).unwrap().unwrap();
        let status = serde_json::to_value(status).unwrap();
        assert_eq!(status["branch"], "main");
        // A file name that looks like a rename stays one path
        assert_eq!(
            status["changes"],
            serde_json::json!([
                { "status": " M", "path": "tracked.txt" },
                { "status": "??", "path": "dir/a -> b.txt" },
            ])
        );
        assert_eq!(
            status["lineDiffs"]["tracked.txt"],
            serde_json::json!({ "additions": 2, "deletions": 1 })
        );
        assert_eq!(status["lastCommit"]["subject"], "First commit");
        assert_eq!(status["sync"]["upstream"], serde_json::Value::Null);
        assert_eq!(
            block_on(git_remote(roots(), id.into())).unwrap().as_deref(),
            Some("https://github.com/ultralytics/lite")
        );
        let diff = |path: &str| block_on(git_diff(roots(), id.into(), path.into()));
        let tracked = diff("tracked.txt").unwrap();
        assert!(
            tracked.contains("-two") && tracked.contains("+three") && tracked.contains("+four")
        );
        assert!(diff("dir/a -> b.txt").unwrap().contains("+fresh"));
        assert!(diff("../escape").is_err());

        // The editor's baseline is the committed text; an ignored file has none, a new file is all added
        let file = |path: &str| {
            let file = block_on(read_text_file(roots(), id.into(), self.path(path))).unwrap();
            serde_json::to_value(file).unwrap()
        };
        assert_eq!(file("tracked.txt")["contents"], "one\nthree\nfour\n");
        assert_eq!(file("tracked.txt")["baseline"], "one\ntwo\n");
        assert_eq!(file("ignored.txt")["baseline"], serde_json::Value::Null);
        assert_eq!(file("dir/a -> b.txt")["baseline"], "");

        // A save replaces the file only while it still holds what the editor loaded
        let save = |contents: &str, original: &str| {
            let path = self.path("tracked.txt");
            block_on(write_text_file(
                roots(),
                id.into(),
                path,
                contents.into(),
                original.into(),
            ))
        };
        save("five\n", "one\nthree\nfour\n").unwrap();
        assert!(
            save("lost", "one\nthree\nfour\n")
                .unwrap_err()
                .contains("changed on disk")
        );
        assert_eq!(
            fs::read_to_string(self.root.join("tracked.txt")).unwrap(),
            "five\n"
        );
        let image = block_on(read_image_file(
            roots(),
            id.into(),
            self.path("tracked.txt"),
        ))
        .unwrap();
        assert!(
            matches!(image.body().unwrap(), InvokeResponseBody::Raw(bytes) if bytes == b"five\n")
        );

        for path in ["dir", "ignored.txt"] {
            block_on(delete_entry(roots(), id.into(), self.path(path))).unwrap();
            assert!(!self.root.join(path).exists());
        }
        for path in ["../x".into(), self.path("tracked.txt/..")] {
            assert!(block_on(delete_entry(roots(), id.into(), path)).is_err());
        }
    }

    fn launch(&self, session_id: &str, run_id: &str, agent: &str) -> SessionLaunch {
        SessionLaunch {
            session_id: session_id.into(),
            run_id: run_id.into(),
            root_id: "root".into(),
            cwd: path_text(&self.root),
            host: None,
            provider_session_id: None,
            agent: agent.into(),
            provider: None,
            account: None,
            model: None,
            reasoning_effort: None,
            flags: None,
            mode: None,
            initial_prompt: None,
            theme: Some("light".into()),
            resume: false,
            fork: None,
            pick: false,
            cols: 80,
            rows: 24,
        }
    }

    fn spawn(&self, output: &Received, launch: SessionLaunch) -> Result<Option<String>, String> {
        block_on(spawn_session(
            self.handle(),
            self.sessions(),
            self.roots(),
            self.app.state(),
            output.channel(),
            launch,
        ))
    }

    fn type_text(&self, session_id: &str, text: &str) {
        let data = text.as_bytes().to_vec();
        block_on(write_session(self.sessions(), session_id.into(), data)).unwrap();
    }

    fn events(&self, name: &str) -> std::sync::mpsc::Receiver<serde_json::Value> {
        let (sender, receiver) = std::sync::mpsc::channel();
        self.app.listen(name, move |event| {
            let _ = sender.send(serde_json::from_str(event.payload()).unwrap());
        });
        receiver
    }
}

#[cfg(not(windows))]
impl Drop for Workspace {
    fn drop(&mut self) {
        chat::stop_all(self.app.handle());
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[cfg(not(windows))]
fn next(events: &std::sync::mpsc::Receiver<serde_json::Value>) -> serde_json::Value {
    events.recv_timeout(Duration::from_secs(20)).unwrap()
}

// What the page receives over a session's output channel, so a test can wait for text the PTY prints.
#[cfg(not(windows))]
#[derive(Clone, Default)]
struct Received(Arc<(Mutex<Vec<u8>>, std::sync::Condvar)>);

#[cfg(not(windows))]
impl Received {
    fn channel(&self) -> Channel<InvokeResponseBody> {
        let received = self.clone();
        Channel::new(move |body| {
            if let InvokeResponseBody::Raw(bytes) = body {
                received.0.0.lock().unwrap().extend_from_slice(&bytes);
                received.0.1.notify_all();
            }
            Ok(())
        })
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.0.lock().unwrap()).into_owned()
    }

    // A generous bound only fails the test; the wait itself ends when the bytes arrive.
    fn wait_for(&self, text: &str) {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut bytes = self.0.0.lock().unwrap();
        while !String::from_utf8_lossy(&bytes).contains(text) {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "{text:?} never arrived in {:?}",
                String::from_utf8_lossy(&bytes)
            );
            bytes = self.0.1.wait_timeout(bytes, left).unwrap().0;
        }
    }
}

#[cfg(not(windows))]
#[test]
fn git_commands_report_a_real_repository() {
    let workspace = Workspace::new("git-commands");
    // Outside a repository there is no status
    assert!(
        block_on(git_status(workspace.roots(), "root".into()))
            .unwrap()
            .is_none()
    );
    workspace.commit();
    workspace.check_repository("root");
}

#[cfg(not(windows))]
#[test]
fn file_commands_list_edit_and_delete_inside_the_granted_folder() {
    let workspace = Workspace::new("file-commands");
    let roots = || workspace.roots();
    let settings = || workspace.app.state::<FileBrowserSettings>();
    for name in ["b.txt", "A.txt", ".hidden", "c.txt", "Docs/nested.txt"] {
        workspace.write(name, name);
    }
    let list = |path: String, after| {
        let listing = block_on(list_directory(
            settings(),
            roots(),
            "root".into(),
            path,
            after,
        ))?;
        assert!(listing.next_cursor.is_none());
        Ok::<_, String>(
            listing
                .entries
                .into_iter()
                .map(|entry| entry.name)
                .collect::<Vec<_>>(),
        )
    };
    // Folders first, then names without regard to case
    assert_eq!(
        list(workspace.path(""), None).unwrap(),
        ["Docs", ".hidden", "A.txt", "b.txt", "c.txt"]
    );
    assert!(list(path_text(&std::env::temp_dir()), None).is_err());

    // Hiding dotfiles is remembered across a restart, and a page resumes after its cursor
    set_hide_hidden_files(workspace.handle(), settings(), true).unwrap();
    assert!(
        load_file_browser_settings(workspace.app.handle())
            .hide_hidden
            .load(Ordering::Relaxed)
    );
    let after = DirectoryCursor {
        name: "A.txt".into(),
        path: workspace.path("A.txt"),
        is_directory: false,
    };
    assert_eq!(
        list(workspace.path(""), Some(after)).unwrap(),
        ["b.txt", "c.txt"]
    );
    set_hide_hidden_files(workspace.handle(), settings(), false).unwrap();
    assert!(
        !load_file_browser_settings(workspace.app.handle())
            .hide_hidden
            .load(Ordering::Relaxed)
    );

    let docs = workspace.path("Docs");
    assert!(
        block_on(write_text_file(
            roots(),
            "root".into(),
            docs.clone(),
            "x".into(),
            String::new()
        ))
        .is_err()
    );
    block_on(delete_entry(roots(), "root".into(), docs)).unwrap();
    assert!(!workspace.root.join("Docs").exists());
    assert!(block_on(git_status(roots(), "missing".into())).is_err());
}

// The life of a worktree through session closes and restarts, against a real repository.
#[cfg(not(windows))]
#[test]
fn worktrees_are_created_restored_and_removed_only_by_their_owner() {
    let workspace = Workspace::new("worktrees");
    let (app, roots) = (|| workspace.handle(), || workspace.roots());
    workspace.commit();
    let root = path_text(&workspace.root);
    let sibling = |index: u32| path_text(&workspace.base.join(format!("root-worktree-{index}")));
    let grant = || {
        block_on(use_directory(app(), roots(), root.clone()))
            .unwrap()
            .id
    };
    let probe = |path: String| block_on(directory_probe(app(), path)).unwrap();
    let state = |id: &str| block_on(worktree_state(app(), roots(), id.into())).unwrap();
    let create = |id: &str, branch: &str, upstream| {
        block_on(create_worktree(
            app(),
            roots(),
            id.into(),
            branch.into(),
            upstream,
        ))
    };
    let remove = |id: &str, force, covered| {
        block_on(remove_worktree(app(), roots(), id.into(), force, covered))
    };
    let restore =
        |id: &str, owned_only| block_on(restore_worktree(app(), roots(), id.into(), owned_only));

    // The dialog's probe names the next free sibling before anything is granted
    let repository = probe(root.clone()).repository.unwrap();
    assert_eq!(repository.root, root);
    assert_eq!(
        (repository.branch.as_str(), repository.worktree),
        ("lite/worktree-1", sibling(1))
    );
    assert!(!probe(sibling(9)).exists);
    assert!(probe(path_text(&workspace.base)).repository.is_none());

    let id = grant();
    assert!(!state(&id).recorded);
    assert!(create(&id, "bad..name", false).is_err());
    assert_eq!(create(&id, " ", false).unwrap().path, sibling(1));
    assert_eq!(
        fs::read_to_string(workspace.base.join("root-worktree-1/tracked.txt")).unwrap(),
        "one\ntwo\n"
    );
    let clean = state(&id);
    assert!(clean.recorded && !clean.force && clean.branch == "lite/worktree-1");
    assert_eq!(
        probe(root.clone()).repository.unwrap().branch,
        "lite/worktree-2"
    );

    // Force removal covers only the changes the confirmation saw
    fs::write(workspace.base.join("root-worktree-1/new.txt"), "agent work").unwrap();
    assert!(state(&id).force && state(&id).changes == 1);
    assert!(
        remove(&id, true, false)
            .unwrap_err()
            .contains("did not cover")
    );
    assert!(remove(&id, false, false).is_err());
    remove(&id, true, true).unwrap();
    assert!(!workspace.base.join("root-worktree-1").exists());
    assert!(
        workspace
            .git(&["branch", "--list", "lite/worktree-1"])
            .is_empty()
    );
    assert!(!state(&id).recorded);

    // A folder deleted behind Lite's back comes back on its own branch once Git lets go of it
    let id = grant();
    let named = create(&id, "feature/x", true).unwrap().path;
    workspace.git(&[
        "-C",
        &named,
        "commit",
        "--allow-empty",
        "-m",
        "Agent commit",
    ]);
    fs::remove_dir_all(&named).unwrap();
    assert!(state(&id).gone);
    assert!(
        restore(&id, false)
            .err()
            .unwrap()
            .contains("still registers")
    );
    assert!(
        remove(&id, false, false)
            .unwrap_err()
            .contains("still registers")
    );
    workspace.git(&["worktree", "prune"]);
    assert_eq!(restore(&id, false).unwrap().unwrap().path, named);
    assert_eq!(
        workspace.git(&["-C", &named, "log", "-1", "--format=%s"]),
        "Agent commit"
    );
    assert!(restore(&id, true).unwrap().is_none());
    assert!(
        restore(&uuid::Uuid::new_v4().to_string(), false)
            .unwrap()
            .is_none()
    );

    // Gone and pruned, removal deletes the branch, agent commits included, and the record
    fs::remove_dir_all(&named).unwrap();
    workspace.git(&["worktree", "prune"]);
    remove(&id, false, false).unwrap();
    assert!(workspace.git(&["branch", "--list", "feature/x"]).is_empty());

    // Keeping a worktree hands it to the user: Lite forgets it and never offers to delete it
    let id = grant();
    let kept = create(&id, "", false).unwrap().path;
    block_on(forget_worktree(app(), roots(), id.clone())).unwrap();
    assert!(!state(&id).recorded && Path::new(&kept).is_dir());
    assert!(remove(&id, true, true).is_err());
}

// An empty repository has no commit: its diff compares against the empty tree, and its worktree starts
// an unborn branch that removal keeps, since nothing proves Lite made the commits on it.
#[cfg(not(windows))]
#[test]
fn empty_repositories_diff_and_make_worktrees_without_a_commit() {
    let workspace = Workspace::new("empty-repository");
    workspace.git(&["init", "-b", "main"]);
    workspace.write("file.txt", "staged");
    workspace.git(&["add", "file.txt"]);
    workspace.write("file.txt", "stagedworking");
    let diff = block_on(git_diff(
        workspace.roots(),
        "root".into(),
        "file.txt".into(),
    ))
    .unwrap();
    assert!(diff.contains("+stagedworking"));

    let (app, roots) = (|| workspace.handle(), || workspace.roots());
    let id = block_on(use_directory(app(), roots(), path_text(&workspace.root)))
        .unwrap()
        .id;
    let created = block_on(create_worktree(
        app(),
        roots(),
        id.clone(),
        String::new(),
        true,
    ))
    .unwrap();
    let state = block_on(worktree_state(app(), roots(), id.clone())).unwrap();
    assert!(state.recorded && state.branch.is_empty() && state.path == created.path);
    block_on(remove_worktree(app(), roots(), id, false, false)).unwrap();
    assert!(!Path::new(&created.path).exists());
}

// Sessions through the real PTY and the user's login shell, with bytes arriving on a real channel.
#[cfg(not(windows))]
#[test]
fn terminal_sessions_run_reattach_watch_agents_and_exit() {
    use std::os::unix::fs::PermissionsExt;
    let workspace = Workspace::new("terminal");
    let exits = workspace.events("pty-exit");
    let agents = workspace.events("shell-agent");
    let sessions = || workspace.sessions();
    let id = uuid::Uuid::new_v4().to_string();
    let first = Received::default();
    assert_eq!(
        workspace.spawn(&first, workspace.launch(&id, "run-1", "shell")),
        Ok(None)
    );
    // The printed text differs from the typed text, so only the shell's own output matches
    workspace.type_text(&id, "printf '%s|%s|' \"$TERM\" \"$COLORFGBG\"; pwd\r");
    first.wait_for(&format!(
        "xterm-256color|0;15|{}",
        path_text(&workspace.root)
    ));
    resize_session(sessions(), id.clone(), 100, 30).unwrap();
    workspace.type_text(&id, "stty size | sed 's/ /x/'\r");
    first.wait_for("30x100");

    // A reload hands the page a new channel and run id while the process keeps running
    let second = Received::default();
    workspace
        .spawn(&second, workspace.launch(&id, "run-2", "shell"))
        .unwrap();
    workspace.type_text(&id, "printf 're%s' attached\r");
    second.wait_for("reattached");
    assert!(!first.text().contains("reattached"));

    let activity = block_on(read_activity(workspace.handle())).unwrap();
    assert!(!activity.cpu_model.is_empty());
    assert!(activity.host.memory > 0 && activity.host.memory <= activity.memory_total);
    assert!(activity.disk_available.unwrap() <= activity.disk_total.unwrap());
    let measured = activity.sessions.iter().find(|session| session.id == id);
    assert!(!measured.unwrap().processes.is_empty());

    // Only the current run may record the conversation an Antigravity title names
    let conversation = uuid::Uuid::new_v4().to_string();
    for run in ["run-1", "run-2"] {
        let provider_sessions = workspace.app.state::<ProviderSessions>();
        record_antigravity_session(
            workspace.handle(),
            sessions(),
            provider_sessions,
            id.clone(),
            run.into(),
            conversation.clone(),
        )
        .unwrap();
    }
    let recorded = load_provider_sessions(workspace.app.handle());
    assert_eq!(recorded.0.lock().unwrap().get(&id), Some(&conversation));

    // An agent that runs a command through `sh -c`, as every harness does, is noticed until it exits
    let agent = workspace.base.join("claude");
    fs::write(
        &agent,
        "#!/bin/sh\nsh -c 'printf \"wor%s\" king; read line'\nprintf 'don%s' e\n",
    )
    .unwrap();
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!block_on(agent_shells(sessions(), id.clone())).unwrap());
    workspace.type_text(&id, &format!("{}\r", posix_quote(&path_text(&agent))));
    second.wait_for("working");
    assert!(block_on(agent_shells(sessions(), id.clone())).unwrap());
    watch_shell_agent(workspace.handle(), sessions(), id.clone(), "claude".into()).unwrap();
    assert_eq!(next(&agents)["agent"], "claude");
    workspace.type_text(&id, "\r");
    second.wait_for("done");
    let ended = next(&agents);
    assert_eq!(
        (ended["runId"].as_str(), &ended["agent"]),
        (Some("run-2"), &serde_json::Value::Null)
    );

    workspace.type_text(&id, "exit 3\r");
    assert_eq!(
        next(&exits),
        serde_json::json!({ "sessionId": id, "runId": "run-2" })
    );
    assert!(block_on(write_session(sessions(), id.clone(), b"x".to_vec())).is_err());

    // The rebuild mode reports completion through the private OSC 6973 marker. The folder is no Git
    // checkout, so its pull fails at once. A stopped session reports its exit like one that ended.
    let rebuild = Received::default();
    let mut launch = workspace.launch(&id, "rebuild", "shell");
    launch.mode = Some("rebuild".into());
    workspace.spawn(&rebuild, launch).unwrap();
    rebuild.wait_for("\x1b]6973;lite-rebuild-finished\x07");
    stop_session(
        sessions(),
        workspace.app.state::<chat::ChatSessions>(),
        id.clone(),
    )
    .unwrap();
    assert_eq!(next(&exits)["runId"], "rebuild");

    // Launches the app cannot honor are refused before anything starts
    let refused = |change: fn(&mut SessionLaunch)| {
        let mut launch = workspace.launch(&id, "run", "shell");
        change(&mut launch);
        workspace.spawn(&rebuild, launch).is_err()
    };
    assert!(refused(|launch| launch.account = Some("work".into())));
    assert!(refused(|launch| launch.host = Some("server".into())));
    assert!(refused(|launch| launch.root_id = "not-a-grant".into()));
    assert!(refused(|launch| {
        launch.agent = "claude".into();
        launch.flags = Some("'unterminated".into());
    }));
    assert!(sessions().0.lock().unwrap().is_empty());
}

#[test]
fn claude_week_belongs_to_the_active_account() {
    let mut config: ClaudeConfig = serde_json::from_value(serde_json::json!({
        "oauthAccount": {"accountUuid": "a"},
        "cachedUsageUtilization": {"accountUuid": "a", "utilization": {"limits": [
            {"kind": "weekly_all", "percent": 64},
            {"kind": "weekly_scoped", "scope": {"model": {"display_name": "Fable"}},
             "percent": 39, "resets_at": "2026-11-30T23:59:59.815+00:00"}
        ]}}
    }))
    .unwrap();
    let window = claude_week(&config, Some("Fable")).unwrap();
    assert_eq!(
        (window.used_percent, window.resets_at),
        (39.0, Some(1796083200))
    );
    let week = claude_week(&config, None).unwrap();
    assert_eq!((week.label.as_str(), week.used_percent), ("Week", 64.0));
    config.oauth_account["accountUuid"] = "b".into();
    assert!(claude_week(&config, Some("Fable")).is_none());
}

// Claude reports through files Lite names for the session, which `read_usage` merges across sessions.
#[cfg(not(windows))]
#[test]
fn usage_reports_reach_the_page_and_are_deleted_with_the_session() {
    let workspace = Workspace::new("usage");
    // Use an isolated account so the developer's current plan limits cannot enter this report.
    let account = uuid::Uuid::new_v4().simple().to_string();
    let directory = usage_directory(workspace.app.handle(), "claude", Some(&account)).unwrap();
    let provider_sessions = || workspace.app.state::<ProviderSessions>();
    let usage = |agent: &str, id: &str| {
        let report = read_usage(
            workspace.handle(),
            provider_sessions(),
            agent.into(),
            None,
            Some(account.clone()),
            id.into(),
            None,
            None,
        );
        block_on(report)
    };
    let (id, other) = (
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
    );
    assert!(usage("claude", &id).unwrap().is_none());

    // The settings point Claude's status line and hooks back at Lite, at this session's own files
    let settings = claude_settings(workspace.app.handle(), Some(&account), &id, "run").unwrap();
    let settings: serde_json::Value = serde_json::from_slice(&fs::read(settings).unwrap()).unwrap();
    let status = settings["statusLine"]["command"].as_str().unwrap();
    assert!(status.contains("--claude-statusline") && status.contains(&format!("usage-{id}.json")));
    let hook = &settings["hooks"]["SubagentStart"][0]["hooks"][0]["command"];
    assert!(hook.as_str().unwrap().contains("--claude-activity"));

    // Another session's newer report supplies the account-wide limits, and an expired limit is dropped
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let snapshot = |input: serde_json::Value, path: PathBuf, claude: bool| {
        write_usage_snapshot(&input, &path_text(&path), claude).unwrap()
    };
    let own = snapshot(
        serde_json::json!({
            "model": { "display_name": "Opus" },
            "fast_mode": true,
            "effort": { "level": "high" },
            "context_window": { "total_input_tokens": 1200, "total_output_tokens": 300, "used_percentage": 25.0, "context_window_size": 9600 },
            "rate_limits": { "five_hour": { "used_percentage": 10.0, "resets_at": 1 } }
        }),
        directory.join(format!("usage-{id}.json")),
        true,
    );
    // Claude's percentage is of its auto-compact window, so the whole window's share comes from the tokens
    assert_eq!(
        (own.context_tokens, own.context_compact_percent),
        (Some(1500), Some(50.0))
    );
    snapshot(
        serde_json::json!({
            "thinking": { "enabled": false },
            "rate_limits": {
                "five_hour": { "used_percentage": 20.0, "resets_at": now + 3600 },
                "seven_day": { "used_percentage": 30.0, "resets_at": now + 3600 }
            }
        }),
        directory.join(format!("usage-{other}.json")),
        true,
    );
    let report = serde_json::to_value(usage("claude", &id).unwrap().unwrap()).unwrap();
    assert_eq!(report["serviceTier"], "Fast");
    assert_eq!(
        (
            report["reasoning"].as_str(),
            report["contextUsedPercent"].as_f64()
        ),
        (Some("high"), Some(15.625))
    );
    let limits: Vec<_> = report["windows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|window| {
            (
                window["label"].as_str().unwrap(),
                window["usedPercent"].as_f64().unwrap(),
            )
        })
        .collect();
    assert_eq!(limits, [("5h", 20.0), ("Week", 30.0)]);
    assert_eq!(
        usage("claude", &other)
            .unwrap()
            .unwrap()
            .reasoning
            .as_deref(),
        Some("off")
    );

    // Antigravity's quota is named by model family and stays out of Claude's merge, and its
    // current context comes from `total_input_tokens` without double-counting cumulative output.
    let quota = snapshot(
        serde_json::json!({
            "email": "dev@example.com",
            "plan_tier": "Pro",
            "banked_resets": { "total_remaining": 2, "claimable_count": 0, "soonest_expire_time": "2026-12-31T00:00:00.5Z" },
            "model": { "display_name": "Gemini Neon (High)", "effort": "high" },
            "cost": { "total_usd": 0.42 },
            "context_window": { "total_input_tokens": 25_000, "total_output_tokens": 80_000, "used_percentage": 5.0, "context_window_size": 1_000_000 },
            "quota": {
                "gemini-5h": { "remaining_fraction": 0.75, "reset_in_seconds": 60 },
                "3p-weekly": { "remaining_fraction": 0.5 },
                "gemini-argon-wtu-weekly": { "remaining_fraction": 1.0 },
                "off-5h": { "remaining_fraction": 0.1, "disabled": true }
            }
        }),
        workspace.base.join("gemini.json"),
        false,
    );
    assert_eq!(
        (
            quota.context_tokens,
            quota.context_used_percent,
            quota.context_compact_percent,
            quota.reasoning.as_deref(),
            quota.cost_usd,
            quota.identity.as_ref().and_then(|id| id.email.as_deref()),
            quota.identity.as_ref().and_then(|id| id.plan.as_deref()),
            quota.banked_resets,
            quota.banked_reset_expiries,
        ),
        (
            Some(25_000),
            Some(2.5),
            Some(50.0),
            Some("high"),
            Some(0.42),
            Some("dev@example.com"),
            Some("Pro"),
            Some(2),
            vec![Some(1_798_675_200)],
        )
    );
    let empty_tokens = snapshot(
        serde_json::json!({
            "context_window": { "total_input_tokens": 0, "total_output_tokens": 0, "used_percentage": 2.0, "context_window_size": 1_000_000 }
        }),
        workspace.base.join("gemini-empty.json"),
        false,
    );
    assert_eq!(empty_tokens.context_compact_percent, None);
    let labels: Vec<_> = quota
        .windows
        .iter()
        .map(|window| (window.label.as_str(), window.used_percent))
        .collect();
    assert_eq!(
        labels,
        [
            ("Gemini argon · Week", 0.0),
            ("Gemini · 5h", 25.0),
            ("Claude and GPT · Week", 50.0)
        ]
    );
    assert!(
        quota
            .windows
            .iter()
            .all(|window| window.window_minutes.is_none())
    );
    // Nothing is reported where nothing was recorded, and remote sessions keep their usage remote
    for agent in ["shell", "qwen", "kimi"] {
        assert!(usage(agent, &id).unwrap().is_none(), "{agent}");
    }
    let remote = read_usage(
        workspace.handle(),
        provider_sessions(),
        "claude".into(),
        None,
        None,
        id.clone(),
        Some("host".into()),
        None,
    );
    assert!(block_on(remote).unwrap().is_none());
    assert!(usage("unknown", &id).is_err());

    // A provider session id belongs to one tab, and it survives a restart
    let claim = |session: &str, provider_session: &str| {
        update_provider_session(
            workspace.app.handle(),
            &provider_sessions(),
            session,
            Some(provider_session.into()),
        )
    };
    assert_eq!(claim(&id, "thread-1"), Ok(true));
    assert_eq!(claim(&id, "thread-1"), Ok(true));
    assert_eq!(claim(&other, "thread-1"), Ok(false));
    assert!(claim(&id, "../x").is_err());
    fs::write(
        workspace.data().join("provider-sessions/not-a-session"),
        "thread-2",
    )
    .unwrap();
    let reloaded = load_provider_sessions(workspace.app.handle());
    assert_eq!(
        *reloaded.0.lock().unwrap(),
        HashMap::from([(id.clone(), "thread-1".to_owned())])
    );

    delete_session_data(
        workspace.handle(),
        provider_sessions(),
        id.clone(),
        "claude".into(),
        Some(account),
    )
    .unwrap();
    assert!(!directory.join(format!("usage-{id}.json")).exists());
    let left: Vec<_> = fs::read_dir(workspace.data())
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().into_string().unwrap())
        .filter(|name| name.contains(&id))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    assert!(
        load_provider_sessions(workspace.app.handle())
            .0
            .lock()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn codex_profile_timeout_retries_once_and_preserves_limits() {
    use serde_json::json;
    use std::collections::VecDeque;
    use tungstenite::{WebSocket, protocol::Role};

    let timeout =
        json!({"id":2,"error":{"code":-32603,"message":"token usage profile fetch timed out"}});
    let exchange = |retry| {
        // Queue the server's frames ahead of the client's writes. An extra read fails immediately.
        let mut server = WebSocket::from_raw_socket(VecDeque::new(), Role::Server, None);
        for reply in [
            json!({"id":0,"result":{}}),
            timeout.clone(),
            json!({"id":1,"result":{"rateLimits":{"primary":{"usedPercent":42}}}}),
            retry,
        ] {
            server.send(Message::text(reply.to_string())).unwrap();
        }
        let client = WebSocket::from_raw_socket(server.into_inner(), Role::Client, None);
        let requests = [
            (1, "account/rateLimits/read", json!({})),
            (2, "account/usage/read", json!({})),
        ];
        codex_exchange(client, &requests, |_| Ok(()))
    };
    let recovered = exchange(json!({"id":2,"result":{"summary":{"lifetimeTokens":99}}})).unwrap();
    assert_eq!(recovered[&2]["summary"]["lifetimeTokens"], 99);
    let partial = exchange(timeout.clone()).unwrap();
    assert!(partial[&2].is_null());
    assert_eq!(partial[&1]["rateLimits"]["primary"]["usedPercent"], 42);
    let denied = exchange(json!({"id":2,"error":{"code":-32603,"message":"401 Unauthorized"}}));
    assert!(denied.unwrap_err().contains("401"));
}

// Codex and Qwen keep each session's context in their own logs; only the newest complete report counts.
#[test]
fn codex_and_qwen_context_comes_from_the_newest_report() {
    let directory = std::env::temp_dir().join(format!("lite-context-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&directory).unwrap();
    let log = |name: &str, lines: Vec<serde_json::Value>| {
        let path = directory.join(name);
        let mut text: Vec<_> = lines.iter().map(ToString::to_string).collect();
        text.push("{\"token_count\": broken".into());
        fs::write(&path, text.join("\n")).unwrap();
        path
    };
    let token_count = |total: u64| {
        serde_json::json!({ "type": "event_msg", "payload": { "type": "token_count", "info": {
            "last_token_usage": { "total_tokens": total }, "model_context_window": 112_000 } } })
    };
    let codex = codex_context(&log(
        "rollout.jsonl",
        vec![token_count(5_000), token_count(62_000)],
    ))
    .unwrap();
    assert_eq!(
        (codex.context_tokens, codex.context_used_percent),
        (Some(62_000), Some(50.0))
    );
    assert!(codex_context(&directory.join("missing.jsonl")).is_none());

    let assistant = |tokens: u64| {
        serde_json::json!({ "type": "assistant", "model": "qwen3-coder",
            "usageMetadata": { "promptTokenCount": tokens }, "contextWindowSize": 1000 })
    };
    let user = serde_json::json!({ "type": "user" });
    let qwen = qwen_context(&log(
        "chat.jsonl",
        vec![assistant(100), assistant(250), user],
    ))
    .unwrap();
    fs::remove_dir_all(directory).unwrap();
    assert_eq!(qwen.model.as_deref(), Some("qwen3-coder"));
    assert_eq!(
        (qwen.context_used_percent, qwen.context_window),
        (Some(25.0), Some(1000))
    );
}

// Grants live in the app data folder, so the folder a session uses survives a restart.
#[cfg(not(windows))]
#[test]
fn folder_grants_survive_a_restart() {
    let workspace = Workspace::new("grants");
    let (app, roots) = (|| workspace.handle(), || workspace.roots());
    assert!(default_directory(app(), roots(), None).unwrap().is_none());
    let grant = block_on(use_directory(app(), roots(), workspace.path("new"))).unwrap();
    assert!(workspace.root.join("new").is_dir());
    assert_eq!(
        default_directory(app(), roots(), None)
            .unwrap()
            .unwrap()
            .path,
        grant.path
    );

    // A shell's cd moves its grant; a reload sees the move and the revocation
    workspace.write("sub/file.txt", "");
    block_on(follow_directory(
        app(),
        roots(),
        grant.id.clone(),
        workspace.path("sub"),
    ))
    .unwrap();
    let reloaded = load_roots(workspace.app.handle());
    assert!(matches!(
        reloaded.0.lock().unwrap().get(&grant.id),
        Some(WorkspaceRoot::Local(path)) if path == &workspace.root.join("sub")
    ));
    revoke_directory(app(), roots(), grant.id.clone()).unwrap();
    assert!(
        !load_roots(workspace.app.handle())
            .0
            .lock()
            .unwrap()
            .contains_key(&grant.id)
    );
    assert!(
        block_on(follow_directory(
            app(),
            roots(),
            grant.id,
            workspace.path("sub")
        ))
        .is_err()
    );
    assert!(
        block_on(use_directory(
            app(),
            roots(),
            workspace.path("sub/file.txt")
        ))
        .is_err()
    );
}

// The font picker reads the system's real font files and keeps only monospaced families.
#[cfg(not(windows))]
#[test]
fn monospace_fonts_lists_only_monospaced_system_families() {
    let workspace = Workspace::new("fonts");
    let families = block_on(monospace_fonts(workspace.handle())).unwrap();
    let (monospaced, proportional) = if cfg!(target_os = "macos") {
        ("Menlo", "Helvetica")
    } else {
        ("DejaVu Sans Mono", "DejaVu Sans")
    };
    if cfg!(target_os = "macos") || Path::new("/usr/share/fonts/truetype/dejavu").is_dir() {
        assert!(
            families.iter().any(|family| family == monospaced),
            "{families:?}"
        );
    }
    assert!(
        !families.iter().any(|family| family == proportional),
        "{families:?}"
    );
    assert!(families.is_sorted_by_key(|family| family.to_lowercase()));
}

// A real sshd on a free localhost port, running as the current user with its own host key. OpenSSH
// reads its client config and keys only from the account's home, so the client reaches this server
// through the `lite-test` alias CI writes to ~/.ssh/config, and the test skips where that alias is
// missing. Linux only: Lite's remote scripts use GNU find and head.
#[cfg(target_os = "linux")]
struct Sshd(std::process::Child);

#[cfg(target_os = "linux")]
impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(target_os = "linux")]
#[test]
fn ssh_workspaces_browse_edit_and_run_sessions_over_a_real_connection() {
    let workspace = Workspace::new("ssh");
    let key = home().real.join(".ssh/lite-test.pub");
    if !key.is_file() {
        eprintln!("skipped: needs the lite-test SSH alias that CI sets up");
        return;
    }
    let directory = workspace.base.join("sshd");
    fs::create_dir_all(&directory).unwrap();
    let host_key = path_text(&directory.join("host_key"));
    command_output(
        Path::new("ssh-keygen"),
        &directory,
        &["-q", "-t", "ed25519", "-N", "", "-f", &host_key],
    )
    .unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let config = directory.join("sshd_config");
    fs::write(&config, format!(
        "Port {port}\nListenAddress 127.0.0.1\nHostKey {host_key}\nAuthorizedKeysFile {}\nPidFile none\nStrictModes no\nUsePAM no\nPasswordAuthentication no\n",
        path_text(&key),
    )).unwrap();
    // Where CI set the alias up the test must run, so a missing sshd fails here
    let mut child = Command::new("/usr/sbin/sshd")
        .args(["-D", "-e", "-f"])
        .arg(&config)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut log = BufReader::new(child.stderr.take().unwrap());
    let _sshd = Sshd(child);
    // sshd says when it listens; the rest of its log is drained so it never blocks on the pipe
    let mut line = String::new();
    while !line.contains("Server listening") {
        line.clear();
        assert!(log.read_line(&mut line).unwrap() > 0, "sshd exited: {line}");
    }
    thread::spawn(move || std::io::copy(&mut log, &mut std::io::sink()));
    let host = format!("ssh://lite-test:{port}");

    let (app, roots) = (|| workspace.handle(), || workspace.roots());
    let open = |host: &str, path: &str| {
        block_on(use_ssh_directory(app(), roots(), host.into(), path.into()))
    };
    for (host, path) in [
        (host.as_str(), " "),
        (host.as_str(), "~user"),
        ("-oProxyCommand=x", "/"),
    ] {
        assert!(open(host, path).is_err(), "{host} {path}");
    }
    let grant = open(&host, &path_text(&workspace.root)).unwrap();
    assert_eq!(
        (grant.path.as_str(), grant.host.as_deref()),
        (path_text(&workspace.root).as_str(), Some(host.as_str()))
    );
    let settings = workspace.app.state::<FileBrowserSettings>();
    let listing = block_on(list_directory(
        settings,
        roots(),
        grant.id.clone(),
        "/etc".into(),
        None,
    ));
    assert!(listing.is_err());
    workspace.commit();
    workspace.check_repository(&grant.id);

    // Sessions run over ssh -tt in the real PTY, in the granted folder. The host has no agent CLIs, so
    // an agent launch ends with its login shell naming the program; a Claude resume first asks the host
    // whether the conversation exists.
    let exits = workspace.events("pty-exit");
    for agent in ["shell", "claude", "codex"] {
        let (session, output) = (uuid::Uuid::new_v4().to_string(), Received::default());
        let mut launch = workspace.launch(&session, agent, agent);
        (launch.root_id, launch.host, launch.resume) = (grant.id.clone(), Some(host.clone()), true);
        workspace.spawn(&output, launch).unwrap();
        if agent == "shell" {
            workspace.type_text(&session, "printf 're%s|' mote; pwd; exit\r");
            output.wait_for(&format!("remote|{}", path_text(&workspace.root)));
        }
        assert_eq!(next(&exits)["runId"], agent);
        assert!(
            agent == "shell" || output.text().contains(&format!("{agent}: not found")),
            "{}",
            output.text()
        );
    }
    let followed = block_on(follow_directory(app(), roots(), grant.id, "/".into())).unwrap();
    assert_eq!(followed.path, "/");
}

#[test]
fn every_agent_starts_resumes_and_forks_its_own_conversation() {
    let launch = |agent, resume, provider_session_id, fork| SessionCommand {
        agent,
        provider: None,
        account: None,
        model: None,
        reasoning_effort: None,
        flags: &[],
        resume,
        session_id: "lite",
        provider_session_id,
        fork,
        pick: false,
    };
    let cases: [(SessionCommand, &[&str]); 10] = [
        (
            launch("claude", false, None, None),
            &["--session-id", "lite"],
        ),
        (
            launch("claude", true, Some("saved"), None),
            &["--resume", "saved"],
        ),
        (
            launch("claude", false, None, Some("parent")),
            &[
                "--resume",
                "parent",
                "--fork-session",
                "--session-id",
                "lite",
            ],
        ),
        (launch("qwen", false, None, None), &["--session-id", "lite"]),
        (launch("qwen", true, None, None), &["--resume", "lite"]),
        (launch("codex", false, None, None), &[]),
        (
            launch("codex", true, Some("thread"), None),
            &["resume", "thread"],
        ),
        (
            launch("codex", false, None, Some("parent")),
            &["fork", "parent"],
        ),
        (
            launch("kimi", true, Some("saved"), None),
            &["--session", "saved"],
        ),
        (launch("shell", true, Some("ignored"), Some("ignored")), &[]),
    ];
    for (command, expected) in cases {
        assert_eq!(
            session_arguments(&command).unwrap(),
            expected,
            "{}",
            command.agent
        );
    }
    assert!(session_arguments(&launch("unknown", false, None, None)).is_err());

    // Typed flags are split as a shell would and checked by the command the dialog calls first
    assert_eq!(
        session_flags("claude", Some("--model 'opus plan' -n mycar")).unwrap(),
        ["--model", "opus plan", "-n", "mycar"]
    );
    assert!(session_flags("shell", Some("anything")).unwrap().is_empty());
    assert!(check_session_flags("claude".into(), "--model sonnet".into()).is_ok());
    assert!(check_session_flags("qwen".into(), "--yolo".into()).is_ok());
    for (agent, flags) in [
        ("claude", "--resume"),
        ("claude", "-rc"),
        ("codex", "-c tui={}"),
        ("codex", "--config=tui.terminal_title=[]"),
        ("codex", "resume"),
        ("codex", "-C /elsewhere"),
        ("kimi", "--session abc"),
        ("qwen", "--resume abc"),
        ("claude", "'unterminated"),
    ] {
        assert!(
            check_session_flags(agent.into(), flags.into()).is_err(),
            "{agent} {flags}"
        );
    }
    assert!(check_session_flags("qwen".into(), String::new()).is_ok());
}

// Each agent signs in, starts, resumes and reports usage through its own CLI, run in the real PTY with
// Lite's settings, homes and keys.
#[cfg(not(windows))]
#[test]
fn agents_sign_in_launch_and_report_through_their_own_cli() {
    let workspace = Workspace::new("agents");
    let (app, home) = (|| workspace.handle(), path_text(&home().path));
    block_on(save_api_key(app(), "deepseek".into(), "sk-deepseek".into())).unwrap();
    let accounts = HashMap::from([
        ("codex".to_owned(), vec!["work".to_owned()]),
        ("gemini".to_owned(), vec!["work".to_owned()]),
    ]);
    let auth = serde_json::to_value(block_on(provider_auth(app(), accounts)).unwrap()).unwrap();
    let auth = |name: &str, account: Option<&str>| {
        let mut entries = auth.as_array().unwrap().iter();
        entries
            .find(|entry| entry["name"] == name && entry["account"].as_str() == account)
            .unwrap()
            .clone()
    };
    assert_eq!(
        auth("claude", None)["identity"]["email"],
        "lite@example.com"
    );
    assert_eq!(auth("codex", Some("work"))["week"]["usedPercent"], 40.0);
    assert_eq!(auth("gemini", None)["identity"]["email"], "agy@example.com");
    assert_eq!(
        auth("gemini", Some("work"))["identity"]["email"],
        "work@example.com"
    );
    assert_eq!(
        auth("gemini", Some("work"))["week"]["usedPercent"]
            .as_f64()
            .unwrap()
            .round(),
        30.0
    );
    assert_eq!(auth("deepseek", None)["keyHint"], "sk-deep");
    // A CLI is found on the user's PATH and updated by whoever installed it: npm, or Antigravity itself
    for agent in ["codex", "gemini"] {
        assert!(
            block_on(agent_availability(app(), agent.into(), None))
                .unwrap()
                .available
        );
        assert!(
            block_on(install_agent(app(), agent.into()))
                .unwrap()
                .is_some()
        );
    }
    let calls = fs::read_to_string(format!("{home}/calls")).unwrap();
    assert!(
        calls.contains("npm install -g @openai/codex@latest\n") && calls.contains("agy update\n")
    );

    let (saved, codex) = (
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
    );
    write_home(
        &format!(".claude/projects/lite/{saved}.jsonl"),
        "{\"type\":\"user\"}\n",
    );
    write_home(&format!(".qwen/projects/lite/chats/{saved}.jsonl"), "{}\n");
    write_home(".gemini/antigravity-cli/settings.json", "{}\n");
    write_home(
        "thread.jsonl",
        r#"{"payload":{"info":{"last_token_usage":{"total_tokens":62000},"model_context_window":112000}},"type":"token_count"}
{"payload":{"type":"message","text":"gh pr view 999"}}
{"payload":{"type":"function_call","arguments":"{\"cmd\":\"gh issue view 12 -R ultralytics/lite\"}"}}
{"payload":{"type":"custom_tool_call_output","output":[{"type":"input_text","text":"noise\nhttps://github.com/ultralytics/lite/pull/300"}]}}"#,
    );
    let gemini_session = uuid::Uuid::new_v4().to_string();
    let gemini_conv = uuid::Uuid::new_v4().to_string();
    write_home(
        &format!(
            ".gemini/antigravity-cli/brain/{gemini_conv}/.system_generated/logs/transcript.jsonl"
        ),
        "{\"type\":\"PLANNER_RESPONSE\",\"tool_calls\":[{\"name\":\"run_command\",\"args\":{\"CommandLine\":\"gh pr view 345 -R ultralytics/lite\"}}]}\n\
{\"type\":\"GENERIC\",\"content\":\"https://github.com/ultralytics/lite/pull/345\"}\n",
    );
    let exits = workspace.events("pty-exit");
    let other = || uuid::Uuid::new_v4().to_string();
    for (agent, account, provider, id, expected) in [
        (
            "claude",
            None,
            None,
            saved.clone(),
            format!("[--resume] [{saved}] [--settings]"),
        ),
        (
            "claude",
            Some("work"),
            None,
            other(),
            format!("CLAUDE_CONFIG_DIR={home}/.claude-work"),
        ),
        (
            "codex",
            None,
            None,
            codex.clone(),
            format!("[resume] [{CODEX_THREAD}]"),
        ),
        (
            "codex",
            Some("work"),
            None,
            other(),
            format!("CODEX_HOME={home}/.codex-work"),
        ),
        (
            "codex",
            None,
            Some("deepseek"),
            other(),
            "DEEPSEEK_API_KEY=sk-deepseek".into(),
        ),
        (
            "qwen",
            None,
            None,
            saved.clone(),
            format!("[--resume] [{saved}]"),
        ),
        (
            "gemini",
            None,
            None,
            gemini_session.clone(),
            "agy [--settings] [{\"title\"".into(),
        ),
        (
            "gemini",
            Some("work"),
            None,
            other(),
            format!("agy [--gemini_dir] [{home}/.gemini-work]"),
        ),
        ("kimi", None, None, other(), "kimi []".into()),
    ] {
        let output = Received::default();
        let mut launch = workspace.launch(&id, "run", agent);
        (launch.resume, launch.account, launch.provider) =
            (true, account.map(Into::into), provider.map(Into::into));
        launch.provider_session_id = (agent == "codex").then(|| CODEX_THREAD.into());
        workspace.spawn(&output, launch).unwrap();
        output.wait_for("\nran\r");
        if agent == "codex" {
            assert!(!output.text().contains("tui.alternate_screen"));
        }
        if agent == "gemini" && account == Some("work") {
            assert!(output.text().contains("AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1"));
            assert!(
                fs::symlink_metadata(format!("{home}/.gemini-work/antigravity-cli/settings.json"))
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
        }
        workspace.type_text(&id, "\r");
        while next(&exits)["sessionId"] != id.as_str() {}
        assert!(
            output.text().contains(&expected),
            "{expected} in {}",
            output.text()
        );
    }

    // Codex reports the thread's model and context through its app server, and forks only a saved thread
    let output = block_on(session_github_output(
        app(),
        codex.clone(),
        "codex".into(),
        None,
    ))
    .unwrap();
    assert_eq!(
        output.as_deref(),
        Some(
            "gh issue view 12 -R ultralytics/lite\nhttps://github.com/ultralytics/lite/pull/300\n"
        )
    );
    update_provider_session(
        workspace.app.handle(),
        &workspace.app.state::<ProviderSessions>(),
        &gemini_session,
        Some(gemini_conv.clone()),
    )
    .unwrap();
    let gemini_output = block_on(session_github_output(
        app(),
        gemini_session.clone(),
        "gemini".into(),
        Some("work".into()),
    ))
    .unwrap();
    assert_eq!(
        gemini_output.as_deref(),
        Some("gh pr view 345 -R ultralytics/lite\nhttps://github.com/ultralytics/lite/pull/345\n")
    );
    let usage = read_usage(
        app(),
        workspace.app.state(),
        "codex".into(),
        None,
        None,
        codex.clone(),
        None,
        None,
    );
    let usage = block_on(usage).unwrap().unwrap();
    assert_eq!(
        (usage.model.as_deref(), usage.context_used_percent),
        (Some("gpt-5.5"), Some(50.0))
    );
    let gemini_usage = read_usage(
        app(),
        workspace.app.state(),
        "gemini".into(),
        None,
        None,
        other(),
        None,
        Some(true),
    );
    let gemini_usage = block_on(gemini_usage).unwrap().unwrap();
    assert_eq!(
        gemini_usage.identity.and_then(|id| id.email),
        Some("agy@example.com".into())
    );
    assert!(!gemini_usage.windows.is_empty());
    for (id, agent, expected) in [
        (codex.clone(), "codex", CODEX_THREAD),
        (saved.clone(), "claude", &saved),
    ] {
        let source = fork_source(app(), id, agent.into(), None, "root".into());
        assert_eq!(block_on(source).as_deref(), Ok(expected));
    }
    // Codex can still report a thread after disk cleanup removed its rollout.
    fs::remove_file(format!("{home}/thread.jsonl")).unwrap();
    let mut launch = workspace.launch(&codex, "fresh", "codex");
    launch.resume = true;
    let output = Received::default();
    assert_eq!(workspace.spawn(&output, launch).unwrap(), None);
    output.wait_for("\nran\r");
    assert!(!output.text().contains("[resume]"));
    workspace.type_text(&codex, "\r");
    // Antigravity passes `-i` on resume only while its recorded conversation database exists.
    let gemini_db = format!(".gemini/antigravity-cli/conversations/{gemini_conv}.db");
    let spawn_agy = |name: &str, expected: Option<&str>| {
        let mut launch = workspace.launch(&gemini_session, name, "gemini");
        (launch.resume, launch.initial_prompt) = (true, Some("continue".into()));
        let output = Received::default();
        assert_eq!(
            workspace.spawn(&output, launch).unwrap().as_deref(),
            expected
        );
        output.wait_for("\nran\r");
        let text = output.text();
        workspace.type_text(&gemini_session, "\r");
        text
    };
    write_home(&gemini_db, "");
    let text = spawn_agy("resume-agy", Some(gemini_conv.as_str()));
    assert!(text.contains("[--conversation]") && text.contains("[-i] [continue]"));
    while next(&exits)["sessionId"] != gemini_session.as_str() {}
    fs::remove_file(format!("{home}/{gemini_db}")).unwrap();
    let text = spawn_agy("fresh-agy", None);
    assert!(!text.contains("[--conversation]") && !text.contains("[-i]"));
}

// GitHub answers through gh's own sign-in: the state of linked work, the user's repositories, and clones.
#[cfg(not(windows))]
#[test]
fn github_items_repositories_and_clones_come_through_gh() {
    let workspace = Workspace::new("github");
    let (app, roots) = (|| workspace.handle(), || workspace.roots());
    let urls = [
        "https://github.com/ultralytics/lite/pull/1",
        "https://github.com/ultralytics/gone/issues/2",
    ];
    let items =
        serde_json::to_value(block_on(github_items(urls.map(Into::into).to_vec()))).unwrap();
    assert_eq!(
        items,
        serde_json::json!([{ "url": urls[0], "title": null, "state": "merged", "occurredAt": null,
        "updatedAt": null, "additions": null, "deletions": null, "headBranch": "fix",
        "checks": { "passed": 5, "failed": 2, "pending": 0 } }])
    );

    workspace.commit();
    workspace.git(&[
        "remote",
        "add",
        "origin",
        "https://github.com/ultralytics/lite.git",
    ]);
    let root = path_text(&workspace.root);
    let listed = block_on(github_repositories(
        app(),
        String::new(),
        vec![root.clone()],
    ))
    .unwrap();
    assert_eq!(listed.repositories[0].local, Some(root));
    let clone = |owner: &str| {
        block_on(prepare_repository(
            app(),
            roots(),
            owner.into(),
            "clone-me".into(),
            None,
        ))
        .map(|grant| grant.path)
    };
    let path = path_text(&home().path.join("lite/clone-me"));
    assert_eq!(clone("ultralytics"), Ok(path.clone()));
    assert_eq!(clone("ultralytics"), Ok(path));
    assert!(clone("someone").is_err());
}

#[test]
fn activity_parsers_attribute_connections_and_bytes() {
    let summary = |sockets: Sockets, pid, key: &str| {
        let host = count_connections(sockets.values());
        let owned = count_connections(sockets.values().filter(|socket| socket.pid == Some(pid)));
        let socket = &sockets[key];
        (
            (host.pending, host.total),
            (owned.pending, owned.total),
            (socket.received, socket.sent),
        )
    };
    let nettop = "\
,interface,state,bytes_in,bytes_out,
2.1.357.73761,,,1174,2148,
tcp4 192.168.3.79:51461<->160.79.104.10:443,en0,Established,1024,2048,
tcp4 100.64.0.1:56510<->192.0.2.1:80,utun4,SynSent,0,0,
tcp4 127.0.0.1:51000<->127.0.0.1:8080,lo0,Established,9999,9999,
tcp4 192.168.3.79:55500<->184.193.43.18:443,en0,TimeWait,150,100,
tcp4 *:8080<->*:*,lo0,Listen,0,0,
Slack Helper.47365,,,600,700,
tcp4 192.168.3.79:56431<->184.193.43.18:443,en0,CloseWait,100,100,
udp4 *:5353<->*:*,en0,,500,600,
";
    assert_eq!(
        summary(
            parse_nettop(nettop),
            73761,
            "tcp4 192.168.3.79:51461<->160.79.104.10:443"
        ),
        ((1, 3), (1, 2), (1024, 2048))
    );
    let ss = "\
ESTAB 0 0 192.168.1.10:52344 160.79.104.10:443 users:((\"claude\",pid=1234,fd=14))\n\t cubic bytes_sent:4000 bytes_acked:3900 bytes_received:9000
SYN-SENT 0 1 192.168.1.10:52350 192.0.2.1:80 users:((\"claude\",pid=1234,fd=15))
ESTAB 0 0 [::ffff:127.0.0.1]:50000 127.0.0.1%lo:8080 users:((\"claude\",pid=1234,fd=10))
ESTAB 0 0 192.168.1.10:52360 1.1.1.1:443
LISTEN 0 128 0.0.0.0:8080 0.0.0.0:* users:((\"claude\",pid=1234,fd=8))
";
    assert_eq!(
        summary(parse_ss(ss), 1234, "192.168.1.10:52344<->160.79.104.10:443"),
        ((1, 3), (1, 2), (9000, 4000))
    );
    let args: Vec<_> = [
        "/usr/bin/node",
        "--port=3000",
        "http_proxy=http://secret@proxy",
        "TOKEN=abc",
    ]
    .into_iter()
    .map(std::ffi::OsString::from)
    .collect();
    assert_eq!(format_command(&args).as_deref(), Some("node --port=3000"));
}

#[test]
fn chat_parsers_and_base64_handle_all_protocols() {
    use chat::{
        AdapterState, ChatEvent, Protocol, ReadLine, decode_base64, parse_line, read_bounded_line,
        tail_utf8,
    };
    use serde_json::json;

    assert_eq!(
        decode_base64("aGVs bG8A\nd29ybGT/").unwrap(),
        b"hello\x00world\xff"
    );
    assert!(
        decode_base64("abc").is_err()
            && decode_base64("ab=c").is_err()
            && decode_base64("AA==AAAA").is_err()
    );
    assert_eq!(tail_utf8("ééé", 3), "é");

    let huge = format!("{}\nnext\n", "x".repeat(chat::MAX_CHAT_LINE_BYTES + 32));
    let (mut reader, mut buf) = (std::io::BufReader::new(huge.as_bytes()), Vec::new());
    assert_eq!(
        read_bounded_line(&mut reader, &mut buf).unwrap(),
        ReadLine::TooLong
    );
    assert_eq!(
        read_bounded_line(&mut reader, &mut buf).unwrap(),
        ReadLine::Line
    );
    assert_eq!(buf, b"next\n");

    let mut claude = AdapterState::default();
    let (ev, _, _) = parse_line(
        Protocol::Claude,
        &mut claude,
        &json!({"type":"control_response","response":{"request_id":"lite-init","subtype":"success","response":{"current_permission_mode":"auto","models":[{"value":"opus","resolvedModel":"claude-opus-5-6","displayName":"Opus 5.6","supportedEffortLevels":["low","high"]},{"value":"fable","displayName":"Fable 5.2","supportedEffortLevels":["low","high","max"]},{"value":"claude-haiku-4-5","displayName":"Haiku 4.5"}]}}}),
    );
    assert!(
        matches!(ev.as_slice(), [ChatEvent::Ready { models, current_model, modes, current_mode, .. }] if current_model.is_none() && models[1].label == "Fable 5.2" && models[1].efforts == ["low", "high", "max"] && models[2].efforts.is_empty() && modes.len() == 5 && current_mode.as_deref() == Some("auto"))
    );
    assert!(
        matches!(parse_line(Protocol::Claude, &mut claude, &json!({"type":"system","subtype":"init","model":"claude-opus-5-6","permissionMode":"plan"})).0.as_slice(), [ChatEvent::Ready { current_model, current_mode, .. }] if current_model.as_deref() == Some("opus") && current_mode.as_deref() == Some("auto"))
    );
    assert!(
        matches!(parse_line(Protocol::Claude, &mut claude, &json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}})).0.as_slice(), [ChatEvent::Tool { id, status: "running", .. }] if id == "t1")
    );
    assert!(
        matches!(parse_line(Protocol::Claude, &mut claude, &json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Grep","input":{"pattern":"foo"}}]}})).0.as_slice(), [ChatEvent::Tool { title, .. }] if title == "Grep: foo")
    );
    assert!(
        matches!(parse_line(Protocol::Claude, &mut claude, &json!({"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"rm x"}}})).0.as_slice(), [ChatEvent::Approval { request_id, .. }] if request_id == "r1")
    );
    let (ev, _, sid) = parse_line(
        Protocol::Claude,
        &mut claude,
        &json!({"type":"result","session_id":"s-1","is_error":false}),
    );
    assert_eq!(sid.as_deref(), Some("s-1"));
    assert!(matches!(
        ev.as_slice(),
        [ChatEvent::TurnDone { error: None }]
    ));

    let mut codex = AdapterState::default();
    codex.cwd = PathBuf::from("/tmp/repo");
    codex.launch_mode = Some("read-only".into());
    let replies = parse_line(Protocol::Codex, &mut codex, &json!({"id":1})).1;
    assert_eq!(replies.len(), 3);
    assert_eq!(replies[2]["params"]["sandbox"], "read-only");
    assert!(parse_line(Protocol::Codex, &mut codex, &json!({"id":2,"result":{"data":[{"id":"gpt-6","displayName":"GPT-6","supportedReasoningEfforts":[{"reasoningEffort":"high"}],"defaultReasoningEffort":"high"}]}})).0.is_empty());
    let (ev, _, tid) = parse_line(
        Protocol::Codex,
        &mut codex,
        &json!({"id":3,"result":{"thread":{"id":"th-1"},"model":"gpt-6","approvalPolicy":"never","sandbox":{"type":"workspaceWrite"}}}),
    );
    assert_eq!(tid.as_deref(), Some("th-1"));
    assert!(
        matches!(ev.as_slice(), [ChatEvent::Ready { models, modes, current_mode, .. }] if models[0].id == "gpt-6" && modes.len() == 4 && current_mode.as_deref() == Some("full-auto"))
    );
    assert!(
        matches!(parse_line(Protocol::Codex, &mut codex, &json!({"method":"item/agentMessage/delta","params":{"delta":"hi"}})).0.as_slice(), [ChatEvent::Delta { kind: "text", text }] if text == "hi")
    );
    assert!(
        matches!(parse_line(Protocol::Codex, &mut codex, &json!({"method":"item/reasoning/summaryTextDelta","params":{"delta":"a"}})).0.as_slice(), [ChatEvent::Delta { kind: "thinking", text }] if text == "a")
    );
    assert!(
        matches!(parse_line(Protocol::Codex, &mut codex, &json!({"method":"item/reasoning/summaryPartAdded","params":{"summaryIndex":1}})).0.as_slice(), [ChatEvent::Delta { kind: "thinking", text }] if text == "\n\n")
    );
    assert!(
        parse_line(
            Protocol::Codex,
            &mut codex,
            &json!({"method":"item/started","params":{"item":{"type":"reasoning","id":"r1"}}})
        )
        .0
        .is_empty()
    );
    assert!(
        matches!(parse_line(Protocol::Codex, &mut codex, &json!({"method":"item/completed","params":{"item":{"type":"reasoning","id":"r1","summary":["step 1","step 2"]}}})).0.as_slice(), [ChatEvent::Delta { kind: "thinking", text }] if text == "step 1\n\nstep 2")
    );
    assert!(
        matches!(parse_line(Protocol::Codex, &mut codex, &json!({"method":"item/started","params":{"item":{"type":"commandExecution","id":"c1","command":"/bin/zsh -lc 'ls -la'"}}})).0.as_slice(), [ChatEvent::Tool { title, status: "running", .. }] if title == "Shell: ls -la")
    );
    assert!(
        matches!(parse_line(Protocol::Codex, &mut codex, &json!({"method":"item/started","params":{"item":{"type":"commandExecution","id":"c2","command":"/usr/bin/grep -c foo src/main.rs"}}})).0.as_slice(), [ChatEvent::Tool { title, .. }] if title == "/usr/bin/grep -c foo src/main.rs")
    );
    assert!(
        matches!(parse_line(Protocol::Codex, &mut codex, &json!({"method":"item/completed","params":{"item":{"type":"webSearch","id":"w1","query":"rust serde","status":"completed"}}})).0.as_slice(), [ChatEvent::Tool { title, status: "done", .. }] if title == "Web search: rust serde")
    );
    assert!(
        matches!(parse_line(Protocol::Codex, &mut AdapterState::default(), &json!({"id":4,"error":{"message":"auth failed"}})).0.as_slice(), [ChatEvent::TurnDone { error: Some(msg) }] if msg == "auth failed")
    );

    let mut acp = AdapterState::default();
    acp.cwd = PathBuf::from("/tmp/repo");
    assert_eq!(
        parse_line(Protocol::Acp, &mut acp, &json!({"id":1})).1[0]["method"],
        "session/new"
    );
    let (ev, _, sid) = parse_line(
        Protocol::Acp,
        &mut acp,
        &json!({"id":2,"result":{"sessionId":"acp-1","models":{"currentModelId":"m1","availableModels":[{"modelId":"m1","name":"Model 1"}]},"modes":{"currentModeId":"auto","availableModes":[{"id":"default","name":"Default"},{"id":"auto","name":"Auto"}]},"configOptions":[{"id":"thought_level","currentValue":"medium","options":[{"value":"low"},{"value":"medium"}]}]}}),
    );
    assert_eq!(sid.as_deref(), Some("acp-1"));
    assert!(
        matches!(ev.as_slice(), [ChatEvent::Ready { models, modes, current_mode, .. }] if models[0].efforts == ["low", "medium"] && modes.len() == 2 && current_mode.as_deref() == Some("auto"))
    );
    assert!(!acp.model_uses_config && !acp.mode_uses_config);
    assert!(
        matches!(parse_line(Protocol::Acp, &mut acp, &json!({"id":7,"method":"session/request_permission","params":{"toolCall":{"title":"Run ls"},"options":[{"optionId":"y","kind":"allow_once"},{"optionId":"n","kind":"reject_once"}]}})).0.as_slice(), [ChatEvent::Approval { request_id, .. }] if request_id == "7")
    );
    assert!(
        matches!(parse_line(Protocol::Acp, &mut acp, &json!({"method":"session/update","params":{"update":{"sessionUpdate":"tool_call_content_chunk","toolCallId":"tc1","content":{"type":"diff","patch":{"text":"+line"}}}}})).0.as_slice(), [ChatEvent::Tool { id, output, append: true, .. }] if id == "tc1" && output.as_deref() == Some("+line"))
    );
    assert!(
        matches!(parse_line(Protocol::Acp, &mut acp, &json!({"method":"session/update","params":{"update":{"sessionUpdate":"tool_call_content_chunk","toolCallId":"tc1","content":{"type":"image","data":"AAAA","mimeType":"image/png"}}}})).0.as_slice(), [ChatEvent::Image { .. }])
    );
    assert!(
        matches!(parse_line(Protocol::Acp, &mut AdapterState::default(), &json!({"id":4,"error":{"message":"quota exceeded"}})).0.as_slice(), [ChatEvent::TurnDone { error: Some(msg) }] if msg == "quota exceeded")
    );
}

#[cfg(not(windows))]
#[test]
fn chat_sessions_start_send_approve_cancel_and_stop() {
    use chat::{ChatImageInput, ChatLaunch, ChatSessions};
    use std::sync::mpsc;

    let workspace = Workspace::new("chat");
    let handle = workspace.handle();
    let start = |agent: &str| {
        let sid = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = mpsc::channel::<serde_json::Value>();
        let channel = tauri::ipc::Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(text) = body
                && let Ok(event) = serde_json::from_str::<serde_json::Value>(&text)
            {
                let _ = tx.send(event);
            }
            Ok(())
        });
        let launch = ChatLaunch {
            session_id: sid.clone(),
            root_id: "root".into(),
            cwd: path_text(&workspace.root),
            provider_session_id: None,
            agent: agent.into(),
            provider: None,
            account: None,
            model: None,
            reasoning_effort: None,
            permission_mode: None,
            flags: None,
            resume: false,
        };
        block_on(chat::start_chat(handle.clone(), channel, launch)).unwrap();
        (sid, rx)
    };
    let wait = |rx: &mpsc::Receiver<serde_json::Value>, kind: &str| loop {
        let ev = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        if ev["type"] == kind {
            return ev;
        }
    };

    // Claude: live default model + Fable 5.2, pids, approval, cancel, and stop
    let (cid, rx) = start("claude");
    let ready = wait(&rx, "ready");
    assert_eq!(ready["currentModel"], "default");
    assert_eq!(ready["currentMode"], "auto");
    assert!(
        ready["models"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["label"] == "Fable 5.2")
    );
    assert!(chat::session_pids(&handle).iter().any(|(id, _)| id == &cid));
    block_on(chat::chat_send(
        handle.clone(),
        cid.clone(),
        "hello".into(),
        vec![],
        None,
        None,
        None,
    ))
    .unwrap();
    assert_eq!(wait(&rx, "delta")["text"], "hi");
    let approval = wait(&rx, "approval");
    block_on(chat::chat_approve(
        handle.clone(),
        cid.clone(),
        approval["requestId"].as_str().unwrap().into(),
        true,
    ))
    .unwrap();
    assert!(wait(&rx, "turnDone")["error"].is_null());
    block_on(chat::chat_cancel(handle.clone(), cid.clone())).unwrap();
    assert!(wait(&rx, "turnDone")["error"].is_null());
    chat::stop_session(&handle.state::<ChatSessions>(), &cid).unwrap();
    wait(&rx, "exit");

    // Codex: hidden model filtered, base64 image written to chat-images and removed on stop
    let (xid, rx) = start("codex");
    let ready = wait(&rx, "ready");
    assert_eq!(ready["models"].as_array().unwrap().len(), 1);
    assert_eq!(ready["models"][0]["id"], "gpt-6");
    let img = ChatImageInput {
        name: "shot.png".into(),
        mime_type: "image/png".into(),
        data_base64: "iVBORw0KGgo=".into(),
    };
    block_on(chat::chat_send(
        handle.clone(),
        xid.clone(),
        "look".into(),
        vec![img],
        None,
        None,
        None,
    ))
    .unwrap();
    assert_eq!(wait(&rx, "delta")["text"], "ok");
    assert!(wait(&rx, "turnDone")["error"].is_null());
    let images_dir = workspace.data().join("chat-images");
    assert!(fs::read_dir(&images_dir).unwrap().next().is_some());
    chat::stop_session(&handle.state::<ChatSessions>(), &xid).unwrap();
    assert!(fs::read_dir(&images_dir).unwrap().next().is_none());

    // Agy ACP: configOptions models preferred, model/effort/mode switch via set_config_option
    let (aid, rx) = start("gemini");
    let ready = wait(&rx, "ready");
    assert_eq!(ready["currentModel"], "gemini-4-neon");
    assert_eq!(ready["models"].as_array().unwrap().len(), 2);
    assert_eq!(
        ready["models"][0]["efforts"],
        serde_json::json!(["low", "high"])
    );
    block_on(chat::chat_send(
        handle.clone(),
        aid.clone(),
        "hi".into(),
        vec![],
        Some("gemini-4-carbon".into()),
        Some("low".into()),
        Some("plan".into()),
    ))
    .unwrap();
    assert_eq!(wait(&rx, "delta")["text"], "yo");
    assert!(wait(&rx, "turnDone")["error"].is_null());
    let calls = fs::read_to_string(home().path.join("acp-calls")).unwrap();
    assert!(
        calls.contains(r#""configId":"model""#)
            && calls.contains(r#""configId":"thought_level""#)
            && calls.contains(r#""configId":"mode""#)
    );
    chat::stop_session(&handle.state::<ChatSessions>(), &aid).unwrap();
}
