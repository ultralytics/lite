# AGENTS.md

## Core Principles (CRITICAL)

**Less is more. The simplest solution is the best solution.** The action hierarchy for every change: **Delete > Replace > Add**.

1. **Solve at the owner**: Put behavior in the code path that owns or observes it. For fixes, never guard a symptom with a staleness check, initialization flag, skip-first-call branch, or `try/except` around broken logic; relocate the trigger and delete the wrong path. For features, extend the existing owner rather than creating a parallel abstraction.
2. **Search and reuse first**: Search the whole repository before creating a feature, component, helper, workflow, or utility. Reuse or adapt what exists, consolidate in-scope duplication in the shared owner, and delete duplicate paths. Three similar lines beat a helper nobody else calls.
3. **Delete and modify existing code before creating new code**: Bugfixes are net-negative by default unless deletion and relocation are demonstrably impossible. A new file must first prove it cannot fit cleanly in an existing owner.
4. **Keep scope minimal**: Implement only the simplest complete solution. Avoid impossible-state handling, speculative flags, compatibility shims, policy scaffolding, and unrelated cleanup. Tests are out of scope by default — rely on existing coverage and focused validation; only an uncovered, high-risk regression path justifies minimal new test code.
5. **Ship zero-regression, production-ready changes**: Understand what you remove instead of retaining broken code as insurance. Remove unused imports, functions, types, files, and comments; run relevant cleanup checks; and thoroughly debug and validate the changed owner. Do not break existing features or workflows unless the PR intentionally removes them with evidence.

**Review gate:** for every addition, the reviewer decides whether deleting or changing existing code would have fixed the problem instead — if it would, that is a blocking finding. A missing or thin PR description is never itself a finding.

NEVER push to `main`. NEVER force push. Always start work in a new git worktree (`git worktree add`) on a feature branch and open a PR — never edit the primary checkout directly, it may hold in-flight work.

Repo-specific rules that sharpen these principles here:

- **Stay quiet**: no indexing, file watchers, telemetry, cloud service, or idle background work beyond the single release check a release build makes after launch. Read files, Git state, and provider usage only on explicit user interaction, sample Activity only while the sidebar Activity view, Activity dialog, or Usage tab is visible, and bound file and terminal memory.
- **Providers own their sign-in**: never read, copy, or proxy a CLI's credential store. A key the user hands to Lite is Lite's to keep — owner-only in the app data folder, handed to a session through the provider's environment variable, never written into provider configuration.
- **Launch through the user's PATH**: a launched app inherits a bare PATH and the PATH given to a child does not locate the program, so resolve provider CLIs against the login shell's PATH and run them by full path.
- **Platform behavior lives in Rust** and the interface stays platform-neutral, so macOS, Windows, and Linux share one codebase.
- **Use the generated components in `src/components/ui/`** rather than local lookalikes, and verify their Tailwind variants against the attributes Base UI actually emits — `data-orientation` is not `data-vertical`, and a wrong variant fails silently and reads as a styling mistake.
- **Preserve Lite’s visual defaults** unless explicitly asked to change them. Keep the 0.1.14 green, orange and red palette, the compact translucent toolbar floating inside the terminal, the Git and Usage selector colors and subtle borderless panels, and matching one-pixel sidebar dividers. Keep session search and its controls on one row whenever they fit.
- **Lazy-load terminal and file-rendering dependencies**, and measure startup bundle changes before accepting new UI libraries.
- **Keep the React contract camel-cased through Serde**, and remember every `Option` field arrives as `null` rather than as a missing key.

## PR Workflow

After opening a PR:

1. Wait for the automated PR review and auto-format commit from Ultralytics Actions (`format.yml`), then pull and address every finding.
2. Review the full diff in-session against the Core Principles, performance, and the review gate above, then batch the fixes into one commit and push. After each round of bot or human commits, pull and resume the same reviewer on `<last-reviewed-sha>..HEAD` plus anything that delta could have invalidated. Repeat until the local head matches the live head.
3. Hand off or merge only on a clean final pass: one cold full-diff review returning LGTM with no findings, on a head that is still live at merge time.
4. Never fight other commits: Ultralytics Actions pushes auto-format and header commits, and multiple users may work on the same PR. `git pull --rebase` before pushing; never reset or revert commits you did not author.
5. After the PR merges, clean up: remove local worktrees and branches for it, then `git checkout main && git pull`.

