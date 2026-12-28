// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { invoke } from "@tauri-apps/api/core";

import type {
  ApprovalChoice,
  Attachment,
  ChatEvent,
  ChatMode,
  ChatModel,
  ChatOptions,
  ChatTool,
  chatDriver,
} from "@/chat-protocol";
import {
  connectTerminalOutput,
  MAX_OUTPUT_BYTES,
  notifySession,
  notifyTerminalOutput,
  outputAcknowledgment,
  recordTerminalInput,
  writeSession,
} from "@/output-store";
import { type Agent, type ModelProvider, type Session, sessionLabel } from "@/types";

const MAX_ITEMS = 400;
// All a conversation's text and images, so history gives up its oldest items before it grows past this
const MAX_CHARS = 20_000_000;
const MAX_TEXT = 200_000;
// A provider echoes an image back on one line, so a line can hold every image a message may carry
const MAX_LINE = 16_000_000;

type ChatContent =
  | { kind: "user"; text: string; images: Attachment[] }
  | { kind: "text" | "thinking"; text: string }
  | ({ kind: "tool"; title: string } & ChatTool)
  | { kind: "image"; src: string }
  | (Omit<Extract<ChatEvent, { type: "approval" }>, "type"> & { kind: "approval"; decision?: string })
  | { kind: "error" | "divider"; text: string };
export type ChatItem = ChatContent & { key: number };

interface Chat {
  items: ChatItem[];
  models: ChatModel[];
  modes: ChatMode[];
  current: ChatOptions;
  ready: boolean;
  working: boolean;
}

const EMPTY: Chat = { items: [], models: [], modes: [], current: {}, ready: false, working: false };
const chats = new Map<string, Chat>();
const connections = new Map<
  string,
  { driver: ReturnType<typeof chatDriver>; hooks: ChatHooks; sending?: Promise<void> }
>();
const listeners = new Map<string, Set<() => void>>();
const drawing = new Set<string>();
let nextKey = 0;

export const readChat = (sessionId: string) => chats.get(sessionId) ?? EMPTY;

export function subscribeChat(sessionId: string, listener: () => void) {
  const set = listeners.get(sessionId) ?? new Set();
  set.add(listener);
  listeners.set(sessionId, set);
  return () => set.delete(listener);
}

function itemText(item: ChatItem) {
  if (item.kind === "tool") return [item.title, item.input, item.output].filter(Boolean).join("\n");
  return "text" in item ? item.text : "";
}

function itemSize(item: ChatItem) {
  if (item.kind === "approval") return item.title.length + (item.detail?.length ?? 0);
  if (item.kind === "tool") return item.title.length + (item.input?.length ?? 0) + (item.output?.length ?? 0);
  const images = item.kind === "image" ? [item] : item.kind === "user" ? item.images : [];
  return images.reduce((size, { src }) => size + src.length, "text" in item ? item.text.length : 0);
}

function bounded(items: ChatItem[]) {
  let first = items.length - 1;
  let size = first < 0 ? 0 : itemSize(items[first]);
  while (first > 0 && items.length - first < MAX_ITEMS) {
    size += itemSize(items[first - 1]);
    if (size > MAX_CHARS) break;
    first--;
  }
  return first > 0 ? items.slice(first) : items;
}

function updateChat(sessionId: string, change: Partial<Chat>) {
  const previous = readChat(sessionId);
  const next = { ...previous, ...change };
  // An approval belongs to the turn that asked for it
  const items = next.working
    ? next.items
    : next.items.map((item) =>
        item.kind === "approval" && !item.decision ? { ...item, decision: "Not answered", choices: [] } : item,
      );
  chats.set(sessionId, { ...next, items: bounded(items) });
  const notify = () => {
    for (const listener of listeners.get(sessionId) ?? []) listener();
  };
  // Only repeated output needs throttling. Send, stop, and approval buttons must update immediately.
  if (
    next.ready !== previous.ready ||
    next.working !== previous.working ||
    items[items.length - 1]?.kind === "approval"
  )
    return notify();
  if (drawing.has(sessionId)) return;
  drawing.add(sessionId);
  const draw = () => {
    drawing.delete(sessionId);
    notify();
  };
  setTimeout(() => requestAnimationFrame(draw), 100);
}

