// Provider types - kept as string for backward compatibility with stored data.
export type ProviderType = string

// v3.2.0: ClientKind - 客户端类型 (替代 ProviderType)
// ProviderType 混淆了供应商、客户端、协议格式,逐步迁移到 ClientKind
export type ClientKind = 'claude_code' | 'grok' | 'codex' | 'claude_desktop'

export type DesktopClientKind = Extract<ClientKind, 'codex' | 'claude_desktop'>
export type DesktopChangeSource = 'user' | 'key_edit' | 'startup'

export type CodexAccessMode = 'coexist' | 'takeover'
export type CodexAppRefreshStatus = 'refreshed' | 'app_not_running' | 'need_reopen' | 'skipped'

export interface CodexAppRefreshResult {
  status: CodexAppRefreshStatus
  restartedPids: number[]
  newPids: number[]
  message?: string | null
}

/** Configuration facts, never a claim that a desktop client has reloaded them. */
export interface DesktopConnectionState {
  clientKind: DesktopClientKind
  status: 'official' | 'taken_over' | 'not_found' | 'error' | 'unknown'
  route: { providerId: string; apiKeyId: string; profileId?: string | null } | null
  lastConfigChange: {
    action: 'takeover' | 'restore' | 'sync'
    source: DesktopChangeSource
    changedAt: string
    version: number
  } | null
  syncFailure: { source: DesktopChangeSource; occurredAt: string; message: string } | null
  warning: string | null
  codexMode?: CodexAccessMode
  externalProvider?: string | null
  legacyHistoryKept?: boolean | null
}

export interface DesktopOperationResult {
  clientKind: DesktopClientKind
  action: 'takeover' | 'switch_route' | 'restore'
  completion: 'complete' | 'partial'
  routeChanged: boolean
  configChanged: boolean
  modelCount: number | null
  nextAction: 'reopen_client' | 'none'
  refreshStatus?: CodexAppRefreshStatus
  updatedAt: string
  warning: string | null
  state: DesktopConnectionState
}

/**
 * Which ledger produced the row: the local proxy or one of the indexed
 * Antigravity installations. The strings match `antigravity_usage_events.source`.
 */
export type RequestLogSource = 'proxy' | 'antigravity_desktop' | 'antigravity_cli'

/** Ledger scope is applied by SQL before aggregation, count and pagination. */
export interface RequestLogFilter {
  providerId?: string
  apiKeyId?: string
  instanceId?: string
  outcome?: 'success' | 'failed' | 'client_error' | 'upstream_error' | 'transport_error'
  population?: 'all' | 'with_usage'
  /** Omitted means the merged ledger of every source. */
  source?: RequestLogSource
}

// 接入形态: cc-use 能不能亲自启动这个客户端
export type IntegrationForm =
  | 'process_injection' // 进程级: wrapper 注入 env (Claude Code)
  | 'config_takeover' // 配置级: 改客户端配置文件指向本地代理 (Codex/Claude Desktop)

// 配置作用域 (只对 config_takeover 有意义)
export type ConfigScope =
  | 'codex_user_config' // ~/.codex/config.toml
  | 'claude_desktop_app_config'

// ClientKind 配置
export interface ClientKindConfig {
  kind: ClientKind
  label: string
  form: IntegrationForm
  cliCommand?: string // 仅 process_injection 有值
}

// ClientKind 配置表
export const CLIENT_KIND_CONFIGS: ClientKindConfig[] = [
  {
    kind: 'claude_code',
    label: 'Claude Code',
    form: 'process_injection',
    cliCommand: 'claude',
  },
  {
    kind: 'grok',
    label: 'Grok Build',
    form: 'process_injection',
    cliCommand: 'grok',
  },
  {
    kind: 'codex',
    label: 'Codex Desktop',
    form: 'config_takeover',
    // Desktop app config takeover; no terminal command.
  },
  {
    kind: 'claude_desktop',
    label: 'Claude Desktop',
    form: 'config_takeover',
  },
]

// Helper: 获取 ClientKind 配置
export function getClientKindConfig(kind: ClientKind): ClientKindConfig {
  const config = CLIENT_KIND_CONFIGS.find((c) => c.kind === kind)
  if (!config) {
    return CLIENT_KIND_CONFIGS[0] // Default to claude_code
  }
  return config
}

// ClientConfig - 客户端专用配置 (存储在 ApiKey.clientConfigs 中)
export type UpstreamAuthScheme = 'x-api-key' | 'bearer' | 'none'

export interface ClientConfig {
  baseUrl?: string // 覆盖 provider.baseUrl
  authScheme?: UpstreamAuthScheme // 覆盖上游认证头
  /**
   * 转发时使用的 User-Agent。留空表示保留客户端原值。
   *
   * 与 baseUrl / authScheme 的「只增不改」语义相反：此处是**覆盖**，
   * 因为选定身份的目的就是说清上游该看到谁。
   */
  proxyUserAgent?: string
}

// 临时兼容: ProviderType -> ClientKind 映射
export function providerTypeToClientKind(type: ProviderType): ClientKind {
  if (type === 'claude' || type === 'claude_code') return 'claude_code'
  if (type === 'grok') return 'grok'
  if (type === 'codex') return 'codex'
  if (type === 'claude_desktop') return 'claude_desktop'
  return 'claude_code' // fallback
}

