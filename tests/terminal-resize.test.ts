// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { expect, test } from "bun:test";
import { Terminal } from "@xterm/xterm";
import { terminalSelection } from "../src/terminal";

const history = Array.from({ length: 100 }, (_, index) => `history ${index}\r\n`).join("");
const write = (terminal: Terminal, data: string) => new Promise<void>((resolve) => terminal.write(data, resolve));

test("growing a terminal preserves a TUI prompt and footer near the bottom", async () => {
  const terminal = new Terminal({ cols: 80, rows: 27 });
  try {
    await write(terminal, `${history}prompt> \r\nfooter\r\nstatus\r\n\x1b[3A`);
    const buffer = terminal.buffer.active;
    const cursorLine = buffer.baseY + buffer.cursorY;
    const cursorOffset = terminal.rows - buffer.cursorY;
    terminal.resize(80, 53);
    expect(terminal.rows - buffer.cursorY).toBe(cursorOffset);
    expect(buffer.baseY + buffer.cursorY).toBe(cursorLine);
    expect(buffer.getLine(buffer.baseY)?.translateToString(true)).toBe("history 51");
    expect(buffer.getLine(buffer.baseY + 51)?.translateToString(true)).toBe("status");
    expect(buffer.getLine(buffer.baseY + 52)?.translateToString(true)).toBe("");
    await write(terminal, "\rupdated> ");
    expect(buffer.getLine(cursorLine)?.translateToString(true)).toBe("updated> ");
  } finally {
    terminal.dispose();
  }
});

test("growing a cleared shell keeps its prompt at the top", async () => {
  const terminal = new Terminal({ cols: 80, rows: 27 });
  try {
    await write(terminal, `${history}\x1b[2J\x1b[Hprompt> `);
    const base = terminal.buffer.active.baseY;
    terminal.resize(80, 53);
    expect(terminal.buffer.active.baseY).toBe(base);
    expect(terminal.buffer.active.cursorY).toBe(0);
  } finally {
    terminal.dispose();
  }
});

test("growing an alternate screen keeps its cursor and contents", async () => {
  const terminal = new Terminal({ cols: 80, rows: 27 });
  try {
    await write(terminal, `${history}\x1b[?1049h\x1b[10;1Hprompt\r\nfooter\x1b[1A`);
    terminal.resize(80, 53);
    expect(terminal.buffer.active.type).toBe("alternate");
    expect(terminal.buffer.active.baseY).toBe(0);
    expect(terminal.buffer.active.cursorY).toBe(9);
    expect(terminal.buffer.active.getLine(10)?.translateToString(true)).toBe("footer");
  } finally {
    terminal.dispose();
  }
});

test("growing after reflow with no scrollback scans only existing lines", async () => {
  const terminal = new Terminal({ cols: 99, rows: 46, scrollback: 0 });
  try {
    await write(terminal, `${"line ".repeat(30)}\r\nprompt> \r\nfooter\r\n\x1b[2A`);
    terminal.resize(4, 27);
    await write(terminal, "\x1b[26;1H");
    terminal.resize(4, 53);
    expect(terminal.rows).toBe(53);
    await write(terminal, "ok");
    const buffer = terminal.buffer.active;
    expect(buffer.getLine(buffer.baseY + buffer.cursorY)?.translateToString(true)).toStartWith("ok");
  } finally {
    terminal.dispose();
  }
});

test("a narrow Codex table copies wide and wrapped cells into the correct Markdown columns", async () => {
  const terminal = new Terminal({ cols: 22 });
  try {
    terminal.open(document.createElement("div"));
    await write(
      terminal,
      [
        "   City     Notes",
        "  ━━━━━━━  ━━━━━━━━━",
        "   東京     a\\b |",
        "            two",
        "  ───────  ─────────",
        "            <three>",
      ].join("\r\n"),
    );
    terminal.selectLines(0, 5);
    const copy = terminalSelection(terminal, "codex");
    expect(copy.text).toBe("| City | Notes |\n| --- | --- |\n| 東京 | a\\\\b \\| two |\n|  | <three> |");
    expect(copy.html).toContain("<tr><td></td><td>&#60;three&#62;</td></tr>");
  } finally {
    terminal.dispose();
  }
});

test("wrapped bold phrases and bullet lists copy cleanly for Slack across harnesses", async () => {
  for (const [agent, gutter] of [
    ["claude", "⏺ "],
    ["codex", "• "],
    ["gemini", "✦ "],
  ] as const) {
    const terminal = new Terminal({ cols: 44 });
    try {
      terminal.open(document.createElement("div"));
      await write(
        terminal,
        [
          `${gutter}\x1b[1mOur bots now decide with Gemini Decision\x1b[0m`,
          "  \x1b[1m2 (PR https://example.com/pr/182)\x1b[0m",
          "",
          "  Two independent judges:",
          "  • \x1b[1mFewer\x1b[0m missed replies",
          "  • Same price: $0.10 per 1M tokens",
        ].join("\r\n"),
      );
      terminal.selectLines(0, 5);
      const copy = terminalSelection(terminal, agent);
      expect(copy.text).toBe(
        [
          "**Our bots now decide with Gemini Decision 2 (PR https://example.com/pr/182)**",
          "",
          "Two independent judges:",
          "",
          "- **Fewer** missed replies",
          "- Same price: $0.10 per 1M tokens",
        ].join("\n"),
      );
      expect(copy.html).toContain("<strong>Our bots now decide with Gemini Decision 2 (PR ");
      expect(copy.html).toContain("<ul><li><strong>Fewer</strong> missed replies</li><li>Same price:");
    } finally {
      terminal.dispose();
    }
  }
});

test("column-zero bullet lists in Antigravity keep their bullets on copy", async () => {
  const terminal = new Terminal({ cols: 60 });
  try {
    terminal.open(document.createElement("div"));
    await write(terminal, ["Summary:", "• First item", "• Second item"].join("\r\n"));
    terminal.selectLines(0, 2);
    const copy = terminalSelection(terminal, "gemini");
    expect(copy.text).toBe("Summary:\n\n- First item\n- Second item");
    expect(copy.html).toContain("<ul><li>First item</li><li>Second item</li></ul>");
  } finally {
    terminal.dispose();
  }
});
