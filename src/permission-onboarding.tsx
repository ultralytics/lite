// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { BatteryMedium, ChevronLeft, Circle, CircleCheck, Folder, Moon, SquareTerminal, Sun, Wifi } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import { UltralyticsLogomark } from "@/brand-icons";
import { Badge } from "@/components/ui/badge";
import { ActionIconButton, Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import type { Theme } from "@/theme";
import type { PermissionKind, PermissionState, PermissionStatus } from "@/types";

const STEPS: Record<PermissionKind, { title: string; subtitle: string; shortName: string }> = {
  fullDiskAccess: {
    title: "Access project folders",
    subtitle: "Let Lite and your coding agents read Desktop, Documents, and Downloads without repeated prompts.",
    shortName: "Full Disk Access",
  },
  notifications: {
    title: "Know when agents finish",
    subtitle: "Get a macOS alert when a background session is ready so you can jump straight back in.",
    shortName: "Notifications",
  },
};

// A two-color wash under three soft glows reads as a blurred photo without the cost of a blur filter.
const wash = (top: string, bottom: string, glows: [string, string, string]) =>
  [
    `radial-gradient(circle 170px at 18% 85%, ${glows[0]}, transparent)`,
    `radial-gradient(circle 160px at 90% 12%, ${glows[1]}, transparent)`,
    `radial-gradient(circle 110px at 52% 45%, ${glows[2]}, transparent)`,
    `linear-gradient(135deg, ${top}, ${bottom})`,
  ].join(", ");

const BACKDROPS: Record<PermissionKind, Record<Theme, string>> = {
  fullDiskAccess: {
    light: wash("#e2e7ed", "#d5dce5", ["#b4c2d2", "#eef2f6", "#c6d1dd"]),
    dark: wash("#1a1f26", "#13171c", ["#33414f", "#2a3541", "#222b35"]),
  },
  notifications: {
    light: wash("#f8f0dd", "#f1e0bf", ["#fcf7ea", "#efc782", "#eed3a2"]),
    dark: wash("#2a2319", "#1c1710", ["#40341f", "#614a27", "#4a3920"]),
  },
};

const PANEL = "rounded-xl border border-border/80 bg-popover/95 text-popover-foreground shadow-lg";

// The macOS privacy list with Lite's switch, which turns on once access is allowed.
function FullDiskAccessScene({ ready }: { ready: boolean }) {
  return (
    <div className="flex h-full items-center justify-center pt-4">
      <div className={cn(PANEL, "relative w-[200px] p-3")}>
        <div className="absolute -top-[18px] -right-3.5 flex -space-x-1.5">
          {[Folder, SquareTerminal].map((Icon, index) => (
            <span
              key={index}
              className={cn(PANEL, "flex size-[30px] items-center justify-center rounded-lg shadow-md")}
            >
              <Icon className="size-4 text-muted-foreground" />
            </span>
          ))}
        </div>
        <p className="text-[10.5px] leading-none font-semibold">Full Disk Access</p>
        <div className="mt-2.5 flex h-9 items-center gap-2 rounded-lg bg-muted px-2.5">
          <UltralyticsLogomark className="size-4" />
          <span className="flex-1 text-[10.5px] font-medium">Lite</span>
          <span
            className={cn(
              "flex h-3.5 w-6 rounded-full p-[1.5px] transition-colors duration-300 motion-reduce:transition-none",
              ready ? "bg-success" : "bg-foreground/20",
            )}
          >
            <span
              className={cn(
                "size-[11px] rounded-full bg-white shadow-sm transition-[translate] duration-300 motion-reduce:transition-none",
                ready && "translate-x-2.5",
              )}
            />
          </span>
        </div>
      </div>
    </div>
  );
}

// The banner macOS drops in under the menu bar when a session is ready.
function NotificationsScene({ ready }: { ready: boolean }) {
  return (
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
}

type OnboardingProps = {
  statuses: PermissionStatus[];
  step: PermissionKind;
  theme: Theme;
  onToggleTheme: () => void;
  onStepChange: (step: PermissionKind) => void;
  onRequest: (kind: PermissionKind) => Promise<PermissionState>;
  onRefresh: () => Promise<PermissionStatus[]>;
  onRevealApp: () => Promise<void>;
  onFinish: () => void;
};

function primaryActionLabel(step: PermissionKind, state: PermissionState | undefined, next: PermissionKind | null) {
  if (state === "authorized") return next ? "Continue" : "Get Started";
  if (step === "fullDiskAccess") return "Enable Full Disk Access";
  return state === "denied" ? "Open Settings" : "Allow";
}

// One permission: what it does, a miniature of it, its status and one action. Keyed by its kind, so what was
// clicked or went wrong on one step never follows the user to another.
function PermissionStep({
  step,
  state,
  next,
  theme,
  onStepChange,
  onRequest,
  onRefresh,
  onRevealApp,
  onFinish,
}: Omit<OnboardingProps, "statuses" | "onToggleTheme"> & {
  state: PermissionState | undefined;
  next: PermissionKind | null;
}) {
  const [busy, setBusy] = useState(false);
  const [openedSettings, setOpenedSettings] = useState(false);
  const [error, setError] = useState("");
  const heading = useRef<HTMLHeadingElement>(null);
  const ready = state === "authorized";
  const waiting = openedSettings && !ready;
  const Scene = step === "fullDiskAccess" ? FullDiskAccessScene : NotificationsScene;
  const advance = () => (next ? onStepChange(next) : onFinish());

  // Each step opens on its title, which screen readers then announce.
  useEffect(() => heading.current?.focus(), []);

  // System Settings can sit beside Lite without taking focus back, so poll only while visible and waiting for a grant.
  useEffect(() => {
    if (!waiting) return;
    let active = true;
    let timer = 0;
    const poll = () => {
      window.clearTimeout(timer);
      if (document.visibilityState !== "visible") return;
      timer = window.setTimeout(() => {
        if (document.visibilityState !== "visible") return;
        void onRefresh()
          .catch(() => {})
          .finally(() => {
            if (active) poll();
          });
      }, 1500);
    };
    poll();
    document.addEventListener("visibilitychange", poll);
    return () => {
      active = false;
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", poll);
    };
  }, [waiting, onRefresh]);

  async function act() {
    if (ready) return advance();
    setError("");
    setBusy(true);
    try {
      await onRequest(step);
      setOpenedSettings(step === "fullDiskAccess" || state === "denied");
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex w-full max-w-[380px] flex-col items-center text-center">
      <h1
        ref={heading}
        tabIndex={-1}
        className="text-[21px] leading-7 font-semibold tracking-[-0.02em] text-foreground outline-none"
      >
        {STEPS[step].title}
      </h1>
      <p className="mt-1.5 max-w-[340px] text-[13px] text-balance text-muted-foreground">{STEPS[step].subtitle}</p>
      <div
        aria-hidden="true"
        className="relative mt-6 h-[184px] w-[280px] shrink-0 overflow-hidden rounded-2xl border border-border/80 text-left shadow-md select-none"
        style={{ background: BACKDROPS[step][theme] }}
      >
        <Scene ready={ready} />
      </div>
      <Badge
        variant="outline"
        render={<output />}
        className={cn("mt-[18px] h-7 gap-1.5 bg-muted/70 px-3", !ready && "[&>svg]:size-2.5!")}
      >
        {ready ? <CircleCheck className="text-success" /> : <Circle className="text-muted-foreground" />}
        {ready ? "Allowed" : "Not allowed"}
      </Badge>
      <Button
        data-onboarding-primary
        size="lg"
        className="mt-4 h-[38px] w-[260px] text-[13.5px] font-semibold"
        disabled={busy}
        onClick={() => void act()}
      >
        {primaryActionLabel(step, state, next)}
      </Button>
      {/* This row keeps its height in every state, so a grant never moves what is above it. */}
      <div className="mt-2.5 flex min-h-7 flex-wrap items-center justify-center gap-1 text-muted-foreground">
        <Button
          variant="ghost"
          size="sm"
          className="font-normal disabled:opacity-0"
          disabled={ready}
          aria-hidden={ready}
          tabIndex={ready ? -1 : undefined}
          onClick={advance}
        >
          Set up later
        </Button>
        {waiting && step === "fullDiskAccess" ? (
          <Button
            variant="ghost"
            size="sm"
            className="font-normal"
            onClick={() => {
              setError("");
              void onRevealApp().catch((reason) => setError(String(reason)));
            }}
          >
            Show Lite in Finder
          </Button>
        ) : null}
      </div>
      <p role="alert" className="mt-1 min-h-4 text-xs text-destructive">
        {error}
      </p>
    </div>
  );
}

export function PermissionOnboarding({ statuses, onToggleTheme, ...props }: OnboardingProps) {
  const { step, theme, onStepChange } = props;
  const index = statuses.findIndex(({ kind }) => kind === step);
  const state = statuses[index]?.state;
  const previous = statuses[index - 1]?.kind ?? null;
  const next = statuses[index + 1]?.kind ?? null;

  return (
    <section
      aria-label="Set up Lite"
      className="fixed inset-0 z-40 flex flex-col bg-background text-foreground select-none"
      onKeyDown={(event) => {
        if (
          event.key !== "Enter" ||
          event.repeat ||
          event.defaultPrevented ||
          event.nativeEvent.isComposing ||
          event.metaKey ||
          event.ctrlKey ||
          event.altKey ||
          event.shiftKey
        )
          return;
        if (event.target instanceof Element && event.target.closest("button")) return;
        event.currentTarget.querySelector<HTMLButtonElement>("[data-onboarding-primary]")?.click();
      }}
    >
      <header
        data-tauri-drag-region="deep"
        className="flex h-9 shrink-0 items-center justify-between px-3 in-data-[titlebar=overlay]:pl-[86px]"
      >
        <div>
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
        </div>
        <ActionIconButton
          size="icon-sm"
          className="relative"
          tooltip={theme === "dark" ? "Light mode" : "Dark mode"}
          aria-label={theme === "dark" ? "Switch to light mode" : "Switch to dark mode"}
          onClick={onToggleTheme}
        >
          <Sun className="size-4 rotate-0 scale-100 transition-transform motion-reduce:transition-none dark:-rotate-90 dark:scale-0" />
          <Moon className="absolute size-4 rotate-90 scale-0 transition-transform motion-reduce:transition-none dark:rotate-0 dark:scale-100" />
        </ActionIconButton>
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain">
        <div className="flex min-h-full items-center justify-center px-6 py-8">
          <PermissionStep key={step} state={state} next={next} {...props} />
        </div>
      </div>
      {statuses.length > 1 ? (
        <nav aria-label="Setup steps" className="flex shrink-0 justify-center pb-4">
          {statuses.map(({ kind }, at) => (
            <button
              key={kind}
              type="button"
              aria-label={`Step ${at + 1} of ${statuses.length}, ${STEPS[kind].shortName}`}
              aria-current={kind === step ? "step" : undefined}
              className="flex size-6 items-center justify-center rounded-full outline-none hover:bg-foreground/5 focus-visible:ring-2 focus-visible:ring-ring"
              onClick={() => onStepChange(kind)}
            >
              <span
                className={cn(
                  "h-[7px] rounded-full transition-[width,background-color] duration-200 motion-reduce:transition-none",
                  at === index ? "w-3.5 bg-foreground" : "w-[7px]",
                  at < index && "bg-muted-foreground",
                  at > index && "border-[1.5px] border-muted-foreground/75",
                )}
              />
            </button>
          ))}
        </nav>
      ) : null}
    </section>
  );
}