// 临时兼容: ClientKind -> ProviderType 映射 (仅进程级 CLI 与 Codex)
export function clientKindToProviderType(kind: ClientKind): ProviderType | null {
  if (kind === 'claude_code') return 'claude_code'
  if (kind === 'grok') return 'grok'
  if (kind === 'codex') return 'codex'
  return null // claude_desktop 无对应 ProviderType
}

export const CLI_CLIENT_KINDS: ClientKind[] = ['claude_code', 'grok']
export const CONFIG_TAKEOVER_CLIENT_KINDS: ClientKind[] = ['codex', 'claude_desktop']

export function isCliClientKind(kind: string): kind is ClientKind {
  return kind === 'claude_code' || kind === 'grok'
}

export function getClientKindLabel(kind: string): string {
  switch (kind) {
    case 'claude':
    case 'claude_code':
      return 'Claude Code'
    case 'codex':
      return 'Codex Desktop'
    case 'grok':
      return 'Grok Build'
    case 'claude_desktop':
      return 'Claude Desktop'
    default:
      return kind
  }
}

export function normalizeClientKind(type: string): ClientKind {
  return providerTypeToClientKind(type)
}

export type PresetIcon = 'claude' | 'codex' | 'deepseek' | 'newapi' | 'custom'

// Terminal types
export type TerminalType = 'iterm2' | 'terminal'

// Terminal type display labels
export const TERMINAL_TYPE_LABELS: Record<TerminalType, string> = {
  iterm2: 'iTerm2',
  terminal: 'Terminal (macOS)',
}

// Format inline env vars + command (unix format)
export function formatEnvCommand(envVars: Record<string, string>, command: string): string {
  const entries = Object.entries(envVars)
  const inline = entries.map(([k, v]) => `${k}="${v}"`).join(' ')
  return `${inline} ${command}`
}

// Usage data structure (from NewAPI or custom API)
export interface UsageData {
  total?: number // Total quota
  used?: number // Used amount
  remaining?: number // Remaining amount
  unit?: string // Unit (e.g., "USD", "tokens")
  isUnlimited?: boolean // Whether unlimited
  expireAt?: string // Expiration time
  /** Rolling metering periods, for providers that meter by period. */
  windows?: UsageWindow[]
  /** Per-group breakdowns; groups are shown side by side, never averaged. */
  groups?: UsageGroup[]
}

/** One metering period, e.g. OpenCode Go's 5h / weekly / monthly. */
export interface UsageWindow {
  /** Stable provider-supplied id. */
  id: string
  /** Display label; the raw id when this build has no name for the period. */
  label: string
  /** Percent used; null when the provider did not report one. */
  usedPercent: number | null
  resetsAt: string | null
  status: string | null
}

export interface UsageGroup {
  id: string
  label: string
  windows: UsageWindow[]
}

// CLI configuration for environment variable injection. Only Claude Code is a
// process-launched client in 3.2.0; desktop clients use config takeover.
export interface ProviderTypeConfig {
  type: string
  label: string
  envKeyName: string
  envBaseUrlName: string
  defaultBaseUrl: string
  cliCommand: string
}

export const PROVIDER_TYPE_CONFIGS: ProviderTypeConfig[] = [
  {
    type: 'claude_code',
    label: 'Claude Code',
    envKeyName: 'ANTHROPIC_AUTH_TOKEN',
    envBaseUrlName: 'ANTHROPIC_BASE_URL',
    defaultBaseUrl: 'https://api.anthropic.com',
    cliCommand: 'claude',
  },
  {
    type: 'grok',
    label: 'Grok Build',
    envKeyName: 'XAI_API_KEY',
    envBaseUrlName: '',
    defaultBaseUrl: 'https://api.x.ai/v1',
    cliCommand: 'grok',
  },
]

// Helper function to get provider type config
export function getProviderTypeConfig(type: string): ProviderTypeConfig {
  const normalized = normalizeClientKind(type)
  const config = PROVIDER_TYPE_CONFIGS.find((c) => c.type === normalized)
  if (!config) {
    return PROVIDER_TYPE_CONFIGS[0]
  }
  return config
}

// Generate terminal command for a provider
export function generateTerminalCommand(
  provider: { type: ProviderType; baseUrl: string },
  apiKey: string,
  useProxy: boolean = false,
  proxyPort: number = 12345,
): string {
  const clientKind = normalizeClientKind(provider.type)
  if (!isCliClientKind(clientKind)) {
    throw new Error(`${getClientKindLabel(clientKind)} uses config takeover, not terminal launch`)
  }
  const config = getProviderTypeConfig(clientKind)
  if (clientKind === 'grok') {
    const key = useProxy ? 'proxy' : apiKey
    return formatEnvCommand(
      { [useProxy ? 'CC_USE_GROK_TOKEN' : 'XAI_API_KEY']: key },
      useProxy ? 'grok -m cc-use' : 'grok',
    )
  }
  const baseUrl = useProxy ? `http://localhost:${proxyPort}` : provider.baseUrl
  const key = useProxy ? 'proxy' : apiKey

  const envVars: Record<string, string> = {
    [config.envBaseUrlName]: baseUrl,
    [config.envKeyName]: key,
  }
  return formatEnvCommand(envVars, config.cliCommand)
}

