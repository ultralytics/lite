// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { Bell, ChevronLeft, Circle, CircleCheck, Folder } from "lucide-react";
import { useEffect, useState } from "react";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import type { PermissionKind, Permissions } from "@/types";

const ORDER: PermissionKind[] = ["fullDiskAccess", "notifications"];

const COPY: Record<PermissionKind, { title: string; subtitle: string; label: string }> = {
  fullDiskAccess: {
    title: "Access project folders",
    subtitle: "Let Lite and your coding agents read protected folders without repeated prompts.",
    label: "Full Disk Access",
  },
  notifications: {
    title: "Know when agents finish",
    subtitle: "Get a macOS alert when a background session is ready.",
    label: "Notifications",
  },
};

type Props = {
  permissions: Permissions;
  step: PermissionKind;
  onStepChange: (step: PermissionKind) => void;
  onRequest: (kind: PermissionKind) => Promise<void>;
  onRefresh: () => Promise<void>;
  onFinish: () => void;
};

function PermissionStep({ permissions, step, onStepChange, onRequest, onRefresh, onFinish }: Props) {
  const [busy, setBusy] = useState(false);
  const [openedSettings, setOpenedSettings] = useState(false);
  const [error, setError] = useState("");
  const ready = step === "fullDiskAccess" ? permissions.fullDiskAccess : permissions.notifications === "authorized";
  const denied = step === "notifications" && permissions.notifications === "denied";
  const waiting = openedSettings && !ready;
  const next = ORDER[ORDER.indexOf(step) + 1] ?? null;
  const advance = () => (next ? onStepChange(next) : onFinish());
  const Icon = step === "fullDiskAccess" ? Folder : Bell;

  useEffect(() => {
    if (!waiting) return;
    const id = window.setInterval(() => {
      if (document.visibilityState === "visible") void onRefresh().catch(() => {});
    }, 1500);
    return () => window.clearInterval(id);
  }, [waiting, onRefresh]);

  async function act() {
    if (ready) return advance();
    setError("");
    setBusy(true);
    try {
      await onRequest(step);
      setOpenedSettings(step === "fullDiskAccess" || denied);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }

  let label = "Allow";
  if (ready) label = next ? "Continue" : "Get Started";
  else if (step === "fullDiskAccess") label = "Enable Full Disk Access";
  else if (denied) label = "Open Settings";

  return (
    <div className="flex w-full max-w-[380px] flex-col items-center text-center">
      <div
        aria-hidden="true"
        className="relative mb-5 flex size-14 items-center justify-center rounded-2xl border bg-muted/50"
      >
        <Icon className="size-6 text-foreground" />
        <span
          className={cn(
            "absolute -top-1 -right-1 size-3 rounded-full border-2 border-background bg-success transition-opacity motion-reduce:transition-none",
            !ready && "opacity-0",
          )}
        />
      </div>
      <h1 className="text-xl font-semibold tracking-tight text-foreground">{COPY[step].title}</h1>
      <p className="mt-1.5 max-w-[320px] text-sm text-balance text-muted-foreground">{COPY[step].subtitle}</p>
      <Badge
        variant="outline"
        render={<output />}
        className={cn("mt-5 h-7 gap-1.5 bg-muted/60 px-3", !ready && "[&>svg]:size-2.5!")}
      >
        {ready ? <CircleCheck className="text-success" /> : <Circle className="text-muted-foreground" />}
        {ready ? "Allowed" : "Not allowed"}
      </Badge>
      <Button autoFocus size="lg" className="mt-4 w-[260px]" disabled={busy} onClick={() => void act()}>
        {label}
      </Button>
      <Button
        variant="ghost"
        size="sm"
        className="mt-2 font-normal text-muted-foreground disabled:opacity-0"
        disabled={ready}
        aria-hidden={ready}
        onClick={advance}
      >
        Set up later
      </Button>
      <div className="mt-1 min-h-8 text-xs">
        {error ? (
          <p role="alert" className="text-destructive">
            {error}
          </p>
        ) : waiting && step === "fullDiskAccess" ? (
          <p className="max-w-[300px] text-muted-foreground">
            In System Settings, turn on Lite (or click + to add it from Applications), then reopen Lite if prompted.
          </p>
        ) : null}
      </div>
    </div>
  );
}

export function PermissionOnboarding(props: Props) {
  const { step, onStepChange } = props;
  const index = ORDER.indexOf(step);
  const previous = ORDER[index - 1] ?? null;

  return (
    <section
      aria-label="Set up Lite"
      className="fixed inset-0 z-40 flex flex-col bg-background text-foreground select-none"
    >
      <header
        data-tauri-drag-region="deep"
        className="flex h-9 shrink-0 items-center px-3 in-data-[titlebar=overlay]:pl-[86px]"
      >
        {previous ? (
          <Button
            variant="outline"
            size="sm"
            className="rounded-full pr-3 pl-2 text-muted-foreground"
            onClick={() => onStepChange(previous)}
          >
            <ChevronLeft />
            Back
          </Button>
        ) : null}
      </header>
      <div className="flex min-h-0 flex-1 items-center justify-center overflow-y-auto px-6 py-8">
        <PermissionStep key={step} {...props} />
      </div>
      <nav aria-label="Setup steps" className="flex shrink-0 justify-center pb-4">
        {ORDER.map((kind, at) => (
          <button
            key={kind}
            type="button"
            aria-label={`Step ${at + 1} of ${ORDER.length}, ${COPY[kind].label}`}
            aria-current={kind === step ? "step" : undefined}
            className="flex size-6 items-center justify-center rounded-full outline-none hover:bg-foreground/5 focus-visible:ring-2 focus-visible:ring-ring"
            onClick={() => onStepChange(kind)}
          >
            <span
              className={cn(
                "h-[7px] rounded-full transition-[width,background-color] motion-reduce:transition-none",
                at === index ? "w-3.5 bg-foreground" : "w-[7px]",
                at < index && "bg-muted-foreground",
                at > index && "border-[1.5px] border-muted-foreground/75",
              )}
            />
          </button>
        ))}
      </nav>
    </section>
  );
}
