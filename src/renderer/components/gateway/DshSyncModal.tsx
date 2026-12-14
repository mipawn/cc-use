import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  Alert,
  Button,
  Checkbox,
  Modal,
  Popconfirm,
  Space,
  Spin,
  Tag,
  Typography,
} from 'antd'
import { DeleteOutlined, SyncOutlined } from '@ant-design/icons'
import { useTranslation } from 'react-i18next'
import type {
  DshSyncResult,
  DshSyncStatus,
  Gateway,
  Provider,
  ProviderModelCatalog,
} from '@shared/types'
import { useAppMessage } from '../../hooks/useAppMessage'
import { getApi } from '../../api'

interface Props {
  open: boolean
  gateways: Gateway[]
  providersById: Map<string, Provider>
  catalogs: Record<string, ProviderModelCatalog>
  onManageProviderModels: (providerId: string) => void
  onClose: () => void
}

function inferProtocolShort(modelId: string, api?: string | null): string {
  if (api) {
    if (api === 'openai-responses') return 'responses'
    if (api === 'openai-completions') return 'chat'
    if (api === 'anthropic-messages') return 'anthropic'
    if (api === 'google-generative-ai') return 'gemini'
  }
  const lower = modelId.trim().toLowerCase()
  const tail = lower.slice(lower.lastIndexOf('/') + 1)
  if (tail.includes('claude')) return 'anthropic'
  if (tail.includes('gemini')) return 'gemini'
  if (
    tail.startsWith('gpt-5') ||
    tail.startsWith('gpt-6') ||
    tail.startsWith('o1') ||
    tail.startsWith('o3') ||
    tail.startsWith('o4') ||
    tail.includes('codex')
  ) {
    return 'responses'
  }
  return 'chat'
}

function isOpenCodeGoGateway(gateway: Gateway, provider?: Provider): boolean {
  if (provider?.presetId === 'opencode-go') return true
  const url = (gateway.connectionConfig?.baseUrl?.trim() || provider?.baseUrl || '').toLowerCase()
  return url.includes('opencode.ai') && (url.includes('/zen/go') || url.includes('/inference/go'))
}