export interface Provider {
  id: string
  name: string
  baseUrl: string
  httpProxy: string | null
  website: string | null
  remark: string | null
  token: string | null
  icon: string | null
  // Balance configuration
  walletBalanceType: 'none' | 'newapi' | 'custom' | 'deepseek'
  walletBalanceUrl: string | null
  walletBalancePath: string | null
  walletBalanceHeaders: string | null
  walletBalanceUserId: string | null
  cachedWalletBalance: number | null
  /** Currency of the cached balance; null when the endpoint did not say. */
  cachedWalletBalanceCurrency: string | null
  lastBalanceCheckedAt: string | null
  // Usage configuration. `deepseek` and `opencode-go` are read by their own
  // service branches; the stored string is the source of truth.
  usageType: 'none' | 'newapi' | 'custom' | 'deepseek' | 'opencode-go'
  usageUrl: string | null
  usagePath: string | null
  usageHeaders: string | null
  cachedUsage: UsageData | null
  lastUsageCheckedAt: string | null
  isActive: boolean
  sortOrder: number
  /** Origin template. Descriptive only; it never locks any field. */
  presetId: string
  /** Defaults a new key for this provider inherits. */
  defaultKeyConfig: ProviderDefaultKeyConfig | null
  /**
   * Request-shaping adapter id. Saved configuration, never re-derived from the
   * preset label; an id this build does not implement is reported.
   */
  requestAdapter: string
  /** Gateway `/responses` rectification; off until explicitly enabled. */
  responsesRectifier: boolean
  /**
   * The account query — request and reader in one editable script. Empty or
   * null means this provider has no account query configured.
   */
  walletBalanceScript: string | null
  /**
   * Extra headers this provider's inference traffic carries, as a JSON object.
   * Additive: a header the client already sent is never overwritten.
   */
  requestHeaders: string | null
  /** Query switch + scheme. Null on pre-config rows (script shows the intent). */
  queryConfig: QueryConfig | null
  /**
   * Which scope this provider's quota belongs to. `account` queries the
   * service account and owns the account query UI; `key` means the quota is
   * per API key, so the provider level exposes no account query at all.
   */
  queryScope: QueryScope
}

/**
 * Defaults a newly created key for a provider starts from. Mirrors the key
 * editor's own configuration shapes so a key created without opening any
 * advanced tab is still complete. Never holds an inference credential.
 */
export interface ProviderDefaultKeyConfig {
  types?: ClientKind[]
  clientConfigs?: Partial<Record<ClientKind, ClientConfig>>
  modelMapping?: string
  config?: CliConfig
  usageType?: 'none' | 'newapi' | 'custom'
  usageUrl?: string
  usagePath?: string
  usageHeaders?: string
  /** The quota query a new key for this provider starts with, if any. */
  usageScript?: string
  queryConfig?: QueryConfig
}

/**
 * An initialisation template, not a lock: it fills a new provider in and stays
 * editable afterwards. `presetId` records where an account started; it never
 * proves the current endpoint is still the vendor's.
 */
export interface ProviderPreset {
  id: string
  defaultName: string
  baseUrl: string
  icon: PresetIcon
  /** The site address belongs to the user and cannot be preset (New API). */
  requiresSiteAddress: boolean
  /** Balance / quota queries need an account credential separate from the key. */
  needsAccountCredential: boolean
  /**
   * The scope a provider created from this template starts with. `key` means
   * the service meters each key, so the template carries no account query.
   */
  queryScope: QueryScope
  walletBalanceType: Provider['walletBalanceType']
  /**
   * The request the balance query sends, complete with its headers: the
   * settings dialog shows this as an editable block, so a preset that ships
   * only a URL would leave half the request invisible.
   */
  walletBalanceUrl: string | null
  walletBalanceHeaders: string | null
  usageType: string
  usageUrl: string | null
  usageHeaders: string | null
  /** The account query this template ships. */
  walletBalanceScript: string | null
  /** Request adapter this provider runs. Saved config, not a label. */
  requestAdapter: string
  defaultKeyConfig: ProviderDefaultKeyConfig
}

/**
 * The persisted query switch + scheme choice for a provider (account scope)
 * or a key (key scope). Absent on rows saved before the switch existed, where
 * a non-empty script carried the implicit enabled state.
 */
export interface QueryConfig {
  enabled: boolean
  /** A catalogue scheme id, or `custom` for a hand-written script. */
  schemeId: string
}

export type QueryScope = 'account' | 'key'

/** One named scheme of the backend catalogue. Config, not behaviour. */
export interface QuerySchemeInfo {
  id: string
  scope: QueryScope
  /** i18n key for the user-facing name. */
  labelKey: string
  /** i18n key for one line naming the endpoint and the credential. */
  descriptionKey: string
  credentialRequirements: ('apiKey' | 'accessToken' | 'userId')[]
  /** Whether the scheme reports metering periods, on either scope. */
  supportsWindows: boolean
  /** The whole script the scheme runs; stored verbatim when saved. */
  script: string
}

/** The input of an explicit, unsaved-draft query test. Nothing is persisted. */
export interface QueryTestInput {
  scope: QueryScope
  baseUrl: string
  script: string
  httpProxy?: string
  /** The draft's own key value. For keys this is the only credential there is. */
  apiKey?: string
  /** Account-scope only: the service's account token. */
  accessToken?: string
  /** Account-scope only: the service's account user id. */
  userId?: string
  /** Account scope only: a saved provider whose borrow rule may apply. */
  providerId?: string
}

/** What a draft test answered. Domain failures land in `error`; no raw response. */
export interface QueryTestResult {
  scope: QueryScope
  usage: UsageData | null
  isValid: boolean
  invalidMessage: string | null
  error: string | null
}

