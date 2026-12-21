// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { useSyncExternalStore } from "react";

import { Kbd, KbdGroup } from "@/components/ui/kbd";

const SHORTCUTS_KEY = "lite.shortcuts.v1";

export const IS_MAC = navigator.platform.includes("Mac");

const EDIT_COMMANDS = ["cut", "copy", "paste", "selectAll"] as const;
export type EditCommand = (typeof EDIT_COMMANDS)[number];

export type ShortcutId =
  | "newSession"
  | "switchSession"
  | "closeSession"
  | "lastSession"
  | "nextSession"
  | "previousSession"
  | "nextAttention"
  | "settings"
  | "find"
  | EditCommand
  | "saveFile"
  | "zoomIn"
  | "zoomOut"
  | "zoomReset";

// A shortcut is written "Mod+Shift+P": modifiers in Mod, Alt, Shift order, then one key. Mod is ⌘ on
// macOS and Ctrl elsewhere, so one default reads the same on every keyboard.
export const SHORTCUTS: Record<ShortcutId, { label: string; keys: string }> = {
  newSession: { label: "New session", keys: "Mod+N" },
  switchSession: { label: "Switch session or run a command", keys: IS_MAC ? "Mod+P" : "Mod+Shift+P" },
  closeSession: { label: "Close session or file", keys: "Mod+W" },
  lastSession: { label: "Switch to last session", keys: IS_MAC ? "Control+Tab" : "Mod+Tab" },
  nextSession: { label: "Next session", keys: "Mod+Shift+]" },
  previousSession: { label: "Previous session", keys: "Mod+Shift+[" },
  nextAttention: { label: "Open the next session waiting on you", keys: "Mod+Shift+U" },
  settings: { label: "Open settings", keys: "Mod+," },
  find: { label: "Find in the focused panel", keys: "Mod+F" },
  cut: { label: "Cut", keys: "Mod+X" },
  copy: { label: "Copy", keys: "Mod+C" },
  paste: { label: "Paste", keys: "Mod+V" },
  selectAll: { label: "Select all", keys: "Mod+A" },
  saveFile: { label: "Save file", keys: "Mod+S" },
  zoomIn: { label: "Zoom in", keys: "Mod+=" },
  zoomOut: { label: "Zoom out", keys: "Mod+-" },
  zoomReset: { label: "Actual size", keys: "Mod+0" },
};

export const SHORTCUT_IDS = Object.keys(SHORTCUTS) as ShortcutId[];

// The keys Lite keeps as they are: they count or point rather than name one action, or they belong
// to the editor, whose keymap is CodeMirror's.
export const FIXED_SHORTCUTS: { title: string; rows: { label: string; keys: string[] }[] }[] = [
  {
    title: "Always",
    rows: [
      { label: "Open a session by its place in the list", keys: ["Mod+1…9"] },
      { label: "Undo or redo", keys: ["Mod+Z", IS_MAC ? "Mod+Shift+Z" : "Mod+Y"] },
      { label: "Move a session up or down the list", keys: ["Alt+ArrowUp", "Alt+ArrowDown"] },
      { label: "Next or previous match", keys: ["Enter", "Shift+Enter"] },
      { label: "Close a search, preview, or dialog", keys: ["Escape"] },
    ],
  },
  {
    title: "Editor",
    rows: [
      { label: "Go to line", keys: ["Mod+Alt+G"] },
      { label: "Go to the next or previous match", keys: ["Mod+G", "Mod+Shift+G"] },
      { label: "Add the next occurrence to the selection", keys: ["Mod+D"] },
      { label: "Select every occurrence", keys: ["Mod+Shift+L"] },
      { label: "Add a cursor above or below", keys: ["Mod+Alt+ArrowUp", "Mod+Alt+ArrowDown"] },
      {
        label: "Move or copy the line up or down",
        keys: ["Alt+ArrowUp", "Alt+ArrowDown", "Alt+Shift+ArrowUp", "Alt+Shift+ArrowDown"],
      },
      { label: "Insert a blank line", keys: ["Mod+Enter"] },
      { label: "Select the parent syntax", keys: ["Mod+I"] },
      { label: "Toggle a comment", keys: ["Mod+/"] },
      { label: "Indent or outdent", keys: ["Tab", "Shift+Tab"] },
      { label: "Indent or outdent the selection", keys: ["Mod+[", "Mod+]", "Mod+Alt+\\"] },
      { label: "Delete the line", keys: ["Mod+Shift+K"] },
      { label: "Jump to the matching bracket", keys: ["Mod+Shift+\\"] },
      { label: "Toggle a block comment", keys: ["Alt+Shift+A"] },
      { label: "Undo or redo a selection", keys: ["Mod+U", IS_MAC ? "Mod+Shift+U" : "Alt+U"] },
      {
        label: "Fold or unfold",
        keys: IS_MAC ? ["Mod+Alt+[", "Mod+Alt+]"] : ["Mod+Shift+[", "Mod+Shift+]"],
      },
    ],
  },
];

