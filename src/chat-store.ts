// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { Channel, invoke } from "@tauri-apps/api/core";
import { type Agent, type ModelProvider, type Session, sessionLabel } from "@/types";

const MAX_ITEMS = 400;
const MAX_TOOL_OUTPUT = 200_000;

interface ChatModel {
  id: string;
  label: string;
  efforts: string[];
  defaultEffort: string | null;
}

interface ChatMode {
  id: string;
  label: string;
}

type ToolStatus = "running" | "done" | "error";

type ChatEvent =
  | {
      type: "ready";
      providerSessionId: string | null;
      models: ChatModel[];
      currentModel: string | null;
      modes: ChatMode[];
      currentMode: string | null;
    }
  | { type: "delta"; kind: "text" | "thinking"; text: string }
  | {
      type: "tool";
      id: string;
      title: string;
      input: string | null;
      output: string | null;
      append: boolean;
      status: ToolStatus;
    }
  | { type: "image"; src: string; alt: string | null }
  | { type: "approval"; requestId: string; title: string; detail: string | null }
  | { type: "turnDone"; error: string | null }
  | { type: "exit" };

// Keep only the display data URL in history and slice base64 on send to avoid holding two 10 MB copies
export interface Attachment {
  name: string;
  mimeType: string;
  src: string;
}

type ChatContent =
  | { kind: "user"; text: string; images: Attachment[] }
  | { kind: "text" | "thinking"; text: string }
  | { kind: "tool"; id: string; title: string; input: string | null; output: string | null; status: ToolStatus }
  | { kind: "image"; src: string; alt: string | null }
  | { kind: "approval"; requestId: string; title: string; detail: string | null; decision?: "allow" | "deny" }
  | { kind: "error" | "divider"; text: string };
export type ChatItem = ChatContent & { key: number };

interface Chat {
  items: ChatItem[];
  models: ChatModel[];
  currentModel: string | null;
  modes: ChatMode[];
  currentMode: string | null;
  ready: boolean;
  working: boolean;
}

const EMPTY: Chat = {
  items: [],
  models: [],
  currentModel: null,
  modes: [],
  currentMode: null,
  ready: false,
  working: false,
};
const chats = new Map<string, Chat>();
const listeners = new Map<string, Set<() => void>>();
const pendingNotify = new Set<string>();
let flushScheduled = false;
let nextKey = 0;

export const readChat = (sessionId: string) => chats.get(sessionId) ?? EMPTY;
const pushed = (items: ChatItem[], content: ChatContent): ChatItem[] =>
  [...items, { ...content, key: nextKey++ }].slice(-MAX_ITEMS);

function notifyNow(sessionId: string) {
  pendingNotify.delete(sessionId);
  for (const listener of listeners.get(sessionId) ?? []) listener();
}

function scheduleNotify(sessionId: string) {
  pendingNotify.add(sessionId);
  if (flushScheduled) return;
  flushScheduled = true;
  queueMicrotask(() => {
    flushScheduled = false;
    for (const id of [...pendingNotify]) notifyNow(id);
  });
}

function updateChat(sessionId: string, change: (chat: Chat) => Partial<Chat>, coalesce = false) {
  const chat = readChat(sessionId);
  chats.set(sessionId, { ...chat, ...change(chat) });
  if (coalesce) scheduleNotify(sessionId);
  else notifyNow(sessionId);
}

export function subscribeChat(sessionId: string, listener: () => void) {
  const set = listeners.get(sessionId) ?? new Set();
  set.add(listener);
  listeners.set(sessionId, set);
  return () => {
    set.delete(listener);
    if (!set.size) listeners.delete(sessionId);
  };
}

function handleChatEvent(sessionId: string, event: ChatEvent): void {
  const coalesce = event.type === "delta" || event.type === "tool";
  updateChat(
    sessionId,
    ({ items, models, currentModel, modes, currentMode, working }) => {
      switch (event.type) {
        case "ready":
          return {
            models: event.models.length ? event.models : models,
            currentModel: event.currentModel || currentModel,
            modes: event.modes.length ? event.modes : modes,
            currentMode: event.currentMode || currentMode,
            ready: true,
          };
        case "delta": {
          const last = items[items.length - 1];
          // Only a running turn continues its last block, so a new turn never extends the previous answer
          if (working && last?.kind === event.kind) {
            const next = items.slice();
            next[next.length - 1] = { ...last, text: last.text + event.text };
            return { working: true, items: next };
          }
          return { working: true, items: pushed(items, { kind: event.kind, text: event.text }) };
        }
        case "tool": {
          let index = -1;
          for (let i = items.length - 1; i >= 0; i--) {
            if (items[i].kind === "divider") break;
            if (items[i].kind === "tool" && (items[i] as Extract<ChatItem, { kind: "tool" }>).id === event.id) {
              index = i;
              break;
            }
          }
          if (index < 0)
            return {
              working: true,
              items: pushed(items, {
                kind: "tool",
                id: event.id,
                title: event.title,
                input: event.input,
                output: event.output?.slice(-MAX_TOOL_OUTPUT) ?? null,
                status: event.status,
              }),
            };
          const existing = items[index] as Extract<ChatItem, { kind: "tool" }>;
          const next = items.slice();
          next[index] = {
            ...existing,
            title: event.title || existing.title,
            input: event.input || existing.input,
            output:
              event.output === null
                ? existing.output
                : ((event.append && existing.output) || "").concat(event.output).slice(-MAX_TOOL_OUTPUT),
            status: event.status,
          };
          return { working: true, items: next };
        }
        case "image":
          return { items: pushed(items, { kind: "image", src: event.src, alt: event.alt }) };
        case "approval":
          return {
            working: true,
            items: pushed(items, {
              kind: "approval",
              requestId: event.requestId,
              title: event.title,
              detail: event.detail,
            }),
          };
        case "turnDone":
          return {
            working: false,
            items: event.error === null ? items : pushed(items, { kind: "error", text: event.error }),
          };
        case "exit":
          return { working: false };
      }
    },
    coalesce,
  );
}

