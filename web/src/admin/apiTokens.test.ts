import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { createSSRApp, h, type Component, type Ref } from 'vue'
import { renderToString, type SSRContext } from 'vue/server-renderer'
import { createMemoryHistory, createRouter } from 'vue-router'
import { i18n } from '../i18n'
import { ApiError, type HttpClient } from '../shared'
import ApiTokenFormDialog from './components/ApiTokenFormDialog.vue'
import ApiTokensPage from './pages/ApiTokensPage.vue'
import { API_TOKEN_SCOPES, buildApiTokenPayload, createApiTokenForm, createApiTokensController, validateApiTokenForm, type AdminApiToken, type ApiTokenForm } from './apiTokens'
import { adminRoutes } from './routes'

vi.mock('reka-ui', async (importOriginal) => {
  const actual = await importOriginal<typeof import('reka-ui')>()
  const portal = {
    setup(_props: unknown, { slots }: { slots: { default?: () => unknown } }) {
      return () => slots.default?.()
    },
  }
  return { ...actual, DialogPortal: portal, SelectPortal: portal, ComboboxPortal: portal }
})

const pageHttp = { get: vi.fn(), post: vi.fn(), delete: vi.fn() }
vi.mock('./http', () => ({ useAdminHttp: () => pageHttp }))

function token(overrides: Partial<AdminApiToken> = {}): AdminApiToken {
  return { id: 8, name: 'Example token', scopes: ['pikalot:server:read'], server_ids: [1, 2], expires_at: null, last_used_at: null, ...overrides }
}

interface FormVm {
  form: ApiTokenForm
  plainToken: string
  formError: string
  fieldErrors: Record<string, string>
  copied: boolean
  copyError: string
  fieldError: (field: string) => string | undefined
  submit: () => Promise<boolean>
  copyToken: () => Promise<boolean>
  setOpen: (open: boolean) => void
  dispose: () => void
}

interface PageVm {
  pendingToken: AdminApiToken | null
  revokeOpen: boolean
  revokeError: string
  openRevoke: (token: AdminApiToken) => void
  revoke: () => Promise<boolean>
  dispose: () => void
  toast: { hide: () => void; message: Ref<string> }
}

async function renderComponent<T>(component: Component, props: Record<string, unknown> = {}, load = false, prepare?: (vm: T) => Promise<void>) {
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
      if (internal.type === component) {
        if (load) await internal.setupState.controller?.load()
        if (prepare) await prepare(internal.setupState as T)
      }
    },
  })
  const context: SSRContext = {}
  const main = await renderToString(app, context)
  return { html: main + Object.values(context.teleports ?? {}).join(''), vm: vm! }
}


function fillForm(vm: FormVm): void {
  vm.form.name = 'Fixture token'
  vm.form.scopes = ['pikalot:server:read']
}

beforeEach(() => {
  vi.clearAllMocks()
  pageHttp.get.mockResolvedValue([token()])
  pageHttp.post.mockReset()
  pageHttp.delete.mockReset()
  i18n.global.locale.value = 'zh-CN'
})

afterEach(() => { vi.unstubAllGlobals() })

