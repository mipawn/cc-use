import { useEffect, useRef } from 'react'
import type { ClientModel } from '../../utils/modelMapping'

export interface ModelEditorActions {
  confirm?: () => void
  back: () => void
  confirmText?: string
  mergeModels?: (incoming: ClientModel[]) => void
}

/** Keep the modal footer registered while its handlers read the latest draft. */
export function useModelEditorActions(
  onChange: (actions: ModelEditorActions | null) => void,
  actions: ModelEditorActions,
) {
  const latest = useRef(actions)
  latest.current = actions
  const hasConfirm = Boolean(actions.confirm)
  const hasMerge = Boolean(actions.mergeModels)
  const confirmText = actions.confirmText
  useEffect(() => {
    onChange({
      confirm: hasConfirm ? () => latest.current.confirm?.() : undefined,
      back: () => latest.current.back(),
      confirmText,
      ...(hasMerge ? { mergeModels: (incoming) => latest.current.mergeModels?.(incoming) } : {}),
    })
    return () => onChange(null)
  }, [onChange, confirmText, hasConfirm, hasMerge])
}
