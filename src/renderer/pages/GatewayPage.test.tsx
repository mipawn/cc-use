// @vitest-environment jsdom
import { act } from 'react'
import { ConfigProvider } from 'antd'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { MemoryRouter } from 'react-router-dom'
import type { ApiKey, Gateway, Provider } from '@shared/types'
import GatewayPage from './GatewayPage'
import { useApiKeyStore } from '../stores/apiKeyStore'
import { useProviderStore } from '../stores/providerStore'
import { useProviderModelCatalogStore } from '../stores/providerModelCatalogStore'

const mocks = vi.hoisted(() => ({
  list: vi.fn(),
  create: vi.fn(),
  update: vi.fn(),
  delete: vi.fn(),
  modelCatalogPreview: vi.fn(),
  getModelCatalog: vi.fn(),
  apiKeyList: vi.fn(),
  providerList: vi.fn(),
  lanAddresses: vi.fn(),
  userAgentList: vi.fn(),
  userAgentSave: vi.fn(),
  userAgentDelete: vi.fn(),
  success: vi.fn(),
  error: vi.fn(),
  writeText: vi.fn(),
  settings: { proxyPort: 22345, proxyListenScope: 'loopback' as 'loopback' | 'lan' },
}))

const provider = {
  id: 'provider-1',
  name: 'DeepSeek',
  baseUrl: 'https://api.deepseek.com/anthropic',
  requestHeaders: '{"User-Agent":"deepseek-default/1.0"}',
  isActive: true,
} as unknown as Provider
const relayProvider = {
  id: 'provider-2',
  name: 'Relay',
  baseUrl: 'https://relay.example.com',
  requestHeaders: null,
  isActive: true,
} as unknown as Provider
const apiKey = {
  id: 'key-1',
  providerId: 'provider-1',
  alias: 'main',
  value: 'sk-real',
  isActive: true,
  isExhausted: false,
} as unknown as ApiKey
const relayKey = {
  id: 'key-2',
  providerId: 'provider-2',
  alias: 'relay-main',
  value: 'sk-relay',
  isActive: true,
  isExhausted: false,
} as unknown as ApiKey

const gateway: Gateway = {
  sessionToken: 'session-abcdefghijklmnopqrstuvwxyz',
  displayName: 'Work',
  providerId: 'provider-1',
  providerName: 'DeepSeek',
  apiKeyId: 'key-1',
  keyAlias: 'main',
  isActive: true,
  createdAt: '2026-10-26T00:00:00Z',
  lastSeenAt: '2026-10-26T00:00:00Z',
  connectionConfig: {
    baseUrl: 'https://gateway.example.com/v1',
    authScheme: 'x-api-key',
    userAgent: 'gateway-agent/2.0',
  },
}

const plainGateway: Gateway = {
  ...gateway,
  displayName: 'Default route',
  connectionConfig: { baseUrl: null, authScheme: 'bearer', userAgent: null },
}

const previewCatalog = {
  models: [
    { id: 'deepseek-chat', displayName: 'DeepSeek Chat' },
    { id: 'deepseek-reasoner', displayName: 'DeepSeek Reasoner' },
  ],
  fetchedAt: '2026-10-28T00:00:00Z',
  fromCache: false,
}

vi.mock('../api', () => ({
  getApi: () => ({
    gateway: {
      list: mocks.list,
      create: mocks.create,
      update: mocks.update,
      delete: mocks.delete,
      modelCatalogPreview: mocks.modelCatalogPreview,
    },
    provider: { list: mocks.providerList, getModelCatalog: mocks.getModelCatalog },
    apiKey: { list: mocks.apiKeyList },
    proxy: { lanAddresses: mocks.lanAddresses },
    userAgent: {
      list: mocks.userAgentList,
      save: mocks.userAgentSave,
      delete: mocks.userAgentDelete,
    },
  }),
}))
vi.mock('../hooks/useServiceStatus', () => ({
  useServiceStatus: () => ({ status: { isRunning: true }, restart: vi.fn(), loading: false }),
}))
vi.mock('../stores/settingsStore', () => ({
  useSettingsStore: (
    selector: (state: {
      globalSettings: { proxyPort: number; proxyListenScope: 'loopback' | 'lan' }
    }) => unknown,
  ) => selector({ globalSettings: mocks.settings }),
}))
vi.mock('../hooks/usePageRefresh', () => ({ usePageRefresh: () => {} }))
vi.mock('../hooks/useAppMessage', () => ({
  useAppMessage: () => ({ success: mocks.success, error: mocks.error }),
}))
vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}))
vi.mock('simplebar-react', () => ({
  default: ({ children }: { children: React.ReactNode }) => <div>{children}</div>,
}))

