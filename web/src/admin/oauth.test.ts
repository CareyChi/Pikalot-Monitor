import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { createSSRApp, h, type Component } from 'vue'
import { renderToString, type SSRContext } from 'vue/server-renderer'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import { i18n } from '../i18n'
import { ApiError, type HttpClient } from '../shared'
import OAuthActions from './components/OAuthActions.vue'
import LoginPage from './pages/LoginPage.vue'
import ProfilePage, { type ProfileData } from './pages/ProfilePage.vue'
import { createOAuthController, oauthCallbackError, oauthStartUrl } from './oauth'

const pageHttp = { get: vi.fn(), post: vi.fn(), patch: vi.fn() }
vi.mock('./http', () => ({ useAdminHttp: () => pageHttp }))

interface OAuthVm {
  controller: ReturnType<typeof createOAuthController>
  available: string[]
  callbackError: string
  pendingProvider: string | null
  unbindError: string
  start: (provider: string) => void
  unbind: (provider: string) => Promise<boolean>
  dispose: () => void
}

interface ProfileVm {
  loadProfile: () => Promise<void>
  profile: ProfileData
}

async function renderComponent<T>(component: Component, props: Record<string, unknown> = {}, prepare?: (vm: T) => Promise<void>, path = '/') {
  let vm: T | null = null
  const app = createSSRApp({ render: () => h(component, props) })
  app.use(i18n)
  app.use(createPinia())
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [{ path: '/:pathMatch(.*)*', component: { render: () => null } }],
  })
  await router.push(path)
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
      if (prepare && internal.type === component) await prepare(internal.setupState as T)
    },
  })
  const context: SSRContext = {}
  const main = await renderToString(app, context)
  return { html: main + Object.values(context.teleports ?? {}).join(''), vm: vm! }
}


const profile: ProfileData = { id: 1, username: 'fixture-admin', role: 'admin', ip: '192.0.2.1', server_count: 2, reject_password: false, oauth_bindings: ['github'] }

beforeEach(() => {
  vi.clearAllMocks()
  pageHttp.get.mockImplementation((path: string) => Promise.resolve(path === '/api/v1/profile' ? profile : { providers: ['github', 'custom provider'] }))
  pageHttp.post.mockReset()
  i18n.global.locale.value = 'zh-CN'
})

afterEach(() => { vi.unstubAllGlobals() })

describe('P5 OAuth2 契约', () => {
  test('发起地址编码提供方，使用正式type且不拼接外部redirect', () => {
    expect(oauthStartUrl('custom provider', 'login')).toBe('/api/v1/oauth2/custom%20provider?type=login')
    expect(oauthStartUrl('fixture/path?next=external', 'bind')).toBe('/api/v1/oauth2/fixture%2Fpath%3Fnext%3Dexternal?type=bind')
  })

  test.each(['zh-CN', 'en'] as const)('回调四种错误代码与未知值按 %s 显示，不回显查询原文', (locale) => {
    i18n.global.locale.value = locale
    const t = (key: string) => i18n.global.t(key)
    for (const code of ['invalid_state', 'not_bound', 'exchange_failed', 'already_bound']) {
      const message = oauthCallbackError(code, t)
      expect(message).toBe(t(`oauth.errors.${code}`))
      expect(message).not.toBe(code)
    }
    expect(oauthCallbackError('<script>fixture</script>', t)).toBe(t('oauth.errors.unknown'))
    expect(oauthCallbackError(null, t)).toBe('')
    expect(oauthCallbackError(['invalid_state'], t)).toBe('')
  })

  test('从配置列表读取提供方，解绑POST无请求体且不改其他认证接口', async () => {
    const ctrl = createOAuthController(pageHttp)
    expect(await ctrl.load()).toBe(true)
    expect(ctrl.providers.value).toEqual(['github', 'custom provider'])
    expect(pageHttp.get).toHaveBeenCalledWith('/api/v1/oauth2', expect.any(Object))
    await ctrl.unbind('custom provider')
    expect(pageHttp.post).toHaveBeenCalledWith('/api/v1/oauth2/custom%20provider/unbind')
    ctrl.dispose()
  })

  test('旧提供方请求与卸载后响应不能覆盖列表', async () => {
    const pending: ((value: { providers: string[] }) => void)[] = []
    const get = vi.fn(() => new Promise<{ providers: string[] }>((resolve) => pending.push(resolve)))
    const ctrl = createOAuthController({ ...pageHttp, get: get as unknown as HttpClient['get'] })
    const first = ctrl.load()
    const second = ctrl.load()
    pending[1]({ providers: ['current'] })
    expect(await second).toBe(true)
    pending[0]({ providers: ['old'] })
    expect(await first).toBe(false)
    expect(ctrl.providers.value).toEqual(['current'])
    const last = ctrl.load()
    ctrl.dispose()
    pending[2]({ providers: [] })
    expect(await last).toBe(false)
    expect(ctrl.providers.value).toEqual(['current'])
  })
})

