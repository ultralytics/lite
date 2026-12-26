// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { ArrowUp, Check, ChevronDown, ChevronRight, ImagePlus, Square, Terminal, Wrench, X } from "lucide-react";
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
import {
  type Attachment,
  type ChatItem,
  decideApproval,
  pushed,
  readChat,
  subscribeChat,
  updateChat,
} from "@/chat-store";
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

const MarkdownPreview = lazy(() => import("@/code-preview").then((module) => ({ default: module.MarkdownPreview })));

// The same limit read_image_file applies
const MAX_IMAGE_BYTES = 10_000_000;
const PROVIDERS = Object.values(AUTH_PROVIDERS);
const PROVIDER_OPTIONS = PROVIDERS.map(({ id, agent, provider }) => ({
  value: id,
  label: sessionLabel({ agent, provider }),
  icon: <ProviderIcon agent={agent} provider={provider} />,
}));
const NOOP_SUBSCRIBE = () => () => {};

function ChatImage({ src, alt, rootId, className }: { src: string; alt: string; rootId: string; className: string }) {
  const direct = /^(?:data:|blob:|https?:\/\/)/i.test(src);
  const [loaded, setLoaded] = useState<string>();
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    if (direct) return;
    let active = true;
    let objectUrl: string | undefined;
    void invoke<ArrayBuffer | number[]>("read_image_file", { rootId, path: src })
      .then((bytes) => {
        if (!active) return;
        objectUrl = URL.createObjectURL(
          new Blob([bytes instanceof ArrayBuffer ? bytes : Uint8Array.from(bytes)], {
            type: /\.svg$/i.test(src) ? "image/svg+xml" : "",
          }),
        );
        setLoaded(objectUrl);
      })
      .catch(() => active && setFailed(true));
    return () => {
      active = false;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [direct, rootId, src]);
  if (failed) return <span className="text-xs text-muted-foreground">Could not load {alt}</span>;
  return <img src={direct ? src : loaded} alt={alt} title={alt} decoding="async" className={className} />;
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

const PRE = "max-h-64 overflow-auto rounded-md bg-muted/60 p-2.5 font-mono text-xs whitespace-pre-wrap wrap-anywhere";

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
  switch (item.kind) {
    case "user":
      return (
        <div className="ml-auto flex max-w-[85%] flex-col gap-2 rounded-xl bg-muted/60 px-3 py-2 text-sm">
          {item.images.length ? (
            <div className="flex flex-wrap gap-2">
              {item.images.map(({ src, name }, index) => (
                <img key={index} src={src} alt={name} title={name} decoding="async" className="max-h-40 rounded-md" />
              ))}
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
            onOpenPath={(target) => {
              const [, path, line] = /^(.+?)(?::(\d+)(?::\d+)?)?$/.exec(target) ?? [];
              if (path) onOpenFile({ path, line: line ? Number(line) : undefined });
            }}
          />
        </Suspense>
      );
    case "thinking":
      return (
        <Disclosure className="-ml-2" summary={live ? "Thinking..." : "Thought"}>
          <p className="mt-1 ml-3.5 border-l pl-4 text-sm leading-6 whitespace-pre-wrap text-muted-foreground wrap-anywhere">
            {item.text}
          </p>
        </Disclosure>
      );
    case "tool": {
      const Icon = /^(?:\S*[\\/])?(?:(?:ba|z|fi)?sh|pwsh|powershell|shell|exec|run|command|terminal)\b/i.test(
        item.title,
      )
        ? Terminal
        : Wrench;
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
      return (
        <ChatImage
          src={item.src}
          alt={item.alt || "Generated image"}
          rootId={rootId}
          className="max-h-96 max-w-full self-start rounded-lg"
        />
      );
    case "approval": {
      const answer = (decision: "allow" | "deny") => {
        decideApproval(sessionId, item.key, decision);
        void invoke("chat_approve", { sessionId, requestId: item.requestId, allow: decision === "allow" }).catch(
          (reason) => {
            decideApproval(sessionId, item.key);
            toast.add({ title: "Could not answer the request", description: String(reason), type: "error" });
          },
        );
      };
      return (
        <div className="flex flex-col gap-2 rounded-lg border border-warning/40 bg-warning/10 p-3 text-sm">
          <p className="font-medium wrap-anywhere">{item.title}</p>
          {item.detail ? <pre className={PRE}>{item.detail}</pre> : null}
          <div className="flex items-center justify-end gap-2">
            {item.decision || !live ? (
              <span role="status" className="text-xs text-muted-foreground">
                {item.decision === "allow" ? "Allowed" : item.decision === "deny" ? "Denied" : "Not answered"}
              </span>
            ) : (
              <>
                <Button variant="outline" size="sm" onClick={() => answer("deny")}>
                  Deny
                </Button>
                <Button size="sm" onClick={() => answer("allow")}>
                  Allow
                </Button>
              </>
            )}
          </div>
        </div>
      );
    }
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
  onPick,
  children,
}: {
  label: string;
  value: string;
  options: { value: string; label: string; icon?: ReactNode }[];
  empty?: string;
  onPick: (value: string) => void;
  children: ReactNode;
}) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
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
  ready,
  working,
  models,
  currentModel,
  onSend,
  onSwitchProvider,
  onModelChange,
  onPrompt,
}: {
  session: Session;
  active: boolean;
  ready: boolean;
  working: boolean;
  models: ReturnType<typeof readChat>["models"];
  currentModel: string | null;
  onSend: () => void;
  onSwitchProvider: (agent: Agent, provider?: ModelProvider) => void;
  onModelChange: (model: string, reasoningEffort?: string) => void;
  onPrompt: (text: string) => void;
}) {
  const { id: sessionId, rootId } = session;
  const [draft, setDraft] = useState("");
  const [images, setImages] = useState<Attachment[]>([]);
  const input = useRef<HTMLTextAreaElement>(null);
  const picker = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const focused = document.activeElement;
    if (active && (!focused || focused === document.body || focused.closest("[data-chat-pane]"))) {
      input.current?.focus();
    }
  }, [active]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: the draft is what changes the height being measured
  useLayoutEffect(() => {
    if (!input.current) return;
    input.current.style.height = "auto";
    input.current.style.height = `${input.current.scrollHeight}px`;
  }, [draft]);

  const attach = useCallback((files: File[]) => {
    for (const file of files) {
      if (!file.type.startsWith("image/")) continue;
      if (file.size > MAX_IMAGE_BYTES) {
        toast.add({ title: `${file.name} is larger than 10 MB`, type: "error" });
        continue;
      }
      const reader = new FileReader();
      reader.onload = () => {
        setImages((current) => [...current, { name: file.name, mimeType: file.type, src: String(reader.result) }]);
      };
      reader.readAsDataURL(file);
    }
  }, []);

  // Tauri takes file drops before the page sees them, and reports paths instead of files
  useEffect(() => {
    if (!active) return;
    const dropped = getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (payload.type !== "drop") return;
      for (const path of payload.paths) {
        const extension = /\.(png|jpe?g|gif|webp)$/i.exec(path)?.[1].toLowerCase();
        if (!extension) continue;
        const mimeType = `image/${extension === "jpg" ? "jpeg" : extension}`;
        void invoke<ArrayBuffer | number[]>("read_image_file", { rootId, path })
          .then((bytes) => {
            const raw = bytes instanceof ArrayBuffer ? bytes : Uint8Array.from(bytes);
            attach([new File([raw], folderName(path), { type: mimeType })]);
          })
          .catch((reason) =>
            toast.add({ title: `Could not attach ${folderName(path)}`, description: String(reason), type: "error" }),
          );
      }
    });
    return () => void dropped.then((unlisten) => unlisten());
  }, [active, attach, rootId]);

  const modelId = session.model || currentModel || "";
  const model = models.find((item) => item.id === modelId);
  const chosenEffort =
    session.reasoningEffort && (!model || model.efforts.includes(session.reasoningEffort))
      ? session.reasoningEffort
      : null;
  const effort = chosenEffort ?? model?.defaultEffort ?? "";
  const billing = session.agent === "codex" ? (session.provider ?? "openai") : undefined;
  const text = draft.trim();
  const sendable = Boolean(text || images.length);

  const send = () => {
    if (working || !ready || !sendable) return;
    const sentDraft = draft;
    const sentImages = images;
    let optimisticKey: number | undefined;
    onSend();
    updateChat(sessionId, (chat) => {
      const next = pushed(chat.items, { kind: "user", text, images: sentImages });
      optimisticKey = next[next.length - 1]?.key;
      return { working: true, items: next };
    });
    setDraft("");
    setImages([]);
    void invoke("chat_send", {
      sessionId,
      text,
      images: sentImages.map(({ name, mimeType, src }) => ({
        name,
        mimeType,
        dataBase64: src.slice(src.indexOf(",") + 1),
      })),
      model: session.model || null,
      reasoningEffort: chosenEffort,
    })
      .then(() => {
        if (text) onPrompt(text);
      })
      .catch((reason) => {
        updateChat(sessionId, (chat) => ({
          working: false,
          items: pushed(
            chat.items.filter((item) => item.key !== optimisticKey),
            { kind: "error", text: String(reason) },
          ),
        }));
        setDraft((current) => current || sentDraft);
        setImages((current) => (current.length ? current : sentImages));
      });
  };

  return (
    <div className="mx-auto w-full max-w-3xl px-4 pb-4">
      <div className="rounded-xl border bg-card/60 p-2 transition-colors focus-within:border-ring">
        {images.length ? (
          <ul className="flex flex-wrap gap-2 pb-2">
            {images.map((image, index) => (
              <li key={index} className="flex max-w-52 items-center gap-1.5 rounded-md bg-muted/60 p-1 text-xs">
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
                  onClick={() => setImages((current) => current.filter((item) => item !== image))}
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
          placeholder={`Message ${sessionLabel(session)}`}
          className="block max-h-48 min-h-9 w-full resize-none bg-transparent px-2 py-1.5 text-sm leading-6 outline-none placeholder:text-muted-foreground"
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={(event) => {
            if (event.key !== "Enter" || event.shiftKey || event.nativeEvent.isComposing || event.keyCode === 229)
              return;
            event.preventDefault();
            send();
          }}
          onPaste={(event) => {
            if (event.clipboardData.getData("text/plain") || !event.clipboardData.files.length) return;
            event.preventDefault();
            attach(Array.from(event.clipboardData.files));
          }}
        />
        <div className="flex items-center gap-1 pt-1">
          <Picker
            label="Provider"
            value={PROVIDERS.find((entry) => entry.agent === session.agent && entry.provider === billing)?.id ?? ""}
            options={PROVIDER_OPTIONS}
            onPick={(id) => {
              const entry = PROVIDERS.find((item) => item.id === id);
              if (entry) onSwitchProvider(entry.agent, entry.provider);
            }}
          >
            <ProviderIcon agent={session.agent} provider={session.provider} className="size-3.5" />
            <span className="truncate">{sessionLabel({ agent: session.agent, provider: session.provider })}</span>
          </Picker>
          <Picker
            label="Model"
            value={modelId}
            options={models.map((item) => ({ value: item.id, label: item.label }))}
            empty={ready ? "No models reported" : "Models load with the session"}
            onPick={(id) => {
              const next = models.find((item) => item.id === id);
              const kept = next?.efforts.find((item) => item === chosenEffort);
              onModelChange(id, kept ?? next?.defaultEffort ?? undefined);
            }}
          >
            <span className="truncate">{model?.label || modelId || "Default"}</span>
          </Picker>
          {model?.efforts.length ? (
            <Picker
              label="Reasoning effort"
              value={effort}
              options={model.efforts.map((item) => ({ value: item, label: item }))}
              onPick={(next) => onModelChange(modelId, next)}
            >
              <span className="truncate">{effort || "Effort"}</span>
            </Picker>
          ) : null}
          <input
            ref={picker}
            type="file"
            accept="image/*"
            multiple
            hidden
            onChange={(event) => {
              attach(Array.from(event.target.files ?? []));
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
                void invoke("chat_cancel", { sessionId }).catch((reason) =>
                  toast.add({ title: "Could not stop the response", description: String(reason), type: "error" }),
                )
              }
            >
              <Square className="size-3 fill-current" />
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
  onOpenFile,
  onSwitchProvider,
  onModelChange,
  onPrompt,
}: {
  session: Session;
  active: boolean;
  onOpenFile: (file: { path: string; line?: number }) => void;
  onSwitchProvider: (agent: Agent, provider?: ModelProvider) => void;
  onModelChange: (model: string, reasoningEffort?: string) => void;
  onPrompt: (text: string) => void;
}) {
  const { id: sessionId, rootId, cwd } = session;
  const subscribe = useCallback(
    (listener: () => void) => (active ? subscribeChat(sessionId, listener) : NOOP_SUBSCRIBE()),
    [active, sessionId],
  );
  const { items, models, currentModel, ready, working } = useSyncExternalStore(subscribe, () => readChat(sessionId));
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
                <EmptyTitle>{folderName(cwd) || session.name}</EmptyTitle>
                <EmptyDescription>Describe a change or ask about this folder</EmptyDescription>
              </EmptyHeader>
            </Empty>
          )}
          {items.map((item) => (
            <ChatRow
              key={item.key}
              item={item}
              live={
                working &&
                ((item.kind === "thinking" && item === last) ||
                  (item.kind === "tool" && item.status === "running") ||
                  (item.kind === "approval" && !item.decision))
              }
              sessionId={sessionId}
              rootId={rootId}
              cwd={cwd}
              onOpenFile={onOpenFile}
            />
          ))}
          {working && last?.kind === "user" ? (
            <p className="flex items-center gap-2 text-sm text-muted-foreground">
              <Spinner aria-hidden="true" className="size-3.5" />
              Working...
            </p>
          ) : null}
        </div>
      </ScrollArea>
      <ChatComposer
        session={session}
        active={active}
        ready={ready}
        working={working}
        models={models}
        currentModel={currentModel}
        onSend={pinToBottom}
        onSwitchProvider={onSwitchProvider}
        onModelChange={onModelChange}
        onPrompt={onPrompt}
      />
    </section>
  );
});
