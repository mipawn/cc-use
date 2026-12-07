import { useCallback, useEffect, useRef, useState } from 'react'
import { Form, Input, Modal, Select, Typography } from 'antd'
import { useTranslation } from 'react-i18next'
import type {
  ApiKey,
  ClientKind,
  CreateApiKeyInput,
  Provider,
  QuerySchemeInfo,
  QueryTestResult,
  UpdateApiKeyInput,
} from '@shared/types'
import { getApi } from '../../api'
import { useAppMessage } from '../../hooks/useAppMessage'
import { effectiveQuery } from '../../utils/accountQuery'
import QuerySettingsSection, {
  type QueryScriptValue,
  type QuerySectionTestInput,
} from '../query/QuerySettingsSection'

const { Text } = Typography

const ALL_CLIENT_TYPES: ClientKind[] = ['claude_code', 'codex', 'claude_desktop', 'grok']

function recogniseScheme(script: string, schemes: QuerySchemeInfo[]): string {
  if (!script.trim()) return ''
  return schemes.find((scheme) => scheme.script === script)?.id ?? 'custom'
}

interface KeySimpleModalProps {
  open: boolean
  apiKey: ApiKey | null
  providers: Provider[]
  defaultProviderId?: string
  onClose: () => void
  onCreate: (input: CreateApiKeyInput) => Promise<ApiKey>
  onUpdate: (input: UpdateApiKeyInput) => Promise<ApiKey>
  onAfterSave?: (saved: ApiKey, previous?: ApiKey) => void
}

