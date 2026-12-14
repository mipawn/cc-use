import { useEffect, useMemo, useState } from 'react'
import { Alert, Button, Checkbox, Input, Modal, Select, Space, Tag, Tooltip, Typography } from 'antd'
import {
  CheckOutlined,
  CloudDownloadOutlined,
  CodeOutlined,
  CopyOutlined,
  ReloadOutlined,
  RightOutlined,
} from '@ant-design/icons'
import { useTranslation } from 'react-i18next'
import type { ApiKey, GatewayConnectionConfig, Provider } from '@shared/types'
import { useAppMessage } from '../../hooks/useAppMessage'
import type { useModelCatalogQuery } from '../../hooks/useModelCatalogQuery'
import type { ClientModel } from '../../utils/modelMapping'
import ModelCapabilityBadges from '../keys/ModelCapabilityBadges'
import UserAgentField from '../UserAgentField'
import styles from './ProviderModelImportModal.module.css'

interface Props {
  open: boolean
  provider: Provider
  apiKeys: ApiKey[]
  savedModelIds: Set<string>
  apiKeyId: string | undefined
  onApiKeyIdChange: (id: string | undefined) => void
  baseUrl: string
  onBaseUrlChange: (url: string) => void
  authScheme: GatewayConnectionConfig['authScheme']
  onAuthSchemeChange: (scheme: GatewayConnectionConfig['authScheme']) => void
  validUrl: boolean
  validUa: boolean
  query: ReturnType<typeof useModelCatalogQuery>
  saving: boolean
  onFetch: () => void
  onImport: (models: ClientModel[]) => void
  onCancel: () => void
}

