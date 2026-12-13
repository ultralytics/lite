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
        serde_json::from_str(&antigravity_settings("title command", true)).unwrap();
    assert_eq!(settings["modelProvider"], "gemini");
    assert_eq!(settings["title"]["command"], "title command");
    let account: serde_json::Value =
        serde_json::from_str(&antigravity_settings("title command", false)).unwrap();
    assert!(account.get("modelProvider").is_none());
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
    for agent in ["claude", "codex"] {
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

// Stands in for the CLI it is named after: it answers what Lite asks a CLI, and a session it runs prints
// its arguments and the homes and keys it was given, then waits for a line so the PTY delivers all of it.
#[cfg(not(windows))]
const FAKE_CLI: &str = r##"#!/bin/sh
name=${0##*/}
case "$name $*" in
*" --version")
    [ -e "$HOME/broken-$name" ] && { echo "$name cannot start" >&2; exit 1; }
    echo "$name 1.2.3" ;;
"claude auth status --json")
    echo '{"loggedIn":true,"email":"lite@example.com","subscriptionType":"team","orgName":"Ultralytics"}' ;;
"claude agents --json")
    echo '[{"kind":"background","pid":1,"sessionId":"0b1c0000-0000-4000-8000-00000000000b"}]' ;;
"claude -p "*) cat > /dev/null ;;
"codex app-server --listen unix://"*)
    ln -s "$HOME/.codex/app-server-control/app-server-control.sock" "${3#unix://}" && exec sleep 60 ;;
"codex debug models --bundled")
    echo '{"models":[{"slug":"gpt-5.5","display_name":"GPT-5.5","visibility":"list","shell_type":"default"}]}' ;;
"kimi provider list") echo "moonshot  type=kimi  source=config" ;;
"npm install -g @openai/codex@latest") touch "$HOME/broken-codex" ;;
"npm install -g "*) rm -f "$HOME/broken-codex" ;;
"brew upgrade "* | "agy update" | "gh auth status") ;;
"gh api graphql "*issueOrPullRequest*)
    echo '{"data":{"q0":{"issueOrPullRequest":{"__typename":"PullRequest","title":"Fix","state":"MERGED","isDraft":false,"mergedAt":"2026-01-02","updatedAt":"2026-01-03","additions":3,"deletions":1,"headRefName":"fix","isCrossRepository":false}},"q1":{"issueOrPullRequest":{"__typename":"Issue","title":"Bug","state":"OPEN","createdAt":"2026-01-01"}},"q2":null,"q3":null},"errors":[{"type":"NOT_FOUND","path":["q2"]}]}' ;;
"gh api graphql "*q=fail*) echo "API rate limit exceeded" >&2; exit 1 ;;
"gh api graphql "*)
    echo '{"data":{"viewer":{"repositories":{"nodes":[{"name":"lite","owner":{"login":"ultralytics"},"isPrivate":false,"pushedAt":"2026-01-01","primaryLanguage":{"name":"Rust","color":"#dea584"}},{"name":"other","owner":{"login":"ultralytics"},"isPrivate":true}]}},"search":{"nodes":[{"name":"lite","owner":{"login":"ultralytics"}}]}}}' ;;
"gh repo clone "*) git init -q "$4" && git -C "$4" remote add origin "https://github.com/$3" ;;
*)
    printf '%s' "$name"; printf ' [%s]' "$@"; echo
    env | grep -E '^[A-Z_]+_(HOME|DIR|KEY|PATH)=' | sort
    echo "ran $name"
    read -r _ ;;
esac
"##;

// A Codex thread the stand-in app server has saved, and another that shares all but its last digit.
#[cfg(not(windows))]
const CODEX_THREAD: &str = "5f0c6d2e-0000-4000-8000-000000000001";

