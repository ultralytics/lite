// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { invoke } from "@tauri-apps/api/core";
import { Check, ExternalLink, Eye, EyeOff } from "lucide-react";
import { type ReactNode, useState, useSyncExternalStore } from "react";

import { ProviderIcon } from "@/brand-icons";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupInput } from "@/components/ui/input-group";
import { Spinner } from "@/components/ui/spinner";
import { toast } from "@/components/ui/toast";
import type { UsageWindow } from "@/inspector";
import { type Agent, agentLabel, type ModelProvider, providerLabel } from "@/types";

export const AUTH_PROVIDERS = {
  codex: {
    id: "codex",
    agent: "codex",
    provider: "openai",
    variable: "OPENAI_API_KEY",
    keys: "https://platform.openai.com/api-keys",
    placeholder: "e.g., sk-proj-…",
    signIn: true,
  },
  claude: {
    id: "claude",
    agent: "claude",
    provider: undefined,
    label: "Anthropic",
    variable: "ANTHROPIC_API_KEY",
    keys: "https://platform.claude.com/settings/keys",
    placeholder: "e.g., sk-ant-api…",
    signIn: true,
  },
  deepseek: {
    id: "deepseek",
    agent: "codex",
    provider: "deepseek",
    variable: "DEEPSEEK_API_KEY",
    keys: "https://platform.deepseek.com/api_keys",
    placeholder: "e.g., sk-…",
    signIn: false,
    note: "Runs Codex against DeepSeek. Usage bills DeepSeek, not OpenAI.",
  },
  zai: {
    id: "zai",
    agent: "codex",
    provider: "zai",
    variable: "ZAI_API_KEY",
    keys: "https://z.ai/manage-apikey/apikey-list",
    placeholder: "e.g., 1a2b3c….AbCd…",
    signIn: false,
    note: "Runs Codex against Z.ai. Usage bills Z.ai, not OpenAI.",
  },
  mimo: {
    id: "mimo",
    agent: "codex",
    provider: "mimo",
    variable: "MIMO_API_KEY",
    keys: "https://platform.xiaomimimo.com/#/console/api-keys",
    placeholder: "e.g., sk-…",
    signIn: false,
    note: "Runs Codex against Xiaomi MiMo. Usage bills Xiaomi, not OpenAI.",
  },
  openrouter: {
    id: "openrouter",
    agent: "codex",
    provider: "openrouter",
    variable: "OPENROUTER_API_KEY",
    keys: "https://openrouter.ai/settings/keys",
    placeholder: "e.g., sk-or-v1-…",
    signIn: false,
    note: "Runs Codex against OpenRouter. Usage bills OpenRouter, not OpenAI.",
  },
  gemini: {
    id: "gemini",
    agent: "gemini",
    provider: undefined,
    label: "Google Gemini",
    variable: "GEMINI_API_KEY",
    keys: "https://aistudio.google.com/apikey",
    placeholder: "e.g., AQ.…",
    signIn: true,
  },
  kimi: {
    id: "kimi",
    agent: "kimi",
    provider: undefined,
    label: "Moonshot AI",
    variable: "MOONSHOT_API_KEY",
    keys: "https://platform.kimi.ai/console/api-keys",
    placeholder: "e.g., sk-…",
    signIn: true,
  },
  qwen: {
    id: "qwen",
    agent: "qwen",
    provider: undefined,
    label: "Alibaba ModelStudio",
    signIn: true,
  },
} as const satisfies Record<
  string,
  {
    id: string;
    agent: Agent;
    provider?: ModelProvider;
    label?: string;
    variable?: string;
    // Where the vendor hands out API keys, and what one of its keys starts like.
    keys?: string;
    placeholder?: string;
    signIn: boolean;
    note?: string;
  }
>;

// A vendor Lite can hold an API key for.
export type KeyProvider = Extract<(typeof AUTH_PROVIDERS)[keyof typeof AUTH_PROVIDERS], { variable: string }>;
export const KEY_PROVIDERS = Object.values(AUTH_PROVIDERS).filter(
  (option): option is KeyProvider => "variable" in option,
);