Object.assign(globalThis, {
  IS_REACT_ACT_ENVIRONMENT: true,
  ResizeObserver: class {
    observe() {}
    unobserve() {}
    disconnect() {}
  },
})
Object.defineProperty(window, 'matchMedia', {
  value: () => ({
    matches: false,
    addListener() {},
    removeListener() {},
    addEventListener() {},
    removeEventListener() {},
  }),
})
Object.defineProperty(navigator, 'clipboard', {
  configurable: true,
  value: { writeText: mocks.writeText },
})

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.resetAllMocks()
  useApiKeyStore.setState({ apiKeys: {}, loading: {} })
  useProviderStore.setState({ providers: [], loading: false, error: null })
  mocks.list.mockResolvedValue([gateway])
  mocks.providerList.mockResolvedValue([provider, relayProvider])
  mocks.apiKeyList.mockImplementation(async (providerId: string) =>
    providerId === 'provider-1' ? [apiKey] : [relayKey],
  )
  mocks.create.mockResolvedValue(gateway)
  mocks.update.mockImplementation(async (_sessionToken: string, changes: object) => ({
    ...gateway,
    ...changes,
  }))
  mocks.delete.mockResolvedValue(true)
  mocks.modelCatalogPreview.mockResolvedValue(previewCatalog)
  mocks.getModelCatalog.mockResolvedValue({
    models: previewCatalog.models,
    revision: 1,
    updatedAt: null,
  })
  useProviderModelCatalogStore.setState({ catalogs: {}, loading: {}, errors: {}, requests: {} })
  mocks.writeText.mockResolvedValue(undefined)
  mocks.settings.proxyListenScope = 'loopback'
  mocks.lanAddresses.mockResolvedValue({ port: 22345, scope: 'loopback', addresses: [] })
  mocks.userAgentList.mockResolvedValue(['custom-agent/1.0'])
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  document.body.innerHTML = ''
})

/** Let the async store loads, antd portals and preview promises settle. */
async function flush() {
  for (let round = 0; round < 3; round += 1) {
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
  }
}

async function renderPage() {
  await act(async () =>
    root.render(
      <ConfigProvider theme={{ token: { motion: false } }}><MemoryRouter>
        <GatewayPage />
      </MemoryRouter></ConfigProvider>,
    ),
  )
  await flush()
}

function modal(): HTMLElement {
  const element = Array.from(document.body.querySelectorAll<HTMLElement>('.ant-modal')).find(node => node.closest<HTMLElement>('.ant-modal-wrap')?.style.display !== 'none')
  expect(element).not.toBeNull()
  return element!
}

function modalBody(): HTMLElement {
  const element = modal().querySelector<HTMLElement>('.ant-modal-body')
  expect(element).not.toBeNull()
  return element!
}

function buttonByText(text: string, scope: ParentNode = document.body): HTMLButtonElement {
  const match = Array.from(scope.querySelectorAll<HTMLButtonElement>('button')).find(
    (button) => (button.textContent ?? '').trim() === text,
  )
  expect(match).toBeDefined()
  return match!
}

async function click(element: Element | null) {
  expect(element).not.toBeNull()
  await act(async () => {
    ;(element as HTMLElement).click()
  })
  await flush()
}

async function fill(element: Element | null, value: string) {
  expect(element).not.toBeNull()
  const input = element as HTMLInputElement
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
  await flush()
}

function input(selector: string, scope: ParentNode = document.body): HTMLInputElement | null {
  return scope.querySelector<HTMLInputElement>(selector)
}

async function openCreate() {
  await click(buttonByText('gateway.create'))
}

async function openEdit() {
  await click(container.querySelector('button[aria-label="common.edit"]'))
}

async function chooseSelect(index: number, optionText: string) {
  if (index === 0) {
    await click(buttonByText('resources.choose', modal()))
    const provider = Array.from(modalBody().querySelectorAll<HTMLButtonElement>('button[aria-pressed]')).find(node => node.textContent?.includes(optionText))
    await click(provider ?? null)
    return
  }
  if (index === 1) {
    const key = Array.from(modalBody().querySelectorAll<HTMLElement>('[role="button"][aria-pressed]')).find(node => node.textContent?.includes(optionText))
    await click(key ?? null)
    await click(buttonByText('resources.gatewaySelect', modal()))
    return
  }
  index -= 2
  const selects = Array.from(modalBody().querySelectorAll<HTMLElement>('.ant-select'))
  expect(selects[index]).toBeDefined()
  const combobox = selects[index].querySelector<HTMLElement>('[role="combobox"]')
  expect(combobox).not.toBeNull()
  await act(async () => {
    combobox!.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }))
  })
  await flush()
  const option = Array.from(
    document.body.querySelectorAll<HTMLElement>('.ant-select-item-option'),
  ).find((candidate) => (candidate.textContent ?? '').includes(optionText))
  expect(option).toBeDefined()
  await click(option!)
}

