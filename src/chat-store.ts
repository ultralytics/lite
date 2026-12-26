// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

const MAX_ITEMS = 400;
const MAX_TOOL_OUTPUT = 200_000;

interface ChatModel {
  id: string;
  label: string;
  efforts: string[];
  defaultEffort: string | null;
}

type ToolStatus = "running" | "done" | "error";

export type ChatEvent =
  | { type: "ready"; providerSessionId: string | null; models: ChatModel[]; currentModel: string | null }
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
  ready: boolean;
  working: boolean;
}

const EMPTY: Chat = { items: [], models: [], currentModel: null, ready: false, working: false };
const chats = new Map<string, Chat>();
const listeners = new Map<string, Set<() => void>>();
const pendingNotify = new Set<string>();
let flushScheduled = false;
let nextKey = 0;

export const readChat = (sessionId: string) => chats.get(sessionId) ?? EMPTY;
export const pushed = (items: ChatItem[], content: ChatContent): ChatItem[] =>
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

export function updateChat(sessionId: string, change: (chat: Chat) => Partial<Chat>, coalesce = false) {
  const chat = readChat(sessionId);
  chats.set(sessionId, { ...chat, ...change(chat) });
  if (coalesce) scheduleNotify(sessionId);
  else notifyNow(sessionId);
}

export function subscribeChat(sessionId: string, listener: () => void) {
  const sessionListeners = listeners.get(sessionId) ?? new Set();
  sessionListeners.add(listener);
  listeners.set(sessionId, sessionListeners);
  return () => {
    sessionListeners.delete(listener);
    if (!sessionListeners.size) listeners.delete(sessionId);
  };
}

export function handleChatEvent(sessionId: string, event: ChatEvent): void {
  const coalesce = event.type === "delta" || event.type === "tool";
  updateChat(
    sessionId,
    ({ items, models, currentModel, working }) => {
      switch (event.type) {
        case "ready":
          return {
            models: event.models.length ? event.models : models,
            currentModel: event.currentModel || currentModel,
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
          const { id, title, input, output, append, status } = event;
          let index = -1;
          for (let i = items.length - 1; i >= 0; i--) {
            if (items[i].kind === "divider") break;
            if (items[i].kind === "tool" && (items[i] as Extract<ChatItem, { kind: "tool" }>).id === id) {
              index = i;
              break;
            }
          }
          if (index < 0)
            return {
              working: true,
              items: pushed(items, {
                kind: "tool",
                id,
                title,
                input,
                output: output?.slice(-MAX_TOOL_OUTPUT) ?? null,
                status,
              }),
            };
          const existing = items[index] as Extract<ChatItem, { kind: "tool" }>;
          const next = items.slice();
          next[index] = {
            ...existing,
            title: title || existing.title,
            input: input || existing.input,
            output:
              output === null
                ? existing.output
                : ((append && existing.output) || "").concat(output).slice(-MAX_TOOL_OUTPUT),
            status,
          };
          return { working: true, items: next };
        }
        case "image":
          return { items: pushed(items, { kind: "image", src: event.src, alt: event.alt }) };
        case "approval": {
          const { requestId, title, detail } = event;
          return { working: true, items: pushed(items, { kind: "approval", requestId, title, detail }) };
        }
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

export function resetChat(sessionId: string): void {
  if (!chats.has(sessionId)) return;
  updateChat(sessionId, () => ({ working: false, ready: false }));
}

export function clearChat(sessionId: string): void {
  updateChat(sessionId, () => EMPTY);
  chats.delete(sessionId);
}

// A divider marks a provider switch, so the previous provider's models go with it
export function appendChatDivider(sessionId: string, label: string): void {
  updateChat(sessionId, ({ items }) => ({ ...EMPTY, items: pushed(items, { kind: "divider", text: label }) }));
}

export function decideApproval(sessionId: string, key: number, decision?: "allow" | "deny") {
  updateChat(sessionId, ({ items }) => ({
    items: items.map((item) => (item.kind === "approval" && item.key === key ? { ...item, decision } : item)),
  }));
}
