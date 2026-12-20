/**
 * Api type definition — describes the shape of the API layer.
 * Previously derived from the Electron preload (typeof api).
 * Now standalone for Tauri-only usage.
 */
import type {
  Provider,
  CreateProviderInput,
  UpdateProviderInput,
  ApiKey,
  CreateApiKeyInput,
  UpdateApiKeyInput,
  ClientProfile,
  CreateClientProfileInput,
  UpdateClientProfileInput,
  Project,
  CreateProjectInput,
  UpdateProjectInput,
  GlobalSettings,
  ProxyLanInfo,
  PresetIcon,
  ProviderPreset,
  UsageData,
  UsageWindow,
  QuerySchemeInfo,
  QueryScope,
  QueryTestInput,
  QueryTestResult,
  ExportData,
  ExportOptions,
  ImportOptions,
  ImportResult,
  ProxySession,
  Gateway,
  GatewayConnectionConfig,
  DshSyncStatus,
  DshSyncApplyInput,
  DshSyncResult,
  ProviderModelCatalog,
  ProviderModelQueryConfig,
  ClientModel,
  ModelsDevQueryInput,
  ModelsDevQueryResult,
  ModelsDevEnrichInput,
  ModelsDevEnrichResult,
  IconDeleteResult,
  ProxyStatus,
  ConsoleEvent,
  ConsoleLogPage,
  ConsoleLogStatus,
  ConsoleLogClearResult,
  ConsoleLogAppendResult,
  RendererLogRecord,
  ManagedInstance,
  UpdateManagedInstanceAssignmentInput,
  UsageStats,
  UsageLog,
  StatsTimeRange,
  UsageStatistics,
  ResourceUsageStatistics,
  UsageOverview,
  DailyTrendItem,
  CliToolStatus,
  StatuslineState,
  StatuslineEnableResult,
  PaginatedRecentRequests,
  AntigravitySyncSummary,
  RecentGatewayMetrics,
  ProviderGatewayMetrics,
  MigrationCheck,
  MigrationResult,
  TerminalLaunchPreview,
  ClientKind,
  DesktopClientKind,
  DesktopConnectionState,
  DesktopOperationResult,
  RequestLogFilter,
} from '../../shared/types'