/** The UA field's own dropdown, located next to the gateway-user-agent input. */
function uaCombobox(): HTMLElement {
  const uaInput = input('#gateway-user-agent', modalBody())
  expect(uaInput).not.toBeNull()
  let node: HTMLElement | null = uaInput!.parentElement
  while (node && !node.querySelector('[role="combobox"]')) node = node.parentElement
  const combobox = node?.querySelector<HTMLElement>('[role="combobox"]') ?? null
  expect(combobox).not.toBeNull()
  return combobox!
}

/** Selects open on mousedown, not click. */
async function openDropdown(combobox: HTMLElement) {
  await act(async () => {
    combobox.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }))
  })
  await flush()
}

function option(text: string): HTMLElement {
  const match = Array.from(
    document.body.querySelectorAll<HTMLElement>('.ant-select-item-option'),
  ).find((candidate) => (candidate.textContent ?? '').includes(text))
  expect(match).toBeDefined()
  return match!
}

async function saveModal() {
  await click(buttonByText('common.save', modal()))
}

it('shows the address, binding, local key and effective connection summary', async () => {
  await renderPage()

  const text = container.textContent ?? ''
  expect(text).toContain('Work')
  expect(text).toContain('DeepSeek / main')
  expect(text).toContain('http://127.0.0.1:22345')
  expect(text).toContain('session-abcd')
  expect(text).toContain('https://gateway.example.com/v1')
  expect(text).toContain('gateway.urlOverride')
  expect(text).toContain('gateway.authXApiKey')
  expect(text).toContain('gateway-agent/2.0')
})

it('falls back to the provider default and warns about an unusable bound key', async () => {
  mocks.list.mockResolvedValue([plainGateway])
  mocks.apiKeyList.mockResolvedValue([{ ...apiKey, isExhausted: true }])
  await renderPage()

  const text = container.textContent ?? ''
  expect(text).toContain('https://api.deepseek.com/anthropic')
  expect(text).toContain('gateway.urlDefault')
  expect(text).toContain('gateway.authBearer')
  expect(text).toContain('gateway.userAgentFollow')
  expect(text).toContain('gateway.keyUnavailable')
})

it('no longer renders the two long explanatory paragraphs', async () => {
  await renderPage()

  const text = container.textContent ?? ''
  expect(text).not.toContain('gateway.usageHint')
  expect(text).not.toContain('gateway.userAgentHint')
})

it('toggles a gateway and copies/reveals its local key', async () => {
  await renderPage()
  mocks.update.mockResolvedValue({ ...gateway, isActive: false })

  const toggle = container.querySelector('button[role="switch"][aria-label="gateway.enabled"]')
  await click(toggle)
  expect(mocks.update).toHaveBeenCalledWith(gateway.sessionToken, { isActive: false })

  await click(container.querySelector('button[aria-label="gateway.copyAddress"]'))
  expect(mocks.writeText).toHaveBeenCalledWith('http://127.0.0.1:22345')
  await click(container.querySelector('button[aria-label="gateway.copyKey"]'))
  expect(mocks.writeText).toHaveBeenLastCalledWith(gateway.sessionToken)
  expect(container.textContent).not.toContain(gateway.sessionToken)
  await click(container.querySelector('button[aria-label="gateway.localKey"]'))
  expect(container.textContent).toContain(gateway.sessionToken)
})

it('deletes a gateway only after the confirmation', async () => {
  await renderPage()
  await click(container.querySelector('button[aria-label="common.delete"]'))

  const popover =
    document.body.querySelector<HTMLElement>('.ant-popconfirm') ??
    document.body.querySelector<HTMLElement>('.ant-popover')
  expect(popover).not.toBeNull()
  const confirm = Array.from(popover!.querySelectorAll<HTMLButtonElement>('button')).find(
    (button) => (button.textContent ?? '').trim() === 'common.delete',
  )
  await click(confirm ?? null)

  expect(mocks.delete).toHaveBeenCalledWith(gateway.sessionToken)
  expect(mocks.success).toHaveBeenCalledWith('gateway.deleted')
})

