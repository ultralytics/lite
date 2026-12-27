// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { describe, expect, test } from "bun:test";

import { type ChatEvent, chatDriver } from "../src/chat-protocol";
import { storedFontSize, zoomedFontSize } from "../src/theme";
import { defaultSessionName, folderName, repoName, sessionLabel, tilde } from "../src/types";

describe("paths and labels", () => {
  test("folder names and home folders read the same on every platform", () => {
    expect(folderName("/home/lite/repos/demo/")).toBe("demo");
    expect(folderName("C:\\Users\\lite\\demo")).toBe("demo");
    expect(defaultSessionName("/")).toBe("Session");
    expect(tilde("/Users/lite/demo")).toBe("~/demo");
    expect(tilde("/home/lite")).toBe("~");
    expect(tilde("C:\\Users\\lite\\demo")).toBe("~\\demo");
    expect(tilde("/opt/home/lite")).toBe("/opt/home/lite");
    expect(repoName("https://github.com/ultralytics/lite")).toBe("ultralytics/lite");
  });

  test("session labels name the provider behind Codex and the account behind an agent", () => {
    expect(sessionLabel({ agent: "codex", provider: "openrouter", account: undefined })).toBe("Codex · OpenRouter");
    expect(sessionLabel({ agent: "codex", provider: "openai", account: undefined })).toBe("Codex");
    expect(sessionLabel({ agent: "claude", provider: undefined, account: "work" })).toBe("Claude Code · work");
  });
});

describe("theme", () => {
  test("zoom steps stay within bounds and reset to the default", () => {
    localStorage.removeItem("zoom");
    expect(storedFontSize("zoom")).toBe(13);
    expect(zoomedFontSize("zoom", 13, 1)).toBe(14);
    expect(storedFontSize("zoom")).toBe(14);
    expect(zoomedFontSize("zoom", 24, 1)).toBe(24);
    expect(zoomedFontSize("zoom", 9, -1)).toBe(9);
    expect(zoomedFontSize("zoom", 20, 0)).toBe(13);
    localStorage.setItem("zoom", "99");
    expect(storedFontSize("zoom")).toBe(13);
  });
});

describe("chat protocols", () => {
  // A CLI that answers each request from a table, recording what it was told and what the chat shows
  const connect = (agent: "codex" | "gemini", answers: Record<string, (params: never) => object>) => {
    const events: ChatEvent[] = [];
    const written: { id?: number; method?: string; params?: object; result?: object; error?: { code: number } }[] = [];
    const driver = chatDriver(agent, {
      cwd: "/repo",
      emit: (event) => events.push(event),
      write(message) {
        written.push(message);
        const response = answers[message.method]?.(message.params as never);
        if (response) queueMicrotask(() => driver.receive({ id: message.id, ...response }));
      },
    });
    return { driver, events, written };
  };

  test("a Codex turn that cannot start is reported, and one that starts can be stopped at once", async () => {
    let refused = true;
    const { driver, events, written } = connect("codex", {
      initialize: () => ({ result: {} }),
      "model/list": () => ({ error: { message: "offline" } }),
      "config/read": () => ({ result: { config: {} } }),
      "thread/resume": () => ({ error: { message: "offline" } }),
      "thread/start": () => ({
        result: {
          thread: { id: "th-1", turns: [] },
          model: "gpt-6",
          modelProvider: "openai",
          approvalPolicy: "on-request",
          sandbox: { type: "workspaceWrite" },
        },
      }),
      "turn/start": () => (refused ? { error: { message: "usage limit" } } : { result: { turn: { id: "tu-1" } } }),
      "turn/interrupt": () => ({ result: {} }),
    });
    // A conversation that cannot be resumed now is not replaced by a new one
    expect(driver.start("th-0")).rejects.toBe("offline");
    driver.receive({ method: "lite/profile", params: { model: "gpt-6" } });
    await driver.start();
    expect(written.at(-1)).toMatchObject({ method: "thread/start", params: { config: { model: "gpt-6" } } });
    expect(events.at(-1)).toMatchObject({ type: "ready", current: { model: "gpt-6", permissionMode: "auto" } });
    expect(driver.send("hi", [], { permissionMode: undefined })).rejects.toBe("usage limit");
    expect(written.at(-1)).toMatchObject({ params: { approvalsReviewer: "auto_review", sandboxPolicy: undefined } });
    refused = false;
    void driver.send("hi", [], { permissionMode: "read-only" });
    await driver.cancel();
    expect(written.at(-1)).toMatchObject({ method: "turn/interrupt", params: { threadId: "th-1", turnId: "tu-1" } });
    expect(written.at(-2)).toMatchObject({
      params: { sandboxPolicy: { type: "readOnly" }, approvalPolicy: "on-request", approvalsReviewer: "user" },
    });

    // Codex waits for an answer to everything it asks, and a subagent's turn does not end this one
    driver.receive({ id: "a", method: "item/tool/requestUserInput", params: {} });
    expect(written.at(-1)).toMatchObject({ id: "a", error: { code: -32601 } });
    const shown = events.length;
    driver.receive({ method: "turn/completed", params: { threadId: "th-2", turn: { status: "completed" } } });
    expect(events.length).toBe(shown);
  });

  test("an ACP agent replays its history, names its own thinking option, and is answered when stopped", async () => {
    const thinking = (currentValue: string) => [
      { id: "thinking", category: "thought_level", currentValue, options: [{ value: "off" }, { value: "on" }] },
      { id: "model", category: "model", currentValue: "k3", options: [{ value: "k3", name: "Kimi K3" }] },
    ];
    const update = (sessionUpdate: string, text: string) =>
      driver.receive({
        method: "session/update",
        params: { update: { sessionUpdate, content: { type: "text", text } } },
      });
    const { driver, events, written } = connect("gemini", {
      initialize: () => ({ result: {} }),
      "session/load": () => {
        update("user_message_chunk", "Earlier");
        update("agent_message_chunk", "Answer");
        return { result: { configOptions: thinking("off") } };
      },
      "session/set_config_option": ({ value }: { value: string }) => ({ result: { configOptions: thinking(value) } }),
    });
    await driver.start("s-1");
    expect(events.map((event) => event.type)).toEqual(["user", "delta", "session", "ready"]);
    expect(events.at(-1)).toMatchObject({ models: [{ label: "Kimi K3", efforts: ["off", "on"] }] });
    await driver.send("hi", [], { reasoningEffort: "on", model: "retired" });
    expect(written.slice(-2)).toMatchObject([
      { method: "session/set_config_option", params: { sessionId: "s-1", configId: "thinking", value: "on" } },
      { method: "session/prompt" },
    ]);
    update("user_message_chunk", "hi");
    expect(events.at(-1)?.type).toBe("ready");

    const ask = { toolCall: { title: "Run ls" }, options: [{ optionId: "no", kind: "reject_once" }] };
    driver.receive({ id: 7, method: "session/request_permission", params: ask });
    const approval = events.at(-1) as Extract<ChatEvent, { type: "approval" }>;
    expect(approval.allow).toBeUndefined();
    const options = ["always", "once"].map((kind) => ({ optionId: kind, kind: `allow_${kind}` }));
    driver.receive({ id: 8, method: "session/request_permission", params: { ...ask, options } });
    (events.at(-1) as Extract<ChatEvent, { type: "approval" }>).allow?.();
    expect(written.at(-1)).toMatchObject({ id: 8, result: { outcome: { optionId: "once" } } });
    await driver.cancel();
    expect(written.at(-1)).toMatchObject({ id: 7, result: { outcome: { outcome: "cancelled" } } });
  });
});
