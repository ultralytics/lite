// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { invoke } from "@tauri-apps/api/core";
import { ChevronRight, Cpu, HardDrive, MemoryStick, Network, RefreshCw } from "lucide-react";
import { type FocusEvent, type ReactNode, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";

import { ProviderIcon } from "@/brand-icons";
import { ActionIconButton } from "@/components/ui/button";
import {
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Empty, EmptyDescription, EmptyHeader } from "@/components/ui/empty";
import { Meter } from "@/components/ui/progress";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Spinner } from "@/components/ui/spinner";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";
import type { Session } from "@/types";

// Every optional field arrives from Serde as null, never as a missing key.
interface Connections {
  established: number;
  pending: number;
  total: number;
}

interface ResourceLoad {
  cpu: number;
  memory: number;
  diskRead: number;
  diskWritten: number;
  received: number | null;
  sent: number | null;
  connections: Connections | null;
}

interface ProcessLoad extends ResourceLoad {
  pid: number;
  command: string;
}

export interface SessionLoad extends ResourceLoad {
  id: string;
  processes: ProcessLoad[];
}

interface ActivitySnapshot {
  host: ResourceLoad;
  hostName: string | null;
  osVersion: string | null;
  uptime: number;
  cpuModel: string | null;
  cpuCount: number;
  memoryTotal: number;
  diskTotal: number | null;
  diskAvailable: number | null;
  sessions: SessionLoad[];
}

export type ActivityResource = "cpu" | "memory" | "disk" | "network";

const RESOURCE_LABEL: Record<ActivityResource, string> = {
  cpu: "CPU",
  memory: "memory",
  disk: "disk",
  network: "network",
};

interface ActivityState {
  snapshot: ActivitySnapshot | undefined;
  error: string;
  resource: ActivityResource;
}

const listeners = new Set<() => void>();
// Each active subscriber registers its preferred poll interval (ms); the shortest active interval wins.
const subscribers = new Map<symbol, number>();

let state: ActivityState = { snapshot: undefined, error: "", resource: "cpu" };
let lastSampleAt = 0;
let timer = 0;
let inFlight = false;
let listeningVisibility = false;

