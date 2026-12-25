<a href="https://www.ultralytics.com"><img src="https://raw.githubusercontent.com/ultralytics/assets/main/logo/Ultralytics_Logotype_Original.svg" width="320" alt="Ultralytics logo"></a>

[English](README.md) | [简体中文](README.zh-CN.md)

# ⚡ Ultralytics Lite

[![Ultralytics Actions](https://github.com/ultralytics/lite/actions/workflows/format.yml/badge.svg)](https://github.com/ultralytics/lite/actions/workflows/format.yml)
[![CI](https://github.com/ultralytics/lite/actions/workflows/ci.yml/badge.svg)](https://github.com/ultralytics/lite/actions/workflows/ci.yml)
[![Codecov](https://codecov.io/gh/ultralytics/lite/branch/main/graph/badge.svg)](https://codecov.io/gh/ultralytics/lite)

[![Ultralytics Discord](https://img.shields.io/discord/1089800235347353640?logo=discord&logoColor=white&label=Discord&color=blue)](https://discord.com/invite/ultralytics)
[![Ultralytics Forums](https://img.shields.io/discourse/users?server=https%3A%2F%2Fcommunity.ultralytics.com&logo=discourse&label=Forums&color=blue)](https://community.ultralytics.com)
[![Ultralytics Reddit](https://img.shields.io/reddit/subreddit-subscribers/ultralytics?style=flat&logo=reddit&logoColor=white&label=Reddit&color=blue)](https://reddit.com/r/ultralytics)

Lite is a fast, local workspace for [Claude Code](https://code.claude.com/docs/en/overview), [Codex](https://learn.chatgpt.com/docs/codex/cli) on OpenAI, [DeepSeek](https://api-docs.deepseek.com/quick_start/agent_integrations/codex/), [Z.ai](https://docs.z.ai/devpack/tool/codex), [Xiaomi MiMo](https://mimo.mi.com/docs/en-US/tokenplan/integration/codex-configuration), or [OpenRouter](https://openrouter.ai/docs/cookbook/coding-agents/codex-cli), [Antigravity CLI](https://antigravity.google/docs/getting-started/?tab=cli), [Kimi Code](https://www.kimi.com/code), [Qwen Code](https://qwenlm.github.io/qwen-code-docs/en/), and your shell. Keep agent sessions, files, and Git context together without repository indexing, telemetry, or a cloud service.

<div align="center">
  <br>
  <a href="https://github.com/ultralytics/lite/releases/latest">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://cdn.ul.run/i/02acf9b01e40aa7f7931f3a97c5cf409.avif">
      <source media="(prefers-color-scheme: light)" srcset="https://cdn.ul.run/i/d122eb4c7dd889aafa1798b4d6e5c2a2.avif">
      <img src="https://cdn.ul.run/i/d122eb4c7dd889aafa1798b4d6e5c2a2.avif" width="100%" alt="Ultralytics Lite desktop workspace">
    </picture>
  </a>
  <br>
</div>

## ✨ Features

- Run Claude Code, Codex, Antigravity CLI, Kimi Code, Qwen Code, and shell sessions side by side
- Run Codex against DeepSeek V4.1 Flash, Z.ai GLM-5.3, Xiaomi MiMo-V2.6, or OpenRouter, without changing your default Codex provider
- Resume session tabs automatically after closing Lite or restarting your computer
- Reopen a saved Claude Code or Codex conversation from the new-session dialog
- Restart a session to apply new settings and pick up where it left off
- Undo a close for eight seconds
- Archive sessions to stop them and free their memory, then resume them later from the bottom of the list
- Authenticate once with each provider and reuse its existing local credentials
- Or save API keys for supported providers in Lite and skip their sign-in flows entirely
- Browse files on demand with language icons, then edit them with automatic saving, search, replace, multi-cursor, and clickable Git change bars
- Preview rendered Markdown safely alongside source files
- See the active Git branch, worktree, changed files, and PR CI check status
- Inspect per-session context, provider usage (Claude, Codex, Antigravity, Kimi Code), and live CPU, memory, disk, network, and connection load
- Open the Activity view (top bar or left sidebar) to compare live host hardware and per-session load across all running sessions
- Install signed updates from inside Lite
- Switch between light and dark themes, terminal and code preview included
- Rebind any keyboard shortcut from Settings

Lite is intentionally quiet: idle means idle. It does not index your repository, watch every file, read provider tokens, or send telemetry.

## 📦 Install

Download Lite from the [latest GitHub Release](https://github.com/ultralytics/lite/releases/latest). Release assets are built from the same source for macOS, Windows, and Linux.

### macOS

1. Download the asset ending in `_darwin_aarch64.dmg` for an Apple silicon Mac.
2. Open the disk image and drag **Lite** into **Applications**.
3. Open Lite from **Applications**.

To reopen Lite after restarting your Mac, leave it open and select **Reopen windows when logging back in** in the macOS restart or shutdown dialog. Lite restores its saved tabs when it opens. Quit Lite before shutting down if you do not want it to reopen. This uses [macOS's built-in app restoration](https://support.apple.com/en-us/102318).

### Windows

1. Download the asset ending in `_windows_x64-setup.exe`.
2. Run the installer, then open **Lite** from the Start menu.
3. If Microsoft Defender SmartScreen appears for the unsigned app, select **More info → Run anyway**.

### Linux

On Ubuntu, Debian, and systems based on them, download the asset ending in `_linux_amd64.deb`, or `_linux_arm64.deb` for an ARM computer. Double-click it to install Lite, then open **Lite** from your applications.

On any other distribution, download the portable asset ending in `_linux_amd64.AppImage`, or `_linux_aarch64.AppImage` for an ARM computer.

```bash
# AppImage
chmod +x Lite_*.AppImage
./Lite_*.AppImage
```

After installing Lite, open **Settings** from the gear in the top bar and choose **Check for updates** under About to install signed updates and restart Lite. A release build also checks once after launch and shows the result on the version badge; Lite never downloads or installs an update without you.

## 🚀 First Run

Install the provider CLIs you want to use:

- [Claude Code](https://code.claude.com/docs/en/setup)
- [Codex](https://learn.chatgpt.com/docs/codex/cli)
- [Antigravity CLI](https://antigravity.google/docs/getting-started/?tab=cli)
- [Kimi Code](https://www.kimi.com/code/docs/en/kimi-code-cli/guides/getting-started.html)
- [Qwen Code](https://qwenlm.github.io/qwen-code-docs/en/)

Open each provider in Lite and complete its normal sign-in once. Every CLI keeps credentials in its own local store, so later Lite sessions reuse the same authentication. Lite never reads or copies those stores. The new-session dialog installs a missing CLI for you, along with Git on a computer that lacks it, and GitHub sign-in installs the GitHub CLI.

In **New session**, use the account button next to **Claude Code**, **Codex** (OpenAI), or **Antigravity CLI** to switch accounts or choose **Add account**. Sign in through the CLI. Lite shows the email and workspace, remembers your choice for each harness, and keeps existing sessions on their original accounts. **Manage accounts** lets you remove an account from Lite without signing out of the CLI or deleting conversations. To move a running session to another account, use the account button in its toolbar, or choose **Add account** there to sign in and move it. The conversation resumes on that account while other sessions keep theirs. Signing out inside a session (`/logout`) signs out that account's CLI home, which every session on that account shares.

<div align="center">
  <img src="https://cdn.ul.run/i/3e2d4422ecf4c45bc4fe6dee601533b3.avif" width="100%" alt="Starting a new session in Ultralytics Lite">
</div>

Named Codex sessions use Codex CLI 0.134.0 or later to load a shared profile over their existing settings. By default it points to the default home’s `config.toml`. Save a permission or trust a project from one account and the others see it the next time Codex loads its settings.

Accounts also share global instructions (`AGENTS.md` and `AGENTS.override.md`), command rules, skills, agents, themes and prompts. Lite saves an earlier private rules directory beside the shared link. Existing private instructions and skills take precedence where present. Keep lasting preferences in the shared instructions. Codex requires a real directory for generated memories, so those stay with each account’s conversations and sign-in. On Windows, folders use junctions. Enable Developer Mode for the shared profile and for instruction files to stay linked across file replacements. SSH workspaces use settings and sign-ins on the remote host.

Selecting DeepSeek or another model provider uses its own key and model settings. When the default config binds a provider, workspace or credential store, named OpenAI accounts instead share `lite-accounts.config.toml` in the default home. The default account keeps its bound configuration. If you later pin a provider or workspace in the shared profile itself, named sessions use their private configs until you remove that binding. Lite seeds the shared profile with existing approvals, sandbox settings, trusted projects and memory preferences. Lite imports base configs up to 500 KB. SSH imports require Python 3.11 or later. Without an import, named accounts start with an empty shared profile. An explicitly selected Codex profile takes precedence.

Lite uses Antigravity CLI in place of Gemini CLI. Gemini CLI conversations remain in Gemini CLI; Antigravity starts its own conversations.

If you would rather use API keys, open **Settings › Accounts**, choose **Add key**, and paste one for a supported provider. Lite keeps them in an owner-only file in its own data folder — the same shape Codex and Kimi already use for their credentials — and passes a key to a session through the environment variable that CLI already reads (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `DEEPSEEK_API_KEY`, `ZAI_API_KEY`, `MIMO_API_KEY`, `OPENROUTER_API_KEY`, `GEMINI_API_KEY`, or `MOONSHOT_API_KEY`). Qwen Code keeps ownership of its regional provider and authentication setup. Nothing is written into provider configuration, deleting a key takes effect on the next launch, and app updates keep the file since the updater replaces the bundle and not your data.

<div align="center">
  <img src="https://cdn.ul.run/i/fd0960674fccaea662ba91764a7e744a.avif" width="100%" alt="Managing accounts and provider API keys in Ultralytics Lite">
</div>

**Codex · DeepSeek** runs the Codex harness against DeepSeek V4.1 Flash through its OpenAI Responses API. Saving a DeepSeek key in Lite is enough — Lite then defines the provider for that launch only. To configure it yourself instead, use your own [Codex configuration](https://api-docs.deepseek.com/quick_start/agent_integrations/codex/); a `deepseek.config.toml` profile in `$CODEX_HOME` is cleanest:

```toml
model = "deepseek-flash"
model_provider = "deepseek"

[model_providers.deepseek]
name = "deepseek"
base_url = "https://api.deepseek.com/"
wire_api = "responses"
experimental_bearer_token = "<your DeepSeek API key>"
```

Leave `preferred_auth_method` and `forced_login_method` out. Codex applies those globally, and setting them signs you out of ChatGPT the next time it runs. Lite selects the DeepSeek provider per launch, so your default Codex provider and existing OpenAI sessions are untouched, and it never reads or stores the DeepSeek key.

**Codex · Z.ai** does the same with GLM-5.3 and GLM-5.3 Flash over Z.ai's Responses API: save a Z.ai key in Lite, or configure a `ZAI` Codex provider with `base_url = "https://api.z.ai/api/v1"` and `wire_api = "responses"` beside `model = "glm-5.3"`.

**Codex · Xiaomi MiMo** runs MiMo-V2.6-Flash and MiMo-V2.6-Pro over MiMo's Responses API: save a MiMo key in Lite, or configure a `mimo` Codex provider with `base_url = "https://api.xiaomimimo.com/v1"` and `wire_api = "responses"` beside `model = "mimo-v2.6-pro"`. Codex ships no entry for the models these providers serve, so Lite also hands it a catalog built from the bundled one — the models then carry the right context window, reasoning levels, and tool support instead of a metadata warning, and a `model_catalog_json` you configured yourself is left alone.

**Codex · OpenRouter** works the same way: save an OpenRouter key in Lite or configure an `openrouter` Codex provider, and Lite launches OpenRouter's current OpenAI model route without changing your default Codex setup.

Choose a project folder, create a session, and work. Lite saves only the local metadata needed to restore tabs; provider conversation history remains owned by the provider CLI.

## 🛠️ Development

Install [Bun](https://bun.sh/), [Rust](https://rust-lang.org/tools/install/), and the platform-specific [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/), then run:

```bash
git clone https://github.com/ultralytics/lite
cd lite
bun install
bun run tauri dev
```

Useful checks:

```bash
bun run check       # Biome lint, native TypeScript check, and knip dead-code scan
bun run local       # Separate Lite Dev app with a red icon and its own app data
bun run tauri build # Native installer for the current operating system
```

Lite Dev follows `origin/main` directly instead of release assets. Its update button fetches main and,
when a newer commit exists, opens a visible shell session that fast-forwards and rebuilds the app.

The frontend uses React, shadcn/ui Nova with Base UI, Tailwind CSS, Biome, and `tsgo`. Tauri and Rust own local persistence, terminals, Git, files, and provider processes.

## 💡 Contribute

Bug reports and focused feature proposals are welcome in [GitHub Issues](https://github.com/ultralytics/lite/issues). Please keep Lite's core rule in mind: the simplest complete solution wins.

[![Ultralytics open-source contributors](https://raw.githubusercontent.com/ultralytics/assets/main/im/image-contributors.png)](https://github.com/ultralytics/lite/graphs/contributors)

## 📄 License

Lite is available under the [AGPL-3.0 License](LICENSE). For commercial licensing, contact [Ultralytics Licensing](https://www.ultralytics.com/license).

<br>
<div align="center">
  <a href="https://github.com/ultralytics"><img src="https://github.com/ultralytics/assets/raw/main/social/logo-social-github.png" width="3%" alt="Ultralytics GitHub"></a>
  <img src="https://github.com/ultralytics/assets/raw/main/social/logo-transparent.png" width="3%" alt="space">
  <a href="https://www.linkedin.com/company/ultralytics/"><img src="https://github.com/ultralytics/assets/raw/main/social/logo-social-linkedin.png" width="3%" alt="Ultralytics LinkedIn"></a>
  <img src="https://github.com/ultralytics/assets/raw/main/social/logo-transparent.png" width="3%" alt="space">
  <a href="https://twitter.com/ultralytics"><img src="https://github.com/ultralytics/assets/raw/main/social/logo-social-twitter.png" width="3%" alt="Ultralytics Twitter"></a>
  <img src="https://github.com/ultralytics/assets/raw/main/social/logo-transparent.png" width="3%" alt="space">
  <a href="https://youtube.com/ultralytics?sub_confirmation=1"><img src="https://github.com/ultralytics/assets/raw/main/social/logo-social-youtube.png" width="3%" alt="Ultralytics YouTube"></a>
  <img src="https://github.com/ultralytics/assets/raw/main/social/logo-transparent.png" width="3%" alt="space">
  <a href="https://www.tiktok.com/@ultralytics"><img src="https://github.com/ultralytics/assets/raw/main/social/logo-social-tiktok.png" width="3%" alt="Ultralytics TikTok"></a>
  <img src="https://github.com/ultralytics/assets/raw/main/social/logo-transparent.png" width="3%" alt="space">
  <a href="https://ultralytics.com/bilibili"><img src="https://github.com/ultralytics/assets/raw/main/social/logo-social-bilibili.png" width="3%" alt="Ultralytics BiliBili"></a>
  <img src="https://github.com/ultralytics/assets/raw/main/social/logo-transparent.png" width="3%" alt="space">
  <a href="https://discord.com/invite/ultralytics"><img src="https://github.com/ultralytics/assets/raw/main/social/logo-social-discord.png" width="3%" alt="Ultralytics Discord"></a>
</div>
