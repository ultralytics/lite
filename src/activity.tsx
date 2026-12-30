// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { invoke } from "@tauri-apps/api/core";
import { ChevronRight, Cpu, HardDrive, MemoryStick, Network, RefreshCw } from "lucide-react";
import {
  type ComponentProps,
  type CSSProperties,
  type FocusEvent,
  type PointerEvent,
  type ReactNode,
  useCallback,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";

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
import { Meter } from "@/components/ui/progress";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Loading } from "@/components/ui/spinner";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { cn, including, without } from "@/lib/utils";
import type { Session } from "@/types";

// Every optional field arrives from Serde as null, never as a missing key.
interface Load {
  cpu: number;
  memory: number;
  diskRead: number;
  diskWritten: number;
  diskReadTotal: number;
  diskWrittenTotal: number;
  received: number | null;
  sent: number | null;
  receivedTotal: number | null;
  sentTotal: number | null;
  connections: { pending: number; total: number } | null;
}

interface SessionLoad extends Load {
  id: string;
  processes: (Load & { pid: number; command: string })[];
}

interface Snapshot {
  host: Load;
  hostName: string | null;
  osVersion: string | null;
  uptime: number;
  cpuModel: string;
  cpuCount: number;
  memoryTotal: number;
  diskTotal: number | null;
  diskAvailable: number | null;
  sessions: SessionLoad[];
}

const RESOURCES = [
  { key: "cpu", label: "CPU", icon: Cpu },
  { key: "memory", label: "Memory", icon: MemoryStick },
  { key: "disk", label: "Disk", icon: HardDrive },
  { key: "network", label: "Network", icon: Network },
] as const;
type Resource = (typeof RESOURCES)[number]["key"];

interface ActivityState {
  snapshot?: Snapshot;
  error: string;
  resource: Resource;
  total: boolean;
  collapsed: boolean;
}

const IDLE: ActivityState = { error: "", resource: "cpu", total: false, collapsed: false };
const POLL_INTERVAL = 3000;
const listeners = new Set<() => void>();
let state = IDLE;
let timer = 0;
let reading = false;

function publish(change: Partial<ActivityState>) {
  state = { ...state, ...change };
  for (const listener of listeners) listener();
}

// Reads now, then again on a timer for as long as a visible view is listening.
export async function refreshActivity() {
  window.clearTimeout(timer);
  if (reading || !listeners.size || document.hidden) return;
  reading = true;
  try {
    publish({ snapshot: await invoke<Snapshot>("read_activity"), error: "" });
  } catch (reason) {
    publish({ error: String(reason) });
  }
  reading = false;
  if (listeners.size && !document.hidden) timer = window.setTimeout(refreshActivity, POLL_INTERVAL);
  else if (!listeners.size) void invoke("clear_activity").catch(() => {});
}
document.addEventListener("visibilitychange", refreshActivity);

// A disabled view neither polls nor redraws for the ones that do.
export function useActivity(enabled: boolean) {
  const subscribe = useCallback(
    (listener: () => void) => {
      if (!enabled) return () => {};
      listeners.add(listener);
      void refreshActivity();
      return () => {
        listeners.delete(listener);
        if (!listeners.size) {
          window.clearTimeout(timer);
          if (!reading) void invoke("clear_activity").catch(() => {});
        }
      };
    },
    [enabled],
  );
  return useSyncExternalStore(subscribe, () => (enabled ? state : IDLE));
}

// Holds a live ranking still while the pointer or keyboard is in it, so no row moves out from under a
// click. A new key, such as another resource, ranks afresh.
export function useFrozenOrder(key: string, ids: string[]) {
  const [frozen, setFrozen] = useState<{ key: string; ids: string[] }>();
  const order = key && frozen?.key === key ? frozen.ids : undefined;
  const freeze = () => {
    if (key && !order) setFrozen({ key, ids });
  };
  const rank = ({ id }: { id: string }) => (order?.includes(id) ? order.indexOf(id) : ids.length);
  return {
    arrange: <T extends { id: string }>(items: T[]) =>
      order ? [...items].sort((left, right) => rank(left) - rank(right)) : items,
    handlers: {
      onPointerMove: freeze,
      onPointerLeave: (event: PointerEvent<HTMLElement>) => {
        if (!event.currentTarget.querySelector(":focus-visible")) setFrozen(undefined);
      },
      onFocus: freeze,
      onBlur: (event: FocusEvent<HTMLElement>) => {
        if (!event.currentTarget.contains(event.relatedTarget)) setFrozen(undefined);
      },
    },
  };
}

