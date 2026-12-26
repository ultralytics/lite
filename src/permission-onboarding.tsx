// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { BatteryMedium, Circle, CircleCheck, Folder, SquareTerminal, Wifi } from "lucide-react";
import { useEffect, useState } from "react";

import { UltralyticsLogomark } from "@/brand-icons";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import type { Theme } from "@/theme";
import type { PermissionKind, Permissions } from "@/types";

// A two-color wash under three soft glows reads as a blurred photo without the cost of a blur filter.
const wash = (top: string, bottom: string, left: string, right: string, center: string) =>
  `radial-gradient(circle 170px at 18% 85%, ${left}, transparent),
  radial-gradient(circle 160px at 90% 12%, ${right}, transparent),
  radial-gradient(circle 110px at 52% 45%, ${center}, transparent), linear-gradient(135deg, ${top}, ${bottom})`;
const BACKDROPS: Record<PermissionKind, Record<Theme, string>> = {
  fullDiskAccess: {
    light: wash("#e2e7ed", "#d5dce5", "#b4c2d2", "#eef2f6", "#c6d1dd"),
    dark: wash("#1a1f26", "#13171c", "#33414f", "#2a3541", "#222b35"),
  },
  notifications: {
    light: wash("#f8f0dd", "#f1e0bf", "#fcf7ea", "#efc782", "#eed3a2"),
    dark: wash("#2a2319", "#1c1710", "#40341f", "#614a27", "#4a3920"),
  },
};
const PANEL = "rounded-xl border border-border/80 bg-popover/95 text-popover-foreground shadow-lg";

// The macOS privacy list. Lite's switch turns on when the preview around it is marked ready.
const fullDiskScene = (
  <div className={cn(PANEL, "relative mx-auto mt-11 w-[200px] p-3")}>
    <div className="absolute -top-[18px] -right-3.5 flex -space-x-1.5">
      <Folder className={cn(PANEL, "size-[30px] rounded-lg p-1.5 text-muted-foreground shadow-md")} />
      <SquareTerminal className={cn(PANEL, "size-[30px] rounded-lg p-1.5 text-muted-foreground shadow-md")} />
    </div>
    <p className="text-[10.5px] leading-none font-semibold">Full Disk Access</p>
    <div className="mt-2.5 flex h-9 items-center gap-2 rounded-lg bg-muted px-2.5">
      <UltralyticsLogomark className="size-4" />
      <span className="flex-1 text-[10.5px] font-medium">Lite</span>
      <span className="flex h-3.5 w-6 rounded-full bg-foreground/20 p-[1.5px] transition-colors duration-300 before:size-[11px] before:rounded-full before:bg-white before:shadow-sm before:transition-[translate] before:duration-300 group-data-[ready=true]:bg-success group-data-[ready=true]:before:translate-x-2.5 motion-reduce:transition-none motion-reduce:before:transition-none" />
    </div>
  </div>
);

// The banner macOS drops in under the menu bar, with a green dot when the preview is marked ready.
const notificationsScene = (
  <>
    <div className="flex h-[18px] items-center justify-end gap-2 bg-background/45 px-2.5 text-[8.5px] font-medium">
      <Wifi className="size-2.5" />
      <BatteryMedium className="size-3" />
      Thu 10:42
    </div>
    <div className={cn(PANEL, "mx-auto mt-10 flex w-[240px] items-center gap-2.5 p-2.5")}>
      <span className="relative flex size-8 shrink-0 items-center justify-center rounded-lg border border-border/80 bg-background after:absolute after:-top-1 after:-right-1 after:size-2.5 after:rounded-full after:border-2 after:border-popover after:bg-success after:opacity-0 after:transition-opacity after:duration-300 group-data-[ready=true]:after:opacity-100 motion-reduce:after:transition-none">
        <UltralyticsLogomark className="size-[18px]" />
      </span>
      <div className="min-w-0 flex-1 text-[10.5px] leading-[14px]">
        <p className="flex justify-between font-semibold">
          Ready <span className="text-[9px] font-normal text-muted-foreground">now</span>
        </p>
        <p className="truncate text-muted-foreground">Claude Code · ultralytics/lite</p>
      </div>
    </div>
  </>
);

