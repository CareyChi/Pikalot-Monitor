import { beforeEach, describe, expect, test, vi } from 'vitest'
import { createSSRApp, h, type Component } from 'vue'
import { renderToString, type SSRContext } from 'vue/server-renderer'
import { createMemoryHistory, createRouter } from 'vue-router'
import { i18n } from '../i18n'
import { ApiError, type HttpClient } from '../shared'
import NotificationFormDialog from './components/NotificationFormDialog.vue'
import NotificationGroupFormDialog from './components/NotificationGroupFormDialog.vue'
import ResourceDeleteDialog from './components/ResourceDeleteDialog.vue'
import NotificationsPage from './pages/NotificationsPage.vue'
import NotificationGroupsPage from './pages/NotificationGroupsPage.vue'
import {
  buildNotificationPayload,
  createNotificationForm,
  createNotificationGroupForm,
  createNotificationsController,
  validateNotificationForm,
  type AdminNotification,
  type AdminNotificationGroup,
  type NotificationWritePayload,
  type NotificationGroupWritePayload,
} from './notifications'

vi.mock('reka-ui', async (importOriginal) => {
  const actual = await importOriginal<typeof import('reka-ui')>()
  return {
    ...actual,
    DialogPortal: {
      setup(_props: unknown, { slots }: { slots: { default?: () => unknown } }) {
        return () => slots.default?.()
      },
    },
    SelectPortal: {
      setup(_props: unknown, { slots }: { slots: { default?: () => unknown } }) {
        return () => slots.default?.()
      },
    },
  }
})

const pageHttp = { get: vi.fn(), post: vi.fn(), put: vi.fn() }
vi.mock('./http', () => ({ useAdminHttp: () => pageHttp }))

function notification(overrides: Partial<AdminNotification> = {}): AdminNotification {
  return {
    id: 1, owner_id: 1, created_at: 1767225600000, updated_at: 1767225600000,
    name: 'Example notification', url: 'https://notify.example.com/hook',
    method: 'POST', content_type: 'json', headers: '{"X-Test":"fixture"}',
    body: '{"text":"#PIKALOT#"}', verify_tls: true, format_units: false, group_ids: [3],
    ...overrides,
  }
}

function group(overrides: Partial<AdminNotificationGroup> = {}): AdminNotificationGroup {
  return {
    id: 3, owner_id: 1, created_at: 1767225600000, updated_at: 1767225600000,
    name: 'Example group', notification_ids: [1], ...overrides,
  }
}

