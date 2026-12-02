import { ref } from 'vue'
import type { HttpClient } from '../shared'
import { formatApiError } from './errors'
import { parseHostPort } from './settings'

export interface NatWritePayload {
  name: string
  server_id: number
  local_address: string
  domain: string
  enabled: boolean
}

export interface AdminNat extends NatWritePayload {
  id: number
  owner_id: number
  created_at: number
  updated_at: number
}

export interface NatForm extends Omit<NatWritePayload, 'server_id'> {
  server_id: string
}

export function createNatForm(rule: AdminNat | null): NatForm {
  return {
    name: rule?.name ?? '', server_id: rule ? String(rule.server_id) : '',
    local_address: rule?.local_address ?? '', domain: rule?.domain ?? '', enabled: rule?.enabled ?? true,
  }
}

export function normalizeNatDomain(raw: string): string | null {
  const domain = raw.trim().toLowerCase().replace(/\.$/, '')
  if (!domain || domain.length > 253 || domain === 'localhost' || !/[a-z]/.test(domain.split('.').at(-1) ?? '')) return null
  return domain.split('.').every((label) => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label)) ? domain : null
}

export function validateNatForm(form: NatForm, t: (key: string) => string): Record<string, string> {
  const errors: Record<string, string> = {}
  if (!form.name.trim()) errors.name = t('nat.validation.name')
  if (!/^\d+$/.test(form.server_id.trim()) || !Number.isSafeInteger(Number(form.server_id)) || Number(form.server_id) < 1) {
    errors.server_id = t('nat.validation.server')
  }
  const address = parseHostPort(form.local_address)
  if (!address || /[/\\?#@]/.test(address.host)) errors.local_address = t('nat.validation.localAddress')
  if (normalizeNatDomain(form.domain) === null) errors.domain = t('nat.validation.domain')
  return errors
}

export function buildNatPayload(form: NatForm): NatWritePayload {
  return {
    name: form.name.trim(), server_id: Number(form.server_id),
    local_address: form.local_address.trim(), domain: form.domain.trim().toLowerCase().replace(/\.$/, ''), enabled: form.enabled,
  }
}

export function createNatController(http: Pick<HttpClient, 'get' | 'post' | 'put'>) {
  const rules = ref<AdminNat[]>([])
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
      const items = await http.get<AdminNat[]>('/api/v1/nat', { signal: request.signal })
      if (request.signal.aborted) return false
      rules.value = items
      return true
    } catch (error) {
      if (!request.signal.aborted) loadError.value = formatApiError(error).message
      return false
    } finally {
      if (activeLoad === request) loading.value = false
    }
  }

  function save(payload: NatWritePayload, id: number | null): Promise<AdminNat> {
    return id === null ? http.post<AdminNat>('/api/v1/nat', payload) : http.put<AdminNat>(`/api/v1/nat/${id}`, payload)
  }

  async function remove(ids: number[]): Promise<void> {
    await http.post('/api/v1/nat/batch-delete', { ids })
  }

  function dispose(): void { activeLoad?.abort() }

  return { rules, loading, loadError, load, save, remove, dispose }
}
