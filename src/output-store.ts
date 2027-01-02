// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { invoke } from "@tauri-apps/api/core";
import type { Terminal } from "@xterm/xterm";

import type { Theme } from "@/theme";

export const MAX_OUTPUT_BYTES = 1_000_000;

interface Buffer {
  chunks: Uint8Array[];
  size: number;
  // Read as one stream, so neither a character nor a sequence split across two chunks is misread: the
  // decoder holds a character's remaining bytes and the tail holds an unfinished sequence.
  decoder: TextDecoder;
  tail: string;
  controlTail: string;
  themeReporting: boolean;
  backgroundActivity?: boolean;
  serviceTier?: string;
}

const buffers = new Map<string, Buffer>();
const listeners = new Map<string, Set<(data: Uint8Array) => void>>();
const terminalReaders = new Map<string, () => string>();
const terminalSnapshots = new Map<string, string>();
const terminalInputs = new Map<string, string>();
const terminalListeners = new Map<string, Set<() => void>>();
const notificationListeners = new Map<string, Set<() => void>>();

// Titles and working directories arrive whether or not the session is visible, so their shared OSC
// owner lives here where every session's output arrives rather than in the mounted terminal. Lite's
// Claude status line reports a parent waiting for subagents through a private OSC of its own, which
// stays invisible and reaches the same owner. One pass reads both: every byte a session prints comes
// through here, so a second pattern would be a second reading of all of it.
// biome-ignore lint/suspicious/noControlCharactersInRegex: a control sequence is defined by them
const METADATA = /\x1b\](0|2|7|6973);([^\x07\x1b]*)(?:\x07|\x1b\\)/g;
// A bare bell is the portable fallback used by agent harnesses and shells. Remove completed OSC first
// because their bell terminator is framing, not a notification of its own.
// biome-ignore lint/suspicious/noControlCharactersInRegex: a control sequence is defined by them
const OSC_OR_BELL = /\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|(\x07)/g;