function unitFor(value: number, base: number): [number, string] {
  let power = 0;
  while (power < 4 && value >= base ** (power + 1)) power++;
  return [base ** power, ["B", "KB", "MB", "GB", "TB"][power]];
}

function formatAmount(value: number, divisor: number) {
  const scaled = value / divisor;
  return scaled < 10 && divisor > 1 ? scaled.toFixed(1) : Math.round(scaled).toString();
}

function formatBytes(bytes: number, base = 1024) {
  const [divisor, unit] = unitFor(bytes, base);
  return `${formatAmount(bytes, divisor)} ${unit}`;
}

// Below this, a speed is background chatter.
const QUIET = 512;

function formatRate(rate: number) {
  if (rate < QUIET) return "0 B/s";
  const [divisor, unit] = unitFor(Math.max(rate, 1000), 1000);
  return `${formatAmount(rate, divisor)} ${unit}/s`;
}

function formatTransfer(received: number, sent: number, total = false) {
  const peak = Math.max(received, sent);
  if (total ? peak <= 0 : peak < QUIET) return total ? "0 B" : "Idle";
  const [divisor, unit] = unitFor(total ? peak : Math.max(peak, 1000), 1000);
  return `↓ ${formatAmount(received, divisor)}  ↑ ${formatAmount(sent, divisor)} ${unit}${total ? "" : "/s"}`;
}

function formatDisk(load: Load, total = false) {
  const [read, written] = total ? [load.diskReadTotal, load.diskWrittenTotal] : [load.diskRead, load.diskWritten];
  const format = (value: number) => (total ? formatBytes(value, 1000) : formatRate(value));
  const active = (value: number) => (total ? value > 0 : value >= QUIET);
  const parts = [active(read) && `${format(read)} read`, active(written) && `${format(written)} written`];
  return parts.filter(Boolean).join(", ") || (total ? "0 B" : "Idle");
}

// Rounded in the total's unit, so what is used and what is available add up to it on screen.
function formatCapacity(used: number, total: number, base: number) {
  const [divisor, unit] = unitFor(total, base);
  const digits = total / divisor < 10 ? 1 : 0;
  const round = (value: number) => Number((value / divisor).toFixed(digits));
  const [shown, all] = [round(used), round(total)];
  return {
    percent: (used / total) * 100,
    details: [
      `${shown.toFixed(digits)} / ${all.toFixed(digits)} ${unit}`,
      `${(all - shown).toFixed(digits)} ${unit} available`,
    ],
  };
}

function formatCpu(percent: number) {
  return percent > 0 && percent < 0.5 ? "<1%" : `${Math.round(percent)}%`;
}

function formatUptime(seconds: number) {
  const minutes = Math.floor(seconds / 60);
  const parts = [`${Math.floor(minutes / 1440)}d`, `${Math.floor(minutes / 60) % 24}h`, `${minutes % 60}m`];
  const shown = parts.filter((part) => Number.parseInt(part, 10)).slice(0, 2);
  return `up ${shown.join(" ") || "<1m"}`;
}

function formatConnections(count: number) {
  return `${count} connection${count === 1 ? "" : "s"}`;
}

function networkValues(load: Load, total = false): [number, number] | undefined {
  const received = total ? load.receivedTotal : load.received;
  const sent = total ? load.sentTotal : load.sent;
  return received == null || sent == null ? undefined : [received, sent];
}

// A connection count stands in for network traffic where the system does not report bytes by process.
function networkAmount(load: Load, total = false) {
  const values = networkValues(load, total);
  return values && values[0] + values[1];
}