function emit() {
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function getSnapshot() {
  return state;
}

function currentInterval() {
  let min = Number.POSITIVE_INFINITY;
  for (const ms of subscribers.values()) {
    if (ms < min) min = ms;
  }
  return min;
}

function clearPollTimer() {
  if (timer) {
    window.clearTimeout(timer);
    timer = 0;
  }
}

function scheduleNext() {
  clearPollTimer();
  if (!subscribers.size || document.hidden || inFlight) return;
  const interval = currentInterval();
  const age = Date.now() - lastSampleAt;
  const delay = lastSampleAt && age < interval ? interval - age : 0;
  if (delay <= 0) void pollNow();
  else timer = window.setTimeout(() => void pollNow(), delay);
}

async function pollNow() {
  clearPollTimer();
  if (!subscribers.size || document.hidden || inFlight) return;
  inFlight = true;
  try {
    const next = await invoke<ActivitySnapshot>("read_activity");
    lastSampleAt = Date.now();
    state = { ...state, snapshot: next, error: "" };
    emit();
  } catch (reason) {
    state = { ...state, error: String(reason) };
    emit();
  } finally {
    inFlight = false;
    if (subscribers.size && !document.hidden) {
      timer = window.setTimeout(() => void pollNow(), currentInterval());
    }
  }
}

function handleVisibility() {
  if (document.hidden) clearPollTimer();
  else scheduleNext();
}

function syncVisibilityListener() {
  if (subscribers.size && !listeningVisibility) {
    document.addEventListener("visibilitychange", handleVisibility);
    listeningVisibility = true;
  } else if (!subscribers.size && listeningVisibility) {
    document.removeEventListener("visibilitychange", handleVisibility);
    listeningVisibility = false;
    clearPollTimer();
  }
}

function setActivityResource(next: ActivityResource) {
  if (state.resource === next) return;
  state = { ...state, resource: next };
  emit();
}

export function refreshActivity() {
  lastSampleAt = 0;
  if (subscribers.size) void pollNow();
}

// Subscribe to live host and per-session activity. Zero subscribers means zero polling.
export function useActivity(enabled: boolean, intervalMs = 3000) {
  const current = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
  useEffect(() => {
    if (!enabled) return;
    const token = Symbol();
    subscribers.set(token, intervalMs);
    syncVisibilityListener();
    scheduleNext();
    return () => {
      subscribers.delete(token);
      syncVisibilityListener();
    };
  }, [enabled, intervalMs]);
  return current;
}

// Freeze a live-sorted list while hovered or keyboard-focused so rows do not jump under the cursor.
export function useFrozenOrder(key: string, liveIds: string[], enabled = true) {
  const [frozen, setFrozen] = useState<{ key: string; ids: string[] } | null>(null);
  const ref = useRef<HTMLFieldSetElement>(null);
  const order = enabled && frozen?.key === key ? frozen.ids : null;

  const freeze = () => {
    if (enabled && !order && liveIds.length > 1) setFrozen({ key, ids: liveIds });
  };
  const clear = () => setFrozen(null);

  return {
    ref,
    order,
    clear,
    handlers: {
      onPointerEnter: freeze,
      onPointerLeave: () => {
        if (!ref.current?.contains(document.activeElement)) clear();
      },
      onFocus: freeze,
      onBlur: (event: FocusEvent<HTMLFieldSetElement>) => {
        if (!ref.current?.contains(event.relatedTarget as Node | null)) clear();
      },
    },
  };
}

export function applyFrozenOrder<T>(items: T[], getId: (item: T) => string, order: string[] | null): T[] {
  if (!order) return items;
  const rank = new Map(order.map((id, index) => [id, index]));
  return [...items].sort(
    (left, right) =>
      (rank.get(getId(left)) ?? Number.MAX_SAFE_INTEGER) - (rank.get(getId(right)) ?? Number.MAX_SAFE_INTEGER),
  );
}

function formatAmount(value: number, divisor: number) {
  const scaled = value / divisor;
  return scaled < 10 ? scaled.toFixed(1) : Math.round(scaled).toString();
}

function formatBytes(bytes: number, base: 1000 | 1024 = 1024) {
  const kb = base;
  const mb = kb * base;
  const gb = mb * base;
  const tb = gb * base;
  if (bytes < kb) return `${Math.round(bytes)} B`;
  if (bytes < mb) return `${formatAmount(bytes, kb)} KB`;
  if (bytes < gb) return `${formatAmount(bytes, mb)} MB`;
  if (bytes < tb) return `${formatAmount(bytes, gb)} GB`;
  return `${formatAmount(bytes, tb)} TB`;
}

function formatBytePair(used: number, total: number, base: 1000 | 1024 = 1024) {
  const tb = base ** 4;
  const unit = total >= tb ? tb : base ** 3;
  const suffix = total >= tb ? "TB" : "GB";
  return `${formatAmount(used, unit)} / ${formatAmount(total, unit)} ${suffix}`;
}

// Format a host capacity pair so displayed used + available always equal total in the same unit.
function formatCapacity(used: number, total: number, base: 1000 | 1024 = 1024) {
  const clampedUsed = Math.min(Math.max(0, used), total);
  const percent = total > 0 ? (clampedUsed / total) * 100 : 0;
  const tb = base ** 4;
  const unit = total >= tb ? tb : base ** 3;
  const suffix = total >= tb ? "TB" : "GB";
  const totalScaled = total / unit;
  const usedScaled = clampedUsed / unit;
  if (totalScaled < 10) {
    const t = Math.round(totalScaled * 10) / 10;
    const u = Math.min(t, Math.round(usedScaled * 10) / 10);
    const a = Math.max(0, Math.round((t - u) * 10) / 10);
    return { pair: `${u.toFixed(1)} / ${t.toFixed(1)} ${suffix}`, available: `${a.toFixed(1)} ${suffix}`, percent };
  }
  const t = Math.round(totalScaled);
  const u = Math.min(t, Math.round(usedScaled));
  const a = Math.max(0, t - u);
  return { pair: `${u} / ${t} ${suffix}`, available: `${a} ${suffix}`, percent };
}

// Strip redundant core-count and clock suffixes (matching Portal's DeviceName), keeping the full name for tooltips.
function shortCpuModel(model: string) {
  return model
    .replace(/ (\d+-Core Processor|(?:CPU )?(?:@ )?[\d.]+GHz)$/i, "")
    .replace(/\(R\)|\(TM\)/gi, "")
    .replace(/\s+/g, " ")
    .trim();
}

function formatUptime(seconds: number) {
  if (seconds < 60) return "<1m";
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return minutes % 60 ? `${hours}h ${minutes % 60}m` : `${hours}h`;
  const days = Math.floor(hours / 24);
  return hours % 24 ? `${days}d ${hours % 24}h` : `${days}d`;
}

function rateUnit(bytesPerSecond: number): [number, string] {
  if (bytesPerSecond < 1e6) return [1e3, "KB/s"];
  if (bytesPerSecond < 1e9) return [1e6, "MB/s"];
  return [1e9, "GB/s"];
}

function formatRate(bytesPerSecond: number) {
  if (bytesPerSecond < 512) return "0 B/s";
  const [divisor, unit] = rateUnit(bytesPerSecond);
  return `${formatAmount(bytesPerSecond, divisor)} ${unit}`;
}

function formatTransfer(received: number, sent: number) {
  const peak = Math.max(received, sent);
  if (peak < 512) return "Idle";
  const [divisor, unit] = rateUnit(peak);
  return `↓ ${formatAmount(received, divisor)}  ↑ ${formatAmount(sent, divisor)} ${unit}`;
}

function formatDiskPair(read: number, written: number) {
  if (read < 512 && written < 512) return "Idle";
  if (read < 512) return `${formatRate(written)} written`;
  if (written < 512) return `${formatRate(read)} read`;
  const [divisor, unit] = rateUnit(Math.max(read, written));
  return `${formatAmount(read, divisor)} read, ${formatAmount(written, divisor)} written ${unit}`;
}

function formatCpu(percent: number) {
  return percent > 0 && percent < 0.5 ? "<1%" : `${Math.round(percent)}%`;
}

function pluralConnections(count: number) {
  return `${count} ${count === 1 ? "connection" : "connections"}`;
}

function shortProcessName(command: string) {
  return command.split(/\s+/, 1)[0] || command;
}

export function loadScore(load: ResourceLoad, resource: ActivityResource) {
  if (resource === "cpu") return Math.round(load.cpu);
  if (resource === "memory") return load.memory;
  if (resource === "disk") return load.diskRead + load.diskWritten;
  if (load.received != null || load.sent != null) {
    const rate = (load.received ?? 0) + (load.sent ?? 0);
    return rate >= 512 ? rate : (load.connections?.pending ?? 0) / 1000;
  }
  return load.connections?.total ?? 0;
}

export function formatLoadValue(load: ResourceLoad, resource: ActivityResource, compact = false) {
  if (resource === "cpu") return formatCpu(load.cpu);
  if (resource === "memory") return formatBytes(load.memory);
  if (resource === "disk") return formatRate(load.diskRead + load.diskWritten);
  if (load.received != null || load.sent != null) {
    const rx = load.received ?? 0;
    const tx = load.sent ?? 0;
    if (rx + tx < 512 && load.connections?.pending) {
      return compact ? `${load.connections.pending} conn.` : `${load.connections.pending} connecting`;
    }
    return compact || rx + tx < 512 ? formatRate(rx + tx) : formatTransfer(rx, tx);
  }
  if (load.connections != null) {
    return compact ? String(load.connections.total) : pluralConnections(load.connections.total);
  }
  return "—";
}

function rankProcesses(processes: ProcessLoad[], resource: ActivityResource) {
  return [...processes].sort(
    (left, right) => loadScore(right, resource) - loadScore(left, resource) || left.pid - right.pid,
  );
}

function summarizeHost(snapshot: ActivitySnapshot) {
  const { host, sessions } = snapshot;
  return {
    cpuShort: snapshot.cpuModel ? shortCpuModel(snapshot.cpuModel) : `${snapshot.cpuCount} cores`,
    mem: formatCapacity(host.memory, snapshot.memoryTotal, 1024),
    disk:
      snapshot.diskTotal != null && snapshot.diskAvailable != null
        ? formatCapacity(snapshot.diskTotal - snapshot.diskAvailable, snapshot.diskTotal, 1000)
        : null,
    liteCpu: Math.min(
      host.cpu,
      sessions.reduce((sum, item) => sum + item.cpu, 0),
    ),
    liteNet: sessions.reduce((sum, item) => sum + (item.received ?? 0) + (item.sent ?? 0), 0),
    liteConnections: sessions.reduce((sum, item) => sum + (item.connections?.total ?? 0), 0),
  };
}

function ConnectionsLine({ connections, className }: { connections: Connections; className?: string }) {
  return (
    <span className={cn("tabular-nums", className)}>
      {pluralConnections(connections.total)}
      {connections.pending > 0 ? (
        <>
          , <span className="text-warning">{connections.pending} connecting</span>
        </>
      ) : null}
    </span>
  );
}

// Compact 2x2 host summary pinned above the left sidebar's session list while Activity mode is on.
export function SidebarActivityCard({ active }: { active: boolean }) {
  const { snapshot, resource } = useActivity(active, 3000);
  const host = snapshot?.host;
  const summary = snapshot ? summarizeHost(snapshot) : null;

  const cells: {
    key: ActivityResource;
    label: string;
    icon: typeof Cpu;
    value: string;
    tip: string;
    warn?: boolean;
  }[] = [
    {
      key: "cpu",
      label: "CPU",
      icon: Cpu,
      value: host ? `${Math.round(host.cpu)}%` : "–",
      tip:
        snapshot && host && summary
          ? `${snapshot.cpuModel ? `${summary.cpuShort} · ` : ""}CPU ${Math.round(host.cpu)}% (${snapshot.cpuCount} cores)`
          : "CPU",
    },
    {
      key: "memory",
      label: "Memory",
      icon: MemoryStick,
      value: summary ? `${Math.round(summary.mem.percent)}%` : "–",
      tip: summary
        ? `Memory ${summary.mem.pair} (${Math.round(summary.mem.percent)}%) · ${summary.mem.available} available`
        : "Memory",
    },
    {
      key: "disk",
      label: "Disk",
      icon: HardDrive,
      value: host
        ? host.diskRead + host.diskWritten < 512
          ? "Idle"
          : formatRate(host.diskRead + host.diskWritten)
        : "–",
      tip:
        host && summary
          ? [
              summary.disk ? `Disk ${summary.disk.pair} (${summary.disk.available} available)` : "Disk",
              `Lite ${formatDiskPair(host.diskRead, host.diskWritten)}`,
            ].join(" · ")
          : "Disk",
    },
    {
      key: "network",
      label: "Network",
      icon: Network,
      value: host
        ? (host.received ?? 0) + (host.sent ?? 0) < 512
          ? host.connections?.pending
            ? `${host.connections.pending} conn.`
            : "Idle"
          : formatRate((host.received ?? 0) + (host.sent ?? 0))
        : "–",
      tip: host
        ? [
            `Network ${formatTransfer(host.received ?? 0, host.sent ?? 0)}`,
            host.connections
              ? `${pluralConnections(host.connections.total)}${host.connections.pending > 0 ? `, ${host.connections.pending} connecting` : ""}`
              : "",
          ]
            .filter(Boolean)
            .join(" · ")
        : "Network",
      warn: Boolean(host?.connections?.pending),
    },
  ];

  return (
    <section className="mx-2 mb-1.5 shrink-0 rounded-lg bg-sidebar-accent/50 p-1" aria-label="Host activity">
      {snapshot && summary ? (
        <div className="mb-1 flex items-center justify-between gap-2 px-1.5 pt-0.5 text-[10px] text-muted-foreground @max-[13rem]/sessions:hidden">
          <span className="min-w-0 truncate" title={snapshot.cpuModel ?? undefined}>
            {summary.cpuShort}
          </span>
          <span className="shrink-0 tabular-nums">{summary.mem.available} avail.</span>
        </div>
      ) : null}
      <div className="grid grid-cols-2 gap-1 @max-[11rem]/sessions:grid-cols-1">
        {cells.map(({ key, label, icon: Icon, value, tip, warn }) => {
          const selected = resource === key;
          return (
            <Tooltip key={key}>
              <TooltipTrigger
                render={
                  <button
                    type="button"
                    aria-pressed={selected}
                    aria-label={`${label}: ${value}`}
                    className={cn(
                      "flex items-center justify-between gap-1 rounded-md px-1.5 py-1 text-[11px] transition-colors focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none",
                      selected
                        ? "bg-background text-foreground shadow-2xs dark:bg-background/70"
                        : "text-muted-foreground hover:bg-sidebar-accent hover:text-foreground",
                    )}
                    onClick={() => setActivityResource(key)}
                  />
                }
              >
                <span className={cn("flex min-w-0 items-center gap-1", selected && "font-medium")}>
                  <Icon className="size-3 shrink-0" />
                  <span className="truncate @max-[15.5rem]/sessions:hidden">{label}</span>
                </span>
                <span className={cn("shrink-0 tabular-nums", selected && "font-medium", warn && "text-warning")}>
                  {value}
                </span>
              </TooltipTrigger>
              <TooltipContent>{tip}</TooltipContent>
            </Tooltip>
          );
        })}
      </div>
    </section>
  );
}

function HostTile({
  selected,
  title,
  icon: Icon,
  label,
  value,
  meter,
  meterLabel,
  onClick,
  children,
}: {
  selected: boolean;
  title?: string;
  icon: typeof Cpu;
  label: ReactNode;
  value: string;
  meter?: number;
  meterLabel?: string;
  onClick: () => void;
  children?: ReactNode;
}) {
  return (
    <button
      type="button"
      aria-pressed={selected}
      title={title}
      className={cn(
        "flex flex-col justify-start rounded-md p-2 text-left transition-colors focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none",
        selected ? "bg-background/70 text-foreground" : "hover:bg-foreground/5",
      )}
      onClick={onClick}
    >
      <div className="flex w-full items-center justify-between gap-2 text-xs">
        <span className="flex items-center gap-1.5 text-muted-foreground">
          <Icon className="size-3.5 shrink-0" />
          <span>{label}</span>
        </span>
        <span className="font-medium tabular-nums">{value}</span>
      </div>
      {meter != null && meterLabel ? (
        <Meter label={meterLabel} value={meter} className="mt-1.5 w-full [&_[data-slot=progress-track]]:h-1.5" />
      ) : null}
      {children}
    </button>
  );
}

function LoadCells({
  load,
  resource,
  compactNet = false,
}: {
  load: ResourceLoad;
  resource?: ActivityResource;
  compactNet?: boolean;
}) {
  const diskRate = load.diskRead + load.diskWritten;
  const netText = compactNet
    ? formatLoadValue(load, "network", true)
    : load.received != null || load.sent != null
      ? (load.received ?? 0) + (load.sent ?? 0) < 512
        ? "0 B/s"
        : formatTransfer(load.received ?? 0, load.sent ?? 0)
      : "—";
  const active = (key: ActivityResource, activeValue = true) =>
    resource === key && activeValue ? "font-medium text-foreground" : resource ? "text-muted-foreground" : undefined;

  return (
    <>
      <span className={cn("text-right tabular-nums", active("cpu"))}>{formatCpu(load.cpu)}</span>
      <span className={cn("text-right tabular-nums", active("memory"))}>{formatBytes(load.memory)}</span>
      <span className={cn("text-right tabular-nums", active("disk", diskRate >= 512))}>{formatRate(diskRate)}</span>
      <span
        className={cn("truncate text-right tabular-nums", active("network", netText !== "0 B/s" && netText !== "—"))}
        title={netText}
      >
        {netText}
      </span>
      <span
        className={cn(
          "text-right tabular-nums",
          load.connections?.pending ? "font-medium text-warning" : resource ? "text-muted-foreground" : undefined,
        )}
        title={
          load.connections
            ? `${pluralConnections(load.connections.total)}${load.connections.pending > 0 ? `, ${load.connections.pending} connecting` : ""}`
            : undefined
        }
      >
        {load.connections
          ? load.connections.pending > 0
            ? `${load.connections.total} (${load.connections.pending}…)`
            : String(load.connections.total)
          : "—"}
      </span>
    </>
  );
}

const DIALOG_COLUMNS = "grid-cols-[minmax(0,1fr)_3.5rem_4.5rem_4.75rem_7rem_5.25rem]";

// Wide centralized Activity dialog opened from the top-right header bar or Command Palette.
export function ActivityDialog({
  open,
  onOpenChange,
  sessions,
  selectedId,
  onSelectSession,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  sessions: Session[];
  selectedId?: string;
  onSelectSession: (session: Session) => void;
}) {
  const { snapshot, error, resource } = useActivity(open, 2500);
  const [expanded, setExpanded] = useState(() => new Set<string>());
  const contentRef = useRef<HTMLDivElement>(null);

  const sessionMap = useMemo(
    () => new Map(sessions.map((item, index) => [item.id, { session: item, index }])),
    [sessions],
  );

  const liveRows = useMemo(() => {
    if (!snapshot) return [];
    const rows = snapshot.sessions
      .map((load) => {
        const meta = sessionMap.get(load.id);
        return meta ? { load, session: meta.session, sidebarIndex: meta.index } : null;
      })
      .filter((row): row is NonNullable<typeof row> => row !== null);
    rows.sort((left, right) => {
      const diff = loadScore(right.load, resource) - loadScore(left.load, resource);
      return Math.abs(diff) > 1e-6 ? diff : left.sidebarIndex - right.sidebarIndex;
    });
    return rows;
  }, [resource, sessionMap, snapshot]);

  const freeze = useFrozenOrder(
    `${open}:${resource}`,
    liveRows.map((row) => row.session.id),
    open,
  );

  const orderedRows = useMemo(
    () => applyFrozenOrder(liveRows, (row) => row.session.id, freeze.order),
    [freeze.order, liveRows],
  );

  const toggleExpanded = (id: string) => {
    setExpanded((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const selectSort = (next: ActivityResource) => {
    setActivityResource(next);
    freeze.clear();
  };

  const host = snapshot?.host;
  const summary = snapshot ? summarizeHost(snapshot) : null;
  const perProcessNetMissing =
    liveRows.length > 0 && liveRows.every((row) => row.load.received === null && row.load.sent === null);
  const hasSessionConnections = liveRows.some((row) => row.load.connections !== null);
  const hostMeta = snapshot
    ? [snapshot.hostName, snapshot.osVersion, snapshot.uptime > 0 ? `up ${formatUptime(snapshot.uptime)}` : ""]
        .filter(Boolean)
        .join(" · ")
    : "";

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent ref={contentRef} initialFocus={contentRef} className="sm:max-w-2xl">
        <ActionIconButton
          size="icon-sm"
          className="absolute top-2 right-10"
          tooltip="Refresh now"
          aria-label="Refresh activity"
          onClick={() => refreshActivity()}
        >
          <RefreshCw />
        </ActionIconButton>
        <DialogHeader className="pr-14">
          <DialogTitle>Activity</DialogTitle>
          <DialogDescription>
            {hostMeta || "Live CPU, memory, disk, and network load across running sessions."}
          </DialogDescription>
        </DialogHeader>
        <DialogBody className="flex min-h-0 flex-col gap-4">
          {error && !snapshot ? (
            <p className="text-sm text-destructive">{error}</p>
          ) : !snapshot || !host || !summary ? (
            <div className="flex items-center gap-2 py-8 text-sm text-muted-foreground">
              <Spinner />
              Measuring activity…
            </div>
          ) : (
            <>
              {error ? <p className="text-xs text-destructive">{error}</p> : null}
              <section
                aria-label="Host activity"
                className="grid grid-cols-2 gap-2 rounded-lg bg-muted/60 p-2 max-sm:grid-cols-1"
              >
                <HostTile
                  selected={resource === "cpu"}
                  title={
                    snapshot.cpuModel
                      ? `${snapshot.cpuModel} · ${snapshot.cpuCount} cores`
                      : `CPU × ${snapshot.cpuCount}`
                  }
                  icon={Cpu}
                  label={
                    <>
                      CPU
                      <sup className="ml-0.5 text-[10px] leading-none text-muted-foreground tabular-nums">
                        {snapshot.cpuCount}
                      </sup>
                    </>
                  }
                  value={`${Math.round(host.cpu)}%`}
                  meter={host.cpu}
                  meterLabel="Host CPU"
                  onClick={() => selectSort("cpu")}
                >
                  <div className="mt-1 flex w-full items-center justify-between gap-2 text-[11px] text-muted-foreground">
                    <span className="min-w-0 truncate">{summary.cpuShort}</span>
                    <span className="shrink-0 tabular-nums">Lite {Math.round(summary.liteCpu)}%</span>
                  </div>
                </HostTile>

                <HostTile
                  selected={resource === "memory"}
                  icon={MemoryStick}
                  label="Memory"
                  value={`${Math.round(summary.mem.percent)}%`}
                  meter={summary.mem.percent}
                  meterLabel="Host memory"
                  onClick={() => selectSort("memory")}
                >
                  <div className="mt-1 flex w-full items-center justify-between gap-2 text-[11px] text-muted-foreground tabular-nums">
                    <span className="truncate">{summary.mem.pair}</span>
                    <span className="shrink-0">{summary.mem.available} available</span>
                  </div>
                </HostTile>

                <HostTile
                  selected={resource === "disk"}
                  icon={HardDrive}
                  label="Disk"
                  value={
                    summary.disk ? `${Math.round(summary.disk.percent)}%` : formatRate(host.diskRead + host.diskWritten)
                  }
                  meter={summary.disk?.percent}
                  meterLabel="Host disk"
                  onClick={() => selectSort("disk")}
                >
                  {summary.disk ? (
                    <div className="mt-1 flex w-full items-center justify-between gap-2 text-[11px] text-muted-foreground tabular-nums">
                      <span className="truncate">{summary.disk.pair}</span>
                      <span className="shrink-0">{summary.disk.available} available</span>
                    </div>
                  ) : null}
                  <p className="mt-1 truncate text-[11px] text-muted-foreground tabular-nums">
                    Lite {formatDiskPair(host.diskRead, host.diskWritten)}
                  </p>
                </HostTile>

                <HostTile
                  selected={resource === "network"}
                  icon={Network}
                  label="Network"
                  value={formatTransfer(host.received ?? 0, host.sent ?? 0)}
                  onClick={() => selectSort("network")}
                >
                  {host.connections ? (
                    <p className="mt-1.5 text-[11px] text-muted-foreground">
                      <ConnectionsLine connections={host.connections} />
                    </p>
                  ) : null}
                  {!perProcessNetMissing || hasSessionConnections ? (
                    <p className="mt-1 text-[11px] text-muted-foreground tabular-nums">
                      Lite{" "}
                      {[
                        !perProcessNetMissing && summary.liteNet >= 512 ? formatRate(summary.liteNet) : "",
                        hasSessionConnections ? pluralConnections(summary.liteConnections) : "",
                      ]
                        .filter(Boolean)
                        .join(" · ") || "Idle"}
                    </p>
                  ) : null}
                </HostTile>
              </section>

              {perProcessNetMissing ? (
                <p className="text-xs text-muted-foreground">
                  {hasSessionConnections
                    ? "Per-process network speed isn't available here, so network ranks by active connections."
                    : "Per-process network stats aren't available on this system."}
                </p>
              ) : null}

              {orderedRows.length === 0 ? (
                <Empty className="py-8">
                  <EmptyHeader>
                    <EmptyDescription>No sessions are running. Resume one to see what it uses.</EmptyDescription>
                  </EmptyHeader>
                </Empty>
              ) : (
                <ScrollArea className="max-h-96 min-h-0">
                  <fieldset
                    ref={freeze.ref}
                    aria-label="Running sessions activity"
                    className="m-0 min-w-0 border-0 p-0"
                    {...freeze.handlers}
                  >
                    <div
                      className={cn(
                        "grid items-center gap-2 border-b px-2 pb-1.5 text-[11px] font-medium text-muted-foreground",
                        DIALOG_COLUMNS,
                      )}
                    >
                      <span>Session</span>
                      {(
                        [
                          ["cpu", "CPU"],
                          ["memory", "Memory"],
                          ["disk", "Disk"],
                          ["network", "Network"],
                        ] as const
                      ).map(([key, label]) => (
                        <button
                          key={key}
                          type="button"
                          aria-pressed={resource === key}
                          className={cn(
                            "text-right transition-colors hover:text-foreground focus-visible:underline focus-visible:outline-none",
                            resource === key && "text-foreground",
                          )}
                          onClick={() => selectSort(key)}
                        >
                          {label}
                        </button>
                      ))}
                      <span className="text-right">Connections</span>
                    </div>

                    <div className="divide-y divide-border/50">
                      {orderedRows.map(({ session: item, load }) => {
                        const isExpanded = expanded.has(item.id);
                        const isCurrent = item.id === selectedId;
                        const ranked = rankProcesses(load.processes, resource);
                        const busiest = ranked[0];
                        const canExpand = ranked.length > 0 || Boolean(item.host);

                        return (
                          <div key={item.id}>
                            <div
                              className={cn(
                                "grid items-center gap-2 px-2 py-2 text-xs transition-colors hover:bg-foreground/5",
                                DIALOG_COLUMNS,
                                isCurrent && "bg-foreground/[0.04]",
                              )}
                            >
                              <div className="flex min-w-0 items-start gap-1">
                                {canExpand ? (
                                  <button
                                    type="button"
                                    aria-expanded={isExpanded}
                                    aria-label={
                                      isExpanded ? `Hide processes for ${item.name}` : `Show processes for ${item.name}`
                                    }
                                    className="mt-0.5 flex size-4 shrink-0 items-center justify-center rounded text-muted-foreground hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none"
                                    onClick={() => toggleExpanded(item.id)}
                                  >
                                    <ChevronRight
                                      className={cn("size-3.5 transition-transform", isExpanded && "rotate-90")}
                                    />
                                  </button>
                                ) : (
                                  <span className="size-4 shrink-0" />
                                )}
                                <button
                                  type="button"
                                  className="min-w-0 flex-1 rounded text-left focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none"
                                  onClick={() => {
                                    onSelectSession(item);
                                    onOpenChange(false);
                                  }}
                                >
                                  <span className="flex items-center gap-1.5">
                                    <ProviderIcon
                                      agent={item.agent}
                                      provider={item.provider}
                                      className="size-3.5 shrink-0"
                                    />
                                    <span className="truncate font-medium text-foreground">{item.name}</span>
                                  </span>
                                  <span className="block truncate pl-5 text-[11px] text-muted-foreground">
                                    {item.host
                                      ? `SSH to ${item.host}`
                                      : busiest
                                        ? ranked.length > 1
                                          ? `${shortProcessName(busiest.command)} and ${ranked.length - 1} more`
                                          : shortProcessName(busiest.command)
                                        : "Idle"}
                                  </span>
                                </button>
                              </div>
                              <LoadCells load={load} resource={resource} />
                            </div>

                            {isExpanded ? (
                              <div className="bg-muted/25 px-2 py-1.5 pl-8 text-[11px] text-muted-foreground">
                                {item.host ? (
                                  <p className="mb-1">
                                    Runs on {item.host}. Only the connection from this computer is measured.
                                  </p>
                                ) : null}
                                <div className="flex flex-col gap-1">
                                  {ranked.slice(0, 8).map((proc) => (
                                    <div
                                      key={proc.pid}
                                      title={`${proc.command} (PID ${proc.pid})`}
                                      className={cn("grid items-center gap-2", DIALOG_COLUMNS)}
                                    >
                                      <span className="truncate text-foreground/80">{proc.command}</span>
                                      <LoadCells load={proc} compactNet />
                                    </div>
                                  ))}
                                  {ranked.length > 8 ? <p>{ranked.length - 8} more processes</p> : null}
                                </div>
                              </div>
                            ) : null}
                          </div>
                        );
                      })}
                    </div>
                  </fieldset>
                </ScrollArea>
              )}
            </>
          )}
        </DialogBody>
      </DialogContent>
    </Dialog>
  );
}

// Scoped strictly to the selected running session inside Usage: its CPU, memory, disk, network/connections,
// and top child processes ranked by whichever resource the user picks.
export function SessionResources({ session, active }: { session: Session; active: boolean }) {
  const { snapshot, error, resource } = useActivity(active && session.running, 5000);
  const load = snapshot?.sessions.find((item) => item.id === session.id);
  const memoryTotal = snapshot?.memoryTotal ?? 0;
  const memoryPercent = load && memoryTotal > 0 ? (load.memory / memoryTotal) * 100 : 0;
  const summary = snapshot ? summarizeHost(snapshot) : null;

  const rows =
    snapshot && load && summary
      ? [
          {
            key: "cpu" as const,
            label: "CPU",
            icon: Cpu,
            full: formatCpu(load.cpu),
            compact: formatCpu(load.cpu),
            title: `${snapshot.cpuModel ? `${snapshot.cpuModel} · ` : ""}Session CPU ${formatCpu(load.cpu)} of ${snapshot.cpuCount} cores (host ${Math.round(snapshot.host.cpu)}%)`,
            meter: load.cpu,
          },
          {
            key: "memory" as const,
            label: "Memory",
            icon: MemoryStick,
            full: formatBytePair(load.memory, memoryTotal),
            compact: `${Math.round(memoryPercent)}%`,
            title: `Session memory ${formatBytePair(load.memory, memoryTotal)} · ${summary.mem.available} available on host`,
            meter: memoryPercent,
          },
          {
            key: "disk" as const,
            label: "Disk",
            icon: HardDrive,
            full: formatDiskPair(load.diskRead, load.diskWritten),
            compact: formatRate(load.diskRead + load.diskWritten),
            title: [
              `Session disk ${formatDiskPair(load.diskRead, load.diskWritten)}`,
              summary.disk ? `${summary.disk.available} available on host` : "",
            ]
              .filter(Boolean)
              .join(" · "),
          },
          {
            key: "network" as const,
            label: "Network",
            icon: Network,
            full:
              load.received != null || load.sent != null
                ? formatTransfer(load.received ?? 0, load.sent ?? 0)
                : load.connections
                  ? pluralConnections(load.connections.total)
                  : "—",
            compact: formatLoadValue(load, "network", true),
            title:
              load.received != null || load.sent != null
                ? `Session network ${formatTransfer(load.received ?? 0, load.sent ?? 0)}`
                : "Session network",
            connections: load.connections,
          },
        ]
      : [];

  const ranked = useMemo(() => (load ? rankProcesses(load.processes, resource) : []), [load, resource]);

  return (
    <section aria-label="Session resources" className="mt-5 flex flex-col gap-3 border-t pt-4">
      <div className="flex items-baseline justify-between gap-2">
        <h3 className="shrink-0 text-xs font-medium text-muted-foreground">Resources</h3>
        {snapshot?.cpuModel && summary ? (
          <span
            className="min-w-0 truncate text-[11px] text-muted-foreground @max-[15rem]/inspector:hidden"
            title={`${snapshot.cpuModel} · ${snapshot.cpuCount} cores · ${summary.mem.available} RAM available`}
          >
            {summary.cpuShort}
          </span>
        ) : null}
      </div>
      {session.host ? (
        <p className="text-xs text-muted-foreground">
          Runs on {session.host}. Only the connection from this computer is measured.
        </p>
      ) : null}
      {error && !snapshot ? (
        <p className="text-xs text-destructive">{error}</p>
      ) : !snapshot ? (
        <div className="flex animate-in items-center gap-2 py-2 text-sm text-muted-foreground delay-200 fill-mode-both fade-in">
          <Spinner />
          Measuring resources…
        </div>
      ) : !load ? (
        <p className="text-xs text-muted-foreground">Waiting for process metrics…</p>
      ) : (
        <>
          <div className="flex flex-col gap-1.5 rounded-lg bg-muted/60 p-3 @max-[12rem]/inspector:p-2">
            {rows.map(({ key, label, icon: RowIcon, full, compact, title, meter, connections }) => {
              const selected = resource === key;
              return (
                <button
                  key={key}
                  type="button"
                  aria-pressed={selected}
                  title={title}
                  className={cn(
                    "-mx-1.5 rounded-md px-1.5 py-1 text-left transition-colors focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none",
                    selected
                      ? "bg-background/70 text-foreground"
                      : "text-muted-foreground hover:bg-foreground/5 hover:text-foreground",
                  )}
                  onClick={() => setActivityResource(key)}
                >
                  <div className="flex items-center justify-between gap-2 text-sm">
                    <span className={cn("flex shrink-0 items-center gap-1.5", selected && "font-medium")}>
                      <RowIcon className="size-3.5 shrink-0 @max-[12rem]/inspector:hidden" />
                      <span>{label}</span>
                    </span>
                    <span
                      className={cn(
                        "min-w-0 truncate text-right text-xs tabular-nums @max-[17rem]/inspector:hidden",
                        selected && "font-medium",
                      )}
                    >
                      {full}
                    </span>
                    <span
                      className={cn(
                        "hidden min-w-0 truncate text-right text-xs tabular-nums @max-[17rem]/inspector:inline",
                        selected && "font-medium",
                      )}
                    >
                      {compact}
                    </span>
                  </div>
                  {meter != null ? (
                    <Meter label={label} value={meter} className="mt-1.5 [&_[data-slot=progress-track]]:h-1.5" />
                  ) : null}
                  {connections ? (
                    <p className="mt-0.5 pl-5 text-xs text-muted-foreground @max-[17rem]/inspector:hidden">
                      <ConnectionsLine connections={connections} />
                    </p>
                  ) : null}
                </button>
              );
            })}
          </div>
          {ranked.length > 0 ? (
            <div className="flex flex-col gap-1">
              <h4 className="text-xs font-medium text-muted-foreground">
                <span className="@max-[12rem]/inspector:hidden">Processes by {RESOURCE_LABEL[resource]}</span>
                <span className="hidden @max-[12rem]/inspector:inline">Processes</span>
              </h4>
              {ranked.slice(0, 8).map((proc) => (
                <div
                  key={proc.pid}
                  title={`${proc.command} (PID ${proc.pid})`}
                  className="flex items-center justify-between gap-2 text-xs"
                >
                  <span className="min-w-0 flex-1 truncate text-foreground/85">{proc.command}</span>
                  <span className="shrink-0 text-muted-foreground tabular-nums">
                    {formatLoadValue(proc, resource, true)}
                  </span>
                </div>
              ))}
              {ranked.length > 8 ? (
                <p className="text-xs text-muted-foreground">{ranked.length - 8} more processes</p>
              ) : null}
            </div>
          ) : null}
        </>
      )}
    </section>
  );
}
