// @vitest-environment jsdom
import { act } from 'react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createRoot, type Root } from 'react-dom/client'
import { ConfigProvider } from 'antd'
import { StyleProvider } from '@ant-design/cssinjs'
import type { Provider, ProviderPreset, QuerySchemeInfo, ApiKey, ClientKind } from '@shared/types'
import ProviderModal from './ProviderModal'
;(
  globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const presets = vi.fn()
const queryModelsDev = vi.fn()
const saveModelsDevProvider = vi.fn()
const checkScript = vi.fn()
const iconList = vi.fn()
const iconDelete = vi.fn()
const schemes = vi.fn()
const testDraft = vi.fn()

vi.mock('../../api', () => ({
  getApi: () => ({
    provider: { presets, queryModelsDev, saveModelsDevProvider },
    icon: {
      upload: async () => '',
      list: iconList,
      read: async () => 'data:image/png;base64,aWNvbg==',
      delete: iconDelete,
    },
    balance: { checkScript, schemes, testDraft },
  }),
}))
vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, values?: { names?: string }) =>
      values?.names ? `${key}: ${values.names}` : key,
    i18n: { language: 'zh' },
  }),
}))
vi.mock('../../hooks/useAppMessage', () => ({
  useAppMessage: () => ({ success: vi.fn(), error: vi.fn(), warning: vi.fn(), info: vi.fn() }),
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

const DEEPSEEK_SCRIPT = `({
  request: { url: "https://api.deepseek.com/user/balance", method: "GET",
             headers: { Authorization: "Bearer {{apiKey}}" } },
  extractor: function (response) { return { remaining: response.balance } }
})`

const NEWAPI_SCRIPT = `({
  request: { url: "{{baseUrl}}/api/user/self", method: "GET",
             headers: { Authorization: "{{accessToken}}", "New-Api-User": "{{userId}}" } },
  extractor: function (response) { return { remaining: response.data.quota / 500000 } }
})`

/** The account schemes the section picks from; scripts are the saved truth. */
const accountSchemes: QuerySchemeInfo[] = [
  {
    id: 'deepseek-account',
    scope: 'account',
    labelKey: 'querySchemes.deepseekAccount',
    descriptionKey: 'querySchemes.deepseekAccountDescription',
    credentialRequirements: ['apiKey'],
    supportsWindows: false,
    script: DEEPSEEK_SCRIPT,
  },
  {
    id: 'newapi-account',
    scope: 'account',
    labelKey: 'querySchemes.newApiAccount',
    descriptionKey: 'querySchemes.newApiAccountDescription',
    credentialRequirements: ['accessToken', 'userId'],
    supportsWindows: false,
    script: NEWAPI_SCRIPT,
  },
]

const deepseek: ProviderPreset = {
  id: 'deepseek',
  defaultName: 'deepseek',
  baseUrl: 'https://api.deepseek.com',
  icon: 'deepseek',
  requiresSiteAddress: false,
  needsAccountCredential: false,
  queryScope: 'account',
  walletBalanceType: 'deepseek',
  walletBalanceUrl: 'https://api.deepseek.com/user/balance',
  walletBalanceHeaders: '{"Authorization": "Bearer {key}"}',
  usageType: 'none',
  usageUrl: null,
  usageHeaders: null,
  walletBalanceScript: DEEPSEEK_SCRIPT,
  requestAdapter: 'none',
  defaultKeyConfig: {
    types: ['claude_code', 'codex'],
    clientConfigs: { claude_code: { baseUrl: 'https://api.deepseek.com/anthropic' } },
    modelMapping: '{"haiku":"deepseek-v4-flash"}',
  },
}

const custom: ProviderPreset = {
  id: 'custom',
  defaultName: '',
  baseUrl: '',
  icon: 'custom',
  requiresSiteAddress: false,
  needsAccountCredential: false,
  queryScope: 'account',
  walletBalanceType: 'none',
  walletBalanceUrl: null,
  walletBalanceHeaders: null,
  usageType: 'none',
  usageUrl: null,
  usageHeaders: null,
  walletBalanceScript: null,
  requestAdapter: 'none',
  defaultKeyConfig: { types: ['claude_code'] },
}

const newapi: ProviderPreset = {
  id: 'newapi',
  defaultName: '',
  baseUrl: '',
  icon: 'newapi',
  requiresSiteAddress: true,
  needsAccountCredential: true,
  queryScope: 'account',
  walletBalanceType: 'newapi',
  walletBalanceUrl: '{baseUrl}/api/user/self',
  walletBalanceHeaders: '{"Authorization": "{token}", "New-Api-User": "{userId}"}',
  usageType: 'none',
  usageUrl: null,
  usageHeaders: null,
  walletBalanceScript: NEWAPI_SCRIPT,
  requestAdapter: 'none',
  defaultKeyConfig: { types: ['claude_code'] },
}

let mounted: { root: Root; container: HTMLElement } | null = null

beforeEach(() => {
  iconList.mockReset()
  iconList.mockResolvedValue({ uploaded: [] })
  iconDelete.mockReset()
  iconDelete.mockResolvedValue({ deleted: true, usedBy: [] })
  presets.mockReset()
  queryModelsDev.mockReset()
  queryModelsDev.mockResolvedValue({
    providers: [],
    models: [],
    totalModels: 0,
    fetchedAt: '2026-12-04T00:00:00Z',
    fromCache: true,
  })
  saveModelsDevProvider.mockReset()
  saveModelsDevProvider.mockResolvedValue(null)
  checkScript.mockReset()
  checkScript.mockResolvedValue({ url: 'https://relay.example.com', method: 'GET', headers: {} })
  presets.mockResolvedValue([custom, deepseek])
  schemes.mockReset()
  schemes.mockResolvedValue(accountSchemes)
  testDraft.mockReset()
  testDraft.mockResolvedValue({
    scope: 'account',
    usage: { remaining: 10, unit: 'USD', isUnlimited: false },
    isValid: true,
    invalidMessage: null,
    error: null,
  })
})

afterEach(async () => {
  if (mounted) {
    await act(async () => {
      mounted!.root.unmount()
    })
    mounted!.container.remove()
    mounted = null
  }
  document.body.innerHTML = ''
})

/** antd form controls carry the field name as their element id. */
function fieldValue(name: string): string | undefined {
  return document.body.querySelector<HTMLInputElement>(`input#${name}`)?.value
}

/** The request-header editor in advanced settings, after the query block. */
function headersEditor(): HTMLTextAreaElement {
  return document.body.querySelectorAll<HTMLTextAreaElement>('textarea[class*="queryEditor"]')[0]!
}

async function render(
  provider: Provider | null,
  onSave = vi.fn(),
  options: { apiKeys?: ApiKey[]; defaultClientKind?: ClientKind } = {},
) {
  const container = document.createElement('div')
  document.body.appendChild(container)
  const root = createRoot(container)
  mounted = { root, container }
  await act(async () => {
    root.render(
      <StyleProvider layer>
        <ConfigProvider>
          <ProviderModal open provider={provider} {...options} onClose={() => {}} onSave={onSave} />
        </ConfigProvider>
      </StyleProvider>,
    )
  })
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
  await settle()
  return onSave
}

/** The scheme catalogue arrives and recognition has been applied. */
async function settle() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
}

async function clickPreset(index: number) {
  const chips = document.body.querySelectorAll('[class*="presetChip"]')
  await act(async () => {
    ;(chips[index] as HTMLElement).click()
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
  await settle()
}

function scriptEditor(): HTMLTextAreaElement | undefined {
  const node = document.body.querySelector<HTMLTextAreaElement>(
    'textarea[aria-label="querySchemes.customScriptLabel"]',
  )
  return node ?? undefined
}

async function typeInto(element: HTMLInputElement | HTMLTextAreaElement, text: string) {
  // React tracks the previous value on the node, so a plain assignment is
  // swallowed; going through the native setter is what makes the change land.
  const prototype =
    element instanceof HTMLTextAreaElement
      ? HTMLTextAreaElement.prototype
      : HTMLInputElement.prototype
  const setter = Object.getOwnPropertyDescriptor(prototype, 'value')?.set
  await act(async () => {
    setter?.call(element, text)
    element.dispatchEvent(new Event('input', { bubbles: true }))
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
  await settle()
}

/** A new provider cannot be saved without these. */
async function fillRequiredFields() {
  await typeInto(document.body.querySelector<HTMLInputElement>('input#name')!, 'relay')
  await typeInto(
    document.body.querySelector<HTMLInputElement>('input#baseUrl')!,
    'https://relay.example.com',
  )
}

async function submit() {
  const ok = Array.from(document.body.querySelectorAll('button')).find(
    (button) => button.textContent === 'common.confirm',
  )
  expect(ok).toBeDefined()
  await act(async () => {
    ok!.click()
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
  await settle()
}

function providerFixture(overrides: Partial<Provider> = {}): Provider {
  return {
    id: 'provider-1',
    name: 'my gateway',
    baseUrl: 'https://custom.example.com',
    httpProxy: null,
    website: null,
    remark: null,
    token: null,
    icon: 'newapi',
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
    presetId: 'newapi',
    defaultKeyConfig: { types: ['claude_code'] },
    requestAdapter: 'none',
    responsesRectifier: true,
    walletBalanceScript: null,
    requestHeaders: null,
    queryConfig: null,
    queryScope: 'account',
    ...overrides,
  }
}

function iconDeleteDialog(): HTMLElement {
  return [...document.body.querySelectorAll<HTMLElement>('[role="dialog"]')].find((dialog) =>
    dialog.textContent?.includes('providers.deleteIconConfirm'),
  )!
}

async function beginIconDelete(filename: string) {
  const button = document.body.querySelector<HTMLButtonElement>(
    `button[aria-label="providers.deleteIcon: ${filename}"]`,
  )
  expect(button).not.toBeNull()
  await act(async () => button!.click())
}

async function confirmIconDelete() {
  const button = [...iconDeleteDialog().querySelectorAll('button')].find(
    (item) => item.textContent === 'common.delete',
  )!
  await act(async () => button.click())
}

it('offers deletion only for uploaded icons and cancel keeps the draft and file', async () => {
  iconList.mockResolvedValue({ uploaded: ['cancel-upload.png'] })
  await render(null)
  expect(
    document.body.querySelectorAll('button[aria-label^="providers.deleteIcon:"]'),
  ).toHaveLength(1)
  await act(async () =>
    document.body.querySelector<HTMLButtonElement>('[aria-label="cancel-upload.png"]')!.click(),
  )
  await beginIconDelete('cancel-upload.png')
  expect(iconDeleteDialog().textContent).toContain('providers.deleteIconIrreversible')
  const cancel = [...iconDeleteDialog().querySelectorAll('button')].find(
    (item) => item.textContent === 'common.cancel',
  )!
  await act(async () => cancel.click())
  expect(iconDelete).not.toHaveBeenCalled()
  expect(
    document.body.querySelector('[aria-label="cancel-upload.png"]')?.getAttribute('aria-pressed'),
  ).toBe('true')
})

it('deletes only after confirmation and clears a selected unsaved icon draft', async () => {
  iconList.mockResolvedValue({ uploaded: ['delete-draft.png', 'keep-upload.png'] })
  const onSave = await render(null)
  await fillRequiredFields()
  await act(async () =>
    document.body.querySelector<HTMLButtonElement>('[aria-label="delete-draft.png"]')!.click(),
  )
  await beginIconDelete('delete-draft.png')
  expect(iconDelete).not.toHaveBeenCalled()
  await confirmIconDelete()
  expect(iconDelete).toHaveBeenCalledExactlyOnceWith('delete-draft.png')
  expect(document.body.querySelector('[aria-label="delete-draft.png"]')).toBeNull()
  expect(document.body.querySelector('[aria-label="keep-upload.png"]')).not.toBeNull()
  await submit()
  expect(onSave.mock.calls[0][0].icon).toBeUndefined()
})

it('keeps the selected icon and names providers when the backend refuses an in-use file', async () => {
  iconList.mockResolvedValue({ uploaded: ['in-use.png'] })
  iconDelete.mockResolvedValue({
    deleted: false,
    usedBy: [{ id: 'provider-1', name: 'Live provider' }],
  })
  await render(providerFixture({ icon: 'in-use.png' }))
  await beginIconDelete('in-use.png')
  await confirmIconDelete()
  expect(iconDeleteDialog().textContent).toContain('providers.iconInUseHint')
  expect(iconDeleteDialog().textContent).toContain('Live provider')
  expect(
    document.body.querySelector('[aria-label="in-use.png"]')?.getAttribute('aria-pressed'),
  ).toBe('true')
  expect(iconDeleteDialog().querySelector('button.ant-btn-primary')?.hasAttribute('disabled')).toBe(
    true,
  )
})

it('keeps the file and selected draft visible when deletion fails', async () => {
  iconList.mockResolvedValue({ uploaded: ['failed-delete.png'] })
  iconDelete.mockRejectedValue(new Error('disk unavailable'))
  await render(providerFixture({ icon: 'failed-delete.png' }))
  await beginIconDelete('failed-delete.png')
  await confirmIconDelete()
  expect(iconDeleteDialog().textContent).toContain('providers.iconDeleteFailed')
  expect(
    document.body.querySelector('[aria-label="failed-delete.png"]')?.getAttribute('aria-pressed'),
  ).toBe('true')
})

it('ignores a list reply that arrives after successful deletion', async () => {
  let resolve!: (value: { uploaded: string[] }) => void
  iconList.mockReturnValue(
    new Promise<{ uploaded: string[] }>((done) => {
      resolve = done
    }),
  )
  await render(providerFixture({ icon: 'file:///old/library/late-list.png' }))
  await beginIconDelete('late-list.png')
  await confirmIconDelete()
  await act(async () => resolve({ uploaded: ['late-list.png'] }))
  expect(document.body.querySelector('[aria-label="late-list.png"]')).toBeNull()
})

it('offers the catalogue on a new provider', async () => {
  await render(null)
  expect(presets).toHaveBeenCalled()
  // Presets are offered by name, not by vendor logo: a preset picks a
  // template, so a brand mark would promise the wrong thing.
  const chips = Array.from(document.body.querySelectorAll('[class*="presetChip"]'))
  expect(chips.map((chip) => chip.textContent)).toEqual(['custom', 'deepseek'])
  // The icon picker below is a separate control and keeps its logos.
  expect(document.body.querySelectorAll('[class*="iconItem"]').length).toBe(4 + 1)
})

it('never renders account-level balance query controls and shows key-scope hint', async () => {
  await render(null)

  expect(document.body.textContent).toContain('providers.keyScopeQueryHint')
  expect(document.body.querySelector('[role="switch"]')).toBeNull()
  expect(document.body.querySelector('input[aria-label="querySchemes.schemeSelectLabel"]')).toBeNull()
  expect(document.body.querySelector('input#token')).toBeNull()
  expect(document.body.querySelector('input#walletBalanceUserId')).toBeNull()
  expect(scriptEditor()).toBeUndefined()
})

it('resets the address when a template that has none of its own is chosen', async () => {
  presets.mockResolvedValue([custom, deepseek, newapi])
  await render(null)

  await clickPreset(1) // deepseek fills its own address
  expect(fieldValue('baseUrl')).toBe('https://api.deepseek.com')

  // New API's site belongs to the user, so its template carries none. Leaving
  // DeepSeek's address standing would point the provider at a service it is not.
  await clickPreset(2)
  expect(fieldValue('baseUrl')).toBe('')
  expect(fieldValue('name')).toBe('')
})

it('carries the request headers it was given', async () => {
  const onSave = await render(providerFixture())

  await typeInto(headersEditor(), '{"X-Relay": "cc-use"}')
  await submit()

  expect(onSave.mock.calls[0][0].requestHeaders).toBe('{"X-Relay": "cc-use"}')
})

it('shows the stored headers pretty-printed, and clears them when emptied', async () => {
  const onSave = await render(
    providerFixture({ requestHeaders: '{"X-Relay":"cc-use","X-Tenant":"acme"}' }),
  )

  expect(headersEditor().value).toBe('{\n  "X-Relay": "cc-use",\n  "X-Tenant": "acme"\n}')

  await typeInto(headersEditor(), '')
  await submit()

  expect(onSave.mock.calls[0][0].requestHeaders).toBeUndefined()
})

it('shows nothing — rather than a broken path — when no mark was chosen', async () => {
  // `custom` is what the blank template stores, and it means "unset".
  await render(providerFixture({ icon: 'custom', presetId: 'custom' }))

  expect(document.body.querySelector('img[src="file://custom"]')).toBeNull()
  expect(document.body.querySelectorAll('[class*="iconItemActive"]').length).toBe(0)
})

it('reuses an uploaded icon from the local library', async () => {
  iconList.mockResolvedValue({ uploaded: ['saved-logo.png'] })
  const onSave = await render(providerFixture())
  const icon = document.body.querySelector<HTMLButtonElement>('button[aria-label="saved-logo.png"]')
  expect(icon?.querySelector('img')?.getAttribute('src')).toBe('data:image/png;base64,aWNvbg==')
  await act(async () => {
    icon!.click()
  })
  await submit()
  expect(onSave.mock.calls[0][0].icon).toBe('saved-logo.png')
})

it('does not submit provider balance query script or call checkScript on save', async () => {
  const onSave = await render(
    providerFixture({
      queryScope: 'key',
      walletBalanceScript: '({})',
      queryConfig: { enabled: true, schemeId: 'custom' },
    }),
  )

  expect(document.body.textContent).toContain('providers.keyScopeQueryHint')
  expect(document.body.querySelector('[role="switch"]')).toBeNull()
  await submit()

  const saved = onSave.mock.calls[0][0]
  expect(saved.walletBalanceScript).toBeUndefined()
  expect(saved.queryConfig).toBeUndefined()
  expect(saved.walletBalanceType).toBe('none')
  expect(checkScript).not.toHaveBeenCalled()
})

it('does not offer Responses rectification for a new generic provider and saves it off', async () => {
  const onSave = await render(null)
  expect(document.body.querySelector('#responsesRectifier')).toBeNull()
  await fillRequiredFields()
  await submit()
  expect(onSave.mock.calls[0][0].responsesRectifier).toBe(false)
})

it('only enables a contextual Codex provider after an explicit advanced-setting choice', async () => {
  const onSave = await render(null, vi.fn(), { defaultClientKind: 'codex' })
  const checkbox = document.body.querySelector<HTMLInputElement>('#responsesRectifier')!
  expect(checkbox).not.toBeNull()
  expect(checkbox.checked).toBe(false)
  expect(checkbox.closest('.ant-collapse')).not.toBeNull()
  expect(document.body.querySelector('.ant-collapse-header')?.getAttribute('aria-expanded')).toBe(
    'false',
  )
  await fillRequiredFields()
  await act(async () => {
    document.body.querySelector<HTMLElement>('.ant-collapse-header')!.click()
  })
  await act(async () => checkbox.click())
  await submit()
  expect(onSave.mock.calls[0][0].responsesRectifier).toBe(true)
})

it('does not auto-enable Responses rectification after choosing a Codex-capable template', async () => {
  const onSave = await render(null)
  await clickPreset(1)
  const checkbox = document.body.querySelector<HTMLInputElement>('#responsesRectifier')!
  expect(checkbox).not.toBeNull()
  expect(checkbox.checked).toBe(false)
  await submit()
  expect(onSave.mock.calls[0][0].responsesRectifier).toBe(false)
})

it.each([true, false])(
  'loads and preserves a saved Codex rectifier choice: %s',
  async (enabled) => {
    const provider = providerFixture({ responsesRectifier: enabled })
    const onSave = await render(provider, vi.fn(), {
      apiKeys: [{ id: 'codex-key', providerId: provider.id, types: ['codex'] } as ApiKey],
    })
    const checkbox = document.body.querySelector<HTMLInputElement>('#responsesRectifier')!
    expect(checkbox).not.toBeNull()
    expect(checkbox.checked).toBe(enabled)
    await submit()
    expect(onSave.mock.calls[0][0].responsesRectifier).toBe(enabled)
  },
)

it("keeps a hidden saved choice untouched and ignores another provider's Codex key", async () => {
  const onSave = await render(providerFixture({ responsesRectifier: true }), vi.fn(), {
    apiKeys: [{ id: 'other-key', providerId: 'other-provider', types: ['codex'] } as ApiKey],
  })
  expect(document.body.querySelector('#responsesRectifier')).toBeNull()
  await submit()
  expect(onSave.mock.calls[0][0].responsesRectifier).toBeUndefined()
})

it('loads and persists the optional models.dev reference source in ProviderModal', async () => {
  queryModelsDev.mockResolvedValue({
    providers: [
      { id: 'anthropic', name: 'Anthropic', modelCount: 16 },
      { id: 'openai', name: 'OpenAI', modelCount: 43 },
    ],
    recommendedProviderId: 'anthropic',
    savedProviderId: 'anthropic',
    models: [],
    totalModels: 0,
    fetchedAt: '2026-12-04T00:00:00Z',
    fromCache: true,
  })
  saveModelsDevProvider.mockResolvedValue('openai')
  const provider = providerFixture({ id: 'prov-dev' })
  await render(provider)

  const combo = document.body.querySelector('[aria-label="providers.modelsDevSource"]')!
  expect(combo).not.toBeNull()

  await act(async () => {
    combo.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'ArrowDown', keyCode: 40, bubbles: true }),
    )
    await new Promise((resolve) => setTimeout(resolve, 0))
  })

  const openaiOption = Array.from(
    document.body.querySelectorAll<HTMLElement>('.ant-select-item-option'),
  ).find((el) => el.textContent?.includes('OpenAI (openai)'))
  expect(openaiOption).toBeDefined()
  await act(async () => openaiOption!.click())

  await submit()
  expect(saveModelsDevProvider).toHaveBeenCalledWith('prov-dev', 'openai')
})
