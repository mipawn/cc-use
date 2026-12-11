import { useEffect, useMemo, useState } from 'react'
import { Alert, Button, Checkbox, Input, Modal, Select, Tag, Typography } from 'antd'
import { CheckOutlined, CloudDownloadOutlined, ReloadOutlined, RightOutlined } from '@ant-design/icons'
import { useTranslation } from 'react-i18next'
import type { ApiKey, GatewayConnectionConfig, Provider } from '@shared/types'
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
  const [search, setSearch] = useState('')
  const [onlyNew, setOnlyNew] = useState(true)
  const [pickedIds, setPickedIds] = useState<Set<string>>(() => new Set())

  useEffect(() => {
    if (!open) return
    setSearch('')
    setOnlyNew(true)
    setPickedIds(new Set())
  }, [open, provider.id])

  const fetchedModels = useMemo(() => query.catalog?.models ?? [], [query.catalog?.models])
  const selectedKey = apiKeys.find((key) => key.id === apiKeyId)

  const unaddedModels = useMemo(
    () => fetchedModels.filter((model) => !savedModelIds.has(model.id)),
    [fetchedModels, savedModelIds],
  )

  const visibleModels = useMemo(() => {
    const keyword = search.trim().toLowerCase()
    return fetchedModels.filter((model) => {
      if (onlyNew && savedModelIds.has(model.id)) return false
      if (!keyword) return true
      return `${model.id} ${model.displayName}`.toLowerCase().includes(keyword)
    })
  }, [fetchedModels, onlyNew, savedModelIds, search])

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
              selected: pickedIds.size,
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
              disabled={saving || pickedIds.size === 0}
              onClick={() => onImport(unaddedModels.filter((model) => pickedIds.has(model.id)))}
            >
              {t('keys.importSelectedModels', { count: pickedIds.size })}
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
                    <ModelCapabilityBadges model={model} showApi />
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
    </Modal>
  )
}
