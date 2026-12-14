import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Alert, Button, Modal, Spin, Tag, Typography } from 'antd'
import { CloudDownloadOutlined, ThunderboltOutlined } from '@ant-design/icons'
import { useTranslation } from 'react-i18next'
import SimpleBar from 'simplebar-react'
import type {
  ApiKey,
  ClientModel,
  GatewayConnectionConfig,
  Provider,
  ProviderModelCatalog,
  ProviderModelQueryConfig,
} from '@shared/types'
import { getApi } from '../../api'
import { useModelCatalogQuery } from '../../hooks/useModelCatalogQuery'
import { useProviderModelCatalogStore } from '../../stores/providerModelCatalogStore'
import { useAppMessage } from '../../hooks/useAppMessage'
import { EMPTY_MODEL_MAPPING } from '../../utils/modelMapping'
import ModelCatalogManager from '../keys/ModelCatalogManager'
import type { ModelEditorActions } from '../keys/ModelEditorView'
import ProviderModelImportModal from './ProviderModelImportModal'
import styles from './ProviderModelModal.module.css'

interface Props {
  provider: Provider
  apiKeys: ApiKey[]
  onClose?: () => void
  embedded?: boolean
}

export default function ProviderModelModal({
  provider,
  apiKeys,
  onClose,
  embedded = false,
}: Props) {
  const { t } = useTranslation()
  const message = useAppMessage()
  const { fetchCatalog, saveCatalog, setQueryConfig: syncStoreQueryConfig } =
    useProviderModelCatalogStore()
  const [snapshot, setSnapshot] = useState<ProviderModelCatalog | null>(null)
  const [draftModels, setDraftModels] = useState<ClientModel[]>([])
  const [importOpen, setImportOpen] = useState(false)
  const [readError, setReadError] = useState<string | null>(null)
  const [saveError, setSaveError] = useState<string | null>(null)
  const [reading, setReading] = useState(true)
  const [saving, setSaving] = useState(false)
  const [enrichingAll, setEnrichingAll] = useState(false)
  const [loadVersion, setLoadVersion] = useState(0)
  const [actions, setActions] = useState<ModelEditorActions | null>(null)
  const actionsRef = useRef(actions)
  actionsRef.current = actions
  const activeContextRef = useRef('')
  activeContextRef.current = `${provider.id}:${loadVersion}`
  const mountedRef = useRef(true)
  useEffect(() => {
    mountedRef.current = true
    return () => {
      mountedRef.current = false
    }
  }, [])
  const [apiKeyId, setApiKeyId] = useState<string | undefined>(
    apiKeys.length === 1 ? apiKeys[0].id : undefined,
  )
  const [baseUrl, setBaseUrl] = useState('')
  const [authScheme, setAuthScheme] = useState<GatewayConnectionConfig['authScheme']>('bearer')
  const hydratedProviderRef = useRef<string | null>(null)
  const connectionTouchedRef = useRef(false)
  const pendingConfigApiKeyIdRef = useRef<string | null>(null)
  const apiKeysRef = useRef(apiKeys)
  apiKeysRef.current = apiKeys

  const selectedKey = apiKeys.find((key) => key.id === apiKeyId)
  const validUrl =
    !baseUrl.trim() ||
    (() => {
      try {
        const url = new URL(baseUrl.trim())
        return (
          ['http:', 'https:'].includes(url.protocol) &&
          Boolean(url.host) &&
          !url.username &&
          !url.password &&
          !url.search &&
          !url.hash
        )
      } catch {
        return false
      }
    })()

  const queryConnectionConfig = useMemo<GatewayConnectionConfig>(
    () => ({ baseUrl: baseUrl.trim() || null, authScheme }),
    [baseUrl, authScheme],
  )
  const query = useModelCatalogQuery({
    provider,
    providerId: provider.id,
    apiKeyId,
    keyValue: selectedKey?.value ?? '',
    connectionConfig: queryConnectionConfig,
    enabled: validUrl,
  })
  const validUa = !/[\r\n]/u.test(query.userAgent)
  const setQueryUserAgentRef = useRef(query.setUserAgent)
  setQueryUserAgentRef.current = query.setUserAgent

  useEffect(() => {
    hydratedProviderRef.current = null
    connectionTouchedRef.current = false
    pendingConfigApiKeyIdRef.current = null
    setImportOpen(false)
    setBaseUrl('')
    setAuthScheme('bearer')
    setQueryUserAgentRef.current('')
    setApiKeyId(apiKeysRef.current.length === 1 ? apiKeysRef.current[0].id : undefined)
  }, [provider.id])

  useEffect(() => {
    if (connectionTouchedRef.current) return
    const pendingKeyId = pendingConfigApiKeyIdRef.current
    if (pendingKeyId) {
      if (apiKeys.some((item) => item.id === pendingKeyId)) {
        pendingConfigApiKeyIdRef.current = null
        setApiKeyId(pendingKeyId)
      }
      return
    }
    if (apiKeyId === undefined && apiKeys.length === 1) {
      setApiKeyId(apiKeys[0].id)
    }
  }, [apiKeys, apiKeyId, provider.id])

  useEffect(() => {
    let alive = true
    setReading(true)
    setReadError(null)
    void fetchCatalog(provider.id)
      .then(
        (catalog) => {
          if (alive) {
            const latest = useProviderModelCatalogStore.getState().catalogs[provider.id]
            const resolved = latest && latest.revision > catalog.revision ? latest : catalog
            setSnapshot(resolved)
            setDraftModels(resolved.models)
            if (!connectionTouchedRef.current && hydratedProviderRef.current !== provider.id) {
              hydratedProviderRef.current = provider.id
              const cfg = resolved.queryConfig
              if (cfg) {
                if (cfg.apiKeyId) {
                  if (apiKeysRef.current.some((item) => item.id === cfg.apiKeyId)) {
                    pendingConfigApiKeyIdRef.current = null
                    setApiKeyId(cfg.apiKeyId)
                  } else {
                    pendingConfigApiKeyIdRef.current = cfg.apiKeyId
                  }
                }
                setBaseUrl(cfg.baseUrl ?? '')
                setAuthScheme(cfg.authScheme || 'bearer')
                setQueryUserAgentRef.current(cfg.userAgent ?? '')
              } else {
                setQueryUserAgentRef.current('')
              }
            }
          }
        },
        (error: unknown) => {
          if (alive) setReadError(String(error))
        },
      )
      .finally(() => {
        if (alive) setReading(false)
      })
    return () => {
      alive = false
    }
  }, [fetchCatalog, provider.id, loadVersion])

  const enrichManualModel = useCallback(
    async (model: ClientModel): Promise<ClientModel> => {
      const enrichFn = getApi().provider.enrichModels
      if (!enrichFn) return model
      const res = await enrichFn({ providerId: provider.id, models: [model] })
      return res.models[0] ?? model
    },
    [provider.id],
  )

  const handleBatchEnrich = async () => {
    const enrichFn = getApi().provider.enrichModels
    if (!enrichFn || enrichingAll || draftModels.length === 0) return
    const requestContext = `${provider.id}:${loadVersion}`
    const snapshotBefore = new Map(draftModels.map((item) => [item.id, item]))
    setEnrichingAll(true)
    try {
      const res = await enrichFn({ providerId: provider.id, models: draftModels })
      if (!mountedRef.current || activeContextRef.current !== requestContext) return
      let updatedCount = 0
      for (const enriched of res.models) {
        const prev = snapshotBefore.get(enriched.id)
        if (!prev) continue
        const changed =
          ((!prev.displayName.trim() || prev.displayName.trim() === prev.id) &&
            Boolean(enriched.displayName.trim()) &&
            enriched.displayName.trim() !== prev.displayName.trim()) ||
          (!prev.contextWindow && Boolean(enriched.contextWindow)) ||
          (!prev.maxOutputTokens && Boolean(enriched.maxOutputTokens)) ||
          (prev.supportsImage === undefined && enriched.supportsImage !== undefined) ||
          (prev.supportsReasoning === undefined && enriched.supportsReasoning !== undefined) ||
          (prev.supportsReasoning !== false &&
            !prev.reasoningEfforts?.length &&
            Boolean(enriched.reasoningEfforts?.length))
        if (changed) updatedCount += 1
      }
      if (updatedCount > 0) {
        actionsRef.current?.mergeEnrichedModels?.(res.models)
        message.success(t('keys.batchEnrichSuccess', { count: updatedCount }))
      } else {
        message.info(t('keys.batchEnrichNoChange'))
      }
    } catch (error) {
      if (mountedRef.current && activeContextRef.current === requestContext) {
        message.error(String(error))
      }
    } finally {
      if (mountedRef.current && activeContextRef.current === requestContext) {
        setEnrichingAll(false)
      }
    }
  }

  const save = async (models: ProviderModelCatalog['models']) => {
    if (!snapshot || reading || saving) return
    setSaving(true)
    setSaveError(null)
    try {
      const saved = await saveCatalog(provider.id, models, snapshot.revision)
      const saveQueryConfig = getApi().provider.saveModelCatalogQueryConfig
      if (saveQueryConfig) {
        const nextConfig: ProviderModelQueryConfig = {
          apiKeyId: apiKeyId ?? null,
          baseUrl: baseUrl.trim() || null,
          authScheme,
          userAgent: query.userAgent.trim() || null,
        }
        const savedConfig = await saveQueryConfig(provider.id, nextConfig)
        setSnapshot({ ...saved, queryConfig: savedConfig })
        setDraftModels(saved.models)
        syncStoreQueryConfig(provider.id, savedConfig)
      } else {
        setSnapshot(saved)
        setDraftModels(saved.models)
      }
      message.success(t('keys.catalogSaved'))
      if (!embedded) onClose?.()
    } catch (error) {
      setSaveError(String(error))
    } finally {
      setSaving(false)
    }
  }

  const handleFetchFromProvider = () => {
    const nextConfig: ProviderModelQueryConfig = {
      apiKeyId: apiKeyId ?? null,
      baseUrl: baseUrl.trim() || null,
      authScheme,
      userAgent: query.userAgent.trim() || null,
    }
    syncStoreQueryConfig(provider.id, nextConfig)
    void getApi().provider.saveModelCatalogQueryConfig?.(provider.id, nextConfig)
    void query.query({ force: true })
  }

  const savedModelIds = useMemo(() => new Set(draftModels.map((model) => model.id)), [draftModels])
  const isDirty = Boolean(
    snapshot && JSON.stringify(draftModels) !== JSON.stringify(snapshot.models),
  )

  const importTrigger = (
    <Button
      icon={<CloudDownloadOutlined />}
      disabled={saving || reading}
      onClick={() => setImportOpen(true)}
    >
      {t('keys.importFromProvider')}
    </Button>
  )

  const innerContent = (
    <div className={styles.content}>
      {(readError || saveError) && (
        <Alert
          type='error'
          showIcon
          title={saveError ? t('keys.catalogSaveConflict') : t('gateway.catalogLoadFailed')}
          description={readError || saveError}
          action={
            <Button
              size='small'
              loading={reading}
              onClick={() => {
                setSnapshot(null)
                setSaveError(null)
                setLoadVersion((version) => version + 1)
              }}
            >
              {t('keys.catalogReload')}
            </Button>
          }
        />
      )}
      <section className={styles.catalogSection} aria-label={t('keys.providerModelList')}>
        <div className={styles.catalogHeader}>
          <div className={styles.catalogHeaderRow}>
            <div>
              <div className={styles.catalogTitleRow}>
                <Typography.Text strong>{t('keys.providerModelList')}</Typography.Text>
                {embedded && isDirty && <Tag color='processing'>{t('keys.catalogUnsaved')}</Tag>}
              </div>
              <Typography.Text type='secondary' style={{ display: 'block', marginTop: 2, fontSize: 12 }}>
                {t('keys.providerModelHint')}
              </Typography.Text>
            </div>
            <div className={styles.catalogHeaderActions}>
              {draftModels.length > 0 && (
                <Button
                  icon={<ThunderboltOutlined />}
                  loading={enrichingAll}
                  disabled={saving || reading}
                  onClick={() => void handleBatchEnrich()}
                >
                  {t('keys.batchEnrich')}
                </Button>
              )}
              {importTrigger}
              {embedded && (
                <Button
                  type='primary'
                  loading={saving}
                  disabled={reading || !snapshot || !actions?.confirm}
                  onClick={() => actions?.confirm?.()}
                >
                  {t('keys.catalogSave')}
                </Button>
              )}
            </div>
          </div>
        </div>
        {snapshot ? (
          <ModelCatalogManager
            key={`${provider.id}:${loadVersion}`}
            providerManagement
            disabled={saving}
            label={provider.name}
            emptyAction={importTrigger}
            onModelsChange={setDraftModels}
            value={{
              ...EMPTY_MODEL_MAPPING.clients.codex,
              catalogMode: 'custom',
              models: snapshot.models,
            }}
            catalog={query.catalog}
            onEnrichManualModel={enrichManualModel}
            onCommit={({ models }) => void save(models)}
            onBack={() => {}}
            onActionsChange={setActions}
          />
        ) : reading ? (
          <div className={styles.reading}>
            <Spin size='small' />
            {t('common.loading')}
          </div>
        ) : null}
      </section>
      <ProviderModelImportModal
        open={importOpen}
        provider={provider}
        apiKeys={apiKeys}
        savedModelIds={savedModelIds}
        apiKeyId={apiKeyId}
        onApiKeyIdChange={(value) => {
          connectionTouchedRef.current = true
          pendingConfigApiKeyIdRef.current = null
          setApiKeyId(value)
        }}
        baseUrl={baseUrl}
        onBaseUrlChange={(value) => {
          connectionTouchedRef.current = true
          setBaseUrl(value)
        }}
        authScheme={authScheme}
        onAuthSchemeChange={(value) => {
          connectionTouchedRef.current = true
          setAuthScheme(value)
        }}
        validUrl={validUrl}
        validUa={validUa}
        query={query}
        saving={saving}
        onFetch={handleFetchFromProvider}
        onImport={(incoming) => {
          actions?.mergeModels?.(incoming)
          setImportOpen(false)
          message.success(
            t(embedded ? 'keys.importedModelsEmbeddedHint' : 'keys.importedModelsHint', {
              count: incoming.length,
            }),
          )
        }}
        onCancel={() => setImportOpen(false)}
      />
    </div>
  )

  if (embedded) {
    return <div className={styles.embeddedBody}>{innerContent}</div>
  }

  return (
    <Modal
      open
      title={
        <div className={styles.title}>
          <span>{t('keys.viewModels')}</span>
          <Typography.Text type='secondary'>{provider.name}</Typography.Text>
        </div>
      }
      width={820}
      style={{ top: 24 }}
      onCancel={() => {
        if (!saving) onClose?.()
      }}
      closable={!saving}
      keyboard={!saving}
      maskClosable={!saving}
      destroyOnHidden
      footer={
        <div className={styles.footer}>
          <Button disabled={saving} onClick={onClose}>
            {t('common.cancel')}
          </Button>
          <Button
            type='primary'
            loading={saving}
            disabled={reading || !snapshot || !actions?.confirm}
            onClick={() => actions?.confirm?.()}
          >
            {t('keys.catalogSave')}
          </Button>
        </div>
      }
    >
      <SimpleBar className={styles.body}>{innerContent}</SimpleBar>
    </Modal>
  )
}

export function ProviderModelCatalogPanel({
  provider,
  apiKeys,
}: {
  provider: Provider
  apiKeys: ApiKey[]
}) {
  return <ProviderModelModal provider={provider} apiKeys={apiKeys} embedded />
}