export function loadScore(load: Load, resource: Resource, total = false) {
  if (resource === "cpu") return Math.round(load.cpu);
  if (resource === "memory") return load.memory;
  if (resource === "disk") return total ? load.diskWrittenTotal : load.diskRead + load.diskWritten;
  const amount = networkAmount(load, total);
  if (amount === undefined) return load.connections?.total ?? 0;
  return (total ? amount > 0 : amount >= QUIET) ? amount : (load.connections?.pending ?? 0) / 1000;
}

function formatLoad(load: Load, resource: Resource, compact = false, total = false) {
  if (resource === "cpu") return formatCpu(load.cpu);
  if (resource === "memory") return formatBytes(load.memory);
  if (resource === "disk")
    return total ? formatBytes(load.diskWrittenTotal, 1000) : formatRate(load.diskRead + load.diskWritten);
  const { connections } = load;
  const values = networkValues(load, total);
  if (!values) {
    if (!connections) return "—";
    return compact ? String(connections.total) : formatConnections(connections.total);
  }
  const [received, sent] = values;
  const amount = received + sent;
  const quiet = total ? amount <= 0 : amount < QUIET;
  if (quiet && connections?.pending) return `${connections.pending} ${compact ? "conn." : "connecting"}`;
  if (compact || quiet) return total ? formatBytes(amount, 1000) : formatRate(amount);
  return formatTransfer(received, sent, total);
}

function resourceLabel(key: Resource, label: string, total: boolean) {
  return key === "disk" && total ? "Written" : label;
}

interface Tile {
  value: ReactNode;
  percent?: number;
  title?: string;
  // Lines of a left part and an optional right one.
  details?: string[][];
}

function connectionDetails({ connections }: Load) {
  if (!connections) return [];
  const { total, pending } = connections;
  return [[formatConnections(total), ...(pending ? [`${pending} connecting`] : [])]];
}

// Disk I/O covers Lite's own sessions; every other host figure covers the whole computer.
function summarizeHost({ host, sessions, ...snapshot }: Snapshot, total: boolean) {
  const sum = (value: (load: Load) => number | undefined) =>
    sessions.reduce((acc, load) => acc + (value(load) ?? 0), 0);
  const hasConnections = sessions.some((item) => item.connections != null);
  const liteConnections = hasConnections
    ? { total: sum((item) => item.connections?.total), pending: sum((item) => item.connections?.pending) }
    : null;
  const load = {
    ...host,
    diskRead: sum((item) => item.diskRead),
    diskWritten: sum((item) => item.diskWritten),
    diskReadTotal: sum((item) => item.diskReadTotal),
    diskWrittenTotal: sum((item) => item.diskWrittenTotal),
    connections: host.connections ?? liteConnections,
  };
  // Core counts and clock speeds repeat what is shown beside the name.
  const cpu =
    snapshot.cpuModel
      .replace(/ (\d+-Core Processor|(?:CPU )?(?:@ )?[\d.]+GHz)$/i, "")
      .replace(/\(R\)|\(TM\)/gi, "")
      .replace(/\s+/g, " ") || "CPU";
  const memory = formatCapacity(host.memory, snapshot.memoryTotal, 1024);
  const { diskTotal, diskAvailable } = snapshot;
  const disk =
    diskTotal != null && diskAvailable != null ? formatCapacity(diskTotal - diskAvailable, diskTotal, 1000) : undefined;
  const share = sum((item) => item.cpu);
  const liteNetworkBytes = sum((item) => networkAmount(item, total));
  const liteNetwork = [
    sessions.some((item) => networkAmount(item, total) !== undefined)
      ? total
        ? formatBytes(liteNetworkBytes, 1000)
        : formatRate(liteNetworkBytes)
      : "",
    liteConnections ? formatConnections(liteConnections.total) : "",
  ]
    .filter(Boolean)
    .join(" · ");
  const liteNetworkRow = liteNetwork
    ? [
        `Lite ${liteNetwork}`,
        ...(!host.connections && liteConnections?.pending ? [`${liteConnections.pending} connecting`] : []),
      ]
    : undefined;
  const [hostReceived, hostSent] = networkValues(host, total) ?? [0, 0];
  const liteDisk = total
    ? [
        `Lite ${formatBytes(load.diskWrittenTotal, 1000)} written`,
        ...(load.diskReadTotal > 0 ? [`${formatBytes(load.diskReadTotal, 1000)} read`] : []),
      ]
    : [`Lite ${formatDisk(load)}`];
  const tiles: Record<Resource, Tile> = {
    cpu: {
      value: formatCpu(host.cpu),
      percent: host.cpu,
      title: `${snapshot.cpuModel} · ${snapshot.cpuCount} cores`,
      details: [[cpu, `Lite ${formatCpu(Math.min(host.cpu, share))}`]],
    },
    memory: { value: formatCpu(memory.percent), percent: memory.percent, details: [memory.details] },
    disk: {
      value: disk ? formatCpu(disk.percent) : formatLoad(load, "disk", false, total),
      percent: disk?.percent,
      details: [...(disk ? [disk.details] : []), liteDisk],
    },
    network: {
      value: formatTransfer(hostReceived, hostSent, total),
      details: [...connectionDetails(host), ...(liteNetworkRow ? [liteNetworkRow] : [])],
    },
  };
  return { cpu, load, tiles };
}

