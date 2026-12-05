// @vitest-environment jsdom
import { act } from 'react'
import { expect, it, vi } from 'vitest'
import { createRoot } from 'react-dom/client'
import { ConfigProvider } from 'antd'
import { StyleProvider } from '@ant-design/cssinjs'
import Statistics from './Statistics'
import { MemoryRouter } from 'react-router-dom'
;(
  globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const mockGetRecentPaginated = vi.hoisted(() => vi.fn())

vi.mock('../api', () => ({
  getApi: () => ({
    requestLog: {
      getStatistics: async () => ({
        summary: {
          totalRequests: 3,
          totalTokens: 30,
          failedRequests: 1,
          cacheHitRate: 0,
          avgLatencyMs: 100,
          avgFirstTokenMs: 20,
          avgOutputTokensPerSecond: 62.5,
        },
        dailyModelUsage: [],
        keyUsage: [],
        projectUsage: [],
      }),
      syncAntigravity: async () => ({
        scannedFiles: 0,
        updatedConversations: 0,
        removedFiles: 0,
      }),
      onAntigravityUpdated: () => () => {},
      getRecentPaginated: mockGetRecentPaginated.mockImplementation(async () => ({
        items: [
          {
            id: 'auto',
            requestKind: 'auto_mode',
            outcome: 'success',
            firstTokenMs: 20,
            outputTokensPerSecond: 62.5,
          },
          { id: 'failed', requestKind: 'auto_mode', outcome: 'upstream_error', statusCode: 503 },
          { id: 'ordinary', requestKind: null, outcome: 'success' },
          // The backend always sends a number for Antigravity rows, so `0` is the
          // realistic "never retried" value and pins the `> 0` guard.
          { id: 'legacy', outcome: 'success', retryCount: 0 },
          // `retryCount` is Antigravity-only; this row drives the drawer's
          // "shown only when > 0" branch without changing the ledger headers.
          { id: 'retried', requestKind: null, outcome: 'success', retryCount: 3 },
        ].map((row) => ({
          model: 'deepseek-v4-flash',
          inputTokens: 10,
          outputTokens: 5,
          cacheReadTokens: 0,
          cacheCreationTokens: 0,
          latencyMs: 100,
          firstTokenMs: null,
          outputTokensPerSecond: null,
          createdAt: '2026-09-08T00:00:00Z',
          ...row,
        })),
        page: 1,
        pageSize: 10,
        total: 5,
      })),
    },
  }),
}))
vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key, i18n: { language: 'zh' } }),
}))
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

it('marks successful and failed classifiers, leaving normal and historical requests unlabeled', async () => {
  const container = document.createElement('div')
  document.body.appendChild(container)
  const root = createRoot(container)
  try {
    await act(async () => {
      root.render(
        <StyleProvider layer>
          <ConfigProvider>
            <MemoryRouter>
              <Statistics />
            </MemoryRouter>
          </ConfigProvider>
        </StyleProvider>,
      )
    })
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
    for (const id of ['auto', 'failed']) {
      expect(container.querySelector(`[data-row-key="${id}"]`)?.textContent).toContain('Auto')
    }
    for (const id of ['ordinary', 'legacy']) {
      const row = container.querySelector(`[data-row-key="${id}"]`)
      expect(row?.textContent).toContain('deepseek-v4-flash')
      expect(row?.textContent).not.toContain('Auto')
    }
  } finally {
    await act(async () => {
      root.unmount()
    })
    container.remove()
  }
})

