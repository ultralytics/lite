// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { expect, test } from "bun:test";
import { type ILink, Terminal } from "@xterm/xterm";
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

test("wrapped OSC 8 hyperlinks span every row they wrap across without merging separate links", async () => {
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
        // Antigravity/Claude: shared id with 3-col margin, trailing space padding, and a 1-char trailing row
        `  ${osc(u1, "https://github.com/ultralytics/lite", "a1")}   `,
        `  ${osc(u1, "/pull/362/files#diff-0123456789abcd", "a1")}   `,
        `  ${osc(u1, "e", "a1")}`,
        // Codex/Antigravity blockquote: reopened OSC 8 (different urlId, same URI) across gutter
        `  ${osc(u2, "https://github.com/ultralytics/lite/")}`,
        `  │ ${osc(u2, "blob/main/src/terminal.tsx#L10-L20")}`,
        // Separate consecutive identical links must stay distinct, even when a harness derives the id from the URL
        `  ${osc(u3, u3, "c1")}`,
        `  ${osc(u3, u3, "c1")}`,
      ].join("\r\n"),
    );
    const provider = (
      terminal as unknown as {
        _core: {
          _linkProviderService: { linkProviders: { provideLinks: (y: number, cb: (l?: ILink[]) => void) => void }[] };
        };
      }
    )._core._linkProviderService.linkProviders[0];
    const linksAt = (y: number) => {
      let found: ILink[] = [];
      provider.provideLinks(y, (links) => {
        found = links ?? [];
      });
      return found.map(({ text, range }) => ({ text, range }));
    };
    const expectedU1 = [{ text: u1, range: { start: { x: 3, y: 1 }, end: { x: 3, y: 3 } } }];
    expect(linksAt(1)).toEqual(expectedU1);
    expect(linksAt(2)).toEqual(expectedU1);
    expect(linksAt(3)).toEqual(expectedU1);
    const expectedU2 = [{ text: u2, range: { start: { x: 3, y: 4 }, end: { x: 38, y: 5 } } }];
    expect(linksAt(4)).toEqual(expectedU2);
    expect(linksAt(5)).toEqual(expectedU2);
    expect(linksAt(6)).toEqual([{ text: u3, range: { start: { x: 3, y: 6 }, end: { x: 27, y: 6 } } }]);
    expect(linksAt(7)).toEqual([{ text: u3, range: { start: { x: 3, y: 7 }, end: { x: 27, y: 7 } } }]);
  } finally {
    terminal.dispose();
  }
});

test("rich copy drops blockquote gutters when rejoining wrapped URLs", async () => {
  const terminal = new Terminal({ cols: 70 });
  try {
    terminal.open(document.createElement("div"));
    await write(
      terminal,
      [
        "  ▎",
        "  ▎ Quote: https://github.com/ultralytics/lite/blob/main/src/component",
        "  ▎ s/ui/button.tsx#L10-L20",
        "  ▎ Query: https://github.com/ultralytics/lite/issues/new?",
        "  ▎ expand=1&title=release-notes-with-long-suffix-filling-line-to-edge",
        "  ▎",
        "  > Quote: https://github.com/ultralytics/lite/blob/main/src/component",
        "  > s/ui/button.tsx#L10-L20",
      ].join("\r\n"),
    );
    const url = "https://github.com/ultralytics/lite/blob/main/src/components/ui/button.tsx#L10-L20";
    const queryUrl =
      "https://github.com/ultralytics/lite/issues/new?expand=1&title=release-notes-with-long-suffix-filling-line-to-edge";
    terminal.selectLines(0, 5);
    const claude = terminalSelection(terminal, "claude");
    expect(claude.text).toBe(["▎", `▎ Quote: ${url}`, `▎ Query: ${queryUrl}`, "▎"].join("\n"));
    expect(claude.html).toContain(`<a href="${url}">${url}</a>`);
    const escapedQuery = queryUrl.replaceAll("&", "&#38;");
    expect(claude.html).toContain(`<a href="${escapedQuery}">${escapedQuery}</a>`);
    // A selection that starts inside the cut word still rejoins it
    terminal.select(61, 1, 36);
    expect(terminalSelection(terminal, "claude").text).toBe("components/ui/button.tsx#L10-L20");
    terminal.selectLines(6, 7);
    const codex = terminalSelection(terminal, "codex");
    expect(codex.text).toBe(`> Quote: ${url}`);
    expect(codex.html).toContain(`<a href="${url}">${url}</a>`);
  } finally {
    terminal.dispose();
  }
});
