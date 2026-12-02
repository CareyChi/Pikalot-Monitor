import { beforeEach, describe, expect, expectTypeOf, test, vi } from 'vitest'
import { createSSRApp, h, type Component, type Ref } from 'vue'
import { renderToString, type SSRContext } from 'vue/server-renderer'
import { createMemoryHistory, createRouter } from 'vue-router'
import { i18n } from '../i18n'
import { ApiError, type HttpClient } from '../shared'
import TaskFormDialog from './components/TaskFormDialog.vue'
import TasksPage from './pages/TasksPage.vue'
import {
  buildTaskPayload, createTaskForm, createTasksController, validateTaskForm,
  type AdminTask, type TaskForm,
} from './tasks'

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

function task(overrides: Partial<AdminTask> = {}): AdminTask {
  return {
    id: 7, owner_id: 1, created_at: 1767225600000, updated_at: 1767225600000,
    name: 'Example task', type: 'cron', schedule: '0 */5 * * * *',
    command: 'printf "fixture"\nprintf "line two"', cover: 'include', server_ids: [1],
    notification_group_id: 3, notify_success: true, last_run_at: null, last_success: null,
    ...overrides,
  }
}

const group = { id: 3, owner_id: 1, name: 'Example group', notification_ids: [2], created_at: 0, updated_at: 0 }
const server = { id: 1, name: 'Example server', supports_large_packet: true }

function dataResponse(path: string): Promise<unknown[]> {
  return Promise.resolve(path === '/api/v1/tasks' ? [task()] : path === '/api/v1/servers' ? [server] : [group])
}

interface FormVm {
  form: TaskForm
  formError: string
  fieldErrors: Record<string, string>
  setType: (value: string) => void
  submit: () => Promise<boolean>
}