export interface CreateProviderInput {
  name: string
  baseUrl: string
  httpProxy?: string
  website?: string
  remark?: string
  token?: string
  icon?: string
  walletBalanceType?: 'none' | 'newapi' | 'custom' | 'deepseek'
  walletBalanceUrl?: string
  walletBalancePath?: string
  walletBalanceHeaders?: string
  walletBalanceUserId?: string
  usageType?: 'none' | 'newapi' | 'custom' | 'deepseek' | 'opencode-go'
  usageUrl?: string
  usagePath?: string
  usageHeaders?: string
  walletBalanceScript?: string
  requestHeaders?: string
  /** Query switch + scheme; absent lets the stored script decide. */
  queryConfig?: QueryConfig
  /** Origin template; absent means the provider was created by hand. */
  presetId?: string
  /** Defaults a new key for this provider inherits. */
  defaultKeyConfig?: ProviderDefaultKeyConfig
  requestAdapter?: string
  /** `undefined` leaves the stored switch alone. */
  responsesRectifier?: boolean
}

export interface UpdateProviderInput extends Partial<CreateProviderInput> {
  id: string
  isActive?: boolean
  /** `undefined` leaves the stored key defaults alone. */
  defaultKeyConfig?: ProviderDefaultKeyConfig
}

// API Key types
export interface ApiKey {
  id: string
  providerId: string
  alias: string | null
  value: string
  types: ClientKind[]
  priority: number
  isExhausted: boolean
  isActive: boolean
  config?: CliConfig // Per-key configuration override
  // Key-level usage/quota
  usageType: 'none' | 'newapi' | 'custom'
  usageUrl: string | null
  usagePath: string | null
  usageHeaders: string | null
  /** This key's own quota query. Empty or null means none is configured. */
  usageScript: string | null
  /** Quota switch + scheme for this key. Null on pre-config rows. */
  queryConfig: QueryConfig | null
  /** Optional account access token persisted independently on the key. */
  accessToken?: string | null
  /** Optional account user id persisted independently on the key. */
  accountUserId?: string | null
  /** Hand-written custom usage script preserved across scheme switches. */
  customUsageScript?: string | null
  cachedUsage: UsageData | null
  lastUsageCheckedAt: string | null
  modelMapping: string | null
  clientConfigs?: Partial<Record<ClientKind, ClientConfig>>
  // Failover state — managed by the proxy's key_selector
  cooldownUntil: string | null
  lastErrorAt: string | null
  lastErrorKind: string | null
  consecutiveErrors: number
}

export interface CreateApiKeyInput {
  providerId: string
  alias?: string
  value: string
  types?: ClientKind[]
  priority?: number
  isActive?: boolean
  config?: CliConfig
  usageType?: 'none' | 'newapi' | 'custom'
  usageUrl?: string
  usagePath?: string
  usageHeaders?: string
  usageScript?: string
  queryConfig?: QueryConfig
  accessToken?: string
  accountUserId?: string
  customUsageScript?: string
  modelMapping?: string
  clientConfigs?: Partial<Record<ClientKind, ClientConfig>>
}

export interface UpdateApiKeyInput {
  id: string
  alias?: string
  value?: string
  types?: ClientKind[]
  priority?: number
  isExhausted?: boolean
  isActive?: boolean
  config?: CliConfig
  usageType?: 'none' | 'newapi' | 'custom'
  usageUrl?: string
  usagePath?: string
  usageHeaders?: string
  usageScript?: string
  queryConfig?: QueryConfig
  accessToken?: string
  accountUserId?: string
  customUsageScript?: string
  modelMapping?: string
  clientConfigs?: Partial<Record<ClientKind, ClientConfig>>
}

// Project types
export interface Project {
  id: string
  name: string
  path: string
  groupName: string | null
  remark: string | null
  providerId: string | null
  apiKeyId: string | null
  cliType: ProviderType // CLI type for launching terminal
  terminalType: TerminalType
  prelaunchCommand: string | null
  lastOpenedAt: string | null
  bindings?: Partial<Record<'claude_code' | 'grok', ProjectClientBinding>>
}

export interface ProjectClientBinding {
  cliType: 'claude_code' | 'grok'
  providerId: string | null
  apiKeyId: string | null
  clientProfileId?: string | null
  terminalType: TerminalType
  prelaunchCommand: string | null
}

export interface ProjectClientBindingInput {
  cliType: 'claude_code' | 'grok'
  providerId: string | null
  apiKeyId: string | null
  clientProfileId?: string | null
  terminalType?: TerminalType
  prelaunchCommand: string | null
}

export interface CreateProjectInput {
  name: string
  path: string
  groupName?: string
  remark?: string
  providerId?: string
  apiKeyId?: string
  cliType?: ProviderType
  terminalType?: TerminalType
  prelaunchCommand?: string
}

export interface UpdateProjectInput {
  id: string
  name?: string
  groupName?: string
  remark?: string
  providerId?: string
  apiKeyId?: string
  cliType?: ProviderType
  terminalType?: TerminalType
  prelaunchCommand?: string
}

// Proxy types
export interface ProxyStatus {
  isRunning: boolean
  port: number
  requestCount: number
  lastError: string | null
}

/// Realtime console event — a discriminated union carried over one transport.
/// Mirrors the Rust `proxy::console::ConsoleEvent` tagged serde enum.
/// - `category: "request"` — a proxy request crossing the handler
/// - `category: "log"` — a log record from Rust `log::*` in daemon/app or a
///   renderer `console.*` call (captured by rendererConsoleTap)
///
/// Not persisted. When the Console page is closed, in-flight events are
/// dropped and history does not replay on reopen.
export type ConsoleEvent = ConsoleRequestEvent | ConsoleLogEvent

