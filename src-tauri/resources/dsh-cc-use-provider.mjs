import { homedir } from 'node:os'

export const name = 'cc-use-provider'
export const inject = ['llm']

const THINKING_LEVELS = ['off', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max']
const DEFAULT_CONTEXT_WINDOW = 200_000
const DEFAULT_MAX_TOKENS = 64_000
const DEFAULT_STREAM_IDLE_TIMEOUT_MS = 300_000
const DEFAULT_MAX_REQUEST_IMAGE_BYTES = 20 * 1024 * 1024
const DEFAULT_MAX_REQUEST_IMAGES = 50
const DEFAULT_IMAGE_OFFLOAD_COUNT_QUANTUM = 10
const DEFAULT_REQUEST_IMAGE_BUDGET_COUNT = 20
const DEFAULT_REQUEST_IMAGE_PIXEL_BUDGET = 2048 * 2048

const PROTOCOL_MODULES = {
  'anthropic-messages': {
    specifier: '@earendil-works/pi-ai/api/anthropic-messages.lazy',
    exportName: 'anthropicMessagesApi',
  },
  'openai-responses': {
    specifier: '@earendil-works/pi-ai/api/openai-responses.lazy',
    exportName: 'openAIResponsesApi',
  },
  'openai-completions': {
    specifier: '@earendil-works/pi-ai/api/openai-completions.lazy',
    exportName: 'openAICompletionsApi',
  },
  'google-generative-ai': {
    specifier: '@earendil-works/pi-ai/api/google-generative-ai.lazy',
    exportName: 'googleGenerativeAIApi',
  },
}

/**
 * Load host-bundled packages through Cordis's root Include resolver first,
 * because bare `@deepseek-ai/*` and `@earendil-works/*` packages live inside
 * DSH's app bundle rather than `~/.dsh/node_modules`.
 */
async function importHostModule(ctx, specifier) {
  const tree = ctx.fiber?.entry?.parent?.tree
  if (typeof tree?.import === 'function') {
    return tree.import(specifier)
  }
  const internal = ctx.loader?.internal
  if (typeof internal?.import === 'function') {
    return internal.import(specifier, ctx.baseUrl, {})
  }
  return import(specifier)
}

function harnessApiKeyAuth(displayName) {
  return {
    name: displayName,
    resolve: ({ credential }) =>
      Promise.resolve({
        auth: credential?.key === undefined ? {} : { apiKey: credential.key },
        source: displayName,
      }),
  }
}

function buildModelReasoning(efforts) {
  if (efforts === false || efforts === undefined || efforts === null) {
    return { reasoning: false }
  }
  if (typeof efforts !== 'object' || Array.isArray(efforts)) {
    return { reasoning: false }
  }
  const map = {}
  let hasNonOff = false
  for (const level of THINKING_LEVELS) {
    const wire = efforts[level]
    if (wire === undefined) {
      map[level] = null
    } else if (wire !== null) {
      const value = String(wire).trim()
      if (value.length > 0) {
        map[level] = value
        if (level !== 'off') hasNonOff = true
      } else {
        map[level] = null
      }
    }
  }
  if (!hasNonOff) {
    return { reasoning: false }
  }
  return { reasoning: true, thinkingLevelMap: map }
}

function normalizePositiveInt(value, fallback) {
  const num = Number(value)
  if (Number.isInteger(num) && num > 0) return num
  return fallback
}

function createAuthInjection() {
  return {
    credentials: {
      async get() {
        return undefined
      },
      async set() {},
      async delete() {},
      async list() {
        return []
      },
    },
    authContext: {
      env: process.env,
      async fileExists() {
        return false
      },
      homedir,
    },
  }
}

function collectUsedProtocols(rawProviders) {
  const used = new Set()
  for (const raw of Object.values(rawProviders)) {
    if (!raw || typeof raw !== 'object') continue
    const models = Array.isArray(raw.models) ? raw.models : []
    for (const entry of models) {
      const api = typeof entry?.api === 'string' ? entry.api.trim() : ''
      if (Object.hasOwn(PROTOCOL_MODULES, api)) {
        used.add(api)
      }
    }
  }
  return used
}

export async function apply(ctx, config) {
  let disposed = false
  ctx.on('dispose', () => {
    disposed = true
  })

  const rawProviders =
    config && typeof config.providers === 'object' && config.providers !== null
      ? config.providers
      : {}
  if (Object.keys(rawProviders).length === 0) return

  const usedProtocols = collectUsedProtocols(rawProviders)
  if (usedProtocols.size === 0) return

  const [piAiAdapterMod, llmMod, piAiModelsMod, ...protocolEntries] = await Promise.all([
    importHostModule(ctx, '@deepseek-ai/dsh-llm-pi-ai'),
    importHostModule(ctx, '@deepseek-ai/dsh-llm'),
    importHostModule(ctx, '@earendil-works/pi-ai/models'),
    ...[...usedProtocols].map(async (protocol) => {
      const spec = PROTOCOL_MODULES[protocol]
      const mod = await importHostModule(ctx, spec.specifier)
      const factory = mod[spec.exportName]
      if (typeof factory !== 'function') {
        throw new Error(`cc-use-provider: protocol module "${spec.specifier}" missing "${spec.exportName}"`)
      }
      return [protocol, factory()]
    }),
  ])

  if (disposed) return

  const { PiAiAdapter } = piAiAdapterMod
  const { LlmError, resolveImageAttachmentAccess, resolveRetryPolicy } = llmMod
  const { createProvider } = piAiModelsMod
  const apiMap = Object.fromEntries(protocolEntries)

  const resolvedProfiles = new Map()
  for (const [routeKey, raw] of Object.entries(rawProviders)) {
    if (!raw || typeof raw !== 'object') continue
    const displayName =
      typeof raw.displayName === 'string' && raw.displayName.trim()
        ? raw.displayName.trim()
        : routeKey
    const modelErrors = new Map()
    const configuredMaxTokens = new Map()
    const piModels = []

    const entries = Array.isArray(raw.models) ? raw.models : []
    for (const entry of entries) {
      const id = typeof entry?.id === 'string' ? entry.id.trim() : ''
      if (!id) continue
      const api = typeof entry?.api === 'string' ? entry.api.trim() : ''
      if (!Object.hasOwn(apiMap, api)) {
        modelErrors.set(id, `cc-use-provider: model "${id}" declares unsupported api "${api}"`)
        continue
      }
      const baseUrl = typeof entry?.baseURL === 'string' ? entry.baseURL.trim() : ''
      if (!baseUrl) {
        modelErrors.set(id, `cc-use-provider: model "${id}" is missing baseURL`)
        continue
      }
      const contextWindow = normalizePositiveInt(entry.contextWindow, DEFAULT_CONTEXT_WINDOW)
      const maxTokens = normalizePositiveInt(entry.maxTokens, DEFAULT_MAX_TOKENS)
      configuredMaxTokens.set(id, maxTokens)
      const input =
        Array.isArray(entry.input) && entry.input.length > 0
          ? entry.input.filter((m) => typeof m === 'string' && m.length > 0)
          : ['text']
      const modelName =
        typeof entry.name === 'string' && entry.name.trim() ? entry.name.trim() : id

      piModels.push({
        id,
        name: modelName,
        api,
        provider: routeKey,
        baseUrl,
        input: input.length > 0 ? input : ['text'],
        cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
        contextWindow,
        maxTokens,
        ...buildModelReasoning(entry.reasoningEfforts),
      })
    }

    const piProvider =
      piModels.length > 0
        ? createProvider({
            id: routeKey,
            name: displayName,
            auth: { apiKey: harnessApiKeyAuth(displayName) },
            models: piModels,
            api: apiMap,
          })
        : undefined

    resolvedProfiles.set(routeKey, {
      provider: routeKey,
      displayName,
      apiKeyEnv:
        typeof raw.apiKeyEnv === 'string' && raw.apiKeyEnv.trim()
          ? raw.apiKeyEnv.trim()
          : undefined,
      headers: raw.headers && typeof raw.headers === 'object' ? raw.headers : undefined,
      sendSessionHeader: raw.sendSessionHeader === true,
      streamIdleTimeoutMs: DEFAULT_STREAM_IDLE_TIMEOUT_MS,
      maxRequestImageBytes: DEFAULT_MAX_REQUEST_IMAGE_BYTES,
      maxRequestImages: DEFAULT_MAX_REQUEST_IMAGES,
      imageOffloadCountQuantum: DEFAULT_IMAGE_OFFLOAD_COUNT_QUANTUM,
      requestImageBudgetCount: DEFAULT_REQUEST_IMAGE_BUDGET_COUNT,
      requestImagePixelBudget: DEFAULT_REQUEST_IMAGE_PIXEL_BUDGET,
      retryPolicy: resolveRetryPolicy(
        undefined,
        `cc-use-provider: provider "${routeKey}" retryPolicy`,
      ),
      piProvider,
      catalogError:
        piProvider === undefined
          ? `cc-use-provider: provider "${routeKey}" has no serviceable models`
          : undefined,
      modelErrors,
      configuredMaxTokens,
    })
  }

  if (resolvedProfiles.size === 0 || disposed) return

  const resolveApiKey = async (provider, profile) => {
    const ref = profile.apiKeyEnv
    if (ref === undefined) return undefined
    const credentials = ctx.get('credentials')
    const rawValue =
      credentials !== undefined
        ? (await credentials.resolve(ref))?.value
        : process.env[ref]
    if (rawValue !== undefined && rawValue.length > 0) {
      const trimmed = rawValue.trim()
      if (trimmed.length === 0) {
        throw new LlmError(
          `cc-use-provider: the API key resolved from ${ref} is blank`,
          'INVALID_CREDENTIAL',
        )
      }
      if (/[\r\n]/.test(trimmed)) {
        throw new LlmError(
          `cc-use-provider: the API key resolved from ${ref} contains illegal header characters`,
          'INVALID_CREDENTIAL',
        )
      }
      return trimmed
    }
    throw new LlmError(
      `cc-use-provider: no credential for provider route "${provider}"; ${ref} is not set`,
      'MISSING_CREDENTIAL',
    )
  }

  const adapter = new PiAiAdapter({
    profiles: () => resolvedProfiles,
    resolveApiKey,
    auth: createAuthInjection(),
    prepareHeaders: (request, headers) => {
      const profile = resolvedProfiles.get(request.provider)
      if (profile?.sendSessionHeader && request.sessionId && !headers.has('x-session-id')) {
        headers.set('x-session-id', String(request.sessionId))
      }
      return typeof ctx.waterfall === 'function'
        ? ctx.waterfall('llm-pi-ai/request-headers', request, headers, () => headers)
        : headers
    },
    resolveAttachments: () => ctx.get('attachments'),
    resolveImageAccess: (attachments, ref) =>
      resolveImageAttachmentAccess(
        attachments,
        (hostPath) => ctx.get('fs')?.processPathFromHostPath(hostPath),
        ref,
      ),
  })

  if (!disposed) {
    ctx.llm.registerAdapter([...resolvedProfiles.keys()], adapter)
  }
}