it('shows an empty state when there are no gateways', async () => {
  mocks.list.mockResolvedValue([])
  await renderPage()

  expect(container.textContent).toContain('gateway.empty')
})

it('opens the editor with the stored connection overrides', async () => {
  await renderPage()
  await openEdit()

  expect(modal().textContent).toContain('gateway.edit')
  expect(modalBody().textContent).toContain('gateway.connection')
  expect(input('#gateway-base-url')?.value).toBe('https://gateway.example.com/v1')
  expect(input('#gateway-user-agent')?.value).toBe('gateway-agent/2.0')
  expect(modalBody().textContent).toContain('gateway.authXApiKey')
  expect(modalBody().textContent).toContain('gateway.baseUrlDefault')
})

it('restores the provider default address and saves null for it', async () => {
  await renderPage()
  await openEdit()

  await click(buttonByText('gateway.restoreDefault', modal()))
  expect(input('#gateway-base-url')?.value).toBe('')
  await saveModal()

  expect(mocks.update).toHaveBeenCalledWith(gateway.sessionToken, {
    name: 'Work',
    providerId: 'provider-1',
    apiKeyId: 'key-1',
    connectionConfig: {
      baseUrl: null,
      authScheme: 'x-api-key',
      userAgent: 'gateway-agent/2.0',
      strictModelCatalog: false,
    },
  })
  expect(mocks.success).toHaveBeenCalledWith('gateway.saved')
})

it('keeps the stored overrides when only the name changes', async () => {
  await renderPage()
  await openEdit()

  await fill(input('#gateway-name'), 'Renamed')
  await saveModal()

  expect(mocks.update).toHaveBeenCalledWith(gateway.sessionToken, {
    name: 'Renamed',
    providerId: 'provider-1',
    apiKeyId: 'key-1',
    connectionConfig: {
      baseUrl: 'https://gateway.example.com/v1',
      authScheme: 'x-api-key',
      userAgent: 'gateway-agent/2.0',
      strictModelCatalog: false,
    },
  })
})

it('keeps the stored overrides when the bound provider and key change', async () => {
  await renderPage()
  await openEdit()

  await chooseSelect(0, 'Relay')
  await chooseSelect(1, 'relay-main')
  await saveModal()

  expect(mocks.update).toHaveBeenCalledWith(gateway.sessionToken, {
    name: 'Work',
    providerId: 'provider-2',
    apiKeyId: 'key-2',
    connectionConfig: {
      baseUrl: 'https://gateway.example.com/v1',
      authScheme: 'x-api-key',
      userAgent: 'gateway-agent/2.0',
      strictModelCatalog: false,
    },
  })
})

it('creates a gateway with the full connection draft object', async () => {
  mocks.list.mockResolvedValue([])
  await renderPage()
  await openCreate()

  await fill(input('#gateway-name'), 'New route')
  await chooseSelect(0, 'Relay')
  await chooseSelect(1, 'relay-main')
  await click(modalBody().querySelector('.ant-collapse-header'))
  await chooseSelect(2, 'gateway.authXApiKey')
  await fill(input('#gateway-base-url'), 'https://custom.example.com/v1')
  await fill(input('#gateway-user-agent'), 'custom-agent/1.0')
  await saveModal()

  expect(mocks.create.mock.calls[0][3]).toMatchObject({ userAgent: 'custom-agent/1.0' })
  expect(mocks.success).toHaveBeenCalledWith('gateway.saved')
})

it('offers built-in and saved UA groups and saves the selected preset', async () => {
  mocks.list.mockResolvedValue([])
  await renderPage()
  await openCreate()
  await fill(input('#gateway-name'), 'UA route')
  await chooseSelect(0, 'DeepSeek')
  await chooseSelect(1, 'main')

  await click(modalBody().querySelector('.ant-collapse-header'))
  await openDropdown(uaCombobox())
  const dropdownText = document.body.textContent ?? ''
  expect(dropdownText).toContain('keys.uaBuiltin')
  expect(dropdownText).toContain('keys.uaLocal')
  expect(dropdownText).toContain('claude-cli/2.1.161 (external, cli)')
  await click(option('claude-cli/2.1.161 (external, cli)'))
  expect(input('#gateway-user-agent', modalBody())?.value).toBe(
    'claude-cli/2.1.161 (external, cli)',
  )

  await saveModal()
  expect(mocks.create.mock.calls[0][3]).toMatchObject({
    userAgent: 'claude-cli/2.1.161 (external, cli)',
  })
})

