# CC Use

A local AI coding client gateway and API key workbench for macOS. CC Use centralizes upstream providers and keys, decouples per-client profiles, exposes a multi-protocol local API gateway, and aggregates token usage, cache hit rates, latency, and quota across your clients.

[中文文档](./README.md) · [Releases](https://github.com/mipawn/cc-use/releases) · [Changelog](./CHANGELOG.md)

> **Platform support**: Starting from `3.0`, **macOS only** (Apple Silicon / Intel) is supported. Windows builds stopped at `2.3.x` and are no longer maintained.
>
> **Historical migrations**: [From 1.x (Electron)](./guides/MIGRATION_EN.md) · [From 0.x (cc-switch)](./guides/MIGRATION_FROM_CC_SWITCH_EN.md)

---

## What Problems It Solves

Using Claude Code, Codex Desktop, Claude Desktop, Grok Build, and third-party relays together usually runs into four recurring issues: scattered plain-text keys, disruptive route switching, opaque usage/quota visibility, and subtle upstream compatibility quirks.

1. **Scattered API keys and plain-text exposure**
   - CC Use keeps real upstream keys inside a resident local daemon (`cc-use-daemon`). Terminals and desktop clients only receive short-lived session tokens or local gateway keys—never your real upstream secrets.
2. **Rigid per-client configs that require file edits or restarts to switch routes**
   - **Providers / Keys** are decoupled from **Client Profiles**: multiple profiles can share a single key, or you can rotate to another key under the same provider in one click directly on a profile card. Running CLI instances hot-switch on the fly, and Desktop clients support one-click takeover and official config restore.
   - For external tools (such as DSH), CC Use provides a multi-protocol local API gateway with one-click DSH sync.
3. **Lack of visibility into token cost, cache efficiency, speed, and remaining quota**
   - Combines gateway request logs with read-only indexing of local Antigravity Desktop / CLI session databases into one ledger: today's overview, 52-week activity heatmap, cache read/write hit rates, time to first token (TTFT), output speed (`tok/s`), and a terminal-style live console.
   - Quota queries operate per API key with one-click "Refresh all quotas", metering windows (5h / weekly / monthly), and an optional three-line color Claude Code status line HUD.
4. **Protocol and relay edge cases across upstream providers**
   - A unified provider **Model Catalog** acts as the single source of truth—with `/v1/models` raw response inspection, field-source diagnostics, and live + offline `models.dev` metadata enrichment (context window, max output, vision, reasoning levels). Optional compatibility helpers cover Codex Responses cross-resource history rectification, OpenCode Go dynamic session headers, and Claude Code Auto mode local classifier env injection.

---

## Screenshots

All screenshots below use isolated synthetic demo data and show the Overview, Providers & Keys, Client Profiles, API Gateway, Usage Statistics, and Settings views.

|                    Overview                    |                      Providers & Keys                      |
| :--------------------------------------------: | :--------------------------------------------------------: |
| ![Overview](./screenshots/workspace-light.png) | ![Providers & Keys](./screenshots/workspace-providers.png) |

|                    Client Profiles                     |                     API Gateway                     |
| :----------------------------------------------------: | :-------------------------------------------------: |
| ![Client Profiles](./screenshots/workspace-client.png) | ![API Gateway](./screenshots/workspace-gateway.png) |

|                     Usage Statistics                      |                     Settings                      |
| :-------------------------------------------------------: | :-----------------------------------------------: |
| ![Usage Statistics](./screenshots/workspace-activity.png) | ![Settings](./screenshots/workspace-settings.png) |

---

## Supported Clients & Integrations

| Client / Tool                 | Integration Mode                          | Capabilities                                                                                                                                              |
| ----------------------------- | ----------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Claude Code**               | `cc-use claude` launcher + local daemon   | Decoupled profiles, 4-tier model slots (`Opus / Sonnet / Haiku / Fable`), hot-switching, session management, optional 3-line HUD, Auto mode env injection |
| **Grok Build**                | `cc-use grok` launcher + local daemon     | Isolated profiles & instances, manages `~/.grok/config.toml` with `CC_USE_GROK_TOKEN`, minimal response `model` fallback                                  |
| **Codex Desktop**             | One-click `~/.codex/config.toml` takeover | Preserves `auth.json` and official login, syncs provider model catalog, route-only switching, optional Responses rectification, official restore          |
| **Claude Desktop**            | One-click Claude 3P profile takeover      | Routes through `/claude-desktop`, supports custom display names & catalogs, read-only config preview, route switching, official restore                   |
| **Generic Clients / DSH**     | Local multi-protocol API gateway          | Auto-routes OpenAI / Anthropic / Gemini by path, one-click sync to `~/.dsh/profiles/*/cordis.patch.yml`                                                   |
| **Antigravity Desktop / CLI** | Read-only local DB indexing (no takeover) | Watches local session DBs via macOS FSEvents to index tokens (thinking/response split), TTFT, generation duration, failures, and retries                  |

---

## Core Features

### 1. Providers, Keys & Unified Model Catalog

- **Presets & custom providers**: Built-in presets for `DeepSeek`, `New API`, `OpenCode Go`, `Command Code`, and `Custom`, with drag-to-reorder providers, custom request headers, and per-provider proxy settings.
- **Per-key quota & account balance**: One-click "Refresh all quotas", built-in schemes (`DeepSeek`, `New API` account/key, `OpenCode Go`, `Command Code`), custom query scripts, and unsaved draft testing. Handles compressed responses, detects WAF blocks, and on macOS opens a temporary WebKit verification session for WAF-protected sites such as AnyRouter.
- **Model catalog & `models.dev` enrichment**: Import from `/v1/models` with non-chat filtering, raw response inspection, and per-field parsing diagnostics. Live `models.dev` index plus a bundled offline snapshot auto-fill context windows, max output tokens, image support, and reasoning levels, with one-click metadata completion and a standalone model editor.

### 2. Decoupled Client Profiles & Control

- **Independent profiles & 1-click key rotation**: Create multiple profiles per client with independent model strategies, env vars, pre-launch commands, and connection overrides. Rotate to another active key on the same provider directly from any profile card without restarting or losing settings.
- **Fast CLI launch (`cc-use`)**: Install `cc-use` to `/usr/local/bin/cc-use` from Settings, then run `cc-use claude` or `cc-use grok` in any project folder to pick a route with arrow keys (GUI default pre-selected). Instance inspection and hot-switching happen in the GUI.
- **Desktop takeover & optional Status Line HUD**: Preview generated configs, switch routes without touching files when unchanged, and restore official configs at any time. Claude Code users can opt into a 3-line color status line HUD (instance/provider/key, model/Git branch/context/per-request cache hit rate, and last request `tok/s` + TTFT).

### 3. Multi-Protocol API Gateway & Compatibility

- **Path-based protocol routing**: A single gateway automatically handles OpenAI (`/v1/responses`, `/v1/chat/completions`), Anthropic (`/v1/messages`), and Google Gemini (`/v1beta/...`, `/v1alpha/...`). Defaults to `auto` auth (follows client protocol) or explicit `Bearer`, `x-api-key`, `x-goog-api-key`, or `none`.
- **Pass-through by default, strict whitelist optional**: Inference requests pass through to upstream by default, with an optional strict provider-catalog whitelist (`403` on unlisted models). `/v1/models` and `/v1beta/models` follow the bound provider's saved catalog.
- **One-click DSH sync**: Splits enabled gateway routes by protocol and writes them into `~/.dsh/profiles/*/cordis.patch.yml` (preserving existing user config), storing local gateway tokens in `~/.dsh/.credentials.yaml` with `0600` permissions.
- **Upstream compatibility helpers**: Optional per-provider Codex Responses cross-resource history rectification, OpenCode Go dynamic session header bridging (`x-session-id` → `x-opencode-session`), and opt-in LAN access (management endpoints `/_management/*` stay loopback-only).

### 4. Observability & Desktop Experience

- **Unified usage ledger**: Filter by date range, outcome, population, and source (`All / Proxy Gateway / Antigravity Desktop / Antigravity CLI`). Tracks total tokens, cache hit rate, upstream request vs. response model, TTFT, output speed (`tok/s`), and daily trends (keeping incompatible proxy vs. Antigravity duration metrics separate).
- **Live Console**: Terminal-style stream for requests, errors, and runtime logs with 3-day rolling JSONL persistence, optional desensitized detail inspection, and direct request-ID jump from usage records.
- **Menu-bar resident macOS UX**: Runs as a menu-bar-only app (`LSUIElement`) with today's token badge, live CLI instance counts, and quick Desktop route switching in the tray menu; includes global `⌘K` command palette, light/dark/system deep-ocean-blue theme, EN/ZH localization, LaunchAgent auto-launch, signed in-app auto-updates, and sanitized export/import.

---

## Installation & Quick Start

1. **Install**: Download the macOS `.dmg` installer (Apple Silicon / Intel) from [Releases](https://github.com/mipawn/cc-use/releases).
2. **Add providers & keys**: Open **Providers** in the top navigation, choose a preset or add a custom provider and API key, import or edit its model catalog, and enable quota queries as needed.
3. **Connect your clients**:
   - **Terminal CLIs (Claude Code / Grok Build)**: Install the `cc-use` CLI from **Settings**, configure a default profile under **Clients**, then run `cc-use claude` or `cc-use grok` inside your project directory.
   - **Desktop apps (Codex Desktop / Claude Desktop)**: Select or create a profile under the client tab, click connect/takeover, and fully reopen the target desktop app.
   - **Other tools / DSH**: Create an outlet under **Clients → API Gateway**, copy its address and local key, or click **Sync to DSH**.
4. **Monitor usage**: Check **Overview** for today's metrics and the 52-week heatmap, and **Usage & logs** for detailed attribution, latency/speed metrics, and live console diagnostics.

---

## How It Works

On startup, CC Use spawns the standalone `cc-use-daemon` process as the local gateway. Clients connect through their native entry points:

```text
Claude Code (cc-use claude)  ──▶ http://127.0.0.1:12345 (session token) ──┐
Grok Build  (cc-use grok)    ──▶ http://127.0.0.1:12345/v1               ──┼─▶ Upstream Provider API
Codex Desktop config.toml    ──▶ http://127.0.0.1:12345/v1               ──┤   (auth header per provider)
Claude Desktop 3P Profile    ──▶ http://127.0.0.1:12345/claude-desktop   ──┤
Generic Clients / DSH        ──▶ http://127.0.0.1:12345 (/v1 | /v1beta)  ──┘

Antigravity Desktop / CLI    ──▶ local conversations/*.db (FSEvents R/O)  ──▶ Merged into CC Use ledger
```

**Architectural boundaries**:

- **No cross-protocol format translation**: Claude Code / Claude Desktop require Anthropic Messages-compatible upstreams; Grok Build / Codex Desktop require OpenAI-compatible upstreams; generic API gateways forward OpenAI, Anthropic, and Gemini requests natively by path.
- **Credential isolation**: Terminal environments and client configuration files only hold session tokens or local gateway keys; real upstream credentials stay inside `cc-use-daemon` and the local SQLite database.
- **Loopback-first security**: The proxy listens on `127.0.0.1` by default. Even when LAN sharing is explicitly enabled, `/_management/*` remains strictly loopback-only and direct provider-credential routing from LAN is rejected.

---

## Building from Source & Testing

Requirements: macOS, Node.js `>= 20`, `pnpm` (`10.x`), and Rust (`cargo`).

```bash
# Install dependencies
pnpm install

# Development mode (Vite + Tauri desktop app)
pnpm dev

# Production build
pnpm build

# Development build (for testing)
pnpm build:dev

# Frontend & script tests
pnpm test

# Rust workspace tests
pnpm test:rust

# Type check / lint / format check
pnpm typecheck
pnpm lint
pnpm format:check
```

---

## Tech Stack

- **Desktop Shell**: Tauri 2.x + Vite 6
- **Backend & Gateway**: Rust (Axum, Hyper, tokio, rusqlite) + standalone `cc-use-daemon` & `cc-use` CLI crates
- **Frontend**: React 18 + TypeScript + Ant Design 6 + Tailwind CSS 4 + Zustand + Recharts
- **Storage & Observability**: SQLite (`rusqlite`) + macOS FSEvents + rolling JSONL console logs
- **i18n**: i18next + sys-locale (English / Chinese)

---

## Related Docs

- [CHANGELOG](./CHANGELOG.md)
- [Request Performance Metrics](./guides/REQUEST_PERFORMANCE.md)
- [Grok Build Integration Guide](./guides/GROK_BUILD_EN.md)
- [Migration from 1.x (Electron)](./guides/MIGRATION_EN.md)
- [Migration from 0.x (cc-switch)](./guides/MIGRATION_FROM_CC_SWITCH_EN.md)

## License

[MIT](./LICENSE)
