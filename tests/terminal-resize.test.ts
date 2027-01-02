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

test("a wrapped OSC 8 link opens its target from every row", async () => {
  const terminal = new Terminal({ cols: 40, rows: 4 });
  try {
    const url = "https://github.com/ultralytics/lite/blob/main/src/terminal.tsx";
    const link = (label: string) => `\x1b]8;;${url}#L10\x07${label}\x1b]8;;\x07`;
    await write(terminal, `  ${link(url.slice(0, 37))}\r\n  ${link(url.slice(37))}`);
    for (const y of [1, 2]) {
      const opened: string[] = [];
      const links = terminalLinks(
        terminal,
        y,
        (_, target) => opened.push(target),
        () => {},
      );
      for (const link of links) link.activate(new MouseEvent("click"), link.text);
      expect(links.map(({ range }) => range)).toEqual([{ start: { x: 3, y: 1 }, end: { x: 27, y: 2 } }]);
      expect(opened).toEqual([`${url}#L10`]);
    }
  } finally {
    terminal.dispose();
  }
});

test("rich copy turns each harness's drawing into Markdown and HTML", async () => {
  const terminal = new Terminal({ cols: 70 });
  const copy = async (agent: "claude" | "codex" | "gemini", rows: string[]) => {
    terminal.reset();
    await write(terminal, rows.join("\r\n"));
    terminal.selectLines(0, rows.length - 1);
    return terminalSelection(terminal, agent);
  };
  try {
    terminal.open(document.createElement("div"));
    const url = "https://github.com/ultralytics/lite/blob/main/src/components/ui/button.tsx#L10-L20";
    const claude = await copy("claude", [
      "⏺ Run \x1b[38;5;153mbun test\x1b[0m.",
      "",
      `  \x1b[2m▎\x1b[0m \x1b[3mQuote: ${url.slice(0, 59)}\x1b[0m`,
      `  \x1b[2m▎\x1b[0m \x1b[3m${url.slice(59)}\x1b[0m`,
      "",
      "  ┌───────┬────────┐",
      "  │ Suite │ Status │",
      "  ├───────┼────────┤",
      "  │ Bun   │ Pass   │",
      "  └───────┴────────┘",
      "",
      "  bun run check",
      "  bun \x1b[36mtest\x1b[0m",
    ]);
    const table = "| Suite | Status |\n| --- | --- |\n| Bun | Pass |";
    const code = "bun run check\nbun test";
    expect(claude.text).toBe(`Run \`bun test\`.\n\n> Quote: ${url}\n\n${table}\n\n\`\`\`\n${code}\n\`\`\``);
    expect(claude.html).toContain(`<blockquote>Quote: <a href="${url}">${url}</a></blockquote>`);
    expect(claude.html).toContain(`<pre><code>${code}</code></pre>`);
    // Part of a wrapped URL still joins, and code alone stays safe to paste into a shell.
    terminal.select(61, 2, 30);
    expect(terminalSelection(terminal, "claude").text).toBe(url.slice(50, 76));
    terminal.selectLines(11, 12);
    expect(terminalSelection(terminal, "claude").text).toBe(code);

    const gemini = await copy("gemini", [
      "  • Check \x1b[94mselectedLines()\x1b[0m so narrow terminal panes keep every rich-",
      "  copy line intact.",
      "",
      "  │ Quoted",
      "",
      "   Tool   │ URL                    │ Notes",
      "  ────────┼────────────────────────┼───────",
      "   Gemini │ https://github.com/ult │ Pass",
      "          │ ralytics/lite/pull/363 │",
      "   Codex  │ https://example.com    │",
    ]);
    expect(gemini.text).toBe(
      [
        "- Check `selectedLines()` so narrow terminal panes keep every rich-copy line intact.",
        "",
        "> Quoted",
        "",
        "| Tool | URL | Notes |",
        "| --- | --- | --- |",
        "| Gemini | https://github.com/ultralytics/lite/pull/363 | Pass |",
        "| Codex | https://example.com |  |",
      ].join("\n"),
    );

    const codex = await copy("codex", ["• • Parent", "  ◦ Nested", "", "  \x1b[38;5;225m> Quote\x1b[0m"]);
    expect(codex.text).toBe("- Parent\n  - Nested\n\n> Quote");
  } finally {
    terminal.dispose();
  }
});
