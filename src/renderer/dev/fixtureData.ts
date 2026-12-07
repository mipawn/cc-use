import type {
  ApiKey,
  ClientKind,
  ClientModel,
  ClientProfile,
  ConsoleLogRecordRef,
  DesktopConnectionState,
  DesktopClientKind,
  Gateway,
  GlobalSettings,
  ManagedInstance,
  Provider,
  RecentRequestLogDisplay,
} from '@shared/types'
import { localDay, utcTimestamp, type FixtureScenario } from './fixtureSupport'

// Persist exactly the catalogue text: enabled queries require a real script document.
// These inert request definitions are only displayed; fixture query APIs never send them.
export const fixtureQueryScripts = {
  account: `({
  request: {
    url: "https://query.fixture.invalid/account",
    method: "GET",
    headers: { Authorization: "Bearer {{accessToken}}" }
  },
  extractor: function (response) { return response }
})`,
  key: `({
  request: {
    url: "https://query.fixture.invalid/key",
    method: "GET",
    headers: { Authorization: "Bearer {{apiKey}}" }
  },
  extractor: function (response) { return response }
})`,
}

export const fixtureModels: ClientModel[] = [
  {
    id: 'claude-sonnet-5',
    displayName: 'Claude Sonnet · fixture',
    contextWindow: 1_000_000,
    maxOutputTokens: 64_000,
    supportsImage: true,
    supportsReasoning: true,
    reasoningEfforts: ['low', 'medium', 'high'],
    api: 'anthropic-messages',
  },
  { id: 'gpt-fixture', displayName: 'GPT · fixture', api: 'openai-responses' },
  {
    id: 'gemini-2.5-pro',
    displayName: 'Gemini 2.5 Pro · fixture',
    contextWindow: 1_048_576,
    maxOutputTokens: 65_536,
    supportsImage: true,
    api: 'google-generative-ai',
  },
  { id: 'grok-fixture', displayName: 'Grok · fixture' },
]
export function makeProvider(id: string, name: string, extra: Partial<Provider> = {}): Provider {
  return {
    id,
    name,
    baseUrl: 'https://provider.fixture.invalid/v1',
    httpProxy: null,
    website: null,
    remark: 'Synthetic preview only / 仅合成数据',
    token: null,
    icon: null,
    walletBalanceType: 'none',
    walletBalanceUrl: null,
    walletBalancePath: null,
    walletBalanceHeaders: null,
    walletBalanceUserId: null,
    cachedWalletBalance: null,
    cachedWalletBalanceCurrency: null,
    lastBalanceCheckedAt: null,
    usageType: 'none',
    usageUrl: null,
    usagePath: null,
    usageHeaders: null,
    cachedUsage: null,
    lastUsageCheckedAt: null,
    isActive: true,
    sortOrder: 0,
    presetId: 'custom',
    defaultKeyConfig: null,
    requestAdapter: '',
    responsesRectifier: false,
    walletBalanceScript: null,
    requestHeaders: null,
    queryConfig: null,
    queryScope: 'key',
    ...extra,
  }
}
export function makeKey(
  id: string,
  providerId: string,
  alias: string,
  extra: Partial<ApiKey> = {},
): ApiKey {
  return {
    id,
    providerId,
    alias,
    value: `fixture-not-a-secret-${id}`,
    types: ['claude_code', 'grok', 'codex', 'claude_desktop'],
    priority: 0,
    isExhausted: false,
    isActive: true,
    usageType: 'none',
    usageUrl: null,
    usagePath: null,
    usageHeaders: null,
    usageScript: null,
    queryConfig: null,
    accessToken: null,
    accountUserId: null,
    customUsageScript: null,
    cachedUsage: null,
    lastUsageCheckedAt: null,
    modelMapping: null,
    cooldownUntil: null,
    lastErrorAt: null,
    lastErrorKind: null,
    consecutiveErrors: 0,
    ...extra,
  }
}
export function makeClientProfile(
  id: string,
  name: string,
  clientKind: ClientKind,
  providerId: string,
  apiKeyId: string,
  stamp: string,
  extra: Partial<ClientProfile> = {},
): ClientProfile {
  return {
    id,
    name,
    clientKind,
    providerId,
    apiKeyId,
    isDefault: false,
    sortOrder: 0,
    modelConfig: null,
    connectionConfig: null,
    launchEnv: null,
    createdAt: stamp,
    updatedAt: stamp,
    ...extra,
  }
}

