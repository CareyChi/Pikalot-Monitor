import { ref } from 'vue'
import type { HttpClient } from '../shared'
import { parseResourceIds } from './alertRules'
import { formatApiError } from './errors'

export const API_TOKEN_SCOPES = [
  ...['read', 'delete', '*'].map((action) => `pikalot:inventory:${action}`),
  ...['read', 'write', 'delete', 'exec', '*'].map((action) => `pikalot:server:${action}`),
  ...['read', 'write', 'delete', '*'].map((action) => `pikalot:service:${action}`),
  ...['read', 'write', 'delete', 'exec', '*'].map((action) => `pikalot:cron:${action}`),
  ...['alertrule', 'notification', 'notification-group', 'ddns', 'nat'].flatMap((resource) =>
    ['read', 'write', 'delete', '*'].map((action) => `pikalot:${resource}:${action}`),
  ),
  'pikalot:admin:*',
  'pikalot:*',
]

export interface AdminApiToken {
  id: number
  name: string
  scopes: string[]
  server_ids: number[]
  expires_at: number | null
  last_used_at: number | null
}

export interface ApiTokenCreatePayload {
  name: string
  scopes: string[]
  server_ids: number[]
  expires_in_days: number
}

export interface CreatedApiToken {
  id: number
  token: string
}

export interface ApiTokenForm {
  name: string
  scopes: string[]
  server_ids: string
  expires_in_days: string
}

export function createApiTokenForm(): ApiTokenForm {
  return { name: '', scopes: [], server_ids: '', expires_in_days: '90' }
}

export function validateApiTokenForm(form: ApiTokenForm, t: (key: string) => string): Record<string, string> {
  const errors: Record<string, string> = {}
  if (!form.name.trim() || new TextEncoder().encode(form.name.trim()).length > 128) errors.name = t('apiTokens.validation.name')
  if (form.scopes.length < 1 || form.scopes.length > 32 || form.scopes.some((scope) => !API_TOKEN_SCOPES.includes(scope))) {
    errors.scopes = t('apiTokens.validation.scopes')
  }
  const ids = parseResourceIds(form.server_ids)
  if (ids === null || ids.length > 1000) errors.server_ids = t('apiTokens.validation.servers')
  if (!/^\d+$/.test(form.expires_in_days.trim()) || !Number.isInteger(Number(form.expires_in_days)) || Number(form.expires_in_days) > 3650) {
    errors.expires_in_days = t('apiTokens.validation.expiry')
  }
  return errors
}

export function buildApiTokenPayload(form: ApiTokenForm): ApiTokenCreatePayload {
  return {
    name: form.name.trim(), scopes: [...form.scopes],
    server_ids: form.server_ids.trim() ? form.server_ids.split(',').map((id) => Number(id.trim())) : [],
    expires_in_days: Number(form.expires_in_days),
  }
}

export function createApiTokensController(http: Pick<HttpClient, 'get' | 'post' | 'delete'>) {
  const tokens = ref<AdminApiToken[]>([])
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
      const items = await http.get<AdminApiToken[]>('/api/v1/api-tokens', { signal: request.signal })
      if (request.signal.aborted) return false
      tokens.value = items
      return true
    } catch (error) {
      if (!request.signal.aborted) loadError.value = formatApiError(error).message
      return false
    } finally {
      if (activeLoad === request) loading.value = false
    }
  }

  function create(payload: ApiTokenCreatePayload): Promise<CreatedApiToken> {
    return http.post<CreatedApiToken>('/api/v1/api-tokens', payload)
  }

  async function revoke(id: number): Promise<void> {
    await http.delete(`/api/v1/api-tokens/${id}`)
  }

  function dispose(): void { activeLoad?.abort() }

  return { tokens, loading, loadError, load, create, revoke, dispose }
}
