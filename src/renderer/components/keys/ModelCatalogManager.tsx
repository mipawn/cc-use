import { useCallback, useMemo, useState } from 'react'
import { Button, Checkbox, Input, Select, Tag, Tooltip, Typography } from 'antd'
import { CheckOutlined, DeleteOutlined, EditOutlined, PlusOutlined } from '@ant-design/icons'
import { useTranslation } from 'react-i18next'
import type { ModelApiProtocol } from '@shared/types'
import {
  formatTokenCount,
  normalizeEfforts,
  REASONING_EFFORT_OPTIONS,
  type CatalogMode,
  type ClientCatalog,
  type ClientModel,
  type ClientModelConfig,
} from '../../utils/modelMapping'
import { useModelEditorActions, type ModelEditorActions } from './ModelEditorView'
import styles from './ModelMappingEditor.module.css'

const { Text } = Typography
const EMPTY_MODELS: ClientModel[] = []
const EFFORT_OPTION_ITEMS = REASONING_EFFORT_OPTIONS.map((effort) => ({
  value: effort,
  label: effort,
}))

const MODEL_API_PROTOCOLS: ModelApiProtocol[] = [
  'openai-responses',
  'openai-completions',
  'anthropic-messages',
  'google-generative-ai',
]

const unique = (models: ClientModel[]) => [
  ...new Map(models.map((model) => [model.id, model])).values(),
]

const positiveInt = (value: unknown): number | undefined =>
  typeof value === 'number' && Number.isInteger(value) && value > 0 ? value : undefined

const parseOptionalTokens = (raw: string): number | undefined => {
  const digits = raw.replace(/[,\s_]/gu, '')
  if (!digits) return undefined
  const parsed = Number(digits)
  return Number.isInteger(parsed) && parsed > 0 ? parsed : undefined
}

const mergeEffectiveModel = (
  configured: ClientModel | undefined,
  supplied: ClientModel | undefined,
  fallback: ClientModel,
): ClientModel => {
  const base = configured ?? fallback
  const trimmedId = base.id.trim()
  const contextWindow =
    positiveInt(configured?.contextWindow) ?? positiveInt(supplied?.contextWindow)
  const maxOutputTokens =
    positiveInt(configured?.maxOutputTokens) ?? positiveInt(supplied?.maxOutputTokens)
  const supportsImage =
    typeof configured?.supportsImage === 'boolean'
      ? configured.supportsImage
      : typeof supplied?.supportsImage === 'boolean'
        ? supplied.supportsImage
        : undefined
  const reasoningDisabled = configured?.supportsReasoning === false
  const reasoningEfforts = reasoningDisabled
    ? undefined
    : (normalizeEfforts(configured?.reasoningEfforts) ??
      normalizeEfforts(supplied?.reasoningEfforts))
  const supportsReasoning =
    typeof configured?.supportsReasoning === 'boolean'
      ? configured.supportsReasoning
      : typeof supplied?.supportsReasoning === 'boolean'
        ? supplied.supportsReasoning
        : reasoningEfforts
          ? true
          : undefined
  const api = configured?.api ?? supplied?.api ?? undefined
  return {
    id: trimmedId,
    displayName: base.displayName.trim() || trimmedId,
    ...(contextWindow !== undefined ? { contextWindow } : {}),
    ...(maxOutputTokens !== undefined ? { maxOutputTokens } : {}),
    ...(supportsImage !== undefined ? { supportsImage } : {}),
    ...(supportsReasoning !== undefined ? { supportsReasoning } : {}),
    ...(reasoningEfforts !== undefined ? { reasoningEfforts } : {}),
    ...(api ? { api } : {}),
  }
}

