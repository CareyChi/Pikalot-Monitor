import { isApiError } from '../shared'
import { text, hasText } from '../copy'

export interface FormattedApiError {
  message: string
  fieldErrors: Record<string, string>
}

function translateErrorCode(code: string, fallback: string): string {
  const key = `errors.${code}`
  if (hasText(key)) {
    return text(key)
  }
  return fallback || code
}

/**
 * 按 docs/dev-web.md §5.2 格式化接口错误：
 * 按 code 与 fields 显示对应错误文案，detail 原样附在后面。
 */
export function formatApiError(error: unknown): FormattedApiError {
  if (!isApiError(error)) {
    const fallback = error instanceof Error && error.message ? error.message : translateErrorCode('INTERNAL', 'Internal error')
    return { message: fallback, fieldErrors: {} }
  }

  const base = translateErrorCode(error.code, error.message)
  const detail = error.detail?.trim()
  const message = detail ? `${base}: ${detail}` : base

  const fieldErrors: Record<string, string> = {}
  if (error.fields) {
    for (const [field, value] of Object.entries(error.fields)) {
      fieldErrors[field] = translateErrorCode(value, value)
    }
  }

  return { message, fieldErrors }
}