export interface ProviderAuth {
  name: string;
  account: string | null;
  keyHint: string | null;
  cliAuthMethod: "provider" | "apiKey" | null;
  identity: AccountIdentity | null;
  // The account's own week, when its CLI has cached or reported one.
  week: UsageWindow | null;
}

export interface AccountIdentity {
  email: string | null;
  organization: string | null;
  plan: string | null;
}

export function identityText({ email, organization, plan }: AccountIdentity): string {
  const tier = plan?.replace(/_/g, " ").replace(/\b\w/g, (letter) => letter.toUpperCase());
  const personal = plan && ["free", "go", "plus", "pro", "prolite", "promax", "max"].includes(plan);
  return [organization || (personal ? "Personal" : ""), tier, email].filter(Boolean).join(" · ");
}

type AccountAgent = "claude" | "codex";
const ACCOUNT_NAME = /^[a-z0-9][a-z0-9_-]{0,31}$/;
const accountsKey = (agent: AccountAgent) => `lite.${agent}Accounts.v1`;
const accountListeners = new Set<() => void>();
function storedAccounts(agent: AccountAgent): string[] {
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(accountsKey(agent)) ?? "[]");
    return Array.isArray(stored)
      ? [...new Set(stored.filter((name) => typeof name === "string" && ACCOUNT_NAME.test(name)))]
      : [];
  } catch {
    return [];
  }
}

const accountKey = (agent: AccountAgent) => `lite.newSession.${agent}Account.v1`;
const hiddenKey = (agent: AccountAgent) => `lite.${agent}DefaultHidden.v1`;
function profiles(agent: AccountAgent) {
  return {
    names: storedAccounts(agent),
    picked: localStorage.getItem(accountKey(agent)) ?? "",
    hidden: !!localStorage.getItem(hiddenKey(agent)),
  };
}

let accounts = { claude: profiles("claude"), codex: profiles("codex") };

function updateAccounts(agent: AccountAgent, { names, picked, hidden }: Partial<ReturnType<typeof profiles>>) {
  if (names) localStorage.setItem(accountsKey(agent), JSON.stringify(names));
  if (picked !== undefined) localStorage.setItem(accountKey(agent), picked);
  if (hidden !== undefined) localStorage.setItem(hiddenKey(agent), hidden ? "1" : "");
  accounts = { ...accounts, [agent]: profiles(agent) };
  for (const listener of accountListeners) listener();
}

function subscribeAccounts(listener: () => void) {
  accountListeners.add(listener);
  return () => accountListeners.delete(listener);
}

// Group local profiles by the identity the CLI reports. SSH hosts own their own sign-ins.
function accountList(
  id: string,
  auth: ProviderAuth[] | undefined,
  profile?: ReturnType<typeof profiles>,
  remote = false,
) {
  const { names = [], picked = "", hidden = false } = profile ?? {};
  const groups = new Map<
    string,
    { name: string; group: string[]; status?: ProviderAuth; label: string; workspace: string }
  >();
  for (const name of ["", ...names]) {
    const status = remote ? undefined : auth?.find((entry) => entry.name === id && entry.account === (name || null));
    if (!remote && !name && hidden && !status?.keyHint) continue;
    const identity = status?.keyHint ? null : status?.identity;
    const key = identity?.email
      ? JSON.stringify([identity.email.trim().toLowerCase(), identity.organization, identity.plan])
      : name;
    const existing = groups.get(key);
    if (existing) {
      existing.group.push(name);
      if (name !== picked) continue;
    }
    const label = identity?.email || (remote || auth ? name : "");
    const workspace = identity ? identityText({ ...identity, email: null }) : "";
    groups.set(key, { name, group: existing?.group ?? [name], status, label, workspace });
  }
  const rows = [...groups.values()];
  return { rows, selected: rows.find((row) => row.name === picked) ?? rows[0], hidden };
}