export const FOCUS_RING = "focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none";

function ResourceTile({
  item: { key, label, icon: Icon },
  selected,
  count,
  warning,
  tile: { value, percent, title, details = [] },
  className,
  ...props
}: ComponentProps<"button"> & {
  item: { key: Resource; label: string; icon: (typeof RESOURCES)[number]["icon"] };
  selected: boolean;
  count?: number;
  warning?: boolean;
  tile: Tile;
}) {
  return (
    <button
      {...props}
      type="button"
      aria-pressed={selected}
      title={title}
      className={cn(
        "rounded-md text-left transition-colors",
        FOCUS_RING,
        selected ? "bg-background/70 font-medium" : "text-muted-foreground hover:bg-foreground/5",
        className,
      )}
      onClick={() => publish({ resource: key })}
    >
      <div className="flex items-center justify-between gap-2">
        <span className="flex shrink-0 items-center gap-1.5">
          <Icon className="size-3.5 shrink-0 @max-[12rem]/inspector:hidden" />
          <span className="@max-[15.5rem]/sessions:hidden">
            {label}
            {count ? <sup className="ml-0.5 text-[10px] leading-none text-muted-foreground">{count}</sup> : null}
          </span>
        </span>
        <span data-value className={cn("truncate text-xs tabular-nums", warning && "text-warning")}>
          {value}
        </span>
      </div>
      {percent != null ? (
        <Meter label={label} value={percent} className="mt-1.5 [&_[data-slot=progress-track]]:h-1.5" />
      ) : null}
      {details.map(([left, right]) => (
        <div
          key={left}
          className="mt-1 flex justify-between gap-2 text-[11px] font-normal text-muted-foreground tabular-nums @max-[17rem]/inspector:hidden"
        >
          <span className="truncate">{left}</span>
          <span className={cn("shrink-0", key === "network" && "text-warning")}>{right}</span>
        </div>
      ))}
    </button>
  );
}

function ActivityMode({ total }: { total: boolean }) {
  return (
    <Tabs
      value={total ? "total" : "live"}
      onValueChange={(value) => publish({ total: value === "total" })}
      className="shrink-0"
    >
      <TabsList aria-label="Transfer display" className="p-0.5 group-data-[orientation=horizontal]/tabs:h-6">
        <TabsTrigger value="live" className="px-2 text-[11px]" title="Live disk and network speeds">
          Live
        </TabsTrigger>
        <TabsTrigger
          value="total"
          className="px-2 text-[11px]"
          title="Host network since boot; session totals cover running processes and open connections"
        >
          Total
        </TabsTrigger>
      </TabsList>
    </Tabs>
  );
}