function push(sessionId: string, content: ChatContent, change?: Partial<Chat>) {
  updateChat(sessionId, { ...change, items: [...readChat(sessionId).items, { ...content, key: nextKey++ }] });
}

function replaceItem(sessionId: string, item: ChatItem, change: Partial<ChatItem>, chat?: Partial<Chat>) {
  updateChat(sessionId, {
    ...chat,
    items: readChat(sessionId).items.map((other) => (other === item ? ({ ...item, ...change } as ChatItem) : other)),
  });
}

function showTool(sessionId: string, { append, ...tool }: ChatTool) {
  const { items, ready: working } = readChat(sessionId);
  const shown = items.find(
    (item): item is Extract<ChatItem, { kind: "tool" }> => item.kind === "tool" && item.id === tool.id,
  );
  const output = `${(append && shown?.output) || ""}${tool.output ?? ""}`.slice(-MAX_TEXT) || shown?.output;
  if (!shown) return push(sessionId, { kind: "tool", ...tool, title: tool.title ?? "Tool", output }, { working });
  const { title = shown.title, input = shown.input, status } = tool;
  // A command left in the background still reports after its turn
  replaceItem(sessionId, shown, { title, input, output, status });
}

function showDelta(sessionId: string, kind: "text" | "thinking", text: string) {
  // History replayed before the session is ready is not a turn in progress
  const { items, ready: working } = readChat(sessionId);
  const last = items[items.length - 1];
  if (last?.kind === kind) replaceItem(sessionId, last, { text: (last.text + text).slice(-MAX_TEXT) }, { working });
  else if (text) push(sessionId, { kind, text }, { working });
}

export interface ChatHooks {
  onSession: (providerSessionId: string) => void;
  onWorking: () => void;
  onAttention: () => void;
  onIdle: () => void;
}

// Speaks the session's protocol over the bytes and the ordered write queue every session has.
export async function connectChat(session: Session, resume: boolean, hooks: ChatHooks) {
  const { id, agent, account, cwd } = session;
  // A resumed conversation arrives again from its provider
  updateChat(id, { ...EMPTY, items: resume ? [] : readChat(id).items });
  connectTerminalOutput(id, () => readChat(id).items.map(itemText).join("\n").slice(-MAX_OUTPUT_BYTES));
  const emit = (event: ChatEvent) => {
    if (event.type === "ready") {
      const { models, modes, current } = event;
      updateChat(id, { models, modes, current, ready: true });
    } else if (event.type === "session") hooks.onSession(event.id);
    else if (event.type === "user") {
      const { text, images, append } = event;
      const [last] = readChat(id).items.slice(-1);
      if (append && last?.kind === "user")
        replaceItem(id, last, { text: last.text + text, images: [...last.images, ...images] });
      else push(id, { kind: "user", text, images });
    } else if (event.type === "image") push(id, { ...event, kind: "image" });
    else if (event.type === "delta") showDelta(id, event.kind, event.text);
    else if (event.type === "tool") showTool(id, event);
    else if (event.type === "approval") {
      if (event.fileChangeId) {
        const tool = readChat(id).items.find((item) => item.kind === "tool" && item.id === event.fileChangeId);
        if (tool?.kind === "tool" && tool.input) event.detail = [event.detail, tool.input].filter(Boolean).join("\n\n");
        else event.choices = event.choices.filter(({ allow }) => !allow);
      }
      push(id, { ...event, kind: "approval" }, { working: true });
      hooks.onWorking();
      hooks.onAttention();
    } else if (event.type === "usage") {
      void invoke("record_usage", { sessionId: id, agent, account, status: event.status }).catch(() => {});
    } else {
      if (event.error) push(id, { kind: "error", text: event.error });
      updateChat(id, { working: false });
      hooks.onIdle();
      hooks.onAttention();
      notifyTerminalOutput(id);
      notifySession(id);
    }
    if (readChat(id).working && (event.type === "delta" || event.type === "tool")) hooks.onWorking();
  };
  const { chatDriver } = await import("@/chat-protocol");
  const driver = chatDriver(agent, {
    cwd,
    historyLimit: MAX_CHARS,
    emit,
    write: (message) => writeSession(id, `${JSON.stringify(message)}\n`),
  });
  connections.set(id, { driver, hooks });
  const decoder = new TextDecoder();
  let line = "";
  const acknowledge = outputAcknowledgment(id);
  return {
    receive(data: Uint8Array) {
      const [rest, ...more] = decoder.decode(data, { stream: true }).split("\n");
      const lines = [line + rest, ...more];
      line = lines.pop() ?? "";
      // One message Lite misreads must not take the rest of this output, or its acknowledgment, with it
      for (const text of lines)
        try {
          if (text.startsWith("{")) driver.receive(JSON.parse(text), text.length);
        } catch (error) {
          push(id, { kind: "error", text: String(error) });
        }
      if (line.length > MAX_LINE) {
        line = "";
        emit({ type: "turnDone", error: "The agent sent more than Lite can show at once" });
      }
      acknowledge(data);
    },
    async start(resumeId?: string, prompt?: string) {
      try {
        await driver.start(resumeId);
        if (prompt) await sendChatMessage(session, prompt, [], session);
      } catch (error) {
        emit({ type: "turnDone", error: String(error) });
      }
    },
  };
}

