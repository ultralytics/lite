// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { invoke } from "@tauri-apps/api/core";
import {
  Check,
  ChevronDown,
  ExternalLink,
  Info,
  Keyboard,
  KeyRound,
  LifeBuoy,
  Moon,
  Pencil,
  Plus,
  RefreshCw,
  RotateCcw,
  Scale,
  SlidersHorizontal,
  Sun,
  Trash2,
} from "lucide-react";
import { type ReactNode, useCallback, useEffect, useState } from "react";

import { GitHubLogomark, ProviderIcon, UltralyticsLogomark } from "@/brand-icons";
import { ActionIconButton, Button } from "@/components/ui/button";
import {
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Item, ItemActions, ItemContent, ItemDescription, ItemGroup, ItemMedia, ItemTitle } from "@/components/ui/item";
import { Spinner } from "@/components/ui/spinner";
import { Switch } from "@/components/ui/switch";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  ACCOUNT_AGENTS,
  ApiKeyDialog,
  AUTH_PROVIDERS,
  isAccountAgent,
  KEY_PROVIDERS,
  type KeyProvider,
  newAccount,
  type ProviderAuth,
  providerName,
  readProviderAuth,
  removeAccount,
  restoreDefault,
  useAccounts,
} from "@/provider-auth";
import {
  eventCombo,
  FIXED_SHORTCUTS,
  fixedShortcut,
  IS_MAC,
  SHORTCUT_IDS,
  SHORTCUTS,
  ShortcutCaps,
  type ShortcutId,
  saveShortcuts,
  setShortcutKeys,
  shortcutKeys,
  shortcutText,
  useShortcutKeys,
} from "@/shortcuts";
import type { Theme } from "@/theme";
import {
  agentLabel,
  type PermissionKind,
  type PermissionState,
  type PermissionStatus,
  permissionState,
  type SignInTarget,
  sessionLabel,
  tilde,
} from "@/types";

// A row inside a section's list: the list draws the frame, each row only the line above it.
const ROW = "rounded-none border-x-0 border-b-0 first:border-t-0";

const PANEL = "min-w-0 space-y-6 overflow-y-auto overscroll-contain px-1";

const SIGN_INS = Object.values(AUTH_PROVIDERS).filter((option) => option.signIn);

// One shortcut row: the caps it answers to, which turn into a recorder on a click and take the next
// chord pressed. A chord another shortcut already holds, or one without a modifier, is refused with a
// reason; Escape or leaving the row keeps what was there.
function ShortcutRow({
  id,
  recording,
  onRecord,
}: {
  id: ShortcutId;
  recording: boolean;
  onRecord: (recording: boolean) => void;
}) {
  const keys = useShortcutKeys(id);
  const [error, setError] = useState("");
  const { label } = SHORTCUTS[id];
  return (
    <Item role="listitem" variant="outline" size="xs" className={ROW}>
      <ItemContent>
        <ItemTitle className="font-normal">{label}</ItemTitle>
      </ItemContent>
      {error ? (
        <span role="alert" className="text-xs text-destructive">
          {error}
        </span>
      ) : null}
      {keys && keys !== SHORTCUTS[id].keys ? (
        <ActionIconButton
          size="icon-xs"
          tooltip="Reset to default"
          aria-label={`Reset the ${label} shortcut`}
          onClick={() => {
            setError("");
            setShortcutKeys(id, null);
          }}
        >
          <RotateCcw />
        </ActionIconButton>
      ) : null}
      <button
        type="button"
        data-recording={recording || undefined}
        aria-label={recording ? `Press the new keys for ${label}` : `Change the ${label} shortcut, ${shortcutText(id)}`}
        className={`flex h-7 min-w-24 items-center justify-end rounded-md px-1.5 outline-none focus-visible:ring-2 focus-visible:ring-ring ${recording ? "bg-muted text-xs text-muted-foreground" : "hover:bg-muted"}`}
        onClick={() => {
          setError("");
          onRecord(!recording);
        }}
        onBlur={() => onRecord(false)}
        onKeyDown={(event) => {
          if (!recording) return;
          event.preventDefault();
          event.stopPropagation();
          if (event.key === "Escape") {
            onRecord(false);
            return;
          }
          const combo = eventCombo(event.nativeEvent);
          if (!combo && (IS_MAC ? event.ctrlKey && event.key !== "Control" : event.metaKey)) {
            setError(IS_MAC ? "Control is only available with Tab." : "Do not hold Meta with the shortcut.");
            return;
          }
          if (!combo) return;
          if (!/^(Mod|Alt|Control)\+/.test(combo)) {
            setError(`Hold ${IS_MAC ? "⌘ or ⌥" : "Ctrl or Alt"} with the key.`);
            return;
          }
          const taken = SHORTCUT_IDS.find((other) => other !== id && shortcutKeys(other) === combo);
          const fixed = fixedShortcut(combo, id);
          if (taken || fixed) {
            setError(`Already used by ${taken ? SHORTCUTS[taken].label : fixed?.label}.`);
            return;
          }
          setError("");
          setShortcutKeys(id, combo);
          onRecord(false);
        }}
      >
        {recording ? "Press keys…" : <ShortcutCaps keys={keys} />}
      </button>
    </Item>
  );
}

