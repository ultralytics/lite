// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

// High-level tests of the app tests/setup.ts mounts: real React and components, native commands answered at the
// Tauri IPC boundary.

import { describe, expect, test } from "bun:test";
import { IS_MAC } from "../src/shortcuts";
import { calls } from "./setup";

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