export type AccountRow = ReturnType<typeof accountList>["rows"][number];

export function useAccounts(auth?: ProviderAuth[], remote = false) {
  const stored = useSyncExternalStore(subscribeAccounts, () => accounts);
  return (id: string) => accountList(id, auth, id === "claude" || id === "codex" ? stored[id] : undefined, remote);
}

// Adds an account to the list without making it the one new sessions start on.
export function addAccount(agent: AccountAgent, name: string) {
  const { names } = accounts[agent];
  if (name && !names.includes(name)) updateAccounts(agent, { names: [...names, name] });
}

export function pickAccount(agent: AccountAgent, picked: string) {
  const { names } = accounts[agent];
  updateAccounts(agent, { picked, names: picked && !names.includes(picked) ? [...names, picked] : undefined });
}

export function restoreDefault(agent: AccountAgent) {
  updateAccounts(agent, { hidden: false, picked: "" });
}

export function removeAccount(agent: AccountAgent, group: string[]) {
  const { names, picked, hidden } = accounts[agent];
  updateAccounts(agent, {
    names: names.filter((name) => !group.includes(name)),
    hidden: hidden || group.includes(""),
    picked: group.includes(picked) ? "" : picked,
  });
  const id = toast.add({
    title: "Account removed from Lite",
    description: "Existing sessions and CLI sign-ins are unchanged.",
    actionProps: {
      children: "Undo",
      onClick: () => {
        updateAccounts(agent, {
          names: [...new Set([...accounts[agent].names, ...group.filter(Boolean)])],
          hidden: group.includes("") ? false : accounts[agent].hidden,
          picked,
        });
        toast.close(id);
      },
    },
  });
}

export function newAccount(agent: AccountAgent, remote = false) {
  const account = `account-${crypto.randomUUID().slice(0, 12)}`;
  if (remote) pickAccount(agent, account);
  return { agent, account };
}

export function readProviderAuth({ claude, codex } = accounts) {
  return invoke<ProviderAuth[]>("provider_auth", { accounts: { claude: claude.names, codex: codex.names } });
}

export async function finishSignIn(agent: AccountAgent, account?: string, select = true) {
  const current = accounts[agent];
  if (!account || current.names.includes(account)) return;
  const profile = { ...current, names: [...current.names, account] };
  const auth = await readProviderAuth({ ...accounts, [agent]: profile });
  const row = accountList(agent, auth, profile).rows.find((item) => item.group.includes(account));
  if (!row?.status?.cliAuthMethod) {
    toast.add({
      title: "Sign-in did not complete",
      description: "No account was added. Try Add account again.",
      type: "error",
    });
    return;
  }
  if (select) pickAccount(agent, row.name);
  else addAccount(agent, row.name);
  toast.add({
    title: row.name === account ? "Account added" : "Account already added",
    description: row.status.identity && identityText(row.status.identity),
  });
  return { auth, row };
}

// The vendor a provider belongs to. A Codex provider is named by types.ts, which owns every ModelProvider
// label already; only a harness Lite has no ModelProvider for carries a name of its own.
export function providerName(option: { provider?: ModelProvider; label?: string }): string {
  return option.provider ? providerLabel(option.provider) : (option.label ?? "");
}

// How a new-session row's provider is connected: a key Lite saved, a key in the CLI's own configuration, or
// the CLI's sign-in, in the order they take priority.
export function ProviderAuthDescription({
  provider,
  status,
}: {
  provider: (typeof AUTH_PROVIDERS)[keyof typeof AUTH_PROVIDERS];
  status?: ProviderAuth;
}) {
  const hint = status?.keyHint;
  if (!status) return "Checking…";
  if (provider.agent === "gemini" && !hint) return "Sign-in managed by Antigravity";
  if (!hint && !status.cliAuthMethod) return "Not set up";
  const text = hint
    ? "API key saved in Lite"
    : status.cliAuthMethod === "apiKey"
      ? `API key in ${agentLabel(provider.agent)}’s configuration`
      : status.identity
        ? `Signed in · ${identityText(status.identity)}`
        : "Signed in";
  // The check says signed in and the account menu names the workspace, so a signed-in row shows who.
  const signedInAs = !hint && status.cliAuthMethod === "provider" ? status.identity?.email : undefined;
  return (
    <span className="flex min-w-0 items-center gap-1.5" title={text}>
      <Check className="size-3.5 shrink-0" />
      <span className="truncate">{signedInAs || text}</span>
    </span>
  );
}