export interface LedgerRow extends RecentRequestLogDisplay {
  providerId: string
  apiKeyId: string
  instanceId: string
}
export function seedFixture(scenario: FixtureScenario, now: Date) {
  const stamp = utcTimestamp(now)
  const stale = utcTimestamp(new Date(now.getTime() - 5 * 86_400_000))
  const quotaStamp = scenario === 'stale' ? stale : stamp
  const providers: Provider[] = [
    makeProvider('provider-usd', 'Aurora · USD 密钥额度', { sortOrder: 0 }),
    makeProvider('provider-account', 'OpenCode · CNY 多窗口', {
      queryScope: 'key',
      sortOrder: 1,
    }),
    makeProvider(
      'provider-tokens',
      'Token 计量 / 极长供应商名称用于紧凑窗口验证 Long provider name',
      { sortOrder: 2 },
    ),
    makeProvider('provider-disabled', '停用供应商', { isActive: false, sortOrder: 3 }),
  ]
  const keys: ApiKey[] = [
    makeKey('key-usd', 'provider-usd', '工作主线路', {
      cachedUsage: { unit: 'USD', total: 100, used: 28.25, remaining: 71.75 },
      lastUsageCheckedAt: quotaStamp,
      usageType: 'custom',
      usageScript: fixtureQueryScripts.key,
      queryConfig: { enabled: true, schemeId: 'fixture-key' },
    }),
    makeKey('key-fixed', 'provider-usd', '固定上游模型', {
      modelMapping: JSON.stringify({
        version: 2,
        clients: {
          codex: {
            catalog: {
              mode: 'custom',
              models: [{ id: 'friendly-model', displayName: 'Friendly model' }],
            },
            forward: { mode: 'fixed', model: 'gpt-fixture' },
          },
        },
      }),
    }),
    makeKey('key-account', 'provider-account', '多窗口周期额度', {
      usageType: 'custom',
      usageScript: fixtureQueryScripts.account,
      queryConfig: { enabled: true, schemeId: 'fixture-account' },
      accessToken: 'fixture-not-a-secret-account-token',
      accountUserId: 'fixture-user-101',
      cachedUsage: {
        unit: 'CNY',
        remaining: 128.5,
        windows: [
          { id: '5h', label: '5 hours', usedPercent: 63, resetsAt: stamp, status: 'active' },
          { id: 'week', label: 'Weekly', usedPercent: 22, resetsAt: null, status: 'active' },
          { id: 'month', label: 'Monthly', usedPercent: null, resetsAt: null, status: null },
        ],
      },
      lastUsageCheckedAt: quotaStamp,
    }),
    makeKey('key-tokens', 'provider-tokens', 'Token 包', {
      cachedUsage: { unit: 'tokens', total: 1_000_000, used: 450_000, remaining: 550_000 },
      lastUsageCheckedAt: quotaStamp,
    }),
    makeKey('key-unknown', 'provider-tokens', '未知额度 ≠ 0', { types: ['grok'] }),
    makeKey('key-exhausted', 'provider-usd', '额度耗尽', {
      isExhausted: true,
      cachedUsage: { unit: 'USD', total: 10, used: 10, remaining: 0 },
      lastUsageCheckedAt: quotaStamp,
    }),
    makeKey('key-disabled', 'provider-usd', '已停用密钥', { isActive: false }),
    makeKey('key-provider-disabled', 'provider-disabled', '供应商不可用'),
  ]
  const instances: ManagedInstance[] = Array.from({ length: 112 }, (_, i) => ({
    id: `instance-${i + 1}`,
    sessionToken: `fixture-session-${i + 1}`,
    projectId: null,
    providerId: i % 2 ? 'provider-account' : 'provider-usd',
    apiKeyId: i % 2 ? 'key-account' : 'key-usd',
    cliType: i === 0 ? 'claude' : i % 2 ? 'grok' : 'claude_code',
    terminalType: 'terminal',
    projectPath: i < 3 ? '/fixture/workspaces/cc-use' : `/fixture/workspaces/sample-${i + 1}`,
    shellPid: null,
    processPid: null,
    status:
      i === 2 || (scenario === 'stale' && i === 0)
        ? 'stale'
        : i === 3
          ? 'launching'
          : i < 7
            ? 'running'
            : i % 8 === 0
              ? 'failed'
              : 'stopped',
    assignmentSource: 'fixture',
    lastSeenAt: i === 2 ? stale : stamp,
    launchedAt: utcTimestamp(new Date(now.getTime() - (112 - i) * 86_400_000)),
    stoppedAt: i < 7 ? null : stamp,
    stopReason: i < 7 ? null : 'fixture exit',
    exitCode: i < 7 ? null : 0,
  }))
  const gateways: Gateway[] = [
    {
      sessionToken: 'fixture-gateway-token',
      displayName: '本地出口 · 合成数据',
      providerId: 'provider-usd',
      providerName: providers[0].name,
      apiKeyId: 'key-usd',
      keyAlias: keys[0].alias,
      isActive: true,
      createdAt: stamp,
      lastSeenAt: stamp,
      connectionConfig: { authScheme: 'auto', baseUrl: null, userAgent: 'fixture-gateway' },
    },
  ]
  // Today spans multiple pages; the remaining rows populate two years of heatmaps.
  const proxyLedger: LedgerRow[] = Array.from({ length: 810 }, (_, i): LedgerRow => {
    const date = new Date(now)
    date.setDate(date.getDate() - (i < 70 ? 0 : i - 69))
    date.setHours(12, i % 60, 0, 0)
    const failed = i % 9 === 0
    const providerId = i % 2 ? 'provider-account' : 'provider-usd'
    const upstreamRequestModel = i % 2 ? 'grok-fixture' : 'claude-sonnet-5'
    const responseModel = failed
      ? null
      : i % 4 === 0
        ? 'claude-sonnet-5-20260901'
        : upstreamRequestModel
    return {
      id: `log-${i + 1}`,
      requestId: `request-${i + 1}`,
      source: 'proxy',
      providerId,
      apiKeyId: i % 2 ? 'key-account' : 'key-usd',
      instanceId: `instance-${(i % 2) + 1}`,
      model: responseModel ?? upstreamRequestModel,
      upstreamRequestModel,
      responseModel,
      keyAlias: i % 2 ? keys[2].alias : keys[0].alias,
      providerName: providers[i % 2].name,
      projectName: 'cc-use',
      inputTokens: failed ? 0 : 500 + i * 13,
      outputTokens: failed ? 0 : 120 + i,
      cacheReadTokens: failed ? 0 : (i % 3) * 90,
      cacheCreationTokens: failed ? 0 : 20,
      latencyMs: 1200 + i,
      firstTokenMs: failed ? null : 220,
      outputTokensPerSecond: failed ? null : 45,
      statusCode: failed ? 502 : 200,
      outcome: failed ? 'upstream_error' : 'success',
      errorMessage: failed ? 'Synthetic upstream failure' : null,
      createdAt: utcTimestamp(date),
    }
  })
  // The real app reads these from local Antigravity SQLite conversation indexes.
  // Synthetic rows cover both sources plus the mixed-source summary rule.
  const antigravityLedger: LedgerRow[] = Array.from({ length: 12 }, (_, i): LedgerRow => {
    const date = new Date(now)
    date.setDate(date.getDate() - (i % 3))
    date.setHours(9 + (i % 6), i * 3, 0, 0)
    const cli = i % 2 === 1
    const thinkingTokens = 30 + i * 4
    const responseTokens = 90 + i * 7
    const generationMs = 1200 + i * 150
    // Retried-then-succeeded generations: slow, not broken (`retry_count` in the index).
    const retryCount = i === 3 ? 5 : i === 6 ? 2 : i === 9 ? 1 : 0
    return {
      id: `antigravity-${i + 1}`,
      requestId: null,
      source: cli ? 'antigravity_cli' : 'antigravity_desktop',
      providerId: 'antigravity',
      apiKeyId: 'antigravity',
      instanceId: 'antigravity',
      model: cli ? 'gemini-3-pro-fixture' : 'claude-sonnet-5',
      keyAlias: `Antigravity conversation ${i + 1}`,
      providerName: cli ? 'Antigravity CLI' : 'Antigravity Desktop',
      projectName: cli ? 'fixture-cli-workspace' : null,
      inputTokens: 900 + i * 40,
      outputTokens: thinkingTokens + responseTokens,
      thinkingTokens,
      responseTokens,
      cacheReadTokens: 0,
      cacheCreationTokens: 0,
      latencyMs: 350 + generationMs,
      firstTokenMs: 350 + (i % 3) * 60,
      generationMs,
      retryCount,
      outputTokensPerSecond: ((thinkingTokens + responseTokens) * 1000) / generationMs,
      statusCode: null,
      outcome: 'success',
      errorMessage: null,
      createdAt: utcTimestamp(date),
    }
  })
  // One generation that ended in an API/stream error. It still consumed the
  // tokens it reports, so it stays in the billable population and counts once
  // in `failedRequests`; Antigravity rows expose no status code or error text.
  const failedAntigravityRow: LedgerRow = {
    id: 'antigravity-failed',
    requestId: null,
    source: 'antigravity_desktop',
    providerId: 'antigravity',
    apiKeyId: 'antigravity',
    instanceId: 'antigravity',
    model: 'gemini-3-pro-fixture',
    keyAlias: 'Antigravity conversation (stream error)',
    providerName: 'Antigravity Desktop',
    projectName: null,
    inputTokens: 1_280,
    outputTokens: 150,
    thinkingTokens: 60,
    responseTokens: 90,
    cacheReadTokens: 0,
    cacheCreationTokens: 0,
    latencyMs: 1_920,
    firstTokenMs: 420,
    generationMs: 1_500,
    retryCount: 0,
    // Only a successful attempt has a settled output span to measure.
    outputTokensPerSecond: null,
    statusCode: null,
    outcome: 'failed',
    errorMessage: null,
    createdAt: utcTimestamp(new Date(now.getFullYear(), now.getMonth(), now.getDate(), 13, 30)),
  }
  const ledger: LedgerRow[] = [...proxyLedger, ...antigravityLedger, failedAntigravityRow].sort(
    (a, b) => b.createdAt.localeCompare(a.createdAt),
  )
  const history: ConsoleLogRecordRef[] = [
    {
      source: 'daemon',
      epoch: 'fixture',
      seq: 0,
      at: stamp,
      id: 'old-retained-request',
      event: {
        category: 'request',
        requestId: 'request-1',
        timestamp: stamp,
        method: 'POST',
        path: '/v1/messages',
        status: 502,
        latencyMs: 1200,
        upstream: 'https://provider.fixture.invalid/v1/messages',
        model: 'claude-sonnet-5',
        provider: providers[0].name,
        keyAlias: keys[0].alias,
        kind: 'error',
        message: 'Synthetic upstream failure',
      },
    },
    ...Array.from(
      { length: 540 },
      (_, i): ConsoleLogRecordRef => ({
        source: i % 2 ? 'app' : 'daemon',
        epoch: 'fixture',
        seq: i + 1,
        at: stamp,
        id: `fixture-log-${i}`,
        event: {
          category: 'log',
          id: `fixture-log-${i}`,
          timestamp: stamp,
          level: i % 12 === 0 ? 'warn' : 'info',
          source: i % 2 ? 'app' : 'daemon',
          target: 'fixture',
          message: `Synthetic runtime event ${i + 1} / 合成运行日志`,
        },
      }),
    ),
  ]
  const clientProfiles: ClientProfile[] = [
    makeClientProfile(
      'profile-cc-main',
      '主力编码（Sonnet）',
      'claude_code',
      'provider-usd',
      'key-usd',
      stamp,
      {
        isDefault: true,
        sortOrder: 0,
        launchEnv: {
          ANTHROPIC_MODEL: 'claude-sonnet-5',
          ANTHROPIC_DEFAULT_SONNET_MODEL: 'claude-sonnet-5',
        },
        modelConfig: JSON.stringify({
          version: 2,
          clients: {
            claude_code: {
              catalog: { mode: 'provider' },
              upstream: { mode: 'follow' },
            },
          },
        }),
      },
    ),
    makeClientProfile(
      'profile-cc-fast',
      '轻量速写（同 Key 独立环境）',
      'claude_code',
      'provider-usd',
      'key-usd',
      stamp,
      {
        sortOrder: 1,
        launchEnv: {
          ANTHROPIC_MODEL: 'gpt-fixture',
          API_TIMEOUT_MS: '60000',
        },
        modelConfig: JSON.stringify({
          version: 2,
          clients: {
            claude_code: {
              catalog: { mode: 'provider' },
              upstream: { mode: 'fixed', model: 'gpt-fixture' },
            },
          },
        }),
      },
    ),
    makeClientProfile(
      'profile-cc-account',
      '共享账户线路',
      'claude_code',
      'provider-account',
      'key-account',
      stamp,
      { sortOrder: 2 },
    ),
    makeClientProfile(
      'profile-codex-main',
      'Codex 主力方案',
      'codex',
      'provider-usd',
      'key-usd',
      stamp,
      {
        isDefault: true,
        sortOrder: 0,
        modelConfig: JSON.stringify({
          version: 2,
          clients: {
            codex: {
              catalog: { mode: 'provider', defaultModel: 'gpt-fixture' },
              upstream: { mode: 'follow' },
            },
          },
        }),
      },
    ),
    makeClientProfile(
      'profile-codex-alt',
      'Codex 固定上游',
      'codex',
      'provider-usd',
      'key-fixed',
      stamp,
      {
        sortOrder: 1,
        modelConfig: JSON.stringify({
          version: 2,
          clients: {
            codex: {
              catalog: {
                mode: 'custom',
                defaultModel: 'friendly-model',
                models: [{ id: 'friendly-model', displayName: 'Friendly model' }],
              },
              upstream: { mode: 'fixed', model: 'gpt-fixture' },
            },
          },
        }),
      },
    ),
    makeClientProfile(
      'profile-cd-main',
      'Claude Desktop 默认',
      'claude_desktop',
      'provider-usd',
      'key-usd',
      stamp,
      {
        isDefault: true,
        sortOrder: 0,
        modelConfig: JSON.stringify({
          version: 2,
          clients: {
            claude_desktop: {
              catalog: {
                mode: 'provider',
                roles: {
                  sonnet: 'claude-sonnet-5',
                  opus: 'claude-sonnet-5',
                },
              },
              upstream: { mode: 'follow' },
            },
          },
        }),
      },
    ),
    makeClientProfile(
      'profile-grok-main',
      'Grok Build 默认',
      'grok',
      'provider-account',
      'key-account',
      stamp,
      {
        isDefault: true,
        sortOrder: 0,
        modelConfig: JSON.stringify({
          version: 2,
          clients: {
            grok: {
              model: 'grok-fixture',
              upstream: { mode: 'follow' },
            },
          },
        }),
      },
    ),
  ]
  const desktops = Object.fromEntries(
    (['codex', 'claude_desktop'] as const).map((clientKind) => {
      const official = scenario === 'official' || scenario === 'empty'
      const defaultProfileId =
        clientKind === 'codex' ? 'profile-codex-main' : 'profile-cd-main'
      const state: DesktopConnectionState = {
        clientKind,
        status: official
          ? 'official'
          : scenario === 'notFound'
            ? 'not_found'
            : scenario === 'unknown'
              ? 'unknown'
              : 'taken_over',
        route: official
          ? null
          : { providerId: 'provider-usd', apiKeyId: 'key-usd', profileId: defaultProfileId },
        lastConfigChange: official
          ? null
          : { action: 'takeover', source: 'user', changedAt: now.toISOString(), version: 1 },
        syncFailure: null,
        warning: scenario === 'unknown' ? 'Synthetic state read unavailable' : null,
      }
      return [clientKind, state]
    }),
  ) as Record<DesktopClientKind, DesktopConnectionState>
  const settings: GlobalSettings = {
    defaultProviderType: 'claude_code',
    proxyPort: 12345,
    proxyListenScope: 'loopback',
    defaultTerminalType: 'terminal',
    closeToTray: true,
    daemonEnabled: true,
  }
  return {
    providers: scenario === 'empty' ? [] : providers,
    keys: scenario === 'empty' ? [] : keys,
    clientProfiles: scenario === 'empty' ? [] : clientProfiles,
    instances: scenario === 'empty' ? [] : instances,
    gateways: scenario === 'empty' ? [] : gateways,
    ledger: scenario === 'empty' ? [] : ledger,
    history: scenario === 'empty' || scenario === 'consoleEmpty' ? [] : history,
    desktops,
    settings,
    retentionStartDate: localDay(new Date(now.getFullYear(), now.getMonth(), now.getDate() - 2)),
  }
}