export const SESSION_NUMBER = /^Mod\+[1-9]$/;

export function fixedShortcut(combo: string, recording?: ShortcutId) {
  // The webview still handles native editing keys after a remap.
  const edit = EDIT_COMMANDS.find((id) => id !== recording && SHORTCUTS[id].keys === combo);
  if (edit) return SHORTCUTS[edit];
  return FIXED_SHORTCUTS.flatMap(({ rows }) => rows).find(({ keys }) =>
    keys.some((chord) => chord === combo || (chord === "Mod+1…9" && SESSION_NUMBER.test(combo))),
  );
}

function readOverrides(): Partial<Record<ShortcutId, string>> {
  try {
    const saved = JSON.parse(localStorage.getItem(SHORTCUTS_KEY) ?? "{}");
    return saved && typeof saved === "object" ? saved : {};
  } catch {
    return {};
  }
}

let overrides = readOverrides();
const listeners = new Set<() => void>();

export function shortcutKeys(id: ShortcutId): string {
  // A saved binding wins when an update or reset introduces a conflicting default.
  const { keys } = SHORTCUTS[id];
  return overrides[id] ?? (SHORTCUT_IDS.some((other) => overrides[other] === keys) ? "" : keys);
}

// A change stores only what differs from the defaults, so a reset is a removal and a fresh install
// starts with nothing written.
export function setShortcutKeys(id: ShortcutId, keys: string | null) {
  const next = { ...overrides };
  if (keys === null || keys === SHORTCUTS[id].keys) delete next[id];
  else next[id] = keys;
  saveShortcuts(next);
}

export function saveShortcuts(next: typeof overrides) {
  overrides = next;
  if (Object.keys(next).length) localStorage.setItem(SHORTCUTS_KEY, JSON.stringify(next));
  else localStorage.removeItem(SHORTCUTS_KEY);
  for (const listener of listeners) listener();
}