function rankProcesses({ processes }: SessionLoad, resource: Resource, total: boolean) {
  return [...processes].sort(
    (left, right) => loadScore(right, resource, total) - loadScore(left, resource, total) || left.pid - right.pid,
  );
}

function Processes({
  load,
  resource,
  total,
  className,
  children,
}: {
  load: SessionLoad;
  resource: Resource;
  total: boolean;
  className: string;
  children: (load: Load) => ReactNode;
}) {
  const ranked = rankProcesses(load, resource, total);
  return (
    <>
      {ranked.slice(0, 8).map((process) => (
        <div key={process.pid} title={`${process.command} (PID ${process.pid})`} className={className}>
          <span className="min-w-0 flex-1 truncate text-foreground/80">{process.command}</span>
          {children(process)}
        </div>
      ))}
      {ranked.length > 8 ? <p className="text-muted-foreground">{ranked.length - 8} more processes</p> : null}
    </>
  );
}

function RemoteNote({ host }: { host?: string }) {
  if (!host) return null;
  return (
    <p className="text-xs text-muted-foreground">Runs on {host}. Only the connection from this computer is measured.</p>
  );
}

// The host summary pinned above the sidebar's sessions, where picking a resource ranks them by it.
export function SidebarActivityCard({
  snapshot,
  resource,
  total,
}: {
  snapshot?: Snapshot;
  resource: Resource;
  total: boolean;
}) {
  const summary = snapshot && summarizeHost(snapshot, total);
  return (
    <section className="mx-2 mb-1.5 shrink-0 rounded-lg bg-sidebar-accent/50 p-1" aria-label="Host activity">
      {summary ? (
        <div className="mb-1 flex items-center gap-1.5 px-1.5 pt-0.5 text-[10px] text-muted-foreground">
          <span className="min-w-0 truncate @max-[13rem]/sessions:hidden" title={snapshot.cpuModel}>
            {summary.cpu}
          </span>
          <span className="ml-auto shrink-0 tabular-nums @max-[15.5rem]/sessions:hidden">
            {summary.tiles.memory.details?.[0][1].replace("available", "avail.")}
          </span>
          <button
            type="button"
            aria-pressed={total}
            title="Show cumulative totals (host network since boot; sessions count running processes and open connections)"
            className={cn(
              "shrink-0 rounded px-1 py-0.5 font-medium transition-colors @max-[15.5rem]/sessions:ml-auto",
              FOCUS_RING,
              total
                ? "bg-background/70 text-foreground shadow-2xs"
                : "bg-foreground/5 hover:bg-foreground/10 hover:text-foreground",
            )}
            onClick={() => publish({ total: !total })}
          >
            Total
          </button>
        </div>
      ) : null}
      <div className="grid grid-cols-2 gap-1 @max-[11rem]/sessions:grid-cols-1">
        {RESOURCES.map((item) => {
          const { key } = item;
          const label = resourceLabel(key, item.label, total);
          const value = !summary
            ? "–"
            : key === "cpu" || key === "memory"
              ? summary.tiles[key].value
              : formatLoad(summary.load, key, true, total).replace("0 B/s", "Idle");
          return (
            <Tooltip key={key}>
              <TooltipTrigger
                render={
                  <ResourceTile
                    item={{ ...item, label }}
                    selected={resource === key}
                    warning={key === "network" && Boolean(summary?.load.connections?.pending)}
                    tile={{ value }}
                    aria-label={`${label}: ${value}`}
                    className="px-1.5 py-1 **:gap-1 **:text-[11px] aria-pressed:shadow-2xs [&_svg]:size-3"
                  />
                }
              />
              <TooltipContent>{summary?.tiles[key].details?.flat().join(" · ") ?? label}</TooltipContent>
            </Tooltip>
          );
        })}
      </div>
    </section>
  );
}

