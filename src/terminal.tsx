// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { FitAddon, type ITerminalDimensions } from "@xterm/addon-fit";
import { type ISearchOptions, SearchAddon } from "@xterm/addon-search";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { type IBufferLine, type ILink, type ITheme, Terminal } from "@xterm/xterm";
import { ArrowDownToLine, ChevronDown, ChevronUp, Search, X } from "lucide-react";
import { type RefObject, useEffect, useRef, useState } from "react";
import "@xterm/xterm/css/xterm.css";

import { Button } from "@/components/ui/button";
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupInput } from "@/components/ui/input-group";
import { toast } from "@/components/ui/toast";
import {
  CONTINUATION_GUTTER,
  connectTerminalOutput,
  continuation,
  notifyTerminalOutput,
  readTerminalStream,
  recordTerminalInput,
  renderedOutput,
  subscribeOutput,
  writeSession,
} from "@/output-store";
import { eventCombo, IS_MAC, isWorkspaceShortcut, matchesShortcut } from "@/shortcuts";
import type { Theme } from "@/theme";
import { type Agent, type FileEntry, linkedFilePath } from "@/types";

// The pinned addon uses this option for its own automatic refresh, but omits it from its declarations.
declare module "@xterm/addon-search" {
  interface SearchAddon {
    findNext(term: string, searchOptions: ISearchOptions, internalOptions: { noScroll: boolean }): boolean;
  }
}

const ACKNOWLEDGE_BYTES = 64 * 1024;
const SEARCH_HIGHLIGHT_LIMIT = 5000;
const countFormat = new Intl.NumberFormat();
const searchHighlights: Record<Theme, { match: string; active: string }> = {
  light: { match: "#fff8c5", active: "#d4a72c" },
  dark: { match: "#5a4314", active: "#9e6a03" },
};

function searchOptions(theme: Theme): ISearchOptions {
  const highlights = searchHighlights[theme];
  return {
    decorations: {
      matchBackground: highlights.match,
      matchOverviewRuler: "#d4a72c",
      activeMatchBackground: highlights.active,
      activeMatchColorOverviewRuler: "#9a6700",
    },
  };
}

function refreshSearch(searchAddon: SearchAddon, query: string, theme: Theme) {
  // Rebuild highlights and keep the selected match without moving the viewport.
  searchAddon.clearDecorations();
  searchAddon.findNext(query, { ...searchOptions(theme), incremental: true }, { noScroll: true });
}

// Surface colors follow the app tokens; ANSI colors follow GitHub light and dark, matching the code preview.
const themes: Record<Theme, ITheme> = {
  light: {
    background: "#ffffff",
    foreground: "#0a0a0a",
    scrollbarSliderBackground: "#6e778166",
    scrollbarSliderHoverBackground: "#6e778199",
    scrollbarSliderActiveBackground: "#6e7781cc",
    cursor: "#0a0a0a",
    cursorAccent: "#ffffff",
    selectionBackground: "#0969da33",
    black: "#24292f",
    red: "#cf222e",
    green: "#116329",
    yellow: "#4d2d00",
    blue: "#0969da",
    magenta: "#8250df",
    cyan: "#1b7c83",
    white: "#6e7781",
    brightBlack: "#57606a",
    brightRed: "#a40e26",
    brightGreen: "#1a7f37",
    brightYellow: "#633c01",
    brightBlue: "#218bff",
    brightMagenta: "#a475f9",
    brightCyan: "#3192aa",
    brightWhite: "#8c959f",
  },
  dark: {
    background: "#0a0a0a",
    foreground: "#fafafa",
    scrollbarSliderBackground: "#8b949e66",
    scrollbarSliderHoverBackground: "#8b949e99",
    scrollbarSliderActiveBackground: "#8b949ecc",
    cursor: "#fafafa",
    cursorAccent: "#0a0a0a",
    selectionBackground: "#58a6ff40",
    black: "#484f58",
    red: "#ff7b72",
    green: "#3fb950",
    yellow: "#d29922",
    blue: "#58a6ff",
    magenta: "#bc8cff",
    cyan: "#39c5cf",
    white: "#b1bac4",
    brightBlack: "#6e7681",
    brightRed: "#ffa198",
    brightGreen: "#56d364",
    brightYellow: "#e3b341",
    brightBlue: "#79c0ff",
    brightMagenta: "#d2a8ff",
    brightCyan: "#56d4dd",
    brightWhite: "#ffffff",
  },
};

// A control sequence is an escape followed by a string terminator for OSC and DCS, a final byte for
// CSI and SS3, or a single byte for the rest.
// biome-ignore lint/suspicious/noControlCharactersInRegex: a control sequence is defined by them
const SEQUENCES = /\x1b(?:[\]P][\s\S]*?(?:\x07|\x1b\\)|\[[\x30-\x3f]*[ -/]*[@-~]|O[@-~]|[\s\S])/g;

// The same sequence introduced but not yet terminated. A lone escape is deliberately not one of these:
// it is the Escape key, and holding it back would swallow the next character typed.
// biome-ignore lint/suspicious/noControlCharactersInRegex: a control sequence is defined by them
const PARTIAL = /\x1b(?:[\]P](?:(?!\x07|\x1b\\)[\s\S])*|\[[\x30-\x3f]*[ -/]*|O)$/;

