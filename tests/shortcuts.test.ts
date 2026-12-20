// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { describe, expect, test } from "bun:test";

import { eventCombo, fixedShortcut, IS_MAC, matchesShortcut, setShortcutKeys } from "../src/shortcuts";

const key = (init: Partial<KeyboardEvent> & { key: string; code: string }) =>
  ({ metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...init }) as KeyboardEvent;
const mod = IS_MAC ? { metaKey: true } : { ctrlKey: true };

describe("shortcuts", () => {
  test("zoom in reads ⌘= and ⌘+ alike, from the main keys or the keypad", () => {
    expect(matchesShortcut(key({ key: "=", code: "Equal", ...mod }), "zoomIn")).toBe(true);
    expect(matchesShortcut(key({ key: "+", code: "Equal", shiftKey: true, ...mod }), "zoomIn")).toBe(true);
    expect(matchesShortcut(key({ key: "+", code: "NumpadAdd", ...mod }), "zoomIn")).toBe(true);
    expect(matchesShortcut(key({ key: "-", code: "Minus", ...mod }), "zoomOut")).toBe(true);
    expect(matchesShortcut(key({ key: "0", code: "Numpad0", ...mod }), "zoomReset")).toBe(true);
  });

  test("a recorded chord is spelled the way a default is, and then matched", () => {
    expect(eventCombo(key({ key: "Meta", code: "MetaLeft", metaKey: true }))).toBeUndefined();
    const combo = eventCombo(key({ key: "k", code: "KeyK", altKey: true, ...mod }));
    expect(combo).toBe("Mod+Alt+K");
    setShortcutKeys("settings", combo ?? null);
    expect(matchesShortcut(key({ key: "k", code: "KeyK", altKey: true, ...mod }), "settings")).toBe(true);
    expect(matchesShortcut(key({ key: ",", code: "Comma", ...mod }), "settings")).toBe(false);
    setShortcutKeys("settings", null);
    expect(matchesShortcut(key({ key: ",", code: "Comma", ...mod }), "settings")).toBe(true);
  });

  test("the other platform modifier cannot alter or trigger a binding", () => {
    const opposite = IS_MAC ? { ctrlKey: true } : { metaKey: true };
    expect(eventCombo(key({ key: "k", code: "KeyK", altKey: true, ...opposite }))).toBeUndefined();
    setShortcutKeys("settings", "Alt+K");
    expect(matchesShortcut(key({ key: "k", code: "KeyK", altKey: true, ...opposite }), "settings")).toBe(false);
    setShortcutKeys("settings", null);
  });

  test("recording keeps native and platform editor chords reserved", () => {
    expect(fixedShortcut("Mod+C", "copy")).toBeUndefined();
    expect(fixedShortcut("Mod+C", "paste")?.label).toBe("Copy");
    expect(fixedShortcut("Mod+Z")?.label).toContain("Undo");
    expect(fixedShortcut(IS_MAC ? "Mod+Alt+[" : "Mod+Shift+[")?.label).toContain("Fold");
    expect(fixedShortcut("Mod+1")?.label).toContain("place");
  });
});