export default function KeySimpleModal({
  open,
  apiKey,
  providers,
  defaultProviderId,
  onClose,
  onCreate,
  onUpdate,
  onAfterSave,
}: KeySimpleModalProps) {
  const { t } = useTranslation()
  const message = useAppMessage()
  const [form] = Form.useForm()
  const [saving, setSaving] = useState(false)
  const [providerId, setProviderId] = useState<string>('')
  const [queryValue, setQueryValue] = useState<QueryScriptValue>({
    enabled: false,
    schemeId: '',
    script: '',
  })
  const [accessToken, setAccessToken] = useState('')
  const [accountUserId, setAccountUserId] = useState('')
  const [customUsageScript, setCustomUsageScript] = useState('')
  const [queryError, setQueryError] = useState<string | null>(null)
  const [schemes, setSchemes] = useState<QuerySchemeInfo[]>([])
  const schemesRef = useRef<QuerySchemeInfo[]>([])
  const touchedRef = useRef(false)

  useEffect(() => {
    schemesRef.current = schemes
  }, [schemes])

  useEffect(() => {
    if (!open) return
    let alive = true
    void getApi()
      .balance.schemes('key')
      .then((list) => {
        if (alive) setSchemes(list)
      })
      .catch(() => {
        if (alive) setSchemes([])
      })
    return () => {
      alive = false
    }
  }, [open])

  useEffect(() => {
    if (!open) return
    const nextProviderId = apiKey?.providerId ?? defaultProviderId ?? providers[0]?.id ?? ''
    setProviderId(nextProviderId)
    setQueryError(null)
    touchedRef.current = false
    if (apiKey) {
      form.setFieldsValue({
        providerId: apiKey.providerId,
        alias: apiKey.alias ?? '',
        value: apiKey.value,
      })
      const script = apiKey.usageScript ?? ''
      const eff = effectiveQuery(apiKey.queryConfig, apiKey.usageScript)
      const resolvedSchemeId = apiKey.queryConfig
        ? apiKey.queryConfig.schemeId
        : recogniseScheme(script, schemesRef.current)
      setQueryValue({
        enabled: eff?.enabled ?? false,
        schemeId: resolvedSchemeId,
        script,
      })
      setAccessToken(apiKey.accessToken ?? '')
      setAccountUserId(apiKey.accountUserId ?? '')
      setCustomUsageScript(
        apiKey.customUsageScript ?? (resolvedSchemeId === 'custom' ? script : ''),
      )
    } else {
      form.resetFields()
      form.setFieldsValue({ providerId: nextProviderId })
      const provider = providers.find((item) => item.id === nextProviderId)
      const defaultScript = provider?.defaultKeyConfig?.usageScript ?? ''
      const defaultConfig = provider?.defaultKeyConfig?.queryConfig
      const defaultSchemeId =
        defaultConfig?.schemeId ?? recogniseScheme(defaultScript, schemesRef.current)
      const resolvedDefaultScript =
        defaultScript ||
        (defaultSchemeId && defaultSchemeId !== 'custom'
          ? (schemesRef.current.find((item) => item.id === defaultSchemeId)?.script ?? '')
          : '')
      setQueryValue({
        enabled: defaultConfig?.enabled ?? false,
        schemeId: defaultSchemeId,
        script: resolvedDefaultScript,
      })
      setAccessToken('')
      setAccountUserId('')
      setCustomUsageScript(defaultSchemeId === 'custom' ? resolvedDefaultScript : '')
    }
  }, [open, apiKey, defaultProviderId, providers, form])

  useEffect(() => {
    if (!open || schemes.length === 0) return
    if (!apiKey || !apiKey.queryConfig) {
      if (queryValue.schemeId && queryValue.schemeId !== 'custom' && !queryValue.script.trim()) {
        const matched = schemes.find((item) => item.id === queryValue.schemeId)
        if (matched) {
          setQueryValue((prev) =>
            prev.schemeId === matched.id && !prev.script.trim()
              ? { ...prev, script: matched.script }
              : prev,
          )
        }
        return
      }
    }
    if (!open || !apiKey || apiKey.queryConfig || touchedRef.current) return
    const recognised = recogniseScheme(queryValue.script, schemes)
    if (recognised !== queryValue.schemeId) {
      setQueryValue((prev) => ({ ...prev, schemeId: recognised }))
    }
  }, [open, apiKey, queryValue.script, queryValue.schemeId, schemes])

  const selectedProvider = providers.find((item) => item.id === providerId)
  const keyScopeQuery = Boolean(selectedProvider)
  const draftKeyValue = Form.useWatch('value', form) as string | undefined
  const selectedScheme = schemes.find((scheme) => scheme.id === queryValue.schemeId)
  const needsAccessToken =
    selectedScheme?.credentialRequirements.includes('accessToken') ||
    queryValue.script.includes('{{accessToken}}')
  const needsUserId =
    selectedScheme?.credentialRequirements.includes('userId') ||
    queryValue.script.includes('{{userId}}')

  const handleDraftTest = useCallback(
    async (input: QuerySectionTestInput): Promise<QueryTestResult> => {
      return getApi().balance.testDraft({
        scope: 'key',
        baseUrl: selectedProvider?.baseUrl ?? '',
        httpProxy: selectedProvider?.httpProxy ?? undefined,
        script: input.script,
        apiKey: (draftKeyValue ?? apiKey?.value ?? '').trim(),
        ...(accessToken.trim() ? { accessToken: accessToken.trim() } : {}),
        ...(accountUserId.trim() ? { userId: accountUserId.trim() } : {}),
      })
    },
    [
      selectedProvider?.baseUrl,
      selectedProvider?.httpProxy,
      draftKeyValue,
      apiKey?.value,
      accessToken,
      accountUserId,
    ],
  )

  const handleOk = async () => {
    try {
      const values = await form.validateFields()
      setQueryError(null)
      const trimmedSchemeScript =
        queryValue.script.trim() ||
        (queryValue.schemeId && queryValue.schemeId !== 'custom'
          ? (schemes.find((item) => item.id === queryValue.schemeId)?.script.trim() ?? '')
          : '')
      const script = queryValue.enabled ? trimmedSchemeScript : trimmedSchemeScript
      if (keyScopeQuery && queryValue.enabled) {
        if (!script) {
          setQueryError(t('keys.queryScriptRequired'))
          return
        }
        try {
          await getApi().balance.checkScript(script, selectedProvider?.baseUrl ?? '')
        } catch (err) {
          setQueryError(String(err))
          return
        }
      }

      setSaving(true)
      const alias = (values.alias as string | undefined)?.trim() || undefined
      const value = (values.value as string).trim()
      const trimmedCustomScript =
        queryValue.schemeId === 'custom' ? script : customUsageScript.trim()
      const usageFields = keyScopeQuery
        ? {
            usageType: script ? ('custom' as const) : ('none' as const),
            usageScript: apiKey ? script : script || undefined,
            queryConfig: {
              enabled: queryValue.enabled,
              schemeId: queryValue.schemeId || 'custom',
            },
            accessToken: apiKey ? accessToken.trim() : accessToken.trim() || undefined,
            accountUserId: apiKey ? accountUserId.trim() : accountUserId.trim() || undefined,
            customUsageScript: apiKey
              ? trimmedCustomScript
              : trimmedCustomScript || undefined,
          }
        : {}

      if (apiKey) {
        const saved = await onUpdate({
          id: apiKey.id,
          alias,
          value,
          ...usageFields,
        })
        message.success(t('apiKeys.keyUpdated'))
        onAfterSave?.(saved, apiKey)
      } else {
        const saved = await onCreate({
          providerId: values.providerId,
          alias,
          value,
          types: ALL_CLIENT_TYPES,
          ...usageFields,
        })
        message.success(t('apiKeys.keyAdded'))
        onAfterSave?.(saved)
      }
      onClose()
    } catch (error) {
      if (error && typeof error === 'object' && 'errorFields' in error) return
      message.error(error instanceof Error ? error.message : String(error))
    } finally {
      setSaving(false)
    }
  }

  return (
    <Modal
      open={open}
      title={apiKey ? t('keysWorkspace.editKey') : t('keysWorkspace.addKey')}
      onCancel={() => {
        if (!saving) onClose()
      }}
      onOk={() => void handleOk()}
      confirmLoading={saving}
      okText={t('common.save')}
      cancelText={t('common.cancel')}
      width={560}
      destroyOnHidden
    >
      <Form form={form} layout='vertical'>
        <Form.Item
          name='providerId'
          label={t('gateway.provider')}
          rules={[{ required: true, message: t('profiles.providerRequired') }]}
        >
          <Select
            disabled={Boolean(apiKey || defaultProviderId)}
            options={providers.map((item) => ({ value: item.id, label: item.name }))}
            onChange={(nextId) => {
              setProviderId(nextId)
              const nextProvider = providers.find((item) => item.id === nextId)
              const defaultScript = nextProvider?.defaultKeyConfig?.usageScript ?? ''
              const defaultConfig = nextProvider?.defaultKeyConfig?.queryConfig
              const defaultSchemeId =
                defaultConfig?.schemeId ?? recogniseScheme(defaultScript, schemesRef.current)
              const resolvedScript =
                defaultScript ||
                (defaultSchemeId && defaultSchemeId !== 'custom'
                  ? (schemesRef.current.find((item) => item.id === defaultSchemeId)?.script ?? '')
                  : '')
              setQueryValue({
                enabled: defaultConfig?.enabled ?? false,
                schemeId: defaultSchemeId,
                script: resolvedScript,
              })
              setAccessToken('')
              setAccountUserId('')
              setCustomUsageScript(defaultSchemeId === 'custom' ? resolvedScript : '')
              setQueryError(null)
              touchedRef.current = false
            }}
          />
        </Form.Item>

        <Form.Item name='alias' label={t('apiKeys.alias')}>
          <Input placeholder={t('apiKeys.aliasPlaceholder')} maxLength={64} />
        </Form.Item>

        <Form.Item
          name='value'
          label={t('apiKeys.apiKey')}
          rules={[{ required: true, message: t('apiKeys.enterApiKey') }]}
        >
          <Input.Password placeholder={t('apiKeys.apiKeyPlaceholder')} autoComplete='off' />
        </Form.Item>

        {keyScopeQuery && (
          <div style={{ marginTop: 12 }}>
            <QuerySettingsSection
              scope='key'
              value={queryValue}
              onChange={(next) => {
                touchedRef.current = true
                setQueryError(null)
                setQueryValue(next)
              }}
              customScript={customUsageScript}
              onCustomScriptChange={setCustomUsageScript}
              testVisible={Boolean(
                (draftKeyValue ?? apiKey?.value ?? '').trim() ||
                  (needsAccessToken && accessToken.trim()),
              )}
              onDraftTest={handleDraftTest}
            />
            {needsAccessToken && (
              <Form.Item
                label={t('querySchemes.credentialAccessToken')}
                style={{ marginTop: 12, marginBottom: 8 }}
              >
                <Input.Password
                  value={accessToken}
                  onChange={(event) => setAccessToken(event.target.value)}
                  placeholder={t('providers.tokenPlaceholder')}
                  autoComplete='off'
                />
              </Form.Item>
            )}
            {needsUserId && (
              <Form.Item
                label={t('querySchemes.credentialUserId')}
                style={{ marginBottom: 8 }}
              >
                <Input
                  value={accountUserId}
                  onChange={(event) => setAccountUserId(event.target.value)}
                  placeholder={t('providers.userIdPlaceholder')}
                />
              </Form.Item>
            )}
            {queryError && (
              <Text type='danger' style={{ display: 'block', marginTop: 6, fontSize: 12 }}>
                {queryError}
              </Text>
            )}
          </div>
        )}
      </Form>
    </Modal>
  )
}
