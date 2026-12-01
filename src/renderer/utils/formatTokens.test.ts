import { describe, expect, it } from 'vitest'
import {
  formatCacheHitRate,
  formatExactTokenCount,
  formatTokenCount,
  formatTokenCountWithUnit,
  getRequestCacheSummary,
} from './formatTokens'

describe('formatTokenCount', () => {
  it('uses Chinese ten-thousand and hundred-million units', () => {
    expect(formatTokenCount(12_000, 'zh-CN')).toBe('1.2万')
    expect(formatTokenCount(1_230_000, 'zh-CN')).toBe('123万')
    expect(formatTokenCount(150_000_000, 'zh-CN')).toBe('1.5亿')
  })

  it('keeps international K/M/B units for English', () => {
    expect(formatTokenCount(1_230_000, 'en-US')).toBe('1.2M')
    expect(formatTokenCount(1_500_000_000, 'en-US')).toBe('1.5B')
  })

  it('can expose the exact value for tooltips', () => {
    expect(formatExactTokenCount(123_456_789, 'zh-CN')).toBe('123,456,789')
  })

  it('formats trend values with an explicit unit', () => {
    expect(formatTokenCountWithUnit(123_456, 'zh-CN', 'Token')).toBe('12.3万 Token')
    expect(formatTokenCountWithUnit(1_230_000, 'en-US', 'Tokens')).toBe('1.2M Tokens')
  })
})

describe('getRequestCacheSummary & formatCacheHitRate', () => {
  it('computes hit rate for Antigravity implicit cache hit and miss', () => {
    const hit = getRequestCacheSummary({
      inputTokens: 2_500,
      cacheReadTokens: 18_945,
      cacheCreationTokens: 0,
    })
    expect(hit.inputSideTokens).toBe(21_445)
    expect(hit.hitRate).toBeCloseTo(18_945 / 21_445)
    expect(formatCacheHitRate(hit.hitRate)).toBe('88.3%')

    const miss = getRequestCacheSummary({
      inputTokens: 20_701,
      cacheReadTokens: 0,
      cacheCreationTokens: 0,
    })
    expect(miss.inputSideTokens).toBe(20_701)
    expect(miss.hitRate).toBe(0)
    expect(formatCacheHitRate(miss.hitRate)).toBe('0%')
  })

  it('includes cacheCreationTokens in denominator for explicit cache models', () => {
    const summary = getRequestCacheSummary({
      inputTokens: 120,
      cacheReadTokens: 30_000,
      cacheCreationTokens: 5_000,
    })
    expect(summary.inputSideTokens).toBe(35_120)
    expect(formatCacheHitRate(summary.hitRate)).toBe('85.4%')
  })

  it('handles full hit, zero-token failure, and negative inputs', () => {
    const full = getRequestCacheSummary({
      inputTokens: 0,
      cacheReadTokens: 5_000,
      cacheCreationTokens: 0,
    })
    expect(formatCacheHitRate(full.hitRate)).toBe('100%')

    const empty = getRequestCacheSummary({
      inputTokens: 0,
      cacheReadTokens: 0,
      cacheCreationTokens: 0,
    })
    expect(empty.hitRate).toBeNull()
    expect(formatCacheHitRate(empty.hitRate)).toBe('—')

    const clamped = getRequestCacheSummary({
      inputTokens: -10,
      cacheReadTokens: -5,
      cacheCreationTokens: -1,
    })
    expect(clamped).toEqual({
      inputSideTokens: 0,
      cacheReadTokens: 0,
      cacheCreationTokens: 0,
      hitRate: null,
    })
  })
})