const CARDS = [
  ["fullDiskAccess", "Full Disk Access", "Read Desktop, Documents, and Downloads without prompts.", fullDiskScene],
  ["notifications", "Notifications", "Alert you when a background session finishes.", notificationsScene],
] as const;

type Props = {
  permissions: Permissions;
  theme: Theme;
  onRequest: (kind: PermissionKind) => Promise<void>;
  onRefresh: () => Promise<unknown>;
  onFinish: () => void;
};

export function PermissionOnboarding({ permissions, theme, onRequest, onRefresh, onFinish }: Props) {
  const [opened, setOpened] = useState<PermissionKind | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const denied = permissions.notifications === "denied";
  const allowed = { ...permissions, notifications: permissions.notifications === "authorized" };
  const actions = { fullDiskAccess: "Enable Full Disk Access", notifications: denied ? "Open Settings" : "Allow" };
  const done = allowed.fullDiskAccess && allowed.notifications;
  const later = allowed.fullDiskAccess || allowed.notifications ? "Continue" : "Set up later";
  const waiting = opened !== null && !allowed[opened];

  useEffect(() => {
    if (!waiting) return;
    const id = window.setInterval(() => {
      if (document.visibilityState === "visible") void onRefresh().catch(() => {});
    }, 1500);
    return () => window.clearInterval(id);
  }, [waiting, onRefresh]);

  async function request(kind: PermissionKind) {
    setError("");
    setBusy(true);
    try {
      await onRequest(kind);
      if (kind === "fullDiskAccess" || denied) setOpened(kind);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section
      aria-label="Set up Lite"
      className="fixed inset-0 z-40 flex flex-col overflow-y-auto bg-background px-6 pt-9 pb-8 text-foreground select-none"
    >
      <div data-tauri-drag-region="deep" className="fixed inset-x-0 top-0 z-10 h-9" />
      <div className="my-auto flex w-full flex-col items-center">
        <UltralyticsLogomark className="size-9 shrink-0" />
        <h1 className="mt-3 text-xl font-semibold tracking-tight">Set up Lite</h1>
        <p className="mt-1 text-center text-[13px] text-muted-foreground">
          Allow macOS permissions so Lite and your coding agents run uninterrupted.
        </p>
        <div className="mt-6 grid w-full max-w-[600px] grid-cols-1 gap-4 sm:grid-cols-2">
          {CARDS.map(([kind, title, description, scene]) => {
            const ready = allowed[kind];
            return (
              <div key={kind} data-ready={ready} className="group flex flex-col rounded-2xl border bg-card/50 p-3.5">
                <div
                  aria-hidden="true"
                  className="relative h-[156px] w-full overflow-hidden rounded-xl border border-border/80"
                  style={{ background: BACKDROPS[kind][theme] }}
                >
                  {scene}
                </div>
                <div className="mt-3 flex items-center justify-between">
                  <h2 className="text-sm font-semibold">{title}</h2>
                  <Badge variant="outline" render={<output />} className={cn(!ready && "[&>svg]:size-2.5!")}>
                    {ready ? <CircleCheck className="text-success" /> : <Circle className="text-muted-foreground" />}
                    {ready ? "Allowed" : "Not allowed"}
                  </Badge>
                </div>
                <p className="mt-1 mb-3 text-xs text-pretty text-muted-foreground">{description}</p>
                <Button
                  size="sm"
                  variant={ready ? "outline" : "default"}
                  className="mt-auto w-full"
                  disabled={ready || busy}
                  onClick={() => void request(kind)}
                >
                  {ready ? "Allowed" : actions[kind]}
                </Button>
              </div>
            );
          })}
        </div>
        <p
          role={error ? "alert" : "status"}
          className={cn("mt-3 min-h-4 text-center text-xs", error ? "text-destructive" : "text-muted-foreground")}
        >
          {error ||
            (waiting && opened === "fullDiskAccess"
              ? "Turn on Lite in System Settings (or add with +), then reopen if prompted."
              : null)}
        </p>
        <Button variant={done ? "default" : "ghost"} size={done ? "lg" : "sm"} className="mt-3" onClick={onFinish}>
          {done ? "Get Started" : later}
        </Button>
      </div>
    </section>
  );
}
