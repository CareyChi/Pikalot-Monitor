import { ref } from 'vue'
import type { HttpClient } from '../shared'
import { formatApiError } from './errors'
import type { NotificationContentType, NotificationMethod } from './notifications'

export type DdnsProvider = 'dummy' | 'webhook' | 'cloudflare' | 'tencentcloud' | 'he'

export interface DdnsWritePayload {
  name: string
  provider: DdnsProvider
  domains: string[]
  access_id: string | null
  access_secret?: string
  max_retries: number
  enable_ipv4: boolean
  enable_ipv6: boolean
  webhook_url: string | null
  webhook_method: NotificationMethod | null
  webhook_content_type: NotificationContentType | null
  webhook_headers: string | null
  webhook_body: string | null
}

export interface AdminDdns extends Omit<DdnsWritePayload, 'access_secret'> {
  id: number
  owner_id: number
  has_access_secret: boolean
  created_at: number
  updated_at: number
}

export interface DdnsForm extends Omit<DdnsWritePayload,
  'domains' | 'max_retries' | 'access_secret' | 'access_id' | 'webhook_url' | 'webhook_method' | 'webhook_content_type' | 'webhook_headers' | 'webhook_body'
> {
  domains: string
  max_retries: string
  access_secret: string
  access_id: string
  webhook_url: string
  webhook_method: NotificationMethod
  webhook_content_type: NotificationContentType
  webhook_headers: string
  webhook_body: string
}

export function createDdnsForm(profile: AdminDdns | null): DdnsForm {
  return {
    name: profile?.name ?? '',
    provider: profile?.provider ?? 'dummy',
    domains: profile?.domains.join(', ') ?? '',
    access_id: profile?.access_id ?? '',
    access_secret: '',
    max_retries: String(profile?.max_retries ?? 3),
    enable_ipv4: profile?.enable_ipv4 ?? true,
    enable_ipv6: profile?.enable_ipv6 ?? false,
    webhook_url: profile?.webhook_url ?? '',
    webhook_method: profile?.webhook_method ?? 'GET',
    webhook_content_type: profile?.webhook_content_type ?? 'json',
    webhook_headers: profile?.webhook_headers ?? '{}',
    webhook_body: profile?.webhook_body ?? '{}',
  }
}

export function validateDdnsForm(
  form: DdnsForm,
  hasSecret: boolean,
  t: (key: string) => string,
): Record<string, string> {
  const errors: Record<string, string> = {}
  if (!form.name.trim()) errors.name = t('ddns.validation.name')
  if (form.domains.split(',').some((domain) => !domain.trim())) errors.domains = t('ddns.validation.domains')
  if (!/^\d+$/.test(form.max_retries.trim()) || !Number.isSafeInteger(Number(form.max_retries)) || Number(form.max_retries) < 1) {
    errors.max_retries = t('ddns.validation.retries')
  }
  if (form.provider === 'tencentcloud' && !form.access_id.trim()) errors.access_id = t('ddns.validation.accessId')
  if (['cloudflare', 'tencentcloud', 'he'].includes(form.provider) && !hasSecret && !form.access_secret.trim()) {
    errors.access_secret = t('ddns.validation.accessSecret')
  }
  if (form.provider === 'webhook') {
    try {
      const url = new URL(form.webhook_url)
      if (url.protocol !== 'https:' && url.protocol !== 'http:') errors.webhook_url = t('ddns.validation.url')
    } catch {
      errors.webhook_url = t('ddns.validation.url')
    }
    for (const field of ['webhook_headers', 'webhook_body'] as const) {
      try {
        const value: unknown = JSON.parse(form[field])
        if (value === null || typeof value !== 'object' || Array.isArray(value)) {
          errors[field] = t('notifications.validation.jsonObject')
        } else if (field === 'webhook_headers' && Object.values(value).some((item) => typeof item !== 'string')) {
          errors[field] = t('notifications.validation.headers')
        }
      } catch {
        errors[field] = t('notifications.validation.jsonObject')
      }
    }
  }
  return errors
}

export function buildDdnsPayload(form: DdnsForm, editing: boolean): DdnsWritePayload {
  const payload: DdnsWritePayload = {
    name: form.name.trim(), provider: form.provider,
    domains: form.domains.split(',').map((domain) => domain.trim()),
    access_id: form.access_id.trim(), max_retries: Number(form.max_retries),
    enable_ipv4: form.enable_ipv4, enable_ipv6: form.enable_ipv6,
    webhook_url: form.webhook_url.trim(), webhook_method: form.webhook_method,
    webhook_content_type: form.webhook_content_type, webhook_headers: form.webhook_headers,
    webhook_body: form.webhook_body,
  }
  if (!editing || form.access_secret !== '') payload.access_secret = form.access_secret
  return payload
}

export function createDdnsController(http: Pick<HttpClient, 'get' | 'post' | 'put'>) {
  const profiles = ref<AdminDdns[]>([])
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
      const items = await http.get<AdminDdns[]>('/api/v1/ddns', { signal: request.signal })
      if (request.signal.aborted) return false
      profiles.value = items
      return true
    } catch (error) {
      if (!request.signal.aborted) loadError.value = formatApiError(error).message
      return false
    } finally {
      if (activeLoad === request) loading.value = false
    }
  }

  function save(payload: DdnsWritePayload, id: number | null): Promise<AdminDdns> {
    return id === null ? http.post<AdminDdns>('/api/v1/ddns', payload) : http.put<AdminDdns>(`/api/v1/ddns/${id}`, payload)
  }

  async function remove(ids: number[]): Promise<void> {
    await http.post('/api/v1/ddns/batch-delete', { ids })
  }

  function dispose(): void { activeLoad?.abort() }

  return { profiles, loading, loadError, load, save, remove, dispose }
}
