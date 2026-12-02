import { ref } from 'vue'
import type { HttpClient } from '../shared'
import { formatApiError } from './errors'
import type { AdminNotificationGroup } from './notifications'
import type { AdminServer } from './servers'
import type { ServiceServerOption } from './services'

export type TaskType = 'cron' | 'trigger'
export type TaskCover = 'include' | 'exclude' | 'alert_node'

export interface TaskWritePayload {
  name: string
  type: TaskType
  schedule?: string
  command: string
  cover: TaskCover
  server_ids: number[]
  notification_group_id: number | null
  notify_success: boolean
}

export interface AdminTask extends Omit<TaskWritePayload, 'schedule'> {
  schedule: string | null
  id: number
  owner_id: number
  created_at: number
  updated_at: number
  last_run_at: number | null
  last_success: boolean | null
}

export interface TaskForm extends Omit<TaskWritePayload, 'schedule'> {
  schedule: string
}

export function createTaskForm(task: AdminTask | null): TaskForm {
  return {
    name: task?.name ?? '',
    type: task?.type ?? 'cron',
    schedule: task?.schedule ?? '',
    command: task?.command ?? '',
    cover: task?.cover ?? 'include',
    server_ids: [...task?.server_ids ?? []],
    notification_group_id: task?.notification_group_id ?? null,
    notify_success: task?.notify_success ?? false,
  }
}

export function validateTaskForm(form: TaskForm, t: (key: string) => string): Record<string, string> {
  const errors: Record<string, string> = {}
  if (!form.name.trim()) errors.name = t('tasks.validation.name')
  if (!form.command.trim()) errors.command = t('tasks.validation.command')
  if (form.type === 'cron') {
    if (form.schedule.trim().split(/\s+/).length !== 6) errors.schedule = t('tasks.validation.schedule')
    if (form.cover === 'alert_node') errors.cover = t('tasks.validation.cover')
  }
  return errors
}

export function buildTaskPayload(form: TaskForm): TaskWritePayload {
  const payload: TaskWritePayload = {
    name: form.name.trim(),
    type: form.type,
    command: form.command,
    cover: form.cover,
    server_ids: form.cover === 'alert_node' ? [] : [...form.server_ids],
    notification_group_id: form.notification_group_id,
    notify_success: form.notify_success,
  }
  if (form.type === 'cron') payload.schedule = form.schedule.trim()
  return payload
}

export function createTasksController(http: Pick<HttpClient, 'get' | 'post' | 'put'>) {
  const tasks = ref<AdminTask[]>([])
  const groups = ref<AdminNotificationGroup[]>([])
  const servers = ref<ServiceServerOption[]>([])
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
      const [taskList, groupList, serverList] = await Promise.all([
        http.get<AdminTask[]>('/api/v1/tasks', { signal: controller.signal }),
        http.get<AdminNotificationGroup[]>('/api/v1/notification-groups', { signal: controller.signal }),
        http.get<AdminServer[]>('/api/v1/servers', { signal: controller.signal }),
      ])
      if (controller.signal.aborted) return false
      tasks.value = taskList
      groups.value = groupList
      servers.value = serverList.map(({ id, name, supports_large_packet }) => ({ id, name, supports_large_packet }))
      return true
    } catch (error) {
      if (!controller.signal.aborted) loadError.value = formatApiError(error).message
      return false
    } finally {
      if (activeLoad === controller) loading.value = false
    }
  }

  function save(payload: TaskWritePayload, id: number | null): Promise<AdminTask> {
    return id === null
      ? http.post<AdminTask>('/api/v1/tasks', payload)
      : http.put<AdminTask>(`/api/v1/tasks/${id}`, payload)
  }

  async function remove(ids: number[]): Promise<void> {
    await http.post('/api/v1/tasks/batch-delete', { ids })
  }

  async function run(id: number): Promise<void> {
    await http.post(`/api/v1/tasks/${id}/run`)
  }

  function dispose(): void { activeLoad?.abort() }
  return { tasks, groups, servers, loading, loadError, load, save, remove, run, dispose }
}