interface PageVm {
  runningIds: number[]
  runTask: (value: AdminTask) => Promise<boolean>
  dispose: () => void
  toast: { message: Ref<string>; variant: Ref<string>; hide: () => void }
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

describe('任务写入契约', () => {
  test('默认 cron/include，无预设计划或命令，编辑不包含只读字段', () => {
    expect(createTaskForm(null)).toEqual({
      name: '', type: 'cron', schedule: '', command: '', cover: 'include',
      server_ids: [], notification_group_id: null, notify_success: false,
    })
    const original = task()
    const form = createTaskForm(original)
    form.name = '  Task  '
    form.server_ids.push(2)
    expect(buildTaskPayload(form)).toEqual({
      name: 'Task', type: 'cron', schedule: '0 */5 * * * *', command: original.command,
      cover: 'include', server_ids: [1, 2], notification_group_id: 3, notify_success: true,
    })
    expect(original.server_ids).toEqual([1])
  })

  test('trigger 读取 null schedule，表单保持空值且写入省略 schedule 和无意义节点集合', () => {
    expectTypeOf<AdminTask['schedule']>().toEqualTypeOf<string | null>()
    const form = createTaskForm(task({ type: 'trigger', schedule: null }))
    expect(form.schedule).toBe('')
    form.type = 'trigger'
    form.cover = 'alert_node'
    const payload = buildTaskPayload(form)
    expect(payload).not.toHaveProperty('schedule')
    expect(payload.server_ids).toEqual([])
    expect(payload.command).toBe(form.command)
  })

  test('必填字段和六段格式校验，cron 禁止 alert_node，语义错误交由 API fields 返回', () => {
    const form = createTaskForm(null)
    expect(Object.keys(validateTaskForm(form, (key) => key)).sort()).toEqual(['command', 'name', 'schedule'])
    Object.assign(form, { name: 'Task', command: 'echo fixture', schedule: '*/5 * * * *', cover: 'alert_node' })
    expect(Object.keys(validateTaskForm(form, (key) => key)).sort()).toEqual(['cover', 'schedule'])
    form.schedule = '0 */5 * * * *'
    form.cover = 'include'
    expect(validateTaskForm(form, (key) => key)).toEqual({})
    form.type = 'trigger'
    form.schedule = ''
    form.cover = 'alert_node'
    expect(validateTaskForm(form, (key) => key)).toEqual({})
  })

  test('切回 cron 收回 alert_node 选项，未成功提交前保留内容与接口字段错误', async () => {
    const save = vi.fn().mockRejectedValueOnce(new ApiError({
      status: 422, code: 'VALIDATION_FAILED', message: 'Cron invalid', fields: { schedule: 'invalid' },
    })).mockResolvedValueOnce(task())
    const changed = vi.fn()
    const saved = vi.fn()
    const { vm } = await renderComponent<FormVm>(TaskFormDialog, {
      open: true, task: task({ type: 'trigger', schedule: null, cover: 'alert_node' }), groups: [group], servers: [server],
      onSubmitTask: save, 'onUpdate:open': changed, onSaved: saved,
    })
    vm.setType('cron')
    expect(vm.form.cover).toBe('include')
    expect(vm.form.schedule).toBe('')
    vm.form.schedule = '0 */5 * * * *'
    expect(await vm.submit()).toBe(false)
    expect(vm.fieldErrors.schedule).toBeTruthy()
    expect(vm.form.command).toBe(task().command)
    expect(changed).not.toHaveBeenCalled()
    expect(saved).not.toHaveBeenCalled()
    expect(await vm.submit()).toBe(true)
    expect(changed).toHaveBeenCalledWith(false)
    expect(saved).toHaveBeenCalledOnce()
  })
})

describe('任务请求与执行', () => {
  test('加载三类列表，保存/删除按 API44，手动执行按 API45 且没有请求体', async () => {
    const controller = createTasksController(pageHttp)
    expect(await controller.load()).toBe(true)
    expect(controller.servers.value).toEqual([server])
    expect(controller.groups.value).toEqual([group])
    const payload = buildTaskPayload(createTaskForm(task()))
    pageHttp.post.mockResolvedValue(task())
    pageHttp.put.mockResolvedValue(task())
    await controller.save(payload, null)
    expect(pageHttp.post).toHaveBeenLastCalledWith('/api/v1/tasks', payload)
    await controller.save(payload, 7)
    expect(pageHttp.put).toHaveBeenLastCalledWith('/api/v1/tasks/7', payload)
    await controller.remove([7])
    expect(pageHttp.post).toHaveBeenLastCalledWith('/api/v1/tasks/batch-delete', { ids: [7] })
    await controller.run(7)
    expect(pageHttp.post).toHaveBeenLastCalledWith('/api/v1/tasks/7/run')
    pageHttp.get.mockRejectedValue(new Error('fixture unavailable'))
    expect(await controller.load()).toBe(false)
    expect(controller.tasks.value).toEqual([task()])
    expect(controller.loadError.value).toBe('fixture unavailable')
  })

  test('旧请求和卸载后的列表结果不能覆盖数据', async () => {
    const pending: ((value: unknown) => void)[] = []
    const get = vi.fn<(path: string, options?: { signal?: AbortSignal }) => Promise<unknown>>(() => new Promise((resolve) => pending.push(resolve)))
    const controller = createTasksController({ ...pageHttp, get: get as unknown as HttpClient['get'] })
    const first = controller.load()
    const second = controller.load()
    pending[3]([task({ id: 8 })])
    pending[4]([])
    pending[5]([])
    expect(await second).toBe(true)
    pending[0]([task()])
    pending[1]([group])
    pending[2]([server])
    expect(await first).toBe(false)
    expect(controller.tasks.value[0]?.id).toBe(8)
    const last = controller.load()
    controller.dispose()
    pending[6]([task()])
    pending[7]([group])
    pending[8]([server])
    expect(await last).toBe(false)
    expect(controller.tasks.value[0]?.id).toBe(8)
  })

  test('202 提示已提交并重新读取，409 提示失败，不伪造执行结果', async () => {
    const { vm } = await renderComponent<PageVm>(TasksPage)
    pageHttp.post.mockResolvedValueOnce(undefined)
    expect(await vm.runTask(task())).toBe(true)
    expect(vm.toast.message.value).toBe('已提交执行')
    expect(pageHttp.get).toHaveBeenCalledWith('/api/v1/tasks', expect.any(Object))
    pageHttp.post.mockRejectedValueOnce(new ApiError({ status: 409, code: 'CONFLICT', message: 'Cannot run', detail: 'fixture conflict' }))
    expect(await vm.runTask(task())).toBe(false)
    expect(vm.toast.variant.value).toBe('error')
    expect(vm.toast.message.value).toContain('fixture conflict')
    vm.toast.hide()
  })

  test('同任务请求未返回时禁止重复提交，页面卸载后不刷新或提示', async () => {
    let accept!: () => void
    pageHttp.post.mockImplementation(() => new Promise<void>((resolve) => { accept = resolve }))
    const { vm } = await renderComponent<PageVm>(TasksPage)
    const running = vm.runTask(task())
    expect(vm.runningIds).toEqual([7])
    expect(await vm.runTask(task())).toBe(false)
    expect(pageHttp.post).toHaveBeenCalledOnce()
    vm.dispose()
    accept()
    expect(await running).toBe(false)
    expect(pageHttp.get).not.toHaveBeenCalled()
    expect(vm.toast.message.value).toBe('')
    expect(vm.runningIds).toEqual([])
  })
})

describe('任务界面', () => {
  test('列表显示空态/错误态，alert_node 手动执行禁用且结果与服务端一致', async () => {
    pageHttp.get.mockImplementation((path: string) => path === '/api/v1/tasks'
      ? Promise.resolve([task({ cover: 'alert_node', type: 'trigger', schedule: null, last_run_at: 1767225600000, last_success: false })])
      : dataResponse(path))
    const data = await renderComponent(TasksPage, {}, true)
    expect(data.html).toContain('Example task')
    expect(data.html).toContain('Example group')
    expect(data.html).toContain('失败')
    expect(data.html).toMatch(/<button[^>]*disabled[^>]*aria-label="手动执行"|<button[^>]*aria-label="手动执行"[^>]*disabled/)
    expect(data.html).not.toContain('<pre class="pk-task-command">[object')
    pageHttp.get.mockResolvedValue([])
    expect((await renderComponent(TasksPage, {}, true)).html).toContain('没有内容')
    pageHttp.get.mockRejectedValue(new Error('fixture task list error'))
    expect((await renderComponent(TasksPage, {}, true)).html).toContain('fixture task list error')
  })

  test.each(['zh-CN', 'en'] as const)('任务弹窗在 %s 呈现六段占位、命令、多选节点与搜索通知组', async (locale) => {
    i18n.global.locale.value = locale
    const scheduled = await renderComponent(TaskFormDialog, {
      open: true, task: task(), groups: [group], servers: [server], onSubmitTask: vi.fn(),
    })
    for (const value of ['0 */5 * * * *', 'task-command', 'task-notification-group', 'Example server']) expect(scheduled.html).toContain(value)
    expect(scheduled.html).toContain(locale === 'en' ? 'Notify on success' : '推送成功的通知')
    const triggered = await renderComponent(TaskFormDialog, {
      open: true, task: task({ type: 'trigger', cover: 'alert_node' }), groups: [], servers: [], onSubmitTask: vi.fn(),
    })
    expect(triggered.html).not.toContain('id="task-schedule"')
    expect(triggered.html).not.toContain('id="task-servers"')
  })
})
