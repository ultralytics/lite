// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

// Preloaded by bunfig.toml: a DOM, the Tauri IPC boundary, and every module in src loaded once.

import { GlobalRegistrator } from "@happy-dom/global-registrator";

GlobalRegistrator.register({ url: "http://localhost/" });
// happy-dom draws no canvas, and xterm paints its overview ruler on one: a context that accepts every call
HTMLCanvasElement.prototype.getContext = (() =>
  new Proxy({}, { get: (context, key) => Reflect.get(context, key) ?? (() => ({ width: 0 })) })) as never;
const { mockIPC, mockWindows } = await import("@tauri-apps/api/mocks");

// Vite's eager `?url` glob: each matching file maps to its own URL
Object.assign(globalThis, {
  importMetaGlob: (pattern: string) =>
    Object.fromEntries([...new Bun.Glob(pattern.slice(1)).scanSync()].map((path) => [`/${path}`, `/${path}`])),
});

// Native commands answer from this table; a test replaces entries to stage what Rust would return
export const ipc: Record<string, (args: Record<string, unknown>) => unknown> = {
  agent_availability: () => ({ available: true, installable: false, detail: "" }),
  codex_pickers: () => [],
  default_directory: () => ({ id: "home", path: "/home/lite", host: null }),
  directory_probe: ({ path }) => ({
    exists: true,
    isDirectory: true,
    repository: { branch: "main", root: path, worktree: `${path}-worktree-1` },
  }),
  follow_directory: ({ path }) => ({ id: `root:${path}`, path, host: null }),
  github_repositories: () => ({ signedIn: true, repositories: [] }),
  monospace_fonts: () => ["Menlo"],
  permission_statuses: () => [],
  provider_auth: () => [],
  repositories_directory: () => "/home/lite/repos",
  request_permission: () => "authorized",
  reveal_app: () => null,
};
export const calls: [string, Record<string, unknown>][] = [];
mockWindows("main");
mockIPC(
  (cmd, args) => {
    calls.push([cmd, args as Record<string, unknown>]);
    return ipc[cmd]?.(args as Record<string, unknown>) ?? null;
  },
  { shouldMockEvents: true },
);

// Bun reports only modules a test loads, so load all of src to count untested files as uncovered.
// main.tsx mounts the app into #root, which tests/app.test.tsx then drives.
document.body.innerHTML = '<div id="root"></div>';
for (const path of [...new Bun.Glob("src/**/*.{ts,tsx}").scanSync()].sort()) await import(`../${path}`);