// The same sequence begun but not yet terminated, which the chunk that ends it completes. A title may
// hold an escape of its own, so the payload ends only at a terminator, and a lone escape is kept
// because the bracket that makes it a title can be the first byte of the next chunk. That last part is
// where this parts company with the rule terminal.tsx applies to what is typed, which deliberately does
// not hold a lone escape back: there it is the Escape key, not the start of anything. Anything longer
// than a title could be is no longer one, so the wait is given up rather than grown.
// biome-ignore lint/suspicious/noControlCharactersInRegex: a control sequence is defined by them
const UNTERMINATED = /\x1b(?:\](?:(?!\x07|\x1b\\)[\s\S])*)?$/;
// The folder a session says it is in, as a path. A shell that leaves a bare % in its own path, or
// names a host no URL can hold, reports one that cannot be read back — and reading it is the last
// thing this file does before it records where the chunk left off, so a throw here would cost the
// session every title, folder and activity signal that followed as well. An unreadable path is
// simply not one, and the folder Lite already knows about stands.
function reportedPath(url: string): string {
  try {
    return decodeURIComponent(new URL(url).pathname).replace(/^\/([A-Za-z]:\/)/, "$1");
  } catch {
    return "";
  }
}
const MAX_TAIL = 512;
// Modern TUIs request a report whenever the terminal switches between dark and light. This state is
// read here, where every session's output arrives, so background sessions and trimmed buffers keep it.
// biome-ignore lint/suspicious/noControlCharactersInRegex: these are terminal control sequences
const THEME_CONTROL = /\x1b\[\?(2031([hl])|996n)/g;
const CONTROL_TAIL = 7;
let terminalTheme: Theme = "dark";

function themeReport(theme: Theme) {
  return theme === "dark" ? "\x1b[?997;1n" : "\x1b[?997;2n";
}

export function syncTerminalTheme(theme: Theme) {
  terminalTheme = theme;
  for (const [sessionId, buffer] of buffers) {
    if (buffer.themeReporting) writeSession(sessionId, themeReport(theme));
  }
}

// Returns the last title and directory the chunk set, empty when it set neither.
export function appendOutput(sessionId: string, bytes: Uint8Array) {
  const buffer = buffers.get(sessionId) ?? {
    chunks: [],
    size: 0,
    decoder: new TextDecoder(),
    tail: "",
    controlTail: "",
    themeReporting: false,
    backgroundActivity: undefined,
  };
  buffer.chunks.push(bytes);
  buffer.size += bytes.byteLength;
  while (buffer.size > MAX_OUTPUT_BYTES && buffer.chunks.length > 1) {
    const discarded = buffer.chunks.shift();
    if (discarded) buffer.size -= discarded.byteLength;
  }
  buffers.set(sessionId, buffer);
  for (const listener of listeners.get(sessionId) ?? []) listener(bytes);
  const decoded = buffer.decoder.decode(bytes, { stream: true });
  const controls = buffer.controlTail + decoded;
  const previous = buffer.controlTail.length;
  THEME_CONTROL.lastIndex = 0;
  for (let match = THEME_CONTROL.exec(controls); match; match = THEME_CONTROL.exec(controls)) {
    if (THEME_CONTROL.lastIndex <= previous) continue;
    if (match[1] === "996n") writeSession(sessionId, themeReport(terminalTheme));
    else buffer.themeReporting = match[2] === "h";
  }
  buffer.controlTail = controls.slice(-CONTROL_TAIL);

  const text = buffer.tail + decoded;
  let title = "";
  let path = "";
  let activity: boolean | undefined;
  let notification = false;
  let rebuildFinished = false;
  OSC_OR_BELL.lastIndex = 0;
  for (let match = OSC_OR_BELL.exec(text); !notification && match; match = OSC_OR_BELL.exec(text)) {
    const sequence = match[0];
    notification =
      Boolean(match[1]) ||
      (sequence.startsWith("\x1b]9;") && !sequence.startsWith("\x1b]9;4;")) ||
      sequence.startsWith("\x1b]99;") ||
      sequence.startsWith("\x1b]777;notify;");
  }
  METADATA.lastIndex = 0;
  for (let match = METADATA.exec(text); match; match = METADATA.exec(text)) {
    if (match[1] === "7") {
      if (match[2].startsWith("file://")) path = reportedPath(match[2]);
    } else if (match[1] === "6973") {
      if (match[2] === "lite-rebuild-finished") rebuildFinished = true;
      const working = match[2] === "lite-working";
      if (working || match[2] === "lite-idle") activity = working;
    } else {
      title = match[2];
      if (title.startsWith("lite-agy:")) {
        const state = title.split(" | ")[1];
        if (state === "working" || state === "idle") activity = state === "working";
      }
    }
  }
  const previousActivity = buffer.backgroundActivity;
  const activityChanged = activity !== undefined && activity !== previousActivity;
  if (activity !== undefined) buffer.backgroundActivity = activity;
  if (notification) notifySession(sessionId);
  const tail = text.match(UNTERMINATED)?.[0] ?? "";
  if (activity === undefined && tail.startsWith("\x1b]6973;lite-")) activity = false;
  buffer.tail = tail.length > MAX_TAIL ? "" : tail;
  return {
    title,
    path,
    activity,
    activityChanged,
    backgroundActivity: buffer.backgroundActivity,
    notification,
    rebuildFinished,
  };
}

export function subscribeOutput(sessionId: string, listener: (data: Uint8Array) => void) {
  const sessionListeners = listeners.get(sessionId) ?? new Set();
  sessionListeners.add(listener);
  listeners.set(sessionId, sessionListeners);
  buffers.get(sessionId)?.chunks.forEach(listener);
  return () => {
    sessionListeners.delete(listener);
  };
}

// The buffer is bytes because a terminal is bytes. Anything that wants to read back what a session
// said needs the same bytes as text, decoded as one stream so a character split across two chunks
// survives the join.
export function readTerminalStream(sessionId: string) {
  const buffer = buffers.get(sessionId);
  if (!buffer) return "";
  const decoder = new TextDecoder();
  return buffer.chunks.map((chunk) => decoder.decode(chunk, { stream: true })).join("") + decoder.decode();
}

// Acknowledge consumed bytes in batches below the native reader's backlog limit.
export function outputAcknowledgment(sessionId: string) {
  let bytes = 0;
  return (data: Uint8Array) => {
    bytes += data.byteLength;
    if (bytes < 64 * 1024) return;
    void invoke("acknowledge_output", { sessionId, bytes }).catch(() => {});
    bytes = 0;
  };
}

// The terminal owns what its control stream means. Consumers that need what a person can actually
// read ask that owner instead of guessing at cursor movement, erased lines, and soft wrapping.
export function connectTerminalOutput(sessionId: string, read: () => string) {
  terminalReaders.set(sessionId, read);
  return () => {
    if (terminalReaders.get(sessionId) !== read) return;
    terminalSnapshots.set(sessionId, read());
    terminalReaders.delete(sessionId);
  };
}

// Agent interfaces wrap their own text, so a terminal holds separate lines where a person reads one.
// A row continues the previous one when the wrapper cut a token too long for a row, or had no room for the
// row's first word; the continuation drops its indentation and a command or blockquote gutter. Output markers
// and table rows begin lines of their own.
const CONTINUATION_GUTTER = /^\s*(?:(?:[│▎]|(?<=\s)>)(?:\s+|$))?/;
const LINE_START = /^[\u2500-\u257f•⏺❯›⎿]/;
const BORDER = /[\u2500-\u257f]$/;

export function continuation(previous: string, row: string, cols: number, end = previous.length) {
  const from = CONTINUATION_GUTTER.exec(row)?.[0].length ?? 0;
  const word = row.slice(from).match(/^\S+/)?.[0];
  if (end <= from || !word || LINE_START.test(word) || BORDER.test(previous) || BORDER.test(row.trimEnd())) return;
  const width = cols - from;
  // Antigravity wraps its indented rows up to 3 columns short of the edge.
  const margin = from ? 3 : 1;
  const tail = previous.match(/\S+$/)?.[0] ?? "";
  const path = /[/\\]|\w[&=]/.test(tail);
  // A pane can cut a path at the edge or at its last fitting separator, and any word at a hyphen. A question mark
  // may end a sentence instead, other punctuation ends its token, and a new URL starts its own.
  const cut = /\w-$/.test(tail) || (path && (/[-/\\&=#]$/.test(tail) || (tail.endsWith("?") && word.includes("="))));
  const component = cut ? (word.match(/^[^/\\-]+[-/\\]?/)?.[0].length ?? 0) : 0;
  if (
    (!/[.,;:!]$/.test(tail) ||
      (path && (tail.endsWith(".") ? /^[a-z\d.]/.test(word) : tail.endsWith(":") && /^[\d/]/.test(word)))) &&
    !/^(?:https?|file):\/\//i.test(word) &&
    ((end >= cols - margin && (tail.length + word.length > width - margin || (path && /[/\\]|\.\w|:\d/.test(word)))) ||
      (component && end + component > cols - margin))
  )
    return { from, space: "" };
  if (end + word.length > cols - 3 && word.length < width) return { from, space: " " };
}

// What a person reads in the terminal: soft-wrapped rows and rows an agent wrapped itself are joined back
// into the lines they came from.
export function renderedOutput(terminal: Terminal) {
  let text = "";
  const { active, normal } = terminal.buffer;
  for (const buffer of active.type === "normal" ? [active] : [normal, active]) {
    if (text) text += "\n";
    let inputStart = -1;
    let inputEnd = -1;
    if (buffer === active) {
      inputStart = buffer.baseY + buffer.cursorY;
      inputEnd = inputStart;
      while (inputStart > 0 && buffer.getLine(inputStart)?.isWrapped) inputStart--;
      while (inputEnd + 1 < buffer.length && buffer.getLine(inputEnd + 1)?.isWrapped) inputEnd++;
    }
    let previous = "";
    for (let index = 0; index < buffer.length; index++) {
      // The cursor's logical line is still being typed or streamed. It becomes readable history only
      // after the terminal advances, which keeps partial URLs and PR numbers out of the inspector.
      if (index >= inputStart && index <= inputEnd) {
        previous = "";
        continue;
      }
      const line = buffer.getLine(index);
      if (!line) continue;
      const row = line.translateToString(true, 0, Math.min(line.length, terminal.cols));
      if (line.isWrapped) text += row;
      else {
        const join = continuation(previous, row, terminal.cols);
        text += join ? join.space + row.slice(join.from) : `${index ? "\n" : ""}${row}`;
      }
      previous = row.trimEnd();
    }
  }
  return text.slice(-MAX_OUTPUT_BYTES);
}

export function readTerminalOutput(sessionId: string) {
  return terminalReaders.get(sessionId)?.() ?? terminalSnapshots.get(sessionId) ?? readTerminalStream(sessionId);
}

// Codex reports its effective tier after the run state. Keep it with the live output, even when the
// terminal is hidden or the session has a user-chosen name.
export function recordCodexTier(sessionId: string, tier: string | undefined) {
  const buffer = buffers.get(sessionId);
  if (buffer) buffer.serviceTier = tier;
}

export function readCodexTier(sessionId: string) {
  return buffers.get(sessionId)?.serviceTier;
}

// What the user submitted is kept apart from what the terminal shows, so a reference the user typed still
// counts after the agent's interface redraws it away. Keep the same bound as terminal output.
export function recordTerminalInput(sessionId: string, input: string) {
  const current = terminalInputs.get(sessionId);
  terminalInputs.set(sessionId, `${current ? `${current}\n` : ""}${input}`.slice(-MAX_OUTPUT_BYTES));
}

export function readTerminalInput(sessionId: string) {
  return terminalInputs.get(sessionId) ?? "";
}

export function notifyTerminalOutput(sessionId: string) {
  for (const listener of terminalListeners.get(sessionId) ?? []) listener();
}

export function subscribeTerminalOutput(sessionId: string, listener: () => void) {
  const sessionListeners = terminalListeners.get(sessionId) ?? new Set();
  sessionListeners.add(listener);
  terminalListeners.set(sessionId, sessionListeners);
  return () => sessionListeners.delete(listener);
}

// A harness notifies when a turn ends or it needs the user, whether or not its terminal is visible.
export function notifySession(sessionId: string) {
  for (const listener of notificationListeners.get(sessionId) ?? []) listener();
}

export function subscribeNotifications(sessionId: string, listener: () => void) {
  const sessionListeners = notificationListeners.get(sessionId) ?? new Set();
  sessionListeners.add(listener);
  notificationListeners.set(sessionId, sessionListeners);
  return () => sessionListeners.delete(listener);
}

// A restarted process draws its own screen, so only its bytes are replayed; listeners and input stay.
export function resetOutput(sessionId: string) {
  buffers.delete(sessionId);
}

export function clearOutput(sessionId: string) {
  buffers.delete(sessionId);
  listeners.delete(sessionId);
  terminalReaders.delete(sessionId);
  terminalSnapshots.delete(sessionId);
  terminalInputs.delete(sessionId);
  terminalListeners.delete(sessionId);
  notificationListeners.delete(sessionId);
  writes.delete(sessionId);
}

// Everything written to a session goes out behind whatever was written before it. Each call across the
// bridge is dispatched on its own task, so two sent together can reach the pty in either order, and
// bytes that arrive out of order are bytes nobody typed. The order is kept per session and kept here,
// beside the buffers, so a terminal, a restart, and a command a tab was opened to run all share one
// queue rather than each holding its own — an order that only covers the keyboard is not an order.
const writes = new Map<string, Promise<unknown>>();

// Recovery replaces a process behind the same session id. Input arriving while it does waits in the
// existing per-session queue, and a failed replacement releases later writes instead of jamming it.
export function holdSessionWrites(sessionId: string, wait: Promise<unknown>) {
  writes.set(
    sessionId,
    (writes.get(sessionId) ?? Promise.resolve())
      .then(() => wait)
      .catch((reason) => console.error(`Lite could not recover session ${sessionId}:`, reason)),
  );
}

export function writeSession(sessionId: string, data: string, delay = 0) {
  writes.set(
    sessionId,
    (writes.get(sessionId) ?? Promise.resolve())
      .then(() => (delay ? new Promise((resolve) => setTimeout(resolve, delay)) : undefined))
      .then(() =>
        // A write that fails must not take the writes queued behind it with it, and a session whose pty
        // has gone is reported by the session itself; this is the only record that a keystroke was lost.
        invoke("write_session", { sessionId, data }).catch((reason) =>
          console.error(`Lite could not write to session ${sessionId}:`, reason),
        ),
      ),
  );
}