describe('P5 OAuth2 交互', () => {
  test('配置为空不显示登录入口；读取失败可重试而不改密码登录', async () => {
    pageHttp.get.mockResolvedValue({ providers: [] })
    const empty = await renderComponent<OAuthVm>(OAuthActions, { mode: 'login' }, async (vm) => { await vm.controller.load() })
    expect(empty.html).not.toContain('pk-oauth-actions')
    empty.vm.dispose()
    pageHttp.get.mockRejectedValueOnce(new Error('fixture provider failure'))
    const failed = await renderComponent<OAuthVm>(OAuthActions, { mode: 'login' }, async (vm) => { await vm.controller.load() })
    expect(failed.html).toContain('fixture provider failure')
    expect(failed.html).toContain('重试')
    expect(await failed.vm.controller.load()).toBe(true)
    failed.vm.dispose()
  })

  test('登录与绑定按钮使用完整浏览器导航，禁用时不导航', async () => {
    const assign = vi.fn()
    vi.stubGlobal('window', { location: { assign } })
    const login = await renderComponent<OAuthVm>(OAuthActions, { mode: 'login' })
    login.vm.start('github')
    expect(assign).toHaveBeenLastCalledWith('/api/v1/oauth2/github?type=login')
    const bind = await renderComponent<OAuthVm>(OAuthActions, { mode: 'bind', bindings: [] })
    bind.vm.start('custom provider')
    expect(assign).toHaveBeenLastCalledWith('/api/v1/oauth2/custom%20provider?type=bind')
    const disabled = await renderComponent<OAuthVm>(OAuthActions, { mode: 'login', disabled: true })
    disabled.vm.start('github')
    expect(assign).toHaveBeenCalledTimes(2)
    login.vm.dispose()
    bind.vm.dispose()
    disabled.vm.dispose()
  })

  test('409最后绑定拒绝显示明确错误，失败不移除绑定，成功才通知刷新', async () => {
    const unbound = vi.fn()
    pageHttp.post.mockRejectedValueOnce(new ApiError({ status: 409, code: 'CONFLICT', message: 'last binding' })).mockResolvedValueOnce(undefined)
    const { html, vm } = await renderComponent<OAuthVm>(OAuthActions, { mode: 'bind', bindings: ['github'], onUnbound: unbound }, async (current) => {
      await current.controller.load()
      expect(await current.unbind('github')).toBe(false)
    })
    expect(html).toContain('密码登录已禁用，无法解除最后一个第三方绑定')
    expect(html).toContain('github')
    expect(unbound).not.toHaveBeenCalled()
    expect(await vm.unbind('github')).toBe(true)
    expect(unbound).toHaveBeenCalledOnce()
    vm.dispose()
  })

  test('解绑请求进行中禁止重复提交，卸载后的完成不刷新页面', async () => {
    let finish!: () => void
    pageHttp.post.mockImplementation(() => new Promise<void>((resolve) => { finish = resolve }))
    const unbound = vi.fn()
    const { vm } = await renderComponent<OAuthVm>(OAuthActions, { mode: 'bind', bindings: ['github'], onUnbound: unbound })
    const first = vm.unbind('github')
    expect(vm.pendingProvider).toBe('github')
    expect(await vm.unbind('github')).toBe(false)
    expect(pageHttp.post).toHaveBeenCalledOnce()
    vm.dispose()
    finish()
    expect(await first).toBe(false)
    expect(unbound).not.toHaveBeenCalled()
  })

  test.each(['zh-CN', 'en'] as const)('绑定卡片 %s 仅给未绑定提供方入口，已绑定项保留解绑动作', async (locale) => {
    i18n.global.locale.value = locale
    const { html, vm } = await renderComponent<OAuthVm>(OAuthActions, { mode: 'bind', bindings: ['github'] }, async (current) => { await current.controller.load() })
    expect(vm.available).toEqual(['custom provider'])
    expect(html).toContain(locale === 'en' ? 'Bind custom provider' : '绑定 custom provider')
    expect(html).toContain(locale === 'en' ? 'Unbind github' : '解绑 github')
    vm.dispose()
  })

  test('登录页显示OAuth回调错误且保留原用户名密码字段', async () => {
    const { html } = await renderComponent(LoginPage, {}, undefined, '/login?oauth_error=not_bound')
    expect(html).toContain('该第三方账号未绑定管理员')
    expect(html).toContain('id="pk-login-username"')
    expect(html).toContain('id="pk-login-password"')
  })

  test('个人信息页按已有profile绑定接线并显示回调错误', async () => {
    const { html } = await renderComponent<ProfileVm>(ProfilePage, {}, async (vm) => { await vm.loadProfile() }, '/admin/profile?oauth_error=already_bound')
    expect(html).toContain('fixture-admin')
    expect(html).toContain('解绑 github')
    expect(html).toContain('该第三方账号或提供方已经绑定')
    expect(pageHttp.get).toHaveBeenCalledWith('/api/v1/profile')
  })
})