export interface ConsoleRequestEvent {
  category: 'request'
  /// Stable id for one proxied request. Pending and final events with the
  /// same id should be merged by the renderer.
  requestId?: string | null
  /// UTC timestamp formatted `YYYY-MM-DD HH:MM:SS` (seconds resolution).
  timestamp: string
  /// HTTP method, or "WS" for websocket upgrades.
  method: string
  /// Incoming request path + query as seen by the proxy.
  path: string
  /// Upstream response status; null for pre-dispatch rejections.
  status: number | null
  /// Wall-clock latency from handler entry to emission.
  latencyMs: number | null
  /// Final upstream URL we forwarded to; null for rejection / passthrough miss.
  upstream: string | null
  /// Model actually forwarded upstream; null when it was never determined.
  /// The list shows this instead of the URL, and never guesses it.
  model?: string | null
  /// Recognized purpose; null on ordinary requests.
  requestKind?: string | null
  /// Provider display name; null for passthrough or rejection.
  provider: string | null
  /// API key alias; null for passthrough or rejection.
  keyAlias: string | null
  /// Classification tag.
  kind: string
  message?: string | null
  /// Detail-mode fields (only present when detail mode is on).
  requestHeaders?: string[] | null
  requestBody?: string | null
  responseHeaders?: string[] | null
  responseBody?: string | null
}

export interface ConsoleLogEvent {
  category: 'log'
  /// v3.10.0: stable id assigned when the record was created, so the same line
  /// arriving live and again from the on-disk copy collapses into one row.
  id?: string
  /// UTC timestamp `YYYY-MM-DD HH:MM:SS`.
  timestamp: string
  /// Severity.
  level: 'error' | 'warn' | 'info' | 'debug' | 'trace' | string
  /// Where the log came from.
  source: 'daemon' | 'app' | 'renderer' | string
  /// Log target / module path; null if unknown (renderer console).
  target: string | null
  /// Log message body.
  message: string
}

/**
 * A persisted console record as returned by `console_log_read_recent`.
 * `source`/`epoch`/`seq` are stable enough to rebuild a missing event id as
 * `source:epoch:seq`.
 */
export interface ConsoleLogRecordRef {
  source: string
  epoch: string
  seq: number
  /** UTC timestamp `YYYY-MM-DD HH:MM:SS`. */
  at: string
  id: string
  event: ConsoleEvent
}

/**
 * Retention state of the on-disk recovery window. The store keeps the current
 * local natural day plus the two before it, so `retentionStartDate` names the
 * oldest local day still guaranteed to be readable.
 */
export interface ConsoleLogRetention {
  /** Oldest local `YYYY-MM-DD` still kept; null when nothing is stored. */
  retentionStartDate: string | null
  /** Older records were evicted by the size budget, not by the day window. */
  capacityEvicted: boolean
  /** A record was cut down to the size limit before it was written. */
  trimmed: boolean
  /** Records skipped while compacting a file because the line was corrupt. */
  corrupted: number
  /** The read itself was capped by `limit`, so older records exist on disk. */
  limited: boolean
}

export interface ConsoleLogPage {
  generation: string
  /// Something is missing from this page (size budget, day window, or limit).
  truncated: boolean
  retention?: ConsoleLogRetention
  records: ConsoleLogRecordRef[]
}

/** Per-owner writer state. `available: false` means that owner is offline. */
export interface ConsoleLogSourceStatus {
  available: boolean
  dropped: number
  writeFailed: number
  trimmed: number
  capacityEvicted: boolean
}

export interface ConsoleLogStatus {
  /// Legacy total kept for older callers; equals app.dropped + daemon.dropped.
  dropped: number
  app: ConsoleLogSourceStatus
  daemon: ConsoleLogSourceStatus
}

/** Per-owner result of a clear; one owner failing is visible, not hidden. */
export interface ConsoleLogClearResult {
  ok: boolean
  app: boolean
  daemon: boolean
}

/**
 * A renderer log line as sent to the persistence bridge. The backend forces
 * `source: "renderer"`, so callers cannot forge another owner's records.
 */
export interface RendererLogRecord {
  /** Cross-reload unique id: `renderer-<epoch>-<seq>`. */
  id: string
  /** UTC timestamp `YYYY-MM-DD HH:MM:SS`. */
  timestamp: string
  level: 'error' | 'warn' | 'info' | 'debug'
  target: string | null
  message: string
}

/** Enqueue result, not a disk-write acknowledgement. */
export interface ConsoleLogAppendResult {
  accepted: number
  rejected: number
}

// CLI configuration for Claude Code or Codex
export interface CliConfig {
  model?: string
  maxTokens?: number
  temperature?: number
  systemPrompt?: string
  [key: string]: unknown // Allow additional custom fields
}

export interface TerminalLaunchPreview {
  cliType: ProviderType
  env: Record<string, string>
  command: string
  prelaunchCommand?: string | null
}

// Global settings types
/**
 * How the daemon listens. `loopback` binds 127.0.0.1 only (default);
 * `lan` binds all interfaces so other devices on the local network can reach
 * the gateway. The management API stays loopback-only in both modes.
 */
export type ProxyListenScope = 'loopback' | 'lan'

