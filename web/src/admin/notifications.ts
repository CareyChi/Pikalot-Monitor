import { ref } from 'vue'
import type { HttpClient } from '../shared'
import { formatApiError } from './errors'

export type NotificationMethod = 'GET' | 'POST' | 'PATCH' | 'DELETE' | 'PUT'
export type NotificationContentType = 'json' | 'form'

export interface NotificationWritePayload {
  name: string
  url: string
  method: NotificationMethod
  content_type: NotificationContentType
  headers: string
  body: string
  verify_tls: boolean
  format_units: boolean
  skip_test: boolean
}

export interface AdminNotification extends Omit<NotificationWritePayload, 'skip_test'> {
  id: number
  owner_id: number
  created_at: number
  updated_at: number
  group_ids: number[]
}

export interface NotificationGroupWritePayload {
  name: string
  notification_ids: number[]
}

export interface AdminNotificationGroup extends NotificationGroupWritePayload {
  id: number
  owner_id: number
  created_at: number
  updated_at: number
}

export function createNotificationForm(notification: AdminNotification | null): NotificationWritePayload {
  if (notification) {
    return {
      name: notification.name,
      url: notification.url,
      method: notification.method,
      content_type: notification.content_type,
      headers: notification.headers,
      body: notification.body,
      verify_tls: notification.verify_tls,
      format_units: notification.format_units,
      skip_test: false,
    }
  }
  return {
    name: '',
    url: '',
    method: 'GET',
    content_type: 'json',
    headers: '{}',
    body: '{}',
    verify_tls: true,
    format_units: false,
    skip_test: false,
  }
}

export function validateNotificationForm(
  form: NotificationWritePayload,
  t: (key: string) => string,
): Record<string, string> {
  const errors: Record<string, string> = {}
  if (!form.name.trim()) errors.name = t('notifications.validation.name')
  try {
    const url = new URL(form.url)
    if (url.protocol !== 'http:' && url.protocol !== 'https:') {
      errors.url = t('notifications.validation.url')
    }
  } catch {
    errors.url = t('notifications.validation.url')
  }
  for (const field of ['headers', 'body'] as const) {
    try {
      const value: unknown = JSON.parse(form[field])
      if (value === null || typeof value !== 'object' || Array.isArray(value)) {
        errors[field] = t('notifications.validation.jsonObject')
      } else if (field === 'headers' && Object.values(value).some((item) => typeof item !== 'string')) {
        errors[field] = t('notifications.validation.headers')
      }
    } catch {
      errors[field] = t('notifications.validation.jsonObject')
    }
  }
  return errors
}

export function buildNotificationPayload(form: NotificationWritePayload): NotificationWritePayload {
  return { ...form, name: form.name.trim(), url: form.url.trim() }
}

export function createNotificationGroupForm(
  group: AdminNotificationGroup | null,
  notifications: AdminNotification[],
): NotificationGroupWritePayload {
  const availableIds = new Set(notifications.map((item) => item.id))
  return {
    name: group?.name ?? '',
    notification_ids: group ? group.notification_ids.filter((id) => availableIds.has(id)) : [],
  }
}

export function createNotificationsController(http: Pick<HttpClient, 'get' | 'post' | 'put'>) {
  const notifications = ref<AdminNotification[]>([])
  const groups = ref<AdminNotificationGroup[]>([])
  const loading = ref(true)
  const loadError = ref('')
  let activeLoad: AbortController | null = null

  async function load(): Promise<boolean> {
    activeLoad?.abort()
    const controller = new AbortController()
    activeLoad = controller
    loading.value = true
    loadError.value = ''
    try {
      const [notificationList, groupList] = await Promise.all([
        http.get<AdminNotification[]>('/api/v1/notifications', { signal: controller.signal }),
        http.get<AdminNotificationGroup[]>('/api/v1/notification-groups', { signal: controller.signal }),
      ])
      if (controller.signal.aborted) return false
      notifications.value = notificationList
      groups.value = groupList
      return true
    } catch (error) {
      if (!controller.signal.aborted) loadError.value = formatApiError(error).message
      return false
    } finally {
      if (activeLoad === controller) loading.value = false
    }
  }

  function saveNotification(payload: NotificationWritePayload, id: number | null): Promise<AdminNotification> {
    return id === null
      ? http.post<AdminNotification>('/api/v1/notifications', payload)
      : http.put<AdminNotification>(`/api/v1/notifications/${id}`, payload)
  }

  function saveGroup(payload: NotificationGroupWritePayload, id: number | null): Promise<AdminNotificationGroup> {
    return id === null
      ? http.post<AdminNotificationGroup>('/api/v1/notification-groups', payload)
      : http.put<AdminNotificationGroup>(`/api/v1/notification-groups/${id}`, payload)
  }

  async function deleteNotifications(ids: number[]): Promise<void> {
    await http.post('/api/v1/notifications/batch-delete', { ids })
  }

  async function deleteGroups(ids: number[]): Promise<void> {
    await http.post('/api/v1/notification-groups/batch-delete', { ids })
  }

  function dispose(): void {
    activeLoad?.abort()
  }

  return { notifications, groups, loading, loadError, load, saveNotification, saveGroup, deleteNotifications, deleteGroups, dispose }
}
