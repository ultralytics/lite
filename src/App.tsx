// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import type { ContextMenuRootActions } from "@base-ui/react/context-menu";
import { getVersion } from "@tauri-apps/api/app";
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { ITerminalDimensions } from "@xterm/addon-fit";
import type { Terminal } from "@xterm/xterm";
import {
  Activity,
  Archive,
  ArchiveRestore,
  ArrowDown,
  ArrowDownToLine,
  ArrowUp,
  Check,
  ChevronLeft,
  ChevronRight,
  ChevronsDownUp,
  ChevronsUpDown,
  ClipboardPaste,
  Copy,
  ExternalLink,
  Folder,
  FolderOpen,
  GitBranch,
  GitFork,
  Link,
  MessageSquare,
  Moon,
  Pencil,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Scissors,
  Search,
  Settings as SettingsIcon,
  SlidersHorizontal,
  Sun,
  Terminal as TerminalIcon,
  TextSelect,
  Trash2,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import {
  Component,
  type CSSProperties,
  lazy,
  type ReactElement,
  type ReactNode,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { flushSync } from "react-dom";

import { ActivityDialog, loadScore, SessionMetric, SidebarActivityCard, useActivity, useFrozenOrder } from "@/activity";
import { ProviderIcon, UltralyticsLogomark } from "@/brand-icons";
import type { ChatEvent } from "@/chat-store";
import { Badge } from "@/components/ui/badge";
import { ActionIconButton, Button } from "@/components/ui/button";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuShortcut,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import {
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import { InputGroup, InputGroupAddon, InputGroupInput } from "@/components/ui/input-group";
import { Item, ItemActions, ItemContent, ItemDescription, ItemMedia, ItemTitle } from "@/components/ui/item";
import { Progress, ProgressLabel, ProgressValue } from "@/components/ui/progress";
import {
  type PanelImperativeHandle,
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Spinner } from "@/components/ui/spinner";
import { Toaster, toast } from "@/components/ui/toast";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import { clearInspectorCache, Inspector, rememberGitHubReferences, SearchInput, unsavedFile } from "@/inspector";
import { including, without } from "@/lib/utils";
import { AccountMenu, CODEX_CHOICES, DEFAULT_CHOICES, NewSessionDialog } from "@/new-session-dialog";
import {
  appendOutput,
  clearOutput,
  holdSessionWrites,
  recordCodexTier,
  resetOutput,
  subscribeOutput,
  syncTerminalTheme,
  writeSession,
} from "@/output-store";
import {
  type AccountAgent,
  type AccountRow,
  finishSignIn,
  isAccountAgent,
  newAccount,
  type ProviderAuth,
  providerName,
  readProviderAuth,
  useAccounts,
} from "@/provider-auth";
import { SettingsDialog } from "@/settings-dialog";
import {
  type EditCommand,
  editShortcut,
  eventCombo,
  IS_MAC,
  matchesShortcut,
  SESSION_NUMBER,
  ShortcutCaps,
  type ShortcutId,
  shortcutAria,
  shortcutKeys,
  shortcutText,
  zoomStep,
} from "@/shortcuts";
import type { TerminalMenu } from "@/terminal";
import { applyTheme, contentZoomStyle, initialTheme, systemTheme, type Theme, useFontSize } from "@/theme";
import {
  type Agent,
  canUseChat,
  defaultSessionName,
  folderName,
  isChatSession,
  type ModelProvider,
  repoName,
  type Session,
  type SignInTarget,
  sessionLabel,
} from "@/types";
import "./App.css";

const STORAGE_KEY = "lite.sessions.v1";
const RECENT_FOLDERS_KEY = "lite.recentFolders.v1";
const WORKING_KEY = "lite.working.v1";
const SESSION_VIEW_KEY = "lite.sessionView.v1";
const REMOTE_SSH_KEY = "lite.remoteSsh.v1";
const DEFAULT_UI_MODE_KEY = "lite.uiMode.v1";
let chatStore: Promise<typeof import("@/chat-store")> | undefined;
const loadChatStore = () =>
  (chatStore ??= import("@/chat-store").catch((reason) => {
    chatStore = undefined;
    throw reason;
  }));
type SessionGrouping = "none" | "repository" | "directory" | "state";
type SessionSort = "newest" | "oldest" | "name-asc" | "name-desc" | "manual";
type SessionView = { grouping: SessionGrouping; sort: SessionSort; activity: boolean };
const SESSION_GROUPINGS: { value: SessionGrouping; label: string }[] = [
  { value: "none", label: "None" },
  { value: "repository", label: "Repository" },
  { value: "directory", label: "Directory" },
  { value: "state", label: "State" },
];
const SESSION_SORTS: {
  value: string;
  label: string;
  ascValue?: SessionSort;
  descValue?: SessionSort;
  defaultDirection?: "asc" | "desc";
}[] = [
  { value: "created", label: "Created", ascValue: "oldest", descValue: "newest", defaultDirection: "desc" as const },
  { value: "name", label: "Name", ascValue: "name-asc", descValue: "name-desc", defaultDirection: "asc" as const },
  { value: "manual", label: "Manual" },
];
const SESSION_SORT_LABELS: Record<SessionSort, string> = {
  newest: "Newest",
  oldest: "Oldest",
  "name-asc": "Name A–Z",
  "name-desc": "Name Z–A",
  manual: "Manual",
};

function loadSessionView(): SessionView {
  try {
    const stored = JSON.parse(localStorage.getItem(SESSION_VIEW_KEY) ?? "{}") as Partial<SessionView>;
    const grouping = SESSION_GROUPINGS.find(({ value }) => value === stored.grouping)?.value ?? "none";
    const sort = stored.sort && stored.sort in SESSION_SORT_LABELS ? stored.sort : "newest";
    return { grouping, sort, activity: Boolean(stored.activity) };
  } catch {
    return { grouping: "none", sort: "newest", activity: false };
  }
}

function SessionViewOptions({ view, onChange }: { view: SessionView; onChange: (view: SessionView) => void }) {
  const label = `${SESSION_SORT_LABELS[view.sort]} · ${SESSION_GROUPINGS.find(({ value }) => value === view.grouping)?.label}`;
  const trigger = (
    <DropdownMenuTrigger
      render={
        <Button variant="ghost" size="icon-sm" aria-label={`Session view: ${label}`}>
          <SlidersHorizontal aria-hidden="true" />
        </Button>
      }
    />
  );
  return (
    <DropdownMenu>
      <Tooltip>
        <TooltipTrigger render={<span className="inline-flex">{trigger}</span>} />
        <TooltipContent>Session view: {label}</TooltipContent>
      </Tooltip>
      <DropdownMenuContent align="start" className="w-48">
        <DropdownMenuGroup>
          <DropdownMenuLabel>Sort by</DropdownMenuLabel>
          {SESSION_SORTS.map((option) => {
            const direction =
              option.ascValue === view.sort ? "asc" : option.descValue === view.sort ? "desc" : undefined;
            const nextSort =
              direction === "asc"
                ? option.descValue
                : direction === "desc"
                  ? option.ascValue
                  : (option[option.defaultDirection === "asc" ? "ascValue" : "descValue"] ?? option.value);
            return (
              <DropdownMenuItem
                key={option.value}
                className={direction || view.sort === option.value ? "bg-accent" : undefined}
                onClick={() => onChange({ ...view, sort: nextSort as SessionSort })}
              >
                <span className="flex min-w-0 flex-1 items-center gap-1.5">
                  {option.label}
                  {direction === "asc" ? <ArrowUp aria-hidden="true" className="ml-auto size-3.5" /> : null}
                  {direction === "desc" ? <ArrowDown aria-hidden="true" className="ml-auto size-3.5" /> : null}
                </span>
              </DropdownMenuItem>
            );
          })}
        </DropdownMenuGroup>
        <DropdownMenuSeparator />
        <DropdownMenuGroup>
          <DropdownMenuLabel>Group by</DropdownMenuLabel>
          <DropdownMenuRadioGroup
            value={view.grouping}
            onValueChange={(grouping) => onChange({ ...view, grouping: grouping as SessionGrouping })}
          >
            {SESSION_GROUPINGS.map(({ value, label }) => (
              <DropdownMenuRadioItem key={value} value={value}>
                {label}
              </DropdownMenuRadioItem>
            ))}
          </DropdownMenuRadioGroup>
        </DropdownMenuGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
// The width each side collapses to: one icon button and the room around it.
const RAIL = 44;
// Where a side stops following the pointer. It has no room to be anything but its rail by here, so it
// becomes one and collapses the rest of the way itself, in one eased step.
const SHUT = 140;
// A side reopens to the share of the window it started with, in the pixels a glide is measured in.
function share(panel: PanelImperativeHandle | null, portion: string) {
  const size = panel?.getSize();
  if (!size?.asPercentage) return 0;
  return Math.round((size.inPixels / size.asPercentage) * Number.parseFloat(portion));
}

// How long a side takes to open or close under its own power.
const GLIDE_MS = 200;

// The library reads every size back off the elements it laid out, so a CSS transition on a panel feeds
// its own animation into the next layout and the two fight — measurably: an expanding panel is read as
// one being dragged shut and pulled closed again. The ease is driven here instead, a resize per frame,
// so what the library measures is always what it was last told. A drag owns the panel outright, so a
// glide gets out of the way the moment one starts.
const glides = new WeakMap<PanelImperativeHandle, number>();
function glide(panel: PanelImperativeHandle | null, to: number) {
  if (!panel) return;
  // One glide owns a side at a time. Two would drive the same panel from two captured widths at once,
  // which is what shutting a side and reopening it inside the same fifth of a second asks for.
  const turn = (glides.get(panel) ?? 0) + 1;
  glides.set(panel, turn);
  const from = panel.getSize().inPixels;
  if (window.matchMedia("(prefers-reduced-motion: reduce)").matches || from === to) {
    panel.resize(`${to}px`);
    return;
  }
  const started = performance.now();
  const step = (now: number) => {
    if (glides.get(panel) !== turn || document.querySelector("[data-separator=active]")) return;
    const part = Math.min(1, (now - started) / GLIDE_MS);
    try {
      // Ease out: fastest at the start, so the side answers the click before it settles.
      panel.resize(`${Math.round(from + (to - from) * (1 - (1 - part) ** 3))}px`);
    } catch {
      // A panel that has gone away — the inspector leaving with the last session — cannot be asked
      // whether it is still there, only told to resize, so this is the one way to hear that it is not.
      return;
    }
    if (part < 1) requestAnimationFrame(step);
  };
  requestAnimationFrame(step);
}
const SIDES = {
  sidebar: { size: "20%", max: "30%" },
  inspector: { size: "25%", max: "40%" },
} as const;
const ChatView = lazy(() => import("@/chat-view").then((module) => ({ default: module.ChatView })));
const TerminalView = lazy(() => import("@/terminal").then((module) => ({ default: module.TerminalView })));
const ReleaseNotes = lazy(() => import("@/code-preview").then((module) => ({ default: module.MarkdownPreview })));
// The version is known from the start, so the badge shows it throughout and only its color waits on
// the answer: grey while asking, which is quieter than a spinner that would resize a chip this small.
const BADGE_VARIANT = {
  checking: "secondary",
  current: "success",
  behind: "warning",
  unknown: "outline",
} as const;

const RELEASE_NOTE = {
  checking: "",
  current: " · up to date",
  behind: " · an update is available",
  unknown: "",
} as const;

const NOTIFICATIONS_KEY = "lite.notifications";
const KEEP_AWAKE_KEY = "lite.keep-awake";
const TERMINAL_FONT_FAMILY_KEY = "lite.terminal.fontFamily";

type UpdateStatus = "checking" | "available" | "rebuild" | "current" | "installing" | "error";
type ReleaseInfo = { version: string; notes: string; available: boolean };

const RELEASE_AUTHOR = /@([A-Za-z0-9-]+(?:\[bot\])?)/g;
const RELEASE_PULL = /(https:\/\/github\.com\/[^/\s]+\/[^/\s]+\/pull\/(\d+))/g;

function friendlyReleaseNotes(notes: string) {
  return notes
    .replace(RELEASE_AUTHOR, (_mention, author: string) => {
      const profile = author.endsWith("[bot]")
        ? `https://github.com/apps/${author.slice(0, -5)}`
        : `https://github.com/${author}`;
      return `[@${author}](${profile})`;
    })
    .replace(RELEASE_PULL, "[#$2]($1)");
}

function PanelZoomControls({ zoom }: { zoom: (step: -1 | 0 | 1) => void }) {
  return (
    <>
      <button type="button" hidden data-context-zoom-in onClick={() => zoom(1)} />
      <button type="button" hidden data-context-zoom-out onClick={() => zoom(-1)} />
      <button type="button" hidden data-context-zoom-reset onClick={() => zoom(0)} />
    </>
  );
}

type Editable = HTMLInputElement | HTMLTextAreaElement | HTMLElement;
type AppMenuContext = {
  collapseFiles: HTMLButtonElement | null;
  collapsePanel: HTMLButtonElement | null;
  collapseSessions: HTMLButtonElement | null;
  directory: HTMLButtonElement | null;
  deleteEntry: HTMLButtonElement | null;
  editable: Editable | null;
  expandFiles: HTMLButtonElement | null;
  expandPanel: HTMLButtonElement | null;
  expandSessions: HTMLButtonElement | null;
  newSession: HTMLButtonElement | null;
  refresh: HTMLButtonElement | null;
  revert: HTMLButtonElement | null;
  selectedHtml?: string;
  selectedText: string;
  terminal: Terminal | null;
  sessionId: string;
  url: string;
  value: string;
  zoomIn: HTMLButtonElement | null;
  zoomOut: HTMLButtonElement | null;
  zoomReset: HTMLButtonElement | null;
};

const EMPTY_MENU_CONTEXT: AppMenuContext = {
  collapseFiles: null,
  collapsePanel: null,
  collapseSessions: null,
  directory: null,
  deleteEntry: null,
  editable: null,
  expandFiles: null,
  expandPanel: null,
  expandSessions: null,
  newSession: null,
  terminal: null,
  refresh: null,
  revert: null,
  selectedText: "",
  sessionId: "",
  url: "",
  value: "",
  zoomIn: null,
  zoomOut: null,
  zoomReset: null,
};

// The name each system's developer tools give showing an entry where it lives; Linux opens its folder.
const REVEAL_LABEL = IS_MAC
  ? "Reveal in Finder"
  : navigator.platform.startsWith("Win")
    ? "Reveal in File Explorer"
    : "Open containing folder";

function inputSelection(element: HTMLInputElement | HTMLTextAreaElement): string {
  const start = element.selectionStart ?? 0;
  const end = element.selectionEnd ?? 0;
  return element.value.slice(start, end);
}

const EDITABLE = "input, textarea:not(.xterm-helper-textarea), [contenteditable=true]";

function isReadOnly(element: HTMLElement | null): boolean {
  return element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement
    ? element.readOnly || element.disabled
    : false;
}

function menuContext(target: EventTarget | null, terminalMenu: TerminalMenu | null): AppMenuContext {
  if (!(target instanceof Element)) return EMPTY_MENU_CONTEXT;
  const editable = target.closest<HTMLElement>(EDITABLE);
  const link = target.closest<HTMLElement>("a[href^='http:' i], a[href^='https:' i], [data-context-url]");
  const value = target.closest<HTMLElement>("[data-context-value]");
  const directory = target.closest<HTMLButtonElement>("[data-context-directory]");
  const fileRow = target.closest<HTMLElement>("[data-context-file-row]");
  const session = target.closest<HTMLElement>("[data-context-session]");
  const surface = session ? null : target.closest<HTMLElement>("[data-context-surface]");
  const files = target.closest<HTMLElement>("[data-context-files]");
  const change = target.closest<HTMLElement>("[data-context-change]");
  const revert = change
    ?.closest<HTMLElement>("[data-context-editor]")
    ?.querySelector<HTMLButtonElement>("[data-context-revert]");
  if (revert) return { ...EMPTY_MENU_CONTEXT, revert };
  // The terminal and the file viewer each zoom their own type, so the menu offers whichever owns the click.
  const zoom = target.closest<HTMLElement>("[data-context-zoom], [data-zoom-panel]");
  const pane = !editable && zoom?.hasAttribute("data-context-zoom") ? terminalMenu : null;
  const selection = pane?.selection();
  const hovered = pane?.link.current ?? "";
  const web = /^https?:/i.test(hovered);
  const selectedText = selection
    ? selection.text
    : editable instanceof HTMLInputElement || editable instanceof HTMLTextAreaElement
      ? inputSelection(editable)
      : (window.getSelection()?.toString() ?? "");
  return {
    collapseFiles: files?.querySelector<HTMLButtonElement>("[data-context-collapse-files]") ?? null,
    collapsePanel: surface?.querySelector<HTMLButtonElement>("[data-context-collapse-panel]") ?? null,
    collapseSessions: surface?.querySelector<HTMLButtonElement>("[data-context-collapse-sessions]") ?? null,
    directory,
    deleteEntry: fileRow?.querySelector<HTMLButtonElement>("[data-context-delete-entry]") ?? null,
    editable,
    expandFiles: files?.querySelector<HTMLButtonElement>("[data-context-expand-files]") ?? null,
    expandPanel: surface?.querySelector<HTMLButtonElement>("[data-context-expand-panel]") ?? null,
    expandSessions: surface?.querySelector<HTMLButtonElement>("[data-context-expand-sessions]") ?? null,
    newSession: surface?.querySelector<HTMLButtonElement>("[data-context-new-session]") ?? null,
    terminal: pane?.terminal ?? null,
    refresh: surface?.querySelector<HTMLButtonElement>("[data-context-refresh]") ?? null,
    revert: null,
    selectedHtml: selection?.html,
    selectedText,
    sessionId: session?.dataset.contextSession ?? "",
    url: web ? hovered : link instanceof HTMLAnchorElement ? link.href : (link?.dataset.contextUrl ?? ""),
    value: web ? "" : hovered || (value?.dataset.contextValue ?? ""),
    zoomIn: zoom?.querySelector<HTMLButtonElement>("[data-context-zoom-in]") ?? null,
    zoomOut: zoom?.querySelector<HTMLButtonElement>("[data-context-zoom-out]") ?? null,
    zoomReset: zoom?.querySelector<HTMLButtonElement>("[data-context-zoom-reset]") ?? null,
  };
}

function hasMenuItems(context: AppMenuContext): boolean {
  return [
    context.collapseFiles || context.collapsePanel || context.collapseSessions,
    context.editable,
    context.directory || context.expandFiles || context.expandPanel || context.expandSessions,
    context.newSession || context.refresh,
    context.revert,
    context.selectedText,
    context.sessionId,
    context.url || context.value,
    context.zoomIn,
  ].some(Boolean);
}

function writeClipboard(text: string, html?: string) {
  const write = IS_MAC
    ? invoke("write_clipboard", { text, html })
    : html && typeof ClipboardItem !== "undefined"
      ? navigator.clipboard.write([
          new ClipboardItem({
            "text/plain": new Blob([text], { type: "text/plain" }),
            "text/html": new Blob([html], { type: "text/html" }),
          }),
        ])
      : navigator.clipboard.writeText(text);
  void write.catch((error) => toast.add({ title: "Could not copy", description: String(error), type: "error" }));
}

function reveal(path: string, rootId: string) {
  void invoke("open_url", { url: path, rootId, reveal: true }).catch((error) =>
    toast.add({ title: "Could not show the file", description: String(error), type: "error" }),
  );
}

function edit(context: Pick<AppMenuContext, "editable" | "terminal">, command: EditCommand) {
  const element = context.editable ?? context.terminal?.textarea;
  if (!element) return;
  element.focus({ preventScroll: true });
  if (command === "selectAll" && context.terminal) context.terminal.selectAll();
  else if (command !== "paste") document.execCommand(command);
  else
    void invoke<boolean>("paste_clipboard")
      .then((image) => {
        if (image) context.terminal?.input("\x16");
      })
      .catch((error) => toast.add({ title: "Could not paste", description: String(error), type: "error" }));
}

function AppContextMenu({
  children,
  terminalMenu,
  sessions,
  selectedId,
  startingIds,
  onSelectSession,
  onRenameSession,
  onForkSession,
  onRestartSession,
  onArchiveSession,
  onCloseSession,
  onRestartAll,
  onCloseAll,
}: {
  children: ReactElement;
  terminalMenu: React.RefObject<TerminalMenu | null>;
  sessions: Session[];
  selectedId: string;
  startingIds: Set<string>;
  onSelectSession: (session: Session) => void;
  onRenameSession: (session: Session) => void;
  onForkSession: (session: Session) => void;
  onRestartSession: (session: Session) => void;
  onArchiveSession: (session: Session) => void;
  onCloseSession: (session: Session) => void;
  onRestartAll: () => void;
  onCloseAll: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [context, setContext] = useState(EMPTY_MENU_CONTEXT);
  const menuActions = useRef<ContextMenuRootActions | null>(null);
  const readonly = isReadOnly(context.editable);
  const targetGroup = Boolean(context.url || context.value);
  // A link or a text field is what was clicked, not the session around it.
  const session = targetGroup || context.editable ? undefined : sessions.find((item) => item.id === context.sessionId);
  // Every path on screen belongs to the selected session, and this computer can only show its own files.
  const root = sessions.find((item) => item.id === selectedId && item.rootId && !item.host);
  const surfaceGroup = [
    context.collapseFiles || context.collapsePanel || context.collapseSessions,
    context.expandFiles || context.expandPanel || context.expandSessions,
    context.newSession || context.refresh,
  ].some(Boolean);
  const editGroup = Boolean(context.editable || context.selectedText || context.terminal);
  const restGroup = Boolean(session || surfaceGroup || context.zoomIn);
  const sessionsGroup = Boolean((session && !context.terminal) || context.newSession);
  return (
    <ContextMenu
      actionsRef={menuActions}
      open={open}
      onOpenChange={(next, details) => {
        if (!next) return setOpen(false);
        const nextContext = menuContext(details.event.target, terminalMenu.current);
        setContext(nextContext);
        setOpen(hasMenuItems(nextContext));
      }}
      onOpenChangeComplete={(open) => {
        if (!open) setContext(EMPTY_MENU_CONTEXT);
      }}
    >
      <ContextMenuTrigger render={children} />
      <ContextMenuContent className="w-44" finalFocus={() => context.editable ?? context.terminal?.textarea ?? true}>
        {context.url ? (
          <>
            <ContextMenuItem onClick={() => void invoke("open_url", { url: context.url })}>
              <ExternalLink />
              Open link
            </ContextMenuItem>
            <ContextMenuItem onClick={() => writeClipboard(context.url)}>
              <Link />
              Copy link
            </ContextMenuItem>
          </>
        ) : null}
        {context.directory ? (
          <ContextMenuItem onClick={() => context.directory?.click()}>
            <ChevronRight className={context.directory.dataset.contextExpanded === "true" ? "rotate-90" : undefined} />
            {context.directory.dataset.contextExpanded === "true" ? "Collapse folder" : "Expand folder"}
          </ContextMenuItem>
        ) : null}
        {context.value ? (
          <ContextMenuItem onClick={() => writeClipboard(context.value)}>
            <Copy />
            Copy path
          </ContextMenuItem>
        ) : null}
        {context.value && root ? (
          <ContextMenuItem onClick={() => reveal(context.value, root.rootId)}>
            <FolderOpen />
            {REVEAL_LABEL}
          </ContextMenuItem>
        ) : null}
        {context.deleteEntry ? (
          <>
            <ContextMenuSeparator />
            <ContextMenuItem variant="destructive" onClick={() => context.deleteEntry?.click()}>
              <Trash2 />
              Delete {context.directory ? "folder" : "file"}
            </ContextMenuItem>
          </>
        ) : null}
        {targetGroup && (editGroup || restGroup) ? <ContextMenuSeparator /> : null}
        {context.editable ? (
          <ContextMenuItem disabled={!context.selectedText || readonly} onClick={() => edit(context, "cut")}>
            <Scissors />
            Cut
            <ContextMenuShortcut>{shortcutText("cut")}</ContextMenuShortcut>
          </ContextMenuItem>
        ) : null}
        {editGroup ? (
          <ContextMenuItem
            disabled={!context.selectedText}
            onClick={() => writeClipboard(context.selectedText, context.selectedHtml)}
          >
            <Copy />
            Copy
            <ContextMenuShortcut>{shortcutText("copy")}</ContextMenuShortcut>
          </ContextMenuItem>
        ) : null}
        {context.editable || context.terminal ? (
          <ContextMenuItem
            disabled={readonly}
            onClick={(event) => {
              event.preventBaseUIHandler();
              // Release the menu's focus trap before the native paste targets an editor.
              flushSync(() => {
                setOpen(false);
                menuActions.current?.unmount();
              });
              edit(context, "paste");
            }}
          >
            <ClipboardPaste />
            Paste
            <ContextMenuShortcut>{shortcutText("paste")}</ContextMenuShortcut>
          </ContextMenuItem>
        ) : null}
        {context.editable ? (
          <>
            <ContextMenuSeparator />
            <ContextMenuItem onClick={() => edit(context, "selectAll")}>
              <TextSelect />
              Select all
              <ContextMenuShortcut>{shortcutText("selectAll")}</ContextMenuShortcut>
            </ContextMenuItem>
          </>
        ) : null}
        {editGroup && restGroup ? <ContextMenuSeparator /> : null}
        {context.revert ? (
          <ContextMenuItem onClick={() => context.revert?.click()}>
            <RotateCcw />
            Revert change
          </ContextMenuItem>
        ) : null}
        {session ? (
          <>
            {!session.archivedAt && (session.id !== selectedId || !session.running) ? (
              <ContextMenuItem onClick={() => onSelectSession(session)}>
                <Play />
                {session.running ? "Open session" : "Resume session"}
              </ContextMenuItem>
            ) : null}
            <ContextMenuItem onClick={() => onRenameSession(session)}>
              <Pencil />
              Rename
            </ContextMenuItem>
            <ContextMenuItem onClick={() => writeClipboard(session.cwd)}>
              <Copy />
              Copy path
            </ContextMenuItem>
            <ContextMenuSeparator />
            {!session.mode && !session.worktree && (session.agent === "claude" || session.agent === "codex") ? (
              <ContextMenuItem onClick={() => onForkSession(session)}>
                <GitFork />
                Fork
              </ContextMenuItem>
            ) : null}
            {session.archivedAt ? null : (
              <ContextMenuItem disabled={startingIds.has(session.id)} onClick={() => onRestartSession(session)}>
                <RotateCcw />
                Restart
              </ContextMenuItem>
            )}
            {session.mode ? null : (
              <ContextMenuItem
                disabled={startingIds.has(session.id)}
                onClick={() => (session.archivedAt ? onSelectSession(session) : onArchiveSession(session))}
              >
                {session.archivedAt ? <ArchiveRestore /> : <Archive />}
                {session.archivedAt ? "Restore" : "Archive"}
              </ContextMenuItem>
            )}
            <ContextMenuItem
              variant="destructive"
              disabled={startingIds.has(session.id)}
              onClick={() => onCloseSession(session)}
            >
              <Trash2 />
              Close session
            </ContextMenuItem>
          </>
        ) : null}
        {context.zoomIn ? (
          <>
            {session ? <ContextMenuSeparator /> : null}
            <ContextMenuItem onClick={() => context.zoomIn?.click()}>
              <ZoomIn />
              Zoom in
              <ContextMenuShortcut>{shortcutText("zoomIn")}</ContextMenuShortcut>
            </ContextMenuItem>
            <ContextMenuItem onClick={() => context.zoomOut?.click()}>
              <ZoomOut />
              Zoom out
              <ContextMenuShortcut>{shortcutText("zoomOut")}</ContextMenuShortcut>
            </ContextMenuItem>
            <ContextMenuItem onClick={() => context.zoomReset?.click()}>
              <RotateCcw />
              Zoom reset
              <ContextMenuShortcut>{shortcutText("zoomReset")}</ContextMenuShortcut>
            </ContextMenuItem>
            {surfaceGroup ? <ContextMenuSeparator /> : null}
          </>
        ) : null}
        {context.refresh ? (
          <ContextMenuItem onClick={() => context.refresh?.click()}>
            <RefreshCw className={context.refresh.disabled ? "animate-spin" : undefined} />
            Refresh
          </ContextMenuItem>
        ) : null}
        {context.expandFiles ? (
          <ContextMenuItem disabled={context.expandFiles.disabled} onClick={() => context.expandFiles?.click()}>
            <ChevronsUpDown />
            Expand all
          </ContextMenuItem>
        ) : null}
        {context.collapseFiles ? (
          <ContextMenuItem disabled={context.collapseFiles.disabled} onClick={() => context.collapseFiles?.click()}>
            <ChevronsDownUp />
            Collapse all
          </ContextMenuItem>
        ) : null}
        {context.newSession ? (
          <ContextMenuItem onClick={() => context.newSession?.click()}>
            <Plus />
            New session
          </ContextMenuItem>
        ) : null}
        {context.expandSessions ? (
          <ContextMenuItem onClick={() => context.expandSessions?.click()}>
            <ChevronRight />
            Expand sessions
          </ContextMenuItem>
        ) : null}
        {context.collapseSessions ? (
          <ContextMenuItem onClick={() => context.collapseSessions?.click()}>
            <ChevronLeft />
            Collapse sessions
          </ContextMenuItem>
        ) : null}
        {context.expandPanel ? (
          <ContextMenuItem onClick={() => context.expandPanel?.click()}>
            <ChevronLeft />
            Expand panel
          </ContextMenuItem>
        ) : null}
        {context.collapsePanel ? (
          <ContextMenuItem onClick={() => context.collapsePanel?.click()}>
            <ChevronRight />
            Collapse panel
          </ContextMenuItem>
        ) : null}
        {sessionsGroup && sessions.some((item) => !item.archivedAt) ? (
          <>
            <ContextMenuSeparator />
            <ContextMenuItem disabled={startingIds.size > 0} onClick={onRestartAll}>
              <RotateCcw />
              Restart all
            </ContextMenuItem>
            <ContextMenuItem variant="destructive" disabled={startingIds.size > 0} onClick={onCloseAll}>
              <Trash2 />
              Close all sessions
            </ContextMenuItem>
          </>
        ) : null}
      </ContextMenuContent>
    </ContextMenu>
  );
}

// How long a session has to stay quiet before it counts as connected but idle rather than working.
// Long enough that the gaps between an agent's own writes do not flicker the dot.
const QUIET_MS = 1200;

// Four states the sidebar dot tells apart: the terminal is gone, it is up and quiet, it is producing
// output, or it needs the user. Color carries the state when motion is suppressed, and animation only
// reinforces it.
const SESSION_STATUS = {
  disconnected: { dot: "bg-muted-foreground/40", label: "Disconnected" },
  idle: { dot: "bg-success", label: "Connected, idle" },
  working: { dot: "bg-sky-500 animate-pulse motion-reduce:animate-none", label: "Connected, working" },
  attention: {
    dot: "bg-amber-500 animate-attention motion-reduce:animate-none",
    label: "Connected, ready",
  },
} as const;
const SESSION_STATE_LABELS = {
  attention: "Ready",
  working: "Working",
  idle: "Idle",
  disconnected: "Disconnected",
} as const;

function sessionStatus(session: Session, attention: boolean, working: boolean) {
  return SESSION_STATUS[!session.running ? "disconnected" : attention ? "attention" : working ? "working" : "idle"];
}

interface SessionGroup {
  name: string;
  key: string;
  title: string;
  sessions: Session[];
}

function hostPath(session: Session, path: string) {
  return session.host ? `${session.host}:${path}` : path;
}

function sessionGroupPath(session: Session, grouping: SessionGrouping) {
  return grouping === "repository" ? (session.repo ?? session.cwd) : session.cwd;
}

function sessionGroupKey(session: Session, grouping: SessionGrouping, attention: Set<string>, working: Set<string>) {
  if (session.archivedAt) return "archived";
  if (grouping === "repository" || grouping === "directory")
    return hostPath(session, sessionGroupPath(session, grouping));
  if (grouping === "state") {
    if (!session.running) return "disconnected";
    if (attention.has(session.id)) return "attention";
    return working.has(session.id) ? "working" : "idle";
  }
  return "all";
}

// Grouping is presentation only. First appearance preserves manual session order for paths, while
// state follows the same stable urgency order as the status badges. The archive follows the groups
// whatever the grouping, in the same sort order.
function groupSessions(
  sessions: Session[],
  grouping: SessionGrouping,
  attention: Set<string>,
  working: Set<string>,
): SessionGroup[] {
  const archive = {
    name: "Archived",
    key: "archived",
    title: "",
    sessions: sessions.filter((session) => session.archivedAt),
  };
  const current = sessions.filter((session) => !session.archivedAt);
  if (grouping === "none") return [{ name: "", key: "none:all", title: "", sessions: current }, archive];
  const groups = new Map<string, SessionGroup>();
  for (const session of current) {
    const value = sessionGroupKey(session, grouping, attention, working);
    const groupPath = sessionGroupPath(session, grouping);
    const status = grouping === "state" ? SESSION_STATUS[value as keyof typeof SESSION_STATUS] : undefined;
    const group = groups.get(value) ?? {
      name:
        grouping === "state"
          ? SESSION_STATE_LABELS[value as keyof typeof SESSION_STATE_LABELS]
          : hostPath(session, folderName(groupPath) || groupPath),
      key: `${grouping}:${value}`,
      title: status?.label ?? value,
      sessions: [],
    };
    group.sessions.push(session);
    groups.set(value, group);
  }
  const listed =
    grouping === "state"
      ? ["attention", "working", "idle", "disconnected"].flatMap((state) => groups.get(state) ?? [])
      : [...groups.values()];
  return [...listed, archive];
}

// Archiving and restoring put a session first in manual order, the way a new session arrives.
function changeFirst(sessions: Session[], id: string, change: Partial<Session>) {
  return [
    ...sessions.filter((session) => session.id === id).map((session) => ({ ...session, ...change })),
    ...sessions.filter((session) => session.id !== id),
  ];
}

function sortSessions(sessions: Session[], sort: SessionSort) {
  if (sort === "manual") return sessions;
  return [...sessions].sort((a, b) => {
    if (sort === "name-asc" || sort === "name-desc") {
      const order = a.name.localeCompare(b.name, undefined, { sensitivity: "base" });
      return sort === "name-asc" ? order : -order;
    }
    const order = (b.archivedAt ?? b.createdAt ?? 0) - (a.archivedAt ?? a.createdAt ?? 0);
    return sort === "newest" ? order : -order;
  });
}

// A local build names its commit and is red, so it is never mistaken for the installed copy.
// A release names its version and says at a glance whether it is the current one. The top bar and the
// update dialog render this one badge, so the version, the release date and the link to it are stated
// in exactly one place and cannot drift apart.
function VersionBadge({
  version,
  commit,
  built,
  release,
  onCheck,
  className,
}: {
  version: string;
  commit: string | undefined;
  built: string;
  release: keyof typeof BADGE_VARIANT;
  onCheck: () => void;
  className?: string;
}) {
  if (!commit && !version) return null;
  return (
    <Tooltip disableHoverablePopup={false}>
      <TooltipTrigger
        render={
          <Badge
            className={className}
            variant={commit ? "destructive" : BADGE_VARIANT[release]}
            render={<button type="button" onClick={onCheck} />}
          >
            {!commit && release === "checking" ? <RefreshCw className="animate-spin" aria-hidden="true" /> : null}
            {commit || version}
          </Badge>
        }
      />
      <TooltipContent>
        {commit ? (
          `Local build${built ? ` from ${built}` : ""} · click to compare with your working tree`
        ) : (
          <span className="flex flex-col gap-0.5">
            <span>
              {`Lite ${version}${RELEASE_NOTE[release]}`}
              {built ? ` · released ${built}` : ""}
            </span>
            <button
              type="button"
              className="underline underline-offset-4"
              onClick={() =>
                void invoke("open_url", {
                  url: `https://github.com/ultralytics/lite/releases/tag/v${version}`,
                })
              }
            >
              View this release on GitHub
            </button>
          </span>
        )}
      </TooltipContent>
    </Tooltip>
  );
}

function loadSessions(): Session[] {
  try {
    const stored = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "[]") as Session[];
    const loadedAt = Date.now();
    // A session stored before Lite read window titles kept no record of who named it, so a name it did
    // not get from its folder is treated as the user's rather than replaced by the first title to arrive.
    return stored
      .filter((session) => session.rootId)
      .map((session, index) => ({
        ...session,
        createdAt: session.createdAt ?? loadedAt - index,
        running: false,
        renamed: session.renamed ?? session.name !== defaultSessionName(session.cwd),
      }));
  } catch {
    return [];
  }
}

// The local folders sessions started or were opened in, the latest first, kept after those sessions close so
// the new-session dialog can offer them again. A worktree session counts as its repository.
function rememberFolder(folders: string[], session: Session): string[] {
  const folder = session.repo ?? session.cwd;
  if (session.host || session.mode || folders[0] === folder) return folders;
  return [folder, ...folders.filter((path) => path !== folder)].slice(0, 8);
}

function loadRecentFolders(sessions: Session[]): string[] {
  const stored = localStorage.getItem(RECENT_FOLDERS_KEY);
  // Before Lite kept this list, the folders of the open sessions were the ones it knew.
  return stored ? JSON.parse(stored) : sessions.reduceRight(rememberFolder, []);
}

function loadWorking(): Set<string> {
  try {
    const stored = JSON.parse(localStorage.getItem(WORKING_KEY) ?? "[]");
    return new Set(Array.isArray(stored) ? stored.filter((id): id is string => typeof id === "string") : []);
  } catch {
    return new Set();
  }
}

// Keeps a failing panel from taking the whole window down with it.
class PanelBoundary extends Component<{ children: ReactNode }, { message: string }> {
  state = { message: "" };

  static getDerivedStateFromError(error: unknown) {
    return { message: String(error) };
  }

  render() {
    if (!this.state.message) return this.props.children;
    return (
      <div className="flex h-full flex-col items-center justify-center gap-2 p-6 text-center">
        <p className="text-xs font-medium">This panel stopped responding.</p>
        <p className="text-xs text-muted-foreground">{this.state.message}</p>
      </div>
    );
  }
}

// What a session looks like at a glance: who runs it and whether it is up. The sidebar row and the rail
// it collapses to show the same one, so a session is recognizable at either width.
function SessionBadge({
  session,
  agent = session.agent,
  active,
  attention,
  starting,
  working,
}: {
  session: Session;
  agent?: Agent;
  active: boolean;
  attention: boolean;
  starting: boolean;
  working: boolean;
}) {
  const status = sessionStatus(session, attention, working);
  const ring = active ? "ring-sidebar-accent" : "ring-sidebar";
  return (
    <span className="relative flex size-7 shrink-0 items-center justify-center rounded-md border bg-background">
      <ProviderIcon agent={agent} provider={session.provider} />
      {starting ? (
        <Spinner
          className={`absolute -right-1 -bottom-1 size-3 rounded-full bg-background text-muted-foreground ring-2 ${ring}`}
        />
      ) : (
        <span
          role="img"
          className={`absolute -right-0.5 -bottom-0.5 size-2 rounded-full ring-2 ${ring} ${status.dot}`}
          aria-label={status.label}
        />
      )}
    </span>
  );
}

interface Command {
  id: string;
  label: string;
  shortcut?: ShortcutId;
  run: () => void;
}

function SessionSwitcher({
  open,
  sessions,
  selectedId,
  attention,
  working,
  startingIds,
  shellAgents,
  commands,
  onOpenChange,
  onSelect,
}: {
  open: boolean;
  sessions: Session[];
  selectedId: string;
  attention: string[];
  working: Set<string>;
  startingIds: Set<string>;
  shellAgents: Map<string, Agent>;
  commands: Command[];
  onOpenChange: (open: boolean) => void;
  onSelect: (session: Session) => void;
}) {
  const [query, setQuery] = useState("");
  const [activeId, setActiveId] = useState(selectedId);
  // A leading ">" turns the switcher into a command palette over the same list, the way a terminal's
  // palette works, so one shortcut reaches every action Lite has as well as every session.
  const commandMode = query.trimStart().startsWith(">");
  const matches = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (commandMode) {
      const term = needle.slice(1).trim();
      return commands.filter((command) => command.label.toLowerCase().includes(term));
    }
    if (!needle) return sessions;
    return sessions.filter((session) => {
      const status = sessionStatus(session, attention.includes(session.id), working.has(session.id)).label;
      return [session.name, session.cwd, session.repo, sessionLabel(session), status].some((value) =>
        value?.toLowerCase().includes(needle),
      );
    });
  }, [attention, commandMode, commands, query, sessions, working]);

  useEffect(() => {
    if (!open) return;
    setQuery("");
    setActiveId(selectedId);
  }, [open, selectedId]);

  useEffect(() => {
    if (open && !matches.some((item) => item.id === activeId)) setActiveId(matches[0]?.id ?? "");
  }, [activeId, matches, open]);

  function move(direction: -1 | 1) {
    if (!matches.length) return;
    const index = matches.findIndex((item) => item.id === activeId);
    const next =
      index < 0 ? (direction > 0 ? 0 : matches.length - 1) : (index + direction + matches.length) % matches.length;
    const id = matches[next].id;
    setActiveId(id);
    requestAnimationFrame(() => document.getElementById(`switch-session-${id}`)?.scrollIntoView({ block: "nearest" }));
  }

  function select(item: Session | Command) {
    onOpenChange(false);
    if ("run" in item) item.run();
    else onSelect(item);
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="gap-2 p-2 sm:max-w-xl" showCloseButton={false}>
        <DialogHeader className="sr-only">
          <DialogTitle>Switch session</DialogTitle>
          <DialogDescription>
            Search open sessions by name, folder, agent, repository, or status, or type &gt; to run a command.
          </DialogDescription>
        </DialogHeader>
        <InputGroup>
          <InputGroupAddon>
            <Search aria-hidden="true" />
          </InputGroupAddon>
          <InputGroupInput
            autoFocus
            value={query}
            placeholder="Switch session, or type > for a command…"
            aria-label="Switch session or run a command"
            aria-keyshortcuts={shortcutAria("switchSession")}
            role="combobox"
            aria-expanded="true"
            aria-controls="session-switcher-list"
            aria-autocomplete="list"
            aria-activedescendant={activeId ? `switch-session-${activeId}` : undefined}
            name="session-switcher"
            autoComplete="off"
            spellCheck={false}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "ArrowDown" || event.key === "ArrowUp") {
                event.preventDefault();
                move(event.key === "ArrowDown" ? 1 : -1);
              } else if (event.key === "Enter") {
                const item = matches.find((item) => item.id === activeId) ?? matches[0];
                if (item) select(item);
              }
            }}
          />
        </InputGroup>
        <DialogBody className="max-h-[min(28rem,60dvh)] overscroll-contain">
          <div id="session-switcher-list" role="listbox" className="space-y-0.5">
            {matches.map((item) => {
              if ("run" in item)
                return (
                  <Item
                    key={item.id}
                    id={`switch-session-${item.id}`}
                    size="xs"
                    className={`flex-nowrap text-left ${item.id === activeId ? "bg-accent text-accent-foreground" : "hover:bg-accent/60"}`}
                    render={<button type="button" role="option" aria-selected={item.id === activeId} />}
                    onPointerMove={() => setActiveId(item.id)}
                    onClick={() => select(item)}
                  >
                    <ItemMedia variant="icon">
                      <ChevronRight />
                    </ItemMedia>
                    <ItemContent>
                      <ItemTitle className="w-full text-xs">{item.label}</ItemTitle>
                    </ItemContent>
                    {item.shortcut ? (
                      <ItemActions>
                        <ShortcutCaps keys={shortcutKeys(item.shortcut)} />
                      </ItemActions>
                    ) : null}
                  </Item>
                );
              const session = item;
              const needsAttention = attention.includes(session.id);
              return (
                <Item
                  key={session.id}
                  id={`switch-session-${session.id}`}
                  size="xs"
                  className={`flex-nowrap text-left ${session.id === activeId ? "bg-accent text-accent-foreground" : "hover:bg-accent/60"}`}
                  render={<button type="button" role="option" aria-selected={session.id === activeId} />}
                  onPointerMove={() => setActiveId(session.id)}
                  onClick={() => select(session)}
                >
                  <ItemMedia>
                    <SessionBadge
                      session={session}
                      agent={shellAgents.get(session.id)}
                      active={session.id === selectedId}
                      attention={needsAttention}
                      starting={startingIds.has(session.id)}
                      working={working.has(session.id)}
                    />
                  </ItemMedia>
                  <ItemContent>
                    <ItemTitle className="w-full text-xs">{session.name}</ItemTitle>
                    <ItemDescription className="truncate font-mono text-[10px]">
                      {sessionPath(session)} · {sessionLabel(session)}
                    </ItemDescription>
                  </ItemContent>
                </Item>
              );
            })}
            {!matches.length ? (
              <p className="px-2 py-4 text-center text-xs text-muted-foreground">
                {commandMode ? "No commands found" : "No sessions found"}
              </p>
            ) : null}
          </div>
        </DialogBody>
      </DialogContent>
    </Dialog>
  );
}