/** One reachable LAN entry for the gateway port. */
export interface ProxyLanAddress {
  ip: string
  /** Ready-to-use `http://<ip>:<port>` base URL. */
  url: string
  /** Interface name (e.g. `en0`) so Wi-Fi can be told from Ethernet. */
  interface: string | null
}

/** Read-only network description used by the gateway/settings screens. */
export interface ProxyLanInfo {
  port: number
  scope: ProxyListenScope
  addresses: ProxyLanAddress[]
}

export interface GlobalSettings {
  defaultProviderType: ProviderType
  proxyPort: number
  /** Defaults to loopback; only `lan` binds non-loopback interfaces. */
  proxyListenScope: ProxyListenScope
  defaultTerminalType: TerminalType
  closeToTray: boolean
  daemonEnabled: boolean
  claudeConfig?: CliConfig
  codexConfig?: CliConfig
}

// Import/Export types
export interface ExportData {
  version: string
  exportedAt: string
  providers: ExportProvider[]
  usageLogs: UsageLog[]
  requestLogs: RequestLog[]
}

export interface ExportProvider {
  id: string
  name: string
  type: ProviderType
  baseUrl: string
  httpProxy?: string
  website?: string
  remark?: string
  icon?: string
  walletBalanceType?: 'none' | 'newapi' | 'custom' | 'deepseek'
  walletBalanceUrl?: string
  walletBalancePath?: string
  walletBalanceHeaders?: string
  usageType?: 'none' | 'newapi' | 'custom'
  usageUrl?: string
  usagePath?: string
  usageHeaders?: string
  walletBalanceScript?: string
  requestHeaders?: string
  queryConfig?: QueryConfig
  apiKeys: ExportApiKey[]
}

export interface ExportApiKey {
  id: string
  alias?: string
  value: string
  types?: ProviderType[]
  priority: number
  usageScript?: string
  queryConfig?: QueryConfig
}

/**
 * v3.7.0: request outcome recorded on every logged request. `failed` is the
 * Antigravity projection of one generation that ended in an API/stream error;
 * proxy rows keep their specific `*_error` kinds.
 */
export type RequestOutcome =
  | 'success'
  | 'failed'
  | 'client_error'
  | 'upstream_error'
  | 'transport_error'

export interface RequestLog {
  id: string
  providerId: string | null
  apiKeyId: string | null
  projectId: string | null
  sessionId: string | null
  model: string | null
  requestModel: string | null
  upstreamRequestModel?: string | null
  responseModel?: string | null
  requestKind?: 'auto_mode' | null
  /** v3.10.0: proxy request id, shared with console events and audit rows. */
  requestId?: string | null
  inputTokens: number
  outputTokens: number
  cacheReadTokens: number
  cacheCreationTokens: number
  latencyMs: number | null
  firstTokenMs: number | null
  /** Last live output timestamp; absent on older exports. */
  lastTokenMs?: number | null
  statusCode: number | null
  errorMessage: string | null
  /** v3.7.0: what actually happened to the request. */
  outcome: RequestOutcome | null
  isStreaming: boolean
  createdAt: string
  // Snapshot columns — preserve display names after entity deletion
  keyAlias?: string | null
  providerName?: string | null
  projectName?: string | null
}

// Export options
export interface ExportOptions {
  includeProviders: boolean
  includeApiKeys: boolean
  includeUsageLogs: boolean
  includeRequestLogs: boolean
}

// Import options
export interface ImportOptions {
  overwrite: boolean // If true, overwrite existing providers with same name
}

// Import result
export interface ImportResult {
  imported: number
  skipped: number
  errors: string[]
}

// Session types for proxy hot-switching
export interface ProxySession {
  sessionToken: string
  providerId: string
  apiKeyId: string
  clientProfileId?: string | null
  projectId: string | null
  createdAt: string
  displayName: string | null
  isActive: boolean
  /** Gateway-only connection overrides; absent/null for every other session. */
  connectionConfig?: GatewayConnectionConfig | null
}

// ── Client Profile (Scheme A: decoupled client configuration) ──

export interface ClientProfileConnectionConfig {
  baseUrl?: string | null
  authScheme?: UpstreamAuthScheme | null
  userAgent?: string | null
}

export interface ClientProfile {
  id: string
  name: string
  clientKind: ClientKind
  providerId: string
  apiKeyId: string
  modelConfig: string | null
  connectionConfig: ClientProfileConnectionConfig | null
  launchEnv: CliConfig | null
  isDefault: boolean
  sortOrder: number
  createdAt: string
  updatedAt: string
}

export interface CreateClientProfileInput {
  name: string
  clientKind: ClientKind
  providerId: string
  apiKeyId: string
  modelConfig?: string | null
  connectionConfig?: ClientProfileConnectionConfig | null
  launchEnv?: CliConfig | null
  isDefault?: boolean
}

export interface UpdateClientProfileInput {
  id: string
  name?: string
  providerId?: string
  apiKeyId?: string
  modelConfig?: string | null
  connectionConfig?: ClientProfileConnectionConfig | null
  launchEnv?: CliConfig | null
  isDefault?: boolean
}

/**
 * Connection overrides a gateway outlet applies to traffic from external
 * clients. Empty/null baseUrl and userAgent mean "not overridden"; authScheme
 * is always explicit because a gateway must never guess the auth header.
 */
export type GatewayAuthScheme = 'auto' | 'bearer' | 'x-api-key' | 'x-goog-api-key' | 'none'