export async function sendChatMessage(
  { id: sessionId }: Session,
  text: string,
  images: Attachment[],
  { model, reasoningEffort, permissionMode }: ChatOptions,
) {
  const connection = connections.get(sessionId);
  if (!connection) throw new Error("Session is not running");
  push(sessionId, { kind: "user", text, images }, { working: true });
  const [sent] = readChat(sessionId).items.slice(-1);
  if (text) recordTerminalInput(sessionId, text);
  try {
    connection.hooks.onWorking();
    connection.sending = connection.driver.send(text, images, { model, reasoningEffort, permissionMode });
    await connection.sending;
  } catch (error) {
    // The composer takes an unsent message back
    updateChat(sessionId, { items: readChat(sessionId).items.filter((item) => item !== sent), working: false });
    push(sessionId, { kind: "error", text: String(error) });
    connection.hooks.onIdle();
    throw error;
  }
}

export async function cancelChat(sessionId: string) {
  const connection = connections.get(sessionId);
  // There is no turn to stop until the message is out
  await connection?.sending?.catch(() => {});
  await connection?.driver.cancel();
}

export function decideApproval(sessionId: string, item: ChatItem, { label, pick }: ApprovalChoice) {
  pick();
  replaceItem(sessionId, item, { decision: label, choices: [] });
}

export function endChat({ id, agent, provider }: Session, error: string | null): void {
  connections.delete(id);
  updateChat(id, { ready: false, working: false });
  push(id, { kind: "error", text: [`${sessionLabel({ agent, provider })} stopped`, error].filter(Boolean).join("\n") });
}

export function clearChat(sessionId: string): void {
  chats.delete(sessionId);
  connections.delete(sessionId);
  listeners.delete(sessionId);
}

export function switchChat(session: Session, agent: Agent, provider?: ModelProvider): Session {
  push(session.id, { kind: "divider", text: `Switched to ${sessionLabel({ agent, provider })}` });
  return {
    ...session,
    agent,
    provider,
    account: undefined,
    accountLabel: undefined,
    model: undefined,
    reasoningEffort: undefined,
    permissionMode: undefined,
    flags: undefined,
    // Claude is told the id of a new conversation, and this tab's own may name one it had before
    providerSessionId: agent === "claude" ? crypto.randomUUID() : undefined,
  };
}