// A titled group of settings drawn as one list with divided rows, the way system settings group them.
function Section({
  title,
  description,
  action,
  children,
}: {
  title: string;
  description?: string;
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="space-y-2">
      <div className="flex items-end justify-between gap-4 px-1">
        <div className="min-w-0">
          <h3 className="text-sm font-medium">{title}</h3>
          {description ? <p className="text-xs text-muted-foreground">{description}</p> : null}
        </div>
        {action}
      </div>
      <ItemGroup className="gap-0 rounded-lg border">{children}</ItemGroup>
    </section>
  );
}

// One setting: what it is and what it does on the left, its control on the right.
function Setting({
  title,
  description,
  media,
  children,
}: {
  title: ReactNode;
  description: ReactNode;
  media?: ReactNode;
  children: ReactNode;
}) {
  return (
    <Item role="listitem" variant="outline" className={ROW}>
      {media ? <ItemMedia variant="icon">{media}</ItemMedia> : null}
      <ItemContent className="min-w-0">
        <ItemTitle>{title}</ItemTitle>
        <ItemDescription className="truncate">{description}</ItemDescription>
      </ItemContent>
      <ItemActions>{children}</ItemActions>
    </Item>
  );
}

export function SettingsDialog({
  tab = "general",
  onOpenChange,
  onSignIn,
  notifications,
  onNotificationsChange,
  permissions,
  onRequestPermission,
  onRefreshPermissions,
  onOpenOnboarding,
  keepAwake,
  onKeepAwakeChange,
  remoteSsh,
  onRemoteSshChange,
  theme,
  onThemeChange,
  terminalFont,
  onTerminalFontChange,
  onResetAppearance,
  versionBadge,
  commit,
  built,
  repo,
  onCheckForUpdates,
  onFileBrowserChange,
}: {
  // The tab the dialog opens on.
  tab?: string;
  onOpenChange: (open: boolean) => void;
  onSignIn: (target: SignInTarget) => void;
  notifications: boolean;
  onNotificationsChange: (enabled: boolean) => Promise<void>;
  permissions: PermissionStatus[];
  onRequestPermission: (kind: PermissionKind) => Promise<PermissionState>;
  onRefreshPermissions: () => Promise<PermissionStatus[]>;
  onOpenOnboarding: () => void;
  keepAwake: boolean;
  onKeepAwakeChange: (enabled: boolean) => void;
  remoteSsh: boolean;
  onRemoteSshChange: (enabled: boolean) => void;
  theme: Theme;
  onThemeChange: (theme: Theme) => void;
  terminalFont: string;
  onTerminalFontChange: (font: string) => void;
  onResetAppearance: () => void;
  versionBadge: ReactNode;
  commit?: string;
  built: string;
  repo: string;
  onCheckForUpdates: () => void;
  onFileBrowserChange: () => void;
}) {
  const [auth, setAuth] = useState<ProviderAuth[]>();
  const [hideHidden, setHideHidden] = useState<boolean>();
  const [repositories, setRepositories] = useState("");
  const [fonts, setFonts] = useState<string[]>([]);
  // The vendor whose key is being added or replaced.
  const [keying, setKeying] = useState<KeyProvider>();
  const accounts = useAccounts(auth);
  const [confirmReset, setConfirmReset] = useState(false);
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const [recording, setRecording] = useState<ShortcutId | null>(null);
  const allowed = (kind: PermissionKind) => permissionState(permissions, kind) === "authorized";
  const notificationsDenied = permissionState(permissions, "notifications") === "denied";

  // The keys Lite holds, one per vendor, in the vendors' own order.
  const saved = KEY_PROVIDERS.flatMap((option) => {
    const status = auth?.find((entry) => entry.name === option.id);
    return status?.keyHint ? [{ option, status }] : [];
  });

  const read = useCallback(async () => {
    setAuth(await readProviderAuth());
  }, []);

  useEffect(() => {
    setError("");
    void Promise.all([
      read(),
      onRefreshPermissions(),
      invoke<boolean>("hide_hidden_files").then(setHideHidden),
      invoke<string>("repositories_directory").then(setRepositories),
    ]).catch((reason) => setError(String(reason)));
  }, [read, onRefreshPermissions]);

  async function update(id: string, change: () => Promise<unknown>) {
    setError("");
    setBusy(id);
    try {
      await change();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy("");
    }
  }

  async function remove(id: string) {
    await invoke("delete_api_key", { name: id });
    await read();
  }

  async function changeRepositories(reset: boolean) {
    const chosen = await invoke<string | null>("choose_repositories_directory", { reset });
    if (chosen) setRepositories(chosen);
  }

  async function changeHideHidden(hide: boolean) {
    await invoke("set_hide_hidden_files", { hide });
    setHideHidden(hide);
    onFileBrowserChange();
  }

  async function resetSettings() {
    setConfirmReset(false);
    await changeRepositories(true);
    await changeHideHidden(false);
    onResetAppearance();
    onKeepAwakeChange(false);
    onRemoteSshChange(false);
    saveShortcuts({});
    if (allowed("notifications") && !notifications) await onNotificationsChange(true);
  }

  return (
    <Dialog open onOpenChange={onOpenChange}>
      <DialogContent className="sm:h-[min(45rem,calc(100dvh-2rem))] sm:max-w-4xl">
        <DialogHeader>
          <DialogTitle>Settings</DialogTitle>
          <DialogDescription className="sr-only">
            Change how Lite looks, runs sessions, signs in, and answers the keyboard.
          </DialogDescription>
        </DialogHeader>
        {error ? (
          <p role="alert" className="rounded-lg bg-destructive/10 px-3 py-2 text-sm text-destructive">
            {error}
          </p>
        ) : null}
        <DialogBody className="overflow-y-hidden">
          <Tabs defaultValue={tab} orientation="vertical" className="h-full gap-5">
            <TabsList
              aria-label="Settings"
              className="w-36 shrink-0 items-stretch gap-1 bg-transparent p-0 *:h-8 *:flex-none *:px-2.5 *:hover:bg-muted/60 *:data-active:bg-muted *:data-active:shadow-none"
            >
              <TabsTrigger value="general">
                <SlidersHorizontal />
                General
              </TabsTrigger>
              <TabsTrigger value="accounts">
                <KeyRound />
                Accounts
              </TabsTrigger>
              <TabsTrigger value="shortcuts">
                <Keyboard />
                Shortcuts
              </TabsTrigger>
              <TabsTrigger value="about">
                <Info />
                About
              </TabsTrigger>
            </TabsList>
            <TabsContent value="general" className={PANEL}>
              <Section title="Appearance">
                <Setting title="Theme" description="How Lite and its terminals look.">
                  <fieldset aria-label="Theme" className="flex rounded-lg border-0 bg-muted p-0.5">
                    {(
                      [
                        ["light", Sun, "Light"],
                        ["dark", Moon, "Dark"],
                      ] as const
                    ).map(([value, Icon, label]) => (
                      <Button
                        key={value}
                        size="sm"
                        variant={theme === value ? "outline" : "ghost"}
                        aria-pressed={theme === value}
                        className={theme === value ? "shadow-xs" : "text-muted-foreground"}
                        onClick={() => onThemeChange(value)}
                      >
                        <Icon />
                        {label}
                      </Button>
                    ))}
                  </fieldset>
                </Setting>
                <Setting title="Terminal font" description="The monospace font terminals use.">
                  {/* The installed fonts are read when the menu opens, so a font installed since shows up. */}
                  <DropdownMenu
                    onOpenChange={(open) => {
                      if (open)
                        void invoke<string[]>("monospace_fonts")
                          .then(setFonts)
                          .catch((reason) => setError(String(reason)));
                    }}
                  >
                    <DropdownMenuTrigger
                      render={
                        <Button variant="outline" size="sm" className="max-w-48">
                          <span className="truncate">{terminalFont || "System default"}</span>
                          <ChevronDown />
                        </Button>
                      }
                    />
                    <DropdownMenuContent align="end" className="w-64">
                      <DropdownMenuRadioGroup
                        value={terminalFont}
                        onValueChange={(font) => onTerminalFontChange(font as string)}
                      >
                        <DropdownMenuRadioItem value="">System default</DropdownMenuRadioItem>
                        {fonts.map((font) => (
                          <DropdownMenuRadioItem key={font} value={font} style={{ fontFamily: `"${font}"` }}>
                            <span className="truncate" title={font}>
                              {font}
                            </span>
                          </DropdownMenuRadioItem>
                        ))}
                      </DropdownMenuRadioGroup>
                    </DropdownMenuContent>
                  </DropdownMenu>
                </Setting>
              </Section>
              <Section title="Sessions">
                <Setting
                  title="Repositories folder"
                  description={
                    <span className="font-mono text-xs" title={repositories}>
                      {repositories ? tilde(repositories) : "…"}
                    </span>
                  }
                >
                  <ActionIconButton
                    size="icon-sm"
                    tooltip="Reset to default"
                    aria-label="Reset the repositories folder"
                    disabled={!!busy}
                    onClick={() => void update("repositories", () => changeRepositories(true))}
                  >
                    <RotateCcw />
                  </ActionIconButton>
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={!!busy}
                    onClick={() => void update("repositories", () => changeRepositories(false))}
                  >
                    Change…
                  </Button>
                </Setting>
                <Setting title="SSH hosts" description="Offer an SSH tab when starting a session.">
                  <Switch aria-label="SSH hosts" checked={remoteSsh} onCheckedChange={onRemoteSshChange} />
                </Setting>
                <Setting title="Keep computer awake" description="Prevent sleep while any session is working.">
                  <Switch aria-label="Keep computer awake" checked={keepAwake} onCheckedChange={onKeepAwakeChange} />
                </Setting>
              </Section>
              {permissions.length ? (
                <Section
                  title="Permissions"
                  action={
                    permissions.every(({ state }) => state === "authorized") ? null : (
                      <Button variant="ghost" size="sm" onClick={onOpenOnboarding}>
                        Set up…
                      </Button>
                    )
                  }
                >
                  <Setting
                    title="Full Disk Access"
                    description="Let agents and the file browser read protected folders without prompts."
                  >
                    {allowed("fullDiskAccess") ? (
                      <span className="flex h-7 items-center gap-1.5 text-sm text-muted-foreground">
                        <Check className="size-4 text-success" />
                        Allowed
                      </span>
                    ) : (
                      <Button
                        variant="outline"
                        size="sm"
                        disabled={!!busy}
                        onClick={() => void update("fullDiskAccess", () => onRequestPermission("fullDiskAccess"))}
                      >
                        Enable Full Disk Access
                      </Button>
                    )}
                  </Setting>
                  <Setting
                    title="Notifications"
                    description={
                      notificationsDenied
                        ? "Blocked in macOS System Settings."
                        : "Tell you when a background session is ready."
                    }
                  >
                    {notificationsDenied ? (
                      <Button
                        variant="outline"
                        size="sm"
                        disabled={!!busy}
                        onClick={() => void update("notifications", () => onRequestPermission("notifications"))}
                      >
                        Open Settings
                      </Button>
                    ) : (
                      <Switch
                        aria-label="Notifications"
                        checked={notifications && allowed("notifications")}
                        disabled={!!busy}
                        onCheckedChange={(checked) =>
                          void update("notifications", () => onNotificationsChange(checked))
                        }
                      />
                    )}
                  </Setting>
                </Section>
              ) : null}
              <Section title="File browser">
                <Setting
                  title="Show hidden files"
                  description="Include files and folders whose names begin with a period."
                >
                  <Switch
                    aria-label="Show hidden files"
                    checked={hideHidden === false}
                    disabled={hideHidden === undefined || !!busy}
                    onCheckedChange={(show) => void update("hidden-files", () => changeHideHidden(!show))}
                  />
                </Setting>
              </Section>
              <Button variant="outline" size="sm" disabled={!!busy} onClick={() => setConfirmReset(true)}>
                <RotateCcw /> Reset to defaults…
              </Button>
              <Dialog open={confirmReset} onOpenChange={setConfirmReset}>
                <DialogContent>
                  <DialogHeader>
                    <DialogTitle>Reset to defaults?</DialogTitle>
                    <DialogDescription>
                      Restore General settings, zoom levels and keyboard shortcuts. Your sessions, accounts, API keys
                      and files will stay in place.
                    </DialogDescription>
                  </DialogHeader>
                  <DialogFooter>
                    <Button variant="outline" onClick={() => setConfirmReset(false)}>
                      Cancel
                    </Button>
                    <Button onClick={() => void update("reset", resetSettings)}>Reset settings</Button>
                  </DialogFooter>
                </DialogContent>
              </Dialog>
            </TabsContent>
            <TabsContent value="accounts" className={PANEL}>
              <Section
                title="API keys"
                description="One key per vendor, kept on this computer. A saved key comes before the vendor’s sign-in."
                action={
                  <DropdownMenu>
                    <DropdownMenuTrigger
                      render={
                        <Button size="sm" className="shrink-0">
                          <Plus />
                          Add key
                        </Button>
                      }
                    />
                    <DropdownMenuContent align="end" className="w-52">
                      {KEY_PROVIDERS.map((option) => (
                        <DropdownMenuItem key={option.id} onClick={() => setKeying(option)}>
                          <ProviderIcon agent={option.agent} provider={option.provider} className="size-4" />
                          {providerName(option)}
                        </DropdownMenuItem>
                      ))}
                    </DropdownMenuContent>
                  </DropdownMenu>
                }
              >
                {saved.length ? (
                  saved.map(({ option, status }) => (
                    <Setting
                      key={option.id}
                      media={<ProviderIcon agent={option.agent} provider={option.provider} className="size-5" />}
                      title={providerName(option)}
                      description={
                        <>
                          <span className="font-mono">{status.keyHint}…</span> · Used by {agentLabel(option.agent)}
                        </>
                      }
                    >
                      <ActionIconButton
                        size="icon-sm"
                        tooltip={`Replace the ${providerName(option)} key`}
                        aria-label={`Replace the ${providerName(option)} key`}
                        onClick={() => setKeying(option)}
                      >
                        <Pencil />
                      </ActionIconButton>
                      <ActionIconButton
                        size="icon-sm"
                        className="hover:text-destructive"
                        tooltip={`Remove the ${providerName(option)} key`}
                        aria-label={`Remove the ${providerName(option)} key`}
                        disabled={busy === option.id}
                        onClick={() => void update(option.id, () => remove(option.id))}
                      >
                        {busy === option.id ? <Spinner /> : <Trash2 />}
                      </ActionIconButton>
                    </Setting>
                  ))
                ) : (
                  <Item role="listitem" className="justify-center py-6 text-muted-foreground">
                    {auth ? "No API keys yet. Add one to use a vendor without signing in through its CLI." : "…"}
                  </Item>
                )}
              </Section>
              <Section
                title="Sign-ins"
                description="Removing an account keeps existing sessions and CLI sign-ins intact."
                action={
                  <DropdownMenu>
                    <DropdownMenuTrigger
                      render={
                        <Button size="sm" variant="outline">
                          <Plus />
                          Add account
                        </Button>
                      }
                    />
                    <DropdownMenuContent align="end">
                      {ACCOUNT_AGENTS.filter((agent) => accounts(agent).hidden).map((agent) => (
                        <DropdownMenuItem key={`restore-${agent}`} onClick={() => restoreDefault(agent)}>
                          <RotateCcw /> Restore default {agentLabel(agent)} account
                        </DropdownMenuItem>
                      ))}
                      {ACCOUNT_AGENTS.map((agent) => (
                        <DropdownMenuItem key={agent} onClick={() => onSignIn(newAccount(agent))}>
                          <ProviderIcon agent={agent} className="size-4" />
                          {agentLabel(agent)}
                        </DropdownMenuItem>
                      ))}
                    </DropdownMenuContent>
                  </DropdownMenu>
                }
              >
                {SIGN_INS.flatMap((option) =>
                  accounts(option.id).rows.map(({ name, status, label, workspace, group }) => {
                    const account = name || undefined;
                    const signedIn = status?.cliAuthMethod === "provider";
                    const accountAgent = isAccountAgent(option.agent) ? option.agent : undefined;
                    return (
                      <Setting
                        key={account ? `${option.id}-${account}` : option.id}
                        media={<ProviderIcon agent={option.agent} provider={option.provider} className="size-5" />}
                        title={sessionLabel({ agent: option.agent, account: label })}
                        description={
                          !auth ? (
                            "Checking…"
                          ) : signedIn ? (
                            <span className="flex items-center gap-1.5">
                              <Check className="size-3.5 text-success" />
                              {workspace || "Signed in"}
                            </span>
                          ) : status?.cliAuthMethod === "apiKey" ? (
                            `API key in ${agentLabel(option.agent)}’s configuration`
                          ) : (
                            "Not signed in"
                          )
                        }
                      >
                        {auth && (account || (signedIn && !status?.keyHint)) && accountAgent && (
                          <ActionIconButton
                            size="icon-sm"
                            className="hover:text-destructive"
                            tooltip="Remove from Lite"
                            aria-label={`Remove the ${label || "default"} ${agentLabel(accountAgent)} account`}
                            onClick={() => removeAccount(accountAgent, group)}
                          >
                            <Trash2 />
                          </ActionIconButton>
                        )}
                        <Button variant="outline" size="sm" onClick={() => onSignIn({ agent: option.agent, account })}>
                          {signedIn ? "Sign in again" : "Sign in"}
                        </Button>
                      </Setting>
                    );
                  }),
                )}
              </Section>
              <ApiKeyDialog
                provider={keying}
                replacing={saved.some(({ option }) => option.id === keying?.id)}
                onClose={() => setKeying(undefined)}
                onSaved={read}
              />
            </TabsContent>
            <TabsContent value="shortcuts" className={PANEL}>
              <Section
                title="Customizable"
                description="Click a shortcut and press new keys. Native editing shortcuts stay active."
              >
                {SHORTCUT_IDS.map((id) => (
                  <ShortcutRow
                    key={id}
                    id={id}
                    recording={recording === id}
                    onRecord={(on) => setRecording((current) => (on ? id : current === id ? null : current))}
                  />
                ))}
              </Section>
              {FIXED_SHORTCUTS.map(({ title, rows }) => (
                <Section key={title} title={title}>
                  {rows.map(({ label, keys }) => (
                    <Item key={label} role="listitem" variant="outline" size="xs" className={ROW}>
                      <ItemContent>
                        <ItemTitle className="font-normal">{label}</ItemTitle>
                      </ItemContent>
                      <span className="flex items-center gap-1.5 pr-1.5">
                        {keys.map((combo, index) => (
                          <span key={combo} className="flex items-center gap-1.5">
                            {index ? <span className="text-xs text-muted-foreground">/</span> : null}
                            <ShortcutCaps keys={combo} />
                          </span>
                        ))}
                      </span>
                    </Item>
                  ))}
                </Section>
              ))}
            </TabsContent>
            <TabsContent value="about" className={PANEL}>
              <div className="flex flex-col items-center pt-2 text-center">
                <UltralyticsLogomark className="size-14" />
                <div className="mt-3 flex items-center gap-2">
                  <h2 className="text-xl font-semibold">Lite</h2>
                  {versionBadge}
                </div>
                <p className="mt-1 max-w-sm text-sm text-muted-foreground">
                  A fast, local workspace for AI coding agents, with no indexing, telemetry, or cloud service.
                </p>
                <Button
                  variant="outline"
                  size="sm"
                  className="mt-4"
                  onClick={() => {
                    onOpenChange(false);
                    onCheckForUpdates();
                  }}
                >
                  <RefreshCw />
                  Check for updates
                </Button>
              </div>
              <Section title="Details">
                {commit ? (
                  <Setting title="Revision" description={<span className="font-mono">{commit}</span>}>
                    {null}
                  </Setting>
                ) : null}
                {built ? (
                  <Setting title="Built" description={built}>
                    {null}
                  </Setting>
                ) : null}
                {repo ? (
                  <Setting
                    title="Working tree"
                    description={
                      <span className="font-mono" title={repo}>
                        {repo}
                      </span>
                    }
                  >
                    {null}
                  </Setting>
                ) : null}
                <Setting
                  media={<GitHubLogomark />}
                  title="Open source"
                  description="AGPL-3.0 · github.com/ultralytics/lite"
                >
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => void invoke("open_url", { url: "https://github.com/ultralytics/lite" })}
                  >
                    View repository
                    <ExternalLink />
                  </Button>
                </Setting>
                <Setting
                  media={<LifeBuoy />}
                  title="Support"
                  description="Report a bug, request a feature, or ask a question"
                >
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => void invoke("open_url", { url: "https://github.com/ultralytics/lite/issues" })}
                  >
                    View issues
                    <ExternalLink />
                  </Button>
                </Setting>
                <Setting media={<Scale />} title="Legal" description="Ultralytics terms of service">
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() =>
                      void invoke("open_url", { url: "https://www.ultralytics.com/legal/terms-of-service" })
                    }
                  >
                    View terms
                    <ExternalLink />
                  </Button>
                </Setting>
              </Section>
            </TabsContent>
          </Tabs>
        </DialogBody>
      </DialogContent>
    </Dialog>
  );
}