// What a sidebar row shows of its session, making way for the row's actions where they share a line.
export function SessionMetric({
  load,
  resource,
  total,
  style,
}: {
  load?: Load;
  resource: Resource;
  total: boolean;
  style: CSSProperties;
}) {
  if (!load) return null;
  return (
    <span
      className={cn(
        "shrink-0 text-right text-[11px] tabular-nums group-focus-within/item:hidden group-hover/item:hidden @max-[15rem]/sessions:self-start @max-[15rem]/sessions:pt-0.5 @max-[15rem]/sessions:group-focus-within/item:inline @max-[15rem]/sessions:group-hover/item:inline",
        resource === "network" && load.connections?.pending
          ? "font-medium text-warning"
          : loadScore(load, resource, total) > 0
            ? "text-foreground/80"
            : "text-muted-foreground",
      )}
      style={style}
    >
      {formatLoad(load, resource, true, total)}
    </span>
  );
}

const COLUMNS = "grid grid-cols-[minmax(0,1fr)_3.5rem_4.5rem_4.75rem_7rem_5.25rem] items-center gap-2";

function LoadCells({ load, selected, total }: { load: Load; selected?: Resource; total: boolean }) {
  const { connections } = load;
  return (
    <>
      {RESOURCES.map(({ key }) => (
        <span
          key={key}
          title={key === "disk" ? formatDisk(load, total) : undefined}
          className={cn(
            "truncate text-right text-muted-foreground tabular-nums",
            selected === key && loadScore(load, key, total) > 0 && "font-medium text-foreground",
          )}
        >
          {formatLoad(load, key, false, total)}
        </span>
      ))}
      <span
        className={cn(
          "text-right text-muted-foreground tabular-nums",
          connections?.pending && "font-medium text-warning",
        )}
        title={connections?.pending ? `${connections.pending} connecting` : undefined}
      >
        {connections ? `${connections.total}${connections.pending ? ` (${connections.pending}…)` : ""}` : "—"}
      </span>
    </>
  );
}

interface ActivityDialogProps {
  sessions: Session[];
  selectedId?: string;
  onSelectSession: (session: Session) => void;
}