export interface ChatOptions {
  model?: string;
  reasoningEffort?: string;
  permissionMode?: string;
}

export function sendChatMessage(
  sessionId: string,
  text: string,
  images: Attachment[],
  options: ChatOptions,
): Promise<void> {
  let optimisticKey: number | undefined;
  updateChat(sessionId, (chat) => {
    const next = pushed(chat.items, { kind: "user", text, images });
    optimisticKey = next[next.length - 1]?.key;
    return { working: true, items: next };
  });
  return invoke<void>("chat_send", {
    sessionId,
    text,
    images: images.map(({ name, mimeType, src }) => ({
      name,
      mimeType,
      dataBase64: src.slice(src.indexOf(",") + 1),
    })),
    model: options.model || null,
    reasoningEffort: options.reasoningEffort || null,
    permissionMode: options.permissionMode || null,
  }).catch((reason) => {
    updateChat(sessionId, (chat) => ({
      working: false,
      items: pushed(
        chat.items.filter((item) => item.key !== optimisticKey),
        { kind: "error", text: String(reason) },
      ),
    }));
    throw reason;
  });
}

export function resetChat(sessionId: string): void {
  if (chats.has(sessionId)) updateChat(sessionId, () => ({ working: false, ready: false }));
}

export function clearChat(sessionId: string): void {
  updateChat(sessionId, () => EMPTY);
  chats.delete(sessionId);
}

// A divider marks a provider switch, so the previous provider's models and modes go with it
export function switchChatSession(stopped: Session, agent: Agent, provider?: ModelProvider): Session {
  const label = `Switched to ${sessionLabel({ agent, provider })}`;
  updateChat(stopped.id, ({ items }) => ({ ...EMPTY, items: pushed(items, { kind: "divider", text: label }) }));
  return {
    ...stopped,
    agent,
    provider,
    account: undefined,
    accountLabel: undefined,
    model: undefined,
    reasoningEffort: undefined,
    permissionMode: undefined,
    flags: undefined,
    providerSessionId: undefined,
    uiMode: "chat",
  };
}

export function decideApproval(sessionId: string, key: number, decision?: "allow" | "deny") {
  updateChat(sessionId, ({ items }) => ({
    items: items.map((item) => (item.kind === "approval" && item.key === key ? { ...item, decision } : item)),
  }));
}

export async function launchChatSession(
  session: Session,
  resume: boolean,
  prompt: string | undefined,
  hooks: {
    isCurrent: () => boolean;
    onProviderSessionId: (id: string) => void;
    onWorking: () => void;
    onAttention: () => void;
    onIdle: () => void;
    onExit: () => void;
  },
): Promise<string | null> {
  const events = new Channel<ChatEvent>();
  let ready = false;
  let failed = false;
  let busy = false;
  let sendPendingPrompt: (() => void) | undefined;
  events.onmessage = (event) => {
    if (!hooks.isCurrent()) return;
    handleChatEvent(session.id, event);
    if (event.type === "ready") {
      ready = true;
      if (event.providerSessionId) hooks.onProviderSessionId(event.providerSessionId);
      if (sendPendingPrompt) {
        const send = sendPendingPrompt;
        sendPendingPrompt = undefined;
        send();
      }
    } else if (event.type === "delta" || event.type === "tool") {
      if (!busy) {
        busy = true;
        hooks.onWorking();
      }
    } else if (event.type === "approval") {
      hooks.onAttention();
    } else if (event.type === "turnDone") {
      if (event.error && !ready) {
        failed = true;
        sendPendingPrompt = undefined;
      }
      busy = false;
      hooks.onIdle();
      hooks.onAttention();
    } else if (event.type === "exit") {
      failed = true;
      sendPendingPrompt = undefined;
      busy = false;
      hooks.onExit();
    }
  };
  const providerSessionId = await invoke<string | null>("start_chat", {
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
      permissionMode: session.permissionMode ?? null,
      flags: session.flags ?? null,
      resume,
    },
  });
  if (prompt && !failed && hooks.isCurrent()) {
    const sendPrompt = () => {
      if (!hooks.isCurrent()) return;
      void sendChatMessage(session.id, prompt, [], {
        model: session.model,
        reasoningEffort: session.reasoningEffort,
        permissionMode: session.permissionMode,
      }).catch(() => {});
    };
    if (ready) sendPrompt();
    else sendPendingPrompt = sendPrompt;
  }
  return providerSessionId;
}
