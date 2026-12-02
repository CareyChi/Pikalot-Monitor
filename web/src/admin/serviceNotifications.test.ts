import { beforeEach, describe, expect, test, vi } from 'vitest'
import { createSSRApp, h, type Component } from 'vue'
import { renderToString, type SSRContext } from 'vue/server-renderer'
import { createMemoryHistory, createRouter } from 'vue-router'
import { i18n } from '../i18n'
import { ApiError } from '../shared'
import ServiceFormDialog from './components/ServiceFormDialog.vue'
import ServicesPage from './pages/ServicesPage.vue'
import {
  buildServiceWritePayload, createDefaultServiceForm, createEditServiceForm,
  createServicesController, validateServiceForm,
  type AdminService, type ServiceFormState,
} from './services'

vi.mock('reka-ui', async (importOriginal) => {
  const actual = await importOriginal<typeof import('reka-ui')>()
  const portal = {
    setup(_props: unknown, { slots }: { slots: { default?: () => unknown } }) {
      return () => slots.default?.()
    },
  }
  return { ...actual, DialogPortal: portal, SelectPortal: portal, ComboboxPortal: portal }
})

const pageHttp = { get: vi.fn(), post: vi.fn(), put: vi.fn() }
vi.mock('./http', () => ({ useAdminHttp: () => pageHttp }))
const defaults = { default_packet_size: 1200, default_probe_mode: 'large' as const }
const group = { id: 3, owner_id: 1, name: 'Example group', notification_ids: [], created_at: 0, updated_at: 0 }

function makeService(overrides: Partial<AdminService> = {}): AdminService {
  return {
    id: 1,
    owner_id: 1,
    created_at: 1767225600000,
    updated_at: 1767225600000,
    name: 'Example HTTPS',
    weight: 10,
    type: 'http',
    target: 'https://status.example.com/health',
    operator: 'other', ip_family: 'ipv4',
    interval_secs: 30,
    probe_mode: null,
    cover: 'exclude',
    server_ids: [2],
    hidden_for_guest: false,
    notification_group_id: null,
    notify_failure: false,
    max_latency_ms: 0,
    min_latency_ms: 0,
    notify_latency: false,
    enable_trigger_tasks: false,
    failure_task_ids: [],
    recover_task_ids: [],
    certificate: {
      not_after: 1798761600000,
      issuer: 'Example CA',
      sha256: 'abc123def456',
    },
    ...overrides,
  }
}


function serviceWithNotifications(): AdminService {
  return makeService({
    notification_group_id: 3, notify_failure: true, max_latency_ms: 200,
    min_latency_ms: 15, notify_latency: true, enable_trigger_tasks: true,
    failure_task_ids: [4, 5], recover_task_ids: [6],
  })
}

function dataResponse(path: string): Promise<unknown> {
  if (path === '/api/v1/services') return Promise.resolve([serviceWithNotifications()])
  if (path === '/api/v1/settings') return Promise.resolve(defaults)
  if (path === '/api/v1/notification-groups') return Promise.resolve([group])
  return Promise.resolve([])
}

async function renderComponent<T>(component: Component, props: Record<string, unknown> = {}, load = false) {
  let vm: T | null = null
  const app = createSSRApp({ render: () => h(component, props) })
  app.use(i18n)
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [{ path: '/', component: { render: () => null } }],
  })
  await router.push('/')
  app.use(router)
  app.mixin({
    created() {
      const internal = (this as unknown as { $: { type: unknown; setupState: unknown } }).$
      if (internal.type === component) vm = internal.setupState as T
    },
    async serverPrefetch() {
      const internal = (this as unknown as {
        $: { type: unknown; setupState: { controller?: { load: () => Promise<boolean> } } }
      }).$
      if (load && internal.type === component) await internal.setupState.controller?.load()
    },
  })
  const context: SSRContext = {}
  const main = await renderToString(app, context)
  return { html: main + Object.values(context.teleports ?? {}).join(''), vm: vm! }
}


beforeEach(() => {
  vi.clearAllMocks()
  pageHttp.get.mockImplementation(dataResponse)
  pageHttp.post.mockReset()
  pageHttp.put.mockReset()
  i18n.global.locale.value = 'zh-CN'
})

