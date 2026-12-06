// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, describe, expect, it, vi } from 'vitest'
import TopNavBar from './TopNavBar'

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}))

vi.mock('./ServiceStatusPill', () => ({
  default: () => <div data-testid='service-status-pill' />,
}))

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })

let container: HTMLDivElement | null = null
let root: ReturnType<typeof createRoot> | null = null

async function renderAt(path: string, onOpenCommandPalette = () => {}): Promise<HTMLDivElement> {
  container = document.createElement('div')
  document.body.appendChild(container)
  root = createRoot(container) as Root
  await act(async () => {
    root?.render(
      <MemoryRouter initialEntries={[path]}>
        <TopNavBar onOpenCommandPalette={onOpenCommandPalette} />
      </MemoryRouter>,
    )
  })
  return container
}

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  container?.remove()
  container = null
})

function navLink(element: HTMLElement, href: string): HTMLAnchorElement | null {
  return element.querySelector<HTMLAnchorElement>(`nav a[href="${href}"]`)
}

describe('TopNavBar navigation', () => {
  it('renders all 5 primary workspace routes', async () => {
    const rendered = await renderAt('/')
    expect(navLink(rendered, '/')).not.toBeNull()
    expect(navLink(rendered, '/clients/claude-code')).not.toBeNull()
    expect(navLink(rendered, '/keys')).not.toBeNull()
    expect(navLink(rendered, '/stats')).not.toBeNull()
    expect(navLink(rendered, '/settings')).not.toBeNull()
  })

  it('activates clients item on client and gateway routes', async () => {
    const rendered = await renderAt('/gateway')
    expect(rendered.querySelectorAll('nav [aria-current="page"]')).toHaveLength(1)
    expect(navLink(rendered, '/clients/claude-code')?.getAttribute('aria-current')).toBe('page')
  })

  it('activates activity item on both stats and console routes', async () => {
    const rendered = await renderAt('/console')
    expect(rendered.querySelectorAll('nav [aria-current="page"]')).toHaveLength(1)
    expect(navLink(rendered, '/stats')?.getAttribute('aria-current')).toBe('page')
  })

  it('triggers command palette callback when clicking shortcut button', async () => {
    const onOpen = vi.fn()
    const rendered = await renderAt('/', onOpen)
    const button = rendered.querySelector<HTMLButtonElement>('button[aria-label="workspace.openCommandPalette"]')
    expect(button).not.toBeNull()
    await act(async () => button?.click())
    expect(onOpen).toHaveBeenCalledTimes(1)
  })
})