function findRawModelEntry(
  rawCatalog: Record<string, unknown> | undefined,
  modelId: string,
): Record<string, unknown> | null {
  if (!rawCatalog) return null
  const lists = [rawCatalog.data, rawCatalog.models]
  for (const list of lists) {
    if (!Array.isArray(list)) continue
    for (const item of list) {
      if (!item || typeof item !== 'object' || Array.isArray(item)) continue
      const record = item as Record<string, unknown>
      const rawName = typeof record.name === 'string' ? record.name.replace(/^models\//u, '') : undefined
      if (record.id === modelId || record.slug === modelId || rawName === modelId) {
        return record
      }
    }
  }
  return null
}

/** Dedicated modal for fetching upstream provider models and picking unadded ones to import. */
export default function ProviderModelImportModal({
  open,
  provider,
  apiKeys,
  savedModelIds,
  apiKeyId,
  onApiKeyIdChange,
  baseUrl,
  onBaseUrlChange,
  authScheme,
  onAuthSchemeChange,
  validUrl,
  validUa,
  query,
  saving,
  onFetch,
  onImport,
  onCancel,
}: Props) {
  const { t } = useTranslation()
  const message = useAppMessage()
  const [search, setSearch] = useState('')
  const [onlyNew, setOnlyNew] = useState(true)
  const [hideNonChat, setHideNonChat] = useState(true)
  const [pickedIds, setPickedIds] = useState<Set<string>>(() => new Set())
  const [rawOpen, setRawOpen] = useState(false)
  const [rawSearch, setRawSearch] = useState('')
  const [inspectModel, setInspectModel] = useState<ClientModel | null>(null)

  useEffect(() => {
    if (!open) return
    setSearch('')
    setOnlyNew(true)
    setHideNonChat(true)
    setPickedIds(new Set())
    setRawOpen(false)
    setRawSearch('')
    setInspectModel(null)
  }, [open, provider.id])

  const fetchedModels = useMemo(() => query.catalog?.models ?? [], [query.catalog?.models])
  const nonChatSet = useMemo(
    () => new Set(query.catalog?.nonChatModelIds ?? []),
    [query.catalog?.nonChatModelIds],
  )
  const selectedKey = apiKeys.find((key) => key.id === apiKeyId)

  const unaddedModels = useMemo(
    () =>
      fetchedModels.filter(
        (model) =>
          !savedModelIds.has(model.id) && !(hideNonChat && nonChatSet.has(model.id)),
      ),
    [fetchedModels, savedModelIds, hideNonChat, nonChatSet],
  )

  const selectedImportModels = useMemo(
    () => unaddedModels.filter((model) => pickedIds.has(model.id)),
    [unaddedModels, pickedIds],
  )

  const visibleModels = useMemo(() => {
    const keyword = search.trim().toLowerCase()
    return fetchedModels.filter((model) => {
      if (hideNonChat && nonChatSet.has(model.id)) return false
      if (onlyNew && savedModelIds.has(model.id)) return false
      if (!keyword) return true
      return `${model.id} ${model.displayName}`.toLowerCase().includes(keyword)
    })
  }, [fetchedModels, hideNonChat, nonChatSet, onlyNew, savedModelIds, search])

  const visibleUnaddedIds = useMemo(
    () => visibleModels.filter((model) => !savedModelIds.has(model.id)).map((model) => model.id),
    [visibleModels, savedModelIds],
  )

  const allVisibleSelected =
    visibleUnaddedIds.length > 0 && visibleUnaddedIds.every((id) => pickedIds.has(id))

  const togglePick = (id: string) => {
    if (savedModelIds.has(id) || saving) return
    setPickedIds((prev) => {
      const next = new Set(prev)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
  }

  const toggleAllVisible = () => {
    setPickedIds((prev) => {
      const next = new Set(prev)
      if (allVisibleSelected) {
        for (const id of visibleUnaddedIds) next.delete(id)
      } else {
        for (const id of visibleUnaddedIds) next.add(id)
      }
      return next
    })
  }

  const queryStatusKey =
    query.status === 'missingCredential'
      ? 'keys.catalogKeyRequired'
      : query.status === 'loading'
        ? 'keys.catalogLoading'
        : query.status === 'empty'
          ? 'keys.catalogEmpty'
          : query.status === 'idle'
            ? 'keys.catalogIdle'
            : query.stale
              ? 'keys.catalogStaleShort'
              : query.status === 'ready'
                ? 'keys.catalogFreshShort'
                : undefined

  const filteredRawJson = useMemo(() => {
    const raw = query.catalog?.rawCatalog
    if (!raw) return ''
    const q = rawSearch.trim().toLowerCase()
    if (!q) return JSON.stringify(raw, null, 2)
    const clone: Record<string, unknown> = { ...raw }
    for (const key of ['data', 'models'] as const) {
      const arr = raw[key]
      if (Array.isArray(arr)) {
        clone[key] = arr.filter((item) => JSON.stringify(item).toLowerCase().includes(q))
      }
    }
    return JSON.stringify(clone, null, 2)
  }, [query.catalog?.rawCatalog, rawSearch])

  const modelsDevSourceLabel = (source?: string) => {
    if (source === 'live') return t('keys.modelsDevSourceLive')
    if (source === 'cache') return t('keys.modelsDevSourceCache')
    if (source === 'bundled') return t('keys.modelsDevSourceBundled')
    return null
  }

  const renderFieldSourceTag = (src?: string) => {
    if (src === 'upstream') return <Tag color='green'>{t('keys.metadataSourceUpstream')}</Tag>
    if (src === 'models_dev') return <Tag color='blue'>{t('keys.metadataSourceModelsDev')}</Tag>
    return <Tag>{t('keys.metadataSourceMissing')}</Tag>
  }

  const copyText = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text)
      message.success(t('common.copied'))
    } catch (error) {
      message.error(String(error))
    }
  }

  const inspectedRawEntry = inspectModel
    ? findRawModelEntry(query.catalog?.rawCatalog, inspectModel.id)
    : null
  const inspectedSources = inspectModel
    ? query.catalog?.modelSources?.[inspectModel.id]
    : undefined

  return (
    <Modal
      open={open}
      width={760}
      style={{ top: 28 }}
      destroyOnHidden
      onCancel={() => {
        if (!saving) onCancel()
      }}
      closable={!saving}
      keyboard={!saving}
      maskClosable={!saving}
      title={
        <div className={styles.title}>
          <span>{t('keys.importModalTitle')}</span>
          <Typography.Text type='secondary'>{provider.name}</Typography.Text>
        </div>
      }
      footer={
        <div className={styles.footer}>
          <Typography.Text type='secondary' style={{ fontSize: 12 }}>
            {t('keys.importSelectionSummary', {
              selected: selectedImportModels.length,
              total: fetchedModels.length,
              unadded: unaddedModels.length,
            })}
          </Typography.Text>
          <div className={styles.footerActions}>
            <Button disabled={saving} onClick={onCancel}>
              {t('common.cancel')}
            </Button>
            {unaddedModels.length > 0 && (
              <Button
                disabled={saving}
                onClick={() => onImport(unaddedModels)}
              >
                {t('keys.importAllNewModels', { count: unaddedModels.length })}
              </Button>
            )}
            <Button
              type='primary'
              disabled={saving || selectedImportModels.length === 0}
              onClick={() => onImport(selectedImportModels)}
            >
              {t('keys.importSelectedModels', { count: selectedImportModels.length })}
            </Button>
          </div>
        </div>
      }
    >
      <div className={styles.body}>
        <section className={styles.fetchBox} aria-label={t('keys.queryConnection')}>
          <div className={styles.fetchHeader}>
            <Typography.Text strong>{t('keys.queryConnection')}</Typography.Text>
            {queryStatusKey && (
              <Typography.Text type='secondary' style={{ fontSize: 12 }}>
                {t(queryStatusKey)}
              </Typography.Text>
            )}
          </div>
          <div className={styles.fetchRow}>
            <label htmlFor='provider-import-query-key'>{t('keys.queryKey')}</label>
            <Select
              id='provider-import-query-key'
              aria-label={t('keys.queryKey')}
              className={styles.keySelect}
              value={apiKeyId}
              placeholder={t('gateway.keyPlaceholder')}
              disabled={saving}
              options={apiKeys.map((key) => ({ value: key.id, label: key.alias || key.id }))}
              onChange={(value) => onApiKeyIdChange(value)}
            />
            <Button
              icon={<ReloadOutlined />}
              loading={query.status === 'loading'}
              disabled={saving || !query.canQuery || !validUa}
              onClick={onFetch}
            >
              {t(query.catalog ? 'keys.catalogRefresh' : 'keys.catalogLoad')}
            </Button>
          </div>
          <details className={styles.connectionDetails}>
            <summary className={styles.summaryTrigger}>
              <RightOutlined className={styles.summaryChevron} aria-hidden />
              <span className={styles.summaryLabel}>{t('gateway.connection')}</span>
              <code title={query.route.baseUrl}>
                {query.route.baseUrl || t('keys.connectionUnset')}
              </code>
            </summary>
            <div className={styles.connectionFields}>
              <Typography.Text type='secondary' style={{ fontSize: 12 }}>
                {t('keys.queryConnectionHint')}
              </Typography.Text>
              <div className={styles.field}>
                <label htmlFor='provider-import-query-url'>{t('gateway.baseUrl')}</label>
                <div className={styles.urlField}>
                  <Input
                    id='provider-import-query-url'
                    aria-label={t('gateway.baseUrl')}
                    value={baseUrl}
                    placeholder={provider.baseUrl || t('keys.connectionUnset')}
                    status={validUrl ? undefined : 'error'}
                    disabled={saving}
                    onChange={(event) => onBaseUrlChange(event.target.value)}
                  />
                  <Button
                    type='text'
                    disabled={saving || !baseUrl.trim()}
                    onClick={() => onBaseUrlChange('')}
                  >
                    {t('gateway.restoreDefault')}
                  </Button>
                </div>
              </div>
              <details className={styles.advancedDetails}>
                <summary className={styles.summaryTrigger}>
                  <RightOutlined className={styles.summaryChevron} aria-hidden />
                  <span className={styles.summaryLabel}>{t('gateway.advanced')}</span>
                </summary>
                <div className={styles.advancedFields}>
                  <div className={styles.field}>
                    <span>{t('gateway.authScheme')}</span>
                    <Select
                      aria-label={t('gateway.authScheme')}
                      className={styles.authSelect}
                      value={authScheme}
                      disabled={saving}
                      options={[
                        { value: 'bearer', label: t('gateway.authBearer') },
                        { value: 'x-api-key', label: t('gateway.authXApiKey') },
                        { value: 'x-goog-api-key', label: t('gateway.authXGoogApiKey') },
                        { value: 'none', label: t('gateway.authNone') },
                      ]}
                      onChange={(value) => onAuthSchemeChange(value)}
                    />
                  </div>
                  <div className={styles.field}>
                    <span>{t('gateway.userAgent')}</span>
                    <UserAgentField
                      value={query.userAgent}
                      placeholder={t('keys.modelListUaDefault')}
                      libraryActions={false}
                      onChange={(value) => query.setUserAgent(value)}
                      onApply={(value) => {
                        if (!/[\r\n]/u.test(value)) query.applyUserAgent(value)
                      }}
                      disabled={saving || !validUrl}
                    />
                  </div>
                </div>
              </details>
            </div>
          </details>
          {!validUrl && (
            <Typography.Text type='danger' className={styles.inlineNotice}>
              {t('gateway.invalidBaseUrl')}
            </Typography.Text>
          )}
          {!validUa && (
            <Typography.Text type='danger' className={styles.inlineNotice}>
              {t('gateway.invalidUserAgent')}
            </Typography.Text>
          )}
        </section>

        {selectedKey && (!selectedKey.isActive || selectedKey.isExhausted) && (
          <Alert type='warning' showIcon title={t('gateway.keyUnavailable')} />
        )}

        {query.error && (
          <Alert
            type='error'
            showIcon
            title={query.error}
            action={
              <Button
                size='small'
                disabled={saving || !query.canQuery || !validUa}
                onClick={onFetch}
              >
                {t('common.retry')}
              </Button>
            }
          />
        )}

        {query.catalog && (
          <div className={styles.diagnosticBar}>
            <div className={styles.diagnosticMeta}>
              <Typography.Text type='secondary' style={{ fontSize: 12 }}>
                {t('keys.modelsDevMatchLabel')}:{' '}
                <strong>
                  {query.catalog.matchedModelsDevProvider || t('keys.modelsDevGlobalMatch')}
                </strong>
              </Typography.Text>
              {modelsDevSourceLabel(query.catalog.modelsDevSource) && (
                <Tag style={{ marginInlineEnd: 0 }}>
                  {modelsDevSourceLabel(query.catalog.modelsDevSource)}
                </Tag>
              )}
              {query.catalog.modelsDevError && (
                <Tooltip title={query.catalog.modelsDevError}>
                  <Tag color='warning' style={{ marginInlineEnd: 0 }}>
                    {t('keys.modelsDevFallbackWarn')}
                  </Tag>
                </Tooltip>
              )}
            </div>
            {query.catalog.rawCatalog && (
              <Button
                size='small'
                icon={<CodeOutlined />}
                onClick={() => setRawOpen(true)}
              >
                {t('keys.viewRawResponse')}
              </Button>
            )}
          </div>
        )}

        {fetchedModels.length > 0 ? (
          <>
            <div className={styles.filterToolbar}>
              <Input
                value={search}
                allowClear
                placeholder={t('keys.searchFetchedModels')}
                aria-label={t('keys.searchFetchedModels')}
                onChange={(event) => setSearch(event.target.value)}
              />
              {nonChatSet.size > 0 && (
                <Checkbox
                  checked={hideNonChat}
                  aria-label={t('keys.hideNonChatModels', { count: nonChatSet.size })}
                  onChange={(event) => {
                    const checked = event.target.checked
                    setHideNonChat(checked)
                    if (checked) {
                      setPickedIds((prev) => {
                        const next = new Set(prev)
                        for (const id of nonChatSet) next.delete(id)
                        return next
                      })
                    }
                  }}
                >
                  {t('keys.hideNonChatModels', { count: nonChatSet.size })}
                </Checkbox>
              )}
              <Checkbox
                checked={onlyNew}
                aria-label={t('keys.onlyNewModels')}
                onChange={(event) => setOnlyNew(event.target.checked)}
              >
                {t('keys.onlyNewModels')}
              </Checkbox>
              {visibleUnaddedIds.length > 0 && (
                <Button type='link' size='small' onClick={toggleAllVisible}>
                  {t(allVisibleSelected ? 'keys.unselectAllUnadded' : 'keys.selectAllUnadded')}
                </Button>
              )}
            </div>
            <div className={styles.candidateList} aria-label={t('keys.fetchedModelsSection', { count: fetchedModels.length })}>
              {visibleModels.map((model) => {
                const alreadyAdded = savedModelIds.has(model.id)
                const checked = alreadyAdded || pickedIds.has(model.id)
                return (
                  <div
                    key={model.id}
                    data-fetched-row={model.id}
                    className={`${styles.candidateRow} ${alreadyAdded ? styles.candidateRowAdded : ''}`}
                    onClick={() => togglePick(model.id)}
                  >
                    <Checkbox
                      checked={checked}
                      disabled={alreadyAdded || saving}
                      aria-label={model.id}
                      onClick={(event) => event.stopPropagation()}
                      onChange={() => togglePick(model.id)}
                    />
                    <div className={styles.candidateIdentity}>
                      <code>{model.id}</code>
                      {model.displayName && model.displayName !== model.id && (
                        <Typography.Text type='secondary' style={{ fontSize: 11 }}>
                          {model.displayName}
                        </Typography.Text>
                      )}
                    </div>
                    <ModelCapabilityBadges
                      model={model}
                      showApi
                      sources={query.catalog?.modelSources?.[model.id]}
                    />
                    {query.catalog?.rawCatalog && (
                      <Tooltip title={t('keys.inspectModelRaw')}>
                        <Button
                          type='text'
                          size='small'
                          icon={<CodeOutlined />}
                          aria-label={`${model.id} ${t('keys.inspectModelRaw')}`}
                          onClick={(event) => {
                            event.stopPropagation()
                            setInspectModel(model)
                          }}
                        />
                      </Tooltip>
                    )}
                    {alreadyAdded && (
                      <Tag icon={<CheckOutlined />} color='default'>
                        {t('keys.alreadyAdded')}
                      </Tag>
                    )}
                  </div>
                )
              })}
              {!visibleModels.length && (
                <div style={{ padding: '28px 12px', textAlign: 'center' }}>
                  <Typography.Text type='secondary' style={{ fontSize: 12 }}>
                    {t(onlyNew && unaddedModels.length === 0 ? 'keys.allFetchedAlreadyAdded' : 'keys.noMatchingModels')}
                  </Typography.Text>
                </div>
              )}
            </div>
          </>
        ) : (
          <div className={styles.candidateEmpty}>
            <CloudDownloadOutlined style={{ fontSize: 22, color: 'var(--ant-color-text-tertiary)', marginBottom: 8 }} />
            <div>
              <Typography.Text type='secondary' style={{ fontSize: 12 }}>
                {t('keys.importModalEmptyHint')}
              </Typography.Text>
            </div>
          </div>
        )}
      </div>

      <Modal
        open={rawOpen}
        title={t('keys.rawResponseTitle')}
        width={760}
        onCancel={() => setRawOpen(false)}
        footer={
          <Space>
            <Button
              icon={<CopyOutlined />}
              onClick={() => void copyText(filteredRawJson)}
            >
              {t('keys.copyRawJson')}
            </Button>
            <Button type='primary' onClick={() => setRawOpen(false)}>
              {t('common.close')}
            </Button>
          </Space>
        }
        destroyOnHidden
      >
        <div className={styles.compareGrid}>
          <Space wrap size={8}>
            {query.catalog?.endpointUrl && (
              <Tag style={{ marginInlineEnd: 0, fontFamily: 'var(--font-mono)' }}>
                {query.catalog.endpointUrl}
              </Tag>
            )}
            {query.catalog?.httpStatus !== undefined && (
              <Tag color='green' style={{ marginInlineEnd: 0 }}>
                HTTP {query.catalog.httpStatus}
              </Tag>
            )}
            <Tag style={{ marginInlineEnd: 0 }}>
              {t('keys.rawModelCount', { count: fetchedModels.length })}
            </Tag>
            {nonChatSet.size > 0 && (
              <Tag color='default' style={{ marginInlineEnd: 0 }}>
                {t('keys.nonChatModelCount', { count: nonChatSet.size })}
              </Tag>
            )}
          </Space>
          <Input
            allowClear
            value={rawSearch}
            placeholder={t('keys.searchRawJsonPlaceholder')}
            onChange={(e) => setRawSearch(e.target.value)}
          />
          <pre className={styles.rawPre}>{filteredRawJson}</pre>
        </div>
      </Modal>

      <Modal
        open={inspectModel !== null}
        title={
          inspectModel ? (
            <Space>
              <span>{t('keys.inspectModelRawTitle')}</span>
              <code style={{ fontFamily: 'var(--font-mono)', fontSize: 13 }}>{inspectModel.id}</code>
            </Space>
          ) : null
        }
        width={680}
        onCancel={() => setInspectModel(null)}
        footer={
          <Button type='primary' onClick={() => setInspectModel(null)}>
            {t('common.close')}
          </Button>
        }
        destroyOnHidden
      >
        {inspectModel && (
          <div className={styles.compareGrid}>
            <div className={styles.compareTable}>
              <div className={styles.compareRow}>
                <Typography.Text type='secondary'>{t('keys.contextWindow')}</Typography.Text>
                <code>{inspectModel.contextWindow?.toLocaleString() ?? '—'}</code>
                {renderFieldSourceTag(inspectedSources?.contextWindow)}
              </div>
              <div className={styles.compareRow}>
                <Typography.Text type='secondary'>{t('keys.maxOutputTokens')}</Typography.Text>
                <code>{inspectModel.maxOutputTokens?.toLocaleString() ?? '—'}</code>
                {renderFieldSourceTag(inspectedSources?.maxOutputTokens)}
              </div>
              <div className={styles.compareRow}>
                <Typography.Text type='secondary'>{t('keys.supportsImage')}</Typography.Text>
                <code>
                  {inspectModel.supportsImage === true
                    ? t('keys.capabilitySupported')
                    : inspectModel.supportsImage === false
                      ? t('keys.capabilityUnsupported')
                      : '—'}
                </code>
                {renderFieldSourceTag(inspectedSources?.supportsImage)}
              </div>
              <div className={styles.compareRow}>
                <Typography.Text type='secondary'>{t('keys.reasoningEfforts')}</Typography.Text>
                <code>
                  {inspectModel.reasoningEfforts?.length
                    ? inspectModel.reasoningEfforts.join(', ')
                    : inspectModel.supportsReasoning === true
                      ? t('keys.capabilitySupported')
                      : inspectModel.supportsReasoning === false
                        ? t('keys.capabilityUnsupported')
                        : '—'}
                </code>
                {renderFieldSourceTag(
                  inspectedSources?.reasoningEfforts ?? inspectedSources?.supportsReasoning,
                )}
              </div>
              <div className={styles.compareRow}>
                <Typography.Text type='secondary'>{t('keys.modelApi')}</Typography.Text>
                <code>{inspectModel.api ?? '—'}</code>
                {renderFieldSourceTag(inspectModel.api ? 'upstream' : undefined)}
              </div>
            </div>
            <div>
              <Typography.Text type='secondary' style={{ display: 'block', fontSize: 12, marginBottom: 6 }}>
                {t('keys.upstreamRawItem')}
              </Typography.Text>
              <pre className={styles.rawPre}>
                {inspectedRawEntry
                  ? JSON.stringify(inspectedRawEntry, null, 2)
                  : t('keys.rawItemNotFound')}
              </pre>
            </div>
          </div>
        )}
      </Modal>
    </Modal>
  )
}
