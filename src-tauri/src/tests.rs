// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

use super::*;
use std::ffi::OsStr;
use std::sync::atomic::AtomicUsize;
#[cfg(not(windows))]
use tauri::Listener;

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
// The app keeps its data beside it, so nothing reaches the real app data folder. Worktrees land beside
// `root` too, inside `base`.
// Not on Windows: a test binary built with Tauri's mock runtime exits there with STATUS_ENTRYPOINT_NOT_FOUND.
#[cfg(not(windows))]
struct Workspace {
    app: tauri::App<tauri::test::MockRuntime>,
    base: PathBuf,
    root: PathBuf,
}

#[cfg(not(windows))]
impl Workspace {
    fn new(name: &str) -> Self {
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
            .build(context)
            .unwrap();
        app.state::<Roots>()
            .0
            .lock()
            .unwrap()
            .insert("root".into(), WorkspaceRoot::Local(root.clone()));
        Self { app, base, root }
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
}

#[cfg(not(windows))]
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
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

// Every path through a worktree's life that a session close or a restart takes, against a real repository.
#[cfg(not(windows))]
#[test]
fn worktrees_are_created_restored_and_removed_only_by_their_owner() {
    use tauri::async_runtime::block_on;
    let workspace = Workspace::new("worktrees");
    let app = || workspace.app.handle().clone();
    let roots = || workspace.app.state::<Roots>();
    workspace.git(&["init", "-b", "main"]);
    fs::write(workspace.root.join("file.txt"), "one\n").unwrap();
    workspace.git(&["add", "."]);
    workspace.git(&["commit", "-m", "First commit"]);
    let sibling = |index: u32| workspace.base.join(format!("root-worktree-{index}"));

    // The dialog's probe names the next free sibling before anything is granted
    let probe = block_on(directory_probe(app(), path_text(&workspace.root))).unwrap();
    let repository = probe.repository.unwrap();
    assert!(probe.exists && probe.is_directory);
    assert_eq!(repository.root, path_text(&workspace.root));
    assert_eq!(repository.branch, "lite/worktree-1");
    assert_eq!(repository.worktree, path_text(&sibling(1)));
    assert!(repository.remote.is_none());
    let missing = block_on(directory_probe(app(), path_text(&sibling(9)))).unwrap();
    assert!(!missing.exists && missing.repository.is_none());
    let plain = block_on(directory_probe(app(), path_text(&workspace.base))).unwrap();
    assert!(plain.is_directory && plain.repository.is_none());

    let grant = block_on(use_directory(app(), roots(), path_text(&workspace.root))).unwrap();
    assert_eq!(
        fs::read_to_string(workspace.data().join("last-directory")).unwrap(),
        path_text(&workspace.root)
    );
    let id = grant.id;
    let state = |id: &str| block_on(worktree_state(app(), roots(), id.into())).unwrap();
    assert!(!state(&id).recorded);

    assert!(
        block_on(create_worktree(
            app(),
            roots(),
            id.clone(),
            "bad..name".into(),
            false
        ))
        .is_err()
    );
    let created = block_on(create_worktree(
        app(),
        roots(),
        id.clone(),
        " ".into(),
        false,
    ))
    .unwrap();
    assert_eq!(created.id, id);
    assert_eq!(created.path, path_text(&sibling(1)));
    assert_eq!(
        fs::read_to_string(sibling(1).join("file.txt")).unwrap(),
        "one\n"
    );
    let clean = state(&id);
    assert!(clean.recorded && !clean.gone && !clean.force && !clean.damaged);
    assert_eq!(clean.branch, "lite/worktree-1");
    // The grant now points at the worktree, and the next probe skips the taken sibling
    assert_eq!(
        block_on(directory_probe(app(), path_text(&workspace.root)))
            .unwrap()
            .repository
            .unwrap()
            .branch,
        "lite/worktree-2"
    );

    // Force removal covers only the changes the confirmation saw
    fs::write(sibling(1).join("new.txt"), "agent work").unwrap();
    let dirty = state(&id);
    assert!(dirty.force && dirty.changes == 1);
    let refused = block_on(remove_worktree(app(), roots(), id.clone(), true, false)).unwrap_err();
    assert!(refused.contains("did not cover"), "{refused}");
    assert!(block_on(remove_worktree(app(), roots(), id.clone(), false, false)).is_err());
    block_on(remove_worktree(app(), roots(), id.clone(), true, true)).unwrap();
    assert!(!sibling(1).exists());
    assert!(
        workspace
            .git(&["branch", "--list", "lite/worktree-1"])
            .is_empty()
    );
    assert!(!state(&id).recorded);
    assert!(block_on(remove_worktree(app(), roots(), id.clone(), false, false)).is_err());

    // A folder deleted behind Lite's back is restored on its own branch once Git lets go of it
    let id = block_on(use_directory(app(), roots(), path_text(&workspace.root)))
        .unwrap()
        .id;
    let named = block_on(create_worktree(
        app(),
        roots(),
        id.clone(),
        "feature/x".into(),
        true,
    ))
    .unwrap();
    fs::write(Path::new(&named.path).join("kept.txt"), "kept").unwrap();
    workspace.git(&["-C", &named.path, "add", "kept.txt"]);
    workspace.git(&["-C", &named.path, "commit", "-m", "Agent commit"]);
    fs::remove_dir_all(&named.path).unwrap();
    let gone = state(&id);
    assert!(gone.gone && gone.branch == "feature/x");
    let registered = block_on(restore_worktree(app(), roots(), id.clone(), false))
        .err()
        .unwrap();
    assert!(registered.contains("still registers"), "{registered}");
    assert!(
        block_on(remove_worktree(app(), roots(), id.clone(), false, false))
            .unwrap_err()
            .contains("still registers")
    );
    workspace.git(&["worktree", "prune"]);
    let restored = block_on(restore_worktree(app(), roots(), id.clone(), false))
        .unwrap()
        .unwrap();
    assert_eq!(restored.path, named.path);
    assert_eq!(
        fs::read_to_string(Path::new(&named.path).join("kept.txt")).unwrap(),
        "kept"
    );
    assert!(
        block_on(restore_worktree(app(), roots(), id.clone(), true))
            .unwrap()
            .is_none()
    );
    let restarted = block_on(restore_worktree(app(), roots(), id.clone(), false))
        .unwrap()
        .unwrap();
    assert_eq!(restarted.path, named.path);
    let unknown = uuid::Uuid::new_v4().to_string();
    assert!(
        block_on(restore_worktree(app(), roots(), unknown, false))
            .unwrap()
            .is_none()
    );

    // Gone again and pruned: removal deletes the branch, agent commits included, and the record
    fs::remove_dir_all(&named.path).unwrap();
    workspace.git(&["worktree", "prune"]);
    block_on(remove_worktree(app(), roots(), id.clone(), false, false)).unwrap();
    assert!(workspace.git(&["branch", "--list", "feature/x"]).is_empty());
    assert!(!state(&id).recorded);

    // Keeping a worktree hands it to the user: Lite forgets it and never offers to delete it
    let id = block_on(use_directory(app(), roots(), path_text(&workspace.root)))
        .unwrap()
        .id;
    let kept = block_on(create_worktree(
        app(),
        roots(),
        id.clone(),
        String::new(),
        false,
    ))
    .unwrap();
    block_on(forget_worktree(app(), roots(), id.clone())).unwrap();
    assert!(!state(&id).recorded && Path::new(&kept.path).is_dir());
    assert!(block_on(remove_worktree(app(), roots(), id.clone(), true, true)).is_err());
    assert!(block_on(worktree_state(app(), roots(), "not-a-uuid".into())).is_err());
}

// An empty repository has no commit to start from, so the worktree starts an unborn branch that
// removal keeps, since nothing proves Lite made its commits.
#[cfg(not(windows))]
#[test]
fn worktrees_of_an_empty_repository_keep_their_unborn_branch() {
    use tauri::async_runtime::block_on;
    let workspace = Workspace::new("empty-worktrees");
    let app = || workspace.app.handle().clone();
    let roots = || workspace.app.state::<Roots>();
    workspace.git(&["init", "-b", "main"]);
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
    assert!(state.recorded && state.branch.is_empty());
    assert_eq!(state.path, created.path);
    block_on(remove_worktree(app(), roots(), id, false, false)).unwrap();
    assert!(!Path::new(&created.path).exists());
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
fn events(
    app: &tauri::App<tauri::test::MockRuntime>,
    name: &str,
) -> std::sync::mpsc::Receiver<serde_json::Value> {
    let (sender, receiver) = std::sync::mpsc::channel();
    app.listen(name, move |event| {
        let _ = sender.send(serde_json::from_str(event.payload()).unwrap());
    });
    receiver
}

#[cfg(not(windows))]
fn next_event(events: &std::sync::mpsc::Receiver<serde_json::Value>) -> serde_json::Value {
    events.recv_timeout(Duration::from_secs(20)).unwrap()
}

#[cfg(not(windows))]
impl Workspace {
    fn launch(
        &self,
        session_id: &str,
        run_id: &str,
        agent: &str,
        mode: Option<&str>,
    ) -> SessionLaunch {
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
            mode: mode.map(str::to_owned),
            initial_prompt: None,
            theme: Some("light".into()),
            resume: false,
            fork: None,
            cols: 80,
            rows: 24,
        }
    }

    fn spawn(&self, output: &Received, launch: SessionLaunch) -> Result<Option<String>, String> {
        tauri::async_runtime::block_on(spawn_session(
            self.app.handle().clone(),
            self.app.state::<Sessions>(),
            self.app.state::<Roots>(),
            self.app.state::<ProviderSessions>(),
            output.channel(),
            launch,
        ))
    }

    fn type_text(&self, session_id: &str, text: &str) {
        tauri::async_runtime::block_on(write_session(
            self.app.state::<Sessions>(),
            session_id.into(),
            text.as_bytes().to_vec(),
        ))
        .unwrap();
    }
}

// A shell session through the real PTY: typed input, output on the channel, resize, a page reload that
// reattaches to the running process, and the exit event naming the run that owns it.
#[cfg(not(windows))]
#[test]
fn shell_sessions_run_in_a_real_terminal_and_reattach_after_a_reload() {
    let workspace = Workspace::new("shell-session");
    let exits = events(&workspace.app, "pty-exit");
    let sessions = || workspace.app.state::<Sessions>();
    let id = uuid::Uuid::new_v4().to_string();
    let first = Received::default();
    assert_eq!(
        workspace.spawn(&first, workspace.launch(&id, "run-1", "shell", None)),
        Ok(None)
    );
    // The printed text differs from the typed text, so only the shell's own output matches
    workspace.type_text(&id, "printf '%s|%s|' \"$TERM\" \"$COLORFGBG\"; pwd\r");
    first.wait_for(&format!(
        "xterm-256color|0;15|{}",
        path_text(&workspace.root)
    ));
    acknowledge_output(sessions(), id.clone(), first.text().len());

    resize_session(sessions(), id.clone(), 100, 30).unwrap();
    workspace.type_text(&id, "stty size | sed 's/ /x/'\r");
    first.wait_for("30x100");
    assert!(resize_session(sessions(), "missing".into(), 1, 1).is_err());

    // A reload hands the page a new channel and run id; the process keeps running
    let second = Received::default();
    assert_eq!(
        workspace.spawn(&second, workspace.launch(&id, "run-2", "shell", None)),
        Ok(None)
    );
    workspace.type_text(&id, "printf 're%s' attached\r");
    second.wait_for("reattached");
    assert!(!first.text().contains("reattached"));
    assert!(!tauri::async_runtime::block_on(agent_shells(sessions(), id.clone())).unwrap());

    // Antigravity names its conversation through the title, which only the current run may record
    let conversation = uuid::Uuid::new_v4().to_string();
    let record = |run: &str| {
        record_antigravity_session(
            workspace.app.handle().clone(),
            sessions(),
            workspace.app.state::<ProviderSessions>(),
            id.clone(),
            run.into(),
            conversation.clone(),
        )
    };
    record("run-1").unwrap();
    assert!(
        workspace
            .app
            .state::<ProviderSessions>()
            .0
            .lock()
            .unwrap()
            .is_empty()
    );
    record("run-2").unwrap();
    assert_eq!(
        workspace.app.state::<ProviderSessions>().0.lock().unwrap()[&id],
        conversation
    );

    workspace.type_text(&id, "exit 3\r");
    let exit = next_event(&exits);
    assert_eq!(exit["sessionId"], id);
    assert_eq!(exit["runId"], "run-2");
    assert!(!sessions().0.lock().unwrap().contains_key(&id));
    assert!(
        tauri::async_runtime::block_on(write_session(sessions(), id.clone(), b"x".to_vec()))
            .is_err()
    );
    stop_session(sessions(), id).unwrap();
}

// The rebuild mode tells the page it finished through the private OSC 6973 marker, and a stopped
// session reports its exit like one that ended by itself.
#[cfg(not(windows))]
#[test]
fn rebuild_sessions_report_completion_and_stop_on_request() {
    let workspace = Workspace::new("rebuild-session");
    let exits = events(&workspace.app, "pty-exit");
    let id = uuid::Uuid::new_v4().to_string();
    let output = Received::default();
    // The folder is no Git checkout, so the pull fails at once and the marker follows
    workspace
        .spawn(
            &output,
            workspace.launch(&id, "rebuild", "shell", Some("rebuild")),
        )
        .unwrap();
    output.wait_for("\x1b]6973;lite-rebuild-finished\x07");
    stop_session(workspace.app.state::<Sessions>(), id.clone()).unwrap();
    assert_eq!(next_event(&exits)["runId"], "rebuild");
    assert!(
        !workspace
            .app
            .state::<Sessions>()
            .0
            .lock()
            .unwrap()
            .contains_key(&id)
    );

    // Launches that cannot be honored are refused before anything starts
    let mut launch = workspace.launch(&id, "run", "shell", None);
    launch.account = Some("work".into());
    assert!(workspace.spawn(&output, launch).is_err());
    let mut launch = workspace.launch(&id, "run", "shell", None);
    launch.host = Some("server".into());
    assert!(workspace.spawn(&output, launch).is_err());
    let mut launch = workspace.launch(&id, "run", "shell", None);
    launch.root_id = "not-a-grant".into();
    assert!(workspace.spawn(&output, launch).is_err());
    let mut launch = workspace.launch(&id, "run", "unknown", None);
    launch.flags = Some("'unterminated".into());
    assert!(workspace.spawn(&output, launch).is_err());
}

// An agent started from a shell session is noticed while it runs a command and reported gone when it
// exits. The agent here is a real script named `claude` that starts a `sh -c` the way a harness does.
#[cfg(not(windows))]
#[test]
fn shell_sessions_notice_an_agent_started_inside_them() {
    use std::os::unix::fs::PermissionsExt;
    let workspace = Workspace::new("shell-agent");
    let agents = events(&workspace.app, "shell-agent");
    let sessions = || workspace.app.state::<Sessions>();
    let agent = workspace.base.join("claude");
    fs::write(
        &agent,
        "#!/bin/sh\nsh -c 'printf \"wor%s\" king; read line'\nprintf 'don%s' e\n",
    )
    .unwrap();
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o755)).unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let output = Received::default();
    workspace
        .spawn(&output, workspace.launch(&id, "run", "shell", None))
        .unwrap();
    assert!(
        watch_shell_agent(
            workspace.app.handle().clone(),
            sessions(),
            id.clone(),
            "ls".into()
        )
        .is_err()
    );
    assert!(
        watch_shell_agent(
            workspace.app.handle().clone(),
            sessions(),
            "missing".into(),
            "claude".into()
        )
        .is_err()
    );

    workspace.type_text(&id, &format!("{}\r", posix_quote(&path_text(&agent))));
    output.wait_for("working");
    assert!(tauri::async_runtime::block_on(agent_shells(sessions(), id.clone())).unwrap());
    watch_shell_agent(
        workspace.app.handle().clone(),
        sessions(),
        id.clone(),
        "claude".into(),
    )
    .unwrap();
    let started = next_event(&agents);
    assert_eq!(started["sessionId"], id);
    assert_eq!(started["agent"], "claude");

    workspace.type_text(&id, "\r");
    output.wait_for("done");
    let ended = next_event(&agents);
    assert_eq!(ended["runId"], "run");
    assert_eq!(ended["agent"], serde_json::Value::Null);
    stop_session(sessions(), id).unwrap();
}

