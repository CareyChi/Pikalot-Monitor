import { createSSRApp, h } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import { describe, expect, test, vi } from 'vitest'
import { i18n } from '../i18n'
import { ApiError, useSessionStore, type HttpClient } from '../shared'
import AdminLayout from './AdminLayout.vue'
import { formatClock12h } from './clock'
import { formatApiError } from './errors'
import { fetchAdminPanelVersion } from './meta'
import { getAdminNavItems } from './navigation'
import LoginPage from './pages/LoginPage.vue'
import { adminRoutes } from './routes'
import { useLoginForm } from './useLoginForm'

function createTestRouter(initialPath: string) {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', name: 'home', component: { template: '<div />' } },
      ...adminRoutes,
    ],
  })
  return router.push(initialPath).then(() => router.isReady().then(() => router))
}

describe('后台登录逻辑与错误格式化', () => {
  test('提交中禁用并阻止重复提交', async () => {
    let resolveLogin!: () => void
    const login = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolveLogin = resolve
        }),
    )
    const navigate = vi.fn()

    const form = useLoginForm({
      login,
      getRedirectQuery: () => '/admin/tasks',
      navigate,
      t: (key) => i18n.global.t(key),
    })

    form.username.value = 'demo-admin'
    form.password.value = 'secret-pass'

    const first = form.submit()
    expect(form.submitting.value).toBe(true)

    const second = await form.submit()
    expect(second).toBe(false)
    expect(login).toHaveBeenCalledTimes(1)

    resolveLogin()
    expect(await first).toBe(true)
    expect(form.submitting.value).toBe(false)
    expect(navigate).toHaveBeenCalledWith('/admin/tasks')
  })

  test('登录失败按 ApiError 的 code、fields 显示错误并原样附带 detail', async () => {
    const apiError = new ApiError({
      status: 401,
      code: 'LOGIN_FAILED',
      message: 'raw message',
      fields: {
        username: 'VALIDATION_FAILED',
        password: 'invalid length',
      },
      detail: 'attempt 3/5',
    })
    const login = vi.fn(async () => {
      throw apiError
    })
    const navigate = vi.fn()

    const form = useLoginForm({
      login,
      getRedirectQuery: () => '/admin/servers',
      navigate,
      t: (key) => i18n.global.t(key),
    })

    form.username.value = 'demo-user'
    form.password.value = 'wrong-pass'

    const ok = await form.submit()
    expect(ok).toBe(false)
    expect(form.submitting.value).toBe(false)
    expect(form.formError.value).toBe('用户名或密码错误: attempt 3/5')
    expect(form.fieldErrors.value).toEqual({
      username: '请检查输入内容',
      password: 'invalid length',
    })
    expect(navigate).not.toHaveBeenCalled()
  })

  test('API09 返回封禁 403 后退出提交状态并显示封禁提示', async () => {
    const fetchImpl = vi.fn(async () => Response.json(
      { error: { code: 'BLOCKED', message: 'IP is blocked' } },
      { status: 403 },
    ))
    const session = useSessionStore(createPinia())
    session.configure({ fetchImpl })
    const navigate = vi.fn()
    const form = useLoginForm({
      login: (credentials) => session.login(credentials),
      getRedirectQuery: () => undefined,
      navigate,
      t: (key) => i18n.global.t(key),
    })
    form.username.value = 'demo-user'
    form.password.value = 'demo-pass'

    const submitting = form.submit()
    expect(form.submitting.value).toBe(true)
    expect(await submitting).toBe(false)

    expect(fetchImpl).toHaveBeenCalledWith('/api/v1/session', expect.objectContaining({ method: 'POST' }))
    expect(form.submitting.value).toBe(false)
    expect(form.formError.value).toBe('当前 IP 已被临时封禁')
    expect(form.fieldErrors.value).toEqual({})
    expect(navigate).not.toHaveBeenCalled()
  })

  test('登录成功按 redirect 安全回跳，外链回退默认后台首页', async () => {
    const login = vi.fn(async () => ({ id: 1, username: 'demo', role: 'admin' }))
    const navigate = vi.fn()

    const formValid = useLoginForm({
      login,
      getRedirectQuery: () => '/admin/settings?tab=general',
      navigate,
      t: (key) => i18n.global.t(key),
    })
    formValid.username.value = 'demo'
    formValid.password.value = 'pass'
    await formValid.submit()
    expect(navigate).toHaveBeenLastCalledWith('/admin/settings?tab=general')

    const formUnsafe = useLoginForm({
      login,
      getRedirectQuery: () => 'https://example.com/phish',
      navigate,
      t: (key) => i18n.global.t(key),
    })
    formUnsafe.username.value = 'demo'
    formUnsafe.password.value = 'pass'
    await formUnsafe.submit()
    expect(navigate).toHaveBeenLastCalledWith('/admin/servers')
  })

  test('formatApiError 在无 detail 时只返回错误码文案', () => {
    const formatted = formatApiError(
      new ApiError({
        status: 429,
        code: 'RATE_LIMITED',
        message: 'Too many requests',
      }),
    )
    expect(formatted.message).toBe('请求过于频繁，请稍后再试')
    expect(formatted.fieldErrors).toEqual({})
  })

  test('缺少配套节点发布信息时按当前语言展示错误', () => {
    const previous = i18n.global.locale.value
    const error = new ApiError({ status: 503, code: 'NODE_RELEASE_UNAVAILABLE', message: 'fixture' })
    try {
      i18n.global.locale.value = 'zh-CN'
      expect(formatApiError(error).message).toBe('当前主控构建缺少配套节点发布信息')
      i18n.global.locale.value = 'en'
      expect(formatApiError(error).message).toBe('The current master build lacks matching agent release information')
    } finally {
      i18n.global.locale.value = previous
    }
  })
})