export default function DshSyncModal({
  open,
  gateways,
  providersById,
  catalogs,
  onManageProviderModels,
  onClose,
}: Props) {
  const { t } = useTranslation()
  const message = useAppMessage()
  const [status, setStatus] = useState<DshSyncStatus | null>(null)
  const [loading, setLoading] = useState(false)
  const [submitting, setSubmitting] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [lastResult, setLastResult] = useState<DshSyncResult | null>(null)
  const [selectedTokens, setSelectedTokens] = useState<Set<string>>(() => new Set())
  const [selectedProfiles, setSelectedProfiles] = useState<Set<string>>(() => new Set())
  const aliveRef = useRef(true)
  const statusReqRef = useRef(0)

  useEffect(() => {
    aliveRef.current = true
    return () => {
      aliveRef.current = false
      statusReqRef.current += 1
    }
  }, [])

  const activeGateways = useMemo(
    () => gateways.filter((gw) => gw.isActive),
    [gateways],
  )

  const loadStatus = useCallback(async (initProfiles: boolean) => {
    const reqId = ++statusReqRef.current
    setLoading(true)
    setError(null)
    try {
      const next = await getApi().dshSync.status()
      if (!aliveRef.current || statusReqRef.current !== reqId) return
      setStatus(next)
      if (initProfiles) {
        setSelectedProfiles(
          new Set(
            next.profiles
              .filter((p) => p.exists || p.name === 'desktop' || p.name === 'web')
              .map((p) => p.name),
          ),
        )
      }
    } catch (err) {
      if (!aliveRef.current || statusReqRef.current !== reqId) return
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      if (aliveRef.current && statusReqRef.current === reqId) {
        setLoading(false)
      }
    }
  }, [])

  useEffect(() => {
    if (!open) {
      statusReqRef.current += 1
      return
    }
    setLastResult(null)
    setError(null)
    setSelectedTokens(
      new Set(
        activeGateways
          .filter((gw) => (catalogs[gw.providerId]?.models.length ?? 0) > 0)
          .map((gw) => gw.sessionToken),
      ),
    )
    void loadStatus(true)
  }, [open, loadStatus]) // eslint-disable-line react-hooks/exhaustive-deps

  const hasSyncedRoutes = Boolean(
    status?.profiles.some((p) => p.syncedRoutes.length > 0),
  )

  const handleApply = async () => {
    if (submitting || selectedTokens.size === 0) return
    setSubmitting(true)
    setError(null)
    try {
      const result = await getApi().dshSync.apply({
        gatewayTokens: [...selectedTokens],
        profileNames: selectedProfiles.size > 0 ? [...selectedProfiles] : undefined,
      })
      if (!aliveRef.current) return
      setLastResult(result)
      message.success(
        t('dshSync.applySuccess', {
          profiles: result.writtenProfiles.length,
          routes: result.syncedRoutes.length,
        }),
      )
      await loadStatus(false)
    } catch (err) {
      if (aliveRef.current) {
        setError(err instanceof Error ? err.message : String(err))
      }
    } finally {
      if (aliveRef.current) setSubmitting(false)
    }
  }

  const handleRemove = async () => {
    if (submitting) return
    setSubmitting(true)
    setError(null)
    try {
      const result = await getApi().dshSync.remove(
        selectedProfiles.size > 0 ? [...selectedProfiles] : undefined,
      )
      if (!aliveRef.current) return
      setLastResult(result)
      message.success(t('dshSync.removeSuccess'))
      await loadStatus(false)
    } catch (err) {
      if (aliveRef.current) {
        setError(err instanceof Error ? err.message : String(err))
      }
    } finally {
      if (aliveRef.current) setSubmitting(false)
    }
  }

  return (
    <Modal
      open={open}
      title={t('dshSync.title')}
      width={680}
      onCancel={() => {
        if (!submitting) onClose()
      }}
      closable={!submitting}
      keyboard={!submitting}
      maskClosable={!submitting}
      destroyOnHidden
      footer={
        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 8 }}>
          <div>
            {hasSyncedRoutes && (
              <Popconfirm
                title={t('dshSync.removeConfirm')}
                okText={t('common.delete')}
                cancelText={t('common.cancel')}
                okButtonProps={{ danger: true }}
                onConfirm={() => void handleRemove()}
              >
                <Button danger icon={<DeleteOutlined />} disabled={submitting || loading}>
                  {t('dshSync.removeButton')}
                </Button>
              </Popconfirm>
            )}
          </div>
          <Space>
            <Button disabled={submitting} onClick={onClose}>
              {t('common.close')}
            </Button>
            <Button
              type='primary'
              icon={<SyncOutlined />}
              loading={submitting}
              disabled={loading || selectedTokens.size === 0 || selectedProfiles.size === 0}
              onClick={() => void handleApply()}
            >
              {t('dshSync.applyButton')}
            </Button>
          </Space>
        </div>
      }
    >
      <div style={{ display: 'flex', flexDirection: 'column', gap: 14, paddingTop: 4 }}>
        <Typography.Text type='secondary' style={{ fontSize: 12 }}>
          {t('dshSync.subtitle')}
        </Typography.Text>

        {loading && !status ? (
          <div style={{ padding: '24px 0', textAlign: 'center' }}>
            <Spin />
          </div>
        ) : null}

        {error && <Alert type='error' showIcon title={error} />}

        {status && (
          <>
            {status.shadowedByHomePatch && (
              <Alert
                type='warning'
                showIcon
                title={t('dshSync.shadowedTitle')}
                description={t('dshSync.shadowedDesc', { home: status.dshHome })}
              />
            )}

            <div
              style={{
                padding: '10px 12px',
                borderRadius: 'var(--radius-ant)',
                border: '1px solid var(--border-subtle)',
                background: 'var(--surface-sunken)',
                display: 'flex',
                flexDirection: 'column',
                gap: 8,
              }}
            >
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
                <Typography.Text strong style={{ fontSize: 12 }}>
                  {t('dshSync.homeLabel')}
                </Typography.Text>
                <code style={{ fontFamily: 'var(--font-mono)', fontSize: 12 }}>{status.dshHome}</code>
              </div>
              <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: 10 }}>
                <Typography.Text type='secondary' style={{ fontSize: 12 }}>
                  {t('dshSync.targetProfiles')}:
                </Typography.Text>
                {status.profiles.map((prof) => (
                  <Checkbox
                    key={prof.name}
                    checked={selectedProfiles.has(prof.name)}
                    disabled={submitting}
                    onChange={(e) => {
                      setSelectedProfiles((prev) => {
                        const next = new Set(prev)
                        if (e.target.checked) next.add(prof.name)
                        else next.delete(prof.name)
                        return next
                      })
                    }}
                  >
                    <span>{prof.name}</span>
                    {prof.syncedRoutes.length > 0 && (
                      <Tag color='green' style={{ marginInlineStart: 6, marginInlineEnd: 0 }}>
                        {t('dshSync.syncedRouteCount', { count: prof.syncedRoutes.length })}
                      </Tag>
                    )}
                  </Checkbox>
                ))}
              </div>
            </div>
          </>
        )}

        <div>
          <Typography.Text strong style={{ display: 'block', fontSize: 13, marginBottom: 8 }}>
            {t('dshSync.selectGateways')}
          </Typography.Text>
          {activeGateways.length === 0 ? (
            <Alert type='info' showIcon title={t('dshSync.noActiveGateways')} />
          ) : (
            <div
              style={{
                border: '1px solid var(--border-subtle)',
                borderRadius: 'var(--radius-ant)',
                maxHeight: 280,
                overflowY: 'auto',
              }}
            >
              {activeGateways.map((gw) => {
                const provider = providersById.get(gw.providerId)
                const models = catalogs[gw.providerId]?.models ?? []
                const protocols = [...new Set(models.map((m) => inferProtocolShort(m.id, m.api)))]
                const emptyCatalog = models.length === 0
                const openCodeGo = isOpenCodeGoGateway(gw, provider)
                return (
                  <div
                    key={gw.sessionToken}
                    style={{
                      display: 'flex',
                      alignItems: 'flex-start',
                      justifyContent: 'space-between',
                      gap: 10,
                      padding: '10px 12px',
                      borderBottom: '1px solid var(--border-subtle)',
                    }}
                  >
                    <div style={{ display: 'flex', alignItems: 'flex-start', gap: 8, width: '100%' }}>
                      <Checkbox
                        checked={!emptyCatalog && selectedTokens.has(gw.sessionToken)}
                        disabled={emptyCatalog || submitting}
                        onChange={(e) => {
                          setSelectedTokens((prev) => {
                            const next = new Set(prev)
                            if (e.target.checked) next.add(gw.sessionToken)
                            else next.delete(gw.sessionToken)
                            return next
                          })
                        }}
                      />
                      <div style={{ display: 'flex', flexDirection: 'column', gap: 2, flex: 1, minWidth: 0 }}>
                        <Space size={6} wrap>
                          <strong>{gw.displayName}</strong>
                          <Typography.Text type='secondary' style={{ fontSize: 12 }}>
                            {gw.providerName}
                          </Typography.Text>
                          {openCodeGo && (
                            <Tag
                              color={status?.hasHeaderPlugin ? 'blue' : 'warning'}
                              style={{ marginInlineEnd: 0 }}
                            >
                              {status?.hasHeaderPlugin
                                ? t('dshSync.headerPluginReady')
                                : t('dshSync.headerPluginTip')}
                            </Tag>
                          )}
                        </Space>
                        {emptyCatalog ? (
                          <div style={{ display: 'flex', alignItems: 'center', flexWrap: 'wrap', gap: 6 }}>
                            <Typography.Text type='secondary' style={{ fontSize: 12 }}>
                              {t('dshSync.emptyCatalogDisabled')}
                            </Typography.Text>
                            <Button
                              type='link'
                              size='small'
                              style={{ paddingInline: 0, height: 'auto' }}
                              onClick={() => onManageProviderModels(gw.providerId)}
                            >
                              {t('gateway.manageCatalog')}
                            </Button>
                          </div>
                        ) : (
                          <Space size={6} wrap>
                            <Typography.Text type='secondary' style={{ fontSize: 12 }}>
                              {t('profiles.followCatalogCount', { count: models.length })}
                            </Typography.Text>
                            {protocols.map((proto) => (
                              <Tag key={proto} style={{ marginInlineEnd: 0 }}>
                                {proto}
                              </Tag>
                            ))}
                          </Space>
                        )}
                      </div>
                    </div>
                  </div>
                )
              })}
            </div>
          )}
        </div>

        {lastResult && (
          <Alert
            type={lastResult.warnings.length > 0 ? 'warning' : 'success'}
            showIcon
            title={
              lastResult.syncedRoutes.length > 0
                ? t('dshSync.resultTitle', {
                    profiles: lastResult.writtenProfiles.join(', ') || '—',
                    routes: lastResult.syncedRoutes.join(', '),
                  })
                : t('dshSync.removeSuccess')
            }
            description={
              <div style={{ display: 'flex', flexDirection: 'column', gap: 4, fontSize: 12 }}>
                <span>{t('dshSync.reloadReminder')}</span>
                {lastResult.warnings.map((w) => (
                  <span key={w}>{w}</span>
                ))}
              </div>
            }
          />
        )}
      </div>
    </Modal>
  )
}