## Commands

```bash
bun install # applies the xterm patch; run before bun test
bun run tauri dev
bun run format # Biome --write
bun run check  # Biome lint, tsgo, knip
bun test       # one file: bun test tests/github-items.test.ts
cargo fmt --check --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml
bun run tauri build --debug --no-bundle
```

CI runs `check`, both test suites, `cargo fmt --check`, and the debug build on macOS, Windows, and Linux; verify every affected platform branch. Ultralytics Actions formats with Prettier, never Biome or `cargo fmt`. `bun run local` builds a separate Lite Dev app with its own data. Terminal/UI changes also need desktop validation with background sessions and alternate screens.

## Where to look

- Native commands, PTYs, provider launch/auth/SSH, files, Git, updater → `src-tauri/src/lib.rs` (`spawn_session`, `session_arguments`, `CODEX_PROVIDERS`); Rust tests → `src-tauri/src/tests.rs`.
- Session launch and resume → `src/App.tsx`; harness/provider registration → `src/types.ts`, `src/provider-auth.tsx`, `src/brand-icons.tsx` plus the native matches in `lib.rs`.
- Terminal → `src/terminal.tsx`; output/status → `src/output-store.ts`; files/Git → `src/inspector.tsx`.

## Conventions

- New features ship with a patch bump in the same PR: `version` in `src-tauri/Cargo.toml` and `src-tauri/Cargo.lock`. `publish.yml` releases when it changes on `main`.
- Register Tauri commands in `generate_handler!`, keep heavy work in `spawn_blocking`, match each Serde payload to its TypeScript interface, and cover both local and SSH launch paths. A command `tests.rs` calls (and every helper it passes the handle to) takes `AppHandle<R>` with `R: Runtime` for Tauri's mock runtime; the SSH test needs CI's `lite-test` alias.

## Pitfalls

- **xterm patch**: `patches/@xterm%2Fxterm@6.0.0.patch` edits `Viewport.ts`/`Buffer.ts`, the built `lib/xterm.mjs`, and points `main` at the ESM build for `bun test`. `@xterm/xterm` stays pinned to `6.0.0`; a bump means regenerating the patch (`bun patch`) and rerunning `tests/terminal-resize.test.ts`.
- **`tests/setup.ts` preload** (`bunfig.toml`) provides happy-dom, Tauri IPC from its `ipc` table, and loads every `src` module; a module that cannot load under Bun fails every test.
- **Output is a channel, not an event**: bytes arrive through the `Channel` passed to `spawn_session`; a later `spawn_session` for a live PTY reattaches instead of respawning, and `launch()` returns early when `runs.current` holds the session. Never route terminal bytes through `emit`.
- **OSC 6973** emitters in Rust (`capture_claude_status`, `spawn_session`'s `rebuild` mode) must match the `METADATA` regex in `output-store.ts` (pinned by "output activity" in `tests/github-items.test.ts`).
- **Codex resume depends on the title**: `CODEX_NOTIFICATION_ARGS` sets `tui.terminal_title=["session-id","thread","status","fast-mode"]`, which `receiveOutput` hands to `record_codex_session`; removing or reordering those args breaks resume.
- **WebKit repaints**: at a zoomed, fractional position WebKit misses the last row of a shrinking element and leaves a line behind, which Chromium never shows; the meter track in `progress.tsx` has its own layer (`will-change-transform`) for this. Reproduce such bugs in a WKWebView, changing one element per frame, since repaints that share a frame hide it.
- **`write_text_file`** refuses when disk bytes differ from `original` (a check, not a lock), so the editor must send its last loaded or saved contents (`FilesPanel` does); SSH uses `cmp -s`.