// Paths need a separator, :line or an underlined filename so Node.js stays prose. Quoting permits spaces;
// unquoted paths stop at prose punctuation. Never start inside a URL or a longer path. A lowercase
// host such as example.com/page starts a web address, which keeps its query and fragment.
const FILE_PATH =
  /(?<![\p{L}\p{N}\p{M}_@+.~:/\\-])(?:(['"`])([^'"`\r\n]+)\1|((?:file:\/\/[^\s'"`<>()[\]]+|((?:[a-z\d-]+\.)+[a-z]{2,})(?=\/)[\p{L}\p{N}\p{M}_.~:/?#@!$&+,;=%[\]-]+(?<![.,;:!?\]])|(?:~[\\/]|[A-Za-z]:[\\/]|[\\/]{1,2})?(?:[\p{L}\p{N}\p{M}_@+.-]+[\\/])*[\p{L}\p{N}\p{M}_@+.-]+[\\/]?)))(?::(\d+)(?::\d+)?)?/gu;

// Shared with rich copy. URLs can contain balanced parentheses and end before prose punctuation.
const LINK =
  /(https?:\/\/(?:\([^\s()<>"']*\)|[^\s()<>"'*`{}|\\^])*(?:\([^\s()<>"']*\)|[^\s()<>"'*`{}|\\^.,;:!?~[\]]))/i;

type OscCell = { hasExtendedAttrs?(): number; extended?: { urlId?: number } };
type OscCore = {
  _linkProviderService?: { linkProviders: unknown[] };
  _oscLinkService?: { getLinkData(id: number): { uri: string } | undefined };
};

function oscIdAt(
  line: IBufferLine | undefined,
  x: number,
  cell: ReturnType<Terminal["buffer"]["active"]["getNullCell"]>,
) {
  const loaded = line?.getCell(x, cell) as OscCell | undefined;
  return loaded?.hasExtendedAttrs?.() ? (loaded.extended?.urlId ?? 0) : 0;
}

// Read the same logical link from any of its rows, whether xterm or the program drew the wrap.
export function terminalLinks(
  terminal: Terminal,
  y: number,
  open: (event: MouseEvent, path: string, line?: number) => void,
  hover: (url?: string) => void,
): ILink[] {
  const buffer = terminal.buffer.active;
  const cell = buffer.getNullCell();
  const osc = (terminal as unknown as { _core?: OscCore })._core?._oscLinkService;
  const oscId = (line: IBufferLine | undefined, x: number) => oscIdAt(line, x, cell);
  // Wrap decisions use columns. A wide glyph occupies two, and a combining sequence occupies one.
  const layout = (row: number) => {
    const line = buffer.getLine(row);
    let columns = "";
    for (let x = 0; line && x < terminal.cols && line.getCell(x, cell); x++)
      columns += cell.getChars()[0] || (cell.getWidth() ? " " : "_");
    return columns;
  };
  const softWrap = { from: 0, space: "" };
  const wrap = (row: number) => {
    if (buffer.getLine(row)?.isWrapped) return softWrap;
    const prev = layout(row - 1).trimEnd();
    const next = layout(row);
    const join = continuation(prev, next, terminal.cols);
    if (join) return join;
    if (!osc || !prev) return;
    const from = CONTINUATION_GUTTER.exec(next)?.[0].length ?? 0;
    const id = oscId(buffer.getLine(row - 1), prev.length - 1);
    if (id && id === oscId(buffer.getLine(row), from) && !/^(?:https?|file):\/\//i.test(next.slice(from)))
      return { from, space: "" };
  };
  let first = y - 1;
  while (first > 0 && wrap(first)) first--;
  let text = "";
  const rows: { line: IBufferLine; from: number; start: number; end: number }[] = [];
  for (let row = first, join: ReturnType<typeof wrap> = softWrap; join; join = wrap(++row)) {
    const line = buffer.getLine(row);
    if (!line) break;
    const drawn = line.translateToString(true, join.from, terminal.cols);
    text += join.space;
    const start = text.length;
    text += buffer.getLine(row + 1)?.isWrapped ? drawn : drawn.trimEnd();
    rows.push({ line, from: join.from, start, end: text.length });
  }

  // Resolve only matched endpoints to cells. A quoted path can span a whole paragraph of word wraps.
  const point = (index: number, last: boolean) => {
    const i = rows.findIndex((row) => index < row.end);
    const { line, from, start } = rows[i];
    let x = from;
    let offset = start;
    for (; line.getCell(x, cell); x++) {
      if (!cell.getWidth()) continue;
      offset += cell.getChars().length || 1;
      if (index < offset) break;
    }
    return { x: index < start ? Math.max(1, from) : x + (last ? cell.getWidth() : 1), y: first + i + 1 };
  };
  const links: ILink[] = [];
  const oscCells = new Set<number>();
  if (osc) {
    let active: { uri: string; start: { x: number; y: number }; end: { x: number; y: number } } | undefined;
    const flush = () => {
      if (active && active.start.y <= y && active.end.y >= y) {
        const { uri, start, end } = active;
        links.push({
          range: { start, end },
          text: uri,
          activate: (event) => open(event, uri),
          hover: () => hover(uri),
          leave: () => hover(),
        });
      }
      active = undefined;
    };
    for (const [i, row] of rows.entries()) {
      const rowY = first + i + 1;
      const startX = row.from;
      const startsUrl = /^(?:https?|file):\/\//i.test(row.line.translateToString(true, startX).trimStart());
      let endX = Math.min(terminal.cols, row.line.length);
      while (endX > startX && !oscId(row.line, endX - 1) && !cell.getChars().trim()) endX--;
      for (let x = startX; x < endX; x++) {
        const id = oscId(row.line, x);
        const uri = id ? osc.getLinkData(id)?.uri : undefined;
        if (!uri) {
          flush();
          continue;
        }
        if (rowY === y) oscCells.add(x + 1);
        if (active?.uri === uri && !(x === startX && i > 0 && startsUrl)) active.end = { x: x + 1, y: rowY };
        else {
          flush();
          active = { uri, start: { x: x + 1, y: rowY }, end: { x: x + 1, y: rowY } };
        }
      }
    }
    flush();
  }
  const hovered = rows[y - 1 - first];
  const add = (start: number, label: string, target: string, line?: number) => {
    const end = start + label.length - 1;
    if (start < hovered.end && end >= hovered.start) {
      const range = { start: point(start, false), end: point(end, true) };
      const from = range.start.y < y ? 1 : range.start.x;
      const to = range.end.y > y ? terminal.cols : range.end.x;
      for (let col = from; col <= to; col++) if (oscCells.has(col)) return;
      links.push({
        range,
        text: label,
        activate: (event) => open(event, target, line),
        hover: () => hover(target),
        leave: () => hover(),
      });
    }
  };
  let offset = 0;
  for (const [i, part] of text.split(LINK).entries()) {
    const base = offset;
    offset += part.length;
    if (i % 2) {
      if (URL.canParse(part)) add(base, part, part);
      continue;
    }
    for (const { 0: link, 1: quote, 2: quoted, 3: plain, 4: host, 5: suffix, index } of part.matchAll(FILE_PATH)) {
      const value = quoted ?? plain.replace(/\.+$/, "");
      const [path, embeddedLine] = value.split(/:(\d+)(?::\d+)?$/);
      const line = suffix ?? embeddedLine;
      const start = index + (quote ? 1 : 0);
      if (/^(?!file:)[a-z][a-z\d+.-]*:\/\//i.test(path)) continue;
      if (!/[\\/]/.test(path)) {
        if (!/(?<!\.)\.[A-Za-z]\w*$/.test(path)) continue;
        if (!line) {
          const { x, y } = point(base + start, false);
          if (!rows[y - first - 1].line.getCell(x - 1, cell)?.isUnderline()) continue;
        }
      }
      const label = suffix ? part.slice(start, index + link.length) : value;
      add(
        base + start,
        label,
        host && !line ? `https://${value}` : path.replace(/^@/, ""),
        line ? Number(line) : undefined,
      );
    }
  }
  return links;
}

// Each harness's 2-column response gutter (marker + 2-space body).
const GUTTER: Partial<Record<Agent, RegExp>> = {
  claude: /^(?:⏺ | {2})/,
  codex: /^(?:• | {2})/,
  gemini: /^(?:✦ | {2})/,
};
const LIST_ITEM = /^( *)(?:([-*•●◦▪‣])|(\d{1,3})[.)]) +(.*)$/;
// Where a row's wrapped continuation starts: under its text, past any marker before it.
const CONTINUATION = /^ *(?:(?:[-*•●◦▪‣⏺✦❯›>▎│⎿]|\d{1,3}[.)]) +)*/;
const QUOTE_LINE = /^ *(>|▎|│)(?: (.*)|$)/;
const HEADING = /^#{1,6} /;
const TABLE = /[━┌┐└┘├┤┬┴┼]|│[^│]*│/;
const SLACK_LINK = /<(https?:\/\/[^|>\s]+)\|([^>]+)>/g;
const HTML_LINK = new RegExp(`${SLACK_LINK.source}|${LINK.source}`, "gi");
// Each style's HTML tag and the Markdown that marks it (code is innermost).
const STYLES = [
  ["code", "`"],
  ["strong", "**"],
  ["em", "*"],
  ["del", "~~"],
];

// A selected row as the CLI drew it: each character's style and OSC 8 target, the column the row ends at,
// its continuation and indent columns, its content offset in `text`, its drawn text even where unselected,
// its first word width, and whether it belongs to a table or fenced code block.
type Line = {
  y: number;
  text: string;
  drawn: string;
  styles: number[];
  links: string[];
  end: number;
  lead: number;
  indent: number;
  cut: number;
  word: number;
  quote: string;
  table: boolean;
  code: boolean;
  codeToken: boolean;
};

type RichSpan = { text: string; styles: number[]; links: string[] };
type TableCell = RichSpan & { end: number };

function escapeHtml(text: string) {
  return text.replace(/[&<>"]/g, (character) => `&#${character.charCodeAt(0)};`);
}

// Each run of one style and link target, wrapped around its words while leading and trailing spaces stay outside.
function styledRuns(
  text: string,
  styles: number[],
  links: string[] | undefined,
  wrap: (body: string, style: number, uri: string) => string,
) {
  let out = "";
  for (let start = 0, end = 1; start < text.length; start = end++) {
    while (end < text.length && styles[end] === styles[start] && (links?.[end] ?? "") === (links?.[start] ?? "")) end++;
    const segment = text.slice(start, end);
    const trimmed = segment.trimStart();
    const body = trimmed.trimEnd();
    const rawUri = links?.[start] ?? "";
    // Emit an aliased http(s) OSC 8 target only when the URL is not already printed verbatim or immediately after.
    const uri =
      /^https?:\/\//i.test(rawUri) &&
      !LINK.test(body) &&
      !text.slice(end).trimStart().replace(/^\(/, "").startsWith(rawUri)
        ? rawUri
        : "";
    const style = styles[start] & 1 && body.match(LINK)?.[0] === body ? styles[start] & ~1 : styles[start];
    out +=
      segment.slice(0, segment.length - trimmed.length) + (body && wrap(body, style, uri)) + trimmed.slice(body.length);
  }
  return out;
}

function inlineHtml(text: string, styles: number[], links?: string[]) {
  const html = styledRuns(text, styles, links, (body, style, uri) => {
    let run = "";
    if (style & 1) run = escapeHtml(body);
    else {
      let at = 0;
      for (const m of body.matchAll(HTML_LINK)) {
        run += escapeHtml(body.slice(at, m.index));
        run += `<a href="${escapeHtml(m[1] ?? m[0])}">${escapeHtml(m[2] ?? m[0])}</a>`;
        at = m.index + m[0].length;
      }
      run += escapeHtml(body.slice(at));
    }
    for (const [bit, [tag]] of STYLES.entries()) if (style & (1 << bit)) run = `<${tag}>${run}</${tag}>`;
    return uri ? `<a href="${escapeHtml(uri)}">${run}</a>` : run;
  });
  // HTML collapses a run of spaces, so all but the last are kept as non-breaking ones.
  return html.replace(/ (?= )/g, "&nbsp;");
}

// Codex draws a heading bold behind its # markers; a # comment in code is not bold.
function headingMarker(text: string, styles: number[]) {
  const head = text.trimStart();
  const marker = HEADING.exec(head)?.[0].length ?? 0;
  return marker && styles[text.length - head.length + marker] & 2 ? marker : 0;
}

// Slack pastes plain text that looks like Markdown, such as a list, as Markdown and ignores the HTML, so the
// text carries the same emphasis. Codex already marks its styled headings with #.
function inlineMarkdown(text: string, styles: number[], links?: string[]) {
  if (headingMarker(text, styles)) return text;
  return styledRuns(text, styles, links, (body, style, uri) => {
    if (!(style & 1)) body = body.replace(SLACK_LINK, "[$2]($1)");
    for (const [bit, [, mark]] of STYLES.entries()) {
      if (!(body && style & (1 << bit))) continue;
      if (bit === 0) {
        let fence = "`";
        while (body.includes(fence)) fence += "`";
        body = `${fence}${body.startsWith("`") || body.endsWith("`") ? ` ${body} ` : body}${fence}`;
      } else body = mark + body + mark;
    }
    return uri ? `[${body}](${uri})` : body;
  });
}

// Only Gemini uses │ for blockquotes; Claude uses ▎ and Codex uses > (Codex uses │ for command output).
function quoteMatch(text: string, agent: Agent) {
  const match = QUOTE_LINE.exec(text);
  return match && (match[1] !== "│" || agent === "gemini") ? match : null;
}

// The CLIs draw Markdown as styled cells and break a paragraph wherever its next word stops fitting, so a
// row rejoins the one above it when that row had no room left for the row's first word.
function selectedLines(terminal: Terminal, selection: string, agent: Agent) {
  const range = terminal.getSelectionPosition();
  const buffer = terminal.buffer.active;
  const scratch = buffer.getNullCell();
  const osc = (terminal as unknown as { _core?: OscCore })._core?._oscLinkService;
  const rows: Line[] = [];
  let read = "";
  let lastQuote = "";
  let lastQuoteFg = -1;
  const rowQuote = (target: IBufferLine | undefined, text: string) => {
    const quote = quoteMatch(text.replace(/^[⏺•✦] /, "  "), agent)?.[1] ?? "";
    const markerX = quote === ">" ? text.indexOf(">") : -1;
    const cell = markerX >= 0 ? target?.getCell(markerX) : undefined;
    const quoteFg = cell && cell.getFgColorMode() >> 24 === 2 ? cell.getFgColor() : -1;
    return { quote, quoteFg };
  };
  for (let y = range?.start.y ?? 0; range && y <= range.end.y; y++) {
    const row = buffer.getLine(y);
    const from = y === range.start.y ? range.start.x : 0;
    const wrapped = Boolean(row?.isWrapped);
    const drawn = row?.translateToString(true).trimEnd() ?? "";
    const hasGutter = !wrapped && (GUTTER[agent] ?? /^ {2}/).test(drawn);
    const indent = CONTINUATION_GUTTER.exec(hasGutter ? `  ${drawn.slice(2)}` : drawn)?.[0].length ?? 0;
    const stripGutter = from === 0 && hasGutter;
    if (!wrapped || !rows.length) {
      let head = y;
      while (head > 0 && buffer.getLine(head)?.isWrapped) head--;
      const headRow = buffer.getLine(head);
      ({ quote: lastQuote, quoteFg: lastQuoteFg } = rowQuote(
        headRow,
        head === y ? drawn : (headRow?.translateToString(true).trimEnd() ?? ""),
      ));
    }
    const line: Line = {
      y,
      text: "",
      drawn,
      styles: [],
      links: [],
      end: from,
      lead: CONTINUATION.exec(drawn)?.[0].length ?? 0,
      indent,
      cut: indent,
      word: 0,
      quote: lastQuote,
      table: false,
      code: false,
      codeToken: false,
    };
    const claudeQuote = agent === "claude" && lastQuote === "▎";
    // The columns the row's first word spans, which wide characters make wider than its length.
    let word = -1;
    let gap = -1;
    // The whole row is measured, though only the selected part of it is copied.
    for (let x = 0; x < terminal.cols; x++) {
      const cell = row?.getCell(x);
      if (!cell?.getWidth()) continue;
      const rawChars = cell.getChars();
      const chars = rawChars || " ";
      const normalized = chars === "\u00a0" ? " " : chars;
      if (normalized !== " ") {
        line.end = x + cell.getWidth();
        if (x >= line.indent && word < 0) word = x;
      } else if (word >= 0 && gap < 0) gap = x;
      if (x < from || x >= (y === range.end.y ? range.end.x : terminal.cols)) continue;
      line.text += normalized;
      const urlId = osc ? oscIdAt(row, x, scratch) : 0;
      const uri = urlId ? (osc?.getLinkData(urlId)?.uri ?? "") : "";
      const fgMode = cell.getFgColorMode() >> 24;
      const fg = cell.getFgColor();
      const hasBg = cell.getBgColorMode() !== 0;
      const unstyled = !cell.isBold() && !cell.isItalic() && !cell.isStrikethrough() && !cell.isDim() && !uri && !hasBg;
      const inlineCode =
        unstyled &&
        (agent === "gemini"
          ? fgMode === 1 && !cell.isUnderline() && (fg === 4 || fg === 6 || fg === 12 || fg === 14)
          : fgMode === 2 && (agent === "codex" || !cell.isUnderline()) && fg > 16 && fg < 231 && fg !== lastQuoteFg);
      if (
        normalized !== " " &&
        x >= (stripGutter ? 2 : 0) &&
        !uri &&
        !hasBg &&
        ((agent === "claude" && unstyled && !cell.isUnderline() && fgMode === 1) ||
          (agent === "gemini" && fgMode === 2) ||
          (agent === "codex" && fgMode === 3))
      )
        line.codeToken = true;
      // Claude moves the cursor over a gap instead of drawing it, so a gap takes the style before it.
      const prevStyle = line.styles[line.styles.length - 1] ?? 0;
      const style =
        normalized === " "
          ? rawChars
            ? (prevStyle & ~1) | (inlineCode ? 1 : 0)
            : prevStyle
          : (inlineCode ? 1 : 0) |
            (cell.isBold() ? 2 : 0) |
            (cell.isItalic() && !claudeQuote ? 4 : 0) |
            (cell.isStrikethrough() ? 8 : 0);
      for (let unit = 0; unit < normalized.length; unit++) {
        line.styles.push(style);
        line.links.push(uri);
      }
    }
    line.text = line.text.trimEnd();
    line.styles.length = line.text.length;
    line.links.length = line.text.length;
    line.word = word < 0 ? 0 : (gap < 0 ? line.end : gap) - word;
    const previous = rows[rows.length - 1];
    // A row the terminal wrapped itself continues the one above it exactly.
    if (previous && row?.isWrapped) {
      read += line.text;
      previous.text += line.text;
      previous.drawn += drawn;
      previous.styles.push(...line.styles);
      previous.links.push(...line.links);
      previous.codeToken ||= line.codeToken;
      previous.end = line.end;
      continue;
    }
    read += (previous ? "\n" : "") + line.text;
    if (stripGutter && line.text.length >= 2) {
      line.text = line.text.slice(2);
      line.styles = line.styles.slice(2);
      line.links = line.links.slice(2);
      line.cut = Math.max(0, line.cut - 2);
    }
    rows.push(line);
  }
  // A column selection reads differently, and xterm's own copy keeps its shape. xterm keeps the spaces a
  // CLI drew at the end of a row, so trailing space is not compared.
  if (read !== selection.replace(/\u00a0/g, " ").replace(/[^\S\n]+$/gm, "")) return [];
  // Classify contiguous blocks as tables or fenced code blocks before joining wrapped prose rows.
  const indentOf = (row: Line) => row.text.length - row.text.trimStart().length;
  for (let start = 0, end = 0; end <= rows.length; end++)
    if (end === rows.length || !rows[end].text) {
      const block = rows.slice(start, end);
      const border = Math.min(...block.filter((row) => TABLE.test(row.text)).map(indentOf));
      for (const row of block) row.table = indentOf(row) >= border;
      const partialSingle =
        block.length === 1 &&
        range &&
        ((start === 0 && range.start.x > block[0].indent) || (end === rows.length && range.end.x < block[0].end));
      if (
        block.length &&
        border === Infinity &&
        !partialSingle &&
        block.some((row) => row.codeToken) &&
        block.every(
          (row) =>
            !LIST_ITEM.test(row.text) &&
            !quoteMatch(row.text, agent) &&
            !headingMarker(row.text, row.styles) &&
            !row.links.some(Boolean) &&
            !row.styles.some((style) => (agent === "claude" ? style !== 0 : (style & 1) !== 0)) &&
            (agent !== "gemini" || indentOf(row) >= 2),
        )
      )
        for (const row of block) row.code = true;
      start = end + 1;
    }
  const lines: Line[] = [];
  for (const line of rows) {
    const previous = lines[lines.length - 1];
    const body = line.text.slice(line.cut);
    const matchesIndent =
      line.indent === previous?.lead || (previous && LIST_ITEM.test(previous.text) && line.indent === previous.indent);
    if (
      !previous?.text ||
      !previous.word ||
      !body ||
      line.table ||
      previous.table ||
      line.code ||
      previous.code ||
      line.quote !== previous.quote ||
      // Two Markdown rows can meet at the right margin even when neither wraps.
      (previous.text.endsWith("|") && body.startsWith("|")) ||
      LIST_ITEM.test(body) ||
      !matchesIndent ||
      // Codex, Claude, and Antigravity wrap 1–3 columns short of the edge, so a word that would barely fit
      // still marks a wrap.
      previous.end + 1 + line.word < terminal.cols - 2
    ) {
      lines.push(line);
      continue;
    }
    const space = continuation(previous.drawn, line.drawn, terminal.cols, previous.end)?.space ?? " ";
    const nextStyles = line.styles.slice(line.cut);
    const nextLinks = line.links.slice(line.cut);
    const joinStyle = (previous.styles[previous.styles.length - 1] ?? 0) & (nextStyles[0] ?? 0);
    const joinLink =
      previous.links[previous.links.length - 1] && previous.links[previous.links.length - 1] === nextLinks[0]
        ? nextLinks[0]
        : "";
    previous.text += space + body;
    previous.drawn += space + line.drawn.slice(line.indent);
    previous.styles.push(...(space ? [joinStyle] : []), ...nextStyles);
    previous.links.push(...(space ? [joinLink] : []), ...nextLinks);
    previous.end = line.end;
  }
  return lines;
}

function formatTable(rows: RichSpan[][]) {
  const markdown = rows.map((row, i) => {
    const cells = row.map(({ text, styles, links }) =>
      (i ? inlineMarkdown(text, styles, links) : text).replace(/[\\|]/g, "\\$&"),
    );
    return `| ${cells.join(" | ")} |`;
  });
  markdown.splice(1, 0, `|${" --- |".repeat(rows[0].length)}`);
  const html = rows.map((row, i) => {
    const tag = i ? "td" : "th";
    return `<tr>${row.map(({ text, styles, links }) => `<${tag}>${inlineHtml(text, styles, links)}</${tag}>`).join("")}</tr>`;
  });
  return { text: markdown.join("\n"), html: `<table>${html.join("")}</table>\n` };
}

function appendTableCell(cell: TableCell, line: Line, start: number, end: number, width: number) {
  const part = line.text.slice(start, end);
  const space = cell.text ? (continuation(cell.text, part, width, cell.end)?.space ?? " ") : "";
  const partStyles = line.styles.slice(start, end);
  const partLinks = line.links.slice(start, end);
  cell.text += space + part;
  if (space) {
    cell.styles.push((cell.styles[cell.styles.length - 1] ?? 0) & (partStyles[0] ?? 0));
    const prevLink = cell.links[cell.links.length - 1] ?? "";
    cell.links.push(prevLink && prevLink === partLinks[0] ? prevLink : "");
  }
  cell.styles.push(...partStyles);
  cell.links.push(...partLinks);
  cell.end = part.length;
}

// Reconstruct Markdown and HTML tables from Codex (`━━━`), Claude (`┌─┬─┐`), and Antigravity (`───┼───`) grids.
function parsedTable(terminal: Terminal, grid: Line[]) {
  const header = grid.findIndex(({ text }) => /^ *━{3,}(?: +━{3,})+$/.test(text));
  if (header >= 1) {
    const range = terminal.getSelectionPosition();
    if (!range || header === grid.length - 1) return;
    const { text, end } = grid[header];
    const divider = text.replace(/━/g, "─");
    const columns = Array.from(text.matchAll(/━+/g), ({ index, 0: rule }) => ({
      start: end - text.length + index,
      width: rule.length,
    }));
    const newRow = (): TableCell[] => columns.map(() => ({ text: "", styles: [], links: [], end: 0 }));
    const rows = [newRow()];
    for (const line of grid) {
      if (line === grid[header] || line.text === divider) {
        if (line !== grid[grid.length - 1]) rows.push(newRow());
        continue;
      }
      const source = terminal.buffer.active.getLine(line.y);
      if (!source) return;
      const from = line.y === range.start.y ? range.start.x : 0;
      const to = line.y === range.end.y ? range.end.x : terminal.cols;
      const row = rows[rows.length - 1];
      let offset = 0;
      for (const [i, { start, width }] of columns.entries()) {
        const part = source.translateToString(false, Math.max(start, from), Math.min(start + width, to)).trim();
        if (!part) continue;
        // A clipped grid or adjoining prose may not fit the rules. Never discard selected text.
        const at = line.text.indexOf(part, offset);
        if (at < 0 || line.text.slice(offset, at).trim()) return;
        offset = at + part.length;
        appendTableCell(row[i], line, at, offset, width);
      }
      if (line.text.slice(offset).trim()) return;
    }
    return formatTable(rows);
  }
  const divider = /^ *[┌├└─┬┼┴┐┤┘]+$/;
  const splits = grid.filter(({ text }) => divider.test(text) && /[├┼]/.test(text)).length;
  if (!splits) return;
  const sample = grid.find(({ text }) => !divider.test(text))?.text.trim() ?? "";
  const boxed = sample.startsWith("│") && sample.endsWith("│");
  const widths: number[] = [];
  for (const line of grid)
    if (divider.test(line.text))
      for (const [i, seg] of line.text
        .trim()
        .replace(/^[┌├└]|[┐┤┘]$/g, "")
        .split(/[┬┼┴]/)
        .entries())
        widths[i] = Math.max(widths[i] ?? 0, seg.length);
  const rows: TableCell[][] = [];
  let row: TableCell[] | undefined;
  let cols = 0;
  const innerWidth = (i: number, part: string) => Math.max(part.length, (widths[i] ?? 0) - 2);
  for (const line of grid) {
    if (divider.test(line.text)) {
      if (/[├┼]/.test(line.text)) {
        if (!row && !rows.length) return;
        if (row) {
          rows.push(row);
          row = undefined;
        }
      }
      continue;
    }
    const raw = line.text.split("│");
    const startIdx = boxed ? 1 : 0;
    const endIdx = boxed ? raw.length - 1 : raw.length;
    if (endIdx - startIdx < 2 || (boxed && (raw[0].trim() || raw[raw.length - 1].trim()))) return;
    if (!cols) cols = endIdx - startIdx;
    else if (endIdx - startIdx !== cols) return;
    const segs = raw.slice(startIdx, endIdx);
    const continues =
      row &&
      (!rows.length ||
        splits > 1 ||
        (row.some((c, i) => c.text && !segs[i].trim()) &&
          !segs[0].trim() &&
          segs.every((s, i) => {
            const part = s.trim();
            if (!part) return true;
            const end = row?.[i].end ?? 0;
            const word = part.match(/^\S+/)?.[0].length ?? 0;
            return end > 0 && end + 1 + word > innerWidth(i, part);
          })));
    if (!continues) {
      if (row) rows.push(row);
      row = Array.from({ length: cols }, () => ({ text: "", styles: [], links: [], end: 0 }));
    }
    let pos = boxed ? raw[0].length + 1 : 0;
    for (let i = 0; i < cols; i++) {
      const seg = segs[i];
      const lead = seg.length - seg.trimStart().length;
      const part = seg.trim();
      if (part && row) appendTableCell(row[i], line, pos + lead, pos + lead + part.length, innerWidth(i, part));
      else if (row) row[i].end = 0;
      pos += seg.length + 1;
    }
  }
  if (row) rows.push(row);
  return rows.length >= 2 ? formatTable(rows) : undefined;
}

// Paragraphs, nested lists, blockquotes, code blocks, tables and links for Slack and other rich editors.
export function terminalSelection(terminal: Terminal, agent: Agent): { text: string; html?: string } {
  const text = terminal.getSelection();
  if (!text || agent === "shell") return { text };
  const lines = selectedLines(terminal, text, agent);
  if (!lines.length) return { text };
  let html = "";
  let paragraph: string[] = [];
  const markdown: string[] = [];
  let grid: Line[] = [];
  let codeBlock: Line[] = [];
  let quoteLines: RichSpan[] = [];
  const lists: { indent: number; tag: string }[] = [];
  const blank = () => {
    if (markdown.length && markdown[markdown.length - 1] !== "") markdown.push("");
  };
  const flush = () => {
    if (paragraph.length) html += `<p>${paragraph.join("<br>")}</p>\n`;
    if (grid.length) {
      blank();
      const table = parsedTable(terminal, grid);
      const body = table?.text ?? grid.map((line) => line.text).join("\n");
      markdown.push(body);
      html += table?.html ?? `<pre>${escapeHtml(body)}</pre>\n`;
    }
    if (codeBlock.length) {
      blank();
      const margin = Math.min(...codeBlock.map((line) => line.text.length - line.text.trimStart().length));
      const body = codeBlock.map((line) => line.text.slice(margin)).join("\n");
      let fence = "```";
      while (body.includes(fence)) fence += "`";
      markdown.push(fence, body, fence);
      html += `<pre><code>${escapeHtml(body)}</code></pre>\n`;
    }
    if (quoteLines.length) {
      blank();
      for (const q of quoteLines) markdown.push(q.text ? `> ${inlineMarkdown(q.text, q.styles, q.links)}` : ">");
      html += `<blockquote>${quoteLines.map((q) => inlineHtml(q.text, q.styles, q.links)).join("<br>")}</blockquote>\n`;
    }
    paragraph = [];
    grid = [];
    codeBlock = [];
    quoteLines = [];
  };
  const close = (indent: number) => {
    for (let list = lists[lists.length - 1]; list && list.indent > indent; list = lists[lists.length - 1])
      html += `</li></${lists.pop()?.tag}>${lists.length ? "" : "\n"}`;
  };
  for (const line of lines) {
    const { text, styles, links, table, code } = line;
    const indent = text.length - text.trimStart().length;
    if (table) {
      close(indent - 1);
      if (paragraph.length || codeBlock.length || quoteLines.length) flush();
      grid.push(line);
      continue;
    }
    if (code) {
      close(-1);
      if (paragraph.length || grid.length || quoteLines.length) flush();
      codeBlock.push(line);
      continue;
    }
    const quote = quoteMatch(text, agent);
    if (quote) {
      close(-1);
      if (paragraph.length || grid.length || codeBlock.length) flush();
      const content = quote[2] ?? "";
      const offset = text.length - content.length;
      quoteLines.push({ text: content, styles: styles.slice(offset), links: links.slice(offset) });
      continue;
    }
    const hadBlock = grid.length > 0 || codeBlock.length > 0 || quoteLines.length > 0;
    if (hadBlock) flush();
    const item = LIST_ITEM.exec(text);
    if (item) {
      // A blank line before a list keeps Slack's Markdown paste parser from merging the first bullet into
      // the preceding paragraph; normalizing bullet glyphs and nesting keeps all harnesses consistent.
      if (!lists.length) blank();
      const depth = item[1].length + (item[2] === "◦" ? 2 : item[2] === "▪" || item[2] === "‣" ? 4 : 0);
      const offset = text.length - item[4].length;
      const itemStyles = styles.slice(offset);
      const itemLinks = links.slice(offset);
      flush();
      close(depth);
      const tag = item[3] ? "ol" : "ul";
      const list = lists[lists.length - 1];
      if (list?.indent === depth && list.tag === tag) html += "</li><li>";
      else {
        if (list?.indent === depth) html += `</li></${lists.pop()?.tag}>`;
        html += `${item[3] ? (item[3] === "1" ? "<ol>" : `<ol start="${item[3]}">`) : "<ul>"}<li>`;
        lists.push({ indent: depth, tag });
      }
      const prefix = "  ".repeat(lists.length - 1);
      markdown.push(`${prefix}${item[3] ? `${item[3]}. ` : "- "}${inlineMarkdown(item[4], itemStyles, itemLinks)}`);
      html += inlineHtml(item[4], itemStyles, itemLinks);
    } else if (!text) {
      markdown.push("");
      flush();
    } else {
      const wasInList = lists.length > 0;
      close(indent - 1);
      if ((wasInList && !lists.length) || hadBlock) blank();
      markdown.push(inlineMarkdown(text, styles, links));
      if (lists.length) html += `<br>${inlineHtml(text.slice(indent), styles.slice(indent), links.slice(indent))}`;
      else {
        const heading = headingMarker(text, styles);
        paragraph.push(
          "&nbsp;".repeat(indent) +
            inlineHtml(text.slice(indent + heading), styles.slice(indent + heading), links.slice(indent + heading)),
        );
      }
    }
  }
  flush();
  close(-1);
  return { text: markdown.join("\n"), html: `<meta charset="utf-8">${html}` };
}

const FONT_FAMILY = "ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace";

export type TerminalMenu = {
  terminal: Terminal;
  selection: () => ReturnType<typeof terminalSelection>;
  link: RefObject<string>;
};

export function TerminalView({
  menu,
  onCopy,
  sessionId,
  rootId,
  agent,
  theme,
  font,
  fontSize,
  active,
  working,
  onFit,
  onZoom,
  onPrompt,
  onOutput,
  onOpenFile,
  onRecover,
}: {
  menu: RefObject<TerminalMenu | null>;
  onCopy: (text: string, html?: string) => void;
  sessionId: string;
  rootId: string;
  agent: Agent;
  theme: Theme;
  font: string;
  fontSize: number;
  active: boolean;
  working: boolean;
  onFit?: (size: ITerminalDimensions) => void;
  onZoom: (step: -1 | 0 | 1) => void;
  onPrompt: (text: string) => void;
  onOutput: (output: string, terminalStream: string) => void;
  onOpenFile: (file: Pick<FileEntry, "path" | "line">) => void;
  onRecover: () => Promise<void>;
}) {
  const containerRef = useRef<HTMLDivElement>(null);
  const rootIdRef = useRef(rootId);
  rootIdRef.current = rootId;
  // Held in a ref so a new prompt handler never rebuilds the terminal underneath the session.
  const promptRef = useRef(onPrompt);
  promptRef.current = onPrompt;
  const outputRef = useRef(onOutput);
  outputRef.current = onOutput;
  const openFileRef = useRef(onOpenFile);
  openFileRef.current = onOpenFile;
  const recoverRef = useRef(onRecover);
  recoverRef.current = onRecover;
  const terminalRef = useRef<Terminal | null>(null);
  // The path or web address under the pointer, for the menu a right click opens.
  const linkRef = useRef("");
  const searchAddonRef = useRef<SearchAddon | null>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [searchResult, setSearchResult] = useState({ resultIndex: -1, resultCount: 0 });
  const [scrolledUp, setScrolledUp] = useState(false);
  const searchQueryRef = useRef("");
  const onFitRef = useRef(onFit);
  const resizeRef = useRef<() => void>(() => undefined);
  const checkRef = useRef(true);
  const workingRef = useRef(working);
  if (workingRef.current && !working) checkRef.current = true;
  workingRef.current = working;
  // Read when a terminal is built, so switching sessions paints the new one in the current theme
  // without rebuilding it every time the theme changes.
  const themeRef = useRef(theme);
  themeRef.current = theme;
  const fontFamily = font ? `"${font}", ${FONT_FAMILY}` : FONT_FAMILY;
  const fontFamilyRef = useRef(fontFamily);
  fontFamilyRef.current = fontFamily;
  const fontSizeRef = useRef(fontSize);
  fontSizeRef.current = fontSize;
  // Followed without a rebuild, so a shell that starts an agent is picked up.
  const agentRef = useRef(agent);
  agentRef.current = agent;
  const activeRef = useRef(active);
  activeRef.current = active;

  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;
    setScrolledUp(false);

    const openLink = (event: MouseEvent, url: string, line?: number) => {
      // xterm activates links for every button, but a right click belongs to the menu.
      if (event.button !== 0) return;
      event.preventDefault();
      void invoke<string | null>("open_url", { url, rootId: rootIdRef.current })
        .then((path) => {
          if (path) openFileRef.current({ path, line });
        })
        .catch((reason) => toast.add({ title: "Could not open the link", description: String(reason), type: "error" }));
    };
    let hoveredY = 0;
    const hoverLink = (url = "") => {
      hoveredY = terminal.buffer.active.viewportY;
      // Of the other schemes only file: names a path, and a Windows drive is a single letter.
      linkRef.current = /^(?!https?:)[a-z][a-z\d+.-]+:/i.test(url) ? (linkedFilePath("", url) ?? "") : url;
    };
    const terminal = new Terminal({
      // The official search addon uses xterm decorations to count and mark every match.
      allowProposedApi: true,
      cursorBlink: true,
      fontFamily: fontFamilyRef.current,
      fontSize: fontSizeRef.current,
      lineHeight: 1.25,
      minimumContrastRatio: 4.5,
      overviewRuler: { width: 6 },
      scrollback: 5000,
      theme: themes[themeRef.current],
    });
    terminalRef.current = terminal;
    const fit = new FitAddon();
    terminal.loadAddon(fit);
    const searchAddon = new SearchAddon({ highlightLimit: SEARCH_HIGHLIGHT_LIMIT });
    searchAddonRef.current = searchAddon;
    terminal.loadAddon(searchAddon);
    const searchResults = searchAddon.onDidChangeResults((result) => {
      setSearchResult(result);
    });
    // Shells count emoji as two cells; xterm's default Unicode 6 widths count one and misplace the cursor.
    terminal.loadAddon(new Unicode11Addon());
    terminal.unicode.activeVersion = "11";
    // Replace xterm's single-row OscLinkProvider so wrapped OSC 8 and plain links share one owner.
    (terminal as unknown as { _core?: OscCore })._core?._linkProviderService?.linkProviders.splice(0, 1);
    terminal.registerLinkProvider({
      provideLinks: (y, callback) => callback(terminalLinks(terminal, y, openLink, hoverLink)),
    });
    terminal.open(container);
    // xterm activates links on the screen, then reports the same click to mouse-tracking TUIs at the root.
    const screen = terminal.element?.querySelector<HTMLElement>(".xterm-screen");
    screen?.addEventListener("mousedown", (event) => {
      if (
        terminal.modes.mouseTrackingMode !== "none" &&
        event.button === 0 &&
        (IS_MAC || !event.shiftKey) &&
        screen.classList.contains("xterm-cursor-pointer")
      ) {
        event.preventDefault();
        event.stopPropagation();
        terminal.focus();
      }
    });
    const scroll = terminal.onScroll((viewportY) => {
      setScrolledUp(viewportY < terminal.buffer.active.baseY);
      // xterm keeps a link hovered when a scroll or a screen switch takes its row out of view.
      if (viewportY !== hoveredY) hoverLink();
    });
    const disconnectTerminalOutput = connectTerminalOutput(sessionId, () => renderedOutput(terminal));
    // The addon waits for output to go quiet before rebuilding its result map, which a live TUI may
    // never do. Refresh at a bounded rate while it writes; the addon's own timer handles the final pass.
    let searchRefresh = 0;
    let outputRefresh = 0;
    const rememberOutput = () => outputRef.current(renderedOutput(terminal), readTerminalStream(sessionId));
    const parsed = terminal.onWriteParsed(() => {
      notifyTerminalOutput(sessionId);
      if (!outputRefresh) {
        rememberOutput();
        outputRefresh = window.setTimeout(() => {
          outputRefresh = 0;
          rememberOutput();
        }, 250);
      }
      if (!searchQueryRef.current) return;
      if (!searchRefresh)
        searchRefresh = window.setTimeout(() => {
          searchRefresh = 0;
          const query = searchQueryRef.current;
          if (query) refreshSearch(searchAddon, query, themeRef.current);
        }, 200);
    });
    // Lite stops reading the session once the page falls behind, so drawn output is reported back,
    // a batch at a time, well before the reader's limit.
    let drawn = 0;
    const unsubscribe = subscribeOutput(sessionId, (data) =>
      terminal.write(data, () => {
        drawn += data.byteLength;
        if (drawn < ACKNOWLEDGE_BYTES) return;
        void invoke("acknowledge_output", { sessionId, bytes: drawn }).catch(() => {});
        drawn = 0;
      }),
    );
    // What the user types before the first Enter is the closest thing a session has to a subject.
    // Typing, pasting, and the terminal's own answers to the program's cursor, focus, and color
    // queries all arrive here, and an answer is printable once its escape is dropped, so the escape
    // sequences are removed and only what a person actually typed is left to read.
    let typed = "";
    // An event can end mid-sequence, so an unfinished tail waits for the rest instead of being read.
    let pending = "";
    const input = terminal.onData((data) => {
      if (checkRef.current) {
        checkRef.current = false;
        void recoverRef.current().catch(() => {});
      }
      const buffer = pending + data;
      const partial = buffer.match(PARTIAL);
      pending = partial?.[0] ?? "";
      for (const character of buffer.slice(0, partial?.index ?? buffer.length).replace(SEQUENCES, "")) {
        if (character === "\r" || character === "\n") {
          const line = typed.trim();
          typed = "";
          if (line) {
            recordTerminalInput(sessionId, line);
            promptRef.current(line);
          }
        } else if (character === "\u007f") typed = typed.slice(0, -1);
        else if (character >= " ") typed += character;
      }
      writeSession(sessionId, data);
    });
    const resize = () => {
      fit.fit();
      if (onFitRef.current) return onFitRef.current(terminal);
      void invoke("resize_session", {
        sessionId,
        cols: terminal.cols,
        rows: terminal.rows,
      });
    };
    resizeRef.current = resize;
    // A width change arrives as a stream of frames: a drag, or the ease a collapsing panel runs
    // through. Fitting on each one rewraps the scrollback and hands the child a window size it is
    // never shown at, so the terminal is fitted once the size has settled.
    let settle = 0;
    const settleResize = () => {
      window.clearTimeout(settle);
      settle = window.setTimeout(resize, 100);
    };
    const observer = new ResizeObserver(settleResize);
    observer.observe(container);
    // Files dropped on the window paste their paths into the terminal in view, as a terminal app
    // does, so an agent can pick up a dropped image. Nothing else takes a drop, and the position Tauri
    // reports is in points on macOS and Linux but pixels on Windows, so the drop is not hit-tested.
    const dropped = getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (payload.type !== "drop" || !payload.paths.length || !activeRef.current) return;
      void invoke<string>("quote_dropped_paths", { paths: payload.paths })
        .then((text) => {
          // Nothing is left when every path was unpasteable, and the terminal may have closed, been
          // rebuilt, or left view while the paths were quoted.
          if (!text || terminalRef.current !== terminal || !activeRef.current) return;
          terminal.paste(text);
          terminal.focus();
        })
        .catch((reason) => console.error("Lite could not paste the dropped files:", reason));
    });
    // Text stays with xterm's paste handler. Only image clipboard events ask the CLI to attach it.
    const paste = (event: ClipboardEvent) => {
      const data = event.clipboardData;
      if (!data || data.getData("text/plain")) return;
      event.preventDefault();
      event.stopPropagation();
      if (Array.from(data.items).some((item) => item.type.startsWith("image/"))) terminal.input("\x16");
    };
    terminal.element?.addEventListener("paste", paste, true);
    terminal.attachCustomKeyEventHandler((event) => {
      if (event.type !== "keydown") return true;
      const shortcut = (event.metaKey || event.ctrlKey || event.altKey) && eventCombo(event);
      // Let the webview deliver a paste event instead of sending Ctrl+V to the process.
      if (shortcut === "Mod+V") return false;
      // The selection lives in xterm. Without one, Ctrl+C still interrupts the foreground process.
      if (shortcut === "Mod+C" && terminal.hasSelection()) {
        event.preventDefault();
        const { text, html } = terminalSelection(terminal, agentRef.current);
        onCopy(text, html);
        return false;
      }
      // Without the kitty keyboard protocol, Escape+Return is the newline the agent CLIs read.
      if (
        agentRef.current !== "shell" &&
        event.key === "Enter" &&
        event.shiftKey &&
        !event.altKey &&
        !event.ctrlKey &&
        !event.metaKey
      ) {
        // Returning false leaves the keypress to follow and send a bare carriage return.
        event.preventDefault();
        terminal.input("\x1b\r");
        return false;
      }
      // xterm defers ASCII capitals to keypress for macOS IMEs. WKWebView also emits text input for
      // Shift and Caps Lock capitals, so that path can forward one physical key more than once.
      if (
        !event.isComposing &&
        !event.altKey &&
        !event.ctrlKey &&
        !event.metaKey &&
        event.keyCode !== 229 &&
        event.key.length === 1 &&
        event.key >= "A" &&
        event.key <= "Z"
      ) {
        event.preventDefault();
        event.stopPropagation();
        terminal.input(event.key);
        return false;
      }
      return !shortcut || !isWorkspaceShortcut(shortcut);
    });

    return () => {
      window.clearTimeout(settle);
      window.clearTimeout(searchRefresh);
      window.clearTimeout(outputRefresh);
      observer.disconnect();
      void dropped.then((unlisten) => unlisten());
      searchResults.dispose();
      scroll.dispose();
      input.dispose();
      unsubscribe();
      parsed.dispose();
      disconnectTerminalOutput();
      terminal.element?.removeEventListener("paste", paste, true);
      terminal.dispose();
      terminalRef.current = null;
      searchAddonRef.current = null;
      resizeRef.current = () => undefined;
    };
  }, [sessionId, onCopy]);

  useEffect(() => {
    const terminal = terminalRef.current;
    if (!active || !terminal) return;
    terminal.focus();
    // Snapshot the selection when the menu opens, before a live program can redraw it.
    menu.current = { terminal, selection: () => terminalSelection(terminal, agentRef.current), link: linkRef };

    // Panel and app shortcuts run first. Moving focus on keydown lets the webview deliver the
    // original text input to xterm, including the first character and keyboard composition.
    const focusForTyping = (event: KeyboardEvent) => {
      const target = event.target;
      if (
        event.defaultPrevented ||
        event.metaKey ||
        ((event.ctrlKey || (event.altKey && !IS_MAC)) && !event.getModifierState("AltGraph")) ||
        (Array.from(event.key).length !== 1 && event.key !== "Dead" && event.keyCode !== 229) ||
        !(target instanceof HTMLElement) ||
        (target !== document.body && !target.closest("[data-zoom-panel]")) ||
        target.isContentEditable ||
        target.closest("input, textarea, select, [role=dialog], [role=menu]") ||
        (event.key === " " && target.closest("button, [role=button], [role=tab]"))
      )
        return;
      terminal.focus();
    };
    window.addEventListener("keydown", focusForTyping);
    return () => {
      menu.current = null;
      window.removeEventListener("keydown", focusForTyping);
    };
  }, [active, menu]);

  useEffect(() => {
    onFitRef.current = onFit;
    resizeRef.current();
  }, [onFit]);

  useEffect(() => {
    const terminal = terminalRef.current;
    if (!terminal) return;
    const query = searchQueryRef.current;
    terminal.options.theme = query
      ? { ...themes[theme], selectionBackground: searchHighlights[theme].active }
      : themes[theme];
    const searchAddon = searchAddonRef.current;
    if (query && searchAddon) refreshSearch(searchAddon, query, theme);
  }, [theme]);

  useEffect(() => {
    const terminal = terminalRef.current;
    if (!active || !terminal) return;
    if (terminal.options.fontFamily === fontFamily && terminal.options.fontSize === fontSize) return;
    terminal.options.fontFamily = fontFamily;
    terminal.options.fontSize = fontSize;
    resizeRef.current();
  }, [active, fontFamily, fontSize]);

  useEffect(() => {
    if (!searchOpen) return;
    searchInputRef.current?.focus();
    searchInputRef.current?.select();
  }, [searchOpen]);

  function find(term: string, previous = false, incremental = false) {
    const searchAddon = searchAddonRef.current;
    if (!searchAddon) return;
    const terminal = terminalRef.current;
    if (!term) {
      searchAddon.clearDecorations();
      terminal?.clearSelection();
      if (terminal) terminal.options.theme = themes[themeRef.current];
      const result = { resultIndex: -1, resultCount: 0 };
      setSearchResult(result);
      return;
    }
    if (terminal && terminal.options.theme?.selectionBackground === themes[themeRef.current].selectionBackground)
      terminal.options.theme = {
        ...themes[themeRef.current],
        selectionBackground: searchHighlights[themeRef.current].active,
      };
    searchAddon[previous ? "findPrevious" : "findNext"](term, { ...searchOptions(themeRef.current), incremental });
  }

  function closeSearch() {
    searchAddonRef.current?.clearDecorations();
    terminalRef.current?.clearSelection();
    if (terminalRef.current) terminalRef.current.options.theme = themes[themeRef.current];
    setSearchOpen(false);
    setSearchQuery("");
    searchQueryRef.current = "";
    const result = { resultIndex: -1, resultCount: 0 };
    setSearchResult(result);
    terminalRef.current?.focus();
  }

  // Opening on a selection searches for it, as the editor's find does; the field is then selected so
  // typing replaces it.
  function openSearch() {
    const selection = terminalRef.current?.getSelection().trim() ?? "";
    if (selection && !selection.includes("\n") && selection.length <= 100) {
      searchQueryRef.current = selection;
      setSearchQuery(selection);
      find(selection, false, true);
    }
    if (searchOpen) {
      searchInputRef.current?.focus();
      searchInputRef.current?.select();
    } else setSearchOpen(true);
  }

  function scrollToBottom() {
    terminalRef.current?.scrollToBottom();
    terminalRef.current?.focus();
  }

  // The padding belongs on the wrapper, never on the element the terminal is opened in. The fit addon
  // sizes the terminal from getComputedStyle(parent).height, which WebKit reports as the border box,
  // and it only subtracts padding declared on the terminal's own element. Padding here would be
  // counted as usable space, so the terminal laid out a row and three columns more than fit and hung
  // them past the edge, which also left the last row below the viewport where the scrollbar could
  // neither show nor reach it.
  return (
    <div
      data-context-session={sessionId}
      data-context-zoom
      className="relative h-full w-full bg-background p-3 pr-1.5"
      onContextMenuCapture={() => {
        // Keep macOS word selection on right click without replacing a selection the user already made.
        const terminal = terminalRef.current;
        if (IS_MAC && terminal) terminal.options.rightClickSelectsWord = !terminal.hasSelection();
      }}
      onCopyCapture={(event) => {
        const terminal = terminalRef.current;
        if (!terminal?.element?.contains(event.target as Node) || !terminal.hasSelection()) return;
        event.preventDefault();
        event.stopPropagation();
        const { text, html } = terminalSelection(terminal, agentRef.current);
        // WebKit rewrites HTML on copy, so Edit > Copy uses the same native write as the shortcut.
        if (IS_MAC) return onCopy(text, html);
        event.clipboardData.setData("text/plain", text);
        if (html) event.clipboardData.setData("text/html", html);
      }}
      onKeyDownCapture={(event) => {
        if (searchOpen && event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          closeSearch();
          return;
        }
        if (
          searchOpen &&
          (event.key === "F3" || ((event.metaKey || event.ctrlKey) && !event.altKey && event.key.toLowerCase() === "g"))
        ) {
          event.preventDefault();
          event.stopPropagation();
          find(searchQuery, event.shiftKey);
          return;
        }
        if (matchesShortcut(event.nativeEvent, "find")) {
          event.preventDefault();
          event.stopPropagation();
          openSearch();
        }
      }}
    >
      <button type="button" hidden data-context-zoom-in onClick={() => onZoom(1)} />
      <button type="button" hidden data-context-zoom-out onClick={() => onZoom(-1)} />
      <button type="button" hidden data-context-zoom-reset onClick={() => onZoom(0)} />
      <button type="button" hidden data-terminal-search onClick={openSearch} />
      <button type="button" hidden data-terminal-scroll-bottom onClick={scrollToBottom} />
      {searchOpen ? (
        <div className="absolute top-2 right-2 z-30 w-72 max-w-[calc(100%-1rem)] rounded-lg bg-background shadow-lg">
          <InputGroup>
            <InputGroupAddon>
              <Search />
            </InputGroupAddon>
            <InputGroupInput
              ref={searchInputRef}
              value={searchQuery}
              autoComplete="off"
              spellCheck={false}
              placeholder="Find in terminal"
              aria-label="Find in terminal"
              onChange={(event) => {
                searchQueryRef.current = event.target.value;
                setSearchQuery(event.target.value);
                find(event.target.value, false, true);
              }}
              onKeyDown={(event) => {
                if (event.key === "ArrowUp" || event.key === "ArrowDown") {
                  event.preventDefault();
                  find(searchQuery, event.key === "ArrowUp");
                } else if (event.key === "Enter") {
                  event.preventDefault();
                  find(searchQuery, event.shiftKey);
                }
              }}
            />
            <InputGroupAddon align="inline-end" className="gap-0 pr-1">
              <span className="min-w-14 px-1 text-center text-xs tabular-nums" aria-live="polite" aria-atomic="true">
                {searchResult.resultCount
                  ? searchResult.resultIndex >= 0
                    ? countFormat.format(searchResult.resultIndex + 1)
                    : "–"
                  : "0"}{" "}
                / {countFormat.format(searchResult.resultCount)}
                {searchResult.resultCount >= SEARCH_HIGHLIGHT_LIMIT ? "+" : ""}
              </span>
              <InputGroupButton
                size="icon-xs"
                tooltip={`Previous match · ${IS_MAC ? "⇧↩" : "Shift+Enter"}`}
                aria-label="Previous match"
                disabled={!searchQuery}
                onClick={() => find(searchQuery, true)}
              >
                <ChevronUp />
              </InputGroupButton>
              <InputGroupButton
                size="icon-xs"
                tooltip={`Next match · ${IS_MAC ? "↩" : "Enter"}`}
                aria-label="Next match"
                disabled={!searchQuery}
                onClick={() => find(searchQuery)}
              >
                <ChevronDown />
              </InputGroupButton>
              <InputGroupButton size="icon-xs" tooltip="Close · Esc" aria-label="Close search" onClick={closeSearch}>
                <X />
              </InputGroupButton>
            </InputGroupAddon>
          </InputGroup>
        </div>
      ) : null}
      {scrolledUp ? (
        <Button
          size="sm"
          className="absolute bottom-4 left-1/2 z-10 -translate-x-1/2 animate-in rounded-full shadow-md fade-in-0 slide-in-from-bottom-2 hover:bg-[color-mix(in_oklch,var(--primary),var(--background)_20%)] motion-reduce:animate-none"
          onMouseDown={(event) => event.preventDefault()}
          onClick={scrollToBottom}
        >
          <ArrowDownToLine />
          Scroll to bottom
        </Button>
      ) : null}
      <div ref={containerRef} className="h-full w-full" />
    </div>
  );
}