export function editShortcut(combo: string) {
  return EDIT_COMMANDS.find((id) => overrides[id] === combo);
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useShortcutKeys(id: ShortcutId): string {
  return useSyncExternalStore(subscribe, () => shortcutKeys(id));
}

interface Combo {
  mod: boolean;
  alt: boolean;
  shift: boolean;
  key: string;
}

function format(combo: Combo): string {
  const key = combo.key.length === 1 ? combo.key.toUpperCase() : combo.key;
  return [combo.mod && "Mod", combo.alt && "Alt", combo.shift && "Shift", key].filter(Boolean).join("+");
}

// Punctuation is named by its physical key so a chord reads the same whether or not Shift changed the
// character; letters and digits keep the character the layout gives them.
const CODE_KEYS: Record<string, string> = {
  Equal: "=",
  NumpadAdd: "=",
  Minus: "-",
  NumpadSubtract: "-",
  Comma: ",",
  Period: ".",
  Slash: "/",
  Backslash: "\\",
  BracketLeft: "[",
  BracketRight: "]",
  Semicolon: ";",
  Quote: "'",
  Backquote: "`",
};
const MODIFIER_KEYS = new Set(["Meta", "Control", "Alt", "Shift", "CapsLock", "Fn"]);

function eventKey(event: KeyboardEvent | { key: string; code: string }): string {
  const named = CODE_KEYS[event.code];
  if (named) return named;
  if (/^Numpad\d$/.test(event.code)) return event.code.slice(-1);
  return event.key.length === 1 ? event.key.toLowerCase() : event.key;
}

// The combo an event spells, or nothing while only modifiers are down. ⌘+ is ⌘= with Shift held, and
// every app reads it as zoom in, so that one key does not count Shift.
export function eventCombo(event: KeyboardEvent): string | undefined {
  // Command+Tab switches apps on macOS, so session switching uses physical Control there too.
  if (IS_MAC && event.ctrlKey && event.key === "Tab" && !event.metaKey && !event.altKey && !event.shiftKey)
    return "Control+Tab";
  if (MODIFIER_KEYS.has(event.key) || (IS_MAC ? event.ctrlKey : event.metaKey)) return;
  const key = eventKey(event);
  const mod = IS_MAC ? event.metaKey : event.ctrlKey;
  return format({ mod, alt: event.altKey, shift: event.shiftKey && key !== "=", key });
}

export function matchesShortcut(event: KeyboardEvent, id: ShortcutId): boolean {
  return eventCombo(event) === shortcutKeys(id);
}

export function zoomStep(combo: string) {
  if (combo === shortcutKeys("zoomIn")) return 1;
  if (combo === shortcutKeys("zoomOut")) return -1;
  if (combo === shortcutKeys("zoomReset")) return 0;
}

// Only explicit remaps take precedence over terminal bindings like Ctrl+W. Save belongs to the editor,
// and edit remaps are handled in capture phase (leaving Cut to the terminal).
export function isWorkspaceShortcut(combo: string): boolean {
  return (
    SESSION_NUMBER.test(combo) ||
    zoomStep(combo) !== undefined ||
    combo === shortcutKeys("lastSession") ||
    (!editShortcut(combo) && SHORTCUT_IDS.some((id) => id !== "saveFile" && overrides[id] === combo))
  );
}

const KEY_LABELS: Record<string, string> = {
  ArrowUp: "↑",
  ArrowDown: "↓",
  ArrowLeft: "←",
  ArrowRight: "→",
  Escape: "Esc",
  Enter: IS_MAC ? "↩" : "Enter",
  Backspace: IS_MAC ? "⌫" : "Backspace",
  Delete: IS_MAC ? "⌦" : "Del",
  " ": "Space",
  Control: "⌃",
  Tab: IS_MAC ? "⇥" : "Tab",
};

// The keys as they are printed on a keycap: glyphs on macOS, words elsewhere. Each entry is one cap.
function shortcutCaps(keys: string): string[] {
  if (!keys) return ["Unassigned"];
  return keys.split("+").map((part) => {
    if (part === "Mod") return IS_MAC ? "⌘" : "Ctrl";
    if (part === "Alt") return IS_MAC ? "⌥" : "Alt";
    if (part === "Shift") return IS_MAC ? "⇧" : "Shift";
    return KEY_LABELS[part] ?? (part.length === 1 ? part.toUpperCase() : part);
  });
}

// The caps as keycaps, one Kbd each.
export function ShortcutCaps({ keys }: { keys: string }) {
  return (
    <KbdGroup>
      {shortcutCaps(keys).map((cap) => (
        <Kbd key={cap}>{cap}</Kbd>
      ))}
    </KbdGroup>
  );
}

// The same keys as one word for a tooltip: "⌘⇧P" on macOS, "Ctrl+Shift+P" elsewhere.
export function shortcutText(id: ShortcutId): string {
  return shortcutCaps(shortcutKeys(id)).join(IS_MAC ? "" : "+");
}

// The keys spelled the way aria-keyshortcuts wants them.
export function shortcutAria(id: ShortcutId): string {
  return shortcutKeys(id)
    .split("+")
    .map((part) => (part === "Mod" ? (IS_MAC ? "Meta" : "Control") : part.length === 1 ? part.toUpperCase() : part))
    .join("+");
}
