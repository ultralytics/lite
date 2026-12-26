// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { expect, test } from "bun:test";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { appendChatDivider, clearChat, handleChatEvent } from "../src/chat-store";
import { ChatView } from "../src/chat-view";
import type { Session } from "../src/types";
import { calls } from "./setup";

const session: Session = {
  id: "chat-test",
  agent: "claude",
  name: "acme-api",
  cwd: "/home/alex/dev/acme-api",
  rootId: "home",
  running: true,
  uiMode: "chat",
};

test("ChatView merges events, approves requests, and sends messages", async () => {
  const actEnv = globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean };
  const prevAct = actEnv.IS_REACT_ACT_ENVIRONMENT;
  actEnv.IS_REACT_ACT_ENVIRONMENT = true;
  const start = calls.length;
  clearChat(session.id);
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  const byLabel = (label: string) => host.querySelector<HTMLElement>(`[aria-label="${label}"]`);
  const byText = (text: string) =>
    [...host.querySelectorAll<HTMLElement>("button, span, p, div")].find((el) => el.textContent?.trim() === text);
  const seen = () => calls.slice(start);

  try {
    await act(async () => {
      root.render(
        <ChatView
          session={session}
          active
          onOpenFile={() => {}}
          onSwitchProvider={() => {}}
          onModelChange={() => {}}
          onPrompt={() => {}}
        />,
      );
    });

    await act(async () => {
      handleChatEvent(session.id, {
        type: "ready",
        providerSessionId: "s1",
        models: [{ id: "opus", label: "Opus 5.6", efforts: ["low", "high"], defaultEffort: "high" }],
        currentModel: "opus",
      });
      handleChatEvent(session.id, { type: "delta", kind: "thinking", text: "Check " });
      handleChatEvent(session.id, { type: "delta", kind: "thinking", text: "tests" });
    });

    expect(byLabel("Provider")).toBeTruthy();
    expect(byLabel("Model")?.textContent).toContain("Opus 5.6");
    expect(byLabel("Reasoning effort")?.textContent).toContain("high");
    expect(byText("Thinking...")).toBeTruthy();

    await act(async () => {
      host.querySelector<HTMLButtonElement>("button[aria-expanded]")?.click();
    });
    expect(host.textContent).toContain("Check tests");

    await act(async () => {
      handleChatEvent(session.id, {
        type: "tool",
        id: "t1",
        title: "bash: bun test",
        input: "bun test",
        output: null,
        append: false,
        status: "running",
      });
      handleChatEvent(session.id, {
        type: "tool",
        id: "t1",
        title: "",
        input: null,
        output: "ok",
        append: false,
        status: "done",
      });
      handleChatEvent(session.id, {
        type: "approval",
        requestId: "req-1",
        title: "Run rm temp.log",
        detail: "rm temp.log",
      });
      handleChatEvent(session.id, { type: "delta", kind: "text", text: "Done." });
    });

    expect(byText("Thought")).toBeTruthy();
    expect(byText("bash: bun test")).toBeTruthy();

    await act(async () => {
      byText("Allow")?.click();
    });
    expect(
      seen().some(([cmd, args]) => cmd === "chat_approve" && args.requestId === "req-1" && args.allow === true),
    ).toBe(true);
    expect(byText("Allowed")).toBeTruthy();

    await act(async () => {
      handleChatEvent(session.id, { type: "turnDone", error: null });
    });

    const input = byLabel("Message") as HTMLTextAreaElement;
    await act(async () => {
      const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
      setter?.call(input, "Summarize status");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => {
      byLabel("Send message")?.click();
    });
    expect(seen().some(([cmd, args]) => cmd === "chat_send" && args.text === "Summarize status")).toBe(true);

    await act(async () => {
      appendChatDivider(session.id, "Switched to Codex");
    });
    expect(host.textContent).toContain("Switched to Codex");
  } finally {
    await act(async () => root.unmount());
    host.remove();
    clearChat(session.id);
    actEnv.IS_REACT_ACT_ENVIRONMENT = prevAct;
  }
});
