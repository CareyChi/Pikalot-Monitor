import { ref } from 'vue'
import { isApiError, type HttpClient } from '../shared'
import { formatApiError } from './errors'

export type OAuthMode = 'login' | 'bind'

export function oauthStartUrl(provider: string, mode: OAuthMode): string {
  return `/api/v1/oauth2/${encodeURIComponent(provider)}?type=${mode}`
}

export function oauthCallbackError(value: unknown, t: (key: string) => string): string {
  if (typeof value !== 'string' || !value) return ''
  const codes = ['invalid_state', 'not_bound', 'exchange_failed', 'already_bound']
  return t(codes.includes(value) ? `oauth.errors.${value}` : 'oauth.errors.unknown')
}

export function formatUnbindError(error: unknown, t: (key: string) => string): string {
  if (isApiError(error) && error.status === 409) return t('oauth.errors.lastBinding')
  return formatApiError(error).message
}

export function createOAuthController(http: Pick<HttpClient, 'get' | 'post'>) {
  const providers = ref<string[]>([])
  const loading = ref(true)
  const loadError = ref('')
  let activeLoad: AbortController | null = null

  async function load(): Promise<boolean> {
    activeLoad?.abort()
    const request = new AbortController()
    activeLoad = request
    loading.value = true
    loadError.value = ''
    try {
      const response = await http.get<{ providers: string[] }>('/api/v1/oauth2', { signal: request.signal })
      if (request.signal.aborted) return false
      providers.value = response.providers
      return true
    } catch (error) {
      if (!request.signal.aborted) loadError.value = formatApiError(error).message
      return false
    } finally {
      if (activeLoad === request) loading.value = false
    }
  }

  async function unbind(provider: string): Promise<void> {
    await http.post(`/api/v1/oauth2/${encodeURIComponent(provider)}/unbind`)
  }

  function dispose(): void { activeLoad?.abort() }

  return { providers, loading, loadError, load, unbind, dispose }
}
