// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import type { Agent, Session } from "@/types";

export type ChatOptions = Pick<Session, "model" | "reasoningEffort" | "permissionMode">;

export interface ChatModel {
  id: string;
  label: string;
  efforts: string[];
  defaultEffort?: string;
  // Replaced by a newer generation, so only offered while it is the one in use
  older?: boolean;
}

export interface ChatMode {
  id: string;
  label: string;
}

export interface Attachment {
  name: string;
  mimeType: string;
  // The data URL shown in the conversation, which also carries the bytes to send
  src: string;
}

export interface ChatTool {
  id: string;
  title?: string;
  input?: string;
  output?: string;
  append?: boolean;
  status: "running" | "done" | "error";
}

export interface ApprovalChoice {
  label: string;
  allow: boolean;
  pick: () => void;
}

export type ChatEvent =
  | { type: "ready"; models: ChatModel[]; modes: ChatMode[]; current: ChatOptions }
  | { type: "session"; id: string }
  // A resumed conversation's message, or with `append` the rest of one that arrives in chunks
  | { type: "user"; text: string; images: Attachment[]; append?: boolean }
  | { type: "delta"; kind: "text" | "thinking"; text: string }
  | ({ type: "tool" } & ChatTool)
  | { type: "image"; src: string }
  | { type: "approval"; title: string; detail?: string; choices: ApprovalChoice[] }
  // The fields of Claude's status line, which the Usage tab already reads
  | { type: "usage"; status: Record<string, unknown> }
  | { type: "turnDone"; error?: string };

// biome-ignore lint/suspicious/noExplicitAny: provider messages are untyped JSON, read field by field
type Json = any;

interface Connection {
  cwd: string;
  historyLimit: number;
  emit: (event: ChatEvent) => void;
  write: (message: Json) => void;
}

// Everything received before `start` settles is the conversation being resumed, not a running turn.
interface ChatDriver {
  start: (resumeId?: string) => Promise<void>;
  receive: (message: Json, chars: number) => void;
  send: (text: string, images: Attachment[], options: ChatOptions) => Promise<void>;
  cancel: () => Promise<unknown>;
}

const CLAUDE_MODES = [
  { id: "default", label: "Default" },
  { id: "acceptEdits", label: "Accept edits" },
  { id: "auto", label: "Auto" },
  { id: "plan", label: "Plan" },
  { id: "bypassPermissions", label: "Full access" },
];

const CODEX_MODES = [
  { id: "read-only", label: "Read only", approval: "on-request", reviewer: "user", sandbox: "readOnly" },
  { id: "workspace-write", label: "Workspace", approval: "on-request", reviewer: "user", sandbox: "workspaceWrite" },
  { id: "auto", label: "Auto", approval: "on-request", reviewer: "auto_review", sandbox: "workspaceWrite" },
  { id: "danger-full-access", label: "Full access", approval: "never", reviewer: "user", sandbox: "dangerFullAccess" },
];

// How much of a resumed Codex conversation is shown
const MAX_TURNS = 50;

const base64 = (src: string) => src.slice(src.indexOf(",") + 1);
const dataUrl = (data: string, mimeType = "image/png") => `data:${mimeType};base64,${data}`;
const pretty = (value: Json): string | undefined =>
  value == null || value === "" ? undefined : typeof value === "string" ? value : JSON.stringify(value, null, 2);
const paragraphs = (parts: (string | undefined)[] = []) => parts.filter(Boolean).join("\n\n");

// Every request settles with the response that carries its id, so an error always reaches whoever asked.
function requests(send: (id: number, ...request: Json[]) => void) {
  const waiting = new Map<number, { resolve: (result: Json) => void; reject: (reason: string) => void }>();
  let last = 0;
  return {
    request: (...request: Json[]): Promise<Json> =>
      new Promise((resolve, reject) => {
        waiting.set(++last, { resolve, reject });
        send(last, ...request);
      }),
    settle(id: number, result: Json, error?: string) {
      const caller = waiting.get(id);
      waiting.delete(id);
      if (error === undefined) caller?.resolve(result ?? {});
      else caller?.reject(error);
    },
  };
}