// Every test runs Lite in one stand-in home, so no developer's sign-ins, settings or CLIs reach a test
// and nothing a test writes lands in a real home. The home's shell profiles put stand-in CLIs first on
// the login shell's PATH, where Lite looks for them, and a stand-in Codex app server listens where Lite
// expects the shared one. The path stays short because a Unix socket's path is limited.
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
        #[cfg(target_os = "linux")]
        let real = std::env::home_dir().unwrap();
        let tmp = fs::canonicalize("/tmp").unwrap();
        // A test process cannot remove its home when it ends, so the next one removes those it outlived.
        for entry in fs::read_dir(&tmp).unwrap().flatten() {
            if let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_prefix("lite-home-"))
                && !Command::new("kill")
                    .args(["-0", pid])
                    .stderr(Stdio::null())
                    .status()
                    .unwrap()
                    .success()
            {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        let path = tmp.join(format!("lite-home-{}", std::process::id()));
        // Homebrew links Kimi from its cellar, so `brew upgrade` is how Lite updates it.
        let (bin, cellar) = (path.join("bin"), path.join("Cellar/kimi/1.2.3/bin"));
        fs::create_dir_all(&cellar).unwrap();
        fs::create_dir_all(&bin).unwrap();
        for directory in [&bin, &cellar] {
            fs::write(directory.join("cli"), FAKE_CLI).unwrap();
            fs::set_permissions(directory.join("cli"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        symlink(cellar.join("cli"), bin.join("kimi")).unwrap();
        for name in ["claude", "codex", "agy", "qwen", "gh", "npm", "brew"] {
            symlink("cli", bin.join(name)).unwrap();
        }
        let profile = format!("export PATH={}:\"$PATH\"\n", posix_quote(&path_text(&bin)));
        for name in [".profile", ".bashrc", ".zshrc"] {
            fs::write(path.join(name), &profile).unwrap();
        }
        // SAFETY: set once, before any test reads Lite's PATH or a provider home.
        unsafe {
            std::env::set_var("HOME", &path);
            for variable in [
                "CLAUDE_CONFIG_DIR",
                "CODEX_HOME",
                "KIMI_CODE_HOME",
                "QWEN_HOME",
            ] {
                std::env::remove_var(variable);
            }
        }
        refresh_user_path();

        let socket = path.join(".codex/app-server-control/app-server-control.sock");
        fs::create_dir_all(socket.parent().unwrap()).unwrap();
        let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
        let thread_path = path.join("thread.jsonl");
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let thread_path = thread_path.clone();
                thread::spawn(move || {
                    let Ok(mut socket) = tungstenite::accept(stream) else {
                        return;
                    };
                    while let Ok(message) = socket.read() {
                        let Ok(request) = serde_json::from_str::<serde_json::Value>(
                            message.to_text().unwrap_or_default(),
                        ) else {
                            continue;
                        };
                        let Some(id) = request["id"].as_u64() else {
                            continue;
                        };
                        let mut reply = codex_reply(&request, &thread_path);
                        reply["id"] = id.into();
                        if socket.send(Message::text(reply.to_string())).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        Home {
            path,
            #[cfg(target_os = "linux")]
            real,
        }
    })
}

#[cfg(not(windows))]
fn write_home(relative: &str, contents: &str) {
    let path = home().path.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

// What the stand-in Codex app server answers: a ChatGPT sign-in with its limits, and saved threads.
#[cfg(not(windows))]
fn codex_reply(request: &serde_json::Value, thread_path: &Path) -> serde_json::Value {
    use serde_json::json;
    let params = &request["params"];
    let later = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600;
    let result = match request["method"].as_str().unwrap_or_default() {
        "thread/read" if params["threadId"] == CODEX_THREAD => json!({ "thread": {
            "model": "gpt-5.5", "reasoningEffort": "high", "source": "cli", "path": path_text(thread_path)
        } }),
        "thread/read" => {
            return json!({ "error": { "code": -32600, "message": format!("thread not loaded: {}", params["threadId"].as_str().unwrap()) } });
        }
        "thread/list" if params["cursor"].is_null() => {
            json!({ "data": [{ "id": CODEX_THREAD, "createdAt": 1 }], "nextCursor": "2" })
        }
        "thread/list" => {
            json!({ "data": [{ "id": CODEX_THREAD.replace("01", "02") }], "nextCursor": null })
        }
        "account/read" => json!({ "account": {
            "type": "chatgpt", "email": "lite@example.com", "planType": "pro", "workspaceName": "Ultralytics"
        } }),
        "account/rateLimits/read" => json!({
            "rateLimitsByLimitId": {
                "codex": {
                    "primary": { "usedPercent": 10.0, "windowDurationMins": 300, "resetsAt": later },
                    "secondary": { "usedPercent": 40.0, "windowDurationMins": 10080, "resetsAt": later }
                },
                "model": { "limitName": "GPT-5.5", "primary": { "usedPercent": 5.0, "windowDurationMins": 90 }, "secondary": null }
            },
            "rateLimitResetCredits": { "availableCount": 2, "credits": [
                { "status": "available" }, { "status": "used", "expiresAt": 5 }, { "status": "available", "expiresAt": 20 }
            ] }
        }),
        "account/usage/read" => json!({ "summary": { "lifetimeTokens": 1234 } }),
        _ => json!({}),
    };
    json!({ "result": result })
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

    // A clicked link to a text file opens in Lite's editor, by relative, file: or home path. A remote
    // workspace resolves its links on its host.
    roots().0.lock().unwrap().insert(
        "remote".into(),
        WorkspaceRoot::Ssh(SshRoot {
            host: "server".into(),
            path: "/srv/".into(),
        }),
    );
    let open = |url: &str, root: Option<&str>| {
        block_on(open_url(
            url.into(),
            root.map(Into::into),
            workspace.handle(),
        ))
    };
    write_home("notes.md", "notes");
    let opened = |url: &str| open(url, Some("root")).unwrap().unwrap();
    assert_eq!(opened("c.txt"), workspace.path("c.txt"));
    assert_eq!(
        opened(&format!("file://{}", workspace.path("A.txt"))),
        workspace.path("A.txt")
    );
    assert_eq!(
        opened("~/notes.md"),
        path_text(&home().path.join("notes.md"))
    );
    for (url, root) in [
        ("missing.txt", Some("root")),
        ("file://elsewhere/x", Some("root")),
        ("c.txt", None),
        ("~/notes.md", Some("remote")),
    ] {
        assert!(open(url, root).is_err(), "{url}");
    }
    assert_eq!(
        open("src/a.rs", Some("remote")),
        Ok(Some("/srv/src/a.rs".into()))
    );
    assert_eq!(
        open("/etc/hosts", Some("remote")),
        Ok(Some("/etc/hosts".into()))
    );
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
    // Claude names its conversation in a file per process, and that transcript reports the context.
    let transcript = uuid::Uuid::new_v4().to_string();
    write_home(
        &format!(".claude/projects/lite/{transcript}.jsonl"),
        "{\"type\":\"assistant\",\"message\":{\"model\":\"claude-fable\",\"usage\":{\"input_tokens\":100,\"output_tokens\":20}}}\n",
    );
    let agent = workspace.base.join("claude");
    fs::write(
        &agent,
        format!("#!/bin/sh\nmkdir -p \"$HOME/.claude/sessions\"\nprintf '{{\"sessionId\":\"{transcript}\"}}' > \"$HOME/.claude/sessions/$$.json\"\nsh -c 'printf \"wor%s\" king; read line'\nprintf 'don%s' e\n"),
    )
    .unwrap();
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!block_on(agent_shells(sessions(), id.clone())).unwrap());
    workspace.type_text(&id, &format!("{}\r", posix_quote(&path_text(&agent))));
    second.wait_for("working");
    assert!(block_on(agent_shells(sessions(), id.clone())).unwrap());
    watch_shell_agent(workspace.handle(), sessions(), id.clone(), "claude".into()).unwrap();
    assert_eq!(next(&agents)["agent"], "claude");
    let usage = read_usage(
        workspace.handle(),
        workspace.app.state(),
        "claude".into(),
        None,
        None,
        id.clone(),
        None,
    );
    let usage = block_on(usage).unwrap().unwrap();
    assert_eq!(
        (usage.model.as_deref(), usage.context_tokens),
        (Some("claude-fable"), Some(120))
    );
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
    stop_session(sessions(), id.clone()).unwrap();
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
    let directory = usage_directory(workspace.app.handle(), Some(&account)).unwrap();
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
    let snapshot = |input: serde_json::Value, path: PathBuf| {
        write_usage_snapshot(&input, &path_text(&path), true).unwrap()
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

    // Antigravity's quota is named by model family and stays out of Claude's merge
    let quota = snapshot(
        serde_json::json!({ "quota": {
            "gemini-5h": { "remaining_fraction": 0.75, "reset_in_seconds": 60 },
            "3p-weekly": { "remaining_fraction": 0.5 },
            "gemini-argon-wtu-weekly": { "remaining_fraction": 1.0 },
            "off-5h": { "remaining_fraction": 0.1, "disabled": true }
        } }),
        workspace.base.join("gemini.json"),
    );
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
    // whether the conversation exists. A named account first gets its own home on the host.
    let exits = workspace.events("pty-exit");
    let launches = [
        ("shell", None),
        ("claude", None),
        ("codex", None),
        ("claude", Some("work")),
        ("codex", Some("work")),
        ("gemini", None),
        ("kimi", None),
        ("qwen", None),
    ];
    for (agent, account) in launches {
        let (session, output) = (uuid::Uuid::new_v4().to_string(), Received::default());
        let run = format!("{agent}-{}", account.unwrap_or("default"));
        let mut launch = workspace.launch(&session, &run, agent);
        (launch.root_id, launch.host, launch.resume) = (grant.id.clone(), Some(host.clone()), true);
        launch.account = account.map(Into::into);
        launch.provider_session_id = (agent == "kimi").then(|| session.clone());
        workspace.spawn(&output, launch).unwrap();
        if agent == "shell" {
            workspace.type_text(&session, "printf 're%s|' mote; pwd; exit\r");
            output.wait_for(&format!("remote|{}", path_text(&workspace.root)));
        }
        assert_eq!(next(&exits)["runId"], run.as_str());
        let executable = agent_executable(agent).unwrap_or(agent);
        assert!(
            agent == "shell" || output.text().contains(&format!("{executable}: not found")),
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
    for (agent, flags) in [
        ("claude", "--resume"),
        ("claude", "-rc"),
        ("codex", "-c tui={}"),
        ("codex", "--config=tui.terminal_title=[]"),
        ("codex", "resume"),
        ("codex", "-C /elsewhere"),
        ("qwen", "--yolo"),
        ("claude", "'unterminated"),
    ] {
        assert!(
            check_session_flags(agent.into(), flags.into()).is_err(),
            "{agent} {flags}"
        );
    }
    assert!(check_session_flags("qwen".into(), String::new()).is_ok());
}

// Sign-ins, availability and updates are each a CLI's own answer, asked here of the stand-in CLIs.
#[cfg(not(windows))]
#[test]
fn providers_report_sign_ins_and_update_through_their_own_installers() {
    let workspace = Workspace::new("providers");
    let app = || workspace.handle();
    let write = write_home;
    // Kimi signed in through a provider of its own configuration, Qwen through its OAuth file, Z.ai
    // through a Codex profile the user wrote, and a named Claude account cached its week.
    write(".kimi-code/config.toml", "");
    write(".qwen/oauth_creds.json", "{}");
    write(".codex/ZAI.config.toml", "");
    write(
        ".claude-work/.claude.json",
        r#"{"oauthAccount":{"accountUuid":"a"},"cachedUsageUtilization":{"accountUuid":"a","fetchedAtMs":1,
            "utilization":{"limits":[{"kind":"weekly_all","percent":64,"resets_at":"2999-01-01T00:00:00Z"}]}}}"#,
    );
    assert!(block_on(save_api_key(app(), "deepseek".into(), " ".into())).is_err());
    assert!(block_on(save_api_key(app(), "nobody".into(), "key".into())).is_err());
    block_on(save_api_key(
        app(),
        "deepseek".into(),
        "sk-deepseek-secret".into(),
    ))
    .unwrap();
    block_on(save_api_key(app(), "mimo".into(), "sk-mimo".into())).unwrap();
    block_on(delete_api_key(app(), "mimo".into())).unwrap();

    let accounts = HashMap::from([
        ("claude".to_owned(), vec!["work".to_owned()]),
        ("codex".to_owned(), vec!["work".to_owned()]),
    ]);
    let signed_in: HashMap<_, _> = block_on(provider_auth(app(), accounts))
        .unwrap()
        .into_iter()
        .map(|auth| {
            let auth = serde_json::to_value(auth).unwrap();
            let name = match auth["account"].as_str() {
                Some(account) => format!("{}:{account}", auth["name"].as_str().unwrap()),
                None => auth["name"].as_str().unwrap().to_owned(),
            };
            (name, auth)
        })
        .collect();
    let method = |name: &str| signed_in[name]["cliAuthMethod"].as_str();
    assert_eq!(
        signed_in["claude"]["identity"]["organization"],
        "Ultralytics"
    );
    assert_eq!(signed_in["claude:work"]["week"]["usedPercent"], 64.0);
    assert_eq!(signed_in["codex"]["identity"]["plan"], "pro");
    assert_eq!(signed_in["codex:work"]["week"]["usedPercent"], 40.0);
    assert_eq!(signed_in["deepseek"]["keyHint"], "sk-deepseek");
    for (name, expected) in [
        ("claude", Some("provider")),
        ("kimi", Some("provider")),
        ("qwen", Some("provider")),
        ("zai", Some("apiKey")),
        ("mimo", None),
        ("gemini", None),
    ] {
        assert_eq!(method(name), expected, "{name}");
    }
    let account = block_on(claude_account(app(), Some("work".into()))).unwrap();
    assert_eq!(account.unwrap().email.as_deref(), Some("lite@example.com"));

    let available = |agent: &str, provider: Option<&str>| {
        block_on(agent_availability(
            app(),
            agent.into(),
            provider.map(Into::into),
        ))
        .map(|availability| availability.available)
    };
    assert_eq!(available("shell", None), Ok(true));
    assert_eq!(available("claude", None), Ok(true));
    assert_eq!(available("codex", Some("zai")), Ok(true));
    assert_eq!(available("codex", Some("mimo")), Ok(false));
    assert!(available("unknown", None).is_err());

    // Each CLI updates through whoever installed it: Antigravity's own updater, Homebrew, or npm. A
    // release that cannot start is replaced by the version that ran before it.
    let install = |agent: &str| block_on(install_agent(app(), agent.into()));
    cancel_install(workspace.app.state()).unwrap();
    assert_eq!(install("gemini"), Ok(Some("agy 1.2.3".into())));
    assert_eq!(install("kimi"), Ok(Some("kimi 1.2.3".into())));
    assert_eq!(
        install("codex"),
        Err("The new codex could not start, so Lite reinstalled 1.2.3".into())
    );
    assert!(install("unknown").is_err());
    assert_eq!(block_on(prepare_github(app())), Ok(true));
}

// Each agent runs its own CLI in the real PTY with Lite's session, settings, homes and keys, resumes and
// forks only what its CLI saved, and reports usage from its own records.
#[cfg(not(windows))]
#[test]
fn agents_launch_resume_and_report_through_their_own_cli() {
    let workspace = Workspace::new("agents");
    let (app, home) = (|| workspace.handle(), &home().path);
    let provider_sessions = || workspace.app.state::<ProviderSessions>();
    let new_id = || uuid::Uuid::new_v4().to_string();
    // A session ends on its own once it is answered, which is quicker than stopping it
    let exits = workspace.events("pty-exit");
    let run = |launch: SessionLaunch| {
        let (output, id) = (Received::default(), launch.session_id.clone());
        workspace.spawn(&output, launch).unwrap();
        output.wait_for("ran ");
        workspace.type_text(&id, "\r");
        while next(&exits)["sessionId"] != id.as_str() {}
        output.text()
    };
    let launch = |session_id: &str, agent: &str, change: &dyn Fn(&mut SessionLaunch)| {
        let mut launch = workspace.launch(session_id, "run", agent);
        change(&mut launch);
        launch
    };
    write_home(".claude.json", r#"{"mcpServers":{}}"#);
    write_home(".claude/settings.json", "{}");
    write_home(".codex/config.toml", "model = \"gpt-5.5\"\n");
    write_home(".codex/ZAI.config.toml", "");
    block_on(save_api_key(app(), "deepseek".into(), "sk-deepseek".into())).unwrap();
    block_on(save_api_key(app(), "gemini".into(), "gemini-key".into())).unwrap();

    // Claude: a new conversation with Lite's settings, the prompt, then the user's flags
    let id = new_id();
    let text = run(launch(&id, "claude", &|launch| {
        launch.initial_prompt = Some("hello".into());
        launch.flags = Some("--model opus".into());
    }));
    assert!(
        text.contains(&format!("[--session-id] [{id}] [--settings]")),
        "{text}"
    );
    assert!(text.contains("[hello] [--model] [opus]"), "{text}");
    // A conversation with messages resumes, and one running in the background is opened bare
    let (saved, background) = (new_id(), "0b1c0000-0000-4000-8000-00000000000b");
    for conversation in [saved.as_str(), background] {
        write_home(
            &format!(".claude/projects/lite/{conversation}.jsonl"),
            "{\"type\":\"user\"}\n",
        );
    }
    let text = run(launch(&saved, "claude", &|launch| launch.resume = true));
    assert!(
        text.contains(&format!("[--resume] [{saved}] [--settings]")),
        "{text}"
    );
    let text = run(launch(&new_id(), "claude", &|launch| {
        (launch.resume, launch.provider_session_id) = (true, Some(background.into()));
    }));
    assert!(
        text.contains(&format!("[--resume] [{background}]\r\n")),
        "{text}"
    );
    // A named account signs in with a home of its own that shares the default's settings and MCP servers
    let text = run(launch(&new_id(), "claude", &|launch| {
        launch.account = Some("work".into())
    }));
    assert!(text.contains("[--mcp-config]"), "{text}");
    assert!(text.contains(&format!(
        "CLAUDE_CONFIG_DIR={}",
        path_text(&home.join(".claude-work"))
    )));
    assert!(home.join(".claude-work/settings.json").is_symlink());

    // Codex resumes a thread its app server saved and starts over from one it cannot find
    let codex = new_id();
    let text = run(launch(&codex, "codex", &|launch| {
        (launch.resume, launch.provider_session_id) = (true, Some(CODEX_THREAD.into()));
    }));
    assert!(
        text.contains(&format!("[resume] [{CODEX_THREAD}]")),
        "{text}"
    );
    assert!(text.contains("[--no-daemon]"), "{text}");
    let text = run(launch(&new_id(), "codex", &|launch| {
        (launch.resume, launch.provider_session_id) = (true, Some(new_id()));
    }));
    assert!(!text.contains("[resume]"), "{text}");
    // A key Lite holds defines its provider inline, with a catalog that adds the provider's models
    let text = run(launch(&new_id(), "codex", &|launch| {
        launch.provider = Some("deepseek".into());
        launch.model = Some("deepseek-v4-pro".into());
        launch.reasoning_effort = Some("max".into());
    }));
    for expected in [
        "[model_providers.deepseek.base_url=\"https://api.deepseek.com/\"]",
        "[model=\"deepseek-v4-pro\"]",
        "[model_reasoning_effort=\"max\"]",
        "DEEPSEEK_API_KEY=sk-deepseek",
    ] {
        assert!(text.contains(expected), "{expected} in {text}");
    }
    let catalog = fs::read_to_string(workspace.data().join("codex-models-deepseek.json")).unwrap();
    assert!(catalog.contains("gpt-5.5") && catalog.contains("deepseek-v4-pro"));
    let pickers = codex_pickers();
    assert!(
        pickers
            .iter()
            .any(|picker| picker.id == "deepseek" && picker.levels.contains(&"max"))
    );
    // A profile the user wrote owns its provider, and a level it does not offer falls back to high
    let text = run(launch(&new_id(), "codex", &|launch| {
        launch.provider = Some("zai".into());
        launch.model = Some("glm-5.3".into());
        launch.reasoning_effort = Some("unknown".into());
    }));
    assert!(
        text.contains("[--profile] [ZAI] [-c] [model=\"glm-5.3\"]"),
        "{text}"
    );
    assert!(text.contains("[model_reasoning_effort=\"high\"]"), "{text}");
    let text = run(launch(&new_id(), "codex", &|launch| {
        launch.account = Some("work".into())
    }));
    assert!(text.contains(&format!(
        "CODEX_HOME={}",
        path_text(&home.join(".codex-work"))
    )));
    assert!(
        text.contains(&format!("[--profile] [{ACCOUNT_PROFILE}]")),
        "{text}"
    );

    // Kimi's tab claims the session its directory gains, resumes it, and reports its context
    let (kimi, conversation) = (new_id(), new_id());
    let key = uuid::Uuid::new_v4().simple().to_string();
    write_home(
        ".kimi-code/workspaces.json",
        &serde_json::json!({ "workspaces": { &key: { "root": path_text(&workspace.root) } } })
            .to_string(),
    );
    write_home(
        &format!(".kimi-code/sessions/{key}/{conversation}/agents/main/wire.jsonl"),
        "{\"type\":\"llm.request\",\"model\":\"kimi-k3\",\"thinkingEffort\":\"high\"}\n{\"type\":\"usage.record\",\"usageScope\":\"turn\",\"usage\":{\"inputOther\":100,\"output\":20}}\n",
    );
    assert!(run(launch(&kimi, "kimi", &|_| {})).contains("kimi\r\n"));
    let claimed = Instant::now();
    while provider_sessions().0.lock().unwrap().get(&kimi) != Some(&conversation) {
        assert!(
            claimed.elapsed() < Duration::from_secs(10),
            "Kimi's session was never claimed"
        );
        thread::sleep(Duration::from_millis(10));
    }
    let text = run(launch(&kimi, "kimi", &|launch| launch.resume = true));
    assert!(
        text.contains(&format!("[--session] [{conversation}]")),
        "{text}"
    );

    // Qwen resumes the chat it saved; Antigravity reports through Lite's title command with the saved key
    let qwen = new_id();
    write_home(
        &format!(".qwen/projects/lite/chats/{qwen}.jsonl"),
        "{\"type\":\"assistant\",\"model\":\"qwen3\",\"usageMetadata\":{\"promptTokenCount\":500},\"contextWindowSize\":1000}\n",
    );
    let text = run(launch(&qwen, "qwen", &|launch| launch.resume = true));
    assert!(text.contains(&format!("[--resume] [{qwen}]")), "{text}");
    let text = run(launch(&new_id(), "gemini", &|_| {}));
    assert!(
        text.contains("\"modelProvider\":\"gemini\"") && text.contains("GEMINI_API_KEY=gemini-key")
    );
    assert!(text.contains("LITE_USAGE_PATH="), "{text}");

    // A sign-in runs the provider's own login, the shell's being GitHub's
    for (agent, account, expected) in [
        ("claude", None, "claude [auth] [login]"),
        ("shell", None, "gh [auth] [login]"),
        ("codex", Some("work"), "codex [login]"),
    ] {
        let text = run(launch(&new_id(), agent, &|launch| {
            launch.mode = Some("login".into());
            launch.account = account.map(Into::into);
        }));
        assert!(text.contains(expected), "{text}");
    }
    let refused = launch(&new_id(), "kimi", &|launch| {
        launch.account = Some("work".into())
    });
    assert!(workspace.spawn(&Received::default(), refused).is_err());

    // Usage comes from each CLI's own records; Codex's from its app server, with the thread's context
    write_home(
        "thread.jsonl",
        "{\"payload\":{\"type\":\"token_count\",\"info\":{\"last_token_usage\":{\"total_tokens\":62000},\"model_context_window\":112000}}}\n",
    );
    let usage = |agent: &str, provider: Option<&str>, id: &str| {
        let report = read_usage(
            app(),
            provider_sessions(),
            agent.into(),
            provider.map(Into::into),
            None,
            id.into(),
            None,
        );
        serde_json::to_value(block_on(report).unwrap()).unwrap()
    };
    let report = usage("codex", None, &codex);
    assert_eq!(
        (
            &report["model"],
            &report["reasoning"],
            &report["lifetimeTokens"],
            &report["contextUsedPercent"]
        ),
        (
            &"gpt-5.5".into(),
            &"high".into(),
            &1234.into(),
            &50.0.into()
        )
    );
    assert_eq!(report["identity"]["email"], "lite@example.com");
    assert_eq!(report["bankedResetExpiries"], serde_json::json!([20, null]));
    let windows: Vec<_> = report["windows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|window| window["label"].as_str().unwrap())
        .collect();
    assert_eq!(windows, ["5h", "Week", "GPT-5.5 · 90m"]);
    assert_eq!(usage("codex", Some("deepseek"), &codex)["model"], "gpt-5.5");
    assert!(usage("codex", Some("deepseek"), &new_id()).is_null());
    assert_eq!(usage("kimi", None, &kimi)["contextTokens"], 120);
    assert_eq!(usage("qwen", None, &qwen)["contextUsedPercent"], 50.0);

    // A Codex title names the thread a running tab shows, and a fork copies only a saved conversation
    update_provider_session(app().app_handle(), &provider_sessions(), &codex, None).unwrap();
    workspace
        .spawn(
            &Received::default(),
            workspace.launch(&codex, "run", "shell"),
        )
        .unwrap();
    let record = |title: &str| {
        block_on(record_codex_session(
            app(),
            codex.clone(),
            "run".into(),
            "root".into(),
            title.into(),
            None,
        ))
    };
    assert!(record("not a thread").is_err());
    assert!(
        record(&format!("{} | Working", &CODEX_THREAD[..35]))
            .unwrap_err()
            .contains("ambiguous")
    );
    record(&format!("{CODEX_THREAD} | Working")).unwrap();
    assert_eq!(
        provider_sessions()
            .0
            .lock()
            .unwrap()
            .get(&codex)
            .map(String::as_str),
        Some(CODEX_THREAD)
    );
    stop_session(workspace.sessions(), codex.clone()).unwrap();
    let fork = |id: &str, agent: &str| {
        block_on(fork_source(
            app(),
            id.into(),
            agent.into(),
            None,
            "root".into(),
        ))
    };
    assert_eq!(fork(&codex, "codex").as_deref(), Ok(CODEX_THREAD));
    assert_eq!(fork(&saved, "claude"), Ok(saved.clone()));
    assert!(fork(&new_id(), "codex").is_err());
    assert!(fork(&kimi, "kimi").is_err());
}

// GitHub answers through gh's own sign-in: the state of linked work, the user's repositories, and clones.
#[cfg(not(windows))]
#[test]
fn github_work_repositories_and_clones_come_through_gh() {
    let workspace = Workspace::new("github");
    let (app, roots) = (|| workspace.handle(), || workspace.roots());
    // One batch answers every link: a merged pull request, an open issue, an item GitHub says does not
    // exist, and one it could not answer, which stays as it was linked.
    let items = block_on(github_items(
        [
            "https://github.com/ultralytics/lite/pull/1",
            "https://github.com/Ultralytics/Lite/pull/1",
            "https://github.com/ultralytics/lite/issues/2",
            "https://github.com/ultralytics/gone/issues/3",
            "https://github.com/ultralytics/lite/issues/4",
            "https://github.com/ultralytics/lite/pull/05",
            "https://example.com/ultralytics/lite/pull/6",
        ]
        .map(Into::into)
        .to_vec(),
    ));
    let items: Vec<_> = items
        .into_iter()
        .map(|item| {
            let item = serde_json::to_value(item).unwrap();
            let text = |key: &str| item[key].as_str().map(str::to_owned);
            (
                text("url").unwrap(),
                text("state"),
                text("occurredAt"),
                text("headBranch"),
            )
        })
        .collect();
    let item = |url: &str, state: Option<&str>, at: Option<&str>, branch: Option<&str>| {
        let text = |value: Option<&str>| value.map(str::to_owned);
        (
            format!("https://github.com/ultralytics/lite/{url}"),
            text(state),
            text(at),
            text(branch),
        )
    };
    assert_eq!(
        items,
        [
            item("pull/1", Some("merged"), Some("2026-01-02"), Some("fix")),
            item("issues/2", Some("open"), Some("2026-01-01"), None),
            item("issues/4", None, None, None),
        ]
    );

    // The user's repositories are matched to the clones their sessions already ran in
    workspace.commit();
    workspace.git(&[
        "remote",
        "add",
        "origin",
        "https://github.com/ultralytics/lite.git",
    ]);
    let root = path_text(&workspace.root);
    let repositories = |query: &str| {
        let listed = block_on(github_repositories(app(), query.into(), vec![root.clone()]))?;
        assert!(listed.signed_in);
        Ok::<_, String>(
            listed
                .repositories
                .into_iter()
                .map(|repository| (repository.name, repository.local))
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        repositories(""),
        Ok(vec![
            ("lite".into(), Some(root.clone())),
            ("other".into(), None)
        ])
    );
    assert_eq!(
        repositories("ultralytics/li"),
        Ok(vec![("lite".into(), Some(root.clone()))])
    );
    assert_eq!(repositories("fail"), Err("API rate limit exceeded".into()));

    // A repository is cloned once into the repositories folder, and a folder holding anything else is
    // never adopted
    let prepare = |owner: &str, local: Option<&str>| {
        let name = if local.is_some() { "lite" } else { "clone-me" };
        block_on(prepare_repository(
            app(),
            roots(),
            owner.into(),
            name.into(),
            local.map(Into::into),
        ))
    };
    let path = |owner: &str| prepare(owner, None).map(|grant| grant.path);
    let clone = path_text(&home().path.join("lite/clone-me"));
    assert_eq!(path("ultralytics"), Ok(clone.clone()));
    assert_eq!(path("ultralytics"), Ok(clone));
    assert!(
        path("someone")
            .unwrap_err()
            .contains("not https://github.com/someone/clone-me")
    );
    let grant = prepare("ultralytics", Some(&root)).unwrap();
    assert_eq!(grant.path, root);

    // A session's clone catches up with its origin
    let origin = path_text(&workspace.base.join("origin.git"));
    command_output(
        Path::new("git"),
        &workspace.base,
        &["clone", "-q", "--bare", &root, &origin],
    )
    .unwrap();
    workspace.git(&["remote", "set-url", "origin", &origin]);
    block_on(refresh_repository(roots(), grant.id)).unwrap();
    assert_eq!(
        workspace.git(&["rev-parse", "--abbrev-ref", "origin/HEAD"]),
        "origin/main"
    );
}