describe('后台外壳导航权限与渲染', () => {
  test('常规导航不含系统设置，分段与登出文案正确', () => {
    const navItems = getAdminNavItems()
    expect(navItems.map((item) => item.name)).toEqual([
      'admin-servers', 'admin-services', 'admin-tasks', 'admin-notifications',
      'admin-ddns', 'admin-nat', 'admin-groups',
    ])

    expect(i18n.global.t('admin.nav.general', 1, { locale: 'zh-CN' })).toBe('常规')
    expect(i18n.global.t('admin.nav.system', 1, { locale: 'zh-CN' })).toBe('系统')
    expect(i18n.global.t('admin.nav.logout', 1, { locale: 'zh-CN' })).toBe('登出')
    expect(i18n.global.t('admin.nav.general', 1, { locale: 'en' })).toBe('General')
    expect(i18n.global.t('admin.nav.system', 1, { locale: 'en' })).toBe('System')
    expect(i18n.global.t('admin.nav.logout', 1, { locale: 'en' })).toBe('Log out')
  })

  test('fetchAdminPanelVersion 正常读取主控版本，失败或缺失时返回 null 且不重试', async () => {
    const getOk = vi.fn(async () => ({ panel_version: 'v1.2.3' }))
    expect(await fetchAdminPanelVersion({ get: getOk as unknown as HttpClient['get'] })).toBe('v1.2.3')
    expect(getOk).toHaveBeenCalledTimes(1)
    expect(getOk).toHaveBeenCalledWith('/api/v1/meta', undefined)

    const getEmpty = vi.fn(async () => ({ panel_version: '   ' }))
    expect(await fetchAdminPanelVersion({ get: getEmpty as unknown as HttpClient['get'] })).toBeNull()

    const getFail = vi.fn(async () => {
      throw new ApiError({ status: 500, code: 'INTERNAL', message: 'boom' })
    })
    expect(await fetchAdminPanelVersion({ get: getFail as unknown as HttpClient['get'] })).toBeNull()
    expect(getFail).toHaveBeenCalledTimes(1)
  })

  test('AdminLayout 常规分段渲染：含返回前台、登出按钮、常规/系统分段与常规导航，无头像用户菜单', async () => {
    const adminPinia = createPinia()
    const adminSession = useSessionStore(adminPinia)
    adminSession.user = { id: 1, username: 'admin-demo', role: 'admin' }
    const adminRouter = await createTestRouter('/admin/servers')

    const adminApp = createSSRApp({
      render: () => h(AdminLayout),
    })
    adminApp.use(adminPinia)
    adminApp.use(i18n)
    adminApp.use(adminRouter)

    const adminHtml = await renderToString(adminApp)
    expect(adminHtml).toContain('admin-demo')
    expect(adminHtml).toContain('返回前台')
    expect(adminHtml).toContain('登出')
    expect(adminHtml).toContain('常规')
    expect(adminHtml).toContain('系统')
    expect(adminHtml).toContain('© Pikalot Monitor')
    expect(adminHtml).toContain('pk-admin-nav')
    expect(adminHtml).toContain('服务器')
    expect(adminHtml).not.toContain('用户菜单')
    expect(adminHtml).not.toContain('个人信息')

    const activeSectionTab = adminHtml.match(/<button\b[^>]*role="tab"[^>]*aria-selected="true"[^>]*>(.*?)<\/button>/s)?.[1]
    expect(activeSectionTab).toContain('常规')
  })

  test('AdminLayout 系统分段及其子路由高亮“系统”且不渲染常规第三行导航', async () => {
    for (const path of ['/admin/settings', '/admin/settings/netcard', '/admin/settings/themes/default']) {
      const adminPinia = createPinia()
      const adminSession = useSessionStore(adminPinia)
      adminSession.user = { id: 1, username: 'admin-demo', role: 'admin' }
      const adminRouter = await createTestRouter(path)

      const adminApp = createSSRApp({
        render: () => h(AdminLayout),
      })
      adminApp.use(adminPinia)
      adminApp.use(i18n)
      adminApp.use(adminRouter)

      const html = await renderToString(adminApp)
      expect(html).not.toContain('class="pk-admin-nav"')
      const activeSectionTab = html.match(/<button\b[^>]*role="tab"[^>]*aria-selected="true"[^>]*>(.*?)<\/button>/s)?.[1]
      expect(activeSectionTab).toContain('系统')
    }
  })

  test('AdminLayout 分段切换记住最近常规页，无记录时回到默认服务器页', async () => {
    interface LayoutVm {
      activeSection: string
      lastGeneralPath: string | null
      switchSection: (section: 'general' | 'system') => Promise<void>
      handleLogout: () => Promise<void>
      logoutError: string
    }

    async function mountLayoutAt(initialPath: string) {
      let vm: LayoutVm | null = null
      const pinia = createPinia()
      const session = useSessionStore(pinia)
      session.user = { id: 1, username: 'admin-demo', role: 'admin' }
      session.logout = vi.fn(async () => {
        session.user = null
      })
      const router = await createTestRouter(initialPath)
      const app = createSSRApp({ render: () => h(AdminLayout) })
      app.use(pinia)
      app.use(i18n)
      app.use(router)
      app.mixin({
        created() {
          const internal = (this as unknown as { $?: { type?: unknown; setupState?: unknown } }).$
          if (internal?.type === AdminLayout && internal.setupState) {
            vm = internal.setupState as LayoutVm
          }
        },
      })
      await renderToString(app)
      return { vm: vm!, router, session }
    }

    // 1. 从常规页 /admin/tasks 切到系统，浏览子路由后再切回常规，应回到 /admin/tasks
    const fromTasks = await mountLayoutAt('/admin/tasks')
    expect(fromTasks.vm.activeSection).toBe('general')
    expect(fromTasks.vm.lastGeneralPath).toBe('/admin/tasks')
    await fromTasks.vm.switchSection('system')
    expect(fromTasks.router.currentRoute.value.path).toBe('/admin/settings')
    expect(fromTasks.vm.lastGeneralPath).toBe('/admin/tasks')

    await fromTasks.router.push('/admin/settings/netcard')
    expect(fromTasks.vm.activeSection).toBe('system')
    expect(fromTasks.vm.lastGeneralPath).toBe('/admin/tasks')

    await fromTasks.vm.switchSection('general')
    expect(fromTasks.router.currentRoute.value.path).toBe('/admin/tasks')

    // 2. 直接进入系统页（未访问过常规页），切回常规应进入默认服务器页
    const fromSettings = await mountLayoutAt('/admin/settings/waf')
    expect(fromSettings.vm.activeSection).toBe('system')
    expect(fromSettings.vm.lastGeneralPath).toBeNull()
    await fromSettings.vm.switchSection('general')
    expect(fromSettings.router.currentRoute.value.path).toBe('/admin/servers')

    // 3. 登出失败时保留当前会话和路由，成功后跳转到 login
    vi.mocked(fromSettings.session.logout).mockRejectedValueOnce(new Error('logout failed'))
    await fromSettings.vm.handleLogout()
    expect(fromSettings.vm.logoutError).toBe('logout failed')
    expect(fromSettings.router.currentRoute.value.path).toBe('/admin/servers')
    expect(fromSettings.session.user).not.toBeNull()
    await fromSettings.vm.handleLogout()
    expect(fromSettings.session.logout).toHaveBeenCalledTimes(2)
    expect(fromSettings.router.currentRoute.value.name).toBe('login')
  })

  test('LoginPage 渲染包含标题、表单字段、返回前台与页脚', async () => {
    const pinia = createPinia()
    const router = await createTestRouter('/login')

    const app = createSSRApp({
      render: () => h(LoginPage),
    })
    app.use(pinia)
    app.use(i18n)
    app.use(router)

    const html = await renderToString(app)
    expect(html).toContain('请先登录')
    expect(html).toContain('用户名')
    expect(html).toContain('密码')
    expect(html).toContain('返回前台')
    expect(html).toContain('© Pikalot Monitor')
  })

  test('formatClock12h 正确格式化 12 小时制时刻', () => {
    expect(formatClock12h(new Date(2026, 0, 1, 0, 5))).toBe('12:05 AM')
    expect(formatClock12h(new Date(2026, 0, 1, 6, 56))).toBe('6:56 AM')
    expect(formatClock12h(new Date(2026, 0, 1, 12, 0))).toBe('12:00 PM')
    expect(formatClock12h(new Date(2026, 0, 1, 18, 9))).toBe('6:09 PM')
  })
})