describe('P5 服务通知和触发字段', () => {
  test('新建字段默认关闭、阈值为 0，原探测默认值保持', () => {
    const form = createDefaultServiceForm(defaults)
    expect(form).toMatchObject({
      notification_group_id: null, notify_failure: false, max_latency_ms: '0', min_latency_ms: '0',
      notify_latency: false, enable_trigger_tasks: false, failure_task_ids: '', recover_task_ids: '',
      probe_mode: 'large', packet_size: '', interval_secs: '30', cover: 'exclude',
    })
  })

  test('编辑往返 8 个字段，即使关闭触发也保留任务选择，原服务对象不变', () => {
    const original = serviceWithNotifications()
    const form = createEditServiceForm(original, defaults)
    expect(form.failure_task_ids).toBe('4, 5')
    form.enable_trigger_tasks = false
    form.failure_task_ids = '5, 7'
    form.min_latency_ms = '0'
    const payload = buildServiceWritePayload(form)
    expect(payload).toMatchObject({
      notification_group_id: 3, notify_failure: true, max_latency_ms: 200, min_latency_ms: 0,
      notify_latency: true, enable_trigger_tasks: false, failure_task_ids: [5, 7], recover_task_ids: [6],
      name: original.name, target: original.target, server_ids: [2], hidden_for_guest: false,
    })
    expect(payload).not.toHaveProperty('certificate')
    expect(original.failure_task_ids).toEqual([4, 5])
  })

  test('延迟限制为非负整数，任务 ID 拒绝非法和超出安全整数的值', () => {
    const form = createEditServiceForm(serviceWithNotifications(), defaults)
    expect(validateServiceForm(form, (key) => key)).toEqual({})
    form.max_latency_ms = '-1'
    form.min_latency_ms = '1.5'
    form.failure_task_ids = '4,'
    form.recover_task_ids = '9007199254740992'
    expect(Object.keys(validateServiceForm(form, (key) => key)).sort()).toEqual([
      'failure_task_ids', 'max_latency_ms', 'min_latency_ms', 'recover_task_ids',
    ])
    form.max_latency_ms = ''
    expect(validateServiceForm(form, (key) => key)).toHaveProperty('max_latency_ms')
  })

  test('控制器加载通知组并保留系统默认值，通知组加载失败不覆盖原值', async () => {
    const controller = createServicesController({ http: pageHttp })
    expect(await controller.load()).toBe(true)
    expect(controller.groups.value).toEqual([group])
    expect(controller.defaults.value).toEqual(defaults)
    expect(pageHttp.get).toHaveBeenCalledWith('/api/v1/notification-groups')
    pageHttp.get.mockImplementation((path: string) => path === '/api/v1/notification-groups'
      ? Promise.reject(new Error('fixture groups unavailable')) : dataResponse(path))
    expect(await controller.load()).toBe(false)
    expect(controller.groups.value).toEqual([group])
    expect(controller.services.value).toEqual([serviceWithNotifications()])
    expect(controller.loadError.value).toBe('fixture groups unavailable')
  })

  test('服务端引用字段错误显示在对应任务输入，失败保留表单和成功前不关闭', async () => {
    const save = vi.fn().mockRejectedValueOnce(new ApiError({
      status: 422, code: 'VALIDATION_FAILED', message: 'Invalid reference',
      fields: { 'failure_task_ids.0': 'Task missing', notification_group_id: 'Group missing' },
    })).mockResolvedValueOnce(serviceWithNotifications())
    const changed = vi.fn()
    const { vm } = await renderComponent<{
      form: ServiceFormState
      fieldErrors: Record<string, string>
      taskFieldError: (field: string) => string
      handleSubmit: () => Promise<boolean>
    }>(ServiceFormDialog, {
      open: true, service: serviceWithNotifications(), groups: [group], servers: [], defaults,
      onSubmitService: save, 'onUpdate:open': changed,
    })
    expect(await vm.handleSubmit()).toBe(false)
    expect(vm.taskFieldError('failure_task_ids')).toBe('Task missing')
    expect(vm.fieldErrors.notification_group_id).toBe('Group missing')
    expect(vm.form.failure_task_ids).toBe('4, 5')
    expect(changed).not.toHaveBeenCalled()
    expect(await vm.handleSubmit()).toBe(true)
    expect(save).toHaveBeenLastCalledWith(expect.objectContaining({
      notification_group_id: 3, notify_failure: true, max_latency_ms: 200, min_latency_ms: 15,
      notify_latency: true, enable_trigger_tasks: true, failure_task_ids: [4, 5], recover_task_ids: [6],
    }), 1)
    expect(changed).toHaveBeenCalledWith(false)
  })

  test.each(['zh-CN', 'en'] as const)('服务表单 %s 呈现新增字段，列表增加正式要求的 4 列', async (locale) => {
    i18n.global.locale.value = locale
    const form = await renderComponent(ServiceFormDialog, {
      open: true, service: serviceWithNotifications(), groups: [group], servers: [], defaults, onSubmitService: vi.fn(),
    })
    for (const id of ['service-notification-group', 'service-max_latency_ms', 'service-min_latency_ms', 'service-failure_task_ids', 'service-recover_task_ids']) expect(form.html).toContain(`id="${id}"`)
    for (const key of ['notifyFailure', 'notifyLatency', 'enableTriggerTasks']) expect(form.html).toContain(i18n.global.t(`services.fields.${key}`))
    expect(form.html).toContain('value="4, 5"')
    const page = await renderComponent(ServicesPage, {}, true)
    for (const key of ['notificationGroup', 'trigger', 'failureTasks', 'recoverTasks']) expect(page.html).toContain(i18n.global.t(`services.columns.${key}`))
    expect(page.html.match(/<th(?:\s|>)/g)).toHaveLength(15)
    expect(page.html).toContain('4,5')
    expect(page.html).toContain('Example HTTPS')
  })
})
