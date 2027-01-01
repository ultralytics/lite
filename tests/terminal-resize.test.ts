// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { expect, test } from "bun:test";
import { Terminal } from "@xterm/xterm";
import { terminalLinks, terminalSelection } from "../src/terminal";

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

test("wrapped OSC 8 links span all rows without merging separate links", async () => {
  const terminal = new Terminal({ cols: 40, rows: 20, allowProposedApi: true });
  try {
    const osc = (uri: string, label: string, id = "") =>
      `\x1b]8;${id ? `id=${id}` : ""};${uri}\x07${label}\x1b]8;;\x07`;
    const u1 = "https://github.com/ultralytics/lite/pull/362/files#diff-0123456789abcdef";
    const u2 = "https://github.com/ultralytics/lite/blob/main/src/terminal.tsx#L10-L20";
    const u3 = "https://example.com/short";
    await write(
      terminal,
      [
        `  ${osc(u1, "https://github.com/ultralytics/lite", "a1")}   `,
        `  ${osc(u1, "/pull/362/files#diff-0123456789abcd", "a1")}   `,
        `  ${osc(u1, "e", "a1")}`,
        `  ${osc(u2, "https://github.com/ultralytics/lite/")}`,
        `  │ ${osc(u2, "blob/main/src/terminal.tsx#L10-L20")}`,
        `  ${osc(u3, u3, "c1")}`,
        `  ${osc(u3, u3, "c1")}`,
      ].join("\r\n"),
    );
    const noop = () => {};
    const at = (y: number) => terminalLinks(terminal, y, noop, noop).map(({ text, range }) => ({ text, range }));
    const r1 = [{ text: u1, range: { start: { x: 3, y: 1 }, end: { x: 3, y: 3 } } }];
    expect(at(1)).toEqual(r1);
    expect(at(3)).toEqual(r1);
    expect(at(4)).toEqual([{ text: u2, range: { start: { x: 3, y: 4 }, end: { x: 38, y: 5 } } }]);
    expect(at(6)).toEqual([{ text: u3, range: { start: { x: 3, y: 6 }, end: { x: 27, y: 6 } } }]);
    expect(at(7)).toEqual([{ text: u3, range: { start: { x: 3, y: 7 }, end: { x: 27, y: 7 } } }]);
  } finally {
    terminal.dispose();
  }
});

test("rich copy formats Slack Markdown and HTML across Claude, Gemini, and Codex", async () => {
  const terminal = new Terminal({ cols: 70, allowProposedApi: true });
  try {
    terminal.open(document.createElement("div"));
    const url = "https://github.com/ultralytics/lite/blob/main/src/components/ui/button.tsx#L10-L20";
    // Claude: inline code, dim+italic wrapped blockquote URL + empty gutter, box table, highlighted code block
    await write(
      terminal,
      [
        "⏺ Run \x1b[38;5;153mbun run check\x1b[0m before merging.",
        "",
        "  \x1b[2m▎\x1b[0m",
        "  \x1b[2m▎ \x1b[22;3mQuote: https://github.com/ultralytics/lite/blob/main/src/component\x1b[0m",
        "  \x1b[2m▎ \x1b[22;3ms/ui/button.tsx#L10-L20\x1b[0m",
        "  \x1b[2m▎\x1b[0m",
        "",
        "  ┌────────┬─────────┐",
        "  │ Suite  │ Status  │",
        "  ├────────┼─────────┤",
        "  │ Bun    │ Pass    │",
        "  └────────┴─────────┘",
        "",
        "  bun run check",
        "  bun \x1b[36mtest\x1b[0m",
      ].join("\r\n"),
    );
    terminal.selectLines(0, 14);
    const claude = terminalSelection(terminal, "claude");
    expect(claude.text).toBe(
      [
        "Run `bun run check` before merging.",
        "",
        ">",
        `> Quote: ${url}`,
        ">",
        "",
        "| Suite | Status |",
        "| --- | --- |",
        "| Bun | Pass |",
        "",
        "```",
        "bun run check",
        "bun test",
        "```",
      ].join("\n"),
    );
    expect(claude.html).toContain("<code>bun run check</code>");
    expect(claude.html).toContain(`<blockquote><br>Quote: <a href="${url}">${url}</a><br></blockquote>`);
    expect(claude.html).toContain("<table><tr><th>Suite</th><th>Status</th></tr>");
    expect(claude.html).toContain("<pre><code>bun run check\nbun test</code></pre>");
    terminal.select(61, 3, 36);
    expect(terminalSelection(terminal, "claude").text).toBe("components/ui/button.tsx#L10-L20");

    // Gemini: first-line gutter bullet, hyphen wrap, │ blockquote, ───┼─── table (wrapped URL + empty cell), inline code, code block
    terminal.reset();
    await write(
      terminal,
      [
        "✦ • Check \x1b[94mselectedLines()\x1b[0m so narrow terminal panes keep every rich-",
        "  copy line intact.",
        "",
        "  │ Quoted from Antigravity",
        "",
        "   Tool   │ URL                    │ Notes",
        "  ────────┼────────────────────────┼───────",
        "   Gemini │ https://github.com/ult │ Pass",
        "          │ ralytics/lite/pull/363 │",
        "   Codex  │ https://example.com    │",
        "",
        "    \x1b[38;5;252mcargo \x1b[38;5;31mtest\x1b[0m",
      ].join("\r\n"),
    );
    terminal.selectLines(0, 11);
    expect(terminalSelection(terminal, "gemini").text).toBe(
      [
        "- Check `selectedLines()` so narrow terminal panes keep every rich-copy line intact.",
        "",
        "> Quoted from Antigravity",
        "",
        "| Tool | URL | Notes |",
        "| --- | --- | --- |",
        "| Gemini | https://github.com/ultralytics/lite/pull/363 | Pass |",
        "| Codex | https://example.com |  |",
        "",
        "```",
        "cargo test",
        "```",
      ].join("\n"),
    );

    // Codex: nested ◦ sub-bullets, soft-wrapped lavender quote, <url|label>, OSC 8 aliased link, RGB code block
    terminal.reset();
    await write(
      terminal,
      [
        "• • Parent item",
        "  ◦ Nested child",
        "",
        `  \x1b[38;5;225m> Quote: ${url}\x1b[0m`,
        "",
        "  See <https://example.com/a|Link A> and \x1b]8;;https://example.com/b\x07Link B\x1b]8;;\x07.",
        "",
        "  \x1b[38;2;137;180;250mbun\x1b[0m test",
      ].join("\r\n"),
    );
    terminal.selectLines(0, 8);
    const codex = terminalSelection(terminal, "codex");
    expect(codex.text).toBe(
      [
        "- Parent item",
        "  - Nested child",
        "",
        `> Quote: ${url}`,
        "",
        "See [Link A](https://example.com/a) and [Link B](https://example.com/b).",
        "",
        "```",
        "bun test",
        "```",
      ].join("\n"),
    );
    expect(codex.html).toContain('<a href="https://example.com/a">Link A</a>');
    expect(codex.html).toContain('<a href="https://example.com/b">Link B</a>');
    terminal.selectLines(4, 4);
    expect(terminalSelection(terminal, "codex").text).toBe("s/ui/button.tsx#L10-L20");
  } finally {
    terminal.dispose();
  }
});
