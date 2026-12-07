import { beforeEach, describe, expect, it, vi } from 'vitest'

const invokeMock = vi.fn()
const listenMock = vi.fn()

vi.mock('@tauri-apps/api/core', () => ({
  invoke: invokeMock,
}))

vi.mock('@tauri-apps/api/event', () => ({
  listen: listenMock,
}))

async function loadApiModule() {
  vi.resetModules()
  return import('../index')
}

describe('renderer api contract', () => {
  beforeEach(() => {
    vi.clearAllMocks()
  })

  it('maps scoped observation and typed desktop commands without leaking routing credentials', async () => {
    invokeMock.mockResolvedValue(undefined)
    const { getApi } = await loadApiModule()
    const api = getApi()
    const range = 'custom:2026-11-01:2026-11-15' as const
    const filter = {
      instanceId: 'instance-public-id',
      outcome: 'failed' as const,
      population: 'all' as const,
    }
    await api.requestLog.getStatistics(range, filter)
    await api.requestLog.getRecentPaginated(range, 3, 20, filter)
    await api.console.readRequest('request-public-id', 5000)
    await api.desktopConnection.state('codex')
    await api.desktopConnection.apply('claude_desktop', 'provider-1', 'key-1')
    await api.desktopConnection.restore('codex')
    expect(invokeMock).toHaveBeenNthCalledWith(1, 'request_log_get_statistics', {
      timeRange: range,
      filter,
    })
    expect(invokeMock).toHaveBeenNthCalledWith(2, 'request_log_get_recent_paginated', {
      timeRange: range,
      page: 3,
      pageSize: 20,
      filter,
    })
    expect(invokeMock).toHaveBeenNthCalledWith(3, 'console_log_read_request', {
      requestId: 'request-public-id',
      limit: 5000,
    })
    expect(invokeMock).toHaveBeenNthCalledWith(4, 'desktop_connection_state', {
      clientKind: 'codex',
    })
    expect(invokeMock).toHaveBeenNthCalledWith(5, 'desktop_connection_apply', {
      clientKind: 'claude_desktop',
      providerId: 'provider-1',
      apiKeyId: 'key-1',
    })
    expect(invokeMock).toHaveBeenNthCalledWith(6, 'desktop_connection_restore', {
      clientKind: 'codex',
    })
  })

  it('caches the api instance', async () => {
    const { getApi } = await loadApiModule()

    const first = getApi()
    const second = getApi()

    expect(first).toBe(second)
  })

  it('maps representative invoke commands and arguments correctly', async () => {
    invokeMock.mockResolvedValue(undefined)
    const { getApi } = await loadApiModule()
    const api = getApi()

    await api.provider.get('provider-1')
    await api.provider.create({ name: 'Provider', baseUrl: 'https://example.com' } as never)
    await api.provider.modelList('provider-1', 'key-1')
    await api.terminal.getLaunchPreview({ cliType: 'claude', projectId: 'project-1' })
    await api.proxy.restart()
    await api.settings.get()

    expect(invokeMock).toHaveBeenNthCalledWith(1, 'provider_get', { id: 'provider-1' })
    expect(invokeMock).toHaveBeenNthCalledWith(2, 'provider_create', {
      input: { name: 'Provider', baseUrl: 'https://example.com' },
    })
    expect(invokeMock).toHaveBeenNthCalledWith(3, 'provider_model_list', {
      providerId: 'provider-1',
      apiKeyId: 'key-1',
    })
    expect(invokeMock).toHaveBeenNthCalledWith(4, 'terminal_get_launch_preview', {
      cliType: 'claude',
      projectId: 'project-1',
    })
    expect(invokeMock).toHaveBeenNthCalledWith(5, 'proxy_restart', undefined)
    expect(invokeMock).toHaveBeenNthCalledWith(6, 'settings_get', undefined)
  })

  it('maps the query scheme catalogue and draft-test commands', async () => {
    invokeMock.mockResolvedValue(undefined)
    const { getApi } = await loadApiModule()
    const api = getApi()

    await api.balance.schemes()
    await api.balance.schemes('account')
    await api.balance.schemes('key')
    await api.balance.testDraft({
      scope: 'key',
      baseUrl: 'https://service.example.com',
      script: '({request:{},extractor:()=>({})})',
      apiKey: 'sk-draft',
    })
    await api.balance.testDraft({
      scope: 'account',
      baseUrl: 'https://service.example.com',
      script: '({request:{},extractor:()=>({})})',
      providerId: 'provider-1',
    })

    // An omitted scope asks for both; a given one narrows.
    expect(invokeMock).toHaveBeenNthCalledWith(1, 'query_schemes', {})
    expect(invokeMock).toHaveBeenNthCalledWith(2, 'query_schemes', { scope: 'account' })
    expect(invokeMock).toHaveBeenNthCalledWith(3, 'query_schemes', { scope: 'key' })
    expect(invokeMock).toHaveBeenNthCalledWith(4, 'query_test', {
      input: {
        scope: 'key',
        baseUrl: 'https://service.example.com',
        script: '({request:{},extractor:()=>({})})',
        apiKey: 'sk-draft',
      },
    })
    expect(invokeMock).toHaveBeenNthCalledWith(5, 'query_test', {
      input: {
        scope: 'account',
        baseUrl: 'https://service.example.com',
        script: '({request:{},extractor:()=>({})})',
        providerId: 'provider-1',
      },
    })
  })

  it('converts ArrayBuffer payloads for icon upload', async () => {
    invokeMock.mockResolvedValue('uploaded-icon.png')
    const { getApi } = await loadApiModule()
    const api = getApi()
    const buffer = Uint8Array.from([1, 2, 255]).buffer

    await api.icon.upload(buffer, 'icon.png')

    expect(invokeMock).toHaveBeenCalledWith('icon_upload', {
      buffer: [1, 2, 255],
      filename: 'icon.png',
    })
  })

  it('reads uploaded image data through IPC with the filename intact', async () => {
    invokeMock.mockResolvedValue('data:image/png;base64,aWNvbg==')
    const { getApi } = await loadApiModule()
    expect(await getApi().icon.read('my logo.png')).toBe('data:image/png;base64,aWNvbg==')
    expect(invokeMock).toHaveBeenCalledWith('icon_read', { filename: 'my logo.png' })
  })

  it('passes the CLI type when creating a manual proxy session', async () => {
    invokeMock.mockResolvedValue(undefined)
    const { getApi } = await loadApiModule()

    await getApi().session.create('provider-1', 'key-1', 'grok')

    expect(invokeMock).toHaveBeenCalledWith('session_create', {
      providerId: 'provider-1',
      apiKeyId: 'key-1',
      cliType: 'grok',
    })
  })

  it('maps gateway commands and omits unchanged update fields', async () => {
    invokeMock.mockResolvedValue(undefined)
    const { getApi } = await loadApiModule()
    const api = getApi()

    await api.gateway.list()
    await api.gateway.create('Work', 'provider-1', 'key-1')
    await api.gateway.update('session-gw', { isActive: false })
    await api.gateway.delete('session-gw')

    expect(invokeMock).toHaveBeenNthCalledWith(1, 'gateway_list', undefined)
    expect(invokeMock).toHaveBeenNthCalledWith(2, 'gateway_create', {
      name: 'Work',
      providerId: 'provider-1',
      apiKeyId: 'key-1',
    })
    expect(invokeMock).toHaveBeenNthCalledWith(3, 'gateway_update', {
      sessionToken: 'session-gw',
      isActive: false,
    })
    expect(invokeMock).toHaveBeenNthCalledWith(4, 'gateway_delete', {
      sessionToken: 'session-gw',
    })
  })

  it('maps the R6/R7/R8 commands without inventing fields', async () => {
    invokeMock.mockResolvedValue(undefined)
    const { getApi } = await loadApiModule()
    const api = getApi()

    const connectionConfig = {
      authScheme: 'bearer' as const,
      baseUrl: 'https://relay.example.com',
      userAgent: null,
    }
    await api.gateway.create('Work', 'provider-1', 'key-1', connectionConfig)
    await api.gateway.update('session-gw', {
      connectionConfig: { authScheme: 'none', baseUrl: null },
    })
    await api.console.readRecent(['daemon', 'app'], 500)
    await api.console.logStatus()
    await api.console.clearHistory()
    const records = [
      {
        id: 'renderer-epoch-1',
        timestamp: '2026-10-29 00:00:00',
        level: 'info' as const,
        target: null,
        message: 'hello',
      },
    ]
    await api.console.appendRendererLogs(records)
    await api.proxy.lanAddresses()

    expect(invokeMock).toHaveBeenNthCalledWith(1, 'gateway_create', {
      name: 'Work',
      providerId: 'provider-1',
      apiKeyId: 'key-1',
      connectionConfig,
    })
    expect(invokeMock).toHaveBeenNthCalledWith(2, 'gateway_update', {
      sessionToken: 'session-gw',
      connectionConfig: { authScheme: 'none', baseUrl: null },
    })
    expect(invokeMock).toHaveBeenNthCalledWith(3, 'console_log_read_recent', {
      sources: ['daemon', 'app'],
      limit: 500,
    })
    expect(invokeMock).toHaveBeenNthCalledWith(4, 'console_log_status', undefined)
    expect(invokeMock).toHaveBeenNthCalledWith(5, 'console_log_clear', undefined)
    expect(invokeMock).toHaveBeenNthCalledWith(6, 'console_log_append_renderer', { records })
    expect(invokeMock).toHaveBeenNthCalledWith(7, 'proxy_lan_addresses', undefined)
  })

  it('maps managed instance commands and arguments correctly', async () => {
    invokeMock.mockResolvedValue(undefined)
    const { getApi } = await loadApiModule()
    const api = getApi() as any

    await api.managedInstances.list('grok')
    await api.managedInstances.get('instance-1')
    await api.managedInstances.updateAssignment({
      id: 'instance-1',
      providerId: 'provider-1',
      apiKeyId: 'key-1',
      assignmentSource: 'manual_ui',
    })
    await api.managedInstances.cleanup('grok')

    expect(invokeMock).toHaveBeenNthCalledWith(1, 'managed_instance_list', { cliType: 'grok' })
    expect(invokeMock).toHaveBeenNthCalledWith(2, 'managed_instance_get', { id: 'instance-1' })
    expect(invokeMock).toHaveBeenNthCalledWith(3, 'managed_instance_update_assignment', {
      input: {
        id: 'instance-1',
        providerId: 'provider-1',
        apiKeyId: 'key-1',
        assignmentSource: 'manual_ui',
      },
    })
    expect(invokeMock).toHaveBeenNthCalledWith(4, 'managed_instance_cleanup', {
      cliType: 'grok',
    })
  })

  it('keeps provider catalog persistence separate from explicit connection queries', async () => {
    invokeMock.mockResolvedValue(undefined)
    const { getApi } = await loadApiModule()
    const api = getApi()
    const models = [{ id: 'model-a', displayName: 'Model A' }]
    const input = {
      providerId: 'provider-1',
      apiKeyId: 'key-1',
      connectionConfig: { authScheme: 'bearer' as const, baseUrl: null, userAgent: 'Query/1' },
    }
    await api.provider.getModelCatalog('provider-1')
    await api.provider.saveModelCatalog('provider-1', models, 3)
    await api.provider.saveModelCatalogQueryConfig('provider-1', {
      apiKeyId: 'key-1',
      baseUrl: null,
      authScheme: 'x-goog-api-key',
      userAgent: 'Query/1',
    })
    await api.provider.queryModels(input)
    expect(invokeMock).toHaveBeenNthCalledWith(1, 'provider_model_catalog_get', {
      providerId: 'provider-1',
    })
    expect(invokeMock).toHaveBeenNthCalledWith(2, 'provider_model_catalog_save', {
      providerId: 'provider-1',
      models,
      revision: 3,
    })
    expect(invokeMock).toHaveBeenNthCalledWith(3, 'provider_model_catalog_query_config_save', {
      providerId: 'provider-1',
      queryConfig: {
        apiKeyId: 'key-1',
        baseUrl: null,
        authScheme: 'x-goog-api-key',
        userAgent: 'Query/1',
      },
    })
    expect(invokeMock).toHaveBeenNthCalledWith(4, 'provider_model_catalog_query', { input })

    const devQueryInput = { providerId: 'provider-1', supportsImage: true }
    const enrichInput = { providerId: 'provider-1', models }
    await api.provider.queryModelsDev(devQueryInput)
    await api.provider.enrichModels(enrichInput)
    await api.provider.saveModelsDevProvider('provider-1', 'deepseek')
    expect(invokeMock).toHaveBeenNthCalledWith(5, 'models_dev_query', { input: devQueryInput })
    expect(invokeMock).toHaveBeenNthCalledWith(6, 'models_dev_enrich', { input: enrichInput })
    expect(invokeMock).toHaveBeenNthCalledWith(7, 'models_dev_provider_preference_save', {
      providerId: 'provider-1',
      modelsDevProviderId: 'deepseek',
    })
  })

  it('forwards gateway create and update commands without per-gateway model policy', async () => {
    invokeMock.mockResolvedValue(undefined)
    const { getApi } = await loadApiModule()
    const api = getApi()
    await api.gateway.create('Work', 'provider-1', 'key-1', {
      baseUrl: null,
      authScheme: 'bearer',
      userAgent: null,
    })
    await api.gateway.update('gw', { name: 'Renamed' })
    expect(invokeMock).toHaveBeenNthCalledWith(1, 'gateway_create', {
      name: 'Work',
      providerId: 'provider-1',
      apiKeyId: 'key-1',
      connectionConfig: {
        baseUrl: null,
        authScheme: 'bearer',
        userAgent: null,
      },
    })
    expect(invokeMock).toHaveBeenNthCalledWith(2, 'gateway_update', {
      sessionToken: 'gw',
      name: 'Renamed',
    })
  })

  it('deletes an uploaded icon using only its filename', async () => {
    const result = { deleted: false, usedBy: [{ id: 'provider-1', name: 'Provider' }] }
    invokeMock.mockResolvedValue(result)
    const { getApi } = await loadApiModule()
    expect(await getApi().icon.delete('logo.png')).toEqual(result)
    expect(invokeMock).toHaveBeenCalledWith('icon_delete', { filename: 'logo.png' })
  })

  it('maps clientProfile commands and desktopConnection.apply with clientProfileId', async () => {
    invokeMock.mockResolvedValue(undefined)
    const { getApi } = await loadApiModule()
    const api = getApi()

    await api.clientProfile.list()
    await api.clientProfile.list('claude_code')
    await api.clientProfile.get('profile-1')
    await api.clientProfile.create({
      name: 'Main CC',
      clientKind: 'claude_code',
      providerId: 'provider-1',
      apiKeyId: 'key-1',
      launchEnv: { ANTHROPIC_MODEL: 'claude-sonnet-5' },
    })
    await api.clientProfile.update({
      id: 'profile-1',
      apiKeyId: 'key-2',
    })
    await api.clientProfile.delete('profile-1')
    await api.clientProfile.reorder('claude_code', ['profile-2', 'profile-1'])
    await api.desktopConnection.apply('codex', 'provider-1', 'key-1', 'profile-codex')

    expect(invokeMock).toHaveBeenNthCalledWith(1, 'client_profile_list', {})
    expect(invokeMock).toHaveBeenNthCalledWith(2, 'client_profile_list', {
      clientKind: 'claude_code',
    })
    expect(invokeMock).toHaveBeenNthCalledWith(3, 'client_profile_get', { id: 'profile-1' })
    expect(invokeMock).toHaveBeenNthCalledWith(4, 'client_profile_create', {
      input: {
        name: 'Main CC',
        clientKind: 'claude_code',
        providerId: 'provider-1',
        apiKeyId: 'key-1',
        launchEnv: { ANTHROPIC_MODEL: 'claude-sonnet-5' },
      },
    })
    expect(invokeMock).toHaveBeenNthCalledWith(5, 'client_profile_update', {
      input: { id: 'profile-1', apiKeyId: 'key-2' },
    })
    expect(invokeMock).toHaveBeenNthCalledWith(6, 'client_profile_delete', { id: 'profile-1' })
    expect(invokeMock).toHaveBeenNthCalledWith(7, 'client_profile_reorder', {
      clientKind: 'claude_code',
      ids: ['profile-2', 'profile-1'],
    })
    expect(invokeMock).toHaveBeenNthCalledWith(8, 'desktop_connection_apply', {
      clientKind: 'codex',
      providerId: 'provider-1',
      apiKeyId: 'key-1',
      clientProfileId: 'profile-codex',
    })
  })

  it('requests an Antigravity reconciliation pass and subscribes to its update events', async () => {
    const summary = { scannedFiles: 2, updatedConversations: 1, removedFiles: 0 }
    invokeMock.mockResolvedValue(summary)
    const unlistenMock = vi.fn()
    let eventHandler: ((event: { payload: typeof summary }) => void) | undefined
    listenMock.mockImplementation(async (_event, handler) => {
      eventHandler = handler
      return unlistenMock
    })

    const { getApi } = await loadApiModule()
    const api = getApi()
    expect(await api.requestLog.syncAntigravity()).toEqual(summary)
    expect(invokeMock).toHaveBeenCalledWith('antigravity_usage_sync', undefined)

    const callback = vi.fn()
    const dispose = api.requestLog.onAntigravityUpdated(callback)
    await vi.dynamicImportSettled()
    eventHandler?.({ payload: summary })
    dispose()

    expect(listenMock).toHaveBeenCalledWith('usage:antigravityUpdated', expect.any(Function))
    expect(callback).toHaveBeenCalledWith(summary)
    expect(unlistenMock).toHaveBeenCalledTimes(1)
  })

  it('subscribes to proxy status events and disposes the listener', async () => {
    const unlistenMock = vi.fn()
    let eventHandler:
      | ((event: { payload: { isRunning: boolean; port: number; source?: string } }) => void)
      | undefined
    listenMock.mockImplementation(async (_event, handler) => {
      eventHandler = handler
      return unlistenMock
    })

    const { getApi } = await loadApiModule()
    const api = getApi()
    const callback = vi.fn()

    const dispose = api.proxy.onStatusChanged(callback)
    await vi.dynamicImportSettled()

    eventHandler?.({ payload: { isRunning: true, port: 12345, source: 'test' } })
    dispose()

    expect(listenMock).toHaveBeenCalledWith('proxy:statusChanged', expect.any(Function))
    expect(callback).toHaveBeenCalledWith({ isRunning: true, port: 12345, source: 'test' })
    expect(unlistenMock).toHaveBeenCalledTimes(1)
  })
})
