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
  await settle();
};
const mod = IS_MAC ? { metaKey: true } : { ctrlKey: true };
const button = (label: string) => document.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`);
const dialog = () => document.querySelector('[role="dialog"]');
const click = async (element: Element | null | undefined) => {
  (element as HTMLElement).click();
  await settle();
};
type Spawn = { output: { id: number }; launch: Record<string, unknown> & { sessionId: string; runId: string } };
const spawned = () => calls.findLast(([cmd]) => cmd === "spawn_session")?.[1] as Spawn | undefined;
// Bytes the PTY prints, delivered the way Rust sends them: in order through the session's output channel
let sent = 0;
const print = async (text: string) => {
  const channel = spawned()?.output;
  const internals = (window as unknown as { __TAURI_INTERNALS__: { runCallback: (id: number, data: unknown) => void } })
    .__TAURI_INTERNALS__;
  internals.runCallback(channel?.id ?? 0, { index: sent++, message: new TextEncoder().encode(text).buffer });
  await settle(150);
};
// The terminal loads lazily and fits its pane before the PTY is spawned
const until = async (ready: () => unknown) => {
  for (let wait = 0; !ready() && wait < 5000; wait += 25) await settle(25);
};
const byText = (text: string, selector = "button, [role=tab], [role=option]") =>
  [...document.querySelectorAll(selector)].find((element) => element.textContent?.trim() === text);

describe("app", () => {
  test("starts up through the native commands", async () => {
    await settle();
    const commands = calls.map(([cmd]) => cmd);
    for (const cmd of ["startup_ready", "local_repo", "notifications_supported"]) expect(commands).toContain(cmd);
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
    await until(() => start()?.disabled === false);
    await click(start());
    await until(spawned);
    expect(dialog()).toBeNull();
    expect(spawned()?.launch).toMatchObject({ agent: "shell", cwd: "/home/lite", resume: false });
  });

  test("output from the PTY reaches the terminal, the title, and the folder", async () => {
    await print("hello from the shell\r\n\x1b]0;build server\x07\x1b]7;file:///home/lite/repos/demo\x07");
    expect(document.querySelector(".xterm-rows")?.textContent).toContain("hello from the shell");
    expect(document.body.textContent).toContain("build server");
    expect(document.body.textContent).toContain("/home/lite/repos/demo");
    // Lite's private OSC 6973 reports activity without printing anything
    await print("\x1b]6973;lite-working\x07");
    expect(document.body.innerHTML).toContain("Connected, working");
    expect(document.querySelector(".xterm-rows")?.textContent).not.toContain("lite-working");
  });

  test("an exited session offers to resume and reattaches with resume", async () => {
    const { emit } = await import("@tauri-apps/api/event");
    const { sessionId, runId } = spawned()?.launch ?? { sessionId: "", runId: "" };
    await emit("pty-exit", { sessionId, runId });
    await settle();
    expect(document.body.textContent).toContain("This session is not running");
    await click(byText("Resume session"));
    expect(spawned()?.launch).toMatchObject({ sessionId, agent: "shell", resume: true });
    expect(spawned()?.launch.runId).not.toBe(runId);
    sent = 0;
  });

  test("the Git tab lists the changes and opens a diff", async () => {
    ipc.git_diff = ({ path }) =>
      `diff --git a/${path} b/${path}\n--- a/${path}\n+++ b/${path}\n@@ -1,2 +1,2 @@\n-old line\n+new line\n context\n`;
    await click(button("Git"));
    await until(() => button("View diff for src/app.ts"));
    const panel = document.querySelector('[role="tabpanel"]:not([hidden])')?.textContent ?? "";
    for (const text of ["Uncommitted changes", "2 to push", "app.ts", "notes.md", "+3"]) expect(panel).toContain(text);
    await click(button("View diff for src/app.ts"));
    await until(() => document.body.textContent?.includes("new line"));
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
    await until(() => row("src"));
    await click(row("src"));
    expect(row("src/app.ts")).not.toBeNull();
    await click(row("notes.md"));
    await until(() => document.querySelector(".cm-editor"));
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