describe('API 令牌表单契约', () => {
  test('固定权限与正式资源动作一致，默认90天且不预选权限', () => {
    expect(API_TOKEN_SCOPES).toHaveLength(39)
    expect(new Set(API_TOKEN_SCOPES).size).toBe(39)
    expect(API_TOKEN_SCOPES).toContain('pikalot:inventory:*')
    expect(API_TOKEN_SCOPES).toContain('pikalot:cron:exec')
    expect(API_TOKEN_SCOPES).toContain('pikalot:notification-group:write')
    expect(API_TOKEN_SCOPES).toContain('pikalot:admin:*')
    expect(API_TOKEN_SCOPES).toContain('pikalot:*')
    expect(API_TOKEN_SCOPES).not.toContain('pikalot:inventory:write')
    expect(createApiTokenForm()).toEqual({ name: '', scopes: [], server_ids: '', expires_in_days: '90' })
    const form = { name: ' Fixture ', scopes: ['pikalot:server:read'], server_ids: '1, 2', expires_in_days: '0' }
    expect(buildApiTokenPayload(form)).toEqual({ name: 'Fixture', scopes: ['pikalot:server:read'], server_ids: [1, 2], expires_in_days: 0 })
  })

  test('UTF-8字节、权限数量、节点限制与有效期边界', () => {
    const form = createApiTokenForm()
    expect(Object.keys(validateApiTokenForm(form, (key) => key)).sort()).toEqual(['name', 'scopes'])
    Object.assign(form, { name: '中'.repeat(42) + 'aa', scopes: API_TOKEN_SCOPES.slice(0, 32), server_ids: Array.from({ length: 1000 }, (_, i) => i + 1).join(','), expires_in_days: '3650' })
    expect(validateApiTokenForm(form, (key) => key)).toEqual({})
    form.name += 'a'
    form.scopes = API_TOKEN_SCOPES.slice(0, 33)
    form.server_ids += ',1001'
    form.expires_in_days = '3651'
    expect(Object.keys(validateApiTokenForm(form, (key) => key)).sort()).toEqual(['expires_in_days', 'name', 'scopes', 'server_ids'])
    Object.assign(form, { name: 'Fixture', scopes: ['pikalot:unknown:read'], server_ids: '9007199254740992', expires_in_days: '-1' })
    expect(Object.keys(validateApiTokenForm(form, (key) => key)).sort()).toEqual(['expires_in_days', 'scopes', 'server_ids'])
  })

  test.each([401, 403, 422])('接口 %s 保留输入，嵌套字段错误显示且不关闭', async (status) => {
    const changed = vi.fn()
    const onCreate = vi.fn().mockRejectedValue(new ApiError({
      status, code: status === 422 ? 'VALIDATION_FAILED' : status === 403 ? 'FORBIDDEN' : 'UNAUTHORIZED',
      message: 'fixture rejected', fields: { 'server_ids.0': 'fixture missing server' },
    }))
    const { vm } = await renderComponent<FormVm>(ApiTokenFormDialog, { open: true, onCreate, 'onUpdate:open': changed })
    fillForm(vm)
    expect(await vm.submit()).toBe(false)
    expect(vm.form.name).toBe('Fixture token')
    expect(vm.fieldError('server_ids')).toBe('fixture missing server')
    expect(vm.plainToken).toBe('')
    expect(changed).not.toHaveBeenCalled()
  })

  test('明文仅在创建弹窗显示；复制后关闭立即清空，不触发重复创建或持久化', async () => {
    const onCreate = vi.fn().mockResolvedValue({ id: 9, token: 'fixture-secret-value' })
    const created = vi.fn()
    const changed = vi.fn()
    const storage = { setItem: vi.fn(), getItem: vi.fn(), removeItem: vi.fn() }
    vi.stubGlobal('localStorage', storage)
    vi.stubGlobal('sessionStorage', storage)
    const clipboard = vi.fn().mockResolvedValue(undefined)
    vi.stubGlobal('navigator', { clipboard: { writeText: clipboard } })
    const { html, vm } = await renderComponent<FormVm>(ApiTokenFormDialog, { open: true, onCreate, onCreated: created, 'onUpdate:open': changed }, false, async (current) => {
      fillForm(current)
      expect(await current.submit()).toBe(true)
    })
    expect(html).toContain('fixture-secret-value')
    expect(html).toContain('明文令牌只显示一次')
    expect(html).toContain('readonly')
    expect(html).not.toContain('id="api-token-form"')
    expect(created).toHaveBeenCalledWith()
    expect(changed).not.toHaveBeenCalled()
    expect(await vm.submit()).toBe(false)
    expect(onCreate).toHaveBeenCalledOnce()
    expect(await vm.copyToken()).toBe(true)
    expect(clipboard).toHaveBeenCalledWith('fixture-secret-value')
    expect(vm.copied).toBe(true)
    vm.setOpen(false)
    expect(vm.plainToken).toBe('')
    expect(await vm.copyToken()).toBe(false)
    expect(changed).toHaveBeenCalledWith(false)
    expect(storage.setItem).not.toHaveBeenCalled()
  })

  test('页面卸载前创建请求未完成时丢弃返回明文', async () => {
    let finish!: (result: { id: number; token: string }) => void
    const onCreate = vi.fn(() => new Promise<{ id: number; token: string }>((resolve) => { finish = resolve }))
    const created = vi.fn()
    const { vm } = await renderComponent<FormVm>(ApiTokenFormDialog, { open: true, onCreate, onCreated: created })
    fillForm(vm)
    const pending = vm.submit()
    vm.dispose()
    finish({ id: 9, token: 'fixture-late-secret' })
    expect(await pending).toBe(false)
    expect(vm.plainToken).toBe('')
    expect(created).not.toHaveBeenCalled()
  })

  test('复制失败保留明文供手动复制', async () => {
    vi.stubGlobal('navigator', { clipboard: { writeText: vi.fn().mockRejectedValue(new Error('fixture denied')) } })
    const { vm } = await renderComponent<FormVm>(ApiTokenFormDialog, {
      open: true, onCreate: vi.fn().mockResolvedValue({ id: 9, token: 'fixture-copy-secret' }),
    })
    fillForm(vm)
    await vm.submit()
    expect(await vm.copyToken()).toBe(false)
    expect(vm.copyError).toBe('复制失败，请手动复制令牌')
    expect(vm.plainToken).toBe('fixture-copy-secret')
    vm.dispose()
  })
})

