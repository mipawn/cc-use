# CC Use

面向 macOS 的本地 AI 编程客户端网关与密钥管理台。统一管理多个上游供应商与 API 密钥、解耦客户端配置方案、提供多协议本地 API 网关，并将 CLI 代理请求与本地桌面客户端用量聚合到同一套可观测账本中。

[English](./README_EN.md) · [Releases](https://github.com/mipawn/cc-use/releases) · [Changelog](./CHANGELOG.md)

> **平台支持**：3.x 起**仅支持 macOS**（Apple Silicon / Intel）；Windows 构建停留在 `2.3.x`，不再维护。
>
> **历史版本迁移**：[从 1.x (Electron) 迁移](./guides/MIGRATION.md) · [从 0.x (cc-switch) 迁移](./guides/MIGRATION_FROM_CC_SWITCH.md)

---

## 它解决什么问题

同时使用 Claude Code、Codex Desktop、Claude Desktop、Grok Build 或自定义中转站时，常见痛点集中在密钥管理分散、切线重启成本高、用量不透明和协议细节不兼容：

1. **真实密钥到处写，既分散又有暴露风险**
   - CC Use 将上游供应商与 API 密钥集中在本地常驻进程 `cc-use-daemon` 中托管；终端与桌面客户端只使用本地 session token 或网关 Key，真实密钥不会进入终端环境变量或客户端配置文件。
2. **多客户端各管各的配置，切换线路或账号要反复改文件、重启会话**
   - 将**供应商 / 密钥**与**客户端配置方案（Client Profiles）**解耦：多个方案可共享同一把密钥，也可在卡片上一键轮换同供应商下的其他可用密钥；运行中的 CLI 实例支持热切换，桌面端支持一键配置接管与恢复官方配置。
   - 对非内置客户端（如 DSH 等），提供多协议本地 API 网关，并支持一键同步配置到 DSH。
3. **看不清 Token 消耗、缓存命中、响应速度与账号剩余额度**
   - 统一聚合本地网关流量与本机 Antigravity Desktop / CLI 只读会话数据，提供今日概况、52 周热力图、自定义范围账本、缓存读写命中率、首 Token 延迟（TTFT）、输出速度（`tok/s`）与终端式实时控制台。
   - 额度查询下沉到密钥维度，支持一键「刷新全部额度」、套餐周期窗口（5h / 周 / 月）展示，以及可选的三行彩色 Claude Code 状态栏 HUD。
4. **不同中转站与上游模型的细碎兼容问题**
   - 供应商「模型清单」作为唯一数据源，支持从 `/v1/models` 导入并查看原始响应与字段来源诊断，同时接入 `models.dev` 实时索引与内置离线快照自动补全上下文窗口、最大输出与推理能力元数据；支持按需开启 Codex Responses 跨资源历史整流、OpenCode Go 动态会话头桥接及 Claude Code Auto mode 本地分类器兼容。

---

## 界面预览

以下截图均使用内置隔离演示数据采集，包含概览、供应商与密钥、客户端配置方案、API 网关、用量统计与设置页。

|                    概览                    |                      供应商与密钥                      |
| :----------------------------------------: | :----------------------------------------------------: |
| ![概览](./screenshots/workspace-light.png) | ![供应商与密钥](./screenshots/workspace-providers.png) |

|                    客户端配置方案                     |                     API 网关                     |
| :---------------------------------------------------: | :----------------------------------------------: |
| ![客户端配置方案](./screenshots/workspace-client.png) | ![API 网关](./screenshots/workspace-gateway.png) |

|                     用量统计                      |                     设置                      |
| :-----------------------------------------------: | :-------------------------------------------: |
| ![用量统计](./screenshots/workspace-activity.png) | ![设置](./screenshots/workspace-settings.png) |

---

## 支持的客户端与接入方式

| 客户端 / 工具                 | 接入形式                            | 支持能力                                                                                                           |
| ----------------------------- | ----------------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| **Claude Code**               | `cc-use claude` 启动 + 本地网关     | 独立配置方案、四档家族槽位（Opus / Sonnet / Haiku / Fable）、热切换、会话管理、可选 3 行状态栏 HUD、Auto mode 兼容 |
| **Grok Build**                | `cc-use grok` 启动 + 本地网关       | 独立配置方案与实例隔离、维护 `~/.grok/config.toml`、`CC_USE_GROK_TOKEN` 注入、最小响应 `model` 字段补齐            |
| **Codex Desktop**             | 一键接管 `~/.codex/config.toml`     | 保留 `auth.json` 与官方登录、同步供应商模型目录、纯换线不改配置、支持可选 Responses 跨资源历史整流、一键恢复官方   |
| **Claude Desktop**            | 一键接管 Claude 3P Profile          | 网关指向 `/claude-desktop`、支持自定义显示名与目录、只读配置预览、纯换线与一键恢复官方                             |
| **通用工具 / DSH**            | 本地多协议 API 网关                 | 自动按路径路由 OpenAI / Anthropic / Gemini 请求、支持一键同步至 `~/.dsh/profiles/*/cordis.patch.yml`               |
| **Antigravity Desktop / CLI** | 只读本地会话库索引（不接管/不注入） | 通过 macOS FSEvents 监听并索引用量、思考/响应 Token 拆分、TTFT、生成耗时与失败重试次数                             |

---

## 核心功能

### 1. 供应商、密钥与模型清单

- **预设与自由配置**：内置 `DeepSeek`、`New API`、`OpenCode Go`、`Command Code` 与自定义供应商预设，支持拖拽排序与请求头/代理配置。
- **密钥级额度与账号余额**：支持「刷新全部额度」一键并发刷新，内置 `DeepSeek`、`New API`（账户余额 / 独立密钥额度）、`OpenCode Go`、`Command Code` 方案及自定义脚本与草稿测试；支持压缩响应解压、WAF 错误识别，并在 macOS 上对受站点验证保护的账户（如 AnyRouter）自动唤起临时 WebKit 验证会话。
- **统一模型清单与元数据补全**：从供应商 `/v1/models` 导入时支持隐藏非对话模型、原始响应查看器与单模型字段来源诊断；内置 `models.dev` 实时索引 + 离线兜底快照，支持一键补全上下文窗口、最大输出、图片输入与思考等级，并提供独立模型编辑弹窗。

### 2. 客户端配置方案与控制

- **配置方案与密钥解耦**：在「客户端」工作区为每个客户端创建多套方案（模型策略、环境变量、启动前命令、连接覆盖），并在方案卡片上一键切换同供应商下的其他可用密钥。
- **CLI 极速启动**：在设置中一键安装 `cc-use` 到 `/usr/local/bin/cc-use`，在项目目录运行 `cc-use claude` 或 `cc-use grok`，用方向键选择线路（自动预选 GUI 默认方案），运行后的实例状态与热切换均在 GUI 中完成。
- **桌面端接管与状态栏 HUD**：Codex Desktop 与 Claude Desktop 支持配置预览、纯换线、重新同步模型与恢复官方；Claude Code 可按需启用三行彩色状态栏 HUD（实例/供应商/密钥、模型/Git 分支/上下文/单次缓存命中率、最近请求 `tok/s` 与 TTFT）。

### 3. 多协议 API 网关与兼容性

- **单一入口多协议自动路由**：按入站路径自动识别 OpenAI（`/v1/responses`、`/v1/chat/completions`）、Anthropic（`/v1/messages`）与 Google Gemini（`/v1beta/...`、`/v1alpha/...`），默认 `auto` 鉴权跟随客户端协议，也支持显式指定 `Bearer`、`x-api-key`、`x-goog-api-key` 或不鉴权。
- **默认透传与可选严格校验**：推理请求默认直接透传上游，可选开启「仅允许供应商清单内模型」白名单拦截（`403`）；`/v1/models` 与 `/v1beta/models` 发现列表跟随所绑供应商的模型清单。
- **一键同步 DSH**：将启用的网关按协议拆分并增量写入 `~/.dsh/profiles/*/cordis.patch.yml`，凭证以 `0600` 权限原子写入 `~/.dsh/.credentials.yaml`，支持多 Profile 巡检与一键移除。
- **协议兼容增强**：支持按供应商开启 Codex Responses 跨资源历史整流（去掉跨资源失效的推理加密载荷后单次重试）、OpenCode Go 动态会话头桥接（将 `x-session-id` 等映射为 `x-opencode-session`），以及可选的局域网访问开关（管理接口 `/_management/*` 始终仅限回环访问）。

### 4. 用量观测、实时控制台与桌面体验

- **统一用量账本**：支持按时间范围、结果、请求口径与来源（`全部来源 / 代理网关 / Antigravity Desktop / Antigravity CLI`）筛选，展示总 Token、缓存命中率、上游请求/响应模型对比、首 Token 延迟（TTFT）、输出速度（`tok/s`）与趋势图表（跨不同耗时口径时不强行混合平均）。
- **实时控制台**：终端流式展示请求、异常与运行日志（3 天滚动 JSONL 持久化），支持详情模式下查看脱敏后的请求/响应头与载荷，并可从统计账本一键定位单条保留记录。
- **仅菜单栏常驻与效率交互**：不占 Dock 栏，菜单栏托盘实时显示今日 Token 徽章，支持查看运行实例数与快捷切换桌面端线路；提供全局 `⌘K` 快速命令面板、深海蓝浅色/深色/跟随系统主题、中英文切换、LaunchAgent 开机启动、应用内签名自动更新与脱敏数据导入/导出。

---

## 安装与快速上手

1. **下载安装**：前往 [Releases](https://github.com/mipawn/cc-use/releases) 下载最新的 macOS `.dmg` 安装包（支持 Apple Silicon 与 Intel）。
2. **添加供应商与密钥**：进入顶部导航「供应商」，选择预设或自定义添加供应商与 API 密钥，按需导入或补全模型清单并启用额度查询。
3. **配置 CLI 或接管桌面端**：
   - **终端 CLI（Claude Code / Grok Build）**：在「设置」中安装命令行工具 `cc-use`，在「客户端」创建并设为默认方案后，直接在项目目录执行 `cc-use claude` 或 `cc-use grok`。
   - **桌面客户端（Codex Desktop / Claude Desktop）**：在对应客户端页创建方案并点击「配置接入」，随后完全重启目标桌面端即可生效。
   - **其他客户端 / DSH**：在「客户端 → API 网关」新建出口绑定密钥，复制出口地址与本地 Key，或直接点击「同步到 DSH」。
4. **观测用量与排查**：在「概览」查看今日用量与 52 周热力图，在「用量与日志」排查失败请求、响应速度与实时控制台日志。

---

## 工作原理

应用启动时会自动拉起独立的 `cc-use-daemon` 常驻服务作为本地网关，不同客户端通过各自适合的方式接入：

```text
Claude Code (cc-use claude)  ──▶ http://127.0.0.1:12345 (session token) ──┐
Grok Build  (cc-use grok)    ──▶ http://127.0.0.1:12345/v1               ──┼─▶ 上游供应商 API
Codex Desktop config.toml    ──▶ http://127.0.0.1:12345/v1               ──┤   （按供应商类型补齐鉴权）
Claude Desktop 3P Profile    ──▶ http://127.0.0.1:12345/claude-desktop   ──┤
通用客户端 / DSH 网关出口    ──▶ http://127.0.0.1:12345 (/v1 | /v1beta)  ──┘

Antigravity Desktop / CLI    ──▶ 本地 conversations/*.db (FSEvents 只读索引) ──▶ 合并至 CC Use 用量账本
```

**核心设计边界**：

- **不做跨协议格式转换**：Claude Code / Claude Desktop 上游需兼容 Anthropic Messages 形态；Grok Build / Codex Desktop 需兼容 OpenAI 形态；通用 API 网关按入站路径分别透传 OpenAI、Anthropic 与 Gemini 原生请求。
- **凭证隔离**：终端环境变量与客户端本地配置仅保存 session token 或网关本地 Key，真实上游密钥始终留在 `cc-use-daemon` 与本机 SQLite 数据库中。
- **本地优先安全默认**：代理默认仅监听回环地址 `127.0.0.1`；即使手动开启局域网访问，内部管理接口 `/_management/*` 仍严格仅限本机回环访问，且不允许通过局域网直连供应商凭据。

---

## 从源码构建与测试

环境要求：macOS、Node.js `>= 20`、`pnpm`（`10.x`）、Rust 工具链（`cargo`）。

```bash
# 安装依赖
pnpm install

# 开发模式（启动 Vite 与 Tauri 桌面端）
pnpm dev

# 构建生产版本
pnpm build

# 构建开发测试版本
pnpm build:dev

# 运行前端与脚本测试
pnpm test

# 运行 Rust 工作区测试
pnpm test:rust

# 类型检查 / 代码检查 / 格式化
pnpm typecheck
pnpm lint
pnpm format:check
```

---

## 技术栈

- **桌面壳**：Tauri 2.x + Vite 6
- **后端与网关**：Rust（Axum、Hyper、tokio、rusqlite）+ 独立 `cc-use-daemon` / `cc-use` CLI crate
- **前端**：React 18 + TypeScript + Ant Design 6 + Tailwind CSS 4 + Zustand + Recharts
- **存储与观测**：SQLite（`rusqlite`）+ macOS FSEvents + JSONL 控制台日志
- **国际化**：i18next + sys-locale（中文 / 英文）

---

## 相关文档

- [版本变更记录（CHANGELOG）](./CHANGELOG.md)
- [请求响应速度指标说明](./guides/REQUEST_PERFORMANCE.md)
- [Grok Build 接入指南](./guides/GROK_BUILD.md)
- [从 1.x (Electron) 迁移](./guides/MIGRATION.md)
- [从 0.x (cc-switch) 迁移](./guides/MIGRATION_FROM_CC_SWITCH.md)

## License

[MIT](./LICENSE)