it('keeps the list to the columns a user scans, with the Auto tag in the model cell', async () => {
  const container = document.createElement('div')
  document.body.appendChild(container)
  const root = createRoot(container)
  try {
    await act(async () => {
      root.render(
        <StyleProvider layer>
          <ConfigProvider>
            <MemoryRouter>
              <Statistics />
            </MemoryRouter>
          </ConfigProvider>
        </StyleProvider>,
      )
    })
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0))
    })

    // Request timing and output rate are visible without opening details.
    const headers = Array.from(container.querySelectorAll('th')).map(
      (cell) => cell.textContent ?? '',
    )
    for (const expected of [
      'statistics.time',
      'statistics.model',
      'statistics.route',
      'statistics.tokens',
      'statistics.cache',
      'statistics.outputSpeed',
      'statistics.firstTokenLatency',
      'statistics.latency',
      'statistics.status',
      'statistics.detail',
    ]) {
      expect(headers).toContain(expected)
    }
    expect(headers).not.toContain('statistics.inputTokens')
    expect(headers).not.toContain('statistics.project')

    // The Auto label sits in the same cell as the model, not on its own row.
    const autoRow = container.querySelector('[data-row-key="auto"]')
    // Time is the first column, so the model cell is the second.
    const modelCell = autoRow?.querySelectorAll('td')[1]
    expect(modelCell?.textContent).toContain('deepseek-v4-flash')
    expect(modelCell?.textContent).toContain('Auto')

    const cells = autoRow?.querySelectorAll('td')
    expect(cells?.[4].textContent).toBe('0%')
    expect(cells?.[5].textContent).toContain('62.5 tok/s')
    expect(cells?.[6].textContent).toContain('20 ms')
    expect(cells?.[7].textContent).toContain('100 ms')
    // Proxy rows label the end-to-end latency and expose no thinking/response split.
    expect(cells?.[7].textContent).toContain('statistics.latency')
    expect(cells?.[3].textContent).not.toContain('observation.thinkingTokens')
    const legacyCells = container.querySelector('[data-row-key="legacy"]')?.querySelectorAll('td')
    expect(legacyCells?.[5].textContent).toBe('—')
    expect(legacyCells?.[6].textContent).toBe('—')
    expect(
      container.querySelector('[data-row-key="failed"]')?.querySelectorAll('td')[5].textContent,
    ).toBe('—')

    await act(async () => {
      ;(autoRow?.querySelector('button') as HTMLButtonElement).click()
    })
    const drawer = document.querySelector('.ant-drawer-body')
    expect(drawer?.textContent).toContain('statistics.outputSpeed')
    expect(drawer?.textContent).toContain('62.5 tok/s')
    expect(drawer?.textContent).toContain('20 ms')
  } finally {
    await act(async () => {
      root.unmount()
    })
    container.remove()
  }
})

it('explains a retried generation only when it was actually retried', async () => {
  const container = document.createElement('div')
  document.body.appendChild(container)
  const root = createRoot(container)
  // Descriptions labels are table headers inside the drawer; the value is the cell after it.
  const drawerLabels = () =>
    Array.from(document.querySelectorAll('.ant-drawer-body th')).map((cell) => cell.textContent)
  const retryLabel = () => drawerLabels().indexOf('observation.retryCount')
  try {
    await act(async () => {
      root.render(
        <StyleProvider layer>
          <ConfigProvider>
            <MemoryRouter>
              <Statistics />
            </MemoryRouter>
          </ConfigProvider>
        </StyleProvider>,
      )
    })
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0))
    })

    // A five-attempt chain that ended in success looks slow, not broken.
    await act(async () => {
      ;(container.querySelector('[data-row-key="retried"] button') as HTMLButtonElement).click()
    })
    const labels = drawerLabels()
    const index = retryLabel()
    expect(index).toBeGreaterThan(0)
    expect(labels[index - 1]).toBe('statistics.latency')
    const retryCell = document.querySelectorAll('.ant-drawer-body th')[index]
    expect(retryCell.nextElementSibling?.textContent).toBe('3')

    // A generation that was never retried gets no row at all, and `retryCount: 0`
    // (what the backend actually sends) must not print "0".
    await act(async () => {
      ;(container.querySelector('[data-row-key="legacy"] button') as HTMLButtonElement).click()
    })
    expect(retryLabel()).toBe(-1)
    expect(document.querySelectorAll('.ant-drawer-body th').length).toBe(labels.length - 1)
  } finally {
    await act(async () => {
      root.unmount()
    })
    container.remove()
  }
})

