// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

// High-level tests of the app tests/setup.ts mounts: real React and components, native commands answered at the
// Tauri IPC boundary.

import { describe, expect, test } from "bun:test";
import { IS_MAC } from "../src/shortcuts";
import { calls, ipc } from "./setup";

const settle = (ms = 50) => new Promise((resolve) => setTimeout(resolve, ms));
const press = async (key: string, code: string, init: KeyboardEventInit = {}) => {
  const target = document.activeElement ?? document.body;
  target.dispatchEvent(new KeyboardEvent("keydown", { key, code, bubbles: true, ...init }));
  await settle(0);
};
const mod = IS_MAC ? { metaKey: true } : { ctrlKey: true };
const button = (label: string) => document.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`);
// Toasts are dialogs too, so a dialog here is anything else
const dialog = () => document.querySelector('[role="dialog"]:not([data-slot="toast"])');
const click = async (element: Element | null | undefined) => {
  (element as HTMLElement).click();
  await settle(0);
};
type Spawn = { output: { id: number }; launch: Record<string, unknown> & { sessionId: string; runId: string } };
const spawned = () => calls.findLast(([cmd]) => cmd === "spawn_session")?.[1] as Spawn | undefined;
// Bytes the PTY prints, delivered the way Rust sends them: in order through the session's output channel. With the
// text the terminal should then show, it resolves once that text is drawn.
let sent = 0;
const print = async (text: string, shows?: string) => {
  const channel = spawned()?.output;
  const internals = (window as unknown as { __TAURI_INTERNALS__: { runCallback: (id: number, data: unknown) => void } })
    .__TAURI_INTERNALS__;
  internals.runCallback(channel?.id ?? 0, { index: sent++, message: new TextEncoder().encode(text).buffer });
  if (shows)
    await waitFor(
      () => [...document.querySelectorAll(".xterm-rows")].some((rows) => rows.textContent?.includes(shows)),
      `"${shows}" in the terminal`,
    );
};
const byText = (text: string, selector = "button, [role=tab], [role=option]") =>
  [...document.querySelectorAll(selector)].find((element) => element.textContent?.trim() === text);
const waitFor = async <T,>(ready: () => T, what = "condition"): Promise<NonNullable<T>> => {
  for (let wait = 0; wait < 3000; wait += 10) {
    const value = ready();
    if (value) return value as NonNullable<T>;
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  throw new Error(`Timed out waiting for ${what}`);
};
// Typed the way React hears it: the native value setter, then an input event
const type = async (input: HTMLInputElement | HTMLTextAreaElement, value: string) => {
  const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(input), "value")?.set;
  setter?.call(input, value);
  input.dispatchEvent(new Event("input", { bubbles: true }));
  await settle(0);
};
const field = (label: string) => document.querySelector<HTMLInputElement>(`[aria-label="${label}"]`);
const row = (id: string) => document.querySelector<HTMLElement>(`[data-slot="item"][data-context-session="${id}"]`);
const sessionId = () => spawned()?.launch.sessionId ?? "";
const menuItems = () => [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')];
// An item's icon may carry its own title, so the label is what the text ends with
const menuItem = (text: string) => menuItems().find((item) => item.textContent?.trim().endsWith(text));
// A right click, the way the system menu opens on the element under the pointer
const contextMenu = async (element: Element | null) => {
  await waitFor(() => !document.querySelector('[role="menu"]'), "the last menu to close");
  element?.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 2 }));
  return waitFor(
    () => document.querySelector('[role="menu"]'),
    `the context menu of ${element?.outerHTML.slice(0, 120)}`,
  );
};
// A row's actions are disabled while its session starts
const enabled = (label: string) => waitFor(() => (button(label)?.disabled === false ? button(label) : null), label);
const recorded = (cmd: string, from: number) =>
  waitFor(() => calls.slice(from).find(([name]) => name === cmd)?.[1], cmd);
const written = (from: number) =>
  calls
    .slice(from)
    .filter(([cmd]) => cmd === "write_session")
    .map(([, args]) => new TextDecoder().decode(new Uint8Array(args.data as number[])))
    .join("");
const terminalInput = () =>
  document.querySelector<HTMLTextAreaElement>(".xterm-helper-textarea") as HTMLTextAreaElement;
const keydown = (target: Element, key: string, init: KeyboardEventInit & { keyCode?: number } = {}) => {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init });
  if (init.keyCode) Object.defineProperty(event, "keyCode", { value: init.keyCode });
  target.dispatchEvent(event);
};
const menuItemStarting = (text: string) => menuItems().find((item) => item.textContent?.trim().startsWith(text));

const startAgent = async (label: string) => {
  const from = calls.length;
  await click(button("New session"));
  await click(byText("Local"));
  const start = () => document.querySelector<HTMLButtonElement>(`button[aria-label^="Start ${label}"]`);
  await waitFor(() => start()?.disabled === false, `Start ${label}`);
  await click(start());
  sent = 0;
  return ((await recorded("spawn_session", from)) as Spawn).launch;
};
let claudeId = "";
let worktreeId = "";
const hour = () => Math.floor(Date.now() / 1000) + 3 * 3600;
const repository = (owner: string, name: string, local: string | null = null) => ({
  owner,
  name,
  private: local !== null,
  pushedAt: new Date(Date.now() - 3 * 86400000).toISOString(),
  language: "TypeScript",
  color: "#3178c6",
  local,
});

const repoRow = (name: string) =>
  [...document.querySelectorAll("[role=dialog] button[aria-pressed]")].find((row) => row.textContent?.includes(name));
const openSettings = async (tab: string) => {
  await waitFor(() => !dialog(), "other dialogs to close");
  await press(",", "Comma", mod);
  await waitFor(() => dialog()?.textContent?.includes("Repositories folder"), "settings");
  await click(byText(tab));
};
const switchFor = (label: string) => document.querySelector<HTMLElement>(`[role="switch"][aria-label="${label}"]`);
const entry = (path: string, isDirectory = false) => ({
  name: path.split("/").pop(),
  path,
  isDirectory,
  isSymlink: false,
});
const fileRow = (path: string) => document.querySelector(`button[data-context-value="${path}"]`);

describe("app", () => {
  test("starts up through the native commands", async () => {
    for (const cmd of ["startup_ready", "local_repo", "notifications_supported"]) await recorded(cmd, 0);
    expect(document.querySelector("header")?.textContent).toContain("Lite");
  });

  test("theme button switches and remembers the theme", async () => {
    const dark = document.documentElement.classList.contains("dark");
    await click(button(dark ? "Switch to light mode" : "Switch to dark mode"));
    expect(document.documentElement.classList.contains("dark")).toBe(!dark);
    expect(localStorage.getItem("lite.theme")).toBe(dark ? "light" : "dark");
  });

  test("settings shortcut opens settings and each tab renders", async () => {
    await press(",", "Comma", mod);
    expect(dialog()?.textContent).toContain("Repositories folder");
    await click(byText("Shortcuts"));
    expect(dialog()?.textContent).toContain("New session");
    await click(byText("About"));
    await click(byText("Accounts"));
    await press("Escape", "Escape");
    expect(dialog()).toBeNull();
  });

  test("new session dialog offers every agent and reports their availability", async () => {
    await click(button("New session"));
    const text = dialog()?.textContent ?? "";
    for (const agent of ["Codex", "Claude Code", "Shell"]) expect(text).toContain(agent);
    expect(calls.map(([cmd]) => cmd)).toContain("agent_availability");
    await press("Escape", "Escape");
    expect(dialog()).toBeNull();
  });

  test("session palette searches sessions and opens with its shortcut", async () => {
    await press(IS_MAC ? "p" : "P", "KeyP", IS_MAC ? mod : { ...mod, shiftKey: true });
    expect(dialog()?.textContent).toContain("No sessions found");
    await press("Escape", "Escape");
    expect(dialog()).toBeNull();
  });
});

describe("session", () => {
  test("Start Shell launches a session in the chosen folder", async () => {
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
    await click(button("New session"));
    await click(byText("Local"));
    // A folder is ready once its probe answers; until then every agent row stays disabled
    const start = () => document.querySelector<HTMLButtonElement>('button[aria-label^="Start Shell"]');
    await waitFor(() => start()?.disabled === false);
    await click(start());
    await waitFor(spawned);
    expect(dialog()).toBeNull();
    expect(spawned()?.launch).toMatchObject({ agent: "shell", cwd: "/home/lite", resume: false });
  });

  test("output from the PTY reaches the terminal, the title, and the folder", async () => {
    await print(
      "hello from the shell\r\n\x1b]0;build server\x07\x1b]7;file:///home/lite/repos/demo\x07",
      "hello from the shell",
    );
    await waitFor(() => document.body.textContent?.includes("build server"), "the title");
    await waitFor(() => document.body.textContent?.includes("/home/lite/repos/demo"), "the folder");
    // Lite's private OSC 6973 reports activity without printing anything
    await print("\x1b]6973;lite-working\x07");
    await waitFor(() => document.body.innerHTML.includes("Connected, working"), "the working status");
    expect(document.querySelector(".xterm-rows")?.textContent).not.toContain("lite-working");
  });

  test("an exited session offers to resume and reattaches with resume", async () => {
    const { emit } = await import("@tauri-apps/api/event");
    const { sessionId, runId } = spawned()?.launch ?? { sessionId: "", runId: "" };
    await emit("pty-exit", { sessionId, runId });
    await waitFor(() => document.body.textContent?.includes("This session is not running"), "the exit notice");
    await click(byText("Resume session"));
    expect(spawned()?.launch).toMatchObject({ sessionId, agent: "shell", resume: true });
    expect(spawned()?.launch.runId).not.toBe(runId);
    sent = 0;
  });

  test("the Git tab lists the changes and opens a diff", async () => {
    ipc.git_diff = ({ path }) =>
      `diff --git a/${path} b/${path}\n--- a/${path}\n+++ b/${path}\n@@ -1,2 +1,2 @@\n-old line\n+new line\n context\n`;
    await click(button("Git"));
    await waitFor(() => button("View diff for src/app.ts"));
    const panel = document.querySelector('[role="tabpanel"]:not([hidden])')?.textContent ?? "";
    for (const text of ["Uncommitted changes", "2 to push", "app.ts", "notes.md", "+3"]) expect(panel).toContain(text);
    await click(button("View diff for src/app.ts"));
    await waitFor(() => document.body.textContent?.includes("new line"));
    expect(calls.findLast(([cmd]) => cmd === "git_diff")?.[1]).toMatchObject({ path: "src/app.ts" });
    expect(document.body.textContent).toContain("old line");
  });

  test("the Files tab opens a file in the editor and saves it against what it loaded", async () => {
    ipc.list_directory = ({ path }) => ({
      entries: String(path).endsWith("/src")
        ? [{ name: "app.ts", path: `${path}/app.ts`, isDirectory: false, isSymlink: false }]
        : [
            { name: "src", path: `${path}/src`, isDirectory: true, isSymlink: false },
            { name: "notes.md", path: `${path}/notes.md`, isDirectory: false, isSymlink: false },
          ],
      nextCursor: null,
    });
    ipc.read_text_file = () => ({ contents: "# Notes\nfirst line\n", baseline: "# Notes\n" });
    const row = (name: string) => document.querySelector(`button[data-context-value$="/${name}"]`);
    await click(button("Files"));
    await waitFor(() => row("src"));
    await click(row("src"));
    expect(row("src/app.ts")).not.toBeNull();
    await click(row("notes.md"));
    await waitFor(() => document.querySelector(".cm-editor"));
    expect(document.querySelector(".cm-content")?.textContent).toBe("# Notesfirst line");
    // Typed the way CodeMirror applies a keystroke, then saved with the shortcut
    const { EditorView } = await import("@codemirror/view");
    const view = EditorView.findFromDOM(document.querySelector(".cm-editor") as HTMLElement);
    view?.dispatch({ changes: { from: view.state.doc.length, insert: "second line\n" } });
    await settle();
    await press("s", "KeyS", mod);
    expect(calls.findLast(([cmd]) => cmd === "write_text_file")?.[1]).toMatchObject({
      path: "/home/lite/repos/demo/notes.md",
      contents: "# Notes\nfirst line\nsecond line\n",
      original: "# Notes\nfirst line\n",
    });
  });
});

describe("editor", () => {
  test("find and replace step through matches in the open file", async () => {
    const content = () => document.querySelector(".cm-content") as HTMLElement;
    content().focus();
    await press("f", "KeyF", mod);
    const find = await waitFor(() => field("Find in file"), "the find bar");
    await type(find, "line");
    await waitFor(() => document.querySelector("search")?.textContent?.includes("1 / 2"), "the match count");
    await press("Enter", "Enter");
    expect(document.querySelector("search")?.textContent).toContain("2 / 2");
    await click(button("Previous match"));
    expect(document.querySelector("search")?.textContent).toContain("1 / 2");
    await click(button("Match case"));
    expect(button("Match case")?.getAttribute("aria-pressed")).toBe("true");
    await click(button("Replace"));
    await type(await waitFor(() => field("Replace with"), "the replace field"), "row");
    await click(byText("All"));
    expect(content().textContent).toBe("# Notesfirst rowsecond row");
    await click(button("Close search"));
    expect(field("Find in file")).toBeNull();
  });
});

describe("session list", () => {
  test("a session is renamed from its row and keeps the name", async () => {
    const id = sessionId();
    const name = row(id)?.querySelector("span.truncate")?.textContent ?? "";
    await click(button(`Rename ${name}`));
    const input = await waitFor(() => field("Session name"), "the name field");
    await type(input, "  Release prep  ");
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    input.blur();
    await waitFor(() => row(id)?.textContent?.includes("Release prep"), "the new name");
    // Escape keeps the name it had
    await click(button("Rename Release prep"));
    const again = await waitFor(() => field("Session name"), "the name field");
    await type(again, "Discarded");
    again.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await waitFor(() => !field("Session name"), "the field to close");
    expect(row(id)?.textContent).toContain("Release prep");
  });

  test("the context menu copies the path and restarts the session", async () => {
    const id = sessionId();
    await contextMenu(row(id));
    for (const item of ["Rename", "Copy path", "Restart", "Archive", "Close session"])
      expect(menuItem(item)).toBeTruthy();
    const from = calls.length;
    await click(menuItem("Copy path"));
    if (IS_MAC) expect(await recorded("write_clipboard", from)).toEqual({ text: "/home/lite/repos/demo" });
    else expect(await navigator.clipboard.readText()).toBe("/home/lite/repos/demo");
    await contextMenu(row(id));
    await click(menuItem("Restart"));
    expect(await recorded("stop_session", from)).toEqual({ sessionId: id });
    const launch = (await recorded("spawn_session", from)).launch as Record<string, unknown>;
    expect(launch).toMatchObject({ sessionId: id, resume: true });
  });

  test("archiving stops the session and restoring resumes it", async () => {
    const id = sessionId();
    const from = calls.length;
    // A restarting session cannot be archived until its new process is up
    await click(await enabled("Archive Release prep"));
    expect(await recorded("stop_session", from)).toEqual({ sessionId: id });
    const archive = await waitFor(
      () => byText("Archived1") ?? document.querySelector('[aria-label="Archived, 1 session"]'),
    );
    if (archive.getAttribute("aria-expanded") === "false") await click(archive);
    await waitFor(() => row(id)?.hasAttribute("data-archived"), "the archived row");
    await contextMenu(row(id));
    expect(menuItem("Restart")).toBeUndefined();
    await click(menuItem("Restore"));
    await waitFor(() => !row(id)?.hasAttribute("data-archived"), "the restored row");
    expect((await recorded("spawn_session", from)).launch).toMatchObject({ sessionId: id, resume: true });
  });

  test("closing offers Undo, and Undo brings the session back", async () => {
    const id = sessionId();
    const from = calls.length;
    await click(await enabled("Close Release prep"));
    expect(await recorded("stop_session", from)).toEqual({ sessionId: id });
    await waitFor(() => !row(id), "the row to leave");
    const toast = await waitFor(() => document.querySelector('[data-slot="toast"]'), "the toast");
    expect(toast.textContent).toContain("Closed");
    await click(byText("Undo"));
    await waitFor(() => row(id), "the row to return");
    expect((await recorded("spawn_session", from)).launch).toMatchObject({ sessionId: id, resume: true });
    expect(calls.slice(from).map(([cmd]) => cmd)).not.toContain("delete_session_data");
  });
});

describe("terminal", () => {
  test("typed keys, including the capitals xterm defers, reach the PTY in order", async () => {
    sent = 0;
    await waitFor(terminalInput, "the terminal");
    const from = calls.length;
    for (const key of "LS") keydown(terminalInput(), key, { shiftKey: true, keyCode: key.charCodeAt(0) });
    keydown(terminalInput(), "Enter", { keyCode: 13 });
    await waitFor(() => written(from).includes("LS\r"), "the typed command");
  });

  test("find in the terminal counts and steps through printed matches", async () => {
    await print("alpha beta\r\nalpha gamma\r\n", "alpha gamma");
    keydown(terminalInput(), "f", { ...mod, keyCode: 70 });
    const find = await waitFor(
      () => document.querySelector<HTMLInputElement>('[data-context-zoom] input[aria-label="Find in terminal"]'),
      "the find bar",
    );
    await type(find, "alpha");
    const count = () => document.querySelector("[data-context-zoom] [aria-live]")?.textContent ?? "";
    await waitFor(() => / \/ 2/.test(count()), "two matches");
    keydown(find, "Enter");
    keydown(find, "ArrowUp");
    await click(button("Next match"));
    await click(button("Previous match"));
    await type(find, "");
    expect(count()).toContain("0 / 0");
    keydown(find, "Escape");
    await waitFor(() => !find.isConnected, "the find bar to close");
  });

  test("zoom, paste and dropped files work from the terminal", async () => {
    const pane = document.querySelector("[data-context-zoom][data-context-session]") as HTMLElement;
    const size = () => Number(localStorage.getItem("lite.terminal.fontSize") ?? 0);
    const before = calls.length;
    await contextMenu(pane);
    await click(menuItemStarting("Zoom in"));
    const zoomed = size();
    await contextMenu(pane);
    await click(menuItemStarting("Zoom out"));
    expect(size()).toBe(zoomed - 1);
    await contextMenu(pane);
    await click(menuItemStarting("Zoom reset"));
    ipc.paste_clipboard = () => true;
    pane.querySelector<HTMLButtonElement>("[data-context-paste]")?.click();
    await recorded("paste_clipboard", before);
    await waitFor(() => written(before).includes("\x16"), "the image paste keystroke");
    ipc.quote_dropped_paths = ({ paths }) => (paths as string[]).map((path) => `'${path}'`).join(" ");
    const { emit } = await import("@tauri-apps/api/event");
    await emit("tauri://drag-drop", { paths: ["/home/lite/shot one.png"], position: { x: 0, y: 0 } });
    expect(await recorded("quote_dropped_paths", before)).toEqual({ paths: ["/home/lite/shot one.png"] });
    await waitFor(() => written(before).includes("'/home/lite/shot one.png'"), "the dropped path");
  });
});

describe("agent session", () => {
  test("Usage shows the model, context, plan limits and the signed-in account", async () => {
    ipc.claude_account = () => ({ email: "dev@example.com", organization: null, plan: "max" });
    ipc.read_usage = () => ({
      identity: null,
      model: "claude-opus",
      reasoning: "high",
      contextUsedPercent: 42.4,
      contextWindow: 200000,
      contextTokens: 84800,
      costUsd: 1.5,
      lifetimeTokens: 1234567,
      bankedResets: 2,
      bankedResetExpiries: [hour()],
      windows: [{ label: "5-hour limit", usedPercent: 63, resetsAt: hour(), windowMinutes: 300 }],
    });
    const launch = await startAgent("Claude Code");
    claudeId = launch.sessionId;
    expect(launch).toMatchObject({ agent: "claude", resume: false });
    await click(button("Usage"));
    const panel = () => document.querySelector('[role="tabpanel"]:not([hidden])')?.textContent ?? "";
    await waitFor(() => panel().includes("5-hour limit"), "the plan limits");
    for (const text of ["claude-opus", "high", "Context used", "42%", "$1.50 so far", "Banked resets", "2 available"])
      expect(panel()).toContain(text);
    expect(panel()).toContain("Expiry dates unavailable for remaining resets.");
    await waitFor(() => panel().includes("Personal · Max · dev@example.com"), "the account");
    expect(calls.findLast(([cmd]) => cmd === "read_usage")?.[1]).toMatchObject({
      agent: "claude",
      sessionId: launch.sessionId,
    });
  });

  test("a rejected sign-in offers to sign in again in a new session", async () => {
    ipc.read_usage = () => {
      throw new Error("HTTP 401 Unauthorized");
    };
    await click(button("Refresh"));
    const again = await waitFor(() => byText("Sign in again"), "the sign-in prompt");
    expect(document.body.textContent).toContain("Claude Code rejected its saved sign-in");
    const from = calls.length;
    await click(again);
    const launch = ((await recorded("spawn_session", from)) as Spawn).launch;
    expect(launch).toMatchObject({ agent: "claude" });
    await waitFor(() => document.body.textContent?.includes("Sign in · Claude Code"), "the sign-in session");
  });
});

describe("GitHub tab", () => {
  test("lists, searches and starts an agent in a new worktree of a repository", async () => {
    ipc.github_repositories = ({ query }) =>
      query
        ? {
            signedIn: true,
            repositories: String(query).startsWith("ultra") ? [repository("ultralytics", "ultralytics")] : [],
          }
        : {
            signedIn: true,
            repositories: [repository("ultralytics", "lite"), repository("me", "notes", "/home/lite/repos/notes")],
          };
    ipc.prepare_repository = ({ owner, name }) => ({
      id: `repo:${owner}/${name}`,
      path: `/home/lite/repos/${name}`,
      host: null,
    });
    ipc.create_worktree = ({ branch }) => ({ id: "worktree:1", path: `/home/lite/repos/lite-${branch}`, host: null });
    await click(button("New session"));
    await click(byText("GitHubGitHub", "[role=tab]"));
    const text = () => dialog()?.textContent ?? "";
    await waitFor(() => text().includes("ultralytics/lite"), "the repositories");
    expect(text()).toContain("me/notes");
    const search = document.querySelector<HTMLInputElement>(
      'input[placeholder^="Search your repositories"]',
    ) as HTMLInputElement;
    await type(search, "ultra");
    await waitFor(() => text().includes("On GitHub"), "the GitHub search results");
    expect(calls.findLast(([cmd]) => cmd === "github_repositories")?.[1]).toMatchObject({ query: "ultra" });
    expect(text()).toContain("Matches");
    await type(search, "zzz-none");
    await waitFor(() => text().includes("No repositories match."), "the empty search");
    await type(search, "");
    await click(repoRow("ultralytics/lite"));
    const worktree = await waitFor(() => document.querySelector<HTMLElement>("#new-worktree"), "the worktree switch");
    if (worktree.getAttribute("aria-checked") !== "true") await click(worktree);
    await type(
      await waitFor(() => document.querySelector<HTMLInputElement>("#worktree-branch"), "the branch field"),
      "fix-login",
    );
    const from = calls.length;
    const start = () => document.querySelector<HTMLButtonElement>('button[aria-label^="Start Codex"]');
    await waitFor(() => start()?.disabled === false, "Start Codex");
    await click(start());
    expect(await recorded("prepare_repository", from)).toMatchObject({
      owner: "ultralytics",
      name: "lite",
      local: null,
    });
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
  });

  test("a failed clone shows the failed step and Back returns to the choices", async () => {
    ipc.prepare_repository = () => {
      throw new Error("clone failed: network unreachable");
    };
    await click(button("New session"));
    await waitFor(() => dialog()?.textContent?.includes("ultralytics/lite"), "the repositories");
    await click(repoRow("ultralytics/lite"));
    const start = () => document.querySelector<HTMLButtonElement>('button[aria-label^="Start Claude Code"]');
    await waitFor(() => start()?.disabled === false, "Start Claude Code");
    await click(start());
    await waitFor(() => dialog()?.textContent?.includes("clone failed: network unreachable"), "the error");
    expect(dialog()?.querySelector('[aria-label="Failed"]')).not.toBeNull();
    // The worktree choice is remembered from the last session
    expect(dialog()?.textContent).toContain("Creating worktree");
    await click(byText("Back"));
    await waitFor(() => dialog()?.textContent?.includes("ultralytics/lite"), "the choices");
    await click(document.querySelector("#new-worktree"));
    expect(localStorage.getItem("lite.newSession.worktree.v1")).toBe("false");
    await press("Escape", "Escape");
    await waitFor(() => !dialog(), "the dialog to close");
  });

  test("signed out, the tab offers the GitHub CLI sign-in", async () => {
    ipc.github_repositories = () => ({ signedIn: false, repositories: [] });
    ipc.prepare_github = () => true;
    await click(button("New session"));
    const signIn = await waitFor(() => byText("Sign in with GitHub CLI"), "the sign-in button");
    expect(dialog()?.textContent).toContain("Connect GitHub");
    const from = calls.length;
    await click(signIn);
    await recorded("prepare_github", from);
    expect(((await recorded("spawn_session", from)) as Spawn).launch).toMatchObject({ agent: "shell" });
    await waitFor(() => document.body.textContent?.includes("Sign in · GitHub"), "the sign-in session");
    ipc.github_repositories = () => ({ signedIn: true, repositories: [] });
  });
});

describe("closing sessions", () => {
  test("a worktree session asks before deleting, and a failed removal restores the tab", async () => {
    const id = worktreeId;
    const worktreeState = {
      recorded: true,
      gone: false,
      force: true,
      changes: 2,
      changesTruncated: false,
      damaged: false,
    };
    ipc.worktree_state = () => ({ ...worktreeState, branch: "fix-login", path: "/home/lite/repos/lite-fix-login" });
    ipc.remove_worktree = () => {
      throw new Error("worktree is locked");
    };
    const from = calls.length;
    await contextMenu(row(id));
    expect(menuItem("Fork")).toBeUndefined();
    await click(menuItem("Close session"));
    await waitFor(
      () => dialog()?.textContent?.includes("uncommitted changes that will be lost"),
      "the worktree dialog",
    );
    expect(dialog()?.textContent).toContain("fix-login");
    await click(byText("Force delete worktree"));
    expect(await recorded("remove_worktree", from)).toEqual({ rootId: "worktree:1", force: true, dirtyCovered: true });
    await waitFor(
      () => document.body.textContent?.includes("local cleanup failed: Error: worktree is locked"),
      "the error",
    );
    await waitFor(() => row(id), "the restored row");
    expect(calls.slice(from).map(([cmd]) => cmd)).not.toContain("delete_session_data");
  });

  test("keeping the worktree forgets it and cleans up the session", async () => {
    const id = worktreeId;
    const from = calls.length;
    await click(await enabled(`Close ${row(id)?.querySelector("span.truncate")?.textContent}`));
    await click(await waitFor(() => byText("Keep worktree"), "the worktree dialog"));
    expect(await recorded("forget_worktree", from)).toEqual({ rootId: "worktree:1" });
    expect(await recorded("delete_session_data", from)).toMatchObject({ sessionId: id });
    expect(await recorded("revoke_directory", from)).toEqual({ rootId: "worktree:1" });
    await waitFor(() => !row(id), "the row to leave");
  });

  test("a Claude session forks into a new tab that continues the conversation", async () => {
    ipc.fork_source = () => "provider-session-1";
    const from = calls.length;
    await contextMenu(row(claudeId));
    await click(menuItem("Fork"));
    expect(await recorded("fork_source", from)).toMatchObject({ sessionId: claudeId, agent: "claude" });
    const launch = ((await recorded("spawn_session", from)) as Spawn).launch;
    expect(launch.sessionId).not.toBe(claudeId);
    expect(launch).toMatchObject({ agent: "claude" });
    await waitFor(() => row(launch.sessionId)?.textContent?.includes("(fork)"), "the fork's row");
  });

  test("Close all sessions from the command palette stops and cleans up every session", async () => {
    await press(IS_MAC ? "p" : "P", "KeyP", IS_MAC ? mod : { ...mod, shiftKey: true });
    const input = await waitFor(() => document.querySelector<HTMLInputElement>('[role="dialog"] input'), "the palette");
    await type(input, ">close all");
    const from = calls.length;
    await click(await waitFor(() => byText("Close all sessions"), "the command"));
    await click(await waitFor(() => byText("Close all sessions", "[role=dialog] button"), "the confirmation"));
    await waitFor(
      () => !document.querySelector('[data-slot="item"][data-context-session]:not([data-archived])'),
      "no sessions",
    );
    const stopped = calls.slice(from).filter(([cmd]) => cmd === "stop_session").length;
    expect(stopped).toBeGreaterThan(1);
    expect(calls.slice(from).filter(([cmd]) => cmd === "delete_session_data").length).toBe(stopped);
  });
});

describe("settings", () => {
  test("Accounts lists keys and sign-ins, and adds, replaces and removes a key", async () => {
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
      const { [String(name)]: _, ...rest } = keys;
      keys = rest;
    };
    await openSettings("Accounts");
    const text = () => dialog()?.textContent ?? "";
    await waitFor(() => text().includes("sk-pr…"), "the saved key");
    expect(text()).toContain("Signed in · Ultralytics · Team · dev@example.com");
    await click(byText("Add key"));
    await click(await waitFor(() => menuItem("Anthropic"), "the Anthropic item"));
    const key = await waitFor(() => field("Anthropic API key"), "the key field");
    await click(button("Show the key"));
    expect(key.type).toBe("text");
    await type(key, "short");
    await click(byText("Save key"));
    await waitFor(() => document.body.textContent?.includes("That key is too short"), "the save error");
    await type(key, "sk-ant-api-secret");
    const from = calls.length;
    await click(byText("Save key"));
    expect(await recorded("save_api_key", from)).toEqual({ name: "claude", key: "sk-ant-api-secret" });
    await waitFor(() => text().includes("sk-an…"), "the new key");
    await click(button("Remove the Anthropic key"));
    expect(await recorded("delete_api_key", from)).toEqual({ name: "claude" });
    await waitFor(() => !text().includes("sk-an…"), "the key to leave");
    await click(button("Replace the OpenAI key"));
    await waitFor(() => document.body.textContent?.includes("Replace OpenAI API key"), "the replace dialog");
    await click(byText("Cancel"));
    await press("Escape", "Escape");
    await waitFor(() => !dialog(), "settings to close");
  });

  test("adding an account checks its name and signs it in", async () => {
    await openSettings("Accounts");
    await click(byText("Add account"));
    await click(await waitFor(() => menuItem("Claude Code"), "the Claude Code item"));
    const name = await waitFor(() => field("Account name"), "the account field");
    await type(name, "Work Laptop");
    await waitFor(() => document.body.textContent?.includes("Use up to 32 lowercase letters"), "the name rule");
    await type(name, "work");
    const from = calls.length;
    await click(byText("Add account", "[role=dialog] button:not([aria-haspopup])"));
    expect(((await recorded("spawn_session", from)) as Spawn).launch).toMatchObject({
      agent: "claude",
      account: "work",
    });
    expect(JSON.parse(localStorage.getItem("lite.claudeAccounts.v1") ?? "[]")).toEqual(["work"]);
    await openSettings("Accounts");
    await click(await waitFor(() => button("Forget the work Claude Code account"), "the account row"));
    expect(JSON.parse(localStorage.getItem("lite.claudeAccounts.v1") ?? "[]")).toEqual([]);
    await press("Escape", "Escape");
  });

  test("a shortcut is recorded, refused when taken, and reset", async () => {
    await openSettings("Shortcuts");
    const change = () => button("Change the New session shortcut") ?? button("Press the new keys for New session");
    await click(change());
    const recorder = change() as HTMLButtonElement;
    keydown(recorder, "k");
    await waitFor(() => dialog()?.textContent?.includes("Hold Ctrl or Alt with the key."), "the modifier rule");
    keydown(recorder, "w", { ctrlKey: true, code: "KeyW" } as KeyboardEventInit);
    await waitFor(() => dialog()?.textContent?.includes("Already used by Close session or file."), "the conflict");
    keydown(recorder, "k", { altKey: true, code: "KeyK" } as KeyboardEventInit);
    await waitFor(() => button("Reset the New session shortcut"), "the reset button");
    expect(localStorage.getItem("lite.shortcuts.v1")).toContain("Alt+K");
    await click(button("Reset the New session shortcut"));
    expect(localStorage.getItem("lite.shortcuts.v1")).toBeNull();
    await press("Escape", "Escape");
  });

  test("General switches and the repositories folder reach the backend", async () => {
    ipc.notifications_supported = () => true;
    ipc.hide_hidden_files = () => true;
    ipc.choose_repositories_directory = () => "/home/lite/code";
    await openSettings("General");
    const from = calls.length;
    await click(await waitFor(() => switchFor("Show hidden files"), "the hidden files switch"));
    expect(await recorded("set_hide_hidden_files", from)).toEqual({ hide: false });
    await click(byText("Change…"));
    await waitFor(() => dialog()?.querySelector('[title="/home/lite/code"]'), "the new folder");
    await click(switchFor("SSH hosts"));
    expect(localStorage.getItem("lite.remoteSsh.v1")).toBe("true");
    await click(switchFor("Keep computer awake"));
    expect(localStorage.getItem("lite.keep-awake")).toBe("true");
    // On by default: turning it off is remembered, and turning it on asks the system, which can refuse
    await click(await waitFor(() => switchFor("Notifications"), "the notifications switch"));
    await waitFor(() => localStorage.getItem("lite.notifications") === "false", "notifications off");
    ipc.request_notification_permission = () => false;
    await click(switchFor("Notifications"));
    await recorded("request_notification_permission", from);
    await waitFor(() => dialog()?.textContent?.includes("Allow notifications for Lite"), "the refusal");
    await press("Escape", "Escape");
  });

  test("checking for updates shows the release notes and reports a failed install", async () => {
    let finish: (error: Error) => void = () => {};
    ipc.check_update = () => ({
      version: "0.1.0",
      notes: "## What's new\n\n- Faster startup by @octocat in https://github.com/ultralytics/lite/pull/300",
      available: true,
    });
    ipc.install_update = () => new Promise((_, reject) => (finish = reject));
    await openSettings("About");
    await click(byText("View repository"));
    expect(calls.findLast(([cmd]) => cmd === "open_url")?.[1]).toEqual({ url: "https://github.com/ultralytics/lite" });
    await click(byText("Check for updates"));
    await waitFor(() => dialog()?.textContent?.includes("is ready"), "the available update");
    await waitFor(() => dialog()?.querySelector('a[href="https://github.com/ultralytics/lite/pull/300"]'), "the notes");
    expect(dialog()?.querySelector('a[href="https://github.com/octocat"]')?.textContent).toBe("@octocat");
    await click(byText("Install and restart"));
    await waitFor(() => dialog()?.textContent?.includes("Downloading and installing"), "the install");
    const { emit } = await import("@tauri-apps/api/event");
    await emit("update-progress", 40);
    await waitFor(() => dialog()?.textContent?.includes("Downloading update"), "the progress bar");
    finish(new Error("signature mismatch"));
    await waitFor(() => dialog()?.textContent?.includes("Update failed: Error: signature mismatch"), "the failure");
    ipc.check_update = () => ({ version: "0.0.0", notes: "", available: false });
    await click(byText("Try again"));
    await waitFor(() => dialog()?.textContent?.includes("You have the latest version of Lite."), "the current state");
    await click(byText("Done"));
    await waitFor(() => !dialog(), "the dialog to close");
  });
});

describe("files", () => {
  test("Expand all walks the tree, and a file is revealed and deleted from its menu", async () => {
    const root = "/home/lite";
    const tree: Record<string, ReturnType<typeof entry>[]> = {
      [root]: [entry(`${root}/docs`, true), entry(`${root}/README.md`), entry(`${root}/old.log`)],
      [`${root}/docs`]: [entry(`${root}/docs/guide`, true), entry(`${root}/docs/intro.md`)],
      [`${root}/docs/guide`]: [entry(`${root}/docs/guide/setup.md`)],
    };
    ipc.list_directory = ({ path }) => ({ entries: tree[String(path)] ?? [], nextCursor: null });
    ipc.delete_entry = ({ path }) => {
      tree[root] = tree[root].filter((item) => item.path !== path);
    };
    const launch = await startAgent("Shell");
    expect(launch).toMatchObject({ agent: "shell", cwd: root });
    await click(button("Files"));
    await waitFor(() => fileRow(`${root}/README.md`), "the root listing");
    const from = calls.length;
    await contextMenu(fileRow(`${root}/README.md`));
    await click(menuItem("Expand all"));
    await waitFor(() => fileRow(`${root}/docs/guide/setup.md`), "the nested file");
    expect(
      calls
        .slice(from)
        .filter(([cmd]) => cmd === "list_directory")
        .map(([, args]) => args.path),
    ).toEqual([`${root}/docs`, `${root}/docs/guide`]);
    await contextMenu(fileRow(`${root}/old.log`));
    await click(menuItem("Open containing folder"));
    expect(await recorded("reveal_entry", from)).toMatchObject({ path: `${root}/old.log` });
    await contextMenu(fileRow(`${root}/old.log`));
    await click(menuItem("Delete file"));
    await click(await waitFor(() => byText("Delete File"), "the delete confirmation"));
    expect(await recorded("delete_entry", from)).toMatchObject({ path: `${root}/old.log` });
    await waitFor(() => !fileRow(`${root}/old.log`), "the deleted row");
    await click(button("Collapse all folders"));
    await waitFor(() => !fileRow(`${root}/docs/intro.md`), "the folders to collapse");
  });

  test("a Markdown preview opens web links in the browser and local links in the viewer", async () => {
    const files: Record<string, string> = {
      "/home/lite/README.md":
        "# Lite\n\nSee the [guide](docs/intro.md) or [the site](https://example.com).\n\n```ts\nconst x = 1;\n```\n",
      "/home/lite/docs/intro.md": "# Intro\n",
    };
    ipc.read_text_file = ({ path }) => ({ contents: files[String(path)], baseline: files[String(path)] });
    await click(button("Expand all folders"));
    await click(await waitFor(() => fileRow("/home/lite/README.md"), "the README row"));
    await click(await waitFor(() => byText("Preview", "[role=tab]"), "the Preview tab"));
    const link = (text: string) =>
      [...document.querySelectorAll(".markdown-viewer a")].find((anchor) => anchor.textContent === text);
    await click(await waitFor(() => link("the site"), "the web link"));
    expect(calls.findLast(([cmd]) => cmd === "open_url")?.[1]).toEqual({ url: "https://example.com" });
    expect(document.querySelector(".markdown-viewer .hljs")?.textContent).toBe("const x = 1;");
    const from = calls.length;
    await click(link("guide"));
    expect(await recorded("read_text_file", from)).toMatchObject({ path: "/home/lite/docs/intro.md" });
  });
});

describe("agent terminal", () => {
  test("copying a found match keeps its bold and italic as Markdown and HTML", async () => {
    await startAgent("Claude Code");
    await waitFor(terminalInput, "the terminal");
    await print("\x1b[1mBold claim\x1b[0m and \x1b[3mitalic note\x1b[0m end\r\n", "italic note end");
    keydown(terminalInput(), "f", { ...mod, keyCode: 70 });
    const find = await waitFor(
      () => document.querySelector<HTMLInputElement>('[data-context-zoom] input[aria-label="Find in terminal"]'),
      "the find bar",
    );
    await type(find, "Bold claim and italic note");
    await waitFor(
      () => / \/ 1/.test(document.querySelector("[data-context-zoom] [aria-live]")?.textContent ?? ""),
      "the match",
    );
    const clipboardData = new DataTransfer();
    const copy = new ClipboardEvent("copy", { bubbles: true, cancelable: true, clipboardData });
    terminalInput().dispatchEvent(copy);
    expect(copy.defaultPrevented).toBe(true);
    expect(clipboardData.getData("text/plain")).toBe("**Bold claim** and *italic note*");
    expect(clipboardData.getData("text/html")).toContain("<strong>Bold claim</strong>");
    keydown(find, "Escape");
  });
});

describe("session order", () => {
  test("dragging a row above another reorders the list, and dragging it onto the archive archives it", async () => {
    const order = () =>
      [...document.querySelectorAll<HTMLElement>('[data-slot="item"][data-context-session]:not([data-archived])')].map(
        (item) => item.dataset.contextSession,
      );
    const [first, second] = order();
    const drag = async (id: string | undefined, clientY: number) => {
      const item = row(id ?? "") as HTMLElement;
      const at = (type: string, y: number) =>
        item.dispatchEvent(
          new PointerEvent(type, {
            bubbles: true,
            cancelable: true,
            pointerId: 1,
            pointerType: "mouse",
            button: 0,
            clientX: 0,
            clientY: y,
          }),
        );
      at("pointerdown", 0);
      at("pointermove", clientY);
      await new Promise((resolve) => requestAnimationFrame(resolve));
      at("pointerup", clientY);
      await settle(0);
    };
    // Laid out by happy-dom, every row sits at the top: above it is before the first row, below it is the archive
    await drag(second, -10);
    await waitFor(() => order()[0] === second, "the new order");
    expect(order()[1]).toBe(first);
    expect(JSON.parse(localStorage.getItem("lite.sessionView.v1") ?? "{}")).toMatchObject({ sort: "manual" });
    const from = calls.length;
    await waitFor(
      () => row(second ?? "")?.querySelector('button[aria-label^="Archive"]:not(:disabled)'),
      "a settled session",
    );
    await drag(second, 10);
    expect(await recorded("stop_session", from)).toEqual({ sessionId: second });
    await waitFor(() => !order().includes(second), "the archived session");
  });
});

describe("agent setup", () => {
  test("a missing agent installs from its row, and one without an installer opens its setup guide", async () => {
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
    await click(button("New session"));
    await click(byText("Local"));
    const from = calls.length;
    await click(await enabled("Install Claude Code"));
    expect(await recorded("install_agent", from)).toEqual({ agent: "claude" });
    await waitFor(() => document.body.textContent?.includes("Claude Code installation complete"), "the toast");
    await waitFor(() => !button("Install Claude Code"), "the installed row");
    await click(await waitFor(() => byText("Set up"), "the setup button"));
    expect(await recorded("open_setup_docs", from)).toMatchObject({ agent: "gemini" });
    ipc.agent_availability = available;
    await press("Escape", "Escape");
    await waitFor(() => !dialog(), "the dialog to close");
  });
});

describe("GitHub activity", () => {
  test("pull requests and issues a session prints show in the Git tab and open on GitHub", async () => {
    ipc.github_items = ({ urls }) =>
      (urls as string[]).map((url) => ({
        url,
        title: url.includes("/pull/") ? "Speed up startup" : "Crash on resume",
        state: url.includes("/pull/") ? "merged" : "open",
        occurredAt: new Date(Date.now() - 3600000).toISOString(),
        updatedAt: null,
        additions: url.includes("/pull/") ? 12 : null,
        deletions: url.includes("/pull/") ? 3 : null,
        headBranch: null,
      }));
    await startAgent("Shell");
    await waitFor(terminalInput, "the terminal");
    const from = calls.length;
    await print(
      "Opened https://github.com/ultralytics/lite/pull/300 for https://github.com/ultralytics/lite/issues/12\r\n",
      "issues/12",
    );
    await click(button("Git"));
    const panel = () => document.querySelector('[role="tabpanel"]:not([hidden])')?.textContent ?? "";
    await waitFor(() => panel().includes("Speed up startup"), "the pull request");
    expect(await recorded("github_items", from)).toMatchObject({
      urls: expect.arrayContaining(["https://github.com/ultralytics/lite/pull/300"]),
    });
    for (const text of ["Crash on resume", "#300 · merged", "+12", "-3", "1 open"]) expect(panel()).toContain(text);
    await click(document.querySelector('button[data-context-url="https://github.com/ultralytics/lite/pull/300"]'));
    expect(calls.findLast(([cmd]) => cmd === "open_url")?.[1]).toEqual({
      url: "https://github.com/ultralytics/lite/pull/300",
    });
  });
});
