import { ref } from 'vue'
import { resolveSafeRedirect, type LoginCredentials } from '../shared'
import { formatApiError } from './errors'

export interface UseLoginFormOptions {
  login: (credentials: LoginCredentials) => Promise<unknown>
  getRedirectQuery: () => unknown
  navigate: (path: string) => Promise<unknown> | void
  t: (key: string) => string
}

export function useLoginForm(options: UseLoginFormOptions) {
  const username = ref('')
  const password = ref('')
  const submitting = ref(false)
  const formError = ref('')
  const fieldErrors = ref<Record<string, string>>({})

  function clearErrors() {
    formError.value = ''
    fieldErrors.value = {}
  }

  async function submit(): Promise<boolean> {
    if (submitting.value) {
      return false
    }

    clearErrors()

    const trimmedUsername = username.value.trim()
    const nextFieldErrors: Record<string, string> = {}
    if (!trimmedUsername) {
      nextFieldErrors.username = options.t('admin.login.usernameRequired')
    }
    if (!password.value) {
      nextFieldErrors.password = options.t('admin.login.passwordRequired')
    }
    if (Object.keys(nextFieldErrors).length > 0) {
      fieldErrors.value = nextFieldErrors
      return false
    }

    submitting.value = true
    try {
      await options.login({
        username: trimmedUsername,
        password: password.value,
      })
      const target = resolveSafeRedirect(options.getRedirectQuery())
      await options.navigate(target)
      return true
    } catch (error) {
      const formatted = formatApiError(error)
      formError.value = formatted.message
      fieldErrors.value = formatted.fieldErrors
      return false
    } finally {
      submitting.value = false
    }
  }

  return {
    username,
    password,
    submitting,
    formError,
    fieldErrors,
    clearErrors,
    submit,
  }
}