// Claude reports through files Lite names for the session: settings that point its status line and
// hooks back at Lite, and usage snapshots that `read_usage` merges across the account's sessions.
#[cfg(not(windows))]
#[test]
fn claude_usage_reaches_the_page_and_is_deleted_with_the_session() {
    use tauri::async_runtime::block_on;
    let workspace = Workspace::new("claude-usage");
    let app = || workspace.app.handle().clone();
    let provider_sessions = || workspace.app.state::<ProviderSessions>();
    let usage = |agent: &str, id: &str, host: Option<&str>| {
        block_on(read_usage(
            app(),
            provider_sessions(),
            agent.into(),
            None,
            None,
            id.into(),
            host.map(str::to_owned),
        ))
    };
    let id = uuid::Uuid::new_v4().to_string();
    let other = uuid::Uuid::new_v4().to_string();
    assert!(usage("claude", &id, None).unwrap().is_none());

    let settings = claude_settings(workspace.app.handle(), None, &id, "run").unwrap();
    let settings: serde_json::Value = serde_json::from_slice(&fs::read(settings).unwrap()).unwrap();
    let status = settings["statusLine"]["command"].as_str().unwrap();
    assert!(status.contains("--claude-statusline") && status.contains(&format!("usage-{id}.json")));
    assert!(
        settings["hooks"]["SubagentStart"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("--claude-activity")
    );
    assert!(workspace.data().join(format!("activity-{id}/run")).is_dir());

    // Another session's newer report supplies the account-wide limits; an expired one is dropped
    let future = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600;
    let snapshot = write_usage_snapshot(
        &serde_json::json!({
            "model": { "display_name": "Opus" },
            "effort": { "level": "high" },
            "context_window": {
                "total_input_tokens": 1200,
                "total_output_tokens": 300,
                "used_percentage": 42.0,
                "context_window_size": 200000
            },
            "cost": { "total_cost_usd": 0.25 },
            "rate_limits": { "five_hour": { "used_percentage": 10.0, "resets_at": 1 } }
        }),
        &path_text(&workspace.data().join(format!("usage-{id}.json"))),
    )
    .unwrap();
    assert_eq!(snapshot.context_tokens, Some(1500));
    write_usage_snapshot(
        &serde_json::json!({
            "thinking": { "enabled": false },
            "rate_limits": {
                "five_hour": { "used_percentage": 20.0, "resets_at": future },
                "seven_day": { "used_percentage": 30.0, "resets_at": future }
            }
        }),
        &path_text(&workspace.data().join(format!("usage-{other}.json"))),
    )
    .unwrap();
    let report = serde_json::to_value(usage("claude", &id, None).unwrap().unwrap()).unwrap();
    assert_eq!(report["model"], "Opus");
    assert_eq!(report["reasoning"], "high");
    assert_eq!(report["contextUsedPercent"], 42.0);
    assert_eq!(report["costUsd"], 0.25);
    assert_eq!(
        report["windows"],
        serde_json::json!([
            { "label": "5h", "usedPercent": 20.0, "resetsAt": future, "windowMinutes": 300 },
            { "label": "Week", "usedPercent": 30.0, "resetsAt": future, "windowMinutes": 10080 },
        ])
    );
    let other_report = usage("claude", &other, None).unwrap().unwrap();
    assert_eq!(other_report.reasoning.as_deref(), Some("off"));

    // Antigravity's quota carries no window length and stays out of Claude's merge
    let gemini = write_usage_snapshot(
        &serde_json::json!({
            "quota": {
                "gemini-5h": { "remaining_fraction": 0.75, "reset_in_seconds": 60 },
                "3p-weekly": { "remaining_fraction": 0.5 },
                "gemini-argon-wtu-weekly": { "remaining_fraction": 1.0 },
                "off-5h": { "remaining_fraction": 0.1, "disabled": true }
            }
        }),
        &path_text(&workspace.base.join("gemini.json")),
    )
    .unwrap();
    let labels: Vec<_> = gemini
        .windows
        .iter()
        .map(|window| window.label.as_str())
        .collect();
    assert_eq!(
        labels,
        [
            "Gemini argon · Week",
            "Gemini · 5h",
            "Claude and GPT · Week"
        ]
    );
    assert_eq!(gemini.windows[1].used_percent, 25.0);

    for agent in ["shell", "qwen", "kimi"] {
        assert!(usage(agent, &id, None).unwrap().is_none(), "{agent}");
    }
    assert!(usage("claude", &id, Some("server")).unwrap().is_none());
    assert!(usage("unknown", &id, None).is_err());

    // A session's provider id is its own: another tab cannot claim it, and it survives a restart
    let sessions = provider_sessions();
    assert!(
        update_provider_session(
            workspace.app.handle(),
            &sessions,
            &id,
            Some("thread-1".into())
        )
        .unwrap()
    );
    assert!(
        update_provider_session(
            workspace.app.handle(),
            &sessions,
            &id,
            Some("thread-1".into())
        )
        .unwrap()
    );
    assert!(
        !update_provider_session(
            workspace.app.handle(),
            &sessions,
            &other,
            Some("thread-1".into())
        )
        .unwrap()
    );
    assert!(
        update_provider_session(workspace.app.handle(), &sessions, &id, Some("../x".into()))
            .is_err()
    );
    assert!(update_provider_session(workspace.app.handle(), &sessions, "x", None).is_err());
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

    delete_session_data(app(), provider_sessions(), id.clone(), None).unwrap();
    assert!(!workspace.data().join(format!("claude-{id}.json")).exists());
    assert!(!workspace.data().join(format!("usage-{id}.json")).exists());
    assert!(!workspace.data().join(format!("activity-{id}")).exists());
    assert!(!provider_sessions().0.lock().unwrap().contains_key(&id));
    delete_session_data(app(), provider_sessions(), id, None).unwrap();
    assert!(delete_session_data(app(), provider_sessions(), "x".into(), None).is_err());
}

// Codex and Qwen keep each session's context in their own logs; only the newest complete report counts.
#[test]
fn codex_and_qwen_context_comes_from_the_newest_report() {
    let directory = std::env::temp_dir().join(format!("lite-context-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&directory).unwrap();
    let codex = directory.join("rollout.jsonl");
    let token_count = |total: u64| {
        serde_json::json!({ "type": "event_msg", "payload": { "type": "token_count", "info": {
            "last_token_usage": { "total_tokens": total }, "model_context_window": 112_000
        } } })
        .to_string()
    };
    fs::write(
        &codex,
        [
            token_count(5_000),
            token_count(62_000),
            "{\"token_count\": broken".into(),
        ]
        .join("\n"),
    )
    .unwrap();
    let context = codex_context(&codex).unwrap();
    assert_eq!(context.context_tokens, Some(62_000));
    assert_eq!(context.context_used_percent, Some(50.0));
    assert!(codex_context(&directory.join("missing.jsonl")).is_none());

    let qwen = directory.join("chat.jsonl");
    let assistant = |tokens: u64| {
        serde_json::json!({ "type": "assistant", "model": "qwen3-coder",
            "usageMetadata": { "promptTokenCount": tokens }, "contextWindowSize": 1000 })
        .to_string()
    };
    fs::write(
        &qwen,
        [assistant(100), assistant(250), "{\"type\":\"user\"}".into()].join("\n"),
    )
    .unwrap();
    let context = qwen_context(&qwen).unwrap();
    fs::remove_dir_all(directory).unwrap();
    assert_eq!(context.model.as_deref(), Some("qwen3-coder"));
    assert_eq!(context.context_used_percent, Some(25.0));
    assert_eq!(context.context_window, Some(1000));
}

// A real sshd on a free localhost port, running as the current user with its own host key. The client
// reaches it through the `lite-test` host alias CI writes to ~/.ssh/config (OpenSSH reads its config
// and keys from the account's home, not from anything a test can set), so without that alias the
// SSH tests skip. Linux only: Lite's remote scripts use GNU find and head.
#[cfg(target_os = "linux")]
struct Sshd {
    child: std::process::Child,
    host: String,
}

#[cfg(target_os = "linux")]
impl Sshd {
    fn start(directory: &Path) -> Option<Self> {
        let key = std::env::home_dir()?.join(".ssh/lite-test.pub");
        if !key.is_file() {
            eprintln!("skipped: needs the lite-test SSH alias that CI sets up");
            return None;
        }
        // Where the alias is set up the test must run, so a runner image without sshd fails it
        let sshd = Path::new("/usr/sbin/sshd");
        assert!(
            sshd.is_file(),
            "the lite-test SSH alias needs /usr/sbin/sshd"
        );
        fs::create_dir_all(directory).unwrap();
        let host_key = directory.join("host_key");
        assert!(
            Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-f"])
                .arg(&host_key)
                .status()
                .unwrap()
                .success()
        );
        fs::copy(key, directory.join("authorized_keys")).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let config = directory.join("sshd_config");
        fs::write(
            &config,
            format!(
                "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\nPidFile none\nStrictModes no\nUsePAM no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\n",
                path_text(&host_key),
                path_text(&directory.join("authorized_keys")),
            ),
        )
        .unwrap();
        let mut child = Command::new(sshd)
            .arg("-D")
            .arg("-e")
            .arg("-f")
            .arg(&config)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // sshd says when it listens; the rest of its log is drained so it never blocks on the pipe
        let mut log = BufReader::new(child.stderr.take().unwrap());
        let mut line = String::new();
        while !line.contains("Server listening") {
            line.clear();
            assert!(log.read_line(&mut line).unwrap() > 0, "sshd exited: {line}");
        }
        thread::spawn(move || std::io::copy(&mut log, &mut std::io::sink()));
        Some(Self {
            child,
            host: format!("ssh://lite-test:{port}"),
        })
    }
}

#[cfg(target_os = "linux")]
impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// The same folder, Git and session commands the local tests drive, through a real SSH connection.
#[cfg(target_os = "linux")]
#[test]
fn ssh_workspaces_browse_edit_and_run_sessions_over_a_real_connection() {
    use tauri::async_runtime::block_on;
    let workspace = Workspace::new("ssh");
    let Some(sshd) = Sshd::start(&workspace.base.join("sshd")) else {
        return;
    };
    let app = || workspace.app.handle().clone();
    let roots = || workspace.app.state::<Roots>();
    let settings = || workspace.app.state::<FileBrowserSettings>();
    workspace.git(&["init", "-b", "main"]);
    fs::write(workspace.root.join("tracked.txt"), "one\n").unwrap();
    workspace.git(&["add", "."]);
    workspace.git(&["commit", "-m", "First commit"]);
    workspace.git(&[
        "remote",
        "add",
        "origin",
        "git@github.com:ultralytics/lite.git",
    ]);
    fs::write(workspace.root.join("tracked.txt"), "two\n").unwrap();
    fs::create_dir_all(workspace.root.join("dir")).unwrap();
    fs::write(workspace.root.join("dir/new.txt"), "fresh\n").unwrap();

    assert!(
        block_on(use_ssh_directory(
            app(),
            roots(),
            sshd.host.clone(),
            " ".into()
        ))
        .is_err()
    );
    assert!(
        block_on(use_ssh_directory(
            app(),
            roots(),
            sshd.host.clone(),
            "~user".into()
        ))
        .is_err()
    );
    assert!(
        block_on(use_ssh_directory(
            app(),
            roots(),
            "-oProxyCommand=x".into(),
            "/".into()
        ))
        .is_err()
    );
    let grant = block_on(use_ssh_directory(
        app(),
        roots(),
        sshd.host.clone(),
        path_text(&workspace.root),
    ))
    .unwrap();
    assert_eq!(grant.path, path_text(&workspace.root));
    assert_eq!(grant.host.as_deref(), Some(sshd.host.as_str()));
    let id = grant.id;
    let path = |relative: &str| path_text(&workspace.root.join(relative));

    let listing = block_on(list_directory(
        settings(),
        roots(),
        id.clone(),
        path(""),
        None,
    ))
    .unwrap();
    let names: Vec<_> = listing
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(names, [".git", "dir", "tracked.txt"]);
    assert!(
        block_on(list_directory(
            settings(),
            roots(),
            id.clone(),
            "/etc".into(),
            None
        ))
        .is_err()
    );

    let status =
        serde_json::to_value(block_on(git_status(roots(), id.clone())).unwrap().unwrap()).unwrap();
    assert_eq!(status["branch"], "main");
    assert_eq!(
        status["changes"],
        serde_json::json!([
            { "status": " M", "path": "tracked.txt" },
            { "status": "??", "path": "dir/new.txt" },
        ])
    );
    assert_eq!(status["lastCommit"]["subject"], "First commit");
    assert_eq!(
        block_on(git_remote(roots(), id.clone()))
            .unwrap()
            .as_deref(),
        Some("https://github.com/ultralytics/lite")
    );
    let diff = block_on(git_diff(roots(), id.clone(), "tracked.txt".into())).unwrap();
    assert!(diff.contains("-one") && diff.contains("+two"));
    assert!(
        block_on(git_diff(roots(), id.clone(), "dir/new.txt".into()))
            .unwrap()
            .contains("+fresh")
    );

    let file = serde_json::to_value(
        block_on(read_text_file(roots(), id.clone(), path("tracked.txt"))).unwrap(),
    )
    .unwrap();
    assert_eq!(file["contents"], "two\n");
    assert_eq!(file["baseline"], "one\n");
    block_on(write_text_file(
        roots(),
        id.clone(),
        path("tracked.txt"),
        "three\n".into(),
        "two\n".into(),
    ))
    .unwrap();
    assert_eq!(
        fs::read_to_string(workspace.root.join("tracked.txt")).unwrap(),
        "three\n"
    );
    assert!(
        block_on(write_text_file(
            roots(),
            id.clone(),
            path("tracked.txt"),
            "lost".into(),
            "two\n".into()
        ))
        .unwrap_err()
        .contains("changed on disk")
    );
    block_on(delete_entry(roots(), id.clone(), path("dir"))).unwrap();
    assert!(!workspace.root.join("dir").exists());

    assert!(block_on(read_image_file(roots(), id.clone(), path("tracked.txt"))).is_ok());

    // A shell session runs over ssh -tt in the real PTY, in the granted folder
    let exits = events(&workspace.app, "pty-exit");
    let session = uuid::Uuid::new_v4().to_string();
    let output = Received::default();
    let mut launch = workspace.launch(&session, "remote", "shell", None);
    launch.root_id = id.clone();
    launch.host = Some(sshd.host.clone());
    workspace.spawn(&output, launch).unwrap();
    workspace.type_text(&session, "printf 're%s|' mote; pwd\r");
    output.wait_for(&format!("remote|{}", path_text(&workspace.root)));
    workspace.type_text(&session, "exit\r");
    assert_eq!(next_event(&exits)["runId"], "remote");

    // Agents launch on the host through its login shell. This host has no agent CLIs, so each launch
    // ends with the shell naming the program it could not find. A Claude resume first asks the host
    // whether the conversation exists, and starts a new one when it does not.
    for agent in ["claude", "codex"] {
        let session = uuid::Uuid::new_v4().to_string();
        let output = Received::default();
        let mut launch = workspace.launch(&session, agent, agent, None);
        launch.root_id = id.clone();
        launch.host = Some(sshd.host.clone());
        launch.resume = true;
        workspace.spawn(&output, launch).unwrap();
        assert_eq!(next_event(&exits)["runId"], agent);
        assert!(output.text().contains(agent), "{}", output.text());
    }

    let followed = block_on(follow_directory(app(), roots(), id.clone(), "/".into())).unwrap();
    assert_eq!(followed.path, "/");
}

// The font picker reads the system's real font files and keeps only monospaced families.
#[cfg(not(windows))]
#[test]
fn monospace_fonts_lists_only_monospaced_system_families() {
    let workspace = Workspace::new("fonts");
    let families =
        tauri::async_runtime::block_on(monospace_fonts(workspace.app.handle().clone())).unwrap();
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
    let mut sorted = families.clone();
    sorted.sort_by_key(|family| family.to_lowercase());
    assert_eq!(families, sorted);
}

// Grants and the hidden-files choice live in the app data folder, so they survive a restart.
#[cfg(not(windows))]
#[test]
fn folder_grants_and_settings_survive_a_restart() {
    use tauri::async_runtime::block_on;
    let workspace = Workspace::new("grants");
    let app = || workspace.app.handle().clone();
    let roots = || workspace.app.state::<Roots>();
    fs::create_dir_all(workspace.root.join("sub")).unwrap();
    assert!(default_directory(app(), roots(), None).unwrap().is_none());
    let grant = block_on(use_directory(
        app(),
        roots(),
        path_text(&workspace.root.join("new")),
    ))
    .unwrap();
    assert!(workspace.root.join("new").is_dir());
    let restarted = default_directory(app(), roots(), None).unwrap().unwrap();
    assert_eq!(restarted.path, grant.path);
    let typed = default_directory(app(), roots(), Some(path_text(&workspace.root)))
        .unwrap()
        .unwrap();
    assert_eq!(typed.path, path_text(&workspace.root));

    // A shell's cd moves its grant; the reloaded app sees the move and the revocation
    let moved = block_on(follow_directory(
        app(),
        roots(),
        grant.id.clone(),
        path_text(&workspace.root.join("sub")),
    ))
    .unwrap();
    assert_eq!(moved.id, grant.id);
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
            path_text(&workspace.root)
        ))
        .is_err()
    );
    assert!(
        block_on(use_directory(
            app(),
            roots(),
            path_text(&workspace.base.join("data/roots.json"))
        ))
        .is_err()
    );

    let settings = || workspace.app.state::<FileBrowserSettings>();
    set_hide_hidden_files(app(), settings(), true).unwrap();
    assert!(hide_hidden_files(settings()));
    assert!(
        load_file_browser_settings(workspace.app.handle())
            .hide_hidden
            .load(Ordering::Relaxed)
    );
    set_hide_hidden_files(app(), settings(), false).unwrap();
    assert!(
        !load_file_browser_settings(workspace.app.handle())
            .hide_hidden
            .load(Ordering::Relaxed)
    );

    let image = workspace.root.join("image.png");
    fs::write(&image, b"\x89PNG\r\n").unwrap();
    assert!(block_on(read_image_file(roots(), "root".into(), path_text(&image))).is_ok());
    assert!(
        block_on(read_image_file(
            roots(),
            "root".into(),
            path_text(&workspace.root.join("none.png"))
        ))
        .is_err()
    );
}