it('lets the gateway read the shared UA list but never write or delete it', async () => {
  mocks.list.mockResolvedValue([])
  await renderPage()
  await openCreate()
  await fill(input('#gateway-name'), 'UA reader')
  await chooseSelect(0, 'DeepSeek')
  await chooseSelect(1, 'main')

  await click(modalBody().querySelector('.ant-collapse-header'))

  const libraryButtons = () =>
    [...modalBody().querySelectorAll('button')].filter(
      (element) => element.textContent === 'keys.uaSave' || element.textContent === 'keys.uaDelete',
    )
  expect(libraryButtons()).toEqual([])

  // The dropdown still reads the shared library, including saved values.
  await openDropdown(uaCombobox())
  expect(document.body.textContent).toContain('custom-agent/1.0')
  await click(option('custom-agent/1.0'))
  expect(libraryButtons()).toEqual([])
  expect(mocks.userAgentSave).not.toHaveBeenCalled()
  expect(mocks.userAgentDelete).not.toHaveBeenCalled()

  // And a hand-typed value stays a gateway-draft concern, not a library write.
  await fill(input('#gateway-user-agent', modalBody()), 'gateway-agent/3.1')
  expect(libraryButtons()).toEqual([])
  await saveModal()
  expect(mocks.create.mock.calls[0][3]).toMatchObject({ userAgent: 'gateway-agent/3.1' })
  expect(mocks.userAgentSave).not.toHaveBeenCalled()
  expect(mocks.userAgentDelete).not.toHaveBeenCalled()
})

const crlfGateway: Gateway = {
  ...gateway,
  connectionConfig: { ...gateway.connectionConfig, userAgent: 'bad\nagent' },
}

it('blocks save and shows the error state for a UA containing a line break', async () => {
  // Text inputs strip line breaks on input, so the draft reaches the page from
  // the stored value (or a saved list entry); the guard lives on the draft.
  mocks.list.mockResolvedValue([crlfGateway])
  await renderPage()
  await openEdit()

  expect(modalBody().textContent).toContain('gateway.invalidUserAgent')
  expect(
    input('#gateway-user-agent', modalBody())!.closest('.ant-input-affix-wrapper')!.className,
  ).toContain('ant-input-status-error')
  await saveModal()
  expect(mocks.update).not.toHaveBeenCalled()
  expect(modalBody().textContent).toContain('gateway.invalidUserAgent')
})

it('saves null when the UA draft is cleared', async () => {
  await renderPage()
  await openEdit()

  expect(input('#gateway-user-agent', modalBody())?.value).toBe('gateway-agent/2.0')
  await fill(input('#gateway-user-agent', modalBody()), '')
  await saveModal()

  expect(mocks.update).toHaveBeenCalledWith(
    gateway.sessionToken,
    expect.objectContaining({
      connectionConfig: {
        baseUrl: 'https://gateway.example.com/v1',
        authScheme: 'x-api-key',
        userAgent: null,
        strictModelCatalog: false,
      },
    }),
  )
})

it('cancel keeps the stored UA and calls no write API', async () => {
  await renderPage()
  await openEdit()
  await fill(input('#gateway-user-agent', modalBody()), 'draft-agent/9.0')
  await click(buttonByText('common.cancel', modal()))

  expect(mocks.update).not.toHaveBeenCalled()
  expect(mocks.userAgentSave).not.toHaveBeenCalled()
  expect(mocks.userAgentDelete).not.toHaveBeenCalled()
  await openEdit()
  expect(input('#gateway-user-agent', modalBody())?.value).toBe('gateway-agent/2.0')
})

it('keeps validation inline, never echoes secrets and does not save an invalid draft', async () => {
  mocks.list.mockResolvedValue([])
  await renderPage()
  await openCreate()

  await saveModal()
  expect(modalBody().textContent).toContain('gateway.required')
  expect(mocks.create).not.toHaveBeenCalled()

  await fill(input('#gateway-name'), 'Bad route')
  await chooseSelect(0, 'DeepSeek')
  await chooseSelect(1, 'main')
  await fill(input('#gateway-base-url'), 'http://user:pass@example.com/v1')
  expect(modalBody().textContent).toContain('gateway.invalidBaseUrl')
  await saveModal()

  expect(mocks.create).not.toHaveBeenCalled()
  expect(modalBody().textContent).not.toContain('sk-real')
})