export interface Api {
  provider: {
    list: () => Promise<Provider[]>
    get: (id: string) => Promise<Provider | null>
    create: (input: CreateProviderInput) => Promise<Provider>
    update: (input: UpdateProviderInput) => Promise<Provider>
    delete: (id: string) => Promise<void>
    reorder: (providerIds: string[]) => Promise<Provider[]>
    /**
     * Read the models a key can see.
     *
     * `userAgent` is what the query calls itself; the client route and the
     * credential are unchanged by it.
     */
    modelList: (
      providerId: string,
      apiKeyId: string,
      userAgent?: string,
      clientKind?: ClientKind,
    ) => Promise<string[]>
    modelCatalog: (
      providerId: string,
      apiKeyId: string,
      clientKind: ClientKind,
    ) => Promise<import('../utils/modelMapping').ClientCatalog>
    modelCatalogPreview: (input: {
      providerId: string
      apiKeyId?: string
      keyValue: string
      clientKind: ClientKind
      userAgent?: string
      clientConfigs?: Partial<Record<ClientKind, import('@shared/types').ClientConfig>>
    }) => Promise<import('../utils/modelMapping').ClientCatalog>
    getModelCatalog: (providerId: string) => Promise<ProviderModelCatalog>
    saveModelCatalog: (
      providerId: string,
      models: ClientModel[],
      revision: number,
    ) => Promise<ProviderModelCatalog>
    saveModelCatalogQueryConfig: (
      providerId: string,
      queryConfig: ProviderModelQueryConfig | null,
    ) => Promise<ProviderModelQueryConfig | null>
    queryModels: (input: {
      providerId: string
      apiKeyId: string
      connectionConfig: GatewayConnectionConfig
    }) => Promise<import('../utils/modelMapping').ClientCatalog>
    queryModelsDev: (input: ModelsDevQueryInput) => Promise<ModelsDevQueryResult>
    enrichModels: (input: ModelsDevEnrichInput) => Promise<ModelsDevEnrichResult>
    saveModelsDevProvider: (
      providerId: string,
      modelsDevProviderId: string | null,
    ) => Promise<string | null>
    /// The preset catalogue the add-provider flow fills from.
    presets: () => Promise<ProviderPreset[]>
  }
  userAgent: {
    list: () => Promise<string[]>
    save: (value: string) => Promise<string[]>
    delete: (value: string) => Promise<string[]>
    getQueryPreference: (providerId: string, clientKind: ClientKind) => Promise<string | null>
    saveQueryPreference: (
      providerId: string,
      clientKind: ClientKind,
      value: string,
    ) => Promise<void>
  }
  apiKey: {
    list: (providerId: string) => Promise<ApiKey[]>
    retiredMappingReport: () => Promise<string[]>
    create: (input: CreateApiKeyInput) => Promise<ApiKey>
    update: (input: UpdateApiKeyInput) => Promise<ApiKey>
    delete: (id: string) => Promise<void>
    reorder: (providerId: string, keyIds: string[]) => Promise<ApiKey[]>
  }
  clientProfile: {
    list: (clientKind?: ClientKind) => Promise<ClientProfile[]>
    get: (id: string) => Promise<ClientProfile | null>
    create: (input: CreateClientProfileInput) => Promise<ClientProfile>
    update: (input: UpdateClientProfileInput) => Promise<ClientProfile>
    delete: (id: string) => Promise<boolean>
    reorder: (clientKind: ClientKind, ids: string[]) => Promise<void>
  }
  project: {
    list: () => Promise<Project[]>
    get: (id: string) => Promise<Project | null>
    getByPath: (path: string) => Promise<Project | null>
    create: (input: CreateProjectInput) => Promise<Project>
    update: (input: UpdateProjectInput) => Promise<Project>
    updateBinding: (
      projectId: string,
      input: import('../../shared/types').ProjectClientBindingInput,
    ) => Promise<Project>
    delete: (id: string) => Promise<void>
    open: (id: string) => Promise<void>
  }
  terminal: {
    launch: (
      projectId: string,
      options?: { providerId?: string; apiKeyId?: string; cliType?: ClientKind },
    ) => Promise<void>
    launchWithPath: (path: string) => Promise<void>
    getLaunchPreview: (params: {
      projectId?: string
      providerId?: string
      apiKeyId?: string
      clientProfileId?: string
      cliType: ClientKind | 'claude'
    }) => Promise<TerminalLaunchPreview>
    prepareGrokConfig: (apiKeyId: string) => Promise<void>
  }
  proxy: {
    restart: () => Promise<void>
    status: () => Promise<ProxyStatus>
    start: () => Promise<void>
    stop: () => Promise<void>
    setDetailMode: (enabled: boolean) => Promise<void>
    /// The daemon owns this flag; read it back after a reload instead of
    /// assuming the switch is off.
    getDetailMode: () => Promise<boolean>
    /// Current listen scope plus the LAN IPv4 entries for the proxy port.
    /// Read-only: it reports addresses, it does not open or close a listener.
    lanAddresses: () => Promise<ProxyLanInfo>
    onStatusChanged: (
      callback: (data: {
        isRunning: boolean
        port: number
        lastError?: string | null
        source?: string
      }) => void,
    ) => () => void
  }
  console: {
    /// Subscribe to the realtime console stream. Emits proxy request events,
    /// daemon/app Rust log records, and renderer `console.*` calls through a
    /// single channel. Returns an unlisten fn.
    onEvent: (callback: (event: ConsoleEvent) => void) => () => void
    /// Bounded on-disk history, oldest record first. Used to restore the
    /// console after a reload or restart. `retention` explains the window:
    /// the store keeps the current local day plus the two before it, and the
    /// size budget may evict older records earlier.
    readRecent: (sources: string[], limit?: number) => Promise<ConsoleLogPage>
    /// Request-specific projection; never truncate it through the global UI buffer.
    readRequest: (requestId: string, limit?: number) => Promise<ConsoleLogPage>
    /// Per-owner writer state: enqueue drops, write failures, trims and the
    /// size-budget eviction flag. The daemon entry reports `available: false`
    /// when it is offline instead of pretending zero.
    logStatus: () => Promise<ConsoleLogStatus>
    /// Delete console history on disk for both processes. Statistics rows live
    /// in the database and are not affected. One owner failing is visible in
    /// the result instead of being reported as a full success.
    clearHistory: () => Promise<ConsoleLogClearResult>
    /// Enqueue renderer `console.*` records for persistence. The result counts
    /// accepted/rejected enqueues — it does not prove they reached disk.
    appendRendererLogs: (records: RendererLogRecord[]) => Promise<ConsoleLogAppendResult>
  }
  balance: {
    refresh: (providerId: string) => Promise<{
      balance: number | null
      total: number | null
      used: number | null
      unlimited: boolean
      /// Currency the endpoint quoted, when it said.
      currency: string | null
      /// Metering periods, for a service that reports those instead.
      windows: UsageWindow[]
      isValid: boolean
      invalidMessage: string | null
      error: string | null
    }>
    /// Evaluate a query script without sending anything, so a typo is caught
    /// by the editor rather than by the next refresh. A single-request
    /// script reports one request; a named-request script reports one entry
    /// per name, with its `optional` flag.
    checkScript: (
      script: string,
      baseUrl: string,
    ) => Promise<
      | { url: string; method: string; headers: Record<string, string> }
      | {
          requests: Record<
            string,
            {
              url: string
              method: string
              headers: Record<string, string>
              optional: boolean
            }
          >
        }
    >
    /// The named query schemes one or both scopes can pick from.
    schemes: (scope?: QueryScope) => Promise<QuerySchemeInfo[]>
    /// Run an unsaved draft's query exactly the way a refresh would: nothing
    /// is persisted, no cache is written, no credential is echoed back.
    testDraft: (input: QueryTestInput) => Promise<QueryTestResult>
  }
  keyUsage: {
    refresh: (keyId: string) => Promise<{
      usage: UsageData | null
      error: string | null
      isValid: boolean
      invalidMessage: string | null
    }>
  }
  importExport: {
    export: () => Promise<ExportData>
    import: (data: ExportData, options?: ImportOptions) => Promise<ImportResult>
    validate: (data: unknown) => Promise<boolean>
    exportToFile: (path: string, options?: ExportOptions) => Promise<void>
    importFromFile: (path: string, options?: ImportOptions) => Promise<ImportResult>
    checkElectronMigration: () => Promise<MigrationCheck>
    migrateFromElectron: () => Promise<MigrationResult>
  }
  session: {
    create: (providerId: string, apiKeyId: string, cliType?: ClientKind) => Promise<ProxySession>
    get: (sessionToken: string) => Promise<ProxySession | null>
    updateKey: (sessionToken: string, apiKeyId: string) => Promise<boolean>
    updateByProject: (projectId: string, providerId: string, apiKeyId: string) => Promise<void>
    delete: (sessionToken: string) => Promise<boolean>
    list: () => Promise<ProxySession[]>
  }
  gateway: {
    list: () => Promise<Gateway[]>
    /// `connectionConfig` is omitted to keep the stored override (or to apply
    /// the creation default when creating); an object replaces it wholesale.
    create: (
      name: string,
      providerId: string,
      apiKeyId: string,
      connectionConfig?: GatewayConnectionConfig,
    ) => Promise<Gateway>
    update: (
      sessionToken: string,
      changes: {
        name?: string
        providerId?: string
        apiKeyId?: string
        isActive?: boolean
        /// Omitted keeps the stored override; an object replaces it wholesale.
        connectionConfig?: GatewayConnectionConfig
      },
    ) => Promise<Gateway>
    delete: (sessionToken: string) => Promise<boolean>
  }
  settings: {
    get: () => Promise<GlobalSettings>
    update: (updates: Partial<GlobalSettings>) => Promise<GlobalSettings>
  }
  desktopConnection: {
    state: (clientKind: DesktopClientKind) => Promise<DesktopConnectionState>
    apply: (
      clientKind: DesktopClientKind,
      providerId: string,
      apiKeyId: string,
      clientProfileId?: string,
    ) => Promise<DesktopOperationResult>
    restore: (clientKind: DesktopClientKind) => Promise<DesktopOperationResult>
    refreshCodexApp: () => Promise<import('@shared/types').CodexAppRefreshResult>
    setCodexMode: (
      mode: import('@shared/types').CodexAccessMode,
    ) => Promise<DesktopOperationResult | null>
  }
  configTakeover: {
    readCodex: () => Promise<string>
    readClaudeDesktop: () => Promise<string>
  }
  icon: {
    read: (filename: string) => Promise<string>
    upload: (buffer: ArrayBuffer, filename: string) => Promise<string>
    list: () => Promise<{ preset: PresetIcon[]; uploaded: string[] }>
    delete: (filename: string) => Promise<IconDeleteResult>
  }
  usageLog: {
    getStats: (timeRange: StatsTimeRange) => Promise<UsageStats>
    getRecent: (limit?: number) => Promise<UsageLog[]>
    getTodayQuickStats: () => Promise<{
      launches: number
      uniqueProjects: number
      uniqueKeys: number
    }>
  }
  requestLog: {
    getDailyTrend: (days?: number) => Promise<DailyTrendItem[]>
    getStatistics: (
      timeRange: StatsTimeRange,
      filter?: RequestLogFilter,
    ) => Promise<UsageStatistics>
    getResourceStatistics: (
      timeRange: StatsTimeRange,
      providerId?: string,
      apiKeyId?: string,
    ) => Promise<ResourceUsageStatistics>
    getRecentPaginated: (
      timeRange: StatsTimeRange,
      page?: number,
      pageSize?: number,
      filter?: RequestLogFilter,
    ) => Promise<PaginatedRecentRequests>
    getOverview: () => Promise<UsageOverview>
    getKeyTokenStats: () => Promise<{ keyId: string; todayTokens: number; totalTokens: number }[]>
    getGatewayMetrics: () => Promise<RecentGatewayMetrics>
    getProviderGatewayMetrics: () => Promise<ProviderGatewayMetrics[]>
    getMonthlyTrend: (year: number, month: number) => Promise<DailyTrendItem[]>
    /**
     * Ask the backend for an asynchronous Antigravity reconciliation pass
     * (startup/page-open/manual-refresh catch-up). It enqueues work and returns
     * file bookkeeping counts, not usage; views reload when the
     * `usage:antigravityUpdated` event follows.
     */
    syncAntigravity: () => Promise<AntigravitySyncSummary>
    /** Emits after a reconciliation committed changes; returns the unlisten fn. */
    onAntigravityUpdated: (callback: (summary: AntigravitySyncSummary) => void) => () => void
  }
  cliTool: {
    status: () => Promise<CliToolStatus>
    install: () => Promise<CliToolStatus>
    uninstall: () => Promise<CliToolStatus>
    statuslineStatus: () => Promise<StatuslineState>
    statuslineEnable: (force?: boolean) => Promise<StatuslineEnableResult>
    statuslineRestore: () => Promise<boolean>
  }
  app: {
    getVersion: () => Promise<string>
    checkUpdate: () => Promise<{
      available: boolean
      version?: string
      body?: string
      date?: string
    }>
    downloadAndInstall: (
      onProgress?: (progress: { downloaded: number; total: number }) => void,
    ) => Promise<void>
    relaunch: () => Promise<void>
  }
  system: {
    getPlatform: () => Promise<string>
    selectFolder: () => Promise<string | null>
    openExternal: (url: string) => Promise<void>
  }
  systemExt: {
    autoLaunchIsEnabled: () => Promise<boolean>
    autoLaunchSetEnabled: (enabled: boolean) => Promise<boolean>
    showWindowGetShortcut: () => Promise<string>
    showWindowSetShortcut: (combo: string) => Promise<string>
  }
  sessions: {
    scanSessions: () => Promise<ClaudeSession[]>
    deleteSessions: (sessionIds: string[]) => Promise<number>
    cleanOldSessions: (days: number) => Promise<number>
    keepRecentSessions: (keepCount: number) => Promise<number>
  }
  managedInstances: {
    list: (cliType?: 'claude_code' | 'grok') => Promise<ManagedInstance[]>
    get: (id: string) => Promise<ManagedInstance | null>
    updateAssignment: (input: UpdateManagedInstanceAssignmentInput) => Promise<ManagedInstance>
    cleanup: (cliType: 'claude_code' | 'grok') => Promise<number>
  }
  codexApp: {
    launch: (projectId: string) => Promise<string>
    stop: () => Promise<void>
    getActiveProject: () => Promise<string | null>
  }
  dshSync: {
    status: () => Promise<DshSyncStatus>
    apply: (input: DshSyncApplyInput) => Promise<DshSyncResult>
    remove: (profileNames?: string[]) => Promise<DshSyncResult>
  }
}

export interface ClaudeSession {
  sessionId: string
  projectPath: string
  jsonlSize: number
  dirSize: number
  totalSize: number
  lastModified: number
  messageCount: number
  firstMessage?: string
}