function dataResponse(path: string) {
  return Promise.resolve(path === '/api/v1/notifications' ? [notification()] : [group()])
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

describe('通知请求与列表状态', () => {
  test('新建默认校验 TLS 并发送测试消息，编辑重新确认 skip_test，不回传只读字段', () => {
    expect(createNotificationForm(null)).toMatchObject({
      method: 'GET', content_type: 'json', verify_tls: true, skip_test: false, format_units: false,
    })
    const form = createNotificationForm(notification())
    form.name = '  Example  '
    form.skip_test = true
    expect(buildNotificationPayload(form)).toEqual({
      name: 'Example', url: 'https://notify.example.com/hook', method: 'POST',
      content_type: 'json', headers: '{"X-Test":"fixture"}', body: '{"text":"#PIKALOT#"}',
      verify_tls: true, format_units: false, skip_test: true,
    })
    expect(createNotificationForm(notification()).skip_test).toBe(false)
  })

  test('表单拒绝非法网址、非对象 JSON 和非字符串请求头，保留模板正文', () => {
    const form = createNotificationForm(notification())
    expect(validateNotificationForm(form, (key) => key)).toEqual({})
    form.url = 'file:///tmp/example'
    form.headers = '{"X-Test":1}'
    form.body = '[]'
    expect(Object.keys(validateNotificationForm(form, (key) => key)).sort()).toEqual(['body', 'headers', 'url'])
    form.headers = '{'
    expect(validateNotificationForm(form, (key) => key).headers).toBe('notifications.validation.jsonObject')
  })

  test('创建、修改和批量删除分别使用 API46/API47 路径，失败不会覆盖已加载数据', async () => {
    pageHttp.post.mockResolvedValue(notification())
    pageHttp.put.mockResolvedValue(notification())
    const controller = createNotificationsController(pageHttp)
    expect(await controller.load()).toBe(true)
    const payload = createNotificationForm(notification())
    await controller.saveNotification(payload, null)
    expect(pageHttp.post).toHaveBeenLastCalledWith('/api/v1/notifications', payload)
    await controller.saveNotification(payload, 1)
    expect(pageHttp.put).toHaveBeenLastCalledWith('/api/v1/notifications/1', payload)
    await controller.saveGroup({ name: 'Group', notification_ids: [1] }, null)
    expect(pageHttp.post).toHaveBeenLastCalledWith('/api/v1/notification-groups', { name: 'Group', notification_ids: [1] })
    await controller.saveGroup({ name: 'Group', notification_ids: [] }, 3)
    expect(pageHttp.put).toHaveBeenLastCalledWith('/api/v1/notification-groups/3', { name: 'Group', notification_ids: [] })
    await controller.deleteNotifications([1])
    expect(pageHttp.post).toHaveBeenLastCalledWith('/api/v1/notifications/batch-delete', { ids: [1] })
    await controller.deleteGroups([3])
    expect(pageHttp.post).toHaveBeenLastCalledWith('/api/v1/notification-groups/batch-delete', { ids: [3] })
    pageHttp.get.mockRejectedValue(new Error('fixture unavailable'))
    expect(await controller.load()).toBe(false)
    expect(controller.notifications.value).toEqual([notification()])
    expect(controller.groups.value).toEqual([group()])
    expect(controller.loadError.value).toBe('fixture unavailable')
  })

  test('后返回的旧请求与卸载后的请求不会替换当前列表', async () => {
    const pending: ((value: unknown) => void)[] = []
    const get = vi.fn<(path: string, options?: { signal?: AbortSignal }) => Promise<unknown>>(() => new Promise((resolve) => pending.push(resolve)))
    const controller = createNotificationsController({ ...pageHttp, get: get as unknown as HttpClient['get'] })
    const first = controller.load()
    const firstSignal = get.mock.calls[0]?.[1]?.signal
    const second = controller.load()
    pending[2]([notification({ id: 2 })])
    pending[3]([group({ id: 4 })])
    expect(await second).toBe(true)
    expect(firstSignal?.aborted).toBe(true)
    pending[0]([notification()])
    pending[1]([group()])
    expect(await first).toBe(false)
    expect(controller.notifications.value[0]?.id).toBe(2)
    const disposed = controller.load()
    controller.dispose()
    pending[4]([notification({ id: 9 })])
    pending[5]([])
    expect(await disposed).toBe(false)
    expect(controller.notifications.value[0]?.id).toBe(2)
  })

  test('通知组编辑只保留仍存在的通知且不修改原始记录', () => {
    const original = group({ notification_ids: [1, 2] })
    const form = createNotificationGroupForm(original, [notification()])
    expect(form.notification_ids).toEqual([1])
    form.notification_ids.push(3)
    expect(original.notification_ids).toEqual([1, 2])
  })
})

describe('通知与分组界面', () => {
  test.each(['zh-CN', 'en'] as const)('测试发送失败在 %s 显示专用错误并保留通知表单，成功才关闭', async (locale) => {
    i18n.global.locale.value = locale
    const save = vi.fn().mockRejectedValueOnce(new ApiError({
      status: 502, code: 'UPSTREAM_FAILED', message: 'upstream failed', detail: 'fixture response',
    })).mockResolvedValueOnce(notification())
    const saved = vi.fn()
    const changed = vi.fn()
    const { vm } = await renderComponent<{
      form: NotificationWritePayload
      formError: string
      submit: () => Promise<boolean>
    }>(NotificationFormDialog, {
      open: true, notification: notification(), onSubmitNotification: save,
      onSaved: saved, 'onUpdate:open': changed,
    })
    vm.form.name = 'Edited notification'
    vm.form.skip_test = false
    expect(await vm.submit()).toBe(false)
    expect(vm.formError).toBe((locale === 'en' ? 'Test notification failed' : '测试通知发送失败') + ': fixture response')
    expect(vm.form.name).toBe('Edited notification')
    expect(vm.form.skip_test).toBe(false)
    expect(vm.form.body).toBe('{"text":"#PIKALOT#"}')
    expect(changed).not.toHaveBeenCalled()
    expect(saved).not.toHaveBeenCalled()
    expect(await vm.submit()).toBe(true)
    expect(save).toHaveBeenLastCalledWith(expect.objectContaining({ name: 'Edited notification', skip_test: false }), 1)
    expect(changed).toHaveBeenCalledWith(false)
    expect(saved).toHaveBeenCalledOnce()
  })

  test('分组允许空通知集合，选择已知通知后提交完整替换对象', async () => {
    const save = vi.fn().mockResolvedValue(group())
    const { vm } = await renderComponent<{
      form: NotificationGroupWritePayload
      toggle: (id: number, checked: boolean) => void
      submit: () => Promise<boolean>
    }>(NotificationGroupFormDialog, {
      open: true, group: null, notifications: [notification()], onSubmitGroup: save,
    })
    vm.form.name = '  Group  '
    expect(await vm.submit()).toBe(true)
    expect(save).toHaveBeenLastCalledWith({ name: 'Group', notification_ids: [] }, null)
    vm.toggle(1, true)
    expect(await vm.submit()).toBe(true)
    expect(save).toHaveBeenLastCalledWith({ name: 'Group', notification_ids: [1] }, null)
  })

  test('删除被引用组返回冲突时保留确认弹窗且不报告删除成功', async () => {
    const remove = vi.fn().mockRejectedValue(new ApiError({
      status: 409, code: 'CONFLICT', message: 'in use', detail: 'fixture reference',
    }))
    const deleted = vi.fn()
    const changed = vi.fn()
    const { vm } = await renderComponent<{ confirm: () => Promise<boolean>; errorMessage: string }>(
      ResourceDeleteDialog,
      { open: true, title: 'Delete', items: [group()], onDelete: remove, onDeleted: deleted, 'onUpdate:open': changed },
    )
    expect(await vm.confirm()).toBe(false)
    expect(remove).toHaveBeenCalledWith([3])
    expect(vm.errorMessage).toContain('fixture reference')
    expect(deleted).not.toHaveBeenCalled()
    expect(changed).not.toHaveBeenCalled()
  })

  test.each([NotificationsPage, NotificationGroupsPage])('列表渲染数据、空列表及读取失败', async (page) => {
    const data = await renderComponent(page, {}, true)
    expect(data.html).toContain(page === NotificationsPage ? 'Example notification' : 'Example group')
    expect(data.html).toContain('aria-label="批量删除"')
    expect(data.html).not.toContain('role="alert"')
    pageHttp.get.mockResolvedValue([])
    const empty = await renderComponent(page, {}, true)
    expect(empty.html).toContain('没有内容')
    pageHttp.get.mockRejectedValue(new Error('fixture load error'))
    const failed = await renderComponent(page, {}, true)
    expect(failed.html).toContain('fixture load error')
    expect(failed.html).toContain('role="alert"')
  })

  test.each(['zh-CN', 'en'] as const)('通知编辑与分组多选在 %s 渲染全部字段并转义名称', async (locale) => {
    i18n.global.locale.value = locale
    const notify = await renderComponent(NotificationFormDialog, {
      open: true, notification: notification(), onSubmitNotification: vi.fn(),
    })
    expect(notify.html).toContain(locale === 'en' ? 'Skip test message' : '不发送测试消息')
    expect(notify.html).toContain(locale === 'en' ? 'Request headers' : '请求头')
    expect(notify.html).toContain('#PIKALOT#')
    expect(notify.html).toContain('placeholder="https://example.com/notify"')
    const grouped = await renderComponent(NotificationGroupFormDialog, {
      open: true, group: group(), notifications: [notification({ name: '<script>fixture</script>' })],
      onSubmitGroup: vi.fn(),
    })
    expect(grouped.html).toContain('&lt;script&gt;fixture&lt;/script&gt;')
    expect(grouped.html).not.toContain('<script>fixture</script>')
    expect(grouped.html).toMatch(/<input[^>]+type="checkbox" checked(?:\s|>)/)
  })
})