function jsonRpc(write: Connection["write"]) {
  const { request, settle } = requests((id, method, params) => write({ jsonrpc: "2.0", id, method, params }));
  return {
    request,
    settle: ({ id, result, error }: Json) => settle(id, result, error && (error.message ?? "Request failed")),
    notify: (method: string, params: Json = {}) => write({ jsonrpc: "2.0", method, params }),
    reply: (id: Json, result: Json) => write({ jsonrpc: "2.0", id, result }),
    // An agent waits for an answer to everything it asks, so what Lite does not offer is refused.
    refuse: ({ id, method }: Json) =>
      write({ jsonrpc: "2.0", id, error: { code: -32601, message: `Lite does not support ${method}` } }),
  };
}

async function applyOptions(
  current: ChatOptions,
  chosen: ChatOptions,
  apply: Record<keyof ChatOptions, (value: string) => Promise<unknown>>,
) {
  for (const key of ["model", "reasoningEffort", "permissionMode"] as const) {
    const value = chosen[key];
    if (!value || value === current[key]) continue;
    await apply[key](value);
    current[key] = value;
  }
}

function emitBlocks(emit: Connection["emit"], content: Json): string | undefined {
  const text: string[] = [];
  for (const block of typeof content === "string" ? [{ text: content }] : [content ?? []].flat()) {
    const data = block.data ?? block.source?.data;
    const src = data ? dataUrl(data, block.mimeType ?? block.source?.media_type) : (block.uri ?? block.source?.url);
    if (block.type === "image" && src) emit({ type: "image", src });
    else if (block.type === "content") text.push(emitBlocks(emit, block.content) ?? "");
    else if (block.type === "diff" && block.newText != null)
      text.push(
        block.path,
        block.oldText?.replace(/[^\n]*\n|[^\n]+/g, "- $&"),
        block.newText.replace(/[^\n]*\n|[^\n]+/g, "+ $&"),
      );
    else text.push(block.text ?? block.patch?.text ?? "");
  }
  return text.filter(Boolean).join("\n") || undefined;
}

