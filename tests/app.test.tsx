// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

// High-level tests of the app tests/setup.ts mounts: real React and components, native commands answered at the
// Tauri IPC boundary. Each test is one flow a person walks; later flows continue from the state earlier ones left.

import { describe, expect, spyOn, test } from "bun:test";
import { Terminal } from "@xterm/xterm";
import { IS_MAC } from "../src/shortcuts";
import type { PermissionState } from "../src/types";
import { calls, ipc } from "./setup";

const settle = (ms = 0) => new Promise((resolve) => setTimeout(resolve, ms));
// Checked after every task the app queues, so a test waits no longer than the app takes
const waitFor = async <T,>(ready: () => T, what = "condition"): Promise<NonNullable<T>> => {
  for (const deadline = performance.now() + 3000; performance.now() < deadline; await settle()) {
    const value = ready();
    if (value) return value as NonNullable<T>;
  }
  throw new Error(`Timed out waiting for ${what}`);
};
// Lite paces some reads to once a second while an agent works. A test keeps every pace in proportion, its own
// output included, but runs the app's waits fifty times faster.
const hurry = async <T,>(run: () => Promise<T>) => {
  const later = window.setTimeout;
  window.setTimeout = ((handler: TimerHandler, ms = 0, ...rest: unknown[]) =>
    later(handler, ms / 50, ...rest)) as typeof window.setTimeout;
  try {
    return await run();
  } finally {
    window.setTimeout = later;
  }
};
const press = async (key: string, code: string, init: KeyboardEventInit = {}) => {
  (document.activeElement ?? document.body).dispatchEvent(
    new KeyboardEvent("keydown", { key, code, bubbles: true, ...init }),
  );
  await settle();
};
const keydown = (target: Element, key: string, init: KeyboardEventInit & { keyCode?: number } = {}) => {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init });
  if (init.keyCode) Object.defineProperty(event, "keyCode", { value: init.keyCode });
  target.dispatchEvent(event);
};
const mod = IS_MAC ? { metaKey: true } : { ctrlKey: true };
const palette = IS_MAC ? ["p", "KeyP", mod] : ["P", "KeyP", { ...mod, shiftKey: true }];
const button = (label: string) => document.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`);
const field = (label: string) => document.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`);
// Toasts are dialogs too, so a dialog here is anything else
const dialog = () => document.querySelector('[role="dialog"]:not([data-slot="toast"])');
const text = () => document.body.textContent ?? "";
const panel = () => document.querySelector('[role="tabpanel"]:not([hidden])')?.textContent ?? "";
const click = async (element: Element | null | undefined) => {
  (element as HTMLElement).click();
  await settle();
};
const byText = (label: string, selector = "button, [role=tab], [role=option]") =>
  [...document.querySelectorAll(selector)].find((element) => element.textContent?.trim() === label);
// Typed the way React hears it: the native value setter, then an input event
const type = async (input: HTMLInputElement, value: string) => {
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, value);
  input.dispatchEvent(new Event("input", { bubbles: true }));
  await settle();
};
const row = (id: string) => document.querySelector<HTMLElement>(`[data-slot="item"][data-context-session="${id}"]`);
// A button that is disabled while its session starts, or until its folder is probed; matched by its label's start
const enabled = (label: string) =>
  waitFor(() => document.querySelector<HTMLButtonElement>(`button[aria-label^="${label}"]:not(:disabled)`), label);
const menuItem = (label: string) =>
  [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find((item) => item.textContent?.includes(label));
// A right click, the way the system menu opens on the element under the pointer
const contextMenu = async (element: Element | null) => {
  await waitFor(() => !document.querySelector('[role="menu"]'), "the last menu to close");
  element?.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 2 }));
  await waitFor(() => document.querySelector('[role="menu"]'), "the context menu");
};
const recorded = (cmd: string, from: number) =>
  waitFor(() => calls.slice(from).find(([name]) => name === cmd)?.[1], cmd);
type Spawn = { output: { id: number }; launch: Record<string, unknown> & { sessionId: string; runId: string } };
const spawned = () => calls.findLast(([cmd]) => cmd === "spawn_session")?.[1] as Spawn | undefined;
// Bytes the PTY prints, delivered the way Rust sends them: in order through the session's output channel (the last
// one spawned unless given). With the text the terminal should then show, it resolves once that text is drawn.
const sent = new Map<number, number>();
const print = async (bytes: string, shows?: string, spawn = spawned()) => {
  const internals = (window as unknown as { __TAURI_INTERNALS__: { runCallback: (id: number, data: unknown) => void } })
    .__TAURI_INTERNALS__;
  const channel = spawn?.output.id ?? 0;
  sent.set(channel, (sent.get(channel) ?? -1) + 1);
  internals.runCallback(channel, { index: sent.get(channel), message: new TextEncoder().encode(bytes).buffer });
  if (shows)
    await waitFor(
      () => [...document.querySelectorAll(".xterm-rows")].some((rows) => rows.textContent?.includes(shows)),
      `"${shows}" in the terminal`,
    );
};
const written = (from: number) =>
  calls
    .slice(from)
    .filter(([cmd]) => cmd === "write_session")
    .map(([, args]) => new TextDecoder().decode(new Uint8Array(args.data as number[])))
    .join("");
// The terminal of the session in view; the others stay mounted, hidden
const pane = () => document.querySelector('[aria-hidden="false"] > [data-context-zoom]') as HTMLElement;
const terminalInput = () => pane()?.querySelector(".xterm-helper-textarea") as HTMLTextAreaElement;
const terminalFind = async () => {
  keydown(terminalInput(), "f", { ...mod, keyCode: 70 });
  return waitFor(() => pane().querySelector("input"), "the terminal find bar");
};
const matches = () => pane().querySelector("[aria-live]")?.textContent ?? "";

// What macOS reports to Lite, and coming back to the window, which is when Lite reads it again
const permit = (fullDiskAccess: PermissionState, notifications: PermissionState) => {
  ipc.permission_statuses = () => [
    { kind: "fullDiskAccess", state: fullDiskAccess },
    { kind: "notifications", state: notifications },
  ];
};
const refocus = async () => {
  window.dispatchEvent(new Event("focus"));
  await settle();
};
const onboarding = () => document.querySelector('section[aria-label="Set up Lite"]');
const reads = (cmd: string) => calls.filter(([name]) => name === cmd).length;

let shellId = "";
let claude: Spawn;
let worktreeId = "";