it('creates without a model query, defaults to auto and passthrough, and follows the provider catalog', async () => {
  mocks.list.mockResolvedValue([])
  await renderPage()
  await openCreate()
  await fill(input('#gateway-name'), 'Default')
  await chooseSelect(0, 'DeepSeek')
  await chooseSelect(1, 'main')
  expect(document.body.querySelector('.ant-collapse-content-active')).toBeNull()
  expect(modalBody().querySelector('input[type="radio"]')).toBeNull()
  expect(modalBody().querySelector('#gateway-model-ids')).toBeNull()
  expect(modalBody().textContent).not.toContain('gateway.modelExposure')
  expect(modalBody().textContent).not.toContain('gateway.fetchModels')
  expect(modalBody().textContent).not.toContain('gateway.modelPreview')
  await saveModal()
  expect(mocks.create).toHaveBeenCalledWith('Default', 'provider-1', 'key-1', {
    baseUrl: null,
    authScheme: 'auto',
    userAgent: null,
    strictModelCatalog: false,
  })
  expect(mocks.modelCatalogPreview).not.toHaveBeenCalled()
})

it('shows soft hint when provider catalog is empty and allows opting into strictModelCatalog', async () => {
  mocks.list.mockResolvedValue([])
  mocks.getModelCatalog.mockResolvedValue({
    models: [],
    revision: 1,
    updatedAt: null,
  })
  await renderPage()
  await openCreate()
  await fill(input('#gateway-name'), 'Strict')
  await chooseSelect(0, 'DeepSeek')
  await chooseSelect(1, 'main')
  expect(modalBody().textContent).toContain('gateway.emptyCatalogSoftHint')
  expect(modalBody().textContent).toContain('gateway.manageCatalog')

  await click(modalBody().querySelector('.ant-collapse-header'))
  const strictSwitch = modalBody().querySelector<HTMLButtonElement>('#gateway-strict-catalog')
  expect(strictSwitch).not.toBeNull()
  await click(strictSwitch)
  await saveModal()
  expect(mocks.create).toHaveBeenCalledWith('Strict', 'provider-1', 'key-1', {
    baseUrl: null,
    authScheme: 'auto',
    userAgent: null,
    strictModelCatalog: true,
  })
})

it('surfaces provider model catalog load errors inline with retry and still allows saving', async () => {
  mocks.getModelCatalog.mockRejectedValue('offline')
  await renderPage()
  await openEdit()
  expect(modalBody().textContent).toContain('gateway.catalogLoadFailed')
  await chooseSelect(0, 'Relay')
  await chooseSelect(1, 'relay-main')
  await saveModal()
  expect(mocks.update).toHaveBeenCalledWith(
    gateway.sessionToken,
    expect.objectContaining({
      providerId: 'provider-2',
      apiKeyId: 'key-2',
    }),
  )
})

it('keeps an in-flight save attached to its editor until it finishes', async () => {
  let complete!: (value: Gateway) => void
  mocks.update.mockReturnValue(
    new Promise((resolve) => {
      complete = resolve
    }),
  )
  await renderPage()
  await openEdit()
  await saveModal()
  expect(buttonByText('common.cancel', modal()).disabled).toBe(true)
  expect(modal().querySelector('.ant-modal-close')).toBeNull()
  await act(async () => {
    complete(gateway)
  })
  await flush()
  expect(mocks.success).toHaveBeenCalledWith('gateway.saved')
})

it('locks draft fields while saving and restores them after a failure', async () => {
  let rejectSave!: (error: Error) => void
  mocks.update.mockReturnValue(
    new Promise((_resolve, reject) => {
      rejectSave = reject
    }),
  )
  await renderPage()
  await openEdit()
  await fill(input('#gateway-name', modalBody()), 'Renamed route')
  await saveModal()

  expect(input('#gateway-name', modalBody())!.disabled).toBe(true)
  expect(input('#gateway-base-url', modalBody())!.disabled).toBe(true)
  expect(buttonByText('resources.choose', modalBody()).disabled).toBe(true)
  expect(
    modalBody()
      .querySelector<HTMLElement>('.ant-select')!
      .classList.contains('ant-select-disabled'),
  ).toBe(true)
  expect(buttonByText('common.cancel', modal()).disabled).toBe(true)

  await act(async () => rejectSave(new Error('write failed')))
  await flush()

  expect(mocks.error).toHaveBeenCalledWith('Error: write failed')
  expect(input('#gateway-name', modalBody())!.disabled).toBe(false)
  expect(input('#gateway-name', modalBody())!.value).toBe('Renamed route')
  expect(
    modalBody()
      .querySelector<HTMLElement>('.ant-select')!
      .classList.contains('ant-select-disabled'),
  ).toBe(false)
  expect(buttonByText('common.cancel', modal()).disabled).toBe(false)
  expect(buttonByText('common.save', modal()).classList.contains('ant-btn-loading')).toBe(false)
  expect(mocks.list).toHaveBeenCalledTimes(1)
})