function claude({ emit, write }: Connection): ChatDriver {
  const { request, settle } = requests((id, subtype, fields) =>
    write({ type: "control_request", request_id: String(id), request: { subtype, ...fields } }),
  );
  let current: ChatOptions = {};
  let context: Json;
  let limits: Json;
  let replaying = true;
  let stopped = false;
  const apply = (options: ChatOptions) =>
    applyOptions(current, options, {
      model: (model) => request("set_model", { model }),
      reasoningEffort: (effortLevel) => request("apply_flag_settings", { settings: { effortLevel } }),
      permissionMode: (mode) => request("set_permission_mode", { mode }),
    });
  const respond = (requestId: string, response: Json) =>
    write({ type: "control_response", response: { request_id: requestId, ...response } });
  const user = (content: Json) => {
    const blocks: Json[] = typeof content === "string" ? [{ type: "text", text: content }] : content;
    const text = paragraphs(blocks.map((block) => block.text));
    const images = blocks
      .filter((block) => block.type === "image" && block.source?.data)
      .map(({ source }) => ({
        name: "Image",
        mimeType: source.media_type,
        src: dataUrl(source.data, source.media_type),
      }));
    // The transcript also holds what the CLI wrote about slash commands and background tasks
    if (images.length || (text && !/^<(?:local-)?command-|^<task-notification>/.test(text)))
      emit({ type: "user", text, images });
  };
  return {
    async start() {
      const { models, current_permission_mode: permissionMode } = await request("initialize");
      const { applied } = await request("get_settings");
      current = {
        model: models.find((model: Json) => model.resolvedModel === applied.model)?.value ?? applied.model,
        reasoningEffort: applied.effort ?? undefined,
        permissionMode,
      };
      replaying = false;
      emit({
        type: "ready",
        models: models.map(({ value, displayName, supportedEffortLevels, overflow }: Json) => ({
          id: value,
          label: displayName,
          efforts: supportedEffortLevels ?? [],
          older: overflow,
        })),
        modes: CLAUDE_MODES,
        current,
      });
    },
    receive(message) {
      const { type, parent_tool_use_id: parent } = message;
      const blocks: Json[] = Array.isArray(message.message?.content) ? message.message.content : [];
      if (type === "control_response") {
        const { request_id: id, response, error } = message.response;
        settle(Number(id), response, error);
      } else if (type === "control_request") {
        const { request_id: id, request: asked } = message;
        if (asked.subtype !== "can_use_tool")
          return respond(id, { subtype: "error", error: `Lite does not support ${asked.subtype}` });
        const answer = (response: Json) => respond(id, { subtype: "success", response });
        emit({
          type: "approval",
          title: asked.tool_name,
          detail: pretty(asked.input),
          choices: [
            { label: "Deny", allow: false, pick: () => answer({ behavior: "deny", message: "Denied by user" }) },
            { label: "Allow", allow: true, pick: () => answer({ behavior: "allow", updatedInput: asked.input }) },
          ],
        });
      } else if (type === "system" && message.permissionMode) {
        // An approved plan ends plan mode, so the next message applies the chosen mode again
        current.permissionMode = message.permissionMode;
      } else if (type === "rate_limit_event") {
        limits = {};
        for (const [name, window] of Object.entries<Json>(message.rate_limit_info.unifiedWindows ?? {}))
          limits[name] = { used_percentage: window.utilization * 100, resets_at: window.resetsAt };
      } else if (type === "stream_event" && !parent && message.event.type === "content_block_delta") {
        const { delta } = message.event;
        if (delta.type === "thinking_delta") emit({ type: "delta", kind: "thinking", text: delta.thinking });
        if (delta.type === "text_delta") emit({ type: "delta", kind: "text", text: delta.text });
      } else if (type === "assistant") {
        if (!parent) context = message.message;
        for (const { type: kind, id, name, input, ...block } of blocks) {
          if (kind === "tool_use") {
            const subject = ["command", "file_path", "path", "pattern", "query", "description"].find(
              (key) => input[key],
            );
            emit({
              type: "tool",
              id,
              title: subject ? `${name}: ${input[subject]}` : name,
              input: pretty(input),
              status: "running",
            });
          } else if (replaying && (kind === "text" || kind === "thinking"))
            emit({ type: "delta", kind, text: block[kind] });
        }
      } else if (type === "user") {
        for (const { type: kind, tool_use_id: id, content, is_error: failed } of blocks)
          if (kind === "tool_result")
            emit({ type: "tool", id, output: emitBlocks(emit, content), status: failed ? "error" : "done" });
        if (replaying && !message.isMeta && !message.isCompactSummary) user(message.message.content);
      } else if (type === "result") {
        const { usage } = context ?? {};
        const size = message.modelUsage?.[context?.model]?.contextWindow;
        if (usage && size) {
          const input = usage.input_tokens + usage.cache_creation_input_tokens + usage.cache_read_input_tokens;
          emit({
            type: "usage",
            status: {
              session_id: message.session_id,
              model: { display_name: context.model },
              cost: { total_cost_usd: message.total_cost_usd },
              rate_limits: limits,
              context_window: {
                total_input_tokens: input,
                total_output_tokens: usage.output_tokens,
                context_window_size: size,
                used_percentage: (input / size) * 100,
              },
            },
          });
        }
        emit({
          type: "turnDone",
          error: message.is_error && !stopped ? message.result || "The turn failed" : undefined,
        });
        stopped = false;
      }
    },
    async send(text, images, options) {
      await apply(options);
      const content = images.map<Json>(({ mimeType, src }) => ({
        type: "image",
        source: { type: "base64", media_type: mimeType, data: base64(src) },
      }));
      if (text) content.push({ type: "text", text });
      write({ type: "user", message: { role: "user", content } });
    },
    cancel() {
      stopped = true;
      return request("interrupt");
    },
  };
}