export interface GatewayConnectionConfig {
  /** Upstream base URL override; null means "use the provider default". */
  baseUrl?: string | null
  authScheme: GatewayAuthScheme
  /** Outbound User-Agent override; null means "no override". */
  userAgent?: string | null
  /** Whether to strictly restrict inference requests to the provider's saved model catalog (default false). */
  strictModelCatalog?: boolean
}

export type ModelApiProtocol =
  | 'openai-responses'
  | 'openai-completions'
  | 'anthropic-messages'
  | 'google-generative-ai'

export interface ProviderModelQueryConfig {
  apiKeyId?: string | null
  baseUrl?: string | null
  authScheme: GatewayAuthScheme
  userAgent?: string | null
}

/** Explicitly saved provider models; revision guards concurrent editors. */
export interface ProviderModelCatalog {
  models: ClientModel[]
  revision: number
  updatedAt: string | null
  queryConfig?: ProviderModelQueryConfig | null
}

export type MetadataFieldSource = 'upstream' | 'models_dev'

export interface ModelMetadataSources {
  contextWindow?: MetadataFieldSource
  maxOutputTokens?: MetadataFieldSource
  supportsImage?: MetadataFieldSource
  supportsReasoning?: MetadataFieldSource
  reasoningEfforts?: MetadataFieldSource
}

export interface ClientModel {
  id: string
  displayName: string
  contextWindow?: number
  maxOutputTokens?: number
  supportsImage?: boolean
  supportsReasoning?: boolean
  reasoningEfforts?: string[]
  api?: ModelApiProtocol | null
}

export interface ModelsDevProviderSummary {
  id: string
  name: string
  api?: string
  modelCount: number
}

export interface ModelsDevQueryInput {
  providerId?: string
  modelsDevProviderId?: string
  search?: string
  supportsImage?: boolean
  supportsReasoning?: boolean
  minContextWindow?: number
  limit?: number
}

export interface ModelsDevQueryResult {
  providers: ModelsDevProviderSummary[]
  recommendedProviderId?: string
  savedProviderId?: string
  activeProviderId?: string
  models: ClientModel[]
  totalModels: number
  fetchedAt: string
  fromCache: boolean
  error?: string
}

export interface ModelsDevEnrichInput {
  providerId: string
  models: ClientModel[]
  modelsDevProviderId?: string
}

export interface ModelsDevEnrichResult {
  models: ClientModel[]
  matchedModelsDevProvider?: string
  fromCache: boolean
  error?: string
}

export interface IconDeleteResult {
  deleted: boolean
  usedBy: { id: string; name: string }[]
}

/** A persistent local outlet bound to exactly one API key. */
export interface Gateway {
  sessionToken: string
  displayName: string
  providerId: string
  providerName: string
  apiKeyId: string
  keyAlias: string | null
  isActive: boolean
  createdAt: string
  lastSeenAt: string
  /** Normalized connection overrides; defaults to `{ authScheme: 'auto' }`. */
  connectionConfig: GatewayConnectionConfig
}

export interface DshProfileStatus {
  name: string
  path: string
  exists: boolean
  syncedRoutes: string[]
}

export interface DshSyncStatus {
  dshHome: string
  detected: boolean
  profiles: DshProfileStatus[]
  shadowedByHomePatch: boolean
  hasHeaderPlugin: boolean
}

export interface DshSyncApplyInput {
  gatewayTokens: string[]
  profileNames?: string[]
}

export interface DshSyncResult {
  writtenProfiles: string[]
  syncedRoutes: string[]
  warnings: string[]
}

export type ManagedInstanceStatus = 'launching' | 'running' | 'stale' | 'stopped' | 'failed'

export interface ManagedInstance {
  id: string
  sessionToken: string
  projectId: string | null
  providerId: string | null
  apiKeyId: string | null
  clientProfileId?: string | null
  cliType: ProviderType
  terminalType: TerminalType
  projectPath: string
  shellPid: number | null
  processPid: number | null
  status: ManagedInstanceStatus | string
  assignmentSource: string | null
  lastSeenAt: string
  launchedAt: string
  stoppedAt: string | null
  stopReason: string | null
  exitCode: number | null
}

export interface UpdateManagedInstanceAssignmentInput {
  id: string
  providerId: string
  apiKeyId: string
  clientProfileId?: string | null
  assignmentSource?: string
}

// Usage log types for statistics
export interface UsageLog {
  id: string
  projectId: string | null
  projectName: string
  providerId: string | null
  providerName: string | null
  apiKeyId: string | null
  apiKeyAlias: string | null
  keyType: ProviderType | null
  launchedAt: string
  duration: number | null
}

// Usage statistics
export interface UsageStats {
  totalLaunches: number
  uniqueProjects: number
  uniqueKeys: number
  byProject: { projectId: string; projectName: string; count: number }[]
  byKey: {
    keyId: string
    keyAlias: string
    providerName: string
    keyType: ProviderType
    count: number
  }[]
  byDate: { date: string; count: number }[]
}

// Time range for statistics query
export type StatsTimeRange =
  | 'today'
  | 'yesterday'
  | 'week'
  | 'last30Days'
  | 'lastYear'
  | 'month'
  | 'lastMonth'
  | 'year'
  | 'all'
  | `custom:${string}:${string}`

