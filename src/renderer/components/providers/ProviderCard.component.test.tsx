// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Provider, UsageWindow } from '@shared/types'
import ProviderCard from './ProviderCard'

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, options?: { percent?: string }) =>
      options?.percent === undefined ? key : `${key} ${options.percent}`,
  }),
}))
vi.mock('../../hooks/useAppMessage', () => ({
  useAppMessage: () => ({ success: vi.fn(), error: vi.fn() }),
}))
vi.mock('../../stores/settingsStore', () => ({
  useSettingsStore: () => ({ globalSettings: { defaultTerminalType: 'terminal' } }),
}))
Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
Object.defineProperty(window, 'matchMedia', {
  value: () => ({
    matches: false,
    addListener() {},
    removeListener() {},
    addEventListener() {},
    removeEventListener() {},
  }),
})
globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
}
Object.defineProperty(navigator, 'clipboard', {
  configurable: true,
  value: { writeText: vi.fn().mockResolvedValue(undefined) },
})

let container: HTMLDivElement
let root: Root
beforeEach(() => {
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})
afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
})

/** The shared window-row shape the Go and Command Code templates emit. */
const windowRow = (id: string, usedPercent: number | null): UsageWindow => ({
  id,
  label: id,
  usedPercent,
  resetsAt: null,
  status: null,
})

interface FixtureOptions {
  script?: string | null
  windows?: UsageWindow[]
  groups?: { id: string; label: string; windows: UsageWindow[] }[]
  balance?: number | null
  currency?: string | null
  lastUsageCheckedAt?: string | null
  lastBalanceCheckedAt?: string | null
  refreshing?: boolean
}

async function renderCard(options: FixtureOptions = {}) {
  const provider = {
    id: 'provider-1',
    name: 'Provider',
    baseUrl: 'https://api.example.com',
    icon: null,
    isActive: true,
    walletBalanceScript: options.script ?? null,
    cachedUsage:
      options.windows || options.groups
        ? { windows: options.windows ?? [], groups: options.groups ?? [] }
        : null,
    cachedWalletBalance: options.balance ?? null,
    cachedWalletBalanceCurrency: options.currency ?? null,
    lastUsageCheckedAt: options.lastUsageCheckedAt ?? null,
    lastBalanceCheckedAt: options.lastBalanceCheckedAt ?? null,
    queryScope: 'key',
  } as unknown as Provider
  await act(async () =>
    root.render(
      <ProviderCard
        provider={provider}
        onEdit={() => {}}
        onDelete={() => {}}
      />,
    ),
  )
}

const balanceBoxes = () => container.querySelectorAll<HTMLElement>('[class*="balanceBox"]')

it('never renders provider-level balance or usage blocks (quotas moved to keys)', async () => {
  await renderCard({
    script: 'fetch credits',
    windows: [windowRow('rolling', 0.6)],
    balance: 12.34,
    currency: 'credits',
    lastUsageCheckedAt: '2026-11-06T00:00:00Z',
    lastBalanceCheckedAt: '2026-11-06T00:00:00Z',
  })
  const text = container.textContent ?? ''
  expect(balanceBoxes().length).toBe(0)
  expect(text).toContain('Provider')
  expect(text).toContain('https://api.example.com')
  expect(text).not.toContain('providers.usagePending')
  expect(text).not.toContain('12.34 credits')
})
