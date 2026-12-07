// @vitest-environment jsdom
import { act } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ConfigProvider } from 'antd'
import { StyleProvider } from '@ant-design/cssinjs'
import { createRoot, type Root } from 'react-dom/client'
import UsageHeatmap from './UsageHeatmap'
;(
  globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const api = vi.hoisted(() => ({
  requestLog: {
    getMonthlyTrend: vi.fn(),
  },
}))

vi.mock('../../api', () => ({ getApi: () => api }))
vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string) => key,
    i18n: { language: 'en', resolvedLanguage: 'en' },
  }),
}))

let root: Root | undefined
let container: HTMLDivElement
let rafCallbacks: FrameRequestCallback[] = []
let nextRafId = 1

async function flushMicrotasks() {
  await act(async () => {
    await Promise.resolve()
    await Promise.resolve()
  })
}

async function flushAnimationFrames() {
  await act(async () => {
    const callbacks = [...rafCallbacks]
    rafCallbacks = []
    for (const cb of callbacks) cb(16)
  })
}

async function renderHeatmap(onDateSelect = vi.fn()) {
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container)
  await act(async () => {
    root!.render(
      <StyleProvider layer>
        <ConfigProvider>
          <UsageHeatmap year={2026} onDateSelect={onDateSelect} />
        </ConfigProvider>
      </StyleProvider>,
    )
  })
  await flushMicrotasks()
  return onDateSelect
}

function getCell(date: string): HTMLButtonElement {
  const cell = container.querySelector<HTMLButtonElement>(`button[aria-label^="${date} "]`)
  expect(cell).not.toBeNull()
  return cell!
}

function mockCellRect(cell: HTMLButtonElement, left: number, top = 240) {
  cell.getBoundingClientRect = () => ({
    x: left,
    y: top,
    left,
    top,
    right: left + 12,
    bottom: top + 12,
    width: 12,
    height: 12,
    toJSON: () => ({}),
  })
}

function getTooltipCard(): HTMLElement | null {
  return document.body.querySelector<HTMLElement>('[role="tooltip"]')
}

beforeEach(() => {
  vi.resetAllMocks()
  vi.useFakeTimers()
  vi.setSystemTime(new Date(2026, 4, 16, 12, 0))
  rafCallbacks = []
  nextRafId = 1
  vi.spyOn(window, 'requestAnimationFrame').mockImplementation((cb) => {
    rafCallbacks.push(cb)
    return nextRafId++
  })
  vi.spyOn(window, 'cancelAnimationFrame').mockImplementation(() => {})
  api.requestLog.getMonthlyTrend.mockImplementation((_year: number, month: number) =>
    Promise.resolve(
      month === 5
        ? [
            { date: '2026-05-14', tokens: 1200, requests: 2 },
            { date: '2026-05-15', tokens: 3400, requests: 5 },
          ]
        : [],
    ),
  )
})

afterEach(() => {
  if (root) act(() => root!.unmount())
  root = undefined
  container?.remove()
  vi.restoreAllMocks()
  vi.useRealTimers()
})

describe('UsageHeatmap floating tooltip', () => {
  it('mounts with data-open="false" and animates to data-open="true" on the next frame', async () => {
    await renderHeatmap()
    const cell = getCell('2026-05-14')
    mockCellRect(cell, 300)

    await act(async () => {
      cell.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }))
    })

    const tooltip = getTooltipCard()
    expect(tooltip).not.toBeNull()
    expect(tooltip!.getAttribute('data-open')).toBe('false')
    expect(tooltip!.parentElement?.parentElement?.getAttribute('data-gliding')).toBe('false')
    expect(tooltip!.textContent).toContain('2026-05-14')
    expect(tooltip!.textContent).toContain('1.2K Token')

    await flushAnimationFrames()

    expect(tooltip!.getAttribute('data-open')).toBe('true')
  })

  it('glides seamlessly between adjacent cells within the leave grace window without duplicating tooltips', async () => {
    await renderHeatmap()
    const cellA = getCell('2026-05-14')
    const cellB = getCell('2026-05-15')
    mockCellRect(cellA, 300)
    mockCellRect(cellB, 320)

    await act(async () => {
      cellA.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }))
    })
    await flushAnimationFrames()

    await act(async () => {
      cellA.dispatchEvent(new MouseEvent('mouseout', { bubbles: true, relatedTarget: cellB }))
      vi.advanceTimersByTime(40)
      cellB.dispatchEvent(new MouseEvent('mouseover', { bubbles: true, relatedTarget: cellA }))
    })

    const tooltips = document.body.querySelectorAll<HTMLElement>('[role="tooltip"]')
    expect(tooltips).toHaveLength(1)
    expect(tooltips[0].getAttribute('data-open')).toBe('true')
    expect(tooltips[0].parentElement?.parentElement?.getAttribute('data-gliding')).toBe('true')
    expect(tooltips[0].textContent).toContain('2026-05-15')
    expect(tooltips[0].textContent).toContain('3.4K Token')
  })

  it('closes after the 80ms grace delay and unmounts after the 160ms leave animation', async () => {
    await renderHeatmap()
    const cell = getCell('2026-05-14')
    mockCellRect(cell, 300)

    await act(async () => {
      cell.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }))
    })
    await flushAnimationFrames()
    expect(getTooltipCard()?.getAttribute('data-open')).toBe('true')

    await act(async () => {
      cell.dispatchEvent(new MouseEvent('mouseout', { bubbles: true }))
      vi.advanceTimersByTime(79)
    })
    expect(getTooltipCard()?.getAttribute('data-open')).toBe('true')

    await act(async () => {
      vi.advanceTimersByTime(1)
    })
    expect(getTooltipCard()?.getAttribute('data-open')).toBe('false')

    await act(async () => {
      vi.advanceTimersByTime(160)
    })
    expect(getTooltipCard()).toBeNull()
  })

  it('opens on keyboard focus, closes on blur, and dismisses immediately on click', async () => {
    const onDateSelect = await renderHeatmap()
    const cellA = getCell('2026-05-14')
    const cellB = getCell('2026-05-15')
    mockCellRect(cellA, 300)
    mockCellRect(cellB, 320)

    await act(async () => {
      cellB.focus()
    })
    await flushAnimationFrames()
    expect(getTooltipCard()?.getAttribute('data-open')).toBe('true')

    await act(async () => {
      cellB.click()
    })
    expect(onDateSelect).toHaveBeenCalledWith('2026-05-15')
    expect(getTooltipCard()).toBeNull()

    await act(async () => {
      cellA.focus()
    })
    await flushAnimationFrames()
    expect(getTooltipCard()?.getAttribute('data-open')).toBe('true')

    await act(async () => {
      cellA.blur()
      vi.advanceTimersByTime(240)
    })
    expect(getTooltipCard()).toBeNull()
  })
})