describe('API 令牌请求和列表', () => {
  test('GET/POST/DELETE 与 API56–58 一致，列表只接收元数据', async () => {
    const controller = createApiTokensController(pageHttp)
    expect(await controller.load()).toBe(true)
    expect(controller.tokens.value).toEqual([token()])
    const payload = { name: 'Fixture', scopes: ['pikalot:*'], server_ids: [], expires_in_days: 90 }
    pageHttp.post.mockResolvedValue({ id: 9, token: 'fixture-created-secret' })
    expect(await controller.create(payload)).toEqual({ id: 9, token: 'fixture-created-secret' })
    expect(pageHttp.post).toHaveBeenCalledWith('/api/v1/api-tokens', payload)
    expect(controller.tokens.value).toEqual([token()])
    await controller.revoke(8)
    expect(pageHttp.delete).toHaveBeenCalledWith('/api/v1/api-tokens/8')
  })

  test('过期加载与卸载的列表请求不更新状态', async () => {
    const pending: ((value: AdminApiToken[]) => void)[] = []
    const get = vi.fn(() => new Promise<AdminApiToken[]>((resolve) => pending.push(resolve)))
    const controller = createApiTokensController({ ...pageHttp, get: get as unknown as HttpClient['get'] })
    const first = controller.load()
    const second = controller.load()
    pending[1]([token({ id: 10 })])
    expect(await second).toBe(true)
    pending[0]([token()])
    expect(await first).toBe(false)
    expect(controller.tokens.value[0]?.id).toBe(10)
    const last = controller.load()
    controller.dispose()
    pending[2]([])
    expect(await last).toBe(false)
    expect(controller.tokens.value[0]?.id).toBe(10)
  })

  test('吊销失败不关闭，成功后刷新并提示；卸载后不重复刷新', async () => {
    const { vm } = await renderComponent<PageVm>(ApiTokensPage)
    vm.openRevoke(token())
    pageHttp.delete.mockRejectedValueOnce(new ApiError({ status: 403, code: 'FORBIDDEN', message: 'forbidden' })).mockResolvedValueOnce(undefined)
    expect(await vm.revoke()).toBe(false)
    expect(vm.revokeOpen).toBe(true)
    expect(vm.revokeError).not.toBe('')
    expect(await vm.revoke()).toBe(true)
    expect(vm.revokeOpen).toBe(false)
    expect(vm.toast.message.value).toBe('令牌已吊销')
    expect(pageHttp.get).toHaveBeenCalledOnce()
    let finish!: () => void
    pageHttp.delete.mockImplementation(() => new Promise<void>((resolve) => { finish = resolve }))
    vm.openRevoke(token())
    const late = vm.revoke()
    vm.dispose()
    finish()
    expect(await late).toBe(false)
    expect(pageHttp.get).toHaveBeenCalledOnce()
  })

  test('列表按6列呈现且无多选框，空态/错误态和正式路由就绪', async () => {
    const { html } = await renderComponent(ApiTokensPage, {}, true)
    expect(html).toContain('Example token')
    expect(html).toContain('pikalot:server:read')
    expect(html).toContain('1, 2')
    expect(html).toContain('永不过期')
    expect(html).toContain('从未使用')
    expect(html.match(/<th\b/g)).toHaveLength(6)
    expect(html).not.toContain('type="checkbox"')
    const route = adminRoutes.find((item) => item.path === '/admin')?.children?.find((item) => item.path === 'settings/api-tokens')
    expect(route?.component).toBe(ApiTokensPage)
    expect(route?.meta?.access).toBe('authenticated')
    pageHttp.get.mockResolvedValue([])
    expect((await renderComponent(ApiTokensPage, {}, true)).html).toContain('没有内容')
    pageHttp.get.mockRejectedValue(new Error('fixture token list error'))
    expect((await renderComponent(ApiTokensPage, {}, true)).html).toContain('fixture token list error')
  })

  test.each(['zh-CN', 'en'] as const)('表单 %s 渲染全部权限、默认90天、448px宽度', async (locale) => {
    i18n.global.locale.value = locale
    const { html } = await renderComponent(ApiTokenFormDialog, { open: true, onCreate: vi.fn() })
    expect(html.match(/type="checkbox"/g)).toHaveLength(39)
    expect(html).toContain('value="90"')
    expect(html).toContain('448px')
    expect(html).toContain(locale === 'en' ? 'Valid days (0 means never expires)' : '有效天数（0 表示永不过期）')
    expect(html).toContain('pikalot:admin:*')
  })
})