it('does not let a previous post-save reload unlock a newer pending save', async () => {
  let completeReload!: (value: Gateway[]) => void
  let completeSecondSave!: (value: Gateway) => void
  mocks.list.mockResolvedValueOnce([gateway]).mockReturnValueOnce(
    new Promise((resolve) => {
      completeReload = resolve
    }),
  )
  mocks.update.mockResolvedValueOnce(gateway)
  mocks.create.mockReturnValueOnce(
    new Promise((resolve) => {
      completeSecondSave = resolve
    }),
  )
  await renderPage()
  await openEdit()
  await saveModal()
  expect(mocks.list).toHaveBeenCalledTimes(2)
  await openCreate()
  await fill(input('#gateway-name', modalBody()), 'Second route')
  await chooseSelect(0, 'DeepSeek')
  await chooseSelect(1, 'main')
  await saveModal()
  expect(mocks.create).toHaveBeenCalledOnce()
  expect(buttonByText('common.cancel', modal()).disabled).toBe(true)
  await act(async () => completeReload([gateway]))
  await flush()
  expect(buttonByText('common.cancel', modal()).disabled).toBe(true)
  expect(modal().querySelector('.ant-modal-close')).toBeNull()
  expect(buttonByText('common.save', modal()).classList.contains('ant-btn-loading')).toBe(true)
  await act(async () => completeSecondSave(gateway))
  await flush()
  expect(mocks.success).toHaveBeenCalledTimes(2)
})

it.each(['success', 'failure'] as const)(
  'ignores an older post-save list %s after a newer save refresh',
  async (outcome) => {
    const newerGateway: Gateway = {
      ...gateway,
      sessionToken: 'session-newer-synthetic-only',
      displayName: 'Second route',
    }
    let settleOlder!: () => void
    const olderRead = new Promise<Gateway[]>((resolve, reject) => {
      settleOlder = () => {
        if (outcome === 'failure') reject(new Error('older-list-failure'))
        else resolve([gateway])
      }
    })
    mocks.list
      .mockResolvedValueOnce([gateway])
      .mockReturnValueOnce(olderRead)
      .mockResolvedValueOnce([gateway, newerGateway])
    mocks.update.mockResolvedValueOnce(gateway)
    mocks.create.mockResolvedValueOnce(newerGateway)
    await renderPage()
    await openEdit()
    await saveModal()
    await openCreate()
    await fill(input('#gateway-name', modalBody()), 'Second route')
    await chooseSelect(0, 'DeepSeek')
    await chooseSelect(1, 'main')
    await saveModal()
    expect(mocks.list).toHaveBeenCalledTimes(3)
    expect(container.textContent).toContain('Second route')
    await act(async () => settleOlder())
    await flush()
    expect(container.textContent).toContain('Second route')
    expect(container.textContent).not.toContain('older-list-failure')
    expect(mocks.success).toHaveBeenCalledTimes(2)
  },
)

it('shows the LAN entries and copies them when LAN access is enabled', async () => {
  mocks.settings.proxyListenScope = 'lan'
  mocks.lanAddresses.mockResolvedValue({
    port: 22345,
    scope: 'lan',
    addresses: [
      { ip: '192.168.1.10', url: 'http://192.168.1.10:22345', interface: 'en0' },
      { ip: '10.0.0.8', url: 'http://10.0.0.8:22345', interface: null },
    ],
  })
  await renderPage()

  const text = container.textContent ?? ''
  expect(text).toContain('http://192.168.1.10:22345')
  expect(text).toContain('http://10.0.0.8:22345')
  expect(text).toContain('en0')
  expect(text).not.toContain('gateway.lanOffHint')
  // The local address row stays exactly as before.
  expect(text).toContain('http://127.0.0.1:22345')

  const copyButtons = container.querySelectorAll('button[aria-label="gateway.copyLanAddress"]')
  expect(copyButtons.length).toBe(2)
  await click(copyButtons[0])
  expect(mocks.writeText).toHaveBeenCalledWith('http://192.168.1.10:22345')
})