describe("app", () => {
  test("starts up, switches theme, and opens settings, a new session and the palette", async () => {
    for (const cmd of ["startup_ready", "local_repo", "permission_statuses"]) await recorded(cmd, 0);
    const dark = document.documentElement.classList.contains("dark");
    await click(button(dark ? "Switch to light mode" : "Switch to dark mode"));
    expect(document.documentElement.classList.contains("dark")).toBe(!dark);
    expect(localStorage.getItem("lite.theme")).toBe(dark ? "light" : "dark");
    await press(",", "Comma", mod);
    await waitFor(() => dialog()?.textContent?.includes("Repositories folder"), "Settings dialog");
    await press("Escape", "Escape");
    await click(button("New session"));
    for (const agent of ["Codex", "Claude Code", "Shell"]) expect(dialog()?.textContent).toContain(agent);
    expect(calls.map(([cmd]) => cmd)).toContain("agent_availability");
    await press("Escape", "Escape");
    await press(...(palette as [string, string, KeyboardEventInit]));
    expect(dialog()?.textContent).toContain("No sessions found");
    await press("Escape", "Escape");
    expect(dialog()).toBeNull();
  });

  test("a shell session starts in the chosen folder, prints, takes input, exits and resumes", async () => {
    await click(button("New session"));
    await click(byText("Local"));
    // A folder is ready once its probe answers; until then every agent row stays disabled
    await click(await enabled("Start Shell"));
    // The terminal loads lazily and fits its pane before the PTY is spawned
    const { launch } = await waitFor(spawned, "the session");
    shellId = launch.sessionId;
    expect(dialog()).toBeNull();
    expect(launch).toMatchObject({ agent: "shell", cwd: "/home/lite", resume: false });
    await print(
      "hello from the shell\r\n\x1b]0;build server\x07\x1b]7;file:///home/lite/repos/demo\x07",
      "hello from the shell",
    );
    await waitFor(
      () => text().includes("build server") && text().includes("/home/lite/repos/demo"),
      "title and folder",
    );
    // Lite's private OSC 6973 reports activity without printing anything
    await print("\x1b]6973;lite-working\x07");
    await waitFor(() => document.body.innerHTML.includes("Connected, working"), "the working status");
    expect(document.querySelector(".xterm-rows")?.textContent).not.toContain("lite-working");
    // Capitals are the keys xterm defers to keypress; Lite sends them itself, once and in order
    const from = calls.length;
    for (const key of "LS") keydown(terminalInput(), key, { shiftKey: true, keyCode: key.charCodeAt(0) });
    keydown(terminalInput(), "Enter", { keyCode: 13 });
    await waitFor(() => written(from) === "LS\r", "the typed command");
    const { emit } = await import("@tauri-apps/api/event");
    await emit("pty-exit", { sessionId: shellId, runId: launch.runId });
    await waitFor(() => text().includes("This session is not running"), "the exit notice");
    await click(byText("Resume session"));
    expect(spawned()?.launch).toMatchObject({ sessionId: shellId, agent: "shell", resume: true });
    expect(spawned()?.launch.runId).not.toBe(launch.runId);
  });

  test("the Git tab shows the changes, the pull requests the session printed, and a diff", async () => {
    ipc.git_status = () => ({
      branch: "main",
      worktree: "/home/lite",
      changes: [
        { status: "M", path: "src/app.ts" },
        { status: "??", path: "notes.md" },
      ],
      lineDiffs: { "src/app.ts": { additions: 3, deletions: 1 } },
      changesTruncated: false,
      sync: { upstream: "origin/main", ahead: 2, behind: 0 },
      lastCommit: { subject: "Add the app", committedAt: new Date().toISOString() },
    });
    ipc.github_items = ({ urls }) =>
      (urls as string[]).map((url) => {
        const pull = url.includes("/pull/");
        const checks = url.endsWith("/301")
          ? { passed: 8, failed: 1, pending: 1 }
          : { passed: 10, failed: 0, pending: 0 };
        return {
          url,
          title: pull ? "Speed up startup" : "Crash on resume",
          state: pull && !checks.failed ? "merged" : "open",
          occurredAt: new Date(Date.now() - 3600000).toISOString(),
          updatedAt: null,
          additions: pull ? 12 : null,
          deletions: pull ? 3 : null,
          headBranch: null,
          checks: pull ? checks : null,
        };
      });
    ipc.git_diff = ({ path }) =>
      `diff --git a/${path} b/${path}\n--- a/${path}\n+++ b/${path}\n@@ -1,2 +1,2 @@\n-old line\n+new line\n context\n`;
    const pull = "https://github.com/ultralytics/lite/pull/300";
    const from = calls.length;
    await print(`Opened ${pull} for https://github.com/ultralytics/lite/issues/12\r\n`, "issues/12");
    await click(button("Git"));
    await waitFor(() => panel().includes("Speed up startup"), "the pull request");
    expect(await recorded("github_items", from)).toMatchObject({ urls: expect.arrayContaining([pull]) });
    for (const shown of ["Uncommitted changes", "2 to push", "Crash on resume", "#300 · merged", "10/10", "1 open"])
      expect(panel()).toContain(shown);
    // A working agent redraws without pause, and a link it prints mid-turn still reaches the open panel
    await hurry(async () => {
      const working = setInterval(() => void print("\r"), 2);
      await print("https://github.com/ultralytics/lite/pull/301\r\n", "pull/301");
      await waitFor(
        () => panel().includes("#301 · opened") && panel().includes("8/10"),
        "the pull request printed mid-turn",
      );
      clearInterval(working);
    });
    // Answers outlive a visit to another tab, and checks still running are asked about again once theirs expire
    const lookups = () => calls.filter(([cmd]) => cmd === "github_items").length;
    const asked = lookups();
    await click(button("Usage"));
    await click(button("Git"));
    await settle(20);
    expect(lookups()).toBe(asked);
    const { now } = Date;
    Date.now = () => now() + 11_000;
    await click(button("Usage"));
    await click(button("Git"));
    await waitFor(() => lookups() > asked, "the expired answer to be asked for again");
    Date.now = now;
    expect(calls.findLast(([cmd]) => cmd === "github_items")?.[1]).toEqual({ urls: [pull.replace("300", "301")] });
    await click(button("Refresh"));
    await waitFor(() => lookups() > asked + 1, "Refresh to ask afresh");
    await click(document.querySelector(`button[data-context-url="${pull}"]`));
    expect(calls.findLast(([cmd]) => cmd === "open_url")?.[1]).toEqual({ url: pull });
    await click(button("View diff for src/app.ts"));
    await waitFor(() => text().includes("new line") && text().includes("old line"), "the diff");
    expect(calls.findLast(([cmd]) => cmd === "git_diff")?.[1]).toMatchObject({ path: "src/app.ts" });
  });

  test("the Files tab walks, reveals and deletes, previews Markdown links, and edits and saves a file", async () => {
    const root = "/home/lite/repos/demo";
    const listing = (names: string[]) =>
      names.map((name) => ({
        name: name.replace("/", ""),
        path: "",
        isDirectory: name.endsWith("/"),
        isSymlink: false,
      }));
    const tree: Record<string, ReturnType<typeof listing>> = {
      "": listing(["docs/", "README.md", "notes.md", "old.log"]),
      "/docs": listing(["guide/", "intro.md"]),
      "/docs/guide": listing(["setup.md"]),
    };
    ipc.list_directory = ({ path }) => {
      const at = String(path).slice(root.length);
      return {
        entries: (tree[at] ?? []).map((entry) => ({ ...entry, path: `${path}/${entry.name}` })),
        nextCursor: null,
      };
    };
    ipc.delete_entry = ({ path }) => {
      tree[""] = tree[""].filter((entry) => `${root}/${entry.name}` !== path);
    };
    const files: Record<string, { contents: string; baseline: string }> = {
      "README.md": {
        contents: "See [the guide](docs/intro.md) or [the site](https://example.com).\n\n```ts\nconst x = 1;\n```\n",
        baseline: "",
      },
      "docs/intro.md": { contents: "# Intro\n", baseline: "# Intro\n" },
      "notes.md": { contents: "# Notes\nfirst line\n", baseline: "# Notes\n" },
    };
    ipc.read_text_file = ({ path }) => files[String(path).slice(root.length + 1)];
    const fileRow = (name: string) => document.querySelector(`button[data-context-value="${root}/${name}"]`);
    await click(button("Files"));
    const from = calls.length;
    await contextMenu(await waitFor(() => fileRow("old.log"), "the listing"));
    await click(menuItem("Expand all"));
    await waitFor(() => fileRow("docs/guide/setup.md"), "the nested file");
    const listed = calls.slice(from).filter(([cmd]) => cmd === "list_directory");
    expect(listed.map(([, args]) => args.path)).toEqual([`${root}/docs`, `${root}/docs/guide`]);
    await click(fileRow("docs/guide"));
    expect(fileRow("docs/guide/setup.md")).toBeNull();
    await contextMenu(fileRow("old.log"));
    await click(menuItem("Open containing folder"));
    expect(await recorded("open_url", from)).toMatchObject({ url: `${root}/old.log`, reveal: true });
    await contextMenu(fileRow("old.log"));
    await click(menuItem("Delete file"));
    await click(await waitFor(() => byText("Delete File"), "the delete confirmation"));
    expect(await recorded("delete_entry", from)).toMatchObject({ path: `${root}/old.log` });
    await waitFor(() => !fileRow("old.log"), "the deleted row");

    await click(fileRow("README.md"));
    await click(await waitFor(() => byText("Preview", "[role=tab]"), "the Preview tab"));
    const link = (label: string) =>
      [...document.querySelectorAll(".markdown-viewer a")].find((anchor) => anchor.textContent === label);
    await click(await waitFor(() => link("the site"), "the web link"));
    expect(calls.findLast(([cmd]) => cmd === "open_url")?.[1]).toEqual({ url: "https://example.com" });
    expect(document.querySelector(".markdown-viewer .hljs")?.textContent).toBe("const x = 1;");
    await click(link("the guide"));
    expect(calls.findLast(([cmd]) => cmd === "read_text_file")?.[1]).toMatchObject({ path: `${root}/docs/intro.md` });

    await click(await waitFor(() => button("Back to files"), "the intro file"));
    await click(fileRow("notes.md"));
    const content = await waitFor(() => document.querySelector<HTMLElement>(".cm-content"), "the editor");
    await waitFor(() => content.textContent === "# Notesfirst line", "the file");
    // Typed the way CodeMirror applies a keystroke, then saved with the shortcut
    const { EditorView } = await import("@codemirror/view");
    const view = EditorView.findFromDOM(content) as InstanceType<typeof EditorView>;
    view.dispatch({ changes: { from: view.state.doc.length, insert: "second line\n" } });
    await press("s", "KeyS", mod);
    expect(await recorded("write_text_file", from)).toMatchObject({
      path: `${root}/notes.md`,
      contents: "# Notes\nfirst line\nsecond line\n",
      original: "# Notes\nfirst line\n",
    });
    content.focus();
    await press("f", "KeyF", mod);
    await type(await waitFor(() => field("Find in file"), "the find bar"), "line");
    const count = () => document.querySelector("search")?.textContent ?? "";
    await waitFor(() => count().includes("1 / 2"), "the match count");
    await press("Enter", "Enter");
    expect(count()).toContain("2 / 2");
    await click(button("Previous match"));
    expect(count()).toContain("1 / 2");
    await click(button("Replace"));
    await type(await waitFor(() => field("Replace with"), "the replace field"), "row");
    await click(byText("All"));
    expect(content.textContent).toBe("# Notesfirst rowsecond row");
    // The next save is checked against what the last one wrote
    const saved = () => calls.findLast(([cmd]) => cmd === "write_text_file")?.[1];
    await waitFor(() => saved()?.contents === "# Notes\nfirst row\nsecond row\n", "the replaced text saved");
    expect(saved()?.original).toBe("# Notes\nfirst line\nsecond line\n");
    await click(button("Close search"));
    expect(field("Find in file")).toBeNull();
  });

  test("the terminal finds output, zooms, and pastes images and dropped files", async () => {
    await print(`alpha beta\r\nalpha gamma\r\n${"padding\r\n".repeat(100)}end of history\r\n`, "end of history");
    const find = await terminalFind();
    await type(find, "alpha");
    await waitFor(() => matches().includes(" / 2"), "two matches");
    pane().querySelector<HTMLButtonElement>("[data-terminal-scroll-bottom]")?.click();
    const scroll = spyOn(Terminal.prototype, "scrollLines");
    try {
      await print("alpha live\r\n", "alpha live");
      await waitFor(() => matches().includes(" / 3"), "the live match to be counted");
      expect(scroll).not.toHaveBeenCalled();
    } finally {
      scroll.mockRestore();
    }
    keydown(find, "Enter");
    keydown(find, "ArrowUp");
    await click(button("Previous match"));
    await type(find, "");
    expect(matches()).toContain("0 / 0");
    keydown(find, "Escape");
    await waitFor(() => !find.isConnected, "the find bar to close");
    const size = () => Number(localStorage.getItem("lite.terminal.fontSize"));
    await contextMenu(pane());
    await click(menuItem("Zoom in"));
    const zoomed = size();
    await contextMenu(pane());
    await click(menuItem("Zoom out"));
    expect(size()).toBe(zoomed - 1);
    keydown(terminalInput(), "=", { ...mod, code: "Equal", keyCode: 187 });
    await waitFor(() => size() === zoomed, "a single keyboard zoom step");
    const from = calls.length;
    ipc.paste_clipboard = () => true;
    await contextMenu(pane());
    await click(menuItem("Paste"));
    await waitFor(() => written(from) === "\x16", "the image paste keystroke");
    ipc.quote_dropped_paths = ({ paths }) => (paths as string[]).map((path) => `'${path}'`).join(" ");
    const { emit } = await import("@tauri-apps/api/event");
    await emit("tauri://drag-drop", { paths: ["/home/lite/shot one.png"], position: { x: 0, y: 0 } });
    await waitFor(() => written(from).endsWith("'/home/lite/shot one.png'"), "the dropped path");
  });

  test("a session is renamed, copied, restarted, archived, restored, closed and brought back", async () => {
    const name = row(shellId)?.querySelector("[data-session-title]")?.textContent;
    await click(button(`Rename ${name}`));
    const input = await waitFor(() => field("Session name"), "the name field");
    await type(input, "  Release prep  ");
    keydown(input, "Enter");
    await waitFor(() => row(shellId)?.textContent?.includes("Release prep"), "the new name");
    await click(button("Rename Release prep"));
    const again = await waitFor(() => field("Session name"), "the name field");
    await type(again, "Discarded");
    keydown(again, "Escape");
    await waitFor(() => !field("Session name"), "the field to close");
    expect(row(shellId)?.textContent).toContain("Release prep");

    const from = calls.length;
    await contextMenu(row(shellId));
    expect(menuItem("Fork")).toBeUndefined();
    await click(menuItem("Copy path"));
    if (IS_MAC) expect(await recorded("write_clipboard", from)).toEqual({ text: "/home/lite/repos/demo" });
    else expect(await navigator.clipboard.readText()).toBe("/home/lite/repos/demo");
    await contextMenu(row(shellId));
    await click(menuItem("Restart"));
    expect(await recorded("stop_session", from)).toEqual({ sessionId: shellId });
    expect(((await recorded("spawn_session", from)) as Spawn).launch).toMatchObject({ resume: true });

    // A session that will not stop is reattached where it was, and says why
    ipc.stop_session = () => {
      throw new Error("process is stuck");
    };
    await click(await enabled("Archive Release prep"));
    await waitFor(() => text().includes("Session could not be archived: Error: process is stuck"), "the archive error");
    delete ipc.stop_session;
    let at = calls.length;
    await click(await enabled("Archive Release prep"));
    expect(await recorded("stop_session", at)).toEqual({ sessionId: shellId });
    await click(await waitFor(() => button("Archived, 1 session"), "the archive"));
    await waitFor(() => row(shellId)?.hasAttribute("data-archived"), "the archived row");
    await contextMenu(row(shellId));
    expect(menuItem("Restart")).toBeUndefined();
    await click(menuItem("Restore"));
    await waitFor(() => !row(shellId)?.hasAttribute("data-archived"), "the restored row");
    expect(((await recorded("spawn_session", at)) as Spawn).launch).toMatchObject({ sessionId: shellId, resume: true });

    at = calls.length;
    await click(await enabled("Close Release prep"));
    expect(await recorded("stop_session", at)).toEqual({ sessionId: shellId });
    await waitFor(() => !row(shellId), "the row to leave");
    await click(await waitFor(() => byText("Undo"), "the Undo toast"));
    await waitFor(() => row(shellId), "the row to return");
    expect(((await recorded("spawn_session", at)) as Spawn).launch).toMatchObject({ sessionId: shellId, resume: true });
    expect(calls.slice(at).map(([cmd]) => cmd)).not.toContain("delete_session_data");
  });

  test("the New session dialog installs an agent, clones a repository, starts in a worktree, and recovers from failures", async () => {
    const available = ipc.agent_availability;
    let installed = false;
    ipc.agent_availability = (args) =>
      args.agent === "claude" && !installed
        ? { available: false, installable: true, detail: "claude not found" }
        : args.agent === "gemini"
          ? { available: false, installable: false, detail: "Install Antigravity" }
          : available(args);
    ipc.install_agent = () => {
      installed = true;
      return "2.1.0";
    };
    const repository = (owner: string, name: string, local: string | null = null) => ({
      owner,
      name,
      private: local !== null,
      pushedAt: new Date(Date.now() - 86400000).toISOString(),
      language: "TypeScript",
      color: "#3178c6",
      local,
    });
    ipc.github_repositories = ({ query }) => ({
      signedIn: true,
      repositories: query
        ? [repository("ultralytics", "ultralytics")]
        : [repository("ultralytics", "lite"), repository("me", "notes", "/home/lite/repos/notes")],
    });
    const identity = { email: "dev@example.com", organization: "Ultralytics", plan: "team" };
    const week = { label: "Week", usedPercent: 93, resetsAt: null, windowMinutes: 10080 };
    ipc.provider_auth = () => [
      { name: "codex", account: null, keyHint: null, cliAuthMethod: "provider", identity, week },
    ];
    ipc.prepare_repository = ({ owner, name }) => ({
      id: `repo:${owner}/${name}`,
      path: `/home/lite/repos/${name}`,
      host: null,
    });
    ipc.create_worktree = ({ branch }) => ({ id: "worktree:1", path: `/home/lite/repos/lite-${branch}`, host: null });
    const repoRow = (name: string) =>
      [...document.querySelectorAll("[role=dialog] button[aria-pressed]")].find((item) =>
        item.textContent?.includes(name),
      );
    let from = calls.length;
    await click(button("New session"));
    await click(byText("GitHubGitHub", "[role=tab]"));
    await waitFor(
      () => ["dev@example.com", "93%"].every((part) => dialog()?.textContent?.includes(part)),
      "the sign-in and its week",
    );
    await click(await enabled("Install Claude Code"));
    expect(await recorded("install_agent", from)).toEqual({ agent: "claude" });
    await waitFor(
      () => text().includes("Claude Code installation complete") && !button("Install Claude Code"),
      "the install",
    );
    await click(byText("Set up"));
    expect(await recorded("open_setup_docs", from)).toMatchObject({ agent: "gemini" });
    ipc.agent_availability = available;
    // A new account is checked, picked, and the installed agent starts on it in a fresh clone
    // GitHub is searched once typing pauses, for repositories the user's own list does not hold
    const search = document.querySelector('input[placeholder^="Search your"]') as HTMLInputElement;
    await hurry(async () => {
      await type(search, "ultra");
      await waitFor(() => repoRow("ultralytics/ultralytics"), "the GitHub search results");
    });
    expect(calls.findLast(([cmd]) => cmd === "github_repositories")?.[1]).toMatchObject({ query: "ultra" });
    expect(repoRow("me/notes")).toBeUndefined();
    await type(search, "");
    await click(button("Claude Code account"));
    await click(await waitFor(() => menuItem("Add account"), "the account menu"));
    const login = ((await recorded("spawn_session", from)) as Spawn).launch;
    expect(login).toMatchObject({ agent: "claude", mode: "login", cwd: "", rootId: "" });
    expect(field("Account name")).toBeFalsy();
    const account = login.account;
    ipc.provider_auth = () => [
      { name: "codex", account: null, keyHint: null, cliAuthMethod: "provider", identity, week },
      { name: "claude", account, keyHint: null, cliAuthMethod: "provider", identity, week },
    ];
    const { emit } = await import("@tauri-apps/api/event");
    await emit("pty-exit", { sessionId: login.sessionId, runId: login.runId });
    await waitFor(() => localStorage.getItem("lite.newSession.claudeAccount.v1") === account, "the signed-in account");
    await waitFor(() => dialog() && !row(login.sessionId), "the dialog to replace the sign-in tab");
    from = calls.length;
    await click(await waitFor(() => repoRow("ultralytics/lite"), "the repositories"));
    // Enter should start the harness we just signed into, even with Shell saved as the default.
    const start = await enabled("Start Claude Code");
    start.form?.requestSubmit();
    expect(await recorded("prepare_repository", from)).toEqual({ owner: "ultralytics", name: "lite", local: null });
    claude = (await recorded("spawn_session", from)) as Spawn;
    expect(claude.launch).toMatchObject({
      agent: "claude",
      account,
      cwd: "/home/lite/repos/lite",
      resume: false,
    });
    await waitFor(() => !dialog(), "the dialog to close");

    from = calls.length;
    await click(button("New session"));
    await click(await waitFor(() => repoRow("ultralytics/lite"), "the repositories"));
    await click(await waitFor(() => document.querySelector("#new-worktree"), "the worktree switch"));
    await type(
      await waitFor(() => document.querySelector<HTMLInputElement>("#worktree-branch"), "the branch"),
      "fix-login",
    );
    await click(await enabled("Start Codex"));
    expect(await recorded("create_worktree", from)).toMatchObject({
      rootId: "repo:ultralytics/lite",
      branch: "fix-login",
      upstream: true,
    });
    expect(await recorded("refresh_repository", from)).toEqual({ rootId: "worktree:1" });
    const launch = ((await recorded("spawn_session", from)) as Spawn).launch;
    expect(launch).toMatchObject({ agent: "codex", cwd: "/home/lite/repos/lite-fix-login", resume: false });
    worktreeId = launch.sessionId;
    await waitFor(() => !dialog(), "the dialog to close");
    const thread = "01a26bc4-c993-7793-a8d0-d8a1c...";
    const title = `${thread} | Fix | login | Ready | Ultrafast`;
    await print(`\x1b]0;${title}\x07`);
    ipc.session_github_output = () => "gh issue view 12 -R ultralytics/lite\n";
    await click(button("Git"));
    await waitFor(() => panel().includes("Crash on resume"), "the folded issue command");
    ipc.session_github_output = () => "https://github.com/ultralytics/lite/pull/300\n";
    await print("\x1b]9;Turn complete\x07");
    await waitFor(() => panel().includes("Speed up startup"), "the folded PR result");
    expect(panel()).not.toContain("Ultrafast");
    await click(button("Usage"));
    await waitFor(() => panel().includes("Ultrafast"), "the Codex service tier");
    expect(await recorded("record_codex_session", from)).toMatchObject({ sessionId: worktreeId, title });
    expect(row(worktreeId)?.querySelector("[data-session-title]")?.textContent).toBe("Fix | login");
    await print(`\x1b]0;${thread} | Check login | Ready\x07`);
    await waitFor(() => !panel().includes("Ultrafast"), "the speed to clear");
    expect(row(worktreeId)?.querySelector("[data-session-title]")?.textContent).toBe("Check login");

    ipc.prepare_repository = () => {
      throw new Error("clone failed: network unreachable");
    };
    await click(button("New session"));
    await click(await waitFor(() => repoRow("ultralytics/lite"), "the repositories"));
    await click(await enabled("Start Claude Code"));
    await waitFor(() => dialog()?.textContent?.includes("clone failed: network unreachable"), "the error");
    // The worktree choice is remembered from the last session, and the failed step is marked
    expect(dialog()?.textContent).toContain("Creating worktree");
    expect(dialog()?.querySelector('[aria-label="Failed"]')).not.toBeNull();
    await click(byText("Back"));
    await click(await waitFor(() => document.querySelector("#new-worktree"), "the choices"));
    await press("Escape", "Escape");
    await waitFor(() => !dialog(), "the dialog to close");

    ipc.github_repositories = () => ({ signedIn: false, repositories: [] });
    ipc.prepare_github = () => true;
    from = calls.length;
    await click(button("New session"));
    await click(await waitFor(() => byText("Sign in with GitHub CLI"), "the sign-in button"));
    await recorded("prepare_github", from);
    expect(((await recorded("spawn_session", from)) as Spawn).launch).toMatchObject({ agent: "shell" });
    await waitFor(() => text().includes("Sign in · GitHub"), "the sign-in session");
    ipc.github_repositories = () => ({ signedIn: true, repositories: [] });
  });

  test("a Claude session copies styled output, reports usage, signs in again and forks", async () => {
    const claudeId = claude.launch.sessionId;
    await click(row(claudeId));
    await waitFor(() => pane()?.dataset.contextSession === claudeId, "the Claude terminal");
    await print("\x1b[1mBold claim\x1b[0m and \x1b[3mitalic note\x1b[0m end\r\n", "italic note end", claude);
    const find = await terminalFind();
    await type(find, "Bold claim and italic note");
    await waitFor(() => matches().includes(" / 1"), "the match");
    const clipboardData = new DataTransfer();
    const copy = new ClipboardEvent("copy", { bubbles: true, cancelable: true, clipboardData });
    terminalInput().dispatchEvent(copy);
    expect(copy.defaultPrevented).toBe(true);
    expect(clipboardData.getData("text/plain")).toBe("**Bold claim** and *italic note*");
    expect(clipboardData.getData("text/html")).toContain("<strong>Bold claim</strong>");
    keydown(find, "Escape");

    const later = Math.floor(Date.now() / 1000) + 3 * 3600;
    ipc.read_usage = () => ({
      identity: { email: "dev@example.com", organization: null, plan: "max" },
      model: "claude-opus",
      reasoning: "high",
      serviceTier: "Fast",
      contextUsedPercent: 42.4,
      contextWindow: 200000,
      contextTokens: 84800,
      contextCompactPercent: 80,
      costUsd: 1.5,
      lifetimeTokens: 1234567,
      bankedResets: 2,
      bankedResetExpiries: [later],
      windows: [{ label: "5-hour limit", usedPercent: 63, resetsAt: later, windowMinutes: 300 }],
    });
    await click(button("Usage"));
    await waitFor(() => panel().includes("Personal · Max · dev@example.com"), "the account");
    expect(panel()).toContain("Fast");
    for (const shown of ["42%", "115.2K left", "$1.50 so far", "Expiry dates unavailable for remaining resets."])
      expect(panel()).toContain(shown);
    expect(calls.findLast(([cmd]) => cmd === "read_usage")?.[1]).toMatchObject({
      agent: "claude",
      sessionId: claudeId,
    });
    // A working agent never stops printing, and usage is still read while it does
    const reads = () => calls.filter(([cmd]) => cmd === "read_usage").length;
    const read = reads();
    await hurry(async () => {
      const working = setInterval(() => void print("\rworking", undefined, claude), 2);
      await waitFor(() => reads() > read, "usage read while the agent works").finally(() => clearInterval(working));
    });
    ipc.read_usage = () => {
      throw new Error("HTTP 401 Unauthorized");
    };
    await click(button("Refresh"));
    await waitFor(() => byText("Sign in again"), "the sign-in prompt");
    expect(panel()).toContain("Claude Code rejected its saved sign-in");

    ipc.fork_source = () => "provider-session-1";
    const from = calls.length;
    await contextMenu(row(claudeId));
    await click(menuItem("Fork"));
    expect(await recorded("fork_source", from)).toMatchObject({ sessionId: claudeId, agent: "claude" });
    const fork = ((await recorded("spawn_session", from)) as Spawn).launch.sessionId;
    expect(fork).not.toBe(claudeId);
    await waitFor(() => row(fork)?.textContent?.includes("(fork)"), "the fork's row");
  });

  test("closing a worktree session asks first, restores the tab when removal fails, and keeps the folder on request", async () => {
    ipc.worktree_state = () => ({
      recorded: true,
      gone: false,
      force: true,
      changes: 2,
      changesTruncated: false,
      damaged: false,
      branch: "fix-login",
      path: "/home/lite/repos/lite-fix-login",
    });
    ipc.remove_worktree = () => {
      throw new Error("worktree is locked");
    };
    let from = calls.length;
    await contextMenu(row(worktreeId));
    await click(menuItem("Close session"));
    await waitFor(() => dialog()?.textContent?.includes("2 uncommitted changes that will be lost"), "the dialog");
    await click(byText("Force delete worktree"));
    expect(await recorded("remove_worktree", from)).toEqual({ rootId: "worktree:1", force: true, dirtyCovered: true });
    await waitFor(
      () => text().includes("local cleanup failed: Error: worktree is locked") && row(worktreeId),
      "the restore",
    );
    expect(calls.slice(from).map(([cmd]) => cmd)).not.toContain("delete_session_data");

    from = calls.length;
    await contextMenu(row(worktreeId));
    await click(menuItem("Close session"));
    await click(await waitFor(() => byText("Keep worktree"), "the dialog"));
    expect(await recorded("forget_worktree", from)).toEqual({ rootId: "worktree:1" });
    expect(await recorded("delete_session_data", from)).toMatchObject({ sessionId: worktreeId });
    expect(await recorded("revoke_directory", from)).toEqual({ rootId: "worktree:1" });
    await waitFor(() => !row(worktreeId), "the row to leave");
  });

  test("personal accounts switch by email, duplicate sign-ins collapse and workspaces stay distinct", async () => {
    const { finishSignIn } = await import("../src/provider-auth");
    const status = (account: string | null, email: string, organization: string | null = null) => ({
      name: "codex",
      account,
      keyHint: null,
      cliAuthMethod: "provider",
      identity: { email, organization, plan: organization ? "team" : "pro" },
    });
    const first = status(null, "one@example.com");
    ipc.provider_auth = () => [first];
    await click(button("New session"));
    await click(await enabled("Codex account"));
    const from = calls.length;
    await click(await waitFor(() => menuItem("Add account"), "Add account"));
    const { launch } = (await recorded("spawn_session", from)) as Spawn;
    expect(launch).toMatchObject({ agent: "codex", mode: "login" });
    const account = launch.account as string;
    const second = status(account, "two@example.com");
    ipc.provider_auth = () => [
      first,
      second,
      status("team", "one@example.com", "Studio"),
      status("again", "ONE@example.com"),
    ];
    const { emit } = await import("@tauri-apps/api/event");
    await emit("pty-exit", { sessionId: launch.sessionId, runId: launch.runId });
    await waitFor(
      () => document.querySelector('button[aria-label^="Start Codex · two@example.com"]'),
      "the new Codex account",
    );
    expect(row(launch.sessionId)).toBeNull();
    await press("Escape", "Escape");
    await finishSignIn("codex", "team");
    await finishSignIn("codex", "again");
    expect(JSON.parse(localStorage.getItem("lite.codexAccounts.v1") ?? "")).toEqual([account, "team"]);
    await click(button("New session"));
    await click(await enabled("Codex account"));
    const options = () => [...document.querySelectorAll("[role=menuitemradio]")];
    await waitFor(() => options().some((el) => el.textContent?.includes("Studio")), "the workspaces");
    expect(options().map((el) => el.textContent)).toEqual([
      "one@example.comPersonal · Pro",
      "two@example.comPersonal · Pro",
      "one@example.comStudio · Team",
    ]);
    await click(options()[1]);
    await waitFor(() => localStorage.getItem("lite.newSession.codexAccount.v1") === account, "second account");
    await click(button("Codex account"));
    await click(await waitFor(() => options()[0], "the first account"));
    expect(localStorage.getItem("lite.newSession.codexAccount.v1")).toBe("");
    await press("Escape", "Escape");
  });

  test("Settings manages keys, accounts, shortcuts, preferences and updates", async () => {
    const openSettings = async (tab: string) => {
      await waitFor(() => !dialog(), "other dialogs to close");
      await press(",", "Comma", mod);
      await click(await waitFor(() => byText(tab), "settings"));
    };
    const settings = () => dialog()?.textContent ?? "";
    // Read each time Settings opens
    permit("notDetermined", "authorized");
    ipc.hide_hidden_files = () => true;
    let keys: Record<string, string> = { codex: "sk-pr" };
    ipc.provider_auth = () => [
      ...Object.entries(keys).map(([name, keyHint]) => ({
        name,
        account: null,
        keyHint,
        cliAuthMethod: null,
        identity: null,
      })),
      {
        name: "claude",
        account: null,
        keyHint: null,
        cliAuthMethod: "provider",
        identity: { email: "dev@example.com", organization: "Ultralytics", plan: "team" },
      },
    ];
    ipc.save_api_key = ({ name, key }) => {
      if (String(key).length < 6) throw new Error("That key is too short");
      keys = { ...keys, [String(name)]: String(key).slice(0, 5) };
    };
    ipc.delete_api_key = ({ name }) => {
      delete keys[String(name)];
    };
    await openSettings("Accounts");
    await waitFor(() => settings().includes("Claude Code · dev@example.comUltralytics · Team"), "the sign-ins");
    let from = calls.length;
    await click(byText("Add key"));
    await click(await waitFor(() => menuItem("Anthropic"), "the Anthropic item"));
    const key = await waitFor(() => field("Anthropic API key"), "the key field");
    await click(button("Show the key"));
    expect(key.type).toBe("text");
    await type(key, "short");
    await click(byText("Save key"));
    await waitFor(() => text().includes("That key is too short"), "the save error");
    await type(key, "sk-ant-api-secret");
    await click(byText("Save key"));
    expect(calls.findLast(([cmd]) => cmd === "save_api_key")?.[1]).toEqual({
      name: "claude",
      key: "sk-ant-api-secret",
    });
    await click(await waitFor(() => button("Remove the Anthropic key"), "the saved key"));
    expect(await recorded("delete_api_key", from)).toEqual({ name: "claude" });
    await waitFor(() => !button("Remove the Anthropic key"), "the key to leave");
    const account = localStorage.getItem("lite.newSession.claudeAccount.v1");
    await click(button(`Remove the ${account} Claude Code account`));
    expect(JSON.parse(localStorage.getItem("lite.claudeAccounts.v1") ?? "")).toEqual([]);
    await click(button("Remove the dev@example.com Claude Code account"));
    expect(settings()).not.toContain("dev@example.com");
    await click(byText("Add account"));
    await click(await waitFor(() => menuItem("Restore default Claude Code account"), "restore default"));
    await waitFor(() => settings().includes("dev@example.com"), "restored sign-in");
    await click(button("Replace the OpenAI key"));
    expect(text()).toContain("Replace OpenAI API key");
    await click(byText("Cancel"));
    expect(field("OpenAI API key")).toBeNull();

    await click(byText("Shortcuts"));
    await click(await enabled("Change the New session shortcut"));
    const recorder = button("Press the new keys for New session") as HTMLButtonElement;
    keydown(recorder, "k", { code: "KeyK" });
    await waitFor(() => settings().includes("Hold Ctrl or Alt with the key."), "the modifier rule");
    keydown(recorder, "w", { ctrlKey: true, code: "KeyW" });
    await waitFor(() => settings().includes("Already used by Close session or file."), "the conflict");
    keydown(recorder, "c", { ctrlKey: true, code: "KeyC" });
    await waitFor(() => settings().includes("Already used by Copy."), "the copy conflict");
    keydown(recorder, "k", { altKey: true, code: "KeyK" });
    await waitFor(() => button("Reset the New session shortcut"), "the new shortcut");
    expect(localStorage.getItem("lite.shortcuts.v1")).toBe('{"newSession":"Alt+K"}');
    await click(button("Reset the New session shortcut"));
    expect(localStorage.getItem("lite.shortcuts.v1")).toBeNull();

    ipc.choose_repositories_directory = () => "/home/lite/code";
    await click(byText("General"));
    const toggle = (label: string) => click(document.querySelector(`[role="switch"][aria-label="${label}"]`));
    from = calls.length;
    await toggle("Show hidden files");
    expect(await recorded("set_hide_hidden_files", from)).toEqual({ hide: false });
    await click(byText("Change…"));
    await waitFor(() => dialog()?.querySelector('[title="/home/lite/code"]'), "the new folder");
    await toggle("SSH hosts");
    expect(localStorage.getItem("lite.remoteSsh.v1")).toBe("true");
    await toggle("Keep computer awake");
    expect(localStorage.getItem("lite.keep-awake")).toBe("true");
    // On by default: turning it off is remembered, and turning it on asks the system, which can refuse
    await toggle("Notifications");
    expect(localStorage.getItem("lite.notifications")).toBe("false");
    await toggle("Notifications");
    await waitFor(() => localStorage.getItem("lite.notifications") === "true", "notifications to turn back on");
    await toggle("Notifications");
    ipc.request_permission = () => {
      permit("notDetermined", "denied");
      return "denied";
    };
    await toggle("Notifications");
    await waitFor(() => settings().includes("Blocked in macOS System Settings."), "the refusal");
    from = calls.length;
    await click(byText("Open Settings"));
    expect(await recorded("request_permission", from)).toEqual({ kind: "notifications" });
    expect(localStorage.getItem("lite.notifications")).toBe("false");
    // A grant made in System Settings is read on the way back, and turns alerts on
    permit("notDetermined", "authorized");
    await refocus();
    await waitFor(() => localStorage.getItem("lite.notifications") === "true", "the grant");
    expect(document.querySelector('[role="switch"][aria-label="Notifications"]')?.getAttribute("aria-checked")).toBe(
      "true",
    );
    ipc.request_permission = () => "notDetermined";
    from = calls.length;
    await click(byText("Enable Full Disk Access"));
    expect(await recorded("request_permission", from)).toEqual({ kind: "fullDiskAccess" });
    permit("authorized", "authorized");
    await refocus();
    await waitFor(() => settings().includes("Allowed") && !byText("Set up…"), "both permissions");

    let finish: (error: Error) => void = () => {};
    ipc.check_update = () => ({
      version: "0.1.0",
      notes: "## What's new\n\n- Faster startup by @octocat in https://github.com/ultralytics/lite/pull/300",
      available: true,
    });
    ipc.install_update = () => new Promise((_, reject) => (finish = reject));
    await click(byText("About"));
    await click(byText("Check for updates"));
    await waitFor(() => settings().includes("Lite 0.1.0 is ready"), "the available update");
    await click(byText("Install and restart"));
    await waitFor(() => settings().includes("Downloading and installing"), "the install");
    const { emit } = await import("@tauri-apps/api/event");
    await emit("update-progress", 40);
    await waitFor(() => settings().includes("Downloading update"), "the progress bar");
    finish(new Error("signature mismatch"));
    await waitFor(() => settings().includes("Update failed: Error: signature mismatch"), "the failure");
    // The notes stay up to retry from, with authors and pull requests linked
    await waitFor(() => dialog()?.querySelector('a[href="https://github.com/ultralytics/lite/pull/300"]'), "the notes");
    expect(dialog()?.querySelector('a[href="https://github.com/octocat"]')?.textContent).toBe("@octocat");
    ipc.check_update = () => ({ version: "0.0.0", notes: "", available: false });
    await click(byText("Try again"));
    await waitFor(() => settings().includes("You have the latest version of Lite."), "the current state");
    await click(byText("Done"));
    await waitFor(() => !dialog(), "the dialog to close");
  });

  test("activity ranks running sessions in the sidebar, the dialog, and Usage, and stops reading once hidden", async () => {
    const order = () =>
      [...document.querySelectorAll<HTMLElement>('[data-slot="item"][data-context-session]:not([data-archived])')]
        .map((item) => item.dataset.contextSession ?? "")
        .filter((id) => row(id)?.querySelector('button[aria-label^="Archive"]'));
    const [first, second] = order();
    const GiB = 1024 ** 3;
    const load = (
      cpu: number,
      memory: number,
      diskWritten: number,
      received: number,
      pending: number,
      total: number,
    ) => ({
      cpu,
      memory: memory * GiB,
      diskRead: 0,
      diskWritten,
      received,
      sent: 0,
      connections: { pending, total },
    });
    const rustc = load(24, 3, 41e6, 7e4, 0, 2);
    const python = load(6, 1, 0, 6.1e6, 2, 12);
    ipc.read_activity = () => ({
      host: load(43, 21.4, 0, 6.5e6, 3, 84),
      hostName: "MacBook-Pro",
      osVersion: "macOS 15.4",
      uptime: 4 * 86400 + 12 * 3600,
      cpuModel: "Apple M4 Pro",
      cpuCount: 12,
      memoryTotal: 36 * GiB,
      diskTotal: 994e9,
      diskAvailable: 356e9,
      sessions: [
        { id: first, ...rustc, processes: [{ pid: 101, command: "rustc --crate-name lite", ...rustc }] },
        { id: second, ...python, processes: [{ pid: 202, command: "python3 train.py", ...python }] },
      ],
    });

    await click(row(first));
    await click(button("Usage"));
    await waitFor(() => panel().includes("rustc --crate-name lite"), "the session's own resources");
    expect(panel()).toContain("3.0 / 36 GB");
    expect(panel()).not.toContain("python3");
    await click(button("Git"));

    await click(button("Sidebar activity"));
    const card = () => document.querySelector('[aria-label="Sessions"] [aria-label="Host activity"]');
    await waitFor(() => card()?.textContent?.includes("43%"), "the sidebar card");
    expect(row(first)?.textContent).toContain("24%");
    await click(card()?.querySelector('[aria-label^="Network:"]'));
    await waitFor(() => order()[0] === second, "sessions ranked by network");
    expect(row(second)?.textContent).toContain("6.1 MB/s");
    // Number shortcuts follow the ranking on screen
    await press("1", "Digit1", mod);
    await waitFor(() => row(second)?.querySelector('[aria-current="true"]'), "the top-ranked session to open");
    await click(row(first));
    await click(button("Sidebar activity"));
    await waitFor(() => !card() && order()[0] === first, "the usual order");

    await hurry(async () => {
      const reads = () => calls.filter(([cmd]) => cmd === "read_activity").length;
      await click(button("Activity"));
      const from = reads();
      await waitFor(() => reads() > from + 2, "repeated readings");
      for (const shown of [
        "MacBook-Pro · macOS 15.4 · up 4d 12h",
        "21 / 36 GB15 GB available",
        "638 / 994 GB356 GB available",
        "Lite 41 MB/s written",
        "84 connections3 connecting",
        "12 (2…)",
      ])
        expect(dialog()?.textContent).toContain(shown);
      const name = row(second)?.querySelector("[data-session-title]")?.textContent;
      await click(dialog()?.querySelector(`button[aria-label="Show processes for ${name}"]`));
      await waitFor(() => dialog()?.textContent?.includes("python3 train.py"), "the session's processes");
      await click(dialog()?.querySelector(`button[aria-label="Hide processes for ${name}"] + button`));
      await waitFor(() => !dialog() && row(second)?.querySelector('[aria-current="true"]'), "the chosen session");
      const last = reads();
      await settle(200);
      expect(reads()).toBe(last);
    });
  });

  test("dragging reorders and archives sessions, and Close all stops and cleans up the rest", async () => {
    const order = () =>
      [...document.querySelectorAll<HTMLElement>('[data-slot="item"][data-context-session]:not([data-archived])')].map(
        (item) => item.dataset.contextSession ?? "",
      );
    // A sign-in session cannot be archived, so the row moved is one that can
    const first = order()[0];
    const second = order().find(
      (id) => id !== first && row(id)?.querySelector('button[aria-label^="Archive"]'),
    ) as string;
    const drag = async (id: string, clientY: number) => {
      const item = row(id) as HTMLElement;
      const pointer = (type: string, y: number) =>
        item.dispatchEvent(
          new PointerEvent(type, {
            bubbles: true,
            cancelable: true,
            pointerId: 1,
            pointerType: "mouse",
            button: 0,
            clientY: y,
          }),
        );
      pointer("pointerdown", 0);
      pointer("pointermove", clientY);
      await new Promise((resolve) => requestAnimationFrame(resolve));
      pointer("pointerup", clientY);
      await settle();
    };
    // Laid out by happy-dom, every row sits at the top: above it is before the first row, below it is the archive
    await drag(second, -10);
    await waitFor(() => order()[0] === second && order()[1] === first, "the new order");
    expect(JSON.parse(localStorage.getItem("lite.sessionView.v1") ?? "{}")).toMatchObject({ sort: "manual" });
    let from = calls.length;
    await waitFor(
      () => row(second)?.querySelector('button[aria-label^="Archive"]:not(:disabled)'),
      "a settled session",
    );
    await drag(second, 10);
    expect(await recorded("stop_session", from)).toEqual({ sessionId: second });
    await waitFor(() => !order().includes(second), "the archived session");

    await press(...(palette as [string, string, KeyboardEventInit]));
    await type(await waitFor(() => dialog()?.querySelector("input"), "the palette"), ">close all");
    from = calls.length;
    await click(await waitFor(() => byText("Close all sessions"), "the command"));
    await click(await waitFor(() => byText("Close all sessions", "[role=dialog] button"), "the confirmation"));
    await waitFor(() => !order().length, "no sessions");
    const stopped = calls.slice(from).filter(([cmd]) => cmd === "stop_session").length;
    expect(stopped).toBeGreaterThan(1);
    expect(calls.slice(from).filter(([cmd]) => cmd === "delete_session_data").length).toBe(stopped);
  });

  test("Set up walks through both permissions over the workspace, which keeps its shortcuts to itself", async () => {
    const shown = () => onboarding()?.textContent ?? "";
    const later = () => byText("Set up later") as HTMLButtonElement;
    const dot = (label: string) => onboarding()?.querySelector(`nav [aria-label="${label}"]`);
    permit("notDetermined", "notDetermined");
    await press(",", "Comma", mod);
    await click(await waitFor(() => byText("Set up…"), "the setup button"));
    await waitFor(() => !dialog(), "Settings to close");
    await waitFor(() => onboarding(), "onboarding to mount");
    for (const label of ["Access project folders", "Not allowed", "Set up later"]) expect(shown()).toContain(label);
    expect(byText("Back")).toBeUndefined();
    expect(byText("Show Lite in Finder")).toBeUndefined();
    expect(document.querySelector("[inert] header")).not.toBeNull();
    await press(",", "Comma", mod);
    expect(dialog()).toBeNull();

    // Nothing is read at rest. Enter opens System Settings, and only then does Lite look for the grant.
    await hurry(async () => {
      const read = reads("permission_statuses");
      await settle(100);
      expect(reads("permission_statuses")).toBe(read);
      ipc.request_permission = () => "notDetermined";
      let from = calls.length;
      await press("Enter", "Enter");
      expect(await recorded("request_permission", from)).toEqual({ kind: "fullDiskAccess" });
      ipc.reveal_app = () => {
        throw new Error("no Finder");
      };
      from = calls.length;
      await click(await waitFor(() => byText("Show Lite in Finder"), "the Finder button"));
      await recorded("reveal_app", from);
      await waitFor(() => shown().includes("no Finder"), "the error");
      permit("authorized", "notDetermined");
      await waitFor(() => byText("Continue"), "the grant without a focus change");
      const last = reads("permission_statuses");
      await settle(100);
      expect(reads("permission_statuses")).toBe(last);
    });
    // The step stays put once allowed, with what no longer applies out of reach
    expect(shown()).toContain("Access project folders");
    expect(byText("Show Lite in Finder")).toBeUndefined();
    expect(later().disabled).toBe(true);
    expect(later().getAttribute("aria-hidden")).toBe("true");

    await click(byText("Continue"));
    expect(shown()).toContain("Know when agents finish");
    expect(dot("Step 2 of 2, Notifications")?.getAttribute("aria-current")).toBe("step");
    await click(byText("Back"));
    expect(shown()).toContain("Access project folders");
    await click(dot("Step 2 of 2, Notifications"));
    ipc.request_permission = () => {
      permit("authorized", "authorized");
      return "authorized";
    };
    await click(byText("Allow"));
    await click(await waitFor(() => byText("Get Started"), "the last step"));
    expect(onboarding()).toBeNull();
    expect(document.querySelector("[inert] header")).toBeNull();
    expect(localStorage.getItem("lite.onboarding.v1")).toBe("true");
  });

  test("a new install opens on the first missing permission, and an existing one goes to its sessions", async () => {
    const { createRoot } = await import("react-dom/client");
    const { default: App } = await import("../src/App");
    const start = async (stored: Record<string, string>) => {
      for (const key of ["lite.onboarding.v1", "lite.notifications", "lite.sessions.v1"]) localStorage.removeItem(key);
      for (const [key, value] of Object.entries(stored)) localStorage.setItem(key, value);
      const from = calls.length;
      const root = createRoot(document.body.appendChild(document.createElement("div")));
      root.render(<App />);
      await recorded("permission_statuses", from);
      await settle(20);
      return () => root.unmount();
    };
    permit("notDetermined", "notDetermined");
    let stop = await start({});
    await waitFor(() => onboarding()?.textContent?.includes("Access project folders"), "onboarding to open");
    await click(byText("Set up later"));
    expect(onboarding()?.textContent).toContain("Know when agents finish");
    expect(localStorage.getItem("lite.onboarding.v1")).toBeNull();
    await click(byText("Set up later"));
    expect(onboarding()).toBeNull();
    expect(localStorage.getItem("lite.onboarding.v1")).toBe("true");
    expect(localStorage.getItem("lite.notifications")).toBe("false");
    stop();

    // macOS restarts Lite to apply Full Disk Access, so setup picks up at what is left
    permit("authorized", "denied");
    stop = await start({});
    await waitFor(() => onboarding()?.textContent?.includes("Know when agents finish"), "Notifications step");
    expect(byText("Open Settings")).toBeDefined();
    stop();

    permit("authorized", "authorized");
    stop = await start({});
    expect(onboarding()).toBeNull();
    expect(localStorage.getItem("lite.notifications")).toBe("true");
    stop();

    permit("notDetermined", "notDetermined");
    const archived = {
      id: "old",
      name: "old",
      rootId: "root:/home/lite",
      cwd: "/home/lite",
      agent: "shell",
      archivedAt: 1,
    };
    stop = await start({ "lite.sessions.v1": JSON.stringify([archived]) });
    expect(onboarding()).toBeNull();
    expect(localStorage.getItem("lite.onboarding.v1")).toBe("true");
    stop();
  });
});
