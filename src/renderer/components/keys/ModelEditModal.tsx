import { useEffect, useRef, useState } from 'react'
import { Button, Input, InputNumber, Modal, Select, Space, Tag, Typography } from 'antd'
import { ThunderboltOutlined } from '@ant-design/icons'
import { useTranslation } from 'react-i18next'
import type { ModelApiProtocol } from '@shared/types'
import { useAppMessage } from '../../hooks/useAppMessage'
import {
  normalizeEfforts,
  REASONING_EFFORT_OPTIONS,
  type ClientModel,
} from '../../utils/modelMapping'

const MODEL_API_PROTOCOLS: ModelApiProtocol[] = [
  'openai-responses',
  'openai-completions',
  'anthropic-messages',
  'google-generative-ai',
]

const CONTEXT_PRESETS = [
  { label: '128K', value: 128_000 },
  { label: '200K', value: 200_000 },
  { label: '272K', value: 272_000 },
  { label: '400K', value: 400_000 },
  { label: '1M', value: 1_000_000 },
]

const OUTPUT_PRESETS = [
  { label: '8K', value: 8_192 },
  { label: '16K', value: 16_384 },
  { label: '32K', value: 32_768 },
  { label: '64K', value: 64_000 },
  { label: '128K', value: 128_000 },
]

type CapabilityTriState = 'unset' | 'yes' | 'no'

interface Props {
  open: boolean
  model: ClientModel | null
  onEnrichModel?: (model: ClientModel) => Promise<ClientModel>
  onSave: (next: ClientModel) => void
  onCancel: () => void
}

