// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

// A harness runs the session; a model provider bills it. Codex can run against multiple providers.
export type Agent = "claude" | "codex" | "gemini" | "kimi" | "qwen" | "shell";
export type ModelProvider = "openai" | "deepseek" | "zai" | "mimo" | "openrouter";

export interface Session {
  id: string;
  // Creation time keeps view sorting stable independently of manual session order. Older persisted
  // sessions receive this once when they are loaded.
  createdAt?: number;
  agent: Agent;
  provider?: ModelProvider;
  // The named Claude Code, OpenAI, or Antigravity CLI account the session signs in with, which keeps its own
  // config folder; absent for the default account.
  account?: string;
  // The identity shown when this session started. Only account selects the CLI folder.
  accountLabel?: string;
  // On a sign-in started from a session's account menu: the session that moves to the account once it completes.
  switching?: string;
  // Provider model chosen when the session was created; absent for providers that own model choice.
  model?: string;
  reasoningEffort?: string;
  permissionMode?: string;
  // CLI flags typed when the session was created, passed again on every launch so a resume keeps them.
  flags?: string;
  // Optional structured chat UI view instead of the default PTY terminal.
  uiMode?: "terminal" | "chat";
  // Sign-in and rebuild commands are temporary sessions; neither is stored or resumed.
  mode?: "login" | "rebuild";
  name: string;
  // A name the user typed is theirs, so nothing the session says about itself overwrites it again.
  renamed?: boolean;
  cwd: string;
  // Present when the root lives on an SSH host while Lite's interface stays local.
  host?: string;
  rootId: string;
  running: boolean;
  providerSessionId?: string;
  // Lite created this session its own git worktree, so closing the session offers to remove it.
  // A worktree the user made by hand never carries this flag and is never offered for deletion.
  worktree?: boolean;
  // The repository the session's folder sits in, recorded at creation: worktrees live outside the
  // main checkout, so this — not the path — is how sessions sharing a repository recognize each other.
  repo?: string;
  // When the user put the session away: its process stops and its row moves to the Archived section,
  // but everything closing would delete is kept, so opening it again resumes the conversation.
  archivedAt?: number;
}

// Whose sign-in to run: a harness, and for Claude Code, OpenAI, or Antigravity CLI the named account, if any.
export type SignInTarget = Pick<Session, "agent" | "account" | "switching">;

const agentLabels: Record<Agent, string> = {
  claude: "Claude Code",
  codex: "Codex",
  gemini: "Antigravity CLI",
  kimi: "Kimi Code",
  qwen: "Qwen Code",
  shell: "Shell",
};

const providerLabels: Record<ModelProvider, string> = {
  openai: "OpenAI",
  deepseek: "DeepSeek",
  zai: "Z.ai",
  mimo: "Xiaomi MiMo",
  openrouter: "OpenRouter",
};

export function agentLabel(agent: Agent): string {
  return agentLabels[agent];
}

export function providerLabel(provider: ModelProvider): string {
  return providerLabels[provider];
}

export function sessionLabel({
  agent,
  provider,
  account,
  accountLabel,
}: Pick<Session, "agent" | "provider" | "account" | "accountLabel">): string {
  if (agent === "codex" && provider && provider !== "openai") return `Codex · ${providerLabels[provider]}`;
  const label = accountLabel || account;
  return label ? `${agentLabels[agent]} · ${label}` : agentLabels[agent];
}

export function canUseChat({ agent, mode, host, flags }: Pick<Session, "agent" | "mode" | "host" | "flags">): boolean {
  // The others accept typed flags before the subcommand that serves a chat, and ignore them there
  return agent !== "shell" && !mode && !host && (!flags || agent === "claude" || agent === "qwen");
}

export function isChatSession(session: Pick<Session, "agent" | "mode" | "host" | "flags" | "uiMode">): boolean {
  return canUseChat(session) && session.uiMode === "chat";
}

// The last real segment of a path, on either separator; empty when the path has none.
export function folderName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? "";
}

// A path as a terminal would show it, with the home folder as ~ on every platform.
export function tilde(path: string): string {
  return path.replace(/^(\/Users\/[^/]+|\/home\/[^/]+|[A-Za-z]:\\Users\\[^\\]+)(?=[\\/]|$)/, "~");
}

export function linkedFilePath(currentPath: string, href: string) {
  try {
    const current = currentPath.replace(/\\/g, "/");
    const encoded = current.split("/").map(encodeURIComponent).join("/");
    const target = new URL(href, `file://${current.startsWith("/") ? "" : "/"}${encoded}`);
    if (target.protocol === "file:") return decodeURIComponent(target.pathname).replace(/^\/([A-Za-z]:\/)/, "$1");
  } catch {
    // A malformed link is shown as authored but cannot name a local file.
  }
}

// A session is named for its folder until someone or something names it better; a root path that
// names no folder falls back to "Session". Creation and every is-it-still-the-default comparison
// share this one spelling.
export function defaultSessionName(cwd: string): string {
  return folderName(cwd) || "Session";
}

// A remote names a repository; the scheme and host that reach it are the tooltip's job.
export function repoName(url: string): string {
  return url.replace(/^https:\/\/[^/]+\//, "");
}

export interface FileEntry {
  name: string;
  path: string;
  isDirectory: boolean;
  isSymlink: boolean;
  // The line a path clicked in the terminal opens at.
  line?: number;
}

export interface DirectoryCursor {
  name: string;
  path: string;
  isDirectory: boolean;
}

export interface DirectoryListing {
  entries: FileEntry[];
  nextCursor: DirectoryCursor | null;
}

export interface GitStatus {
  branch: string;
  worktree: string;
  changes: { status: string; path: string }[];
  lineDiffs: Record<string, { additions: number; deletions: number }>;
  changesTruncated: boolean;
  // Null on a detached HEAD; upstream is null until the branch is first pushed.
  sync: { upstream: string | null; ahead: number; behind: number } | null;
  // Null before the first commit.
  lastCommit: { subject: string; committedAt: string } | null;
}
