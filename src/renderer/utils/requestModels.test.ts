import { describe, expect, it } from 'vitest'
import { MISSING_MODEL_DISPLAY, resolveRequestModels } from './requestModels'

describe('resolveRequestModels', () => {
  it('shows single primary line when upstream request and response models match', () => {
    expect(
      resolveRequestModels({
        model: 'claude-sonnet-4-5',
        upstreamRequestModel: 'claude-sonnet-4-5',
        responseModel: 'claude-sonnet-4-5',
      }),
    ).toEqual({
      upstreamRequestModel: 'claude-sonnet-4-5',
      responseModel: 'claude-sonnet-4-5',
      primaryModel: 'claude-sonnet-4-5',
      secondaryKind: null,
      secondaryValue: null,
    })
  })

  it('shows response model as primary and upstream request model as secondary when mapped', () => {
    expect(
      resolveRequestModels({
        model: 'claude-sonnet-4-5-20250929',
        upstreamRequestModel: '  vendor/claude-sonnet  ',
        responseModel: '  claude-sonnet-4-5-20250929  ',
      }),
    ).toEqual({
      upstreamRequestModel: 'vendor/claude-sonnet',
      responseModel: 'claude-sonnet-4-5-20250929',
      primaryModel: 'claude-sonnet-4-5-20250929',
      secondaryKind: 'upstream',
      secondaryValue: 'vendor/claude-sonnet',
    })
  })

  it('marks missing response model on secondary line when only upstream request model exists', () => {
    expect(
      resolveRequestModels({
        model: 'gpt-5.5',
        upstreamRequestModel: 'gpt-5.5',
        responseModel: null,
      }),
    ).toEqual({
      upstreamRequestModel: 'gpt-5.5',
      responseModel: null,
      primaryModel: 'gpt-5.5',
      secondaryKind: 'response',
      secondaryValue: MISSING_MODEL_DISPLAY,
    })
  })

  it('marks missing upstream request model on secondary line when only response model exists', () => {
    expect(
      resolveRequestModels({
        model: 'claude-haiku-4-5',
        upstreamRequestModel: null,
        responseModel: 'claude-haiku-4-5',
      }),
    ).toEqual({
      upstreamRequestModel: null,
      responseModel: 'claude-haiku-4-5',
      primaryModel: 'claude-haiku-4-5',
      secondaryKind: 'upstream',
      secondaryValue: MISSING_MODEL_DISPLAY,
    })
  })

  it('falls back to legacy model with no secondary line for historical and Antigravity rows', () => {
    expect(
      resolveRequestModels({
        model: 'Gemini 4 Neon',
        upstreamRequestModel: null,
        responseModel: null,
      }),
    ).toEqual({
      upstreamRequestModel: null,
      responseModel: null,
      primaryModel: 'Gemini 4 Neon',
      secondaryKind: null,
      secondaryValue: null,
    })
  })

  it('normalizes empty and whitespace-only values to missing display', () => {
    expect(
      resolveRequestModels({
        model: '   ',
        upstreamRequestModel: '  ',
        responseModel: '',
      }),
    ).toEqual({
      upstreamRequestModel: null,
      responseModel: null,
      primaryModel: MISSING_MODEL_DISPLAY,
      secondaryKind: null,
      secondaryValue: null,
    })
  })
})
