import { Tag, Tooltip } from 'antd'
import { useTranslation } from 'react-i18next'
import { formatTokenCount, type ClientModel } from '../../utils/modelMapping'
import styles from './ModelMappingEditor.module.css'

interface Props {
  model: Pick<
    ClientModel,
    'api' | 'contextWindow' | 'maxOutputTokens' | 'supportsImage' | 'supportsReasoning' | 'reasoningEfforts'
  >
  showApi?: boolean
}

/** Render compact protocol, token capacity, image, and reasoning badges for a model row. */
export default function ModelCapabilityBadges({ model, showApi = false }: Props) {
  const { t } = useTranslation()
  const capacityLabel =
    model.contextWindow || model.maxOutputTokens
      ? [
          model.contextWindow ? formatTokenCount(model.contextWindow) : '—',
          model.maxOutputTokens ? formatTokenCount(model.maxOutputTokens) : '—',
        ].join(' / ')
      : null
  const reasoningBadge = model.reasoningEfforts?.length
    ? `${t('keys.supportsReasoningShort')} · ${model.reasoningEfforts[0]}~${model.reasoningEfforts[model.reasoningEfforts.length - 1]}`
    : model.supportsReasoning === true
      ? t('keys.supportsReasoningShort')
      : null

  return (
    <>
      {showApi && model.api && <Tag>{model.api}</Tag>}
      {capacityLabel && (
        <Tooltip
          title={t('keys.modelCapacityHint', {
            context: model.contextWindow ? model.contextWindow.toLocaleString() : '—',
            output: model.maxOutputTokens ? model.maxOutputTokens.toLocaleString() : '—',
          })}
        >
          <span className={styles.capacityBadge}>{capacityLabel}</span>
        </Tooltip>
      )}
      {model.supportsImage === true && (
        <Tooltip title={t('keys.supportsImageHint')}>
          <span className={styles.capabilityBadge}>{t('keys.supportsImageShort')}</span>
        </Tooltip>
      )}
      {reasoningBadge && (
        <Tooltip
          title={
            model.reasoningEfforts?.length
              ? t('keys.supportsReasoningHint', {
                  efforts: model.reasoningEfforts.join(' / '),
                })
              : t('keys.supportsReasoningBasicHint')
          }
        >
          <span className={styles.capabilityBadge}>{reasoningBadge}</span>
        </Tooltip>
      )}
    </>
  )
}
