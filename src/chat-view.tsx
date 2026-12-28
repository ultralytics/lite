// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { ArrowUp, Check, ChevronDown, ChevronRight, ImagePlus, Play, Square, Terminal, Wrench, X } from "lucide-react";
import {
  lazy,
  memo,
  type ReactNode,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";

import { ProviderIcon } from "@/brand-icons";
import type { Attachment, ChatOptions } from "@/chat-protocol";
import { type ChatItem, cancelChat, decideApproval, readChat, sendChatMessage, subscribeChat } from "@/chat-store";
import { ActionIconButton, Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Spinner } from "@/components/ui/spinner";
import { toast } from "@/components/ui/toast";
import { AUTH_PROVIDERS } from "@/provider-auth";
import { type Agent, folderName, type ModelProvider, type Session, sessionLabel } from "@/types";

const MarkdownPreview = lazy(() => import("@/code-preview").then((m) => ({ default: m.MarkdownPreview })));
const PreviewImage = lazy(() => import("@/code-preview").then((m) => ({ default: m.PreviewImage })));

const MAX_IMAGE_BYTES = 10_000_000;
const PROVIDERS = Object.values(AUTH_PROVIDERS);
const PROVIDER_OPTIONS = PROVIDERS.map(({ id, agent, provider }) => ({
  value: id,
  label: sessionLabel({ agent, provider }),
  icon: <ProviderIcon agent={agent} provider={provider} />,
}));
const PRE = "max-h-64 overflow-auto rounded-md bg-muted/60 p-2.5 font-mono text-xs whitespace-pre-wrap wrap-anywhere";
const SHELL_TOOL = /^(?:\S*[\\/])?(?:(?:ba|z|fi)?sh|pwsh|powershell|shell|exec|run|command|terminal)\b/i;

interface ChatHandlers {
  starting: boolean;
  onResume: () => void;
  onSwitchProvider: (agent: Agent, provider?: ModelProvider) => void;
  onOptionsChange: (patch: ChatOptions) => void;
  onPrompt: (text: string) => void;
}

function Disclosure({ summary, className, children }: { summary: ReactNode; className?: string; children: ReactNode }) {
  const [open, setOpen] = useState(false);
  return (
    <div className={className}>
      <Button
        variant="ghost"
        size="sm"
        aria-expanded={open}
        className="max-w-full justify-start px-2 font-normal text-muted-foreground"
        onClick={() => setOpen(!open)}
      >
        <ChevronRight
          aria-hidden="true"
          className={`transition-transform motion-reduce:transition-none ${open ? "rotate-90" : ""}`}
        />
        {summary}
      </Button>
      {open ? children : null}
    </div>
  );
}

// Rows are memoized so a streamed delta renders only the block it extends. `live` is narrowed to states that
// actually change when a turn ends so completed Markdown, tools, and decided approvals stay skipped.
const ChatRow = memo(function ChatRow({
  item,
  live,
  sessionId,
  rootId,
  cwd,
  onOpenFile,
}: {
  item: ChatItem;
  live: boolean;
  sessionId: string;
  rootId: string;
  cwd: string;
  onOpenFile: (file: { path: string; line?: number }) => void;
}) {
  const openPath = useCallback(
    (target: string) => {
      const [, path, line] = /^(.+?)(?::(\d+)(?::\d+)?)?$/.exec(target) ?? [];
      if (path) onOpenFile({ path, line: line ? Number(line) : undefined });
    },
    [onOpenFile],
  );
  const image = (src: string, alt: string, className: string, key?: number) => (
    <Suspense key={key} fallback={null}>
      <PreviewImage src={src} alt={alt} title={alt} path={`${cwd}/`} rootId={rootId} fromChat className={className} />
    </Suspense>
  );
  switch (item.kind) {
    case "user":
      return (
        <div className="ml-auto flex max-w-[85%] flex-col gap-2 rounded-xl bg-muted/60 px-3 py-2 text-sm">
          {item.images.length ? (
            <div className="flex flex-wrap gap-2">
              {item.images.map(({ src, name }, i) => image(src, name, "max-h-40 rounded-md", i))}
            </div>
          ) : null}
          {item.text ? <p className="leading-6 whitespace-pre-wrap wrap-anywhere">{item.text}</p> : null}
        </div>
      );
    case "text":
      return (
        <Suspense fallback={<p className="text-sm leading-6 whitespace-pre-wrap">{item.text}</p>}>
          <MarkdownPreview
            source={item.text}
            className="min-w-0 text-sm leading-6"
            rootId={rootId}
            // Links resolve against a file's folder, and the trailing slash makes that the session's own
            path={`${cwd}/`}
            onOpenPath={openPath}
            fromChat
          />
        </Suspense>
      );
    case "thinking":
      return (
        <Disclosure
          className="-ml-2"
          summary={
            live ? (
              <>
                <Spinner aria-hidden="true" className="size-3.5" />
                Thinking...
              </>
            ) : (
              "Thought"
            )
          }
        >
          <p className="mt-1 ml-3.5 border-l pl-4 text-sm leading-6 whitespace-pre-wrap text-muted-foreground wrap-anywhere">
            {item.text}
          </p>
        </Disclosure>
      );
    case "tool": {
      const Icon = SHELL_TOOL.test(item.title) ? Terminal : Wrench;
      return (
        <Disclosure
          className="-ml-2"
          summary={
            <>
              <Icon aria-hidden="true" />
              <span className="truncate font-mono text-xs" title={item.title}>
                {item.title}
              </span>
              {item.status === "done" ? (
                <Check aria-label="Done" className="text-success" />
              ) : item.status === "error" ? (
                <X aria-label="Failed" className="text-destructive" />
              ) : live ? (
                <Spinner aria-label="Running" className="size-3.5" />
              ) : null}
            </>
          }
        >
          <div className="mt-1 ml-3.5 flex flex-col gap-2 border-l pl-4">
            {item.input ? <pre className={PRE}>{item.input}</pre> : null}
            {item.output ? <pre className={PRE}>{item.output}</pre> : null}
            {item.input || item.output ? null : <p className="text-xs text-muted-foreground">No output</p>}
          </div>
        </Disclosure>
      );
    }
    case "image":
      return image(item.src, "From the agent", "max-h-96 max-w-full self-start rounded-lg");
    case "approval":
      return (
        <div className="flex flex-col gap-2 rounded-lg border border-warning/40 bg-warning/10 p-3 text-sm">
          <p className="font-medium whitespace-pre-wrap wrap-anywhere">{item.title}</p>
          {item.detail ? <pre className={PRE}>{item.detail}</pre> : null}
          <div className="flex items-center justify-end gap-2">
            {item.decision ? (
              <span role="status" className="text-xs text-muted-foreground">
                {item.decision === "allow" ? "Allowed" : item.decision === "deny" ? "Denied" : "Not answered"}
              </span>
            ) : (
              <>
                <Button variant="outline" size="sm" onClick={() => decideApproval(sessionId, item, "deny")}>
                  Deny
                </Button>
                {item.allow ? (
                  <Button size="sm" onClick={() => decideApproval(sessionId, item, "allow")}>
                    Allow
                  </Button>
                ) : null}
              </>
            )}
          </div>
        </div>
      );
    case "error":
      return (
        <p
          role="alert"
          className="rounded-lg bg-destructive/10 px-3 py-2 text-sm whitespace-pre-wrap text-destructive wrap-anywhere"
        >
          {item.text}
        </p>
      );
    case "divider":
      return (
        <div className="flex items-center gap-3 text-xs text-muted-foreground before:h-px before:flex-1 before:bg-border after:h-px after:flex-1 after:bg-border">
          {item.text}
        </div>
      );
  }
});

function Picker({
  label,
  value,
  options,
  empty,
  disabled,
  onPick,
  children,
}: {
  label: string;
  value: string;
  options: { value: string; label: string; icon?: ReactNode }[];
  empty?: string;
  disabled?: boolean;
  onPick: (value: string) => void;
  children: ReactNode;
}) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        disabled={disabled}
        render={
          <Button variant="ghost" size="sm" aria-label={label} className="min-w-0 shrink px-2 text-muted-foreground">
            {children}
            <ChevronDown aria-hidden="true" className="size-3" />
          </Button>
        }
      />
      <DropdownMenuContent side="top" className="max-w-80">
        {options.length ? (
          <DropdownMenuRadioGroup value={value} onValueChange={(next: string) => next !== value && onPick(next)}>
            {options.map((option) => (
              <DropdownMenuRadioItem key={option.value} value={option.value} closeOnClick>
                {option.icon}
                <span className="truncate">{option.label}</span>
              </DropdownMenuRadioItem>
            ))}
          </DropdownMenuRadioGroup>
        ) : (
          <DropdownMenuItem disabled>{empty}</DropdownMenuItem>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function ChatComposer({
  session,
  active,
  chat,
  starting,
  onResume,
  onSend,
  onSwitchProvider,
  onOptionsChange,
  onPrompt,
}: ChatHandlers & {
  session: Session;
  active: boolean;
  chat: ReturnType<typeof readChat>;
  onSend: () => void;
}) {
  const { id: sessionId, rootId } = session;
  const { ready, working, models, modes, current } = chat;
  const [draft, setDraft] = useState("");
  const [files, setFiles] = useState<(File | string | (Attachment & { size: number }))[]>([]);
  const images = files.filter((file) => typeof file !== "string" && "src" in file);
  const pending = files[images.length];
  const bytes = images.reduce((total, image) => total + image.size, 0);
  const input = useRef<HTMLTextAreaElement>(null);
  const picker = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (active) input.current?.focus();
  }, [active]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: the draft is what changes the height being measured
  useLayoutEffect(() => {
    if (!input.current) return;
    input.current.style.height = "auto";
    input.current.style.height = `${input.current.scrollHeight}px`;
  }, [draft]);

  // Keep the loaded images first. Read one pending file at a time, checking its size before encoding.
  useEffect(() => {
    if (!pending || (typeof pending !== "string" && "src" in pending)) return;
    const name = typeof pending === "string" ? folderName(pending) : pending.name || "pasted-image.png";
    const reader = new FileReader();
    const load = async () => {
      let file = pending;
      if (typeof file === "string") {
        const data = await invoke<ArrayBuffer | number[]>("read_image_file", { rootId, path: file });
        const ext = name.split(".").pop()?.toLowerCase().replace(/^jpg$/, "jpeg");
        file = new File([new Uint8Array(data)], name, { type: `image/${ext}` });
      }
      if (bytes + file.size > MAX_IMAGE_BYTES) {
        setFiles((current) => current.slice(0, current.indexOf(pending)));
        toast.add({ title: "A message can carry 10 MB of images", type: "error" });
        return;
      }
      const image = { name, mimeType: file.type, size: file.size };
      reader.onload = () => {
        const loaded = { ...image, src: String(reader.result) };
        setFiles((current) => {
          const index = current.indexOf(pending);
          return current.map((item, i) => (i === index ? loaded : item));
        });
      };
      reader.readAsDataURL(file);
    };
    const failed = () => {
      setFiles((current) => current.filter((file) => file !== pending));
      toast.add({ title: `Could not attach ${name}`, type: "error" });
    };
    reader.onerror = failed;
    void load().catch(failed);
    return () => reader.abort();
  }, [pending, bytes, rootId]);

  // Tauri takes file drops before the page sees them, and reports paths instead of files
  useEffect(() => {
    if (!active) return;
    const dropped = getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (payload.type === "drop")
        setFiles((current) => [...current, ...payload.paths.filter((path) => /\.(png|jpe?g|gif|webp)$/i.test(path))]);
    });
    return () => void dropped.then((unlisten) => unlisten());
  }, [active]);

  // Linux WebKitGTK strips image data from DOM paste events (WebKit bug 325114), so App's paste
  // shortcut fires this event when GTK reports an image on the clipboard.
  useEffect(() => {
    const el = input.current;
    if (!el) return;
    const pasteImage = () => {
      void invoke<ArrayBuffer | number[]>("read_clipboard_image")
        .then((bytes) => {
          const raw = new Uint8Array(bytes);
          if (raw.byteLength) setFiles((current) => [...current, new File([raw], "", { type: "image/png" })]);
        })
        .catch((reason) => toast.add({ title: "Could not paste image", description: String(reason), type: "error" }));
    };
    el.addEventListener("lite-paste-image", pasteImage);
    return () => el.removeEventListener("lite-paste-image", pasteImage);
  }, []);

  const modelId = session.model || current.model || "";
  const model = models.find((item) => item.id === modelId);
  const chosenEffort =
    session.reasoningEffort && (model ? model.efforts.includes(session.reasoningEffort) : !models.length)
      ? session.reasoningEffort
      : undefined;
  const effort = chosenEffort ?? (modelId === current.model ? current.reasoningEffort : model?.defaultEffort) ?? "";
  const modeId = session.permissionMode || current.permissionMode || "";
  const mode = modes.find((item) => item.id === modeId);
  const billing = session.agent === "codex" ? (session.provider ?? "openai") : undefined;
  const text = draft.trim();
  const sendable = !pending && Boolean(text || images.length);
  const providerLabel = sessionLabel({ agent: session.agent, provider: session.provider });

  const send = () => {
    if (working || !ready || !sendable) return;
    onSend();
    setDraft("");
    setFiles([]);
    void sendChatMessage(session, text, images, {
      model: session.model,
      reasoningEffort: chosenEffort,
      permissionMode: session.permissionMode,
    })
      .then(() => {
        if (text) onPrompt(text);
      })
      .catch(() => {
        setDraft((cur) => cur || draft);
        setFiles((current) => (current.length ? current : images));
      });
  };

  return (
    <div className="mx-auto w-full max-w-3xl px-4 pb-4">
      <div className="rounded-xl border bg-card/60 p-2 transition-colors focus-within:border-ring">
        {images.length ? (
          <ul className="flex flex-wrap gap-2 pb-2">
            {images.map((image, i) => (
              <li key={i} className="flex max-w-52 items-center gap-1.5 rounded-md bg-muted/60 p-1 text-xs">
                <img
                  src={image.src}
                  alt={image.name}
                  title={image.name}
                  decoding="async"
                  className="size-8 shrink-0 rounded-sm object-cover"
                />
                <span className="truncate">{image.name}</span>
                <Button
                  variant="ghost"
                  size="icon-xs"
                  aria-label={`Remove ${image.name}`}
                  onClick={() => setFiles((current) => current.filter((file) => file !== image))}
                >
                  <X />
                </Button>
              </li>
            ))}
          </ul>
        ) : null}
        <textarea
          ref={input}
          rows={1}
          value={draft}
          data-chat-input
          aria-label="Message"
          placeholder={`Message ${providerLabel}`}
          className="block max-h-48 min-h-9 w-full resize-none bg-transparent px-2 py-1.5 text-sm leading-6 outline-none placeholder:text-muted-foreground"
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={(event) => {
            if (event.key !== "Enter" || event.shiftKey || event.nativeEvent.isComposing || event.keyCode === 229)
              return;
            event.preventDefault();
            send();
          }}
          onPaste={(event) => {
            const files: File[] = [];
            for (const item of Array.from(event.clipboardData.items)) {
              if (!item.type.startsWith("image/")) continue;
              const file = item.getAsFile();
              if (file) files.push(file);
            }
            if (!files.length) {
              for (const file of Array.from(event.clipboardData.files)) {
                if (file.type.startsWith("image/")) files.push(file);
              }
            }
            if (!files.length || event.clipboardData.getData("text/plain")) return;
            event.preventDefault();
            setFiles((current) => [...current, ...files]);
          }}
        />
        <div className="flex items-center gap-1 pt-1">
          <Picker
            label="Provider"
            disabled={starting || working}
            value={PROVIDERS.find((entry) => entry.agent === session.agent && entry.provider === billing)?.id ?? ""}
            options={PROVIDER_OPTIONS}
            onPick={(id) => {
              const entry = PROVIDERS.find((item) => item.id === id);
              if (entry) onSwitchProvider(entry.agent, entry.provider);
            }}
          >
            <ProviderIcon agent={session.agent} provider={session.provider} className="size-3.5" />
            <span className="truncate">{providerLabel}</span>
          </Picker>
          <Picker
            label="Model"
            value={modelId}
            options={models
              .filter((item) => !item.older || item.id === modelId)
              .map((item) => ({ value: item.id, label: item.label }))}
            empty={ready ? "No models reported" : "Models load with the session"}
            onPick={(id) => {
              const next = models.find((item) => item.id === id);
              onOptionsChange({
                model: id,
                reasoningEffort:
                  next?.efforts.find((item) => item === chosenEffort) ?? next?.defaultEffort ?? undefined,
              });
            }}
          >
            <span className="truncate">{model?.label || modelId || "Default"}</span>
          </Picker>
          {model?.efforts.length ? (
            <Picker
              label="Reasoning effort"
              value={effort}
              options={model.efforts.map((item) => ({ value: item, label: item }))}
              onPick={(reasoningEffort) => onOptionsChange({ model: modelId, reasoningEffort })}
            >
              <span className="truncate">{effort || "Effort"}</span>
            </Picker>
          ) : null}
          {modes.length ? (
            <Picker
              label="Mode"
              value={modeId}
              options={modes.map((item) => ({ value: item.id, label: item.label }))}
              onPick={(permissionMode) => onOptionsChange({ permissionMode })}
            >
              <span className="truncate">{mode?.label || modeId || "Default"}</span>
            </Picker>
          ) : null}
          <input
            ref={picker}
            type="file"
            accept="image/*"
            multiple
            hidden
            onChange={(event) => {
              const files = Array.from(event.target.files ?? []).filter((file) => file.type.startsWith("image/"));
              setFiles((current) => [...current, ...files]);
              event.target.value = "";
            }}
          />
          <ActionIconButton
            size="icon-sm"
            tooltip="Attach image"
            aria-label="Attach image"
            className="ml-auto text-muted-foreground"
            onClick={() => picker.current?.click()}
          >
            <ImagePlus />
          </ActionIconButton>
          {working ? (
            <Button
              size="icon-sm"
              aria-label="Stop response"
              onClick={() =>
                void cancelChat(sessionId).catch((reason) =>
                  toast.add({ title: "Could not stop the response", description: String(reason), type: "error" }),
                )
              }
            >
              <Square className="size-3 fill-current" />
            </Button>
          ) : !session.running && !starting ? (
            <Button size="sm" variant="outline" onClick={onResume}>
              <Play />
              Resume session
            </Button>
          ) : (
            <Button size="icon-sm" aria-label="Send message" disabled={!ready || !sendable} onClick={send}>
              <ArrowUp />
            </Button>
          )}
        </div>
      </div>
    </div>
  );
}

