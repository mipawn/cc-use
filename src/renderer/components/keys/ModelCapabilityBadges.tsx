import { Tag, Tooltip } from 'antd'
import { useTranslation } from 'react-i18next'
import {
  formatTokenCount,
  type ClientModel,
  type ModelMetadataSources,
} from '../../utils/modelMapping'
import styles from './ModelMappingEditor.module.css'

interface Props {
  model: Pick<
    ClientModel,
    'api' | 'contextWindow' | 'maxOutputTokens' | 'supportsImage' | 'supportsReasoning' | 'reasoningEfforts'
  >
  showApi?: boolean
  sources?: ModelMetadataSources
}

/** Render compact protocol, token capacity, image, and reasoning badges for a model row. */
export default function ModelCapabilityBadges({ model, showApi = false, sources }: Props) {
  const { t } = useTranslation()
  const sourceSuffix = (source?: string) =>
    source === 'upstream'
      ? ` · ${t('keys.metadataSourceUpstream')}`
      : source === 'models_dev'
        ? ` · ${t('keys.metadataSourceModelsDev')}`
        : ''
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
  const capacitySource = sources?.contextWindow ?? sources?.maxOutputTokens
  const reasoningSource = sources?.reasoningEfforts ?? sources?.supportsReasoning

  return (
    <>
      {showApi && model.api && <Tag>{model.api}</Tag>}
      {capacityLabel && (
        <Tooltip
          title={`${t('keys.modelCapacityHint', {
            context: model.contextWindow ? model.contextWindow.toLocaleString() : '—',
            output: model.maxOutputTokens ? model.maxOutputTokens.toLocaleString() : '—',
          })}${sourceSuffix(capacitySource)}`}
        >
          <span className={styles.capacityBadge}>{capacityLabel}</span>
        </Tooltip>
      )}
      {model.supportsImage === true && (
        <Tooltip title={`${t('keys.supportsImageHint')}${sourceSuffix(sources?.supportsImage)}`}>
          <span className={styles.capabilityBadge}>{t('keys.supportsImageShort')}</span>
        </Tooltip>
      )}
      {reasoningBadge && (
        <Tooltip
          title={`${
            model.reasoningEfforts?.length
              ? t('keys.supportsReasoningHint', {
                  efforts: model.reasoningEfforts.join(' / '),
                })
              : t('keys.supportsReasoningBasicHint')
          }${sourceSuffix(reasoningSource)}`}
        >
          <span className={styles.capabilityBadge}>{reasoningBadge}</span>
        </Tooltip>
      )}
    </>
  )
}