// The first thing a new install shows: every agent Lite can run, each one click from a session, so
// the way in is the choice itself rather than a button that leads to it.
function Welcome({ onChoose, onAccounts }: { onChoose: (choice: string) => void; onAccounts: () => void }) {
  return (
    <div className="@container/welcome flex h-full flex-col items-center justify-center-safe gap-6 overflow-auto p-6 text-center">
      <div className="flex flex-col items-center gap-2">
        <UltralyticsLogomark className="mb-1 size-11" />
        <h1 className="text-2xl font-semibold tracking-tight">Welcome to Lite</h1>
        <p className="text-sm text-muted-foreground">Choose a coding agent or open a shell to get started.</p>
      </div>
      <div className="grid w-full max-w-2xl grid-cols-2 gap-2 @min-[36rem]/welcome:grid-cols-3">
        {DEFAULT_CHOICES.map((option) => (
          <Item
            key={option.id}
            variant="outline"
            className="flex-nowrap bg-card text-left hover:border-foreground/25 hover:bg-muted"
            render={<button type="button" />}
            onClick={() => onChoose(option.id)}
          >
            <ItemMedia
              variant="icon"
              className="size-9 rounded-lg bg-muted group-has-data-[slot=item-description]/item:self-center group-has-data-[slot=item-description]/item:translate-y-0"
            >
              <ProviderIcon agent={option.agent} provider={option.provider} className="size-5" />
            </ItemMedia>
            <ItemContent className="gap-0.5">
              <ItemTitle className="w-full truncate">{sessionLabel(option)}</ItemTitle>
              <ItemDescription className="truncate text-xs leading-4">{providerName(option)}</ItemDescription>
            </ItemContent>
          </Item>
        ))}
      </div>
      <div className="space-y-2">
        <h2 className="text-xs font-medium text-muted-foreground">More Codex providers</h2>
        <div className="flex flex-wrap justify-center gap-1">
          {CODEX_CHOICES.filter((option) => option.provider !== "openai").map((option) => (
            <Button key={option.id} size="sm" variant="ghost" onClick={() => onChoose(option.id)}>
              <ProviderIcon agent={option.agent} provider={option.provider} />
              {providerName(option)}
            </Button>
          ))}
        </div>
      </div>
      <div className="flex items-center gap-3 text-xs text-muted-foreground">
        <span className="inline-flex items-center gap-1.5">
          <ShortcutCaps keys={shortcutKeys("newSession")} /> New session
        </span>
        <button type="button" className="border-l pl-3 hover:text-foreground hover:underline" onClick={onAccounts}>
          Manage accounts and API keys
        </button>
      </div>
    </div>
  );
}