function ActivityTable({ sessions, selectedId, onSelectSession }: ActivityDialogProps) {
  const { snapshot, error, resource, total } = useActivity(true);
  const [expanded, setExpanded] = useState(() => new Set<string>());
  const loads = new Map(snapshot?.sessions.map((load) => [load.id, load]));
  const rows = sessions
    .flatMap((session) => {
      const load = loads.get(session.id);
      return load ? [{ id: session.id, session, load }] : [];
    })
    .sort((left, right) => loadScore(right.load, resource, total) - loadScore(left.load, resource, total));
  const { arrange, handlers } = useFrozenOrder(
    `${resource}:${total}`,
    rows.map(({ id }) => id),
  );
  const { tiles } = snapshot ? summarizeHost(snapshot, total) : {};
  return (
    <>
      <DialogHeader className="pr-14">
        <div className="flex items-center gap-3">
          <DialogTitle className="pr-0">Activity</DialogTitle>
          <ActivityMode total={total} />
        </div>
        <DialogDescription>
          {snapshot
            ? [snapshot.hostName, snapshot.osVersion, formatUptime(snapshot.uptime)].filter(Boolean).join(" · ")
            : "Live CPU, memory, disk, and network load across running sessions."}
        </DialogDescription>
      </DialogHeader>
      <DialogBody className="flex min-h-0 flex-col gap-4">
        {error ? <p className="text-xs text-destructive">{error}</p> : null}
        {snapshot && tiles ? (
          <>
            <section
              aria-label="Host activity"
              className="grid grid-cols-2 gap-2 rounded-lg bg-muted/60 p-2 max-sm:grid-cols-1"
            >
              {RESOURCES.map((item) => (
                <ResourceTile
                  key={item.key}
                  item={item}
                  selected={resource === item.key}
                  count={item.key === "cpu" ? snapshot.cpuCount : undefined}
                  tile={tiles[item.key]}
                  className="flex flex-col p-2 text-xs font-normal *:w-full [&_[data-value]]:font-medium [&_[data-value]]:text-foreground"
                />
              ))}
            </section>
            {total ? (
              <p className="text-xs text-muted-foreground">
                Host network is since boot. Session totals count running processes and open connections; exited commands
                and closed sockets aren't retained.
              </p>
            ) : null}
            {rows.some(({ load }) => load.connections && networkAmount(load, total) === undefined) ? (
              <p className="text-xs text-muted-foreground">
                Per-process network traffic isn't available here, so network ranks by active connections.
              </p>
            ) : null}
            {rows.length ? (
              <ScrollArea className="max-h-96 min-h-0" {...handlers}>
                <div className={cn(COLUMNS, "border-b px-2 pb-1.5 text-[11px] font-medium text-muted-foreground")}>
                  <span>Session</span>
                  {RESOURCES.map(({ key, label }) => (
                    <button
                      key={key}
                      type="button"
                      aria-pressed={resource === key}
                      className="text-right transition-colors hover:text-foreground focus-visible:underline focus-visible:outline-none aria-pressed:text-foreground"
                      onClick={() => publish({ resource: key })}
                    >
                      {resourceLabel(key, label, total)}
                    </button>
                  ))}
                  <span className="text-right">Connections</span>
                </div>
                <div className="divide-y divide-border/50">
                  {arrange(rows).map(({ id, session, load }) => {
                    const open = expanded.has(id);
                    const [busiest, ...others] = rankProcesses(load, resource, total);
                    return (
                      <div key={id}>
                        <div
                          className={cn(
                            COLUMNS,
                            "p-2 text-xs transition-colors hover:bg-foreground/5",
                            id === selectedId && "bg-foreground/[0.04]",
                          )}
                        >
                          <div className="flex min-w-0 items-start gap-1">
                            <button
                              type="button"
                              aria-expanded={open}
                              aria-label={`${open ? "Hide" : "Show"} processes for ${session.name}`}
                              className={cn("mt-0.5 rounded text-muted-foreground hover:text-foreground", FOCUS_RING)}
                              onClick={() => setExpanded(open ? without(expanded, id) : including(expanded, id))}
                            >
                              <ChevronRight className={cn("size-3.5 transition-transform", open && "rotate-90")} />
                            </button>
                            <button
                              type="button"
                              className={cn("min-w-0 flex-1 rounded text-left", FOCUS_RING)}
                              onClick={() => onSelectSession(session)}
                            >
                              <span className="flex items-center gap-1.5">
                                <ProviderIcon
                                  agent={session.agent}
                                  provider={session.provider}
                                  className="size-3.5 shrink-0"
                                />
                                <span className="truncate font-medium">{session.name}</span>
                              </span>
                              <span className="block truncate pl-5 text-[11px] text-muted-foreground">
                                {session.host
                                  ? `SSH to ${session.host}`
                                  : `${busiest?.command.split(" ")[0] ?? "Idle"}${others.length ? ` and ${others.length} more` : ""}`}
                              </span>
                            </button>
                          </div>
                          <LoadCells load={load} selected={resource} total={total} />
                        </div>
                        {open ? (
                          <div className="flex flex-col gap-1 bg-muted/25 py-1.5 pr-2 pl-8 text-[11px]">
                            <RemoteNote host={session.host} />
                            <Processes load={load} resource={resource} total={total} className={COLUMNS}>
                              {(process) => <LoadCells load={process} total={total} />}
                            </Processes>
                          </div>
                        ) : null}
                      </div>
                    );
                  })}
                </div>
              </ScrollArea>
            ) : (
              <p className="py-8 text-center text-sm text-muted-foreground">
                No sessions are running. Resume one to see what it uses.
              </p>
            )}
          </>
        ) : error ? null : (
          <Loading label="Measuring activity…" />
        )}
      </DialogBody>
    </>
  );
}

// The table lives only while the dialog is open, so a closed one holds no ranking and never polls.
export function ActivityDialog({
  open,
  onOpenChange,
  ...table
}: ActivityDialogProps & { open: boolean; onOpenChange: (open: boolean) => void }) {
  const content = useRef<HTMLDivElement>(null);
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent ref={content} initialFocus={content} className="sm:max-w-2xl">
        <ActionIconButton
          size="icon-sm"
          className="absolute top-2 right-10"
          tooltip="Refresh now"
          aria-label="Refresh activity"
          onClick={() => void refreshActivity()}
        >
          <RefreshCw />
        </ActionIconButton>
        <ActivityTable {...table} />
      </DialogContent>
    </Dialog>
  );
}

