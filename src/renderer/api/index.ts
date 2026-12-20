/**
 * Tauri API layer — wraps Tauri invoke() calls into the Api interface shape.
 */
import type { Api } from './types'
import { isFixtureMode } from '../dev/mode'

let _api: Api | null = null
let _fixtureApi: Api | null = null

/** Dev bootstrap only: never merge fixture namespaces into the real API. */
export function installDevFixtureApi(api: Api): void {
  if (!isFixtureMode) throw new Error('Fixture API requires DEV and VITE_CC_USE_FIXTURE=1')
  if (_api) throw new Error('Fixture API must be installed before the real API is used')
  _fixtureApi = api
}

async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const { invoke: tauriInvoke } = await import('@tauri-apps/api/core')
  return tauriInvoke<T>(cmd, args)
}

type UnlistenFn = () => void

async function listen<T>(event: string, handler: (payload: T) => void): Promise<UnlistenFn> {
  const { listen: tauriListen } = await import('@tauri-apps/api/event')
  const unlisten = await tauriListen<T>(event, (e) => handler(e.payload))
  return unlisten
}

function buildApi(): Api {
  return {
    provider: {
      list: () => invoke('provider_list'),
      get: (id) => invoke('provider_get', { id }),
      create: (input) => invoke('provider_create', { input }),
      update: (input) => invoke('provider_update', { input }),
      delete: (id) => invoke('provider_delete', { id }),
      reorder: (providerIds) => invoke('provider_reorder', { providerIds }),
      modelList: (providerId, apiKeyId, userAgent, clientKind) =>
        invoke('provider_model_list', {
          providerId,
          apiKeyId,
          userAgent,
          ...(clientKind ? { clientKind } : {}),
        }),
      modelCatalog: (providerId, apiKeyId, clientKind) =>
        invoke('provider_model_catalog', { providerId, apiKeyId, clientKind }),
      modelCatalogPreview: (input) => invoke('provider_model_catalog_preview', { input }),
      getModelCatalog: (providerId) => invoke('provider_model_catalog_get', { providerId }),
      saveModelCatalog: (providerId, models, revision) =>
        invoke('provider_model_catalog_save', { providerId, models, revision }),
      saveModelCatalogQueryConfig: (providerId, queryConfig) =>
        invoke('provider_model_catalog_query_config_save', { providerId, queryConfig }),
      queryModels: (input) => invoke('provider_model_catalog_query', { input }),
      queryModelsDev: (input) => invoke('models_dev_query', { input }),
      enrichModels: (input) => invoke('models_dev_enrich', { input }),
      saveModelsDevProvider: (providerId, modelsDevProviderId) =>
        invoke('models_dev_provider_preference_save', { providerId, modelsDevProviderId }),
      presets: () => invoke('provider_preset_list'),
    },
    userAgent: {
      list: () => invoke('user_agent_custom_list'),
      save: (value) => invoke('user_agent_custom_save', { value }),
      delete: (value) => invoke('user_agent_custom_delete', { value }),
      getQueryPreference: (providerId, clientKind) =>
        invoke('user_agent_query_preference_get', { providerId, clientKind }),
      saveQueryPreference: (providerId, clientKind, value) =>
        invoke('user_agent_query_preference_save', { providerId, clientKind, value }),
    },
    apiKey: {
      list: (providerId) => invoke('api_key_list', { providerId }),
      retiredMappingReport: () => invoke('api_key_retired_mapping_report'),
      create: (input) => invoke('api_key_create', { input }),
      update: (input) => invoke('api_key_update', { input }),
      delete: (id) => invoke('api_key_delete', { id }),
      reorder: (providerId, keyIds) => invoke('api_key_reorder', { providerId, keyIds }),
    },
    clientProfile: {
      list: (clientKind) => invoke('client_profile_list', clientKind ? { clientKind } : {}),
      get: (id) => invoke('client_profile_get', { id }),
      create: (input) => invoke('client_profile_create', { input }),
      update: (input) => invoke('client_profile_update', { input }),
      delete: (id) => invoke('client_profile_delete', { id }),
      reorder: (clientKind, ids) => invoke('client_profile_reorder', { clientKind, ids }),
    },
    project: {
      list: () => invoke('project_list'),
      get: (id) => invoke('project_get', { id }),
      getByPath: (path) => invoke('project_get_by_path', { path }),
      create: (input) => invoke('project_create', { input }),
      update: (input) => invoke('project_update', { input }),
      updateBinding: (projectId, input) => invoke('project_binding_upsert', { projectId, input }),
      delete: (id) => invoke('project_delete', { id }),
      open: (id) => invoke('project_open', { id }),
    },
    terminal: {
      launch: (projectId, options) => invoke('terminal_launch', { projectId, options }),
      launchWithPath: (path) => invoke('terminal_launch_with_path', { path }),
      getLaunchPreview: (params) => invoke('terminal_get_launch_preview', params),
      prepareGrokConfig: (apiKeyId) => invoke('terminal_prepare_grok_config', { apiKeyId }),
    },
    proxy: {
      restart: () => invoke('proxy_restart'),
      status: () => invoke('proxy_status'),
      start: () => invoke('proxy_start'),
      stop: () => invoke('proxy_stop'),
      setDetailMode: (enabled: boolean) => invoke('console_detail_mode_set', { enabled }),
      getDetailMode: () => invoke('console_detail_mode_get'),
      lanAddresses: () => invoke('proxy_lan_addresses'),
      onStatusChanged: (callback) => {
        let unlisten: UnlistenFn | null = null
        listen<{ isRunning: boolean; port: number; lastError?: string | null; source?: string }>(
          'proxy:statusChanged',
          callback,
        ).then((fn) => {
          unlisten = fn
        })
        return () => {
          unlisten?.()
        }
      },
    },
    console: {
      onEvent: (callback) => {
        let unlisten: UnlistenFn | null = null
        listen<import('../../shared/types').ConsoleEvent>('proxy:consoleEvent', callback).then(
          (fn) => {
            unlisten = fn
          },
        )
        return () => {
          unlisten?.()
        }
      },
      readRecent: (sources, limit) => invoke('console_log_read_recent', { sources, limit }),
      readRequest: (requestId, limit) => invoke('console_log_read_request', { requestId, limit }),
      logStatus: () => invoke('console_log_status'),
      clearHistory: () => invoke('console_log_clear'),
      appendRendererLogs: (records) => invoke('console_log_append_renderer', { records }),
    },
    balance: {
      refresh: (providerId) => invoke('balance_refresh', { providerId }),
      // Checks a query script without sending anything.
      checkScript: (script, baseUrl) => invoke('provider_script_check', { script, baseUrl }),
      // The named schemes one or both scopes can pick from.
      schemes: (scope) => invoke('query_schemes', { ...(scope ? { scope } : {}) }),
      // Runs an unsaved draft once; nothing is persisted or cached.
      testDraft: (input) => invoke('query_test', { input }),
    },
    keyUsage: {
      refresh: (keyId) => invoke('key_usage_refresh', { keyId }),
    },
    importExport: {
      export: () => invoke('export_providers'),
      import: (data, options) => invoke('import_providers', { data, options }),
      validate: (data) => invoke('validate_import_data', { data }),
      exportToFile: (path, options) => invoke('export_to_file', { path, options }),
      importFromFile: (path, options) => invoke('import_from_file', { path, options }),
      checkElectronMigration: () => invoke('check_electron_migration'),
      migrateFromElectron: () => invoke('migrate_from_electron'),
    },
    session: {
      create: (providerId, apiKeyId, cliType) =>
        invoke('session_create', { providerId, apiKeyId, cliType }),
      get: (sessionToken) => invoke('session_get', { sessionToken }),
      updateKey: (sessionToken, apiKeyId) =>
        invoke('session_update_key', { sessionToken, apiKeyId }),
      updateByProject: (projectId, providerId, apiKeyId) =>
        invoke('session_update_by_project', { projectId, providerId, apiKeyId }),
      delete: (sessionToken) => invoke('session_delete', { sessionToken }),
      list: () => invoke('session_list'),
    },
    gateway: {
      list: () => invoke('gateway_list'),
      create: (name, providerId, apiKeyId, connectionConfig) =>
        invoke('gateway_create', {
          name,
          providerId,
          apiKeyId,
          // Omitted stays omitted: the backend keeps the stored override (or
          // applies its creation default) instead of silently clearing it.
          ...(connectionConfig !== undefined ? { connectionConfig } : {}),
        }),
      update: (sessionToken, changes) =>
        invoke('gateway_update', {
          sessionToken,
          ...(changes.name !== undefined ? { name: changes.name } : {}),
          ...(changes.providerId !== undefined ? { providerId: changes.providerId } : {}),
          ...(changes.apiKeyId !== undefined ? { apiKeyId: changes.apiKeyId } : {}),
          ...(changes.isActive !== undefined ? { isActive: changes.isActive } : {}),
          ...(changes.connectionConfig !== undefined
            ? { connectionConfig: changes.connectionConfig }
            : {}),
        }),
      delete: (sessionToken) => invoke('gateway_delete', { sessionToken }),
    },
    settings: {
      get: () => invoke('settings_get'),
      update: (updates) => invoke('settings_update', { updates }),
    },
    desktopConnection: {
      state: (clientKind) => invoke('desktop_connection_state', { clientKind }),
      apply: (clientKind, providerId, apiKeyId, clientProfileId) =>
        invoke('desktop_connection_apply', {
          clientKind,
          providerId,
          apiKeyId,
          ...(clientProfileId ? { clientProfileId } : {}),
        }),
      restore: (clientKind) => invoke('desktop_connection_restore', { clientKind }),
      refreshCodexApp: () => invoke('codex_app_refresh'),
      setCodexMode: (mode) => invoke('codex_set_access_mode', { mode }),
    },
    configTakeover: {
      readCodex: () => invoke('codex_config_read'),
      readClaudeDesktop: () => invoke('claude_desktop_config_read'),
    },
    icon: {
      read: (filename) => invoke('icon_read', { filename }),
      upload: (buffer, filename) => {
        const arr = Array.from(new Uint8Array(buffer))
        return invoke('icon_upload', { buffer: arr, filename })
      },
      list: () => invoke('icon_list'),
      delete: (filename) => invoke('icon_delete', { filename }),
    },
    usageLog: {
      getStats: (timeRange) => invoke('usage_log_get_stats', { timeRange }),
      getRecent: (limit) => invoke('usage_log_get_recent', { limit }),
      getTodayQuickStats: () => invoke('usage_log_today_quick_stats'),
    },
    requestLog: {
      getDailyTrend: (days) => invoke('request_log_get_daily_trend', { days }),
      getStatistics: (timeRange, filter) =>
        invoke('request_log_get_statistics', { timeRange, ...(filter ? { filter } : {}) }),
      getResourceStatistics: (timeRange, providerId, apiKeyId) =>
        invoke('request_log_get_resource_statistics', { timeRange, providerId, apiKeyId }),
      getRecentPaginated: (timeRange, page, pageSize, filter) =>
        invoke('request_log_get_recent_paginated', {
          timeRange,
          page,
          pageSize,
          ...(filter ? { filter } : {}),
        }),
      getOverview: () => invoke('request_log_get_overview'),
      getKeyTokenStats: () => invoke('request_log_get_key_token_stats'),
      getGatewayMetrics: () => invoke('gateway_metrics_get_recent'),
      getProviderGatewayMetrics: () => invoke('gateway_metrics_get_by_provider'),
      getMonthlyTrend: (year: number, month: number) =>
        invoke('request_log_get_monthly_trend', { year, month }),
      // Catch-up reconciliation; the backend answers before the scan finishes.
      syncAntigravity: () => invoke('antigravity_usage_sync'),
      onAntigravityUpdated: (callback) => {
        let unlisten: UnlistenFn | null = null
        let disposed = false
        listen<import('../../shared/types').AntigravitySyncSummary>(
          'usage:antigravityUpdated',
          callback,
        ).then((fn) => {
          // Registration resolves asynchronously: a synchronous dispose must not leak.
          if (disposed) fn()
          else unlisten = fn
        })
        return () => {
          disposed = true
          unlisten?.()
        }
      },
    },
    cliTool: {
      status: () => invoke('cli_tool_status'),
      install: () => invoke('cli_tool_install'),
      uninstall: () => invoke('cli_tool_uninstall'),
      statuslineStatus: () => invoke('statusline_status'),
      statuslineEnable: (force) => invoke('statusline_enable', { force: !!force }),
      statuslineRestore: () => invoke('statusline_restore'),
    },
    app: {
      getVersion: () => invoke('app_get_version'),
      checkUpdate: async () => {
        const { check } = await import('@tauri-apps/plugin-updater')
        const update = await check()
        if (!update) return { available: false }
        return {
          available: true,
          version: update.version,
          body: update.body,
          date: update.date,
        }
      },
      downloadAndInstall: async (onProgress) => {
        const { check } = await import('@tauri-apps/plugin-updater')
        const update = await check()
        if (!update) throw new Error('No update available')
        let downloaded = 0
        let total = 0
        await update.downloadAndInstall((e) => {
          if (e.event === 'Started') {
            total = e.data.contentLength ?? 0
            if (onProgress) onProgress({ downloaded: 0, total })
          } else if (e.event === 'Progress') {
            downloaded += e.data.chunkLength
            if (onProgress) onProgress({ downloaded, total })
          }
        })
      },
      relaunch: async () => {
        const { relaunch } = await import('@tauri-apps/plugin-process')
        await relaunch()
      },
    },
    system: {
      getPlatform: () => invoke('system_get_platform'),
      selectFolder: async () => {
        const { open } = await import('@tauri-apps/plugin-dialog')
        const result = await open({ directory: true })
        return result as string | null
      },
      openExternal: async (url) => {
        const { openUrl } = await import('@tauri-apps/plugin-opener')
        await openUrl(url)
      },
    },
    sessions: {
      scanSessions: () => invoke('scan_sessions'),
      deleteSessions: (sessionIds) => invoke('delete_sessions', { sessionIds }),
      cleanOldSessions: (days) => invoke('clean_old_sessions', { days }),
      keepRecentSessions: (keepCount) => invoke('keep_recent_sessions', { keepCount }),
    },
    managedInstances: {
      list: (cliType) => invoke('managed_instance_list', { cliType }),
      get: (id) => invoke('managed_instance_get', { id }),
      updateAssignment: (input) => invoke('managed_instance_update_assignment', { input }),
      cleanup: (cliType) => invoke('managed_instance_cleanup', { cliType }),
    },
    systemExt: {
      autoLaunchIsEnabled: () => invoke('auto_launch_is_enabled'),
      autoLaunchSetEnabled: (enabled) => invoke('auto_launch_set_enabled', { enabled }),
      showWindowGetShortcut: () => invoke('show_window_get_shortcut'),
      showWindowSetShortcut: (combo) => invoke('show_window_set_shortcut', { combo }),
    },
    codexApp: {
      launch: (projectId: string) => invoke('codex_app_launch', { projectId }),
      stop: () => invoke('codex_app_stop'),
      getActiveProject: () => invoke<string | null>('codex_app_get_active_project'),
    },
    dshSync: {
      status: () => invoke('dsh_sync_status'),
      apply: (input) => invoke('dsh_sync_apply', { input }),
      remove: (profileNames) =>
        invoke('dsh_sync_remove', profileNames ? { profileNames } : {}),
    },
  }
}

/**
 * Get the API object. Cached after first call.
 */
export function getApi(): Api {
  if (isFixtureMode) {
    if (!_fixtureApi) throw new Error('[fixture isolation] API requested before fixture bootstrap')
    return _fixtureApi
  }
  if (!_api) {
    _api = buildApi()
  }
  return _api
}