export default function ModelEditModal({
  open,
  model,
  onEnrichModel,
  onSave,
  onCancel,
}: Props) {
  const { t } = useTranslation()
  const message = useAppMessage()
  const [displayName, setDisplayName] = useState('')
  const [api, setApi] = useState<ModelApiProtocol | undefined>(undefined)
  const [contextWindow, setContextWindow] = useState<number | undefined>(undefined)
  const [maxOutputTokens, setMaxOutputTokens] = useState<number | undefined>(undefined)
  const [imageState, setImageState] = useState<CapabilityTriState>('unset')
  const [reasoningState, setReasoningState] = useState<CapabilityTriState>('unset')
  const [reasoningEfforts, setReasoningEfforts] = useState<string[]>([])
  const [enriching, setEnriching] = useState(false)
  const requestRevisionRef = useRef(0)
  const reasoningStateRef = useRef(reasoningState)
  reasoningStateRef.current = reasoningState

  useEffect(() => {
    requestRevisionRef.current += 1
    setEnriching(false)
    if (!open || !model) return
    setDisplayName(model.displayName ?? '')
    setApi(model.api ?? undefined)
    setContextWindow(model.contextWindow)
    setMaxOutputTokens(model.maxOutputTokens)
    setImageState(
      model.supportsImage === true ? 'yes' : model.supportsImage === false ? 'no' : 'unset',
    )
    const efforts = normalizeEfforts(model.reasoningEfforts) ?? []
    setReasoningEfforts(efforts)
    setReasoningState(
      model.supportsReasoning === false
        ? 'no'
        : model.supportsReasoning === true || efforts.length > 0
          ? 'yes'
          : 'unset',
    )
  }, [open, model])

  useEffect(() => {
    return () => {
      requestRevisionRef.current += 1
    }
  }, [])

  if (!model) return null

  const buildDraft = (): ClientModel => {
    const cleanedEfforts =
      reasoningState === 'yes' ? normalizeEfforts(reasoningEfforts) : undefined
    return {
      id: model.id,
      displayName: displayName.trim() || model.id,
      ...(contextWindow && contextWindow > 0 ? { contextWindow } : {}),
      ...(maxOutputTokens && maxOutputTokens > 0 ? { maxOutputTokens } : {}),
      ...(imageState === 'yes'
        ? { supportsImage: true }
        : imageState === 'no'
          ? { supportsImage: false }
          : {}),
      ...(reasoningState === 'yes'
        ? { supportsReasoning: true }
        : reasoningState === 'no'
          ? { supportsReasoning: false }
          : {}),
      ...(cleanedEfforts ? { reasoningEfforts: cleanedEfforts } : {}),
      ...(api ? { api } : {}),
    }
  }

  const handleEnrich = async () => {
    if (!onEnrichModel || enriching) return
    const revision = ++requestRevisionRef.current
    setEnriching(true)
    try {
      const enriched = await onEnrichModel(buildDraft())
      if (requestRevisionRef.current !== revision) return
      setDisplayName((prev) =>
        (!prev.trim() || prev.trim() === model.id) && enriched.displayName.trim()
          ? enriched.displayName.trim()
          : prev,
      )
      setContextWindow((prev) => prev ?? enriched.contextWindow)
      setMaxOutputTokens((prev) => prev ?? enriched.maxOutputTokens)
      setImageState((prev) =>
        prev !== 'unset'
          ? prev
          : enriched.supportsImage === true
            ? 'yes'
            : enriched.supportsImage === false
              ? 'no'
              : 'unset',
      )
      const enrichedEfforts = normalizeEfforts(enriched.reasoningEfforts) ?? []
      setReasoningState((prev) => {
        if (prev !== 'unset') return prev
        if (enriched.supportsReasoning === false) return 'no'
        if (enriched.supportsReasoning === true || enrichedEfforts.length > 0) return 'yes'
        return 'unset'
      })
      setReasoningEfforts((prev) =>
        prev.length > 0 || reasoningStateRef.current !== 'unset' ? prev : enrichedEfforts,
      )
    } catch (error) {
      if (requestRevisionRef.current === revision) {
        message.error(error instanceof Error ? error.message : String(error))
      }
    } finally {
      if (requestRevisionRef.current === revision) {
        setEnriching(false)
      }
    }
  }

  return (
    <Modal
      open={open}
      title={t('keys.editModelTitle')}
      okText={t('common.save')}
      cancelText={t('common.cancel')}
      onOk={() => onSave(buildDraft())}
      onCancel={onCancel}
      destroyOnHidden
      width={560}
    >
      <div style={{ display: 'flex', flexDirection: 'column', gap: 14, paddingTop: 6 }}>
        <div>
          <Typography.Text type='secondary' style={{ display: 'block', fontSize: 12, marginBottom: 4 }}>
            {t('keys.clientModelId')}
          </Typography.Text>
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
            <code style={{ fontFamily: 'var(--font-mono)', fontSize: 13 }}>{model.id}</code>
            {onEnrichModel && (
              <Button
                size='small'
                icon={<ThunderboltOutlined />}
                loading={enriching}
                onClick={() => void handleEnrich()}
              >
                {t('keys.enrichEmptyFields')}
              </Button>
            )}
          </div>
        </div>

        <div>
          <label
            htmlFor='model-edit-display-name'
            style={{ display: 'block', fontSize: 12, color: 'var(--ant-color-text-secondary)', marginBottom: 4 }}
          >
            {t('keys.clientModelName')}
          </label>
          <Input
            id='model-edit-display-name'
            value={displayName}
            placeholder={t('keys.clientModelNamePlaceholder')}
            onChange={(e) => setDisplayName(e.target.value)}
          />
        </div>

        <div>
          <label
            htmlFor='model-edit-api'
            style={{ display: 'block', fontSize: 12, color: 'var(--ant-color-text-secondary)', marginBottom: 4 }}
          >
            {t('keys.modelApi')}
          </label>
          <Select
            id='model-edit-api'
            allowClear
            style={{ width: '100%' }}
            value={api}
            placeholder={t('keys.modelApiAuto')}
            options={MODEL_API_PROTOCOLS.map((protocol) => ({
              value: protocol,
              label: t(`keys.modelApiOptions.${protocol}`),
            }))}
            onChange={(value) => setApi(value ?? undefined)}
          />
        </div>

        <div style={{ display: 'grid', gridTemplateColumns: 'repeat(2, minmax(0, 1fr))', gap: 12 }}>
          <div>
            <label
              htmlFor='model-edit-context'
              style={{ display: 'block', fontSize: 12, color: 'var(--ant-color-text-secondary)', marginBottom: 4 }}
            >
              {t('keys.contextWindow')}
            </label>
            <InputNumber
              id='model-edit-context'
              min={1}
              step={1024}
              style={{ width: '100%' }}
              value={contextWindow ?? null}
              placeholder={t('keys.contextWindowPlaceholder')}
              onChange={(val) => setContextWindow(typeof val === 'number' && val > 0 ? Math.floor(val) : undefined)}
            />
            <Space size={4} wrap style={{ marginTop: 6 }}>
              {CONTEXT_PRESETS.map((preset) => (
                <Tag.CheckableTag
                  key={preset.value}
                  checked={contextWindow === preset.value}
                  onChange={() => setContextWindow(preset.value)}
                >
                  {preset.label}
                </Tag.CheckableTag>
              ))}
            </Space>
          </div>

          <div>
            <label
              htmlFor='model-edit-output'
              style={{ display: 'block', fontSize: 12, color: 'var(--ant-color-text-secondary)', marginBottom: 4 }}
            >
              {t('keys.maxOutputTokens')}
            </label>
            <InputNumber
              id='model-edit-output'
              min={1}
              step={1024}
              style={{ width: '100%' }}
              value={maxOutputTokens ?? null}
              placeholder={t('keys.maxOutputTokensPlaceholder')}
              onChange={(val) => setMaxOutputTokens(typeof val === 'number' && val > 0 ? Math.floor(val) : undefined)}
            />
            <Space size={4} wrap style={{ marginTop: 6 }}>
              {OUTPUT_PRESETS.map((preset) => (
                <Tag.CheckableTag
                  key={preset.value}
                  checked={maxOutputTokens === preset.value}
                  onChange={() => setMaxOutputTokens(preset.value)}
                >
                  {preset.label}
                </Tag.CheckableTag>
              ))}
            </Space>
          </div>
        </div>

        <div>
          <label
            htmlFor='model-edit-image'
            style={{ display: 'block', fontSize: 12, color: 'var(--ant-color-text-secondary)', marginBottom: 4 }}
          >
            {t('keys.supportsImage')}
          </label>
          <Select
            id='model-edit-image'
            style={{ width: '100%' }}
            value={imageState}
            options={[
              { value: 'unset', label: t('keys.capabilityUnset') },
              { value: 'yes', label: t('keys.capabilitySupported') },
              { value: 'no', label: t('keys.capabilityUnsupported') },
            ]}
            onChange={(value) => setImageState(value)}
          />
        </div>

        <div>
          <label
            htmlFor='model-edit-reasoning'
            style={{ display: 'block', fontSize: 12, color: 'var(--ant-color-text-secondary)', marginBottom: 4 }}
          >
            {t('keys.supportsReasoning')}
          </label>
          <Select
            id='model-edit-reasoning'
            style={{ width: '100%' }}
            value={reasoningState}
            options={[
              { value: 'unset', label: t('keys.capabilityUnset') },
              { value: 'yes', label: t('keys.capabilitySupported') },
              { value: 'no', label: t('keys.capabilityUnsupported') },
            ]}
            onChange={(value) => {
              setReasoningState(value)
              if (value !== 'yes') setReasoningEfforts([])
            }}
          />
          {reasoningState === 'yes' && (
            <Select
              mode='multiple'
              allowClear
              style={{ width: '100%', marginTop: 8 }}
              value={reasoningEfforts}
              placeholder={t('keys.reasoningEffortsPlaceholder')}
              aria-label={t('keys.reasoningEfforts')}
              options={REASONING_EFFORT_OPTIONS.map((effort) => ({
                value: effort,
                label: effort,
              }))}
              onChange={(next) => setReasoningEfforts(normalizeEfforts(next) ?? [])}
            />
          )}
        </div>
      </div>
    </Modal>
  )
}
