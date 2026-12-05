export const MISSING_MODEL_DISPLAY = '—'

export interface RequestModelFields {
  model?: string | null
  upstreamRequestModel?: string | null
  responseModel?: string | null
}

export interface ResolvedRequestModels {
  upstreamRequestModel: string | null
  responseModel: string | null
  primaryModel: string
  secondaryKind: 'upstream' | 'response' | null
  secondaryValue: string | null
}

function normalizeModelValue(value: string | null | undefined): string | null {
  const trimmed = value?.trim()
  return trimmed ? trimmed : null
}

/**
 * Resolves display models for a request record across the statistics table and
 * detail drawer while keeping historical proxy and Antigravity rows compact.
 */
export function resolveRequestModels(record: RequestModelFields): ResolvedRequestModels {
  const upstreamRequestModel = normalizeModelValue(record.upstreamRequestModel)
  const responseModel = normalizeModelValue(record.responseModel)
  const legacyModel = normalizeModelValue(record.model)
  const primaryModel =
    responseModel ?? legacyModel ?? upstreamRequestModel ?? MISSING_MODEL_DISPLAY

  let secondaryKind: ResolvedRequestModels['secondaryKind'] = null
  let secondaryValue: string | null = null

  if (upstreamRequestModel && responseModel) {
    if (upstreamRequestModel !== responseModel) {
      secondaryKind = 'upstream'
      secondaryValue = upstreamRequestModel
    }
  } else if (upstreamRequestModel && !responseModel) {
    secondaryKind = 'response'
    secondaryValue = MISSING_MODEL_DISPLAY
  } else if (!upstreamRequestModel && responseModel) {
    secondaryKind = 'upstream'
    secondaryValue = MISSING_MODEL_DISPLAY
  }

  return {
    upstreamRequestModel,
    responseModel,
    primaryModel,
    secondaryKind,
    secondaryValue,
  }
}