export const ChatView = memo(function ChatView({
  session,
  active,
  trusted,
  onTrust,
  onOpenFile,
  ...handlers
}: ChatHandlers & {
  session: Session;
  active: boolean;
  trusted: boolean;
  onTrust: () => void;
  onOpenFile: (file: { path: string; line?: number }) => void;
}) {
  const { id: sessionId, rootId, cwd } = session;
  const subscribe = useCallback(
    (listener: () => void) => (active ? subscribeChat(sessionId, listener) : () => {}),
    [active, sessionId],
  );
  const chat = useSyncExternalStore(subscribe, () => readChat(sessionId));
  const { items, working } = chat;
  const content = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);
  const lastTop = useRef(0);

  useEffect(() => {
    const viewport = content.current?.parentElement;
    if (!active || !content.current || !viewport) return;
    const observer = new ResizeObserver(() => {
      if (pinned.current) viewport.scrollTop = viewport.scrollHeight;
    });
    observer.observe(content.current);
    observer.observe(viewport);
    return () => observer.disconnect();
  }, [active]);

  const pinToBottom = useCallback(() => {
    pinned.current = true;
  }, []);
  const last = items[items.length - 1];
  return (
    <section aria-label="Chat" data-chat-pane={sessionId} className="flex h-full min-w-0 flex-col bg-background pt-11">
      <ScrollArea
        className="min-h-0 flex-1"
        onScrollCapture={({ target }) => {
          const viewport = content.current?.parentElement;
          if (!viewport || target !== viewport) return;
          if (viewport.scrollHeight - viewport.scrollTop - viewport.clientHeight < 32) pinned.current = true;
          else if (viewport.scrollTop < lastTop.current) pinned.current = false;
          lastTop.current = viewport.scrollTop;
        }}
      >
        <div ref={content} className="mx-auto flex min-h-full w-full max-w-3xl min-w-0 flex-col gap-4 px-4 pb-6">
          {items.length ? null : (
            <Empty className="m-auto">
              <EmptyHeader>
                <EmptyMedia variant="icon">
                  <ProviderIcon agent={session.agent} provider={session.provider} className="size-5" />
                </EmptyMedia>
                <EmptyTitle>{trusted ? folderName(cwd) || session.name : "Trust this folder?"}</EmptyTitle>
                <EmptyDescription className="wrap-anywhere">
                  {trusted
                    ? "Describe a change or ask about this folder"
                    : `Agents can run hooks and other code from ${cwd} as soon as they start.`}
                </EmptyDescription>
              </EmptyHeader>
              {trusted ? null : <Button onClick={onTrust}>Trust and start</Button>}
            </Empty>
          )}
          {items.map((item) => (
            <ChatRow
              key={item.key}
              item={item}
              live={
                working &&
                ((item.kind === "thinking" && item === last) || (item.kind === "tool" && item.status === "running"))
              }
              sessionId={sessionId}
              rootId={rootId}
              cwd={cwd}
              onOpenFile={onOpenFile}
            />
          ))}
          {handlers.starting || (working && last?.kind === "user") ? (
            <p className="flex items-center gap-2 text-sm text-muted-foreground">
              <Spinner aria-hidden="true" className="size-3.5" />
              {working ? "Working..." : "Starting..."}
            </p>
          ) : null}
        </div>
      </ScrollArea>
      {trusted ? (
        <ChatComposer session={session} active={active} chat={chat} onSend={pinToBottom} {...handlers} />
      ) : null}
    </section>
  );
});