it('shows an inline LAN access switch and keeps LAN entries hidden when only loopback is enabled', async () => {
  await renderPage()

  const text = container.textContent ?? ''
  expect(text).toContain('gateway.lanAccess')
  expect(text).toContain('gateway.lanLocalOnly')
  expect(container.querySelector('button[role="switch"][aria-label="gateway.lanAccess"]')).not.toBeNull()
  expect(container.querySelectorAll('button[aria-label="gateway.copyLanAddress"]').length).toBe(0)
  expect(text).toContain('http://127.0.0.1:22345')
})

it('explains a missing LAN address instead of rendering an empty list', async () => {
  mocks.settings.proxyListenScope = 'lan'
  mocks.lanAddresses.mockResolvedValue({ port: 22345, scope: 'lan', addresses: [] })
  await renderPage()

  expect(container.textContent).toContain('gateway.lanNoAddresses')
  expect(container.querySelectorAll('button[aria-label="gateway.copyLanAddress"]').length).toBe(0)
  expect(container.textContent).toContain('http://127.0.0.1:22345')
})

it('keeps the page usable when LAN discovery fails and retries inline', async () => {
  mocks.settings.proxyListenScope = 'lan'
  mocks.lanAddresses.mockRejectedValueOnce(new Error('discovery failed'))
  await renderPage()

  expect(container.textContent).toContain('gateway.lanLoadFailed')
  expect(container.textContent).toContain('http://127.0.0.1:22345')

  mocks.lanAddresses.mockResolvedValueOnce({
    port: 22345,
    scope: 'lan',
    addresses: [{ ip: '192.168.1.10', url: 'http://192.168.1.10:22345', interface: 'en0' }],
  })
  await click(buttonByText('common.retry'))
  expect(mocks.lanAddresses).toHaveBeenCalledTimes(2)
  expect(container.textContent).toContain('http://192.168.1.10:22345')
})

it('defaults authScheme to none for bilibili-translate on create without overriding manual or edit choices', async () => {
  const biliProvider = {
    id: 'provider-bili',
    name: 'Bilibili Translate',
    baseUrl: 'https://index-translate.bilibili.com/v1',
    presetId: 'bilibili-translate',
    requestHeaders: null,
    isActive: true,
  } as unknown as Provider
  const biliKey = {
    id: 'key-bili',
    providerId: 'provider-bili',
    alias: 'placeholder',
    value: 'not-needed',
    isActive: true,
    isExhausted: false,
  } as unknown as ApiKey

  mocks.providerList.mockResolvedValue([provider, relayProvider, biliProvider])
  mocks.apiKeyList.mockImplementation(async (providerId: string) => {
    if (providerId === 'provider-1') return [apiKey]
    if (providerId === 'provider-bili') return [biliKey]
    return [relayKey]
  })
  mocks.list.mockResolvedValue([gateway])
  await renderPage()

  // Fresh create selecting bilibili-translate defaults authScheme to none.
  await openCreate()
  await fill(input('#gateway-name', modalBody()), 'Bili Route')
  await chooseSelect(0, 'Bilibili Translate')
  await chooseSelect(1, 'placeholder')
  await saveModal()
  expect(mocks.create).toHaveBeenLastCalledWith('Bili Route', 'provider-bili', 'key-bili', {
    baseUrl: null,
    authScheme: 'none',
    userAgent: null,
    strictModelCatalog: false,
  })

  // Manual authScheme selection is preserved when switching to bilibili-translate.
  await openCreate()
  await fill(input('#gateway-name', modalBody()), 'Manual Auth')
  await click(modalBody().querySelector('.ant-collapse-header'))
  await chooseSelect(2, 'gateway.authBearer')
  await chooseSelect(0, 'Bilibili Translate')
  await chooseSelect(1, 'placeholder')
  await saveModal()
  expect(mocks.create).toHaveBeenLastCalledWith('Manual Auth', 'provider-bili', 'key-bili', {
    baseUrl: null,
    authScheme: 'bearer',
    userAgent: null,
    strictModelCatalog: false,
  })

  // Editing an existing gateway preserves its stored authScheme even when re-binding to bilibili-translate.
  await openEdit()
  await chooseSelect(0, 'Bilibili Translate')
  await chooseSelect(1, 'placeholder')
  await saveModal()
  expect(mocks.update).toHaveBeenLastCalledWith(gateway.sessionToken, {
    name: 'Work',
    providerId: 'provider-bili',
    apiKeyId: 'key-bili',
    connectionConfig: {
      baseUrl: 'https://gateway.example.com/v1',
      authScheme: 'x-api-key',
      userAgent: 'gateway-agent/2.0',
      strictModelCatalog: false,
    },
  })
})