// The provider's own mark, at the size a page can be about rather than the size a row can carry.
function SessionMark({ session }: { session: Session }) {
  return (
    <EmptyMedia variant="icon" className="size-16 rounded-2xl">
      <ProviderIcon agent={session.agent} provider={session.provider} className="size-8" />
    </EmptyMedia>
  );
}

// Archived sessions have nothing to restart, and sign-in and rebuild sessions are never stored to archive.
function SessionActionButtons({
  name,
  starting = false,
  onRestart,
  onArchive,
  onClose,
}: {
  name: string;
  starting?: boolean;
  onRestart?: () => void;
  onArchive?: () => void;
  onClose: () => void;
}) {
  return (
    <>
      {onRestart ? (
        <ActionIconButton
          size="icon-sm"
          tooltip={starting ? "Restarting…" : "Restart"}
          aria-label={starting ? `Restarting ${name}` : `Restart ${name}`}
          disabled={starting}
          onClick={onRestart}
        >
          <RotateCcw className={starting ? "animate-spin" : undefined} />
        </ActionIconButton>
      ) : null}
      {onArchive ? (
        <ActionIconButton
          size="icon-sm"
          tooltip="Archive"
          aria-label={`Archive ${name}`}
          disabled={starting}
          onClick={onArchive}
        >
          <Archive />
        </ActionIconButton>
      ) : null}
      <ActionIconButton
        size="icon-sm"
        className="hover:text-destructive"
        tooltip="Close session"
        aria-label={`Close ${name}`}
        disabled={starting}
        onClick={onClose}
      >
        <Trash2 />
      </ActionIconButton>
    </>
  );
}

function SessionRow({
  session,
  agent,
  active,
  attention,
  starting,
  working,
  renaming,
  textZoom,
  groupBounded,
  metric,
  onSelect,
  onRename,
  onRenamingChange,
  onReorder,
  onMove,
  onRestart,
  onArchive,
  onClose,
}: {
  session: Session;
  agent?: Agent;
  active: boolean;
  attention: boolean;
  starting: boolean;
  working: boolean;
  renaming: boolean;
  textZoom: CSSProperties;
  groupBounded: boolean;
  metric?: ReactNode;
  onSelect: () => void;
  onRename: (name: string) => void;
  onRenamingChange: (renaming: boolean) => void;
  onReorder?: (targetId: string, after: boolean) => void;
  onMove?: (direction: -1 | 1) => void;
  onRestart?: () => void;
  onArchive?: () => void;
  onClose: () => void;
}) {
  const drag = useRef<
    { id: number; x: number; y: number; row: HTMLElement; viewport: HTMLElement; scrollTop: number } | undefined
  >(undefined);
  const drop = useRef<{ row: HTMLElement; after: boolean } | undefined>(undefined);
  const shifted = useRef<HTMLElement[]>([]);
  const dragging = useRef(false);
  const scrollFrame = useRef(0);
  useEffect(() => () => window.cancelAnimationFrame(scrollFrame.current), []);

  function saveName(value: string) {
    const next = value.trim();
    if (next && next !== session.name) onRename(next);
    onRenamingChange(false);
  }

  function clearDrop() {
    if (drop.current) delete drop.current.row.dataset.drop;
    for (const row of shifted.current) {
      row.style.removeProperty("transform");
      delete row.dataset.shifted;
    }
    drop.current = undefined;
    shifted.current = [];
  }

  function clearDrag(row: HTMLElement) {
    window.cancelAnimationFrame(scrollFrame.current);
    delete document.documentElement.dataset.sessionDragging;
    for (const property of [
      "background-color",
      "box-shadow",
      "opacity",
      "pointer-events",
      "transform",
      "will-change",
      "z-index",
    ])
      row.style.removeProperty(property);
    clearDrop();
  }

  function moveDrag(clientY: number) {
    const pointer = drag.current;
    if (!pointer) return;
    // Holding near an edge scrolls one step a frame, however often the pointer moves, retargeting as
    // rows pass under it.
    window.cancelAnimationFrame(scrollFrame.current);
    scrollFrame.current = window.requestAnimationFrame(() => {
      const bounds = pointer.viewport.getBoundingClientRect();
      const scrollTop = pointer.viewport.scrollTop;
      pointer.viewport.scrollTop += clientY < bounds.top + 32 ? -12 : clientY > bounds.bottom - 32 ? 12 : 0;
      if (pointer.viewport.scrollTop !== scrollTop) moveDrag(clientY);
    });
    const list = pointer.row.closest<HTMLElement>("[data-session-list]");
    // The list zooms with the sidebar font size, so the row moves in zoomed pixels.
    const zoom = Number(list?.style.zoom) || 1;
    pointer.row.style.transform = `translate3d(0, ${(clientY - pointer.y + pointer.viewport.scrollTop - pointer.scrollTop) / zoom}px, 0)`;
    // The archive takes a drop anywhere on it, collapsed or empty, and archives the session.
    const archive = onArchive && list?.querySelector<HTMLElement>("[data-archive-drop]");
    if (archive && clientY >= archive.getBoundingClientRect().top) {
      if (drop.current?.row === archive) return;
      clearDrop();
      archive.dataset.drop = "archive";
      drop.current = { row: archive, after: false };
      return;
    }
    if (!onReorder) return clearDrop();
    // Reordering stays on the same side of the archive boundary.
    const rows = [
      ...((groupBounded ? pointer.row.parentElement : list)?.querySelectorAll<HTMLElement>(
        `[data-context-session]${session.archivedAt ? "[data-archived]" : ":not([data-archived])"}`,
      ) ?? []),
    ];
    const before = rows.find((row) => {
      const rect = row.getBoundingClientRect();
      return row !== pointer.row && clientY < rect.top + rect.height / 2;
    });
    const last = rows[rows.length - 1];
    let row = before ?? (last === pointer.row ? rows[rows.length - 2] : last);
    let after = !before;
    if (!row) return clearDrop();
    if (row.parentElement !== pointer.row.parentElement) {
      const targetRows = [...(row.parentElement?.querySelectorAll<HTMLElement>("[data-context-session]") ?? [])];
      const targetRect = row.parentElement?.getBoundingClientRect();
      after = Boolean(targetRect && clientY >= targetRect.top + targetRect.height / 2);
      row = targetRows[after ? targetRows.length - 1 : 0];
    }
    if (drop.current?.row === row && drop.current?.after === after) return;
    const sourceIndex = rows.indexOf(pointer.row);
    const targetIndex = rows.indexOf(row);
    const start = sourceIndex < targetIndex ? sourceIndex + 1 : targetIndex + Number(after);
    const end = sourceIndex < targetIndex ? targetIndex + Number(after) : sourceIndex;
    const shifts: [HTMLElement, number][] = [];
    // Group headers do not move during a drag, so cross-group drops use the insertion marker
    // without pretending the rows can close a gap that includes a header.
    if (pointer.row.parentElement === row.parentElement) {
      for (let index = start; index < end; index++) {
        const shiftedRow = rows[index];
        const neighbor = rows[index + (sourceIndex < targetIndex ? -1 : 1)];
        shifts.push([shiftedRow, neighbor.offsetTop - shiftedRow.offsetTop]);
      }
    }
    clearDrop();
    row.dataset.drop = after ? "after" : "before";
    drop.current = { row, after };
    for (const [shiftedRow, distance] of shifts) {
      shiftedRow.dataset.shifted = "";
      shiftedRow.style.transform = `translate3d(0, ${distance}px, 0)`;
      shifted.current.push(shiftedRow);
    }
  }

  return (
    <Item
      data-context-session={session.id}
      data-archived={session.archivedAt ? "" : undefined}
      size="xs"
      onClick={onSelect}
      onClickCapture={(event) => {
        if (!dragging.current) return;
        dragging.current = false;
        event.preventDefault();
        event.stopPropagation();
      }}
      onPointerDown={(event) => {
        if (
          event.pointerType === "touch" ||
          event.button !== 0 ||
          renaming ||
          (event.target as Element).closest("button:not([data-session-title]),input,[data-slot=item-actions]")
        )
          return;
        event.currentTarget.setPointerCapture(event.pointerId);
        const viewport = event.currentTarget.closest<HTMLElement>('[data-slot="scroll-area-viewport"]')!;
        drag.current = {
          id: event.pointerId,
          x: event.clientX,
          y: event.clientY,
          row: event.currentTarget,
          viewport,
          scrollTop: viewport.scrollTop,
        };
      }}
      onPointerMove={(event) => {
        const pointer = drag.current;
        if (!pointer || pointer.id !== event.pointerId) return;
        if (!dragging.current) {
          if (Math.hypot(event.clientX - pointer.x, event.clientY - pointer.y) < 6) return;
          dragging.current = true;
          document.documentElement.dataset.sessionDragging = "";
          Object.assign(pointer.row.style, {
            backgroundColor: "var(--sidebar)",
            boxShadow: "0 6px 18px rgb(0 0 0 / 0.18)",
            opacity: "0.96",
            pointerEvents: "none",
            willChange: "transform",
            zIndex: "20",
          });
        }
        event.preventDefault();
        moveDrag(event.clientY);
      }}
      onPointerUp={(event) => {
        const pointer = drag.current;
        if (!pointer || pointer.id !== event.pointerId) return;
        pointer.row.releasePointerCapture(pointer.id);
        drag.current = undefined;
        const targetId = drop.current?.row.dataset.contextSession;
        const archiving = drop.current?.row.dataset.drop === "archive";
        const after = drop.current?.after;
        clearDrag(pointer.row);
        if (dragging.current && archiving) onArchive?.();
        if (dragging.current && targetId && after !== undefined) onReorder?.(targetId, after);
        window.setTimeout(() => {
          dragging.current = false;
        });
      }}
      onPointerCancel={() => {
        if (drag.current) clearDrag(drag.current.row);
        drag.current = undefined;
        dragging.current = false;
      }}
      // Never wrapped: Item wraps by default, and a row narrow enough to push the buttons onto a second
      // line takes the tooltip's anchor out from under the pointer that opened it.
      className={`relative cursor-pointer select-none flex-nowrap active:cursor-grabbing transition-[color,background-color,opacity] data-[shifted]:transition-transform data-[shifted]:duration-150 data-[shifted]:ease-out motion-reduce:data-[shifted]:transition-none after:pointer-events-none after:absolute after:inset-x-1 after:z-10 after:hidden after:h-0.5 after:rounded-full after:bg-primary data-[drop=before]:after:-top-0.5 data-[drop=before]:after:block data-[drop=after]:after:-bottom-0.5 data-[drop=after]:after:block active:opacity-70 ${active ? "border-sidebar-border bg-sidebar-accent text-sidebar-accent-foreground dark:border-transparent" : session.archivedAt ? "text-muted-foreground hover:bg-sidebar-accent/60 hover:text-sidebar-foreground" : "hover:bg-sidebar-accent/60"}`}
    >
      <ItemMedia>
        <SessionBadge
          session={session}
          agent={agent}
          active={active}
          attention={attention}
          starting={starting}
          working={working}
        />
      </ItemMedia>
      {renaming ? (
        <Input
          autoFocus
          defaultValue={session.name}
          className="min-w-0 flex-1"
          style={textZoom}
          aria-label="Session name"
          onFocus={(event) => event.currentTarget.select()}
          onBlur={(event) => saveName(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") event.currentTarget.blur();
            if (event.key === "Escape") {
              event.currentTarget.value = session.name;
              event.currentTarget.blur();
            }
          }}
        />
      ) : (
        <div className="min-w-0 flex-1 text-left">
          <div className="group/title flex w-fit max-w-full items-center gap-1 text-xs font-medium">
            <button
              type="button"
              data-session-title
              style={textZoom}
              aria-current={active || undefined}
              className="truncate rounded-sm text-left focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
              title={session.name}
            >
              {session.name}
            </button>
            <ActionIconButton
              size="icon-xs"
              className="size-4 rounded-sm opacity-0 transition-opacity group-hover/title:opacity-100 focus-visible:opacity-100"
              tooltip="Rename"
              aria-label={`Rename ${session.name}`}
              aria-keyshortcuts={onMove && "Alt+ArrowUp Alt+ArrowDown"}
              onClick={(event) => {
                event.stopPropagation();
                onRenamingChange(true);
              }}
              onKeyDown={(event) => {
                if (!onMove || !event.altKey || (event.key !== "ArrowUp" && event.key !== "ArrowDown")) return;
                event.preventDefault();
                onMove(event.key === "ArrowUp" ? -1 : 1);
              }}
            >
              <Pencil />
            </ActionIconButton>
          </div>
          <div
            className="mt-0.5 block w-fit max-w-full truncate font-mono text-[11px] text-muted-foreground @max-[15rem]/sessions:group-hover/item:invisible @max-[15rem]/sessions:group-focus-within/item:invisible"
            style={textZoom}
            title={hostPath(session, session.cwd)}
          >
            {sessionPath(session)}
          </div>
        </div>
      )}
      {!renaming && metric}
      {/* Narrow rows trade the path for actions so the title never moves out from under the pointer. */}
      {!renaming && (
        <ItemActions
          className="hidden shrink-0 gap-0.5 group-hover/item:flex group-focus-within/item:flex @max-[15rem]/sessions:absolute @max-[15rem]/sessions:right-1 @max-[15rem]/sessions:bottom-0.5 @max-[15rem]/sessions:*:size-6"
          onClick={(event) => event.stopPropagation()}
        >
          <SessionActionButtons
            name={session.name}
            starting={starting}
            onRestart={onRestart}
            onArchive={onArchive}
            onClose={onClose}
          />
        </ItemActions>
      )}
    </Item>
  );
}

// A session opened to run one command is sent it once the program in it has finished arriving. A shell
// drains whatever was typed while it was still setting itself up — a prompt framework rebuilding its
// line editor throws the queue away — so the command waits for output to start and then to stop, rather
// than for the first byte, which is the tty settling and not the prompt. A shell that prints nothing at
// all is still sent the command rather than left holding it.
const SETTLE_MS = 300;
const GIVE_UP_MS = 5000;
const ENTER_DELAY_MS = 100;

function runOnStart(sessionId: string, command: string) {
  let sent = false;
  let settle = 0;
  const send = () => {
    if (sent) return;
    sent = true;
    window.clearTimeout(settle);
    window.clearTimeout(patience);
    unsubscribe();
    // Submit exactly as a person does: let the interface process the text before Enter. The delay is
    // part of the shared write queue, so an early keystroke cannot overtake the submission.
    writeSession(sessionId, command);
    writeSession(sessionId, "\r", ENTER_DELAY_MS);
  };
  // This waits rather than sends, which is also what keeps it safe: subscribing replays what the
  // session has already said, so a listener that sent from here would be sending before the two lines
  // below had run and before either of the things send() reaches for existed.
  const unsubscribe = subscribeOutput(sessionId, () => {
    window.clearTimeout(settle);
    settle = window.setTimeout(send, SETTLE_MS);
  });
  const patience = window.setTimeout(send, GIVE_UP_MS);
}

// Paths truncate from the right, which hides the part that identifies the folder, so only its tail shows.
function shortPath(cwd: string) {
  const parts = cwd.split(/[\\/]/).filter(Boolean);
  return parts.slice(-2).join("/");
}

function sessionPath(session: Session) {
  return hostPath(session, shortPath(session.cwd));
}

// A tab named after its folder says nothing, and several in one folder say the same nothing, so the
// session says what it is about: the window title its program sets, or the first thing asked of a
// program that sets none. A leading glyph is a spinner or a status mark rather than part of the
// subject, and it changes several times a second while saying nothing the badge does not already say,
// so the name is what follows it. A name the user chose is left alone.
function subject(text: string) {
  const words = text
    .replace(/^[\p{S}\p{P}]\s+/u, "")
    .replace(/\s+/g, " ")
    .trim();
  return words.length > 40 ? `${words.slice(0, 40).trimEnd()}…` : words;
}

function commandAgent(command: string): Agent | undefined {
  const executable = command
    .trim()
    .split(/\s+/, 1)[0]
    ?.split(/[\\/]/)
    .pop()
    ?.replace(/\.exe$/i, "")
    .toLowerCase();
  if (executable === "agy") return "gemini";
  return executable === "claude" || executable === "codex" || executable === "kimi" || executable === "qwen"
    ? executable
    : undefined;
}