export interface ModelManualEntry {
  id: string
  displayName: string
}
export interface ModelCatalogDraft {
  strategy: CatalogMode
  models: ClientModel[]
  manual: ModelManualEntry | null
  search: string
  selectedOnly: boolean
}
interface Props {
  label: string
  value: ClientModelConfig
  initialDraft?: ModelCatalogDraft
  catalog?: ClientCatalog
  /** Optional async metadata enrichment when adding a model manually. */
  onEnrichManualModel?: (model: ClientModel) => Promise<ClientModel>
  /** Provider management persists a list, not a client's runtime catalog strategy. */
  providerManagement?: boolean
  disabled?: boolean
  onCommit: (patch: Pick<ClientModelConfig, 'catalogMode' | 'models'>) => void
  onBack: (draft: ModelCatalogDraft, dirty: boolean) => void
  onActionsChange: (actions: ModelEditorActions | null) => void
}
export default function ModelCatalogManager({
  value,
  initialDraft,
  catalog,
  onEnrichManualModel,
  providerManagement = false,
  disabled = false,
  onCommit,
  onBack,
  onActionsChange,
}: Props) {
  const { t } = useTranslation()
  const strategy = initialDraft?.strategy ?? value.catalogMode
  const [models, setModels] = useState<ClientModel[]>(initialDraft?.models ?? value.models)
  const [manual, setManual] = useState<ModelManualEntry | null>(initialDraft?.manual ?? null)
  const [renaming, setRenaming] = useState<string>()
  const [search, setSearch] = useState(initialDraft?.search ?? '')
  const [selectedOnly, setSelectedOnly] = useState(initialDraft?.selectedOnly ?? false)
  const [onlyNew, setOnlyNew] = useState(false)
  const [error, setError] = useState('')

  const base = catalog?.models ?? EMPTY_MODELS
  const suppliedById = useMemo(() => new Map(base.map((model) => [model.id, model])), [base])
  const rows = useMemo(() => unique([...base, ...models]), [base, models])
  const ids = useMemo(() => new Set(models.map((model) => model.id)), [models])
  const suppliedIds = useMemo(() => new Set(base.map((model) => model.id)), [base])

  const setOne = (model: ClientModel) => setModels((previous) => unique([...previous, model]))
  const removeOne = (id: string) =>
    setModels((previous) => previous.filter((model) => model.id !== id))
  const replaceOne = (model: ClientModel) =>
    setModels((previous) => unique([...previous.filter((entry) => entry.id !== model.id), model]))

  const confirm = useCallback(() => {
    if (disabled) return
    // Keep selection independently of strategy. Provider mode ignores it at runtime,
    // but a later explicit switch must not destroy the user's selection draft.
    const next = models.map((entry) =>
      providerManagement
        ? {
            ...entry,
            id: entry.id.trim(),
            displayName: entry.displayName.trim() || entry.id.trim(),
          }
        : mergeEffectiveModel(entry, suppliedById.get(entry.id.trim()), entry),
    )
    if (!providerManagement && strategy === 'custom' && !next.length) {
      setError(t('keys.clientModelsRequired'))
      return
    }
    if (next.some(({ id }) => !id || /\s/u.test(id) || /^https?:\/\//iu.test(id))) {
      setError(t('keys.clientModelIdRequired'))
      return
    }
    if (new Set(next.map(({ id }) => id)).size !== next.length) {
      setError(t('keys.clientModelDuplicate'))
      return
    }
    onCommit({ catalogMode: strategy, models: next })
  }, [disabled, models, providerManagement, strategy, suppliedById, t, onCommit])

  const back = useCallback(() => {
    const dirty =
      strategy !== value.catalogMode ||
      JSON.stringify(models) !== JSON.stringify(value.models) ||
      Boolean(manual && (manual.id.trim() || manual.displayName.trim()))
    onBack({ strategy, models, manual, search, selectedOnly }, dirty)
  }, [strategy, value.catalogMode, value.models, models, manual, search, selectedOnly, onBack])

  useModelEditorActions(onActionsChange, {
    confirm,
    back,
    confirmText: t(providerManagement ? 'keys.catalogSave' : 'keys.applyModelDraft'),
  })

  const modelApiOptions = useMemo(
    () =>
      MODEL_API_PROTOCOLS.map((protocol) => ({
        value: protocol,
        label: t(`keys.modelApiOptions.${protocol}`),
      })),
    [t],
  )

  const newFetchedModels = useMemo(
    () => base.filter((model) => !ids.has(model.id)),
    [base, ids],
  )

  const matchesSearch = (model: ClientModel) =>
    `${model.id} ${model.displayName} ${models.find((entry) => entry.id === model.id)?.displayName ?? ''}`
      .toLowerCase()
      .includes(search.trim().toLowerCase())

  const visible = rows.filter(
    (model) => (!selectedOnly || ids.has(model.id)) && matchesSearch(model),
  )

  const savedVisible = models.filter(matchesSearch)
  const fetchedVisible = base.filter((model) => (!onlyNew || !ids.has(model.id)) && matchesSearch(model))

  const addManual = () => {
    if (disabled) return
    const id = manual?.id.trim() ?? ''
    if (!id || /\s/u.test(id) || /^https?:\/\//iu.test(id)) {
      setError(t('keys.clientModelIdRequired'))
      return
    }
    if (ids.has(id)) {
      setError(t('keys.clientModelDuplicate'))
      return
    }
    const supplied = base.find((model) => model.id === id)
    const draftModel = mergeEffectiveModel(
      { id, displayName: manual?.displayName.trim() || id },
      supplied,
      { id, displayName: manual?.displayName.trim() || id },
    )
    setOne(draftModel)
    setManual(null)
    setSearch('')
    setError('')
    if (onEnrichManualModel) {
      void onEnrichManualModel(draftModel)
        .then((enriched) => {
          setModels((previous) =>
            previous.map((current) => {
              if (current.id !== id) return current
              const displayName =
                current.displayName.trim() && current.displayName.trim() !== id
                  ? current.displayName
                  : enriched.displayName || id
              return mergeEffectiveModel({ ...current, displayName }, enriched, current)
            }),
          )
        })
        .catch(() => {
          // Keep manual draft untouched if models.dev enrichment fails.
        })
    }
  }

  const renderInlineEditor = (
    model: ClientModel,
    configured: ClientModel | undefined,
    effective: ClientModel,
  ) => (
    <div className={styles.inlineEditFields}>
      <Input
        size='small'
        autoFocus
        disabled={disabled}
        value={configured?.displayName ?? model.displayName}
        placeholder={t('keys.clientModelNamePlaceholder')}
        aria-label={`${model.id} ${t('keys.clientModelName')}`}
        onChange={(event) => replaceOne({ ...(configured ?? model), displayName: event.target.value })}
        onPressEnter={() => setRenaming(undefined)}
      />
      <div className={styles.capacityInputs}>
        <Input
          size='small'
          disabled={disabled}
          value={
            configured?.contextWindow !== undefined
              ? String(configured.contextWindow)
              : effective.contextWindow !== undefined
                ? String(effective.contextWindow)
                : ''
          }
          placeholder={t('keys.contextWindowPlaceholder')}
          aria-label={`${model.id} ${t('keys.contextWindow')}`}
          onChange={(event) =>
            replaceOne({
              ...(configured ?? model),
              contextWindow: parseOptionalTokens(event.target.value),
            })
          }
          onPressEnter={() => setRenaming(undefined)}
        />
        <Input
          size='small'
          disabled={disabled}
          value={
            configured?.maxOutputTokens !== undefined
              ? String(configured.maxOutputTokens)
              : effective.maxOutputTokens !== undefined
                ? String(effective.maxOutputTokens)
                : ''
          }
          placeholder={t('keys.maxOutputTokensPlaceholder')}
          aria-label={`${model.id} ${t('keys.maxOutputTokens')}`}
          onChange={(event) =>
            replaceOne({
              ...(configured ?? model),
              maxOutputTokens: parseOptionalTokens(event.target.value),
            })
          }
          onPressEnter={() => setRenaming(undefined)}
        />
        <Checkbox
          checked={effective.supportsImage === true}
          indeterminate={effective.supportsImage === undefined}
          disabled={disabled}
          aria-label={`${model.id} ${t('keys.supportsImage')}`}
          onChange={(event) =>
            replaceOne({
              ...(configured ?? model),
              supportsImage: event.target.checked,
            })
          }
        >
          {t('keys.supportsImageShort')}
        </Checkbox>
        <Select
          mode='multiple'
          size='small'
          allowClear
          disabled={disabled}
          className={styles.effortSelect}
          value={effective.reasoningEfforts ?? []}
          placeholder={t('keys.reasoningEffortsPlaceholder')}
          aria-label={`${model.id} ${t('keys.reasoningEfforts')}`}
          options={EFFORT_OPTION_ITEMS}
          onChange={(nextEfforts) => {
            const cleaned = normalizeEfforts(nextEfforts)
            replaceOne({
              ...(configured ?? model),
              reasoningEfforts: cleaned,
              supportsReasoning: cleaned ? true : false,
            })
          }}
        />
        <Select
          size='small'
          allowClear
          disabled={disabled}
          className={styles.effortSelect}
          value={effective.api ?? undefined}
          placeholder={t('keys.modelApi')}
          aria-label={`${model.id} ${t('keys.modelApi')}`}
          options={modelApiOptions}
          onChange={(nextApi: ModelApiProtocol | undefined) => {
            replaceOne({
              ...(configured ?? model),
              api: nextApi ?? undefined,
            })
          }}
        />
        <Button size='small' type='link' onClick={() => setRenaming(undefined)}>
          {t('common.confirm')}
        </Button>
      </div>
    </div>
  )

  return (
    <div className={styles.manager}>
      {!providerManagement && (
        <Text type='secondary' className={styles.inlineNotice}>
          {t('keys.savedCatalogHint')}
        </Text>
      )}
      <div className={styles.managerToolbar}>
        <Input
          value={search}
          allowClear
          placeholder={t('keys.searchModels')}
          aria-label={t('keys.searchModels')}
          onChange={(event) => setSearch(event.target.value)}
        />
        {!providerManagement && (
          <Checkbox
            checked={selectedOnly}
            aria-label={t('keys.selectedOnly')}
            onChange={(event) => setSelectedOnly(event.target.checked)}
          >
            {t('keys.selectedOnly')}
          </Checkbox>
        )}
        <Button
          size='small'
          icon={<PlusOutlined />}
          disabled={disabled || manual !== null}
          onClick={() => setManual({ id: '', displayName: '' })}
        >
          {t('keys.manualAddModel')}
        </Button>
      </div>
      {!providerManagement && (
        <div className={styles.catalogStatus}>
          <Text type='secondary'>{t('keys.selectedModelCount', { count: models.length })}</Text>
          <Button
            type='text'
            size='small'
            disabled={disabled}
            onClick={() => {
              setModels((previous) => unique([...previous, ...visible]))
              setError('')
            }}
          >
            {t('keys.selectAllModels')}
          </Button>
          <Button
            type='text'
            size='small'
            disabled={disabled}
            onClick={() => {
              const visibleIds = new Set(visible.map((model) => model.id))
              setModels((previous) => previous.filter((model) => !visibleIds.has(model.id)))
              setError('')
            }}
          >
            {t('keys.clearModels')}
          </Button>
        </div>
      )}
      {manual !== null && (
        <div className={styles.manualModelEntry}>
          <Input
            autoFocus
            disabled={disabled}
            value={manual.id}
            placeholder={t('keys.clientModelManualHint')}
            aria-label={t('keys.clientModelId')}
            onChange={(event) => setManual({ ...manual, id: event.target.value })}
            onPressEnter={(event) => {
              event.preventDefault()
              addManual()
            }}
          />
          <Input
            disabled={disabled}
            value={manual.displayName}
            placeholder={t('keys.clientModelNamePlaceholder')}
            aria-label={t('keys.clientModelName')}
            onChange={(event) => setManual({ ...manual, displayName: event.target.value })}
            onPressEnter={(event) => {
              event.preventDefault()
              addManual()
            }}
          />
          <Button disabled={disabled} onClick={addManual}>
            {t('keys.clientModelAdd')}
          </Button>
          <Button type='text' disabled={disabled} onClick={() => setManual(null)}>
            {t('common.cancel')}
          </Button>
        </div>
      )}
      {providerManagement ? (
        <>
          <div className={styles.catalogStatus}>
            <Text strong>{t('keys.savedModelsSection', { count: models.length })}</Text>
            {models.length > 0 && (
              <Button
                type='text'
                size='small'
                disabled={disabled}
                onClick={() => {
                  const visibleIds = new Set(savedVisible.map((model) => model.id))
                  setModels((previous) => previous.filter((model) => !visibleIds.has(model.id)))
                  setError('')
                }}
              >
                {t('keys.clearModels')}
              </Button>
            )}
          </div>
          <div className={styles.catalogList} aria-label={t('keys.savedModelsSection', { count: models.length })}>
            {savedVisible.map((model) => {
              const supplied = suppliedById.get(model.id)
              const effective = mergeEffectiveModel(model, supplied, model)
              const capacityLabel =
                effective.contextWindow || effective.maxOutputTokens
                  ? [
                      effective.contextWindow ? formatTokenCount(effective.contextWindow) : '—',
                      effective.maxOutputTokens ? formatTokenCount(effective.maxOutputTokens) : '—',
                    ].join(' / ')
                  : null
              const reasoningBadge = effective.reasoningEfforts?.length
                ? `${t('keys.supportsReasoningShort')} · ${effective.reasoningEfforts[0]}~${effective.reasoningEfforts[effective.reasoningEfforts.length - 1]}`
                : effective.supportsReasoning === true
                  ? t('keys.supportsReasoningShort')
                  : null
              return (
                <div className={styles.catalogRow} key={model.id} data-model-row={model.id}>
                  <div className={styles.modelIdentity}>
                    <code>{model.id}</code>
                    {renaming === model.id ? (
                      renderInlineEditor(model, model, effective)
                    ) : (
                      <Text type='secondary'>{model.displayName}</Text>
                    )}
                  </div>
                  {effective.api && <Tag>{effective.api}</Tag>}
                  {capacityLabel && (
                    <Tooltip
                      title={t('keys.modelCapacityHint', {
                        context: effective.contextWindow
                          ? effective.contextWindow.toLocaleString()
                          : '—',
                        output: effective.maxOutputTokens
                          ? effective.maxOutputTokens.toLocaleString()
                          : '—',
                      })}
                    >
                      <span className={styles.capacityBadge}>{capacityLabel}</span>
                    </Tooltip>
                  )}
                  {effective.supportsImage === true && (
                    <Tooltip title={t('keys.supportsImageHint')}>
                      <span className={styles.capabilityBadge}>{t('keys.supportsImageShort')}</span>
                    </Tooltip>
                  )}
                  {reasoningBadge && (
                    <Tooltip
                      title={
                        effective.reasoningEfforts?.length
                          ? t('keys.supportsReasoningHint', {
                              efforts: effective.reasoningEfforts.join(' / '),
                            })
                          : t('keys.supportsReasoningBasicHint')
                      }
                    >
                      <span className={styles.capabilityBadge}>{reasoningBadge}</span>
                    </Tooltip>
                  )}
                  <Tooltip title={t('keys.renameModel')}>
                    <Button
                      type='text'
                      size='small'
                      icon={<EditOutlined />}
                      disabled={disabled}
                      aria-label={`${model.id} ${t('keys.renameModel')}`}
                      onClick={() => setRenaming(renaming === model.id ? undefined : model.id)}
                    />
                  </Tooltip>
                  <Button
                    type='text'
                    size='small'
                    danger
                    disabled={disabled}
                    icon={<DeleteOutlined />}
                    aria-label={`${model.id} ${t('common.delete')}`}
                    onClick={() => {
                      setError('')
                      removeOne(model.id)
                    }}
                  />
                </div>
              )
            })}
            {!savedVisible.length && (
              <Text type='secondary' className={styles.empty}>
                {t('keys.noMatchingModels')}
              </Text>
            )}
          </div>

          {base.length > 0 && (
            <>
              <div className={styles.catalogStatus} style={{ marginTop: 12 }}>
                <div>
                  <Text strong>{t('keys.fetchedModelsSection', { count: base.length })}</Text>
                  <Text type='secondary' style={{ display: 'block', fontSize: 12 }}>
                    {t('keys.fetchedModelsHint')}
                  </Text>
                </div>
                <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                  <Checkbox
                    checked={onlyNew}
                    aria-label={t('keys.onlyNewModels')}
                    onChange={(event) => setOnlyNew(event.target.checked)}
                  >
                    {t('keys.onlyNewModels')}
                  </Checkbox>
                  {newFetchedModels.length > 0 && (
                    <Button
                      size='small'
                      icon={<PlusOutlined />}
                      disabled={disabled}
                      onClick={() => {
                        setModels((previous) => unique([...previous, ...newFetchedModels]))
                        setError('')
                      }}
                    >
                      {t('keys.addAllNewModels', { count: newFetchedModels.length })}
                    </Button>
                  )}
                </div>
              </div>
              <div
                className={styles.catalogList}
                aria-label={t('keys.fetchedModelsSection', { count: base.length })}
              >
                {fetchedVisible.map((model) => {
                  const alreadyAdded = ids.has(model.id)
                  return (
                    <div className={styles.catalogRow} key={model.id} data-fetched-row={model.id}>
                      <div className={styles.modelIdentity}>
                        <code>{model.id}</code>
                        <Text type='secondary'>{model.displayName}</Text>
                      </div>
                      {model.api && <Tag>{model.api}</Tag>}
                      {alreadyAdded ? (
                        <Tag icon={<CheckOutlined />} color='default'>
                          {t('keys.alreadyAdded')}
                        </Tag>
                      ) : (
                        <Button
                          size='small'
                          icon={<PlusOutlined />}
                          disabled={disabled}
                          onClick={() => {
                            setOne(model)
                            setError('')
                          }}
                        >
                          {t('keys.addToSaved')}
                        </Button>
                      )}
                    </div>
                  )
                })}
                {!fetchedVisible.length && (
                  <Text type='secondary' className={styles.empty}>
                    {t('keys.noMatchingModels')}
                  </Text>
                )}
              </div>
            </>
          )}
        </>
      ) : (
        <div className={styles.catalogList}>
          {visible.map((model) => {
            const configured = models.find((entry) => entry.id === model.id)
            const supplied = suppliedById.get(model.id)
            const effective = mergeEffectiveModel(configured, supplied, model)
            const effectiveContext = effective.contextWindow
            const effectiveOutput = effective.maxOutputTokens
            const effectiveImage = effective.supportsImage
            const effectiveEfforts = effective.reasoningEfforts
            const effectiveReasoning = effective.supportsReasoning
            const capacityLabel =
              effectiveContext || effectiveOutput
                ? [
                    effectiveContext ? formatTokenCount(effectiveContext) : '—',
                    effectiveOutput ? formatTokenCount(effectiveOutput) : '—',
                  ].join(' / ')
                : null
            const reasoningBadge = effectiveEfforts?.length
              ? `${t('keys.supportsReasoningShort')} · ${effectiveEfforts[0]}~${effectiveEfforts[effectiveEfforts.length - 1]}`
              : effectiveReasoning === true
                ? t('keys.supportsReasoningShort')
                : null
            const checked = Boolean(configured)
            return (
              <div className={styles.catalogRow} key={model.id} data-model-row={model.id}>
                <Checkbox
                  checked={checked}
                  disabled={disabled}
                  aria-label={model.id}
                  onChange={(event) => {
                    setError('')
                    if (event.target.checked) setOne(configured ?? model)
                    else removeOne(model.id)
                  }}
                />
                <div className={styles.modelIdentity}>
                  <code>{model.id}</code>
                  {renaming === model.id ? (
                    renderInlineEditor(model, configured, effective)
                  ) : (
                    <Text type='secondary'>{configured?.displayName || model.displayName}</Text>
                  )}
                </div>
                {capacityLabel && (
                  <Tooltip
                    title={t('keys.modelCapacityHint', {
                      context: effectiveContext ? effectiveContext.toLocaleString() : '—',
                      output: effectiveOutput ? effectiveOutput.toLocaleString() : '—',
                    })}
                  >
                    <span className={styles.capacityBadge}>{capacityLabel}</span>
                  </Tooltip>
                )}
                {effectiveImage === true && (
                  <Tooltip title={t('keys.supportsImageHint')}>
                    <span className={styles.capabilityBadge}>{t('keys.supportsImageShort')}</span>
                  </Tooltip>
                )}
                {reasoningBadge && (
                  <Tooltip
                    title={
                      effectiveEfforts?.length
                        ? t('keys.supportsReasoningHint', { efforts: effectiveEfforts.join(' / ') })
                        : t('keys.supportsReasoningBasicHint')
                    }
                  >
                    <span className={styles.capabilityBadge}>{reasoningBadge}</span>
                  </Tooltip>
                )}
                <span className={styles.cacheBadge}>
                  {t(
                    configured
                      ? !catalog || suppliedIds.has(model.id)
                        ? 'keys.catalogConfiguredShort'
                        : 'keys.catalogSavedOnly'
                      : 'keys.catalogCandidateShort',
                  )}
                </span>
                <Tooltip title={t('keys.renameModel')}>
                  <Button
                    type='text'
                    size='small'
                    icon={<EditOutlined />}
                    disabled={disabled || !checked}
                    aria-label={`${model.id} ${t('keys.renameModel')}`}
                    onClick={() => setRenaming(renaming === model.id ? undefined : model.id)}
                  />
                </Tooltip>
                {configured && (
                  <Button
                    type='text'
                    size='small'
                    danger
                    disabled={disabled}
                    icon={<DeleteOutlined />}
                    aria-label={`${model.id} ${t('common.delete')}`}
                    onClick={() => {
                      setError('')
                      removeOne(model.id)
                    }}
                  />
                )}
              </div>
            )
          })}
          {!visible.length && (
            <Text type='secondary' className={styles.empty}>
              {t('keys.noMatchingModels')}
            </Text>
          )}
        </div>
      )}
      {error && (
        <Text type='danger' className={styles.inlineNotice}>
          {error}
        </Text>
      )}
    </div>
  )
}
