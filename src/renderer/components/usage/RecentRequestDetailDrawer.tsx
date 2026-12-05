import { Button, Descriptions, Drawer, Space, Tag, Tooltip, Typography } from 'antd'
import { isAntigravitySource, isObservationId } from '../../utils/observationContext'
import { useTranslation } from 'react-i18next'
import type { RecentRequestLogDisplay } from '@shared/types'
import {
  formatCacheHitRate,
  formatExactTokenCount,
  formatTokenCount,
  getRequestCacheSummary,
} from '../../utils/formatTokens'
import { formatOutputSpeed, formatRequestDuration } from '../../utils/formatPerformance'
import { MISSING_MODEL_DISPLAY, resolveRequestModels } from '../../utils/requestModels'

const { Text } = Typography

/**
 * One request in full.
 *
 * The list shows the main signals; everything a user only needs once something
 * looks wrong is here: the complete model id, the token breakdown and the full
 * error text. The proxy's route token is not a request identifier and is not
 * shown; no API key material appears either.
 */
export default function RecentRequestDetailDrawer({
  record,
  onClose,
  onOpenConsole,
}: {
  record: RecentRequestLogDisplay | null
  onClose: () => void
  onOpenConsole?: (record: RecentRequestLogDisplay) => void
}) {
  const { t, i18n } = useTranslation()
  const language = i18n.resolvedLanguage || i18n.language

  const tokens = record
    ? record.inputTokens + record.outputTokens + record.cacheReadTokens + record.cacheCreationTokens
    : 0
  const cache = record ? getRequestCacheSummary(record) : null
  const models = record ? resolveRequestModels(record) : null
  // Antigravity rows report a pure generation span instead of proxy latency.
  const antigravity = isAntigravitySource(record?.source)
  const sourceLabel = t(`observation.sources.${record?.source ?? 'proxy'}`)
  const durationMs = antigravity ? (record?.generationMs ?? null) : (record?.latencyMs ?? null)

  return (
    <Drawer
      title={t('statistics.detailTitle') || '请求详情'}
      open={record !== null}
      onClose={onClose}
      size='large'
      destroyOnHidden
      extra={
        onOpenConsole &&
        record && (
          <Tooltip
            title={
              !record.requestId || !isObservationId(record.requestId)
                ? t('observation.noRequestId')
                : undefined
            }
          >
            <Button
              disabled={!record.requestId || !isObservationId(record.requestId)}
              onClick={() => onOpenConsole(record)}
            >
              {t('observation.openConsole')}
            </Button>
          </Tooltip>
        )
      }
    >
      {record && (
        <Space orientation='vertical' size={12} style={{ width: '100%' }}>
          {/* What happened, first. */}
          <Space wrap>
            <Tag color={record.outcome === 'success' ? 'green' : 'red'}>
              {record.statusCode ?? record.outcome ?? '-'}
            </Tag>
            <Text strong>{models?.primaryModel ?? MISSING_MODEL_DISPLAY}</Text>
            {record.requestKind === 'auto_mode' && <Tag color='gold'>Auto mode</Tag>}
            <Text type='secondary'>{formatRequestDuration(durationMs)}</Text>
          </Space>

          <Descriptions column={1} size='small' bordered>
            <Descriptions.Item label={t('statistics.outputSpeed')}>
              <Tooltip title={t('statistics.outputSpeedHint')}>
                <span>{formatOutputSpeed(record.outputTokensPerSecond)}</span>
              </Tooltip>
            </Descriptions.Item>
            <Descriptions.Item label={t('statistics.firstTokenLatency')}>
              <Tooltip title={t('statistics.firstTokenHint')}>
                <span>{formatRequestDuration(record.firstTokenMs)}</span>
              </Tooltip>
            </Descriptions.Item>
            <Descriptions.Item
              label={antigravity ? t('observation.generationDuration') : t('statistics.latency')}
            >
              {formatRequestDuration(antigravity ? record.generationMs : record.latencyMs)}
            </Descriptions.Item>
            {record.retryCount != null && record.retryCount > 0 && (
              <Descriptions.Item label={t('observation.retryCount')}>
                <Tooltip title={t('observation.retryCountHint', { count: record.retryCount })}>
                  <span>{record.retryCount}</span>
                </Tooltip>
              </Descriptions.Item>
            )}
            <Descriptions.Item label={t('statistics.time')}>
              {new Date(record.createdAt).toLocaleString()}
            </Descriptions.Item>
            <Descriptions.Item label={t('statistics.upstreamRequestModel')}>
              <Text style={{ wordBreak: 'break-all' }}>
                {models?.upstreamRequestModel ?? MISSING_MODEL_DISPLAY}
              </Text>
            </Descriptions.Item>
            <Descriptions.Item label={t('statistics.responseModel')}>
              <Text style={{ wordBreak: 'break-all' }}>
                {models?.responseModel ?? MISSING_MODEL_DISPLAY}
              </Text>
            </Descriptions.Item>
            <Descriptions.Item label={t('statistics.route')}>
              {[record.providerName || '-', record.keyAlias || '-'].join(' / ')}
            </Descriptions.Item>
            <Descriptions.Item label={t('observation.source')}>{sourceLabel}</Descriptions.Item>
            <Descriptions.Item label={t('statistics.project')}>
              {record.projectName || t('statistics.other')}
            </Descriptions.Item>
            <Descriptions.Item label={t('statistics.tokens')}>
              <Space orientation='vertical' size={0}>
                <Text>
                  {formatTokenCount(tokens, language)}
                  <Text type='secondary' style={{ marginLeft: 8, fontSize: 12 }}>
                    {formatExactTokenCount(tokens, language)}
                  </Text>
                </Text>
                <Text type='secondary' style={{ fontSize: 12 }}>
                  {t('statistics.inputTokens')}{' '}
                  {formatExactTokenCount(Math.max(0, record.inputTokens), language)} ·{' '}
                  {t('statistics.outputTokens')}{' '}
                  {formatExactTokenCount(Math.max(0, record.outputTokens), language)}
                </Text>
                {(record.thinkingTokens != null || record.responseTokens != null) && (
                  <Text type='secondary' style={{ fontSize: 12 }}>
                    {t('observation.thinkingTokens')}{' '}
                    {record.thinkingTokens != null
                      ? formatExactTokenCount(record.thinkingTokens, language)
                      : '—'}{' '}
                    · {t('observation.responseTokens')}{' '}
                    {record.responseTokens != null
                      ? formatExactTokenCount(record.responseTokens, language)
                      : '—'}
                  </Text>
                )}
              </Space>
            </Descriptions.Item>
            <Descriptions.Item
              label={
                <Tooltip title={t('statistics.cacheHitRateHint')}>
                  <span>{t('statistics.cache')}</span>
                </Tooltip>
              }
            >
              {cache === null || cache.hitRate === null ? (
                <Text>—</Text>
              ) : (
                <Space orientation='vertical' size={0}>
                  <Text>
                    {formatCacheHitRate(cache.hitRate)}
                    <Text type='secondary' style={{ marginLeft: 8, fontSize: 12 }}>
                      {formatExactTokenCount(cache.cacheReadTokens, language)} /{' '}
                      {formatExactTokenCount(cache.inputSideTokens, language)}
                    </Text>
                  </Text>
                  <Text type='secondary' style={{ fontSize: 12 }}>
                    {t('statistics.cacheReadTokens')}{' '}
                    {formatExactTokenCount(cache.cacheReadTokens, language)}
                    {cache.cacheCreationTokens > 0
                      ? ` · ${t('statistics.cacheCreationTokens')} ${formatExactTokenCount(cache.cacheCreationTokens, language)}`
                      : ''}{' '}
                    · {t('statistics.inputTokens')}{' '}
                    {formatExactTokenCount(Math.max(0, record.inputTokens), language)}
                  </Text>
                </Space>
              )}
            </Descriptions.Item>
            <Descriptions.Item label={t('statistics.status')}>
              {record.outcome ?? '-'}
            </Descriptions.Item>
          </Descriptions>

          {record.errorMessage && (
            <div>
              <Text type='secondary'>{t('statistics.errorDetail') || '错误信息'}</Text>
              {/* Rendered as plain text: an upstream message is not markup. */}
              <pre style={{ whiteSpace: 'pre-wrap', wordBreak: 'break-all', fontSize: 12 }}>
                {record.errorMessage}
              </pre>
            </div>
          )}
        </Space>
      )}
    </Drawer>
  )
}