// One session's own share of the computer, beneath its provider usage.
export function SessionResources({ session, active }: { session: Session; active: boolean }) {
  const { snapshot, error, resource, total, collapsed } = useActivity(active);
  const load = snapshot?.sessions.find((item) => item.id === session.id);
  const responsive = (full: string, compact: string) => (
    <>
      <span className="@max-[17rem]/inspector:hidden">{full}</span>
      <span className="hidden @max-[17rem]/inspector:inline">{compact}</span>
    </>
  );
  const tile = (load: Load, key: Resource, totalMemory: number): Tile => {
    const compact = formatLoad(load, key, true, total);
    if (key === "cpu") return { value: compact, percent: load.cpu };
    if (key === "disk")
      return total
        ? {
            value: compact,
            details: load.diskReadTotal > 0 ? [[`${formatBytes(load.diskReadTotal, 1000)} read`]] : undefined,
          }
        : { value: responsive(formatDisk(load), compact) };
    if (key === "network")
      return { value: responsive(formatLoad(load, key, false, total), compact), details: connectionDetails(load) };
    const percent = (load.memory / totalMemory) * 100;
    const [divisor, unit] = unitFor(totalMemory, 1024);
    const pair = `${formatAmount(load.memory, divisor)} / ${formatAmount(totalMemory, divisor)} ${unit}`;
    return { value: responsive(pair, formatCpu(percent)), percent };
  };
  return (
    <section
      aria-label="Session resources"
      className={cn("-mx-3 mt-5 flex flex-col gap-3 border-y bg-muted/60 p-3", collapsed && "*:not-first:hidden")}
    >
      <div className="flex flex-wrap items-center gap-1.5">
        <button
          type="button"
          aria-expanded={!collapsed}
          className={cn("flex min-w-24 flex-1 items-center gap-1.5 rounded text-xs", FOCUS_RING)}
          onClick={() => publish({ collapsed: !collapsed })}
        >
          <ChevronRight className={cn("size-3.5 shrink-0 transition-transform", !collapsed && "rotate-90")} />
          <span className="font-medium">Resources</span>
          <span className="ml-auto truncate text-muted-foreground tabular-nums">
            {collapsed
              ? load && !session.host && `${formatLoad(load, "cpu", true)} CPU, ${formatLoad(load, "memory", true)}`
              : snapshot?.cpuModel}
          </span>
        </button>
        {!collapsed ? <ActivityMode total={total} /> : null}
      </div>
      <RemoteNote host={session.host} />
      {error ? <p className="text-xs text-destructive">{error}</p> : null}
      {snapshot && load ? (
        <>
          <div className="flex flex-col gap-1.5">
            {RESOURCES.map((item) => (
              <ResourceTile
                key={item.key}
                item={{ ...item, label: resourceLabel(item.key, item.label, total) }}
                selected={resource === item.key}
                tile={tile(load, item.key, snapshot.memoryTotal)}
                className="px-1.5 py-1 text-sm"
              />
            ))}
          </div>
          <div className="flex flex-col gap-1 text-xs">
            <h4 className="font-medium text-muted-foreground">
              Processes
              <span className="@max-[12rem]/inspector:hidden">
                {" "}
                by {resource === "cpu" ? "CPU" : resource === "disk" && total ? "written" : resource}
              </span>
            </h4>
            <Processes load={load} resource={resource} total={total} className="flex justify-between gap-2">
              {(process) => (
                <span
                  title={resource === "disk" ? formatDisk(process, total) : undefined}
                  className="shrink-0 text-muted-foreground tabular-nums"
                >
                  {formatLoad(process, resource, true, total)}
                </span>
              )}
            </Processes>
          </div>
        </>
      ) : error ? null : (
        <Loading label="Measuring resources…" />
      )}
    </section>
  );
}
