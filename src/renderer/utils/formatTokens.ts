function compact(value: number): string {
  return value.toFixed(1).replace(/\.0$/, '')
}

export function formatTokenCount(value: number, language: string): string {
  if (language.toLowerCase().startsWith('zh')) {
    if (value >= 100_000_000) return `${compact(value / 100_000_000)}亿`
    if (value >= 10_000) return `${compact(value / 10_000)}万`
    return value.toLocaleString('zh-CN')
  }

  if (value >= 1_000_000_000) return `${compact(value / 1_000_000_000)}B`
  if (value >= 1_000_000) return `${compact(value / 1_000_000)}M`
  if (value >= 1_000) return `${compact(value / 1_000)}K`
  return value.toLocaleString('en-US')
}

export function formatExactTokenCount(value: number, language: string): string {
  return value.toLocaleString(language.toLowerCase().startsWith('zh') ? 'zh-CN' : 'en-US')
}

export function formatTokenCountWithUnit(value: number, language: string, unit: string): string {
  return `${formatTokenCount(value, language)} ${unit}`
}

export interface RequestCacheSummary {
  inputSideTokens: number
  cacheReadTokens: number
  cacheCreationTokens: number
  hitRate: number | null
}

/**
 * Computes per-request cache read/creation totals and hit rate on the input side.
 * Both normalized proxy usage and Antigravity telemetry exclude cache_read_tokens
 * from inputTokens, so the denominator is inputTokens + cacheReadTokens + cacheCreationTokens.
 */
export function getRequestCacheSummary(tokens: {
  inputTokens: number
  cacheReadTokens: number
  cacheCreationTokens: number
}): RequestCacheSummary {
  const inputTokens = Math.max(0, tokens.inputTokens)
  const cacheReadTokens = Math.max(0, tokens.cacheReadTokens)
  const cacheCreationTokens = Math.max(0, tokens.cacheCreationTokens)
  const inputSideTokens = inputTokens + cacheReadTokens + cacheCreationTokens

  return {
    inputSideTokens,
    cacheReadTokens,
    cacheCreationTokens,
    hitRate: inputSideTokens > 0 ? cacheReadTokens / inputSideTokens : null,
  }
}

export function formatCacheHitRate(hitRate: number | null): string {
  if (hitRate == null || !Number.isFinite(hitRate)) return '—'
  const pct = hitRate * 100
  if (pct === 0) return '0%'
  if (pct >= 100) return '100%'
  return `${pct.toFixed(1)}%`
}