// Adding or replacing one vendor's key: what it is for, where to get one, and the key itself. Settings and
// the new-session dialog both open this, so a vendor's key is only ever entered here. The key is saved
// the moment the user confirms; onSaved then does whatever the key was wanted for.
export function ApiKeyDialog({
  provider,
  replacing,
  saveLabel = replacing ? "Replace key" : "Save key",
  footer,
  onClose,
  onSaved,
}: {
  provider?: KeyProvider;
  replacing: boolean;
  saveLabel?: string;
  footer?: ReactNode;
  onClose: () => void;
  onSaved: () => Promise<void> | void;
}) {
  const [key, setKey] = useState("");
  const [shown, setShown] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  function close() {
    setKey("");
    setError("");
    onClose();
  }
  async function save() {
    if (!provider || !key.trim()) return;
    setSaving(true);
    setError("");
    try {
      await invoke("save_api_key", { name: provider.id, key: key.trim() });
      setKey("");
      onClose();
      await onSaved();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setSaving(false);
    }
  }
  return (
    <Dialog open={Boolean(provider)} onOpenChange={(open) => !open && !saving && close()}>
      {provider ? (
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2">
              <ProviderIcon agent={provider.agent} provider={provider.provider} className="size-5" />
              {replacing ? "Replace" : "Add"} {providerName(provider)} API key
            </DialogTitle>
            <DialogDescription>
              {"note" in provider ? provider.note : `${agentLabel(provider.agent)} uses it instead of its own sign-in.`}{" "}
              <button
                type="button"
                className="inline-flex items-center gap-1 text-foreground underline underline-offset-4"
                onClick={() => void invoke("open_url", { url: provider.keys })}
              >
                Get an API key
                <ExternalLink aria-hidden="true" className="size-3" />
              </button>
            </DialogDescription>
          </DialogHeader>
          <form
            className="space-y-1.5"
            onSubmit={(event) => {
              event.preventDefault();
              void save();
            }}
          >
            <InputGroup>
              <InputGroupInput
                autoFocus
                type={shown ? "text" : "password"}
                value={key}
                className="font-mono"
                placeholder={provider.placeholder}
                aria-label={`${providerName(provider)} API key`}
                autoComplete="off"
                disabled={saving}
                onChange={(event) => setKey(event.target.value)}
              />
              <InputGroupAddon align="inline-end">
                <InputGroupButton
                  size="icon-xs"
                  aria-label={shown ? "Hide the key" : "Show the key"}
                  onClick={() => setShown((current) => !current)}
                >
                  {shown ? <EyeOff /> : <Eye />}
                </InputGroupButton>
              </InputGroupAddon>
            </InputGroup>
            <p className="text-xs text-muted-foreground">
              Kept on this computer and handed to {agentLabel(provider.agent)} as{" "}
              <span className="font-mono">{provider.variable}</span>.
            </p>
            {error ? <p className="text-xs text-destructive">{error}</p> : null}
          </form>
          <DialogFooter className="items-center sm:justify-between">
            <span>{footer}</span>
            <span className="flex gap-2">
              <Button type="button" variant="outline" disabled={saving} onClick={close}>
                Cancel
              </Button>
              <Button type="button" disabled={saving || !key.trim()} onClick={() => void save()}>
                {saving ? <Spinner /> : null}
                {saveLabel}
              </Button>
            </span>
          </DialogFooter>
        </DialogContent>
      ) : null}
    </Dialog>
  );
}