it('shows per-request cache hit rate and read/creation details in the list and drawer', async () => {
  mockGetRecentPaginated.mockResolvedValueOnce({
    items: [
      {
        id: 'ag-cache-hit',
        source: 'antigravity_desktop',
        model: 'Gemini 4 Neon (High)',
        inputTokens: 2_500,
        outputTokens: 487,
        cacheReadTokens: 18_945,
        cacheCreationTokens: 0,
        thinkingTokens: 229,
        responseTokens: 258,
        latencyMs: null,
        generationMs: 900,
        outcome: 'success',
        retryCount: 0,
      },
      {
        id: 'ag-cache-miss',
        source: 'antigravity_desktop',
        model: 'Gemini 4 Hydrogen (High)',
        inputTokens: 20_701,
        outputTokens: 188,
        cacheReadTokens: 0,
        cacheCreationTokens: 0,
        thinkingTokens: 87,
        responseTokens: 101,
        latencyMs: null,
        generationMs: 600,
        outcome: 'success',
        retryCount: 0,
      },
      {
        id: 'claude-cache-create',
        source: 'proxy',
        model: 'claude-sonnet-4-5',
        inputTokens: 120,
        outputTokens: 200,
        cacheReadTokens: 30_000,
        cacheCreationTokens: 5_000,
        outcome: 'success',
      },
      {
        id: 'empty-failed',
        source: 'proxy',
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
        cacheCreationTokens: 0,
        outcome: 'upstream_error',
        statusCode: 502,
      },
    ].map((row) => ({
      latencyMs: 100,
      firstTokenMs: null,
      outputTokensPerSecond: null,
      createdAt: '2026-09-08T00:00:00Z',
      ...row,
    })),
    page: 1,
    pageSize: 10,
    total: 4,
  })
  const container = document.createElement('div')
  document.body.appendChild(container)
  const root = createRoot(container)
  const drawerValueFor = (label: string) => {
    const headers = Array.from(document.querySelectorAll('.ant-drawer-body th'))
    const header = headers.find((cell) => cell.textContent === label)
    return header?.nextElementSibling?.textContent ?? ''
  }
  try {
    await act(async () => {
      root.render(
        <StyleProvider layer>
          <ConfigProvider>
            <MemoryRouter>
              <Statistics />
            </MemoryRouter>
          </ConfigProvider>
        </StyleProvider>,
      )
    })
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0))
    })

    // Antigravity implicit cache hit: shows hit rate + cache read without noisy creation 0.
    const agHitCacheCell = container
      .querySelector('[data-row-key="ag-cache-hit"]')
      ?.querySelectorAll('td')[4]
    expect(agHitCacheCell?.textContent).toContain('88.3%')
    expect(agHitCacheCell?.textContent).toContain('statistics.cacheReadShort 1.9万')
    expect(agHitCacheCell?.textContent).not.toContain('statistics.cacheCreationShort')

    // Antigravity cache miss (e.g. cold start or model switch): shows 0% without sub-line.
    const agMissCacheCell = container
      .querySelector('[data-row-key="ag-cache-miss"]')
      ?.querySelectorAll('td')[4]
    expect(agMissCacheCell?.textContent).toBe('0%')

    // Explicit cache creation (e.g. Claude proxy): shows both read and creation.
    const claudeCacheCell = container
      .querySelector('[data-row-key="claude-cache-create"]')
      ?.querySelectorAll('td')[4]
    expect(claudeCacheCell?.textContent).toContain('85.4%')
    expect(claudeCacheCell?.textContent).toContain('statistics.cacheReadShort 3万')
    expect(claudeCacheCell?.textContent).toContain('statistics.cacheCreationShort 5,000')

    // Zero-token failed request: shows em dash instead of 0%.
    const emptyCacheCell = container
      .querySelector('[data-row-key="empty-failed"]')
      ?.querySelectorAll('td')[4]
    expect(emptyCacheCell?.textContent).toBe('—')

    // Drawer for Antigravity hit: dedicated cache section without cacheCreationTokens noise.
    await act(async () => {
      ;(container.querySelector('[data-row-key="ag-cache-hit"] button') as HTMLButtonElement).click()
    })
    const agCacheText = drawerValueFor('statistics.cache')
    expect(agCacheText).toContain('88.3%')
    expect(agCacheText).toContain('18,945 / 21,445')
    expect(agCacheText).toContain('statistics.cacheReadTokens 18,945')
    expect(agCacheText).toContain('statistics.inputTokens 2,500')
    expect(agCacheText).not.toContain('statistics.cacheCreationTokens')

    // Drawer for Claude creation: includes cacheCreationTokens.
    await act(async () => {
      ;(
        container.querySelector(
          '[data-row-key="claude-cache-create"] button',
        ) as HTMLButtonElement
      ).click()
    })
    const claudeCacheText = drawerValueFor('statistics.cache')
    expect(claudeCacheText).toContain('85.4%')
    expect(claudeCacheText).toContain('30,000 / 35,120')
    expect(claudeCacheText).toContain('statistics.cacheCreationTokens 5,000')

    // Drawer for zero-token failure: shows em dash.
    await act(async () => {
      ;(container.querySelector('[data-row-key="empty-failed"] button') as HTMLButtonElement).click()
    })
    expect(drawerValueFor('statistics.cache')).toBe('—')
  } finally {
    await act(async () => {
      root.unmount()
    })
    container.remove()
  }
})