function codex({ cwd, emit, write, historyLimit }: Connection): ChatDriver {
  const { request, settle, notify, reply, refuse } = jsonRpc(write);
  let threadId = "";
  let received = 0;
  let sandbox = "";
  let config: Json;
  let turn: Promise<Json> | undefined;
  let reasoned = false;
  // What each file change under way would write, a subagent's included, for the approval that names it
  const patches = new Map<string, string>();
  const patch = (item: Json) =>
    paragraphs(
      item.changes.map(
        ({ kind, path, diff }: Json) => `${kind.type} ${path}${kind.move_path ? ` → ${kind.move_path}` : ""}\n${diff}`,
      ),
    );
  const showItem = (item: Json, done: boolean) => {
    const { id, type } = item;
    const failed = item.status === "failed" || item.status === "declined" || Boolean(item.exitCode);
    const tool = (fields: Partial<ChatTool>) =>
      emit({ type: "tool", id, status: done ? (failed ? "error" : "done") : "running", ...fields });
    if (type === "commandExecution") {
      // Codex runs a command through the user's shell, as in /bin/zsh -lc 'ls -la'
      const [, , command] = /^\S*sh -l?c (["']?)([\s\S]*)\1$/.exec(item.command) ?? [];
      tool({
        title: command ? `Shell: ${command}` : item.command,
        input: item.cwd,
        output: item.aggregatedOutput ?? undefined,
      });
    } else if (type === "webSearch") tool({ title: item.query ? `Web search: ${item.query}` : "Web search" });
    else if (type === "fileChange") tool({ title: "File changes", input: patch(item) });
    else if (type === "mcpToolCall" || type === "dynamicToolCall")
      tool({ title: item.tool, input: pretty(item.arguments), output: pretty(item.result ?? item.error) });
    else if (type === "imageView" && done)
      emit({
        type: "image",
        src: `file:///${item.path.replace(/^\//, "").split(/[\\/]/).map(encodeURIComponent).join("/")}`,
      });
    else if (type === "reasoning" && done && !reasoned) {
      const text = paragraphs(item.summary) || paragraphs(item.content);
      if (text) emit({ type: "delta", kind: "thinking", text });
    }
  };
  const replayItem = (item: Json) => {
    if (item.type === "agentMessage") emit({ type: "delta", kind: "text", text: `${item.text}\n\n` });
    else if (item.type === "userMessage")
      emit({
        type: "user",
        text: paragraphs(item.content.map((block: Json) => block.text)),
        images: item.content
          .filter((block: Json) => block.type === "image")
          .map(({ url }: Json) => ({ name: "Image", mimeType: "", src: url })),
      });
    else showItem(item, true);
  };
  return {
    async start(resumeId) {
      await request("initialize", {
        clientInfo: { name: "ultralytics_lite", title: "Lite", version: "1" },
        capabilities: { experimentalApi: true },
      });
      notify("initialized");
      const [models, opened] = await Promise.all([
        request("model/list", {}).catch(() => ({})),
        resumeId
          ? request("thread/resume", { threadId: resumeId, cwd, config, excludeTurns: true })
          : request("thread/start", { cwd, config }),
      ]);
      threadId = opened.thread.id;
      sandbox = opened.sandbox.type;
      const mode = CODEX_MODES.find(
        (item) =>
          item.sandbox === sandbox &&
          item.approval === opened.approvalPolicy &&
          item.reviewer === opened.approvalsReviewer,
      );
      // One turn at a time, since each can carry images and arrives on a single line
      const turns: Json[] = [];
      let cursor: Json = resumeId ? null : undefined;
      while (cursor !== undefined && turns.length < MAX_TURNS && received < historyLimit) {
        const page = { threadId, cursor, limit: 1, sortDirection: "desc", itemsView: "full" };
        const { data, nextCursor } = await request("thread/turns/list", page);
        turns.unshift(...data);
        cursor = nextCursor ?? undefined;
      }
      for (const { items } of turns) items.forEach(replayItem);
      emit({
        type: "ready",
        models: (models.data ?? [])
          .filter((model: Json) => !model.hidden)
          .map((model: Json) => ({
            id: model.id,
            label: model.displayName,
            efforts: model.supportedReasoningEfforts.map((effort: Json) => effort.reasoningEffort),
            defaultEffort: model.defaultReasoningEffort,
            // The description is the only place Codex says so
            older: /^(?:legacy|previous generation)\b/i.test(model.description),
          })),
        modes: CODEX_MODES,
        current: {
          model: opened.model,
          reasoningEffort: opened.reasoningEffort ?? undefined,
          permissionMode: mode?.id,
        },
      });
    },
    receive(message, chars) {
      received += chars;
      const { id, method, params = {} } = message;
      if (!method) return settle(message);
      // Lite writes this one, ahead of anything Codex says
      if (method === "lite/profile") config = params;
      if (id !== undefined) {
        const command = method === "item/commandExecution/requestApproval";
        if (!command && method !== "item/fileChange/requestApproval") return refuse(message);
        const decisions = params.availableDecisions ?? ["accept", "decline"];
        const deny = decisions.includes("decline") ? "decline" : "cancel";
        if (!decisions.includes(deny)) return refuse(message);
        const changes = patches.get(params.itemId);
        const choices = [{ label: "Deny", allow: false, pick: () => reply(id, { decision: deny }) }];
        if (decisions.includes("accept") && (command || changes))
          choices.push({ label: "Allow", allow: true, pick: () => reply(id, { decision: "accept" }) });
        const { kind, cwd, reason, networkApprovalContext, additionalPermissions, grantRoot } = params;
        return emit({
          type: "approval",
          title: (command && params.command) || (command ? "Approve command" : "Approve file changes"),
          detail: command
            ? paragraphs([kind, cwd, reason, pretty(networkApprovalContext), pretty(additionalPermissions)])
            : paragraphs([reason, grantRoot && `Write access for the session: ${grantRoot}`, changes]),
          choices,
        });
      }
      if (params.item?.type === "fileChange") {
        if (method === "item/started") patches.set(params.item.id, patch(params.item));
        else patches.delete(params.item.id);
      }
      // A subagent's thread reports on the same connection, and its turns are not this conversation's.
      if (params.threadId !== threadId) return;
      if (method === "item/agentMessage/delta") emit({ type: "delta", kind: "text", text: params.delta });
      else if (method === "item/reasoning/summaryTextDelta" || method === "item/reasoning/textDelta") {
        reasoned = true;
        emit({ type: "delta", kind: "thinking", text: params.delta });
      } else if (method === "item/reasoning/summaryPartAdded") {
        if (reasoned) emit({ type: "delta", kind: "thinking", text: "\n\n" });
      } else if (method === "item/started") {
        if (params.item.type === "reasoning") reasoned = false;
        showItem(params.item, false);
      } else if (method === "item/completed") {
        if (params.item.type === "agentMessage") emit({ type: "delta", kind: "text", text: "\n\n" });
        else showItem(params.item, true);
      } else if (method === "item/commandExecution/outputDelta")
        emit({ type: "tool", id: params.itemId, output: params.delta, append: true, status: "running" });
      else if (method === "turn/completed") {
        const { status, error } = params.turn;
        emit({ type: "turnDone", error: status === "failed" ? (error?.message ?? "The turn failed") : undefined });
      }
    },
    async send(text, images, options) {
      const policy = CODEX_MODES.find((item) => item.id === options.permissionMode);
      const input: Json[] = images.map(({ src }) => ({ type: "image", url: src }));
      if (text) input.push({ type: "text", text });
      turn = request("turn/start", {
        threadId,
        input,
        summary: "auto",
        model: options.model,
        effort: options.reasoningEffort,
        approvalPolicy: policy?.approval,
        approvalsReviewer: policy?.reviewer,
        // The same sandbox keeps the writable folders and network access of the user's configuration
        sandboxPolicy: policy && policy.sandbox !== sandbox ? { type: policy.sandbox } : undefined,
      });
      await turn;
      sandbox = policy?.sandbox ?? sandbox;
      // Codex saves a conversation with its first turn, and refuses to resume one it has not saved
      emit({ type: "session", id: threadId });
    },
    // A turn is named by the response that starts it, so stopping one waits for its name.
    async cancel() {
      const started = await turn;
      if (started) await request("turn/interrupt", { threadId, turnId: started.turn.id });
    },
  };
}

function acp({ cwd, emit, write }: Connection): ChatDriver {
  const { request, settle, notify, reply, refuse } = jsonRpc(write);
  const approvals = new Set<Json>();
  let sessionId = "";
  let config: Json[] = [];
  let ready = false;
  const current: ChatOptions = {};
  const option = (category: string) => config.find((item) => item.category === category);
  const choices = (category: string): ChatMode[] =>
    (option(category)?.options ?? [])
      .flatMap((item: Json) => item.options ?? [item])
      .map(({ value, name }: Json) => ({ id: value, label: name ?? value }));
  const configure = (options: Json[] = config) => {
    config = options;
    current.model = option("model")?.currentValue;
    current.reasoningEffort = option("thought_level")?.currentValue;
    current.permissionMode = option("mode")?.currentValue;
    if (!ready) return;
    const efforts = choices("thought_level").map(({ id }) => id);
    emit({
      type: "ready",
      models: choices("model").map((model) => ({ ...model, efforts, defaultEffort: current.reasoningEffort })),
      modes: choices("mode"),
      current: { ...current },
    });
  };
  // Another model can take other thinking levels, so a choice it no longer offers is dropped.
  const choose = (category: string) => async (value: string) => {
    if (!choices(category).some(({ id }) => id === value)) return;
    const configId = option(category).id;
    configure((await request("session/set_config_option", { sessionId, configId, value })).configOptions);
  };
  return {
    async start(resumeId) {
      await request("initialize", { protocolVersion: 1, clientCapabilities: {} });
      const folder = { cwd, mcpServers: [] };
      const opened = await (resumeId
        ? request("session/load", { sessionId: resumeId, ...folder })
        : request("session/new", folder));
      sessionId = opened.sessionId ?? resumeId;
      emit({ type: "session", id: sessionId });
      ready = true;
      configure(opened.configOptions);
    },
    receive(message) {
      const { id, method, params } = message;
      if (!method) return settle(message);
      if (method === "session/request_permission") {
        const { options, toolCall } = params;
        const answer = (optionId?: string) => {
          approvals.delete(id);
          reply(id, { outcome: optionId ? { outcome: "selected", optionId } : { outcome: "cancelled" } });
        };
        // A plan or a question offers several answers of one kind. A single click cannot grant standing permission.
        const choices: ApprovalChoice[] = ["reject_once", "allow_once"].flatMap((kind) =>
          options
            .filter((item: Json) => item.kind === kind)
            .map(({ name, optionId }: Json) => ({
              label: name,
              allow: kind === "allow_once",
              pick: () => answer(optionId),
            })),
        );
        if (choices.every(({ allow }) => allow)) choices.unshift({ label: "Deny", allow: false, pick: () => answer() });
        approvals.add(id);
        return emit({
          type: "approval",
          title: toolCall.title ?? toolCall.name ?? "Approve tool",
          detail: paragraphs([pretty(toolCall.rawInput), emitBlocks(emit, toolCall.content)]),
          choices,
        });
      }
      if (id !== undefined) return refuse(message);
      if (method !== "session/update") return;
      const { update } = params;
      switch (update.sessionUpdate) {
        case "user_message_chunk": {
          const { type, text = "", data, mimeType } = update.content;
          // A turn's own message is already shown, so only a resumed conversation repeats one
          if (!sessionId)
            emit({
              type: "user",
              text,
              images: type === "image" ? [{ name: "Image", mimeType, src: dataUrl(data, mimeType) }] : [],
              append: true,
            });
          break;
        }
        case "agent_thought_chunk":
        case "agent_message_chunk": {
          const text = emitBlocks(emit, update.content);
          const kind = update.sessionUpdate === "agent_thought_chunk" ? "thinking" : "text";
          if (text) emit({ type: "delta", kind, text });
          break;
        }
        case "tool_call":
        case "tool_call_update":
        case "tool_call_content_chunk": {
          const append = update.sessionUpdate === "tool_call_content_chunk";
          const output = emitBlocks(emit, update.content) ?? pretty(update.rawOutput);
          if (append && !output) break;
          emit({
            type: "tool",
            id: update.toolCallId,
            title: update.title ?? update.name,
            input: pretty(update.rawInput ?? update.args),
            output,
            append,
            status: update.status === "completed" ? "done" : update.status === "failed" ? "error" : "running",
          });
          break;
        }
        case "config_option_update":
          configure(update.configOptions);
          break;
        case "usage_update": {
          const { used, size } = update;
          if (used && size)
            emit({
              type: "usage",
              status: {
                context_window: {
                  total_input_tokens: used,
                  context_window_size: size,
                  used_percentage: (used / size) * 100,
                },
              },
            });
        }
      }
    },
    async send(text, images, options) {
      await applyOptions(current, options, {
        model: choose("model"),
        reasoningEffort: choose("thought_level"),
        permissionMode: choose("mode"),
      });
      const prompt: Json[] = images.map(({ mimeType, src }) => ({ type: "image", mimeType, data: base64(src) }));
      if (text) prompt.push({ type: "text", text });
      // This response ends the turn, unlike the other protocols', so sending does not wait for it
      request("session/prompt", { sessionId, prompt }).then(
        () => emit({ type: "turnDone" }),
        (error) => emit({ type: "turnDone", error }),
      );
    },
    async cancel() {
      notify("session/cancel", { sessionId });
      for (const id of approvals) reply(id, { outcome: { outcome: "cancelled" } });
      approvals.clear();
    },
  };
}

export function chatDriver(agent: Agent, connection: Connection): ChatDriver {
  return (agent === "claude" ? claude : agent === "codex" ? codex : acp)(connection);
}
