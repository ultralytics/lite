// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { BatteryMedium, Circle, CircleCheck, Folder, SquareTerminal, Wifi } from "lucide-react";
import { useState } from "react";

import { UltralyticsLogomark } from "@/brand-icons";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { Switch } from "@/components/ui/switch";
import { cn, including, without } from "@/lib/utils";
import type { PermissionKind, Permissions } from "@/types";

// One theme color, tinted into the background under three soft glows, reads as a blurred photo without the cost of a
// blur filter.
const wash = (color: string) => {
  const tint = (percent: number) => `color-mix(in oklab, ${color} ${percent}%, var(--background))`;
  return `radial-gradient(circle 170px at 18% 85%, ${tint(30)}, transparent),
  radial-gradient(circle 160px at 90% 12%, ${tint(40)}, transparent),
  radial-gradient(circle 110px at 52% 45%, ${tint(24)}, transparent), linear-gradient(135deg, ${tint(12)}, ${tint(20)})`;
};
const PANEL = "rounded-xl border border-border/80 bg-popover/95 text-popover-foreground shadow-lg";

// The macOS privacy list. Lite's switch turns on once access is allowed.
const fullDiskScene = (ready: boolean) => (
  <div className={cn(PANEL, "relative mx-auto mt-11 w-[200px] p-3")}>
    <div className="absolute -top-[18px] -right-3.5 flex -space-x-1.5">
      <Folder className={cn(PANEL, "size-[30px] rounded-lg p-1.5 text-muted-foreground shadow-md")} />
      <SquareTerminal className={cn(PANEL, "size-[30px] rounded-lg p-1.5 text-muted-foreground shadow-md")} />
    </div>
    <p className="text-[10.5px] leading-none font-semibold">Full Disk Access</p>
    <div className="mt-2.5 flex h-9 items-center gap-2 rounded-lg bg-muted px-2.5">
      <UltralyticsLogomark className="size-4" />
      <span className="flex-1 text-[10.5px] font-medium">Lite</span>
      <Switch size="sm" checked={ready} className="data-checked:bg-success" />
    </div>
  </div>
);

// The banner macOS drops in under the menu bar, with a green dot once alerts are allowed.
const notificationsScene = (ready: boolean) => (
  <>
    <div className="flex h-[18px] items-center justify-end gap-2 bg-background/45 px-2.5 text-[8.5px] font-medium">
      <Wifi className="size-2.5" />
      <BatteryMedium className="size-3" />
      Thu 10:42
    </div>
    <div className={cn(PANEL, "mx-auto mt-10 flex w-[240px] items-center gap-2.5 p-2.5")}>
      <span className="relative flex size-8 shrink-0 items-center justify-center rounded-lg border border-border/80 bg-background">
        <UltralyticsLogomark className="size-[18px]" />
        <span
          className={cn(
            "absolute -top-1 -right-1 size-2.5 rounded-full border-2 border-popover bg-success transition-opacity duration-300 motion-reduce:transition-none",
            !ready && "opacity-0",
          )}
        />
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
  [
    "fullDiskAccess",
    "Full Disk Access",
    "Let Lite and its agents read all your files, Mail and Messages included, without prompts.",
    "var(--color-slate-500)",
    fullDiskScene,
  ],
  [
    "notifications",
    "Notifications",
    "Alert you when a background session finishes.",
    "var(--color-amber-500)",
    notificationsScene,
  ],
] as const;

type Props = {
  permissions: Permissions;
  onRequest: (kind: PermissionKind) => Promise<void>;
  onFinish: () => void;
};

export function PermissionOnboarding({ permissions, onRequest, onFinish }: Props) {
  const [opened, setOpened] = useState<PermissionKind | null>(null);
  const [busy, setBusy] = useState(() => new Set<string>());
  const [error, setError] = useState("");
  const denied = permissions.notifications === "denied";
  const allowed = { ...permissions, notifications: permissions.notifications === "authorized" };
  const actions = { fullDiskAccess: "Enable Full Disk Access", notifications: denied ? "Open Settings" : "Allow" };
  const done = allowed.fullDiskAccess && allowed.notifications;
  const later = allowed.fullDiskAccess || allowed.notifications ? "Continue" : "Set up later";

  async function request(kind: PermissionKind) {
    setError("");
    setBusy((current) => including(current, kind));
    try {
      await onRequest(kind);
      setOpened(kind);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy((current) => without(current, kind));
    }
  }

  return (
    <Dialog open onOpenChange={onFinish}>
      <DialogContent
        showCloseButton={false}
        className="inset-0 h-dvh max-h-none w-full translate-none overflow-y-auto rounded-none bg-background px-6 pt-9 pb-8 text-foreground ring-0 select-none sm:max-w-none"
      >
        <div data-tauri-drag-region="deep" className="fixed inset-x-0 top-0 z-10 h-9" />
        <div className="my-auto flex w-full flex-col items-center">
          <UltralyticsLogomark className="size-9 shrink-0" />
          <DialogTitle className="mt-3 pr-0 text-xl font-semibold tracking-tight">Set up Lite</DialogTitle>
          <DialogDescription className="mt-1 text-center text-[13px]">
            Allow macOS permissions so Lite and your coding agents run uninterrupted.
          </DialogDescription>
          <div className="mt-6 grid w-full max-w-[600px] grid-cols-1 gap-4 sm:grid-cols-2">
            {CARDS.map(([kind, title, description, color, scene]) => {
              const ready = allowed[kind];
              return (
                <div key={kind} className="flex flex-col rounded-2xl border bg-card/50 p-3.5">
                  <div
                    inert
                    className="relative h-[156px] w-full overflow-hidden rounded-xl border border-border/80"
                    style={{ background: wash(color) }}
                  >
                    {scene(ready)}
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
                    disabled={ready || busy.has(kind)}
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
              (opened && !allowed[opened]
                ? opened === "fullDiskAccess"
                  ? "Open Full Disk Access in System Settings, turn on Lite (or add with +), then reopen if prompted."
                  : "Allow notifications for Lite in System Settings."
                : null)}
          </p>
          <Button variant={done ? "default" : "ghost"} size={done ? "lg" : "sm"} className="mt-3" onClick={onFinish}>
            {done ? "Get Started" : later}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