// v3.7.0 usage statistics — token-only, see docs/v3.7.0/usage-stats-rework.md
export interface UsageStatsSummary {
  /** Billable requests (carried tokens). */
  totalRequests: number
  /** Requests with outcome != success, counted over the full log. */
  failedRequests: number
  totalInputTokens: number
  totalOutputTokens: number
  totalCacheReadTokens: number
  totalCacheCreationTokens: number
  /** input + output + cache_read + cache_creation */
  totalTokens: number
  /** cache_read / (input + cache_read + cache_creation) */
  cacheHitRate: number
  avgLatencyMs: number | null
  avgFirstTokenMs: number | null
  avgOutputTokensPerSecond: number | null
  /**
   * True when the scoped population mixes proxy and Antigravity rows without an
   * explicit `source` filter; the three performance averages are then null
   * because averaging incomparable durations would invent a number.
   */
  performanceMixedSources: boolean
}

export interface DailyTrendItem {
  date: string
  /** All four buckets combined. */
  tokens: number
  requests: number
  inputTokens: number
  outputTokens: number
  cacheReadTokens: number
  cacheCreationTokens: number
}

export interface RecentRequestLogDisplay {
  id: string
  requestKind?: 'auto_mode' | null
  /** v3.10.0: proxy request id, shared with console events and audit rows. */
  requestId?: string | null
  model: string | null
  upstreamRequestModel?: string | null
  responseModel?: string | null
  keyAlias: string | null
  providerName: string | null
  projectName: string | null
  inputTokens: number
  outputTokens: number
  cacheReadTokens: number
  cacheCreationTokens: number
  latencyMs: number | null
  firstTokenMs: number | null
  outputTokensPerSecond: number | null
  statusCode: number | null
  outcome: RequestOutcome | null
  errorMessage: string | null
  createdAt: string
  /** `proxy` | `antigravity_desktop` | `antigravity_cli`; null on rows read before the merge. */
  source?: string | null
  /** Antigravity only: the thinking/response split inside `outputTokens`. */
  thinkingTokens?: number | null
  responseTokens?: number | null
  /** Antigravity only: pure streaming generation time after the first token. */
  generationMs?: number | null
  /**
   * Antigravity only: failed HTTP attempts before this generation succeeded.
   * Proxy requests have no equivalent, so they leave it null.
   */
  retryCount?: number | null
}

export interface PaginatedRecentRequests {
  items: RecentRequestLogDisplay[]
  total: number
  page: number
  pageSize: number
}

/**
 * Result of one Antigravity reconciliation pass. Counts describe file
 * bookkeeping, not usage: a rescanned conversation whose rows did not change
 * still counts as scanned only.
 */
export interface AntigravitySyncSummary {
  scannedFiles: number
  updatedConversations: number
  removedFiles: number
}

export interface UsageDimensionItem {
  id: string
  name: string
  detail: string
  tokens: number
  requests: number
}

export interface DailyModelUsageItem {
  date: string
  model: string
  tokens: number
}

export interface UsageStatistics {
  summary: UsageStatsSummary
  dailyModelUsage: DailyModelUsageItem[]
  keyUsage: UsageDimensionItem[]
  projectUsage: UsageDimensionItem[]
  trendGranularity: TrendGranularity
}

export interface ResourceUsageSummary {
  totalTokens: number
  /** Includes both successful and failed recorded requests. */
  totalRequests: number
  successfulRequests: number
  failedRequests: number
  successRate: number
  cacheHitRate: number
  avgLatencyMs: number | null
  avgFirstTokenMs: number | null
  avgOutputTokensPerSecond: number | null
}

export interface ResourceUsageTrendItem {
  date: string
  tokens: number
  inputTokens: number
  outputTokens: number
  cacheReadTokens: number
  cacheCreationTokens: number
  requests: number
  failedRequests: number
  successRate: number
  cacheHitRate: number
  avgLatencyMs: number | null
  avgFirstTokenMs: number | null
  avgOutputTokensPerSecond: number | null
}

export interface ResourceUsageStatistics {
  summary: ResourceUsageSummary
  dailyTrend: ResourceUsageTrendItem[]
  trendGranularity: TrendGranularity
}

export type TrendGranularity = 'day' | 'week' | 'month'

// v3.7.0 CLI tool + statusline setup
export interface CliToolStatus {
  available: boolean
  bundledPath: string | null
  installed: boolean
  managed: boolean
  current: boolean
  target: string | null
}

export type StatuslineState =
  | { state: 'notConfigured' }
  | { state: 'enabled'; command: string; current: boolean }
  | { state: 'thirdParty'; command: string }

export interface StatuslineEnableResult {
  enabled: boolean
  blockedBy: string | null
  backupPath: string | null
}

export interface UsageOverview {
  todayTokens: number
  todayRequests: number
  todayFailedRequests: number
}

export interface GatewayMetricsWindow {
  window: 'hour' | 'day' | 'week'
  totalRequests: number
  successfulRequests: number
  upstreamErrors: number
  rejectedRequests: number
  activeProviders: number
  avgLatencyMs: number | null
  p95LatencyMs: number | null
  lastRequestAt: string | null
}

export interface RecentGatewayMetrics {
  windows: GatewayMetricsWindow[]
}

export interface ProviderGatewayMetrics {
  providerName: string
  totalRequests: number
  successfulRequests: number
  upstreamErrors: number
  avgLatencyMs: number | null
  lastRequestAt: string | null
}

// Migration types (Electron → Tauri)
export interface MigrationCheck {
  needed: boolean
  electronDbPath: string
}

export interface MigrationResult {
  success: boolean
  providers: number
  apiKeys: number
  projects: number
  requestLogs: number
  usageLogs: number
}
