// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

use super::*;
use std::ffi::OsStr;
use std::sync::atomic::AtomicUsize;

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
fn remove_entry_deletes_nonempty_directories() {
    let directory =
        std::env::temp_dir().join(format!("lite-delete-directory-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(directory.join("nested")).unwrap();
    fs::write(directory.join("nested/file.txt"), "delete").unwrap();

    remove_entry(&directory).unwrap();

    assert!(!directory.exists());
}

#[test]
fn scoped_entry_rejects_parent_segments() {
    let root = std::env::temp_dir().join(format!("lite-scoped-entry-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(root.join("child")).unwrap();
    let root = fs::canonicalize(root).unwrap();

    assert!(scoped_entry(&root, &path_text(&root.join("child/.."))).is_err());

    fs::remove_dir_all(root).unwrap();
}

#[cfg(not(windows))]
#[test]
fn git_changes_preserve_human_status_markers_in_filenames() {
    let root = std::env::temp_dir().join(format!("lite-git-status-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::write(root.join("sub/a -> b.ts"), "change").unwrap();
    fs::write(root.join("outside.txt"), "outside").unwrap();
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

    let (changes, truncated) = bounded_git_changes(
        Path::new("git"),
        &root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--",
            "sub",
        ],
    )
    .unwrap();
    fs::remove_dir_all(root).unwrap();

    assert!(!truncated);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].status, "??");
    assert_eq!(changes[0].path, "sub/a -> b.ts");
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

// A real Git repository in a temporary folder, granted to a mock app the way `use_directory` grants one.
// Not on Windows: a test binary built with Tauri's mock runtime exits there with STATUS_ENTRYPOINT_NOT_FOUND.
#[cfg(not(windows))]
struct Workspace {
    app: tauri::App<tauri::test::MockRuntime>,
    root: PathBuf,
}

#[cfg(not(windows))]
impl Workspace {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("lite-{name}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let app = tauri::test::mock_builder()
            .manage(Roots::default())
            .manage(FileBrowserSettings::default())
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        app.state::<Roots>()
            .0
            .lock()
            .unwrap()
            .insert("root".into(), WorkspaceRoot::Local(root.clone()));
        Self { app, root }
    }

    fn git(&self, args: &[&str]) -> String {
        let mut command = vec!["-c", "user.name=Lite", "-c", "user.email=lite@example.com"];
        command.extend_from_slice(args);
        command_output(Path::new("git"), &self.root, &command).unwrap()
    }

    fn path(&self, relative: &str) -> String {
        path_text(&self.root.join(relative))
    }
}

#[cfg(not(windows))]
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[cfg(not(windows))]
#[test]
fn git_commands_report_a_real_repository() {
    let workspace = Workspace::new("git-commands");
    let roots = || workspace.app.state::<Roots>();
    use tauri::async_runtime::block_on;
    // Outside a repository there is no status and no remote
    assert!(
        block_on(git_status(roots(), "root".into()))
            .unwrap()
            .is_none()
    );

    workspace.git(&["init", "-b", "main"]);
    fs::write(workspace.root.join("tracked.txt"), "one\ntwo\n").unwrap();
    fs::write(workspace.root.join(".gitignore"), "ignored.txt\n").unwrap();
    // Windows runners convert line endings by default, which would rewrite the committed text
    fs::write(workspace.root.join(".gitattributes"), "* -text\n").unwrap();
    workspace.git(&["add", "."]);
    workspace.git(&["commit", "-m", "First commit"]);
    workspace.git(&[
        "remote",
        "add",
        "origin",
        "git@github.com:ultralytics/lite.git",
    ]);
    fs::write(workspace.root.join("tracked.txt"), "one\nthree\nfour\n").unwrap();
    fs::create_dir_all(workspace.root.join("dir")).unwrap();
    fs::write(workspace.root.join("dir/new.txt"), "fresh\n").unwrap();
    fs::write(workspace.root.join("ignored.txt"), "hidden").unwrap();

    let status = serde_json::to_value(
        block_on(git_status(roots(), "root".into()))
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status["branch"], "main");
    assert_eq!(status["changesTruncated"], false);
    assert_eq!(
        status["changes"],
        serde_json::json!([
            { "status": " M", "path": "tracked.txt" },
            { "status": "??", "path": "dir/new.txt" },
        ])
    );
    assert_eq!(
        status["lineDiffs"]["tracked.txt"],
        serde_json::json!({ "additions": 2, "deletions": 1 })
    );
    assert_eq!(status["lastCommit"]["subject"], "First commit");
    assert_eq!(status["sync"]["upstream"], serde_json::Value::Null);

    assert_eq!(
        block_on(git_remote(roots(), "root".into())).unwrap(),
        Some("https://github.com/ultralytics/lite".into())
    );

    let tracked = block_on(git_diff(roots(), "root".into(), "tracked.txt".into())).unwrap();
    assert!(tracked.contains("-two") && tracked.contains("+three") && tracked.contains("+four"));
    let untracked = block_on(git_diff(roots(), "root".into(), "dir/new.txt".into())).unwrap();
    assert!(untracked.contains("+fresh"));
    assert!(block_on(git_diff(roots(), "root".into(), "../escape".into())).is_err());

    // The editor's baseline is the committed text; an ignored file has none to compare against
    let file = serde_json::to_value(
        block_on(read_text_file(
            roots(),
            "root".into(),
            workspace.path("tracked.txt"),
        ))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(file["contents"], "one\nthree\nfour\n");
    assert_eq!(file["baseline"], "one\ntwo\n");
    let ignored = serde_json::to_value(
        block_on(read_text_file(
            roots(),
            "root".into(),
            workspace.path("ignored.txt"),
        ))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(ignored["baseline"], serde_json::Value::Null);
    let fresh = serde_json::to_value(
        block_on(read_text_file(
            roots(),
            "root".into(),
            workspace.path("dir/new.txt"),
        ))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(fresh["baseline"], "");
}

#[cfg(not(windows))]
#[test]
fn file_commands_list_edit_and_delete_inside_the_granted_folder() {
    let workspace = Workspace::new("file-commands");
    let roots = || workspace.app.state::<Roots>();
    let settings = || workspace.app.state::<FileBrowserSettings>();
    use tauri::async_runtime::block_on;
    fs::create_dir_all(workspace.root.join("Docs")).unwrap();
    for name in ["b.txt", "A.txt", ".hidden", "c.txt"] {
        fs::write(workspace.root.join(name), name).unwrap();
    }

    // Folders first, then names without regard to case
    let names = |listing: &DirectoryListing| {
        listing
            .entries
            .iter()
            .map(|entry| entry.name.clone())
            .collect::<Vec<_>>()
    };
    let listing = block_on(list_directory(
        settings(),
        roots(),
        "root".into(),
        workspace.path(""),
        None,
    ))
    .unwrap();
    assert_eq!(
        names(&listing),
        ["Docs", ".hidden", "A.txt", "b.txt", "c.txt"]
    );
    assert!(listing.entries[0].is_directory);
    assert!(listing.next_cursor.is_none());

    settings().hide_hidden.store(true, Ordering::Relaxed);
    let after = DirectoryCursor {
        name: "A.txt".into(),
        path: workspace.path("A.txt"),
        is_directory: false,
    };
    let rest = block_on(list_directory(
        settings(),
        roots(),
        "root".into(),
        workspace.path(""),
        Some(after),
    ))
    .unwrap();
    assert_eq!(names(&rest), ["b.txt", "c.txt"]);
    let outside = std::env::temp_dir();
    assert!(
        block_on(list_directory(
            settings(),
            roots(),
            "root".into(),
            path_text(&outside),
            None
        ))
        .is_err()
    );

    // A save replaces the file only while it still holds what the editor loaded
    let file = workspace.path("b.txt");
    block_on(write_text_file(
        roots(),
        "root".into(),
        file.clone(),
        "edited".into(),
        "b.txt".into(),
    ))
    .unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "edited");
    let stale = block_on(write_text_file(
        roots(),
        "root".into(),
        file.clone(),
        "lost".into(),
        "b.txt".into(),
    ))
    .unwrap_err();
    assert!(stale.contains("changed on disk"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "edited");
    assert!(
        block_on(write_text_file(
            roots(),
            "root".into(),
            workspace.path("Docs"),
            "x".into(),
            String::new(),
        ))
        .is_err()
    );

    block_on(delete_entry(roots(), "root".into(), workspace.path("Docs"))).unwrap();
    block_on(delete_entry(roots(), "root".into(), file.clone())).unwrap();
    assert!(!workspace.root.join("Docs").exists() && !Path::new(&file).exists());
    assert!(block_on(delete_entry(roots(), "root".into(), "../x".into())).is_err());
    assert!(block_on(git_status(roots(), "missing".into())).is_err());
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