function App() {
  const [sessions, setSessions] = useState<Session[]>(loadSessions);
  const [recentFolders, setRecentFolders] = useState(() => loadRecentFolders(sessions));
  const [sessionView, setSessionView] = useState(loadSessionView);
  const [selectedId, setSelectedId] = useState(() => sessions.find((session) => !session.archivedAt)?.id ?? "");
  const [sessionVisit, setSessionVisit] = useState(0);
  const [attention, setAttention] = useState<string[]>([]);
  const terminalMenu = useRef<TerminalMenu>(null);
  // A sign-in tab temporarily hides the dialog without discarding its draft or directory grant.
  const [draft, setDraft] = useState<{ choice?: string; path?: string; login?: string; auth?: ProviderAuth[] }>();
  const [activityOpen, setActivityOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState<boolean | string>(false);
  // A tab asked for from elsewhere, such as the new-session dialog's key setup; otherwise Settings opens on its first.
  const [settingsTab, setSettingsTab] = useState<string>();
  const [fileBrowserVersion, setFileBrowserVersion] = useState(0);
  // A path clicked in a terminal, held until the inspector's Files panel opens it.
  const [fileRequest, setFileRequest] = useState<{ path: string; line?: number }>();
  const clearFileRequest = useCallback(() => setFileRequest(undefined), []);
  const [notifications, setNotifications] = useState(() => localStorage.getItem(NOTIFICATIONS_KEY) !== "false");
  const [keepAwake, setKeepAwake] = useState(() => localStorage.getItem(KEEP_AWAKE_KEY) === "true");
  const [remoteSsh, setRemoteSsh] = useState(() => localStorage.getItem(REMOTE_SSH_KEY) === "true");
  const [defaultChatUi, setDefaultChatUi] = useState(() => localStorage.getItem(DEFAULT_UI_MODE_KEY) === "chat");
  const [closeWarningCount, setCloseWarningCount] = useState(0);
  const [closingApp, setClosingApp] = useState(false);
  const [closingAll, setClosingAll] = useState(false);
  // Bulk close is running: the dialog stays up and sessions stay untouched until every stop and
  // cleanup has settled, so nothing can be reopened under its own cleanup.
  const [closingAllRunning, setClosingAllRunning] = useState(false);
  const closingAllRef = useRef(false);
  // The worktree session waiting on the close dialog's answer, with what its tree looked like when asked.
  const [closingWorktree, setClosingWorktree] = useState<{
    session: Session;
    branch: string;
    force: boolean;
    changes: number;
    changesTruncated: boolean;
    // The recorded removal target, which is what the dialog must name — session.cwd may have moved.
    folder: string;
    // The folder is already gone; the dialog then asks about the branch and record instead.
    gone: boolean;
    // The folder's git data could not be read; the dialog offers keep, and delete without force.
    damaged: boolean;
  }>();
  const [error, setError] = useState("");
  const [startingIds, setStartingIds] = useState<Set<string>>(new Set());
  // Sessions whose terminal has written something recently, which is what separates a connected
  // session that is working from one that is merely connected.
  const [working, setWorking] = useState(loadWorking);
  const workingRef = useRef(working);
  // Work that was live when the previous process disappeared is resumed once in this process.
  const interrupted = useRef(new Set(working));
  const [shellAgents, setShellAgents] = useState<Map<string, Agent>>(new Map());
  const shellAgentsRef = useRef(shellAgents);
  const [query, setQuery] = useState("");
  const sessionSearch = useRef<HTMLInputElement>(null);
  const [sessionSwitcherOpen, setSessionSwitcherOpen] = useState(false);
  // The archive starts shut: it is where sessions go to stop asking for attention.
  const [collapsedGroups, setCollapsedGroups] = useState<Set<string>>(new Set(["archived"]));
  const [renamingId, setRenamingId] = useState("");
  // Each side collapses to a rail of icons rather than to nothing, so the panel is still there to click
  // or drag back open. Dragging past the minimum is what collapses it; the handle never goes away.
  const [shut, setShut] = useState({ sidebar: false, inspector: false });
  const [terminalFont, setTerminalFont] = useState(() => localStorage.getItem(TERMINAL_FONT_FAMILY_KEY) ?? "");
  const [terminalFontSize, zoomTerminal] = useFontSize("lite.terminal.fontSize");
  const [sidebarFontSize, zoomSidebar] = useFontSize("lite.sidebar.fontSize");
  // Zoom the text, keeping room for the badge and actions even in the narrowest open sidebar.
  const sidebarZoom = contentZoomStyle(sidebarFontSize);
  const [inspectorFontSize, zoomInspector] = useFontSize("lite.inspector.fontSize");
  const layout = useRef<HTMLDivElement>(null);
  const sidebarPanel = useRef<PanelImperativeHandle>(null);
  const inspectorPanel = useRef<PanelImperativeHandle>(null);
  // The browse URL of each folder's origin by root, empty when it has none or Lite cannot open it. A
  // folder's last answer stays up while it is asked again.
  const [remotes, setRemotes] = useState<Record<string, string>>({});
  const [theme, setTheme] = useState<Theme>(initialTheme);
  const [version, setVersion] = useState("");
  // Undefined until asked: an empty string is a release, anything else is the commit it was built from.
  const [commit, setCommit] = useState<string>();
  const [built, setBuilt] = useState("");
  // The tree a local build came from. A release came from no tree anyone here can see, and says so by
  // leaving this empty.
  const [repo, setRepo] = useState("");
  // A rebuild is running, so the button that started it does not start a second one.
  const [rebuilding, setRebuilding] = useState(false);
  const [release, setRelease] = useState<"checking" | "current" | "behind" | "unknown">("checking");
  const [updateOpen, setUpdateOpen] = useState(false);
  const [updateStatus, setUpdateStatus] = useState<UpdateStatus>("checking");
  const [availableVersion, setAvailableVersion] = useState("");
  const [releaseNotes, setReleaseNotes] = useState("");
  const [updateProgress, setUpdateProgress] = useState<number | null>(null);
  const [updateError, setUpdateError] = useState("");
  const updateDialog = useRef<HTMLDivElement>(null);
  const runs = useRef(new Map<string, { id: string; fit: (size: ITerminalDimensions) => void }>());
  // What a launch's output channel calls; the listener effect fills it in.
  const receiveOutput = useRef<(sessionId: string, runId: string, data: Uint8Array) => void>(() => {});
  const recoveries = useRef(new Map<string, Promise<void>>());
  const recoveryFailures = useRef(new Set<string>());
  const directoryUpdates = useRef(new Map<string, { path: string; update: Promise<void> }>());
  // Sessions whose worktree the user agreed to force-remove, mapped to whether the approval
  // covered real changes (true) or only ignored files and submodules (false); read at cleanup.
  const forceWorktree = useRef(new Map<string, boolean>());
  // Sessions whose worktree the user chose to keep; cleanup forgets Lite's record instead of removing.
  const keptWorktrees = useRef(new Set<string>());
  const recentSessions = useRef<string[]>([]);
  // Sessions with a close flow in flight: the dialog is singular, so from probe to answer only
  // one worktree session may be closing at all.
  const closingIds = useRef(new Set<string>());
  // Worktree cleanup runs one at a time app-wide: two removals in flight would contend over the
  // same repository's git locks and turn a valid close into a failed cleanup.
  const cleanupQueue = useRef<Promise<unknown>>(Promise.resolve());
  const sessionsRef = useRef(sessions);
  const attentionRef = useRef<string[]>([]);
  const workTimers = useRef(new Map<string, number>());
  const pendingCleanups = useRef(new Set<() => Promise<void>>());
  const resumed = useRef("");
  const themeRef = useRef<Theme>("dark");
  const visibleRef = useRef<Session[]>([]);
  const selectedRef = useRef<Session>(undefined);
  const notificationsRef = useRef(notifications);
  const closeRef = useRef<(session: Session) => void>(() => {});
  const signInRef = useRef<(target: SignInTarget) => void>(() => {});
  // The inspector is memoized, so it gets a stable sign-in that reaches the current one.
  const inspectorSignIn = useCallback((target: SignInTarget) => signInRef.current(target), []);
  const openRef = useRef<(session: Session) => void>(() => {});
  const recoverRef = useRef<(session: Session) => Promise<void>>(() => Promise.resolve());
  const switchAccountRef = useRef<(session: Session, row: AccountRow) => Promise<void>>(() => Promise.resolve());
  // Who each account is signed in as, read when a session's account menu opens.
  const [accountAuth, setAccountAuth] = useState<ProviderAuth[]>();
  const accounts = useAccounts(accountAuth);
  // Stable handlers, so the inspector — which reads nothing of the per-chunk working and attention
  // state — is not redrawn, file tree and all, on every burst of output.
  const expandInspector = useCallback(
    () => glide(inspectorPanel.current, share(inspectorPanel.current, SIDES.inspector.size)),
    [],
  );
  const collapseInspector = useCallback(() => glide(inspectorPanel.current, RAIL), []);
  const markAttention = useCallback((sessionId: string) => {
    const current = attentionRef.current;
    if (current[current.length - 1] === sessionId) return false;
    const next = current.filter((id) => id !== sessionId);
    next.push(sessionId);
    attentionRef.current = next;
    setAttention(next);
    return true;
  }, []);
  const clearAttention = useCallback((sessionId: string) => {
    const current = attentionRef.current;
    if (!current.includes(sessionId)) return;
    const next = current.filter((id) => id !== sessionId);
    attentionRef.current = next;
    setAttention(next);
  }, []);
  const changeTerminalFont = useCallback((font: string) => {
    localStorage.setItem(TERMINAL_FONT_FAMILY_KEY, font);
    setTerminalFont(font);
  }, []);
  const selected = useMemo(() => sessions.find((session) => session.id === selectedId), [sessions, selectedId]);
  const active = useMemo(() => sessions.filter((session) => !session.archivedAt), [sessions]);
  const selectedStarting = selected ? startingIds.has(selected.id) : false;
  // A session is found by what names it: the subject it was given and the folder it works in.
  const visible = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return sessions;
    return sessions.filter(
      (session) => session.name.toLowerCase().includes(needle) || session.cwd.toLowerCase().includes(needle),
    );
  }, [sessions, query]);
  const attentionIds = useMemo(() => new Set(attention), [attention]);
  const listedGroups = useMemo(
    () => groupSessions(sortSessions(visible, sessionView.sort), sessionView.grouping, attentionIds, working),
    [attentionIds, sessionView.grouping, sessionView.sort, visible, working],
  );
  // Activity ranks each group by the picked resource; manual order waits until it is off again.
  const sidebarActivity = sessionView.activity && !shut.sidebar;
  const { snapshot, resource } = useActivity(sidebarActivity);
  const loads = new Map(snapshot?.sessions.map((load) => [load.id, load]));
  const loadOf = ({ id, running }: Session) => (running ? loads.get(id) : undefined);
  const score = (session: Session) => {
    const load = loadOf(session);
    return load ? loadScore(load, resource) : -1;
  };
  const rankedGroups = snapshot
    ? listedGroups.map((group) => ({
        ...group,
        sessions: [...group.sessions].sort((left, right) => score(right) - score(left)),
      }))
    : listedGroups;
  const { arrange, handlers: freezeHandlers } = useFrozenOrder(
    sidebarActivity ? resource : "",
    rankedGroups.flatMap(({ sessions }) => sessions.map(({ id }) => id)),
  );
  const renderedGroups = rankedGroups.map((group) => ({ ...group, sessions: arrange(group.sessions) }));
  const selectedGroupKey = selected
    ? `${sessionView.grouping}:${sessionGroupKey(selected, sessionView.grouping, attentionIds, working)}`
    : "";
  useEffect(() => {
    if (!selectedGroupKey) return;
    setCollapsedGroups((current) => {
      if (!current.has(selectedGroupKey)) return current;
      const next = new Set(current);
      next.delete(selectedGroupKey);
      return next;
    });
  }, [selectedGroupKey]);
  // The archive is left out of what the number and cycling shortcuts count, since reaching an archived
  // row brings it back.
  const displayed = renderedGroups.flatMap((group) =>
    group.key !== "archived" && (query.trim() || !collapsedGroups.has(group.key)) ? group.sessions : [],
  );
  // Keep the current session first. Restoring a background session does not count as visiting it.
  const remaining = new Map(active.map((session) => [session.id, session]));
  const switcherSessions: Session[] = [];
  for (const id of [selectedId, ...recentSessions.current]) {
    const session = remaining.get(id);
    if (session) {
      switcherSessions.push(session);
      remaining.delete(id);
    }
  }
  switcherSessions.push(...remaining.values());
  recentSessions.current = switcherSessions.map((session) => session.id);
  visibleRef.current = shut.sidebar ? active : displayed;
  const changeSessionView = (view: SessionView) => {
    localStorage.setItem(SESSION_VIEW_KEY, JSON.stringify(view));
    if (view.grouping !== sessionView.grouping) setCollapsedGroups(new Set(["archived"]));
    setSessionView(view);
  };
  sessionsRef.current = sessions;
  shellAgentsRef.current = shellAgents;
  workingRef.current = working;
  themeRef.current = theme;
  selectedRef.current = selected;
  notificationsRef.current = notifications;
  closeRef.current = closeSession;
  signInRef.current = (target) => void signIn(target);
  openRef.current = (session) => {
    // Opening an archived session puts it first in manual order and resumes it like any other.
    if (session.archivedAt) setSessions((current) => changeFirst(current, session.id, { archivedAt: undefined }));
    setRecentFolders((folders) => rememberFolder(folders, session));
    clearAttention(session.id);
    setSelectedId(session.id);
    setSessionVisit((visit) => visit + 1);
    if (session.running) {
      recoveryFailures.current.delete(session.id);
      void recoverRef.current(session).catch(() => {});
    } else if (!startingIds.has(session.id)) void resumeSession(session);
  };
  function openAccounts() {
    setSettingsTab("accounts");
    setSettingsOpen(true);
  }

  const openNewSession = useCallback((choice?: string) => {
    const session = selectedRef.current;
    const path = session && !session.host ? (directoryUpdates.current.get(session.id)?.path ?? session.cwd) : undefined;
    setDraft((current) => (current ? { ...current, login: undefined } : { choice, path }));
  }, []);

  // A drag reports every frame, so a side changes state only when the answer changes: handing back the
  // same object leaves React with nothing to redraw while the divider moves.
  const rail = useCallback((side: keyof typeof SIDES, size: { inPixels: number }) => {
    if (side === "sidebar") layout.current?.style.setProperty("--sidebar-width", `${size.inPixels}px`);
    const next = size.inPixels < SHUT;
    // A shut sidebar has nowhere to show a search field, so the filter closes with it rather than
    // leaving the rail and the number shortcuts counting two different lists.
    if (side === "sidebar" && next) setQuery("");
    setShut((current) => (current[side] === next ? current : { ...current, [side]: next }));
  }, []);

  // The inspector panel goes away without a workspace and comes back at its default width, so what
  // the sides remember about it is reset with it rather than corrected by the first measurement.
  const hasWorkspace = Boolean(selected?.rootId);
  // The workspace starts hidden behind the splash. A committed App is ready to replace it, while
  // restored sessions and the update check remain deliberately non-blocking.
  useEffect(() => {
    void invoke("startup_ready");
  }, []);

  useEffect(() => {
    if (!hasWorkspace) setShut((current) => (current.inspector ? { ...current, inspector: false } : current));
  }, [hasWorkspace]);

  // A side dragged under the width where it can only be a rail is a side being closed, so it closes
  // the rest of the way once the pointer lets go of it rather than sitting at whatever width the hand
  // happened to stop at. Under the pointer it stays exactly where the pointer put it.
  useEffect(() => {
    const settle = () => {
      for (const panel of [sidebarPanel.current, inspectorPanel.current]) {
        const width = panel?.getSize().inPixels;
        if (panel && width !== undefined && width < SHUT && width > RAIL) glide(panel, RAIL);
      }
    };
    window.addEventListener("pointerup", settle);
    return () => window.removeEventListener("pointerup", settle);
  }, []);

  useEffect(() => {
    applyTheme(theme);
    syncTerminalTheme(theme);
  }, [theme]);

  useEffect(() => {
    const preference = window.matchMedia("(prefers-color-scheme: dark)");
    const sync = () => setTheme(preference.matches ? "dark" : "light");
    preference.addEventListener("change", sync);
    return () => preference.removeEventListener("change", sync);
  }, []);

  // Fullscreen hides the window buttons, so the room the bar keeps for them goes with them.
  useEffect(() => {
    if (document.documentElement.dataset.titlebar === undefined) return;
    const window = getCurrentWindow();
    const sync = async () => {
      document.documentElement.dataset.titlebar = (await window.isFullscreen()) ? "plain" : "overlay";
    };
    void sync();
    const resized = window.onResized(() => void sync());
    return () => void resized.then((unlisten) => unlisten());
  }, []);

  const canCloseEditors = useCallback((sessionId?: string) => {
    const path = unsavedFile(sessionId);
    if (!path) return true;
    setError(`Wait for saving to finish, or save/discard your changes to “${path}” before continuing.`);
    return false;
  }, []);

  useEffect(() => {
    const window = getCurrentWindow();
    const closing = window.onCloseRequested(async (event) => {
      if (!canCloseEditors()) {
        event.preventDefault();
        return;
      }
      const running = sessionsRef.current.filter((session) => session.running).length;
      if (running) {
        event.preventDefault();
        setCloseWarningCount(running);
        return;
      }
      const cleanups = [...pendingCleanups.current];
      if (!cleanups.length) return;
      event.preventDefault();
      await Promise.all(cleanups.map((cleanup) => cleanup()));
      await window.destroy();
    });
    return () => void closing.then((unlisten) => unlisten());
  }, [canCloseEditors]);

  // Opening a session reads its current notifications. A later notification remains highlighted until
  // the user returns to that session.
  useEffect(() => {
    if (selectedId && document.hasFocus()) clearAttention(selectedId);
  }, [selectedId, clearAttention]);

  useEffect(() => {
    const readSelected = () => {
      const session = selectedRef.current;
      if (!session) return;
      clearAttention(session.id);
      if (session.running) void recoverRef.current(session).catch(() => {});
    };
    window.addEventListener("focus", readSelected);
    return () => window.removeEventListener("focus", readSelected);
  }, [clearAttention]);

  // The shortcuts a terminal app is expected to answer. The terminal keeps every key Lite does not claim.
  useEffect(() => {
    // Handle remaps before xterm or the editor consumes the keystroke, including in dialog fields.
    function onEditKeyDown(event: KeyboardEvent) {
      if (!event.ctrlKey && !event.metaKey && !event.altKey) return;
      const target = event.target;
      if (!(target instanceof HTMLElement) || target.hasAttribute("data-recording")) return;
      const combo = eventCombo(event);
      const command = combo && editShortcut(combo);
      if (!command) return;
      const pane = terminalMenu.current?.terminal.textarea === target ? terminalMenu.current : null;
      const editable = pane ? null : target.closest<HTMLElement>(EDITABLE);
      const canEdit = Boolean(editable && !isReadOnly(editable));
      if ((command === "cut" && !canEdit) || (command === "paste" && !pane && !canEdit)) return;
      event.preventDefault();
      event.stopPropagation();
      if (pane && command === "copy") {
        const { text, html } = pane.selection();
        if (text) writeClipboard(text, html);
      } else if (editable || pane) edit({ editable, terminal: pane?.terminal ?? null }, command);
      else document.execCommand(command);
    }

    function onKeyDown(event: KeyboardEvent) {
      if (event.defaultPrevented || (!event.metaKey && !event.ctrlKey && !event.altKey)) return;
      if (event.target instanceof Element && event.target.closest('[role="dialog"]')) return;
      const combo = eventCombo(event);
      if (!combo) return;
      const step = zoomStep(combo);
      const preview = event.target instanceof Element ? event.target.closest<HTMLElement>("[data-context-zoom]") : null;
      if (preview && step !== undefined) {
        const action = step === 1 ? "zoom-in" : step === -1 ? "zoom-out" : "zoom-reset";
        preview.querySelector<HTMLButtonElement>(`[data-context-${action}]`)?.click();
        event.preventDefault();
        return;
      }
      const panel = event.target instanceof Element ? event.target.closest<HTMLElement>("[data-zoom-panel]") : null;
      if (panel && step !== undefined) {
        const zoom = panel.dataset.zoomPanel === "sidebar" ? zoomSidebar : zoomInspector;
        zoom(step);
        event.preventDefault();
        return;
      }
      if (combo === shortcutKeys("switchSession")) setSessionSwitcherOpen(true);
      else if (combo === shortcutKeys("newSession")) openNewSession();
      else if (combo === shortcutKeys("settings")) setSettingsOpen(true);
      else if (combo === shortcutKeys("closeSession") && selectedRef.current) closeRef.current(selectedRef.current);
      else if (combo === shortcutKeys("nextAttention")) {
        const target = [...attentionRef.current]
          .reverse()
          .map((id) => sessionsRef.current.find((session) => session.id === id))
          .find((session) => session !== undefined);
        if (!target) return;
        openRef.current(target);
      } else if (combo === shortcutKeys("lastSession")) {
        const target = sessionsRef.current.find((session) => session.id === recentSessions.current[1]);
        if (target && !event.repeat) openRef.current(target);
      } else if (combo === shortcutKeys("nextSession") || combo === shortcutKeys("previousSession")) {
        // Cycling walks the same list the numbers count, wrapping at either end.
        const list = visibleRef.current;
        if (!list.length) return;
        const at = list.findIndex((session) => session.id === selectedRef.current?.id);
        const step = combo === shortcutKeys("nextSession") ? 1 : -1;
        openRef.current(list[(at + step + list.length) % list.length]);
      } else if (SESSION_NUMBER.test(combo)) {
        // The numbers count the sessions the sidebar is showing, so a search narrows them with the list.
        const target = visibleRef.current[Number(combo.slice(-1)) - 1];
        if (!target) return;
        // Reaching a session by number is the same act as clicking it, including bringing it back.
        openRef.current(target);
      } else return;
      event.preventDefault();
    }
    document.addEventListener("keydown", onEditKeyDown, true);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("keydown", onEditKeyDown, true);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [openNewSession, zoomSidebar, zoomInspector]);

  useEffect(() => {
    localStorage.setItem(
      STORAGE_KEY,
      JSON.stringify(sessions.filter((session) => !session.mode).map((session) => ({ ...session, running: false }))),
    );
  }, [sessions]);

  useEffect(() => {
    localStorage.setItem(RECENT_FOLDERS_KEY, JSON.stringify(recentFolders));
  }, [recentFolders]);

  // This is written while work changes rather than at shutdown, so a power loss still leaves the
  // next Lite process an exact list. Installing snapshots the live list before freezing this effect.
  useEffect(() => {
    if (updateStatus !== "installing") localStorage.setItem(WORKING_KEY, JSON.stringify([...working]));
  }, [updateStatus, working]);

  // The Dock badge follows the count; zero clears it.
  useEffect(() => {
    void invoke("set_attention_badge", { count: attention.length }).catch(() => {});
  }, [attention.length]);

  const hasActiveSessions = sessions.some((session) => session.running);
  useEffect(() => {
    let current = true;
    void invoke("set_keep_awake", { enabled: keepAwake && hasActiveSessions }).catch((reason) => {
      if (!current) return;
      localStorage.setItem(KEEP_AWAKE_KEY, "false");
      setKeepAwake(false);
      setError(String(reason));
    });
    return () => {
      current = false;
    };
  }, [hasActiveSessions, keepAwake]);

  useEffect(() => {
    void getVersion()
      .then(setVersion)
      .catch(() => setVersion(""));
    void invoke<string | null>("build_date")
      .then((value) => setBuilt(value ?? ""))
      .catch(() => setBuilt(""));
    void invoke<string | null>("local_commit")
      .then((value) => setCommit(value ?? ""))
      .catch(() => setCommit(""));
    void invoke<string | null>("local_repo")
      .then((value) => setRepo(value ?? ""))
      .catch(() => setRepo(""));
  }, []);

  // One owner for the release question, so the startup check and a manual one cannot contradict each
  // other: the ask that started last is the only one still allowed to answer, and a slow startup reply
  // can no longer land on top of a fresh manual result.
  const releaseAsk = useRef(0);
  const askRelease = useCallback(async () => {
    const ask = ++releaseAsk.current;
    setRelease("checking");
    try {
      const next = await invoke<ReleaseInfo | null>("check_update");
      if (ask === releaseAsk.current) setRelease(next?.available ? "behind" : "current");
      return next;
    } catch (reason) {
      if (ask === releaseAsk.current) setRelease("unknown");
      throw reason;
    }
  }, []);

  // Only a release can be behind a release. Asking costs a network round trip that is never worth
  // delaying a paint or a restored session for, so it waits for the window to go idle and is dropped
  // if the window goes away first.
  useEffect(() => {
    if (commit !== "") return;
    let cancelled = false;
    const check = () => {
      if (!cancelled) void askRelease().catch(() => {});
    };
    const idle = typeof window.requestIdleCallback === "function";
    const handle = idle ? window.requestIdleCallback(check, { timeout: 10000 }) : window.setTimeout(check, 3000);
    return () => {
      cancelled = true;
      if (idle) window.cancelIdleCallback(handle);
      else window.clearTimeout(handle);
    };
  }, [commit, askRelease]);

  // Output arrives as a stream of chunks, so this touches React state only on the two edges of a
  // burst. Claude's explicit background activity holds the working edge until its last descendant
  // stops; ordinary output still becomes idle after one quiet spell, unless the agent still has a
  // command running that prints nothing, which a quiet local agent asks after until it ends.
  const notifyAttention = useCallback(
    (sessionId: string) => {
      if ((selectedRef.current?.id !== sessionId || !document.hasFocus()) && markAttention(sessionId)) {
        const session = sessionsRef.current.find((item) => item.id === sessionId);
        if (notificationsRef.current && session)
          void invoke("send_notification", { sessionName: session.name, sessionId: session.id }).catch(() => {});
      }
    },
    [markAttention],
  );
  const renameFromPrompt = useCallback((sessionId: string, text: string) => {
    setSessions((current) =>
      current.map((item) =>
        item.id === sessionId && !item.renamed && item.name === defaultSessionName(item.cwd)
          ? { ...item, name: subject(text) }
          : item,
      ),
    );
  }, []);
  const clearWorking = useCallback((sessionId: string) => {
    const timer = workTimers.current.get(sessionId);
    if (timer) window.clearTimeout(timer);
    workTimers.current.delete(sessionId);
    setWorking((current) => without(current, sessionId));
  }, []);
  const markWorking = useCallback((sessionId: string, sustained = false) => {
    const timers = workTimers.current;
    const pending = timers.get(sessionId);
    if (pending) window.clearTimeout(pending);
    else setWorking((current) => including(current, sessionId));
    if (sustained) {
      timers.delete(sessionId);
      return;
    }
    const settle = () => {
      const timer = window.setTimeout(async () => {
        const session = sessionsRef.current.find((item) => item.id === sessionId);
        const agent = !session?.host && (session?.agent !== "shell" || shellAgentsRef.current.has(sessionId));
        const busy = agent && (await invoke<boolean>("agent_shells", { sessionId }).catch(() => false));
        // New output, an exit, or sustained activity took the session over while the answer was out.
        if (timers.get(sessionId) !== timer) return;
        if (busy) return settle();
        timers.delete(sessionId);
        setWorking((current) => without(current, sessionId));
      }, QUIET_MS);
      timers.set(sessionId, timer);
    };
    settle();
  }, []);

  // A working session retitles itself several times a second, nearly always to what the tab already
  // says, so the list it would re-render is handed back untouched unless the subject really changed.
  // A sign-in tab says what it is for and is gone as soon as it is done. And not every title is a
  // subject: a program with nothing of its own to say names the window after itself or after the
  // folder it was started in, which the badge and the tab's own name already say, and taking those
  // would undo the subject a tab had already been given.
  const markTitle = useCallback((sessionId: string, title: string) => {
    setSessions((current) => {
      const session = current.find((item) => item.id === sessionId);
      if (!session || session.mode || session.renamed) return current;
      const name = subject(title);
      if (
        !name ||
        name === session.name ||
        // A program names the window after itself, never after the account it runs on.
        name === sessionLabel({ agent: session.agent, provider: session.provider }) ||
        name === defaultSessionName(session.cwd)
      ) {
        return current;
      }
      return current.map((item) => (item.id === sessionId ? { ...item, name } : item));
    });
  }, []);

  // A shell is only running an agent for as long as that agent is running: the badge goes back to the
  // shell's own when the process ends, and when the session it ran in ends with it.
  const forgetShellAgent = useCallback((sessionId: string) => {
    setShellAgents((current) => {
      if (!current.has(sessionId)) return current;
      const next = new Map(current);
      next.delete(sessionId);
      return next;
    });
  }, []);

  const endRun = useCallback(
    (sessionId: string) => {
      runs.current.delete(sessionId);
      forgetShellAgent(sessionId);
      const timer = workTimers.current.get(sessionId);
      if (timer) window.clearTimeout(timer);
      workTimers.current.delete(sessionId);
      setWorking((current) => without(current, sessionId));
    },
    [forgetShellAgent],
  );

  const removeLogin = useCallback(
    (id: string, auth?: ProviderAuth[]) => {
      clearAttention(id);
      clearOutput(id);
      clearInspectorCache(id);
      setSessions((current) => current.filter((item) => item.id !== id));
      const foreground = selectedRef.current?.id === id;
      setDraft((current) =>
        current?.login === id
          ? { ...current, login: foreground ? undefined : id, auth: auth ?? current.auth }
          : current,
      );
      setSettingsOpen((open) => (open === id ? foreground : open));
      if (foreground) {
        const previous = recentSessions.current.find((other) => other !== id) ?? "";
        resumed.current = previous;
        setSelectedId(previous);
      }
    },
    [clearAttention],
  );

  const markDirectory = useCallback((sessionId: string, path: string) => {
    const session = sessionsRef.current.find((item) => item.id === sessionId);
    if (session?.agent !== "shell") return;
    const pending = directoryUpdates.current.get(sessionId);
    // A return to the current cwd still belongs behind an in-flight change.
    if (!pending && session.cwd === path) return;
    const update = (pending?.update ?? Promise.resolve())
      .then(async () => {
        const current = sessionsRef.current.find((item) => item.id === sessionId);
        if (!current) return;
        const grant = await invoke<{ id: string; path: string }>("follow_directory", {
          rootId: current.rootId,
          path,
        });
        setSessions((current) =>
          current.map((item) => (item.id === sessionId ? { ...item, cwd: grant.path, rootId: grant.id } : item)),
        );
      })
      .catch((reason) => setError(String(reason)));
    directoryUpdates.current.set(sessionId, { path, update });
    void update.then(() => {
      if (directoryUpdates.current.get(sessionId)?.update === update) directoryUpdates.current.delete(sessionId);
    });
  }, []);

  useEffect(() => {
    let disposed = false;
    let unlistenExit: (() => void) | undefined;
    let unlistenAgent: (() => void) | undefined;
    let unlistenNotification: (() => void) | undefined;
    const openNotification = () =>
      invoke<string | null>("notification_session").then((sessionId) => {
        const session = sessionsRef.current.find((item) => item.id === sessionId);
        if (session) openRef.current(session);
      });
    // Output reaches Lite through a channel each launch opens, as raw bytes: an event would carry every
    // byte as a JSON number and hand back an array to copy again, on the busiest path there is.
    receiveOutput.current = (sessionId, runId, data) => {
      if (runs.current.get(sessionId)?.id !== runId) return;
      const { title, path, activity, activityChanged, backgroundActivity, notification, rebuildFinished } =
        appendOutput(sessionId, data);
      if (rebuildFinished)
        setSessions((current) =>
          current.map((session) =>
            session.id === sessionId && session.mode === "rebuild" ? { ...session, mode: undefined } : session,
          ),
        );
      if (title) {
        const session = sessionsRef.current.find((item) => item.id === sessionId);
        const [identity, ...name] = title.split(" | ");
        if (session?.agent === "codex") {
          // Codex can report status and speed before it has a thread. Some models omit the speed.
          const tier = name[name.length - 1]?.match(/^(Standard|Fast(?: on| off)?|Priority|Ultrafast|Flex)$/i)?.[0];
          recordCodexTier(sessionId, tier);
          if (/^[\da-f-]{20,36}(?:\.\.\.)?$/i.test(identity)) {
            void invoke("record_codex_session", {
              sessionId,
              runId,
              rootId: session.rootId,
              account: session.account,
              title,
            }).catch((reason) => setError(String(reason)));
            if (tier) name.pop();
            name.pop(); // The status follows the thread even when the speed is absent.
            if (name.length && !name[0].startsWith(identity.replace("...", ""))) markTitle(sessionId, name.join(" | "));
          }
        } else if (session?.agent === "gemini" && title.startsWith("lite-agy:")) {
          const [id, maybeState, ...rest] = title.slice(9).split(" | ");
          if (id)
            void invoke("record_antigravity_session", { sessionId, runId, providerSessionId: id }).catch((reason) =>
              setError(String(reason)),
            );
          const name = maybeState === "working" || maybeState === "idle" ? rest : [maybeState, ...rest];
          const label = name.join(" | ").trim();
          if (label) markTitle(sessionId, label);
        } else markTitle(sessionId, title);
      }
      if (path) markDirectory(sessionId, path);
      if (activity === true) clearAttention(sessionId);
      if (notification && !backgroundActivity) notifyAttention(sessionId);
      if (activity !== false) markWorking(sessionId, backgroundActivity);
      else if (activityChanged) markWorking(sessionId);
    };
    void Promise.all([
      listen<{ sessionId: string; runId: string }>("pty-exit", ({ payload }) => {
        if (runs.current.get(payload.sessionId)?.id !== payload.runId) return;
        const session = sessionsRef.current.find((item) => item.id === payload.sessionId);
        if (!session) return;
        endRun(session.id);
        if (session.mode === "login") {
          const finish = isAccountAgent(session.agent)
            ? finishSignIn(session.agent, session.account).catch((reason) => {
                toast.add({ title: "Could not verify sign-in", description: String(reason), type: "error" });
                return undefined;
              })
            : Promise.resolve(undefined);
          void finish.then((signedIn) => {
            removeLogin(session.id, signedIn?.auth);
            const target = sessionsRef.current.find((item) => item.id === session.switching);
            if (target && signedIn && !signedIn.row.group.includes(target.account ?? ""))
              void switchAccountRef.current(target, signedIn.row);
          });
        } else {
          setSessions((current) =>
            current.map((item) => (item.id === session.id ? { ...item, running: false } : item)),
          );
        }
      }),
      listen<{ sessionId: string; runId: string; agent: Agent | null }>("shell-agent", ({ payload }) => {
        if (runs.current.get(payload.sessionId)?.id !== payload.runId) return;
        setShellAgents((current) => {
          const agent = payload.agent ?? undefined;
          if (agent === current.get(payload.sessionId)) return current;
          const next = new Map(current);
          if (agent) next.set(payload.sessionId, agent);
          else next.delete(payload.sessionId);
          return next;
        });
      }),
      listen("notification-clicked", () => void openNotification()),
    ]).then(([exit, agent, notification]) => {
      if (disposed) {
        exit();
        agent();
        notification();
        return;
      }
      unlistenExit = exit;
      unlistenAgent = agent;
      unlistenNotification = notification;
      void openNotification();
    });
    const timers = workTimers.current;
    return () => {
      disposed = true;
      receiveOutput.current = () => {};
      unlistenExit?.();
      unlistenAgent?.();
      unlistenNotification?.();
      for (const timer of timers.values()) window.clearTimeout(timer);
      timers.clear();
    };
  }, [clearAttention, endRun, markDirectory, markWorking, markTitle, notifyAttention, removeLogin]);

  const changeNotifications = useCallback(async (enabled: boolean) => {
    const stored = localStorage.getItem(NOTIFICATIONS_KEY);
    if (enabled && !(await invoke<boolean>("request_notification_permission")))
      throw new Error("Allow notifications for Lite in macOS System Settings.");
    if (localStorage.getItem(NOTIFICATIONS_KEY) !== stored) return;
    localStorage.setItem(NOTIFICATIONS_KEY, String(enabled));
    notificationsRef.current = enabled;
    setNotifications(enabled);
  }, []);

  useEffect(() => {
    if (localStorage.getItem(NOTIFICATIONS_KEY) !== null) return;
    void invoke<boolean>("notifications_supported")
      .then((supported) =>
        supported && localStorage.getItem(NOTIFICATIONS_KEY) === null ? changeNotifications(true) : undefined,
      )
      .catch(() => {
        localStorage.setItem(NOTIFICATIONS_KEY, "false");
        notificationsRef.current = false;
        setNotifications(false);
      });
  }, [changeNotifications]);

  const changeKeepAwake = useCallback((enabled: boolean) => {
    localStorage.setItem(KEEP_AWAKE_KEY, String(enabled));
    setKeepAwake(enabled);
  }, []);

  const changeRemoteSsh = useCallback((enabled: boolean) => {
    localStorage.setItem(REMOTE_SSH_KEY, String(enabled));
    setRemoteSsh(enabled);
  }, []);

  const changeDefaultChatUi = useCallback((enabled: boolean) => {
    localStorage.setItem(DEFAULT_UI_MODE_KEY, enabled ? "chat" : "terminal");
    setDefaultChatUi(enabled);
  }, []);

  // What a launch opens on: the tab's own conversation, a new one, or one picked from the CLI's own list.
  const launch = useCallback(
    async (session: Session, resume: boolean | "pick", prompt?: string, fork?: string) => {
      if (runs.current.has(session.id)) return true;
      recoveryFailures.current.delete(session.id);
      const runId = crypto.randomUUID();
      const chat = isChatSession(session);
      // Let the terminal measure its pane before the child draws its first prompt.
      const fitted = chat
        ? undefined
        : new Promise<ITerminalDimensions>((fit) => runs.current.set(session.id, { id: runId, fit }));
      if (chat) runs.current.set(session.id, { id: runId, fit: () => {} });
      setStartingIds((current) => new Set(current).add(session.id));
      setError("");
      try {
        if (session.worktree) {
          const folder = await invoke<{ id: string; path: string } | null>("restore_worktree", {
            rootId: session.rootId,
            ownedOnly: false,
          });
          if (folder) {
            setSessions((current) =>
              current.map((item) => (item.id === session.id ? { ...item, cwd: folder.path } : item)),
            );
          }
        }
        let providerSessionId: string | null;
        let chatReady = false;
        let sendPendingPrompt: (() => void) | undefined;
        if (chat) {
          const store = await loadChatStore();
          const events = new Channel<ChatEvent>();
          let chatBusy = false;
          events.onmessage = (event) => {
            if (runs.current.get(session.id)?.id !== runId) return;
            store.handleChatEvent(session.id, event);
            if (event.type === "ready") {
              chatReady = true;
              if (event.providerSessionId) {
                setSessions((current) =>
                  current.map((item) =>
                    item.id === session.id
                      ? { ...item, providerSessionId: event.providerSessionId ?? undefined }
                      : item,
                  ),
                );
              }
              if (sendPendingPrompt) {
                const send = sendPendingPrompt;
                sendPendingPrompt = undefined;
                send();
              }
            } else if (event.type === "delta" || event.type === "tool") {
              if (!chatBusy) {
                chatBusy = true;
                clearAttention(session.id);
                markWorking(session.id, true);
              }
            } else if (event.type === "approval") {
              notifyAttention(session.id);
            } else if (event.type === "turnDone") {
              if (event.error && !chatReady) sendPendingPrompt = undefined;
              chatBusy = false;
              clearWorking(session.id);
              notifyAttention(session.id);
            } else if (event.type === "exit") {
              sendPendingPrompt = undefined;
              chatBusy = false;
              endRun(session.id);
              setSessions((current) =>
                current.map((item) => (item.id === session.id ? { ...item, running: false } : item)),
              );
            }
          };
          providerSessionId = await invoke<string | null>("start_chat", {
            events,
            launch: {
              sessionId: session.id,
              rootId: session.rootId,
              cwd: session.cwd,
              providerSessionId: session.providerSessionId ?? null,
              agent: session.agent,
              provider: session.provider ?? null,
              account: session.account ?? null,
              model: session.model ?? null,
              reasoningEffort: session.reasoningEffort ?? null,
              flags: session.flags ?? null,
              resume: resume === true,
            },
          });
        } else {
          const output = new Channel<ArrayBuffer>();
          output.onmessage = (data) => receiveOutput.current(session.id, runId, new Uint8Array(data));
          const { cols, rows } = (await fitted) ?? { cols: 80, rows: 24 };
          providerSessionId = await invoke<string | null>("spawn_session", {
            output,
            launch: {
              sessionId: session.id,
              runId,
              rootId: session.rootId,
              cwd: session.cwd,
              host: session.host ?? null,
              providerSessionId: session.providerSessionId,
              agent: session.agent,
              provider: session.provider,
              account: session.account,
              model: session.model,
              reasoningEffort: session.reasoningEffort,
              flags: session.flags,
              mode: session.mode,
              initialPrompt: session.agent === "claude" ? (prompt ?? null) : null,
              theme: themeRef.current,
              resume: resume === true,
              fork,
              pick: resume === "pick",
              cols,
              rows,
            },
          });
        }
        if (runs.current.get(session.id)?.id !== runId) return false;
        setSessions((current) =>
          current.map((item) =>
            item.id === session.id
              ? { ...item, running: true, providerSessionId: providerSessionId ?? item.providerSessionId }
              : item,
          ),
        );
        if (chat) {
          if (prompt) {
            const store = await loadChatStore();
            const sendPrompt = () => {
              if (runs.current.get(session.id)?.id !== runId) return;
              store.updateChat(session.id, (cur) => ({
                working: true,
                items: store.pushed(cur.items, { kind: "user", text: prompt, images: [] }),
              }));
              void invoke("chat_send", {
                sessionId: session.id,
                text: prompt,
                images: [],
                model: session.model ?? null,
                reasoningEffort: session.reasoningEffort ?? null,
              }).catch((reason) => store.handleChatEvent(session.id, { type: "turnDone", error: String(reason) }));
            };
            if (chatReady) sendPrompt();
            else sendPendingPrompt = sendPrompt;
          }
        } else if (session.agent === "codex" && !providerSessionId) {
          // A fresh Codex thread has no previous task to continue.
          if (session.providerSessionId || prompt)
            toast.add({
              title: "Started a new Codex conversation",
              description: `No saved history was found for ${session.name}.`,
              type: "warning",
            });
        } else if (prompt && session.agent !== "claude") runOnStart(session.id, prompt);
        return true;
      } catch (reason) {
        if (runs.current.get(session.id)?.id === runId) endRun(session.id);
        if (session.mode === "login") {
          removeLogin(session.id);
          toast.add({ title: "Could not start sign-in", description: String(reason), type: "error" });
          return false;
        }
        setSessions((current) => current.map((item) => (item.id === session.id ? { ...item, running: false } : item)));
        setError(String(reason));
        return false;
      } finally {
        setStartingIds((current) => without(current, session.id));
      }
    },
    [clearAttention, clearWorking, endRun, markWorking, notifyAttention, removeLogin],
  );

  const resumeSession = useCallback(
    async (session: Session) => {
      // Taking the marker before launch makes this caller the sole owner of the continuation even
      // when another mount effect or click reaches the same in-flight process.
      const shouldContinue = session.agent !== "shell" && interrupted.current.delete(session.id);
      const prompt = "Lite restarted while you were working. Continue the previous task.";
      const launched = await launch(session, true, shouldContinue ? prompt : undefined);
      if (shouldContinue && !launched) interrupted.current.add(session.id);
      return launched;
    },
    [launch],
  );

  // Busy sessions belong back where they were without waiting for each tab to be visited. Idle tabs
  // keep their existing lazy resume behavior, and a shell never receives an agent prompt as a command.
  useEffect(() => {
    const pending = sessionsRef.current.filter(
      (session) => !session.mode && session.agent !== "shell" && interrupted.current.has(session.id),
    );
    if (pending.some((session) => session.id === selectedRef.current?.id))
      resumed.current = selectedRef.current?.id ?? "";
    for (const session of pending) void resumeSession(session);
  }, [resumeSession]);

  function recoverSession(session: Session): Promise<void> {
    const pending = recoveries.current.get(session.id);
    if (pending) return pending;
    if (recoveryFailures.current.has(session.id)) return Promise.resolve();
    if (
      !session.worktree ||
      startingIds.has(session.id) ||
      closingIds.current.has(session.id) ||
      closingAllRef.current
    ) {
      return Promise.resolve();
    }
    let stopped = false;
    let cleanup = () => Promise.resolve();
    const recovery = (async () => {
      try {
        const folder = await invoke<{ id: string; path: string } | null>("restore_worktree", {
          rootId: session.rootId,
          ownedOnly: true,
        });
        const live = sessionsRef.current.find((item) => item.id === session.id);
        if (!folder || !live?.running || closingIds.current.has(session.id) || closingAllRef.current) return;
        setStartingIds((current) => including(current, session.id));
        await invoke("stop_session", { sessionId: session.id });
        stopped = true;
        runs.current.delete(session.id);
        forgetShellAgent(session.id);
        const current = sessionsRef.current.find((item) => item.id === session.id) ?? live;
        // Keep the terminal mounted while its write queue holds later keystrokes behind recovery;
        // launch marks it disconnected if the replacement process cannot start.
        const restored = { ...current, cwd: folder.path, running: true };
        setSessions((current) => current.map((item) => (item.id === session.id ? restored : item)));
        resumed.current = session.id;
        await launch(restored, true);
      } catch (reason) {
        if (stopped) {
          setSessions((current) =>
            current.map((item) => (item.id === session.id ? { ...item, running: false } : item)),
          );
        }
        recoveryFailures.current.add(session.id);
        setError(`Session could not be recovered: ${String(reason)}`);
        throw reason;
      } finally {
        recoveries.current.delete(session.id);
        pendingCleanups.current.delete(cleanup);
        setStartingIds((current) => without(current, session.id));
      }
    })();
    cleanup = () => recovery.catch(() => {});
    recoveries.current.set(session.id, recovery);
    pendingCleanups.current.add(cleanup);
    holdSessionWrites(session.id, recovery);
    return recovery;
  }
  recoverRef.current = recoverSession;
  switchAccountRef.current = switchAccount;

  // Another account takes over this session alone, and the others keep theirs. The conversation moves once
  // the old process stops writing it; if it cannot, the session resumes on its own account.
  function switchAccount(session: Session, { name, label }: AccountRow) {
    return restartSession(session, true, false, async (stopped) => {
      try {
        const conversation = await invoke<string | null>("carry_conversation", {
          sessionId: stopped.id,
          agent: stopped.agent,
          from: stopped.account ?? null,
          to: name || null,
        });
        const accountLabel = label && label !== name ? label : undefined;
        return {
          ...stopped,
          account: name || undefined,
          accountLabel,
          providerSessionId: conversation ?? stopped.providerSessionId,
        };
      } catch (reason) {
        // A toast outlasts the relaunch, which clears the error line.
        toast.add({ title: "Could not switch accounts", description: String(reason), type: "error" });
        return stopped;
      }
    });
  }

  // Opening the app, or coming back to an idle session, brings its provider process back on its own.
  useEffect(() => {
    if (!selected || selected.mode || selected.running || selectedStarting || resumed.current === selected.id) return;
    resumed.current = selected.id;
    void resumeSession(selected);
  }, [selected, selectedStarting, resumeSession]);

  // Which repository a folder was cloned from is a fact about the folder, so it is asked for once when
  // the selection changes and never watched.
  const rootId = selected?.rootId ?? "";
  const remote = remotes[rootId] ?? "";
  useEffect(() => {
    if (!rootId) return;
    void invoke<string | null>("git_remote", { rootId })
      .then((url) => setRemotes((current) => ({ ...current, [rootId]: url ?? "" })))
      .catch(() => {});
  }, [rootId]);

  async function signIn({ agent, account, switching }: SignInTarget) {
    try {
      // Settings can start sign-in before New Session has checked for the CLI.
      const fromDraft = Boolean(draft && !draft.login && agent !== "shell");
      if (agent !== "shell" && !fromDraft) {
        const { installable } = await invoke<{ installable: boolean }>("agent_availability", { agent });
        if (installable) {
          setSettingsOpen(false);
          return openNewSession(agent);
        }
      }
      if (agent === "shell") {
        // A new computer gets Git and the GitHub CLI first; the toast appears only when that takes a while.
        let setup = "";
        const notice = setTimeout(() => {
          setup = toast.add({
            title: "Setting up GitHub",
            description: "Installing Git and the GitHub CLI this computer is missing.",
            type: "loading",
            timeout: 0,
            actionProps: { children: "Cancel", onClick: () => void invoke("cancel_install") },
          });
        }, 500);
        const ready = await invoke<boolean>("prepare_github").finally(() => {
          clearTimeout(notice);
          if (setup) toast.close(setup);
        });
        if (!ready) return;
      }
      const id = crypto.randomUUID();
      if (fromDraft && draft) setDraft({ ...draft, login: id });
      if (settingsOpen === true) {
        setSettingsTab("accounts");
        setSettingsOpen(id);
      }
      createSession({
        id,
        agent,
        account,
        switching,
        mode: "login",
        cwd: "",
        rootId: "",
        // A shell sign-in is the GitHub CLI's, which the new-session dialog lists repositories through.
        name: `Sign in · ${agent === "shell" ? "GitHub" : sessionLabel({ agent })}`,
        running: false,
      });
    } catch (reason) {
      setError(String(reason));
    }
  }

  function createSession(session: Session, fork?: string, pick?: boolean) {
    session = {
      ...session,
      createdAt: session.createdAt ?? Date.now(),
      uiMode:
        fork || pick ? undefined : (session.uiMode ?? (canUseChat(session) && defaultChatUi ? "chat" : undefined)),
    };
    resumed.current = session.id;
    setRecentFolders((folders) => rememberFolder(folders, session));
    setSessions((current) => [session, ...current]);
    setSelectedId(session.id);
    void launch(session, pick ? "pick" : false, undefined, fork);
  }

  // A fork continues a copy of the conversation in the same folder under its own folder grant, so
  // closing either tab leaves the other's access in place.
  async function forkSession(session: Session) {
    const source = await invoke<string>("fork_source", {
      sessionId: session.id,
      agent: session.agent,
      account: session.account,
      rootId: session.rootId,
    }).catch((reason) => void setError(String(reason)));
    if (!source) return;
    createSession(
      {
        ...session,
        id: crypto.randomUUID(),
        createdAt: undefined,
        rootId: crypto.randomUUID(),
        name: `${session.name} (fork)`,
        renamed: true,
        running: false,
        providerSessionId: undefined,
        archivedAt: undefined,
      },
      source,
    );
  }

  function reorderSession(draggedId: string, targetId: string, after: boolean) {
    if (sessionView.sort !== "manual") {
      const view = { ...sessionView, sort: "manual" as const };
      localStorage.setItem(SESSION_VIEW_KEY, JSON.stringify(view));
      setSessionView(view);
    }
    setSessions((current) => {
      const ordered = groupSessions(
        sortSessions(current, sessionView.sort),
        sessionView.grouping,
        attentionIds,
        working,
      ).flatMap((group) => group.sessions);
      const draggedIndex = ordered.findIndex((session) => session.id === draggedId);
      const targetIndex = ordered.findIndex((session) => session.id === targetId);
      if (draggedIndex < 0 || targetIndex < 0 || draggedIndex === targetIndex) return current;
      const dragged = ordered[draggedIndex];
      const target = ordered[targetIndex];
      const draggedGroup = sessionGroupKey(dragged, sessionView.grouping, attentionIds, working);
      const targetGroup = sessionGroupKey(target, sessionView.grouping, attentionIds, working);
      if (draggedGroup !== targetGroup) {
        const moved = ordered.filter(
          (session) => sessionGroupKey(session, sessionView.grouping, attentionIds, working) === draggedGroup,
        );
        const next = ordered.filter(
          (session) => sessionGroupKey(session, sessionView.grouping, attentionIds, working) !== draggedGroup,
        );
        const targets = next.flatMap((session, index) =>
          sessionGroupKey(session, sessionView.grouping, attentionIds, working) === targetGroup ? [index] : [],
        );
        const destination = after ? targets[targets.length - 1] + 1 : targets[0];
        next.splice(destination, 0, ...moved);
        return next;
      }
      const next = [...ordered];
      const [moved] = next.splice(draggedIndex, 1);
      const destination = next.findIndex((session) => session.id === targetId) + Number(after);
      next.splice(destination, 0, moved);
      return next;
    });
  }

  function sessionUndoToast(
    session: Session,
    completed: Promise<boolean>,
    undo: () => Promise<void> | void,
    cleanup: () => Promise<void>,
  ) {
    let undone = false;
    let toastId = "";
    let finishing: Promise<void> | undefined;
    const finish = () => (finishing ??= completed.then((successful) => (successful ? cleanup() : undefined)));
    pendingCleanups.current.add(finish);
    void completed.then((successful) => {
      if (!successful) {
        pendingCleanups.current.delete(finish);
        toast.close(toastId);
      }
    });
    toastId = toast.add({
      title: "Closed",
      description: session.name,
      type: "success",
      timeout: 8000,
      onClose: async () => {
        if (!undone) await finish();
        pendingCleanups.current.delete(finish);
      },
      actionProps: {
        children: "Undo",
        onClick: () => {
          undone = true;
          pendingCleanups.current.delete(finish);
          toast.close(toastId);
          const recovery = Promise.resolve(undo());
          const finishRecovery = () => recovery;
          pendingCleanups.current.add(finishRecovery);
          void recovery.finally(() => pendingCleanups.current.delete(finishRecovery));
        },
      },
    });
  }

  // Restarting replaces the provider process and resumes the same conversation, so changed settings and
  // an updated CLI take effect without the session losing its place.
  // prepare receives the stopped session once its process exits and returns the session to launch.
  async function restartSession(
    session: Session,
    select = true,
    recovered = false,
    prepare = (stopped: Session) => Promise.resolve(stopped),
    resume = true,
  ) {
    // A close in flight owns this session's fate: restarting now would inherit a worktree the
    // close dialog is about to take away.
    const recovering = recoveries.current.get(session.id);
    if (recovering) {
      const restart = () => {
        const current = sessionsRef.current.find((item) => item.id === session.id);
        if (current) void restartSession(current, select, true, prepare, resume);
      };
      void recovering.then(restart, restart);
      return;
    }
    if ((!recovered && startingIds.has(session.id)) || closingIds.current.has(session.id)) return;
    recoveryFailures.current.delete(session.id);
    clearAttention(session.id);
    runs.current.delete(session.id);
    forgetShellAgent(session.id);
    setStartingIds((current) => including(current, session.id));
    if (select) {
      setSelectedId(session.id);
      resumed.current = session.id;
    }
    try {
      await invoke("stop_session", { sessionId: session.id });
    } catch (reason) {
      // The old process is still running, so launching again reattaches to it.
      if (await launch(session, true)) setError(`Session could not be restarted: ${String(reason)}`);
      return;
    }
    clearWorking(session.id);
    // The resumed process draws its conversation again, so the old output is not replayed above it.
    resetOutput(session.id);
    if (chatStore) void chatStore.then((store) => store.resetChat(session.id)).catch(() => {});
    let stopped: Session;
    try {
      stopped = await prepare({ ...session, running: false });
      flushSync(() => setSessions((current) => current.map((item) => (item.id === session.id ? stopped : item))));
    } catch (reason) {
      setStartingIds((current) => without(current, session.id));
      setSessions((current) => current.map((item) => (item.id === session.id ? { ...item, running: false } : item)));
      setError(String(reason));
      return;
    }
    await launch(stopped, resume);
  }

  function toggleUiMode(session: Session) {
    void restartSession(session, true, false, async (stopped) => ({
      ...stopped,
      uiMode: stopped.uiMode === "chat" ? "terminal" : "chat",
    }));
  }

  function switchChatProvider(session: Session, agent: Agent, provider?: ModelProvider) {
    void restartSession(
      session,
      true,
      false,
      async (stopped) => {
        const store = await loadChatStore();
        store.appendChatDivider(stopped.id, `Switched to ${sessionLabel({ agent, provider })}`);
        return {
          ...stopped,
          agent,
          provider,
          account: undefined,
          accountLabel: undefined,
          model: undefined,
          reasoningEffort: undefined,
          flags: undefined,
          providerSessionId: undefined,
          uiMode: "chat",
        };
      },
      false,
    );
  }

  function restartAllSessions() {
    for (const session of active) void restartSession(session, session.id === selectedId);
  }

  // Runs one worktree cleanup operation after another: the caller gets its own result, the
  // queue never jams on a failure.
  function enqueueCleanup<T>(operation: () => Promise<T>): Promise<T> {
    const run = cleanupQueue.current.then(operation, operation);
    cleanupQueue.current = run.catch(() => undefined);
    return run;
  }

  // Worktree cleanup runs first so a failed removal can restore a session whose provider metadata
  // and folder grant are still intact.
  async function cleanupSession(session: Session): Promise<{ error: string; restorable: boolean }> {
    recoveryFailures.current.delete(session.id);
    let error = "";
    let restorable = false;
    if (session.worktree) {
      const keep = keptWorktrees.current.delete(session.id);
      try {
        if (keep) {
          // Kept at the user's choice: Lite forgets it made the worktree; the folder is the user's now.
          await enqueueCleanup(() => invoke("forget_worktree", { rootId: session.rootId }));
        } else {
          // The grant is still needed for this, so the worktree goes before it does. Force and
          // its scope were the user's answer at close time; the backend re-reads the tree
          // immediately before removing, so nothing written since the confirmation is taken
          // against a narrower approval.
          const approved = forceWorktree.current.get(session.id);
          forceWorktree.current.delete(session.id);
          await enqueueCleanup(() =>
            invoke("remove_worktree", {
              rootId: session.rootId,
              force: approved !== undefined,
              dirtyCovered: approved ?? false,
            }),
          );
        }
      } catch (reason) {
        error ||= String(reason);
        // Restorable while Lite's record exists: a restored tab retries — through the dialog
        // while the folder stands, through the gone path once it does not, and through the same
        // keep choice after a failed forget. A failure with no record left (or an unknown state)
        // is only reported, and the record is never erased for the user by a failure.
        restorable = await invoke<{ recorded: boolean }>("worktree_state", {
          rootId: session.rootId,
        })
          .then((state) => state.recorded)
          .catch(() => false);
      }
    }
    if (restorable) {
      setError(`Session closed, but local cleanup failed: ${error}`);
      return { error, restorable };
    }
    try {
      await invoke("delete_session_data", {
        sessionId: session.id,
        agent: session.agent,
        account: session.agent === "claude" || session.agent === "gemini" ? session.account : undefined,
      });
    } catch (reason) {
      error ||= String(reason);
    }
    try {
      if (session.rootId) await invoke("revoke_directory", { rootId: session.rootId });
    } catch (reason) {
      error ||= String(reason);
    }
    clearOutput(session.id);
    if (chatStore) void chatStore.then((store) => store.clearChat(session.id)).catch(() => {});
    clearInspectorCache(session.id);
    if (error) setError(`Session closed, but local cleanup failed: ${error}`);
    return { error, restorable };
  }

  // A worktree session owns the folder it runs in, so closing one first asks whether the folder
  // and its branch go with the tab. Everything else closes directly.
  function closeSession(session: Session, recovered = false) {
    if (!canCloseEditors(session.id)) return;
    const recovering = recoveries.current.get(session.id);
    if (recovering) {
      const close = () => {
        const current = sessionsRef.current.find((item) => item.id === session.id);
        if (current) closeSession(current, true);
      };
      void recovering.then(close, close);
      return;
    }
    if (!recovered && startingIds.has(session.id)) return;
    if (session.mode === "login") {
      endRun(session.id);
      removeLogin(session.id);
      void invoke("stop_session", { sessionId: session.id }).catch((reason) => setError(String(reason)));
      return;
    }
    if (!session.worktree) return closeSessionNow(session);
    // One close flow across the app at a time: the dialog is singular, so from probe to answer
    // only one worktree session may be closing at all — a second would overwrite the dialog and
    // strand the first in closingIds.
    if (closingIds.current.size !== 0) return;
    closingIds.current.add(session.id);
    // A close that reaches here makes its own keep/force decision; anything left by an undone
    // close is void, and the gone and damaged paths below never re-ask.
    keptWorktrees.current.delete(session.id);
    forceWorktree.current.delete(session.id);
    void invoke<{
      recorded: boolean;
      gone: boolean;
      force: boolean;
      changes: number;
      changesTruncated: boolean;
      damaged: boolean;
      branch: string;
      path: string;
    }>("worktree_state", { rootId: session.rootId })
      .then((state) => {
        // No record means nothing Lite can clean up: the folder is the user's, the tab just closes.
        if (!state.recorded) {
          closingIds.current.delete(session.id);
          return closeSessionNow({ ...session, worktree: false });
        }
        // A folder already gone leaves the branch and the record, and losing those is still the
        // user's call — not least because a branch that cannot be deleted needs a keep route out.
        if (state.gone) {
          if (!state.branch) {
            closingIds.current.delete(session.id);
            return closeSessionNow(session);
          }
          return setClosingWorktree({
            session,
            branch: state.branch,
            force: false,
            changes: 0,
            changesTruncated: false,
            folder: state.path,
            gone: true,
            damaged: false,
          });
        }
        // A folder whose git data cannot be read still gets its keep route: keeping needs no git,
        // and deletion then runs without force so git's own checks are the gate.
        if (state.damaged) {
          return setClosingWorktree({
            session,
            branch: state.branch,
            force: false,
            changes: 0,
            changesTruncated: false,
            folder: state.path,
            gone: false,
            damaged: true,
          });
        }
        setClosingWorktree({
          session,
          branch: state.branch,
          force: state.force,
          changes: state.changes,
          changesTruncated: state.changesTruncated,
          folder: state.path,
          gone: false,
          damaged: false,
        });
      })
      // The state could not be read, so nothing is known about what closing would delete: the
      // session stays and the error says why, so closing can be tried again.
      .catch((reason) => {
        closingIds.current.delete(session.id);
        setError(String(reason));
      });
  }

  function confirmCloseWorktree(remove: boolean) {
    if (!closingWorktree) return;
    const { session, force, changes } = closingWorktree;
    closingIds.current.delete(session.id);
    setClosingWorktree(undefined);
    // Keep-or-delete travels beside the session, not in it: Undo restores the session exactly as
    // it was, worktree flag included, and cleanup reads the choice from here.
    if (remove) {
      if (force) forceWorktree.current.set(session.id, changes > 0);
    } else {
      keptWorktrees.current.add(session.id);
    }
    closeSessionNow(session, false);
  }

  function untrack(sessionId: string) {
    clearAttention(sessionId);
    if (resumed.current === sessionId) resumed.current = "";
    endRun(sessionId);
  }

  // Archiving stops the session and frees its output, but keeps everything closing deletes — the
  // provider's record, the folder grant, a worktree, linked issues — so opening it again resumes it.
  function archiveSession(session: Session) {
    const busy =
      startingIds.has(session.id) || recoveries.current.has(session.id) || closingIds.current.has(session.id);
    if (busy || !canCloseEditors(session.id)) return;
    // Untracked first, so the exit the stop causes is not read as the session ending on its own. Nothing
    // is put away until its process is: a session that will not stop is reattached where it was.
    untrack(session.id);
    void invoke("stop_session", { sessionId: session.id }).then(
      () => {
        setSessions((current) => changeFirst(current, session.id, { running: false, archivedAt: Date.now() }));
        const next = sessionsRef.current.find((item) => item.id !== session.id && !item.archivedAt)?.id ?? "";
        setSelectedId((current) => (current === session.id ? next : current));
        clearOutput(session.id);
        if (chatStore) void chatStore.then((store) => store.clearChat(session.id)).catch(() => {});
      },
      async (reason) => {
        if (await launch(session, true)) setError(`Session could not be archived: ${String(reason)}`);
      },
    );
  }

  // Ordinary closing is reversible: the row leaves immediately and its PTY stops, while the provider
  // metadata and directory grant remain until the toast closes. A worktree's explicit keep/delete
  // choice instead runs cleanup as soon as the PTY stops, while the confirmation is still current.
  function closeSessionNow(session: Session, reversible = true) {
    if (startingIds.has(session.id)) return;
    const index = sessions.findIndex((item) => item.id === session.id);
    const wasSelected = selectedId === session.id;
    const nextSelectedId = sessions.find((item) => item.id !== session.id && !item.archivedAt)?.id ?? "";
    untrack(session.id);
    setSessions((current) => current.filter((item) => item.id !== session.id));
    if (wasSelected) setSelectedId(nextSelectedId);

    function restore(running: boolean) {
      keptWorktrees.current.delete(session.id);
      forceWorktree.current.delete(session.id);
      setSessions((current) => {
        if (current.some((item) => item.id === session.id)) {
          return current.map((item) => (item.id === session.id ? { ...item, running } : item));
        }
        const restored = [...current];
        restored.splice(Math.min(index, restored.length), 0, { ...session, running });
        return restored;
      });
      if (wasSelected) setSelectedId((current) => (current === nextSelectedId ? session.id : current));
    }
    const stopped = invoke("stop_session", { sessionId: session.id }).then(
      () => true,
      async (reason) => {
        const restored = { ...session, running: false };
        setStartingIds((current) => including(current, session.id));
        resumed.current = session.id;
        restore(false);
        if (await launch(restored, true)) {
          setError(`Session could not be closed; it was restored: ${String(reason)}`);
        }
        return false;
      },
    );
    if (!reversible) {
      const cleanup = async () => {
        const successful = await stopped;
        if (!successful) return;
        const { error, restorable } = await cleanupSession(session);
        if (error && restorable) restore(false);
      };
      pendingCleanups.current.add(cleanup);
      void cleanup().finally(() => pendingCleanups.current.delete(cleanup));
      return;
    }
    sessionUndoToast(
      session,
      stopped,
      () => {
        // An archived session goes back to the archive as it was, with nothing to start.
        if (session.archivedAt) return restore(false);
        const restored = { ...session, running: false };
        setStartingIds((current) => including(current, session.id));
        resumed.current = session.id;
        restore(false);
        return stopped.then(async (successful) => {
          if (successful) {
            await launch(restored, true);
          }
        });
      },
      async () => {
        // Only a cleanup whose destructive part failed restores the session: there is still
        // something to retry, and nothing was lost by bringing the tab back.
        const { error, restorable } = await cleanupSession(session);
        if (error && restorable) restore(false);
      },
    );
  }

  async function checkForUpdates() {
    // The dialog owns an install once it has started one. Re-entering here would reset it out of
    // sight and offer a second install while the first is still running.
    if (updateOpen && (updateStatus === "checking" || updateStatus === "installing")) return;
    setUpdateOpen(true);
    setUpdateStatus("checking");
    setUpdateError("");
    setReleaseNotes("");
    try {
      // A release would replace this build rather than update it, so a local build asks its own tree.
      if (commit) {
        const next = await invoke<string | null>("local_update");
        setAvailableVersion(next ?? "");
        setUpdateStatus(next ? "rebuild" : "current");
      } else {
        const next = await askRelease();
        setAvailableVersion(next?.version ?? "");
        setReleaseNotes(next?.notes ?? "");
        setUpdateStatus(next?.available ? "available" : "current");
      }
    } catch (reason) {
      setUpdateError(String(reason));
      setUpdateStatus("error");
    }
  }

  // The build command reports completion; its shell stays open with the output available.
  const buildRunning =
    rebuilding ||
    sessions.some((session) => session.mode === "rebuild" && (session.running || startingIds.has(session.id)));

  async function rebuild() {
    // One build at a time: the dialog closes on the click, but checking again reopens it still behind
    // its tree, and a second build would contend with the first over the same target and dist folders.
    if (buildRunning) return;
    setRebuilding(true);
    try {
      const folder = await invoke<{ id: string; path: string }>("grant_repo");
      const session: Session = {
        id: crypto.randomUUID(),
        agent: "shell",
        cwd: folder.path,
        rootId: folder.id,
        name: "Rebuild Lite",
        mode: "rebuild",
        renamed: true,
        running: false,
      };
      setUpdateOpen(false);
      createSession(session);
    } catch (reason) {
      setUpdateError(String(reason));
      setUpdateStatus("error");
    } finally {
      setRebuilding(false);
    }
  }

  async function installUpdate() {
    if (!canCloseEditors()) return;
    setUpdateProgress(null);
    // React may not have committed the last working-state effect when this click changes the update
    // state. Persist from the live owners now, excluding closed, disconnected and shell sessions.
    const sessions = new Set(
      sessionsRef.current
        .filter((session) => session.running && !session.mode && session.agent !== "shell")
        .map((session) => session.id),
    );
    localStorage.setItem(
      WORKING_KEY,
      JSON.stringify([...workingRef.current].filter((sessionId) => sessions.has(sessionId))),
    );
    setUpdateStatus("installing");
    // A download only reports itself while it is running, so it is heard for exactly that long. A
    // successful install restarts Lite from underneath this, and the failures it can return come
    // back here to be shown.
    const stop = await listen<number>("update-progress", ({ payload }) => setUpdateProgress(payload));
    try {
      await invoke("install_update");
    } catch (reason) {
      setUpdateError(String(reason));
      setUpdateStatus("error");
    } finally {
      stop();
    }
  }

  function changeUpdateOpen(open: boolean) {
    if (!open && (updateStatus === "checking" || updateStatus === "installing")) return;
    setUpdateOpen(open);
    if (!open) setAvailableVersion("");
  }

  return (
    <TooltipProvider>
      <AppContextMenu
        terminalMenu={terminalMenu}
        sessions={sessions}
        selectedId={selectedId}
        startingIds={startingIds}
        onSelectSession={(session) => openRef.current(session)}
        onRenameSession={(session) => {
          if (!session.archivedAt) openRef.current(session);
          setRenamingId(session.id);
          if (shut.sidebar) glide(sidebarPanel.current, share(sidebarPanel.current, SIDES.sidebar.size));
        }}
        onForkSession={(session) => void forkSession(session)}
        onRestartSession={(session) => void restartSession(session)}
        onArchiveSession={archiveSession}
        onCloseSession={closeSession}
        onRestartAll={restartAllSessions}
        onCloseAll={() => setClosingAll(true)}
      >
        <div ref={layout} className="flex h-screen flex-col overflow-hidden bg-background text-foreground">
          {/* The window buttons sit inside this bar on macOS, so it doubles as the title bar and drags the window. */}
          <header
            data-tauri-drag-region="deep"
            className="relative flex h-9 shrink-0 items-center border-b bg-sidebar text-sidebar-foreground"
          >
            <div
              className={`flex h-full min-w-fit shrink-0 items-center gap-[3px] overflow-hidden ${shut.sidebar ? "p-0" : "px-[13px] in-data-[titlebar=overlay]:pl-[86px]"}`}
              style={{ width: shut.sidebar ? 0 : "var(--sidebar-width, 20%)" }}
            >
              {shut.sidebar ? null : (
                <>
                  <ActionIconButton
                    size="icon-sm"
                    tooltip="View Lite on GitHub"
                    aria-label="Lite on GitHub"
                    data-context-url="https://github.com/ultralytics/lite"
                    onClick={() => void invoke("open_url", { url: "https://github.com/ultralytics/lite" })}
                  >
                    <UltralyticsLogomark className="size-[18px]" />
                  </ActionIconButton>
                  <VersionBadge
                    className="h-[18px] px-1.5 text-[11px]"
                    version={version}
                    commit={commit}
                    built={built}
                    release={release}
                    onCheck={() => void checkForUpdates()}
                  />
                </>
              )}
            </div>
            <div
              className={`flex h-full min-w-0 flex-1 items-center gap-2 pr-3 pl-[13px] ${shut.sidebar ? "in-data-[titlebar=overlay]:pl-[86px]" : ""}`}
            >
              {selected ? (
                <>
                  <ProviderIcon
                    agent={shellAgents.get(selected.id) ?? selected.agent}
                    provider={selected.provider}
                    className="size-4 shrink-0"
                  />
                  <Tooltip>
                    <TooltipTrigger
                      render={
                        <button
                          type="button"
                          className="min-w-0 truncate rounded-sm text-xs font-medium hover:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                          aria-label={`Switch session, ${selected.name}`}
                          aria-keyshortcuts={shortcutAria("switchSession")}
                          onClick={() => setSessionSwitcherOpen(true)}
                        />
                      }
                    >
                      {selected.name}
                    </TooltipTrigger>
                    <TooltipContent>Switch session · {shortcutText("switchSession")}</TooltipContent>
                  </Tooltip>
                  {selected.rootId && (
                    <Tooltip>
                      <TooltipTrigger
                        render={
                          <button
                            type="button"
                            className="min-w-0 max-w-full overflow-hidden rounded-sm text-left font-mono text-[11px] text-muted-foreground enabled:hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                            aria-label={selected.host ? undefined : `Open ${selected.cwd} in file browser`}
                            disabled={Boolean(selected.host)}
                            data-context-value={selected.cwd}
                            title={selected.host ? hostPath(selected, selected.cwd) : undefined}
                            onClick={() => void invoke("open_directory", { rootId: selected.rootId })}
                          />
                        }
                      >
                        <span className="block w-fit max-w-full truncate">{hostPath(selected, selected.cwd)}</span>
                      </TooltipTrigger>
                      {selected.host ? null : <TooltipContent>Open {selected.cwd} in file browser</TooltipContent>}
                    </Tooltip>
                  )}
                </>
              ) : (
                <span className="text-sm font-semibold">Lite</span>
              )}
            </div>
            {selected && remote ? (
              <Button
                variant="ghost"
                size="sm"
                className="ml-2 min-w-0 max-w-[22%] shrink gap-1.5 text-muted-foreground"
                data-context-url={remote}
                aria-label={`Open ${remote}`}
                onClick={() => void invoke("open_url", { url: remote })}
              >
                <GitBranch className="size-3.5 shrink-0" />
                <Tooltip>
                  <TooltipTrigger render={<span className="min-w-0 truncate font-mono text-[11px]" />}>
                    {repoName(remote)}
                  </TooltipTrigger>
                  <TooltipContent>Open {remote}</TooltipContent>
                </Tooltip>
              </Button>
            ) : null}
            <div className="mr-3 ml-2 flex shrink-0 items-center gap-0.5 pl-2">
              <ActionIconButton
                size="icon-sm"
                tooltip="Activity"
                aria-label="Activity"
                onClick={() => setActivityOpen(true)}
              >
                <Activity />
              </ActionIconButton>
              <Tooltip>
                <TooltipTrigger
                  render={
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      className="relative"
                      onClick={() => setTheme(theme === "dark" ? "light" : "dark")}
                      aria-label={theme === "dark" ? "Switch to light mode" : "Switch to dark mode"}
                    />
                  }
                >
                  <Sun className="size-4 rotate-0 scale-100 transition-transform motion-reduce:transition-none dark:-rotate-90 dark:scale-0" />
                  <Moon className="absolute size-4 rotate-90 scale-0 transition-transform motion-reduce:transition-none dark:rotate-0 dark:scale-100" />
                </TooltipTrigger>
                <TooltipContent>{theme === "dark" ? "Light mode" : "Dark mode"}</TooltipContent>
              </Tooltip>
              <Tooltip>
                <TooltipTrigger
                  render={
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      aria-label="Settings"
                      onClick={() => setSettingsOpen(true)}
                    />
                  }
                >
                  <SettingsIcon />
                </TooltipTrigger>
                <TooltipContent>Settings</TooltipContent>
              </Tooltip>
            </div>
          </header>
          <ResizablePanelGroup orientation="horizontal" className="min-h-0 flex-1">
            <ResizablePanel
              panelRef={sidebarPanel}
              defaultSize={SIDES.sidebar.size}
              minSize={RAIL}
              maxSize={SIDES.sidebar.max}
              onResize={(size) => rail("sidebar", size)}
            >
              <aside
                data-context-surface
                data-zoom-panel="sidebar"
                aria-label="Sessions"
                className="@container/sessions flex h-full w-full flex-col bg-sidebar text-sidebar-foreground"
                onKeyDownCapture={(event) => {
                  if (!shut.sidebar && matchesShortcut(event.nativeEvent, "find")) {
                    event.preventDefault();
                    sessionSearch.current?.focus();
                    sessionSearch.current?.select();
                  }
                }}
              >
                <PanelZoomControls zoom={zoomSidebar} />
                {shut.sidebar ? (
                  <ScrollArea className="min-h-0 flex-1">
                    <div className="flex animate-in flex-col items-center gap-0.5 py-1.5 fade-in duration-200">
                      <ActionIconButton
                        size="icon-sm"
                        tooltip="Expand sessions"
                        tooltipSide="right"
                        aria-label="Expand sessions"
                        data-context-expand-sessions
                        onClick={() => glide(sidebarPanel.current, share(sidebarPanel.current, SIDES.sidebar.size))}
                      >
                        <ChevronRight />
                      </ActionIconButton>
                      <ActionIconButton
                        size="icon-sm"
                        tooltip="New session"
                        tooltipSide="right"
                        aria-label="New session"
                        data-context-new-session
                        onClick={() => openNewSession()}
                      >
                        <Plus />
                      </ActionIconButton>
                      {active.map((session) => (
                        <Tooltip key={session.id}>
                          <TooltipTrigger
                            render={
                              <Button
                                variant="ghost"
                                size="icon-sm"
                                aria-pressed={session.id === selectedId}
                                aria-label={attention.includes(session.id) ? `${session.name}; ready` : session.name}
                                data-context-session={session.id}
                                className={
                                  session.id === selectedId
                                    ? "border-sidebar-border bg-sidebar-accent dark:border-transparent"
                                    : "hover:bg-sidebar-accent/60"
                                }
                                onClick={() => openRef.current(session)}
                              />
                            }
                          >
                            <SessionBadge
                              session={session}
                              agent={shellAgents.get(session.id)}
                              active={session.id === selectedId}
                              attention={attention.includes(session.id)}
                              starting={startingIds.has(session.id)}
                              working={working.has(session.id)}
                            />
                          </TooltipTrigger>
                          <TooltipContent side="right">{session.name}</TooltipContent>
                        </Tooltip>
                      ))}
                    </div>
                  </ScrollArea>
                ) : (
                  <>
                    <div className="flex shrink-0 flex-wrap items-center justify-between gap-x-0.5 gap-y-1 px-2 py-1.5">
                      <SearchInput
                        inputRef={sessionSearch}
                        value={query}
                        placeholder="Search"
                        ariaLabel="Search sessions"
                        onChange={setQuery}
                        className="min-w-0 flex-1 @max-[15.5rem]/sessions:basis-full"
                      />
                      <ActionIconButton
                        size="icon-sm"
                        tooltip="New session"
                        aria-label="New session"
                        data-context-new-session
                        onClick={() => openNewSession()}
                      >
                        <Plus />
                      </ActionIconButton>
                      <ActionIconButton
                        size="icon-sm"
                        tooltip={sessionView.activity ? "Hide activity" : "Show activity"}
                        aria-label="Sidebar activity"
                        aria-pressed={sessionView.activity}
                        className="aria-pressed:bg-sidebar-accent aria-pressed:text-sidebar-accent-foreground"
                        onClick={() => changeSessionView({ ...sessionView, activity: !sessionView.activity })}
                      >
                        <Activity />
                      </ActionIconButton>
                      <SessionViewOptions view={sessionView} onChange={changeSessionView} />
                      <ActionIconButton
                        size="icon-sm"
                        tooltip="Collapse sessions"
                        aria-label="Collapse sessions"
                        data-context-collapse-sessions
                        onClick={() => glide(sidebarPanel.current, RAIL)}
                      >
                        <ChevronLeft />
                      </ActionIconButton>
                    </div>
                    {sidebarActivity ? <SidebarActivityCard snapshot={snapshot} resource={resource} /> : null}
                    <ScrollArea className="min-h-0 flex-1" {...freezeHandlers}>
                      {/* Clipped so a dragged row's transform never lengthens what edge scrolling can reach. */}
                      <div className="flex min-h-full flex-col space-y-0.5 overflow-clip px-2 pb-2" data-session-list>
                        {query && !visible.length ? (
                          <p style={sidebarZoom} className="px-2 py-1.5 text-xs wrap-anywhere text-muted-foreground">
                            No session matches “{query}”.
                          </p>
                        ) : null}
                        {renderedGroups.map((group) => {
                          const archive = group.key === "archived";
                          const open = Boolean(query.trim()) || !collapsedGroups.has(group.key);
                          return (
                            <section
                              key={group.key}
                              data-archive-drop={archive ? "" : undefined}
                              className={
                                archive ? "mt-auto border-t pt-2 data-[drop=archive]:bg-sidebar-accent" : undefined
                              }
                            >
                              {sessionView.grouping === "none" && !archive ? null : (
                                <button
                                  type="button"
                                  className="flex min-h-7 w-full items-center gap-1.5 rounded-md px-1.5 text-left text-[11px] font-medium text-muted-foreground hover:bg-sidebar-accent/60 hover:text-sidebar-accent-foreground outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50"
                                  title={group.title}
                                  aria-label={`${group.name}, ${group.sessions.length} session${group.sessions.length === 1 ? "" : "s"}`}
                                  aria-expanded={open}
                                  onClick={(event) => {
                                    // The archive ends the list, so its rows open below the fold unless brought into view.
                                    const section = event.currentTarget.parentElement;
                                    if (archive && !open)
                                      requestAnimationFrame(() => section?.scrollIntoView({ block: "nearest" }));
                                    setCollapsedGroups((current) => {
                                      const next = new Set(current);
                                      if (next.has(group.key)) next.delete(group.key);
                                      else next.add(group.key);
                                      return next;
                                    });
                                  }}
                                >
                                  <ChevronRight
                                    aria-hidden="true"
                                    className={`size-3 transition-transform motion-reduce:transition-none ${open ? "rotate-90" : ""}`}
                                  />
                                  {archive ? (
                                    <Archive aria-hidden="true" className="size-3" />
                                  ) : sessionView.grouping === "state" ? (
                                    <span
                                      aria-hidden="true"
                                      className={`size-2 rounded-full ${SESSION_STATUS[group.key.slice("state:".length) as keyof typeof SESSION_STATUS].dot}`}
                                    />
                                  ) : sessionView.grouping === "repository" ? (
                                    <GitBranch aria-hidden="true" className="size-3" />
                                  ) : (
                                    <Folder aria-hidden="true" className="size-3" />
                                  )}
                                  <span className="min-w-0 flex-1 truncate" style={sidebarZoom}>
                                    {group.name}
                                  </span>
                                  <span className="tabular-nums">{group.sessions.length}</span>
                                </button>
                              )}
                              {open ? (
                                <div className="space-y-0.5">
                                  {archive && !group.sessions.length && !query.trim() ? (
                                    <p style={sidebarZoom} className="px-2 py-1.5 text-xs text-muted-foreground">
                                      Drag a session here to archive it.
                                    </p>
                                  ) : null}
                                  {group.sessions.map((session) => (
                                    <SessionRow
                                      key={session.id}
                                      session={session}
                                      agent={shellAgents.get(session.id)}
                                      active={session.id === selectedId}
                                      attention={attention.includes(session.id)}
                                      starting={startingIds.has(session.id)}
                                      working={working.has(session.id)}
                                      renaming={renamingId === session.id}
                                      textZoom={sidebarZoom}
                                      groupBounded={sessionView.grouping === "state"}
                                      metric={
                                        <SessionMetric load={loadOf(session)} resource={resource} style={sidebarZoom} />
                                      }
                                      onSelect={() => openRef.current(session)}
                                      onRename={(name) =>
                                        setSessions((current) =>
                                          current.map((item) =>
                                            item.id === session.id ? { ...item, name, renamed: true } : item,
                                          ),
                                        )
                                      }
                                      onRenamingChange={(renaming) => setRenamingId(renaming ? session.id : "")}
                                      {...(!sidebarActivity && {
                                        onReorder: (targetId, after) => reorderSession(session.id, targetId, after),
                                        onMove: (direction) => {
                                          const rows = archive ? group.sessions : displayed;
                                          const index = rows.findIndex((item) => item.id === session.id);
                                          const target = rows[index + direction];
                                          if (target) reorderSession(session.id, target.id, direction > 0);
                                        },
                                      })}
                                      onRestart={archive ? undefined : () => void restartSession(session)}
                                      onArchive={archive || session.mode ? undefined : () => archiveSession(session)}
                                      onClose={() => closeSession(session)}
                                    />
                                  ))}
                                </div>
                              ) : null}
                            </section>
                          );
                        })}
                      </div>
                    </ScrollArea>
                  </>
                )}
              </aside>
            </ResizablePanel>
            <ResizableHandle withHandle aria-label="Resize sessions" />
            <ResizablePanel defaultSize="55%" minSize="38%">
              <section className="flex h-full min-w-0 flex-col">
                {selected ? (
                  <div className="group/terminal relative min-h-0 flex-1 overflow-clip">
                    {/* A background terminal is hidden and moved off the viewport rather than shut: xterm
                          pauses its renderer from an IntersectionObserver, which visibility alone never
                          satisfies, and display:none would hand the fit addon a percentage height to read
                          as pixels and shrink the child's window. Off screen, output is parsed but not drawn, so a
                          terminal keeps the scrollbar height it was last drawn at. The surface clips it: once the
                          window shrinks, that height would otherwise give the panel a scroll range, and every
                          terminal would sit scrolled partway out of view. */}
                    {sessions.map((session) => {
                      if (!session.running && !runs.current.has(session.id)) return null;
                      const chat = isChatSession(session);
                      const isActive = selected.running && session.id === selectedId;
                      return (
                        <div
                          key={session.id}
                          aria-hidden={!isActive}
                          className={`absolute inset-0 ${isActive ? "" : "invisible translate-x-[-200vw]"}`}
                        >
                          <PanelBoundary key={session.id}>
                            <Suspense fallback={<div className="absolute inset-0 bg-background" />}>
                              {chat ? (
                                <ChatView
                                  session={session}
                                  active={isActive}
                                  onOpenFile={setFileRequest}
                                  onSwitchProvider={(agent, provider) => switchChatProvider(session, agent, provider)}
                                  onModelChange={(model, reasoningEffort) =>
                                    setSessions((current) =>
                                      current.map((item) =>
                                        item.id === session.id ? { ...item, model, reasoningEffort } : item,
                                      ),
                                    )
                                  }
                                  onPrompt={(text) => renameFromPrompt(session.id, text)}
                                />
                              ) : (
                                <TerminalView
                                  menu={terminalMenu}
                                  onCopy={writeClipboard}
                                  sessionId={session.id}
                                  rootId={session.rootId}
                                  agent={shellAgents.get(session.id) ?? session.agent}
                                  theme={theme}
                                  font={terminalFont}
                                  fontSize={terminalFontSize}
                                  active={isActive}
                                  working={working.has(session.id)}
                                  onFit={startingIds.has(session.id) ? runs.current.get(session.id)?.fit : undefined}
                                  onZoom={zoomTerminal}
                                  onOutput={(output, terminalStream) =>
                                    rememberGitHubReferences(session.id, output, terminalStream)
                                  }
                                  onOpenFile={setFileRequest}
                                  onRecover={() => recoverSession(session)}
                                  onPrompt={(text) => {
                                    const agent = session.agent === "shell" ? commandAgent(text) : undefined;
                                    if (agent && !session.host)
                                      void invoke("watch_shell_agent", { sessionId: session.id, agent }).catch(
                                        (reason) =>
                                          console.error(
                                            `Lite could not follow the agent in session ${session.id}:`,
                                            reason,
                                          ),
                                      );
                                    renameFromPrompt(session.id, text);
                                  }}
                                />
                              )}
                            </Suspense>
                          </PanelBoundary>
                        </div>
                      );
                    })}
                    {selected.running || selectedStarting ? (
                      <fieldset
                        aria-label="Session actions"
                        className="absolute top-2 right-2 z-20 hidden items-center gap-0.5 rounded-lg bg-background/90 p-0.5 text-muted-foreground shadow-sm group-hover/terminal:inline-flex group-focus-within/terminal:inline-flex has-aria-expanded:inline-flex"
                        onMouseDown={(event) => event.preventDefault()}
                      >
                        {!selected.host &&
                        !selected.mode &&
                        isAccountAgent(selected.agent) &&
                        (selected.agent !== "codex" || (selected.provider ?? "openai") === "openai") ? (
                          <AccountMenu
                            agent={selected.agent}
                            rows={accounts(selected.agent).rows}
                            value={
                              accounts(selected.agent).rows.find((row) => row.group.includes(selected.account ?? ""))
                                ?.name ?? ""
                            }
                            auth={accountAuth}
                            finalFocus={
                              settingsOpen
                                ? false
                                : () =>
                                    isChatSession(selected)
                                      ? document.querySelector<HTMLElement>(
                                          `[data-chat-pane="${CSS.escape(selected.id)}"] [data-chat-input]`,
                                        )
                                      : terminalMenu.current?.terminal.textarea
                            }
                            variant="ghost"
                            disabled={selectedStarting}
                            onOpenChange={(open) => {
                              if (open) void readProviderAuth().then(setAccountAuth, () => {});
                            }}
                            onPick={(account) => {
                              const row = accounts(selected.agent).rows.find((item) => item.name === account);
                              if (row) void switchAccount(selected, row);
                            }}
                            onAdd={() =>
                              void signIn({
                                ...newAccount(selected.agent as AccountAgent),
                                switching: selected.id,
                              })
                            }
                            onManage={openAccounts}
                          />
                        ) : null}
                        {canUseChat(selected)
                          ? (() => {
                              const chat = isChatSession(selected);
                              const label = chat ? "Switch to Terminal" : "Switch to Unified UI";
                              return (
                                <ActionIconButton
                                  size="icon-sm"
                                  tooltip={label}
                                  aria-label={label}
                                  disabled={selectedStarting}
                                  onClick={() => toggleUiMode(selected)}
                                >
                                  {chat ? <TerminalIcon /> : <MessageSquare />}
                                </ActionIconButton>
                              );
                            })()
                          : null}
                        {isChatSession(selected) ? null : (
                          <>
                            <ActionIconButton
                              size="icon-sm"
                              tooltip="Find in terminal"
                              aria-label="Find in terminal"
                              disabled={selectedStarting}
                              onClick={() =>
                                document
                                  .querySelector<HTMLElement>(
                                    `[data-context-session="${CSS.escape(selected.id)}"] [data-terminal-search]`,
                                  )
                                  ?.click()
                              }
                            >
                              <Search />
                            </ActionIconButton>
                            <ActionIconButton
                              size="icon-sm"
                              tooltip="Scroll to bottom"
                              aria-label="Scroll to bottom"
                              disabled={selectedStarting}
                              onClick={() =>
                                document
                                  .querySelector<HTMLElement>(
                                    `[data-context-session="${CSS.escape(selected.id)}"] [data-terminal-scroll-bottom]`,
                                  )
                                  ?.click()
                              }
                            >
                              <ArrowDownToLine />
                            </ActionIconButton>
                          </>
                        )}
                        <SessionActionButtons
                          name={selected.name}
                          starting={selectedStarting}
                          onRestart={() => void restartSession(selected)}
                          onArchive={selected.mode ? undefined : () => archiveSession(selected)}
                          onClose={() => closeSession(selected)}
                        />
                      </fieldset>
                    ) : null}
                    {selected.running ? null : startingIds.has(selected.id) ? (
                      <Empty className="h-full">
                        <EmptyHeader>
                          <SessionMark session={selected} />
                          <EmptyTitle className="flex items-center gap-2">
                            <Spinner className="size-4 text-muted-foreground" aria-hidden="true" />
                            Starting {sessionLabel(selected)}…
                          </EmptyTitle>
                          <EmptyDescription>{shortPath(selected.cwd)}</EmptyDescription>
                        </EmptyHeader>
                      </Empty>
                    ) : (
                      <Empty className="h-full">
                        <EmptyHeader>
                          <SessionMark session={selected} />
                          <EmptyTitle>This session is not running</EmptyTitle>
                          <EmptyDescription>Resuming reopens it in the folder it was started in.</EmptyDescription>
                        </EmptyHeader>
                        <EmptyContent>
                          <Button variant="outline" onClick={() => void launch(selected, true)}>
                            <Play />
                            Resume session
                          </Button>
                        </EmptyContent>
                      </Empty>
                    )}
                  </div>
                ) : (
                  <Welcome onChoose={openNewSession} onAccounts={openAccounts} />
                )}
                {error ? (
                  <div className="flex shrink-0 items-start gap-2 border-t bg-destructive/10 px-3 py-2 text-xs text-destructive">
                    <span role="alert" className="min-w-0 flex-1 wrap-anywhere">
                      {error}
                    </span>
                    <Button
                      variant="ghost"
                      size="icon-xs"
                      className="text-destructive hover:bg-destructive/10"
                      onClick={() => setError("")}
                      aria-label="Dismiss message"
                    >
                      <X />
                    </Button>
                  </div>
                ) : null}
              </section>
            </ResizablePanel>
            {selected?.rootId ? (
              <>
                <ResizableHandle withHandle aria-label="Resize inspector" />
                <ResizablePanel
                  panelRef={inspectorPanel}
                  defaultSize={SIDES.inspector.size}
                  minSize={RAIL}
                  maxSize={SIDES.inspector.max}
                  onResize={(size) => rail("inspector", size)}
                >
                  <aside
                    data-zoom-panel="inspector"
                    aria-label="Inspector"
                    className="@container/inspector h-full w-full"
                  >
                    <PanelZoomControls zoom={zoomInspector} />
                    <PanelBoundary key={`${selected.id}:${sessionVisit}`}>
                      <Inspector
                        session={selected}
                        agent={shellAgents.get(selected.id)}
                        remote={remote}
                        fontSize={inspectorFontSize}
                        fileBrowserVersion={fileBrowserVersion}
                        openRequest={fileRequest}
                        onOpened={clearFileRequest}
                        collapsed={shut.inspector}
                        onExpand={expandInspector}
                        onCollapse={collapseInspector}
                        onSignIn={inspectorSignIn}
                      />
                    </PanelBoundary>
                  </aside>
                </ResizablePanel>
              </>
            ) : null}
          </ResizablePanelGroup>
          <Dialog open={updateOpen} onOpenChange={changeUpdateOpen}>
            <DialogContent
              ref={updateDialog}
              initialFocus={updateDialog}
              className="sm:max-w-2xl"
              showCloseButton={updateStatus !== "checking" && updateStatus !== "installing"}
            >
              <DialogHeader>
                <div className="flex items-center gap-2">
                  <DialogTitle>Lite updates</DialogTitle>
                  <VersionBadge
                    version={version}
                    commit={commit}
                    built={built}
                    release={release}
                    onCheck={() => void checkForUpdates()}
                  />
                </div>
                <DialogDescription aria-live="polite">
                  {updateStatus === "checking"
                    ? commit
                      ? "Comparing this build with the tree it was built from…"
                      : "Checking GitHub for the latest release…"
                    : null}
                  {updateStatus === "available" ? (
                    <>
                      Lite <Badge variant="success">{availableVersion}</Badge> is ready. Updating stops running
                      sessions; their tabs resume after restart.
                    </>
                  ) : null}
                  {updateStatus === "rebuild"
                    ? `This build is ${commit} and main is now ${availableVersion}. Rebuilding fast-forwards from origin/main in a shell tab, then replaces this build.`
                    : null}
                  {updateStatus === "current" ? (
                    <span className="flex items-center gap-1.5">
                      <Check className="size-4 shrink-0 text-success" />
                      {commit
                        ? "This build matches the tree it was built from."
                        : "You have the latest version of Lite."}
                    </span>
                  ) : null}
                  {updateStatus === "installing" ? "Downloading and installing the update…" : null}
                  {updateStatus === "error" ? `Update failed: ${updateError}` : null}
                </DialogDescription>
              </DialogHeader>
              <DialogBody>
                {/* A bar only once the download has a percent to put in it: an update whose size the
                  server never gave has none to give, and an empty bar would say less than the spinner
                  it replaced. */}
                {updateStatus === "installing" && updateProgress !== null ? (
                  <Progress value={updateProgress}>
                    <ProgressLabel className="flex items-center gap-1.5">
                      <Spinner aria-hidden="true" />
                      Downloading update
                    </ProgressLabel>
                    <ProgressValue />
                  </Progress>
                ) : updateStatus === "checking" ? (
                  <RefreshCw
                    className="mx-auto size-5 animate-spin text-muted-foreground"
                    aria-label="Checking for updates"
                  />
                ) : updateStatus === "installing" ? (
                  <Spinner className="mx-auto size-5 text-muted-foreground" />
                ) : (
                  // What this copy of Lite actually is, which is the first thing worth knowing when it and
                  // the tree disagree. A release has no tree to name and leaves those rows out.
                  <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1.5 text-sm">
                    <dt className="text-muted-foreground">Version</dt>
                    <dd className="truncate font-mono">{version || "—"}</dd>
                    {commit ? (
                      <>
                        <dt className="text-muted-foreground">Build</dt>
                        <dd className="truncate font-mono">{commit}</dd>
                      </>
                    ) : null}
                    {built ? (
                      <>
                        <dt className="text-muted-foreground">{commit ? "Built" : "Released"}</dt>
                        <dd className="truncate">{built}</dd>
                      </>
                    ) : null}
                    {repo ? (
                      <>
                        <dt className="text-muted-foreground">Source</dt>
                        <dd className="truncate font-mono" title={repo}>
                          {repo}
                        </dd>
                      </>
                    ) : null}
                  </dl>
                )}
                {releaseNotes && updateStatus !== "checking" && updateStatus !== "installing" ? (
                  <Suspense fallback={<Spinner className="mx-auto mt-4 size-5 text-muted-foreground" />}>
                    <ReleaseNotes
                      source={friendlyReleaseNotes(releaseNotes)}
                      className="mt-4 border-t pt-3 text-sm [&>h2:first-child]:mt-0"
                    />
                  </Suspense>
                ) : null}
              </DialogBody>

              {updateStatus === "available" ? (
                <DialogFooter>
                  <Button variant="outline" onClick={() => changeUpdateOpen(false)}>
                    Not now
                  </Button>
                  <Button onClick={() => void installUpdate()}>Install and restart</Button>
                </DialogFooter>
              ) : null}
              {updateStatus === "rebuild" ? (
                <DialogFooter>
                  <Button variant="outline" onClick={() => changeUpdateOpen(false)}>
                    Not now
                  </Button>
                  <Button disabled={buildRunning} onClick={() => void rebuild()}>
                    <Play />
                    Rebuild
                  </Button>
                </DialogFooter>
              ) : null}
              {updateStatus === "current" ? (
                <DialogFooter>
                  <Button onClick={() => changeUpdateOpen(false)}>Done</Button>
                </DialogFooter>
              ) : null}
              {updateStatus === "error" ? (
                <DialogFooter>
                  <Button onClick={() => void checkForUpdates()}>Try again</Button>
                </DialogFooter>
              ) : null}
            </DialogContent>
          </Dialog>
          <Dialog open={closeWarningCount > 0} onOpenChange={(open) => !open && !closingApp && setCloseWarningCount(0)}>
            <DialogContent showCloseButton={!closingApp}>
              <DialogHeader>
                <DialogTitle>Close Lite?</DialogTitle>
                <DialogDescription>
                  {closeWarningCount} running {closeWarningCount === 1 ? "session will" : "sessions will"} stop. You can
                  resume {closeWarningCount === 1 ? "it" : "them"} next time.
                </DialogDescription>
              </DialogHeader>
              <DialogFooter>
                <Button variant="outline" disabled={closingApp} onClick={() => setCloseWarningCount(0)}>
                  Keep Lite open
                </Button>
                <Button
                  variant="destructive"
                  disabled={closingApp}
                  onClick={async () => {
                    setClosingApp(true);
                    try {
                      await Promise.all([...pendingCleanups.current].map((cleanup) => cleanup()));
                      await getCurrentWindow().destroy();
                    } catch (reason) {
                      setClosingApp(false);
                      setError(String(reason));
                    }
                  }}
                >
                  {closingApp ? <Spinner /> : null}
                  {closingApp ? "Closing…" : "Close Lite"}
                </Button>
              </DialogFooter>
            </DialogContent>
          </Dialog>
          <Dialog
            open={closingAll}
            onOpenChange={(open) => {
              if (!open && closingAllRunning) return;
              setClosingAll(open);
            }}
          >
            <DialogContent>
              <DialogHeader>
                <DialogTitle>Close all sessions?</DialogTitle>
                <DialogDescription>
                  This stops every running session and removes all tabs. Providers keep their own conversation history.
                  {active.length < sessions.length ? " Archived sessions are kept." : null}
                  {active.some((session) => session.worktree)
                    ? " Lite-created worktree folders and branches are kept."
                    : null}
                </DialogDescription>
              </DialogHeader>
              <DialogFooter>
                <Button variant="outline" disabled={closingAllRunning} onClick={() => setClosingAll(false)}>
                  Keep
                </Button>
                <Button
                  variant="destructive"
                  disabled={closingAllRunning}
                  onClick={() => {
                    if (!canCloseEditors()) return;
                    attentionRef.current = [];
                    setAttention([]);
                    for (const session of active) {
                      if (session.worktree) keptWorktrees.current.add(session.id);
                    }
                    // A session whose cleanup failed but is restorable keeps its tab: the record
                    // and grant survive for a retry, and they need a row to be retried from.
                    const failed = new Set<string>();
                    closingAllRef.current = true;
                    setClosingAllRunning(true);
                    // Registered like every other cleanup: closing the app mid-run waits for this
                    // instead of abandoning stops and cleanups half-done.
                    const close = async () => {
                      await Promise.allSettled([...recoveries.current.values()]);
                      await Promise.all(
                        active.map(async (session) => {
                          // A session that cannot be stopped is left alone, still live and still
                          // hearing its PTY; every promise settles, so the dialog always comes back.
                          const stopped = await invoke("stop_session", { sessionId: session.id }).then(
                            () => true,
                            () => false,
                          );
                          if (!stopped) {
                            failed.add(session.id);
                            return;
                          }
                          runs.current.delete(session.id);
                          const { error, restorable } = await cleanupSession(session);
                          if (error && restorable) {
                            failed.add(session.id);
                            // The PTY is already stopped; the retained tab must not look live.
                            setSessions((current) =>
                              current.map((item) => (item.id === session.id ? { ...item, running: false } : item)),
                            );
                            return;
                          }
                          setSessions((current) => current.filter((item) => item.id !== session.id));
                        }),
                      );
                      setSelectedId(active.find((session) => failed.has(session.id))?.id ?? "");
                      closingAllRef.current = false;
                      setClosingAllRunning(false);
                      setClosingAll(false);
                    };
                    pendingCleanups.current.add(close);
                    void close().finally(() => pendingCleanups.current.delete(close));
                  }}
                >
                  {closingAllRunning ? <Spinner /> : null}
                  {closingAllRunning ? "Closing…" : "Close all sessions"}
                </Button>
              </DialogFooter>
            </DialogContent>
          </Dialog>
          <Dialog
            open={Boolean(closingWorktree)}
            onOpenChange={(open) => {
              if (open) return;
              if (closingWorktree) closingIds.current.delete(closingWorktree.session.id);
              setClosingWorktree(undefined);
            }}
          >
            <DialogContent>
              <DialogHeader>
                <DialogTitle>Close “{closingWorktree?.session.name}”?</DialogTitle>
                <DialogDescription>
                  {closingWorktree?.gone ? (
                    <>
                      The worktree folder{" "}
                      <span className="break-all font-mono">{shortPath(closingWorktree.folder)}</span> is already gone.
                      Closing the session can also delete its branch{" "}
                      <span className="break-all font-mono">{closingWorktree.branch}</span> and Lite's record of it.
                    </>
                  ) : closingWorktree?.damaged ? (
                    <>
                      The git data of worktree folder{" "}
                      <span className="break-all font-mono">{shortPath(closingWorktree.folder)}</span> could not be read
                      — it may be damaged. It can be kept as it is, or deletion tried without force: git itself will
                      refuse if the folder has changes.
                    </>
                  ) : (
                    <>
                      This session works in its own git worktree. Closing it can also delete the folder{" "}
                      <span className="break-all font-mono">
                        {closingWorktree ? shortPath(closingWorktree.folder) : ""}
                      </span>
                      {closingWorktree?.branch ? (
                        <>
                          {" "}
                          and its branch <span className="break-all font-mono">{closingWorktree.branch}</span>
                        </>
                      ) : (
                        <>. Its branch will be kept because Lite cannot verify ownership</>
                      )}
                      .
                    </>
                  )}
                </DialogDescription>
              </DialogHeader>
              {closingWorktree?.changes ? (
                <DialogBody>
                  <p className="text-xs text-destructive">
                    The worktree has {closingWorktree.changes}
                    {closingWorktree.changesTruncated ? "+" : ""} uncommitted{" "}
                    {!closingWorktree.changesTruncated && closingWorktree.changes === 1 ? "change" : "changes"} that
                    will be lost.
                  </p>
                </DialogBody>
              ) : closingWorktree?.force && !closingWorktree?.gone && !closingWorktree?.damaged ? (
                <DialogBody>
                  <p className="text-xs text-muted-foreground">
                    The worktree holds ignored files or submodules, so removing it needs force.
                  </p>
                </DialogBody>
              ) : null}
              <DialogFooter>
                <Button variant="outline" onClick={() => confirmCloseWorktree(false)}>
                  {closingWorktree?.gone ? "Keep branch" : "Keep worktree"}
                </Button>
                <Button variant="destructive" onClick={() => confirmCloseWorktree(true)}>
                  {closingWorktree?.gone
                    ? "Delete branch"
                    : closingWorktree?.force
                      ? "Force delete worktree"
                      : "Delete worktree"}
                </Button>
              </DialogFooter>
            </DialogContent>
          </Dialog>
          <NewSessionDialog
            open={!!draft}
            signingIn={!!draft?.login}
            signedIn={draft?.auth}
            choice={draft?.choice}
            initialPath={draft?.path}
            remoteSsh={remoteSsh}
            sessions={sessions}
            recentFolders={recentFolders}
            onRemoveRecent={(path) => setRecentFolders((folders) => folders.filter((folder) => folder !== path))}
            onOpenChange={(open) => {
              if (!open) setDraft(undefined);
            }}
            onCreate={(session, pick) => createSession(session, undefined, pick)}
            onSignIn={signIn}
            onAccounts={openAccounts}
          />
          <SessionSwitcher
            open={sessionSwitcherOpen}
            sessions={switcherSessions}
            selectedId={selectedId}
            attention={attention}
            working={working}
            startingIds={startingIds}
            shellAgents={shellAgents}
            commands={[
              { id: "new-session", label: "New session", shortcut: "newSession", run: openNewSession },
              {
                id: "next-attention",
                label: "Open the next session waiting on you",
                shortcut: "nextAttention",
                run: () => {
                  const target = [...attention]
                    .reverse()
                    .map((id) => sessions.find((session) => session.id === id))
                    .find((session) => session !== undefined);
                  if (target) openRef.current(target);
                },
              },
              ...(selected
                ? [
                    {
                      id: "restart-session",
                      label: `Restart ${selected.name}`,
                      run: () => void restartSession(selected),
                    },
                    {
                      id: "close-session",
                      label: `Close ${selected.name}`,
                      shortcut: "closeSession" as const,
                      run: () => closeSession(selected),
                    },
                  ]
                : []),
              { id: "restart-all", label: "Restart all sessions", run: restartAllSessions },
              { id: "close-all", label: "Close all sessions", run: () => setClosingAll(true) },
              {
                id: "toggle-theme",
                label: theme === "dark" ? "Switch to light theme" : "Switch to dark theme",
                run: () => setTheme(theme === "dark" ? "light" : "dark"),
              },
              { id: "activity", label: "Open activity", run: () => setActivityOpen(true) },
              { id: "settings", label: "Open settings", shortcut: "settings", run: () => setSettingsOpen(true) },
              { id: "check-updates", label: "Check for updates", run: () => void checkForUpdates() },
            ]}
            onOpenChange={setSessionSwitcherOpen}
            onSelect={(session) => openRef.current(session)}
          />
          <ActivityDialog
            open={activityOpen}
            onOpenChange={setActivityOpen}
            sessions={active}
            selectedId={selectedId}
            onSelectSession={(session) => {
              setActivityOpen(false);
              openRef.current(session);
            }}
          />
          <SettingsDialog
            open={settingsOpen === true}
            tab={settingsTab}
            onOpenChange={(open) => {
              setSettingsOpen(open);
              if (!open) setSettingsTab(undefined);
            }}
            onSignIn={signIn}
            notifications={notifications}
            onNotificationsChange={changeNotifications}
            keepAwake={keepAwake}
            onKeepAwakeChange={changeKeepAwake}
            remoteSsh={remoteSsh}
            onRemoteSshChange={changeRemoteSsh}
            defaultChatUi={defaultChatUi}
            onDefaultChatUiChange={changeDefaultChatUi}
            theme={theme}
            onThemeChange={setTheme}
            terminalFont={terminalFont}
            onTerminalFontChange={changeTerminalFont}
            onResetAppearance={() => {
              setTheme(systemTheme());
              changeTerminalFont("");
              zoomTerminal(0);
              zoomSidebar(0);
              zoomInspector(0);
            }}
            versionBadge={
              <VersionBadge
                version={version}
                commit={commit}
                built={built}
                release={release}
                onCheck={() => {
                  setSettingsOpen(false);
                  void checkForUpdates();
                }}
              />
            }
            commit={commit}
            built={built}
            repo={repo}
            onCheckForUpdates={() => void checkForUpdates()}
            onFileBrowserChange={() => setFileBrowserVersion((version) => version + 1)}
          />
          <Toaster />
        </div>
      </AppContextMenu>
    </TooltipProvider>
  );
}

export default App;