it('shows upstream request model and response model in the list and drawer with missing fallbacks', async () => {
  mockGetRecentPaginated.mockResolvedValueOnce({
    items: [
      {
        id: 'mapped-model',
        source: 'proxy',
        model: 'claude-sonnet-4-5-20250929',
        upstreamRequestModel: 'vendor/claude-sonnet',
        responseModel: 'claude-sonnet-4-5-20250929',
        outcome: 'success',
      },
      {
        id: 'same-model',
        source: 'proxy',
        model: 'gpt-5.5',
        upstreamRequestModel: 'gpt-5.5',
        responseModel: 'gpt-5.5',
        outcome: 'success',
      },
      {
        id: 'upstream-only',
        source: 'proxy',
        model: 'gpt-5.5-codex',
        upstreamRequestModel: 'gpt-5.5-codex',
        responseModel: null,
        outcome: 'upstream_error',
        statusCode: 502,
      },
      {
        id: 'historical-or-ag',
        source: 'antigravity_desktop',
        model: 'Gemini 4 Neon',
        upstreamRequestModel: null,
        responseModel: null,
        outcome: 'success',
      },
    ].map((row) => ({
      inputTokens: 10,
      outputTokens: 5,
      cacheReadTokens: 0,
      cacheCreationTokens: 0,
      latencyMs: 100,
      firstTokenMs: null,
      outputTokensPerSecond: null,
      createdAt: '2026-09-08T00:00:00Z',
      ...row,
    })),
    page: 1,
    pageSize: 10,
    total: 4,
  })
  const container = document.createElement('div')
  document.body.appendChild(container)
  const root = createRoot(container)
  const drawerValueFor = (label: string) => {
    const headers = Array.from(document.querySelectorAll('.ant-drawer-body th'))
    const header = headers.find((cell) => cell.textContent === label)
    return header?.nextElementSibling?.textContent ?? ''
  }
  try {
    await act(async () => {
      root.render(
        <StyleProvider layer>
          <ConfigProvider>
            <MemoryRouter>
              <Statistics />
            </MemoryRouter>
          </ConfigProvider>
        </StyleProvider>,
      )
    })
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0))
    })

    const mappedCell = container
      .querySelector('[data-row-key="mapped-model"]')
      ?.querySelectorAll('td')[1]
    expect(mappedCell?.textContent).toContain('claude-sonnet-4-5-20250929')
    expect(mappedCell?.textContent).toContain('statistics.upstreamRequestModelShort vendor/claude-sonnet')

    const sameCell = container.querySelector('[data-row-key="same-model"]')?.querySelectorAll('td')[1]
    expect(sameCell?.textContent).toBe('gpt-5.5')

    const upstreamOnlyCell = container
      .querySelector('[data-row-key="upstream-only"]')
      ?.querySelectorAll('td')[1]
    expect(upstreamOnlyCell?.textContent).toContain('gpt-5.5-codex')
    expect(upstreamOnlyCell?.textContent).toContain('statistics.responseModelShort —')

    const historicalCell = container
      .querySelector('[data-row-key="historical-or-ag"]')
      ?.querySelectorAll('td')[1]
    expect(historicalCell?.textContent).toBe('Gemini 4 Neon')

    await act(async () => {
      ;(container.querySelector('[data-row-key="mapped-model"] button') as HTMLButtonElement).click()
    })
    expect(drawerValueFor('statistics.upstreamRequestModel')).toBe('vendor/claude-sonnet')
    expect(drawerValueFor('statistics.responseModel')).toBe('claude-sonnet-4-5-20250929')

    await act(async () => {
      ;(
        container.querySelector('[data-row-key="upstream-only"] button') as HTMLButtonElement
      ).click()
    })
    expect(drawerValueFor('statistics.upstreamRequestModel')).toBe('gpt-5.5-codex')
    expect(drawerValueFor('statistics.responseModel')).toBe('—')

    await act(async () => {
      ;(
        container.querySelector('[data-row-key="historical-or-ag"] button') as HTMLButtonElement
      ).click()
    })
    expect(drawerValueFor('statistics.upstreamRequestModel')).toBe('—')
    expect(drawerValueFor('statistics.responseModel')).toBe('—')
  } finally {
    await act(async () => {
      root.unmount()
    })
    container.remove()
  }
})
