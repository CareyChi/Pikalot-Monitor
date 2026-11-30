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
import { getAdminNavItems, getAdminUserMenuItems } from './navigation'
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
      getRedirectQuery: () => '/admin/profile',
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
    expect(navigate).toHaveBeenCalledWith('/admin/profile')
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
})

describe('后台外壳导航权限与渲染', () => {
  test('导航行不含系统设置；用户菜单仅管理员含系统设置且登出文案正确', () => {
    const navItems = getAdminNavItems()
    expect(navItems.map((item) => item.name)).toEqual(['admin-servers'])

    const memberMenu = getAdminUserMenuItems({
      username: 'member-demo',
      isAdmin: false,
      t: (key) => i18n.global.t(key),
    })
    expect(memberMenu.map((item) => item.key)).toEqual(['username', 'profile', 'logout'])
    expect(memberMenu.find((item) => item.key === 'logout')?.label).toBe('登出')

    const adminMenu = getAdminUserMenuItems({
      username: 'admin-demo',
      isAdmin: true,
      t: (key) => i18n.global.t(key),
    })
    expect(adminMenu.map((item) => item.key)).toEqual(['username', 'profile', 'settings', 'logout'])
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

  test('AdminLayout 渲染：导航行不含系统设置，页脚包含版权', async () => {
    const memberPinia = createPinia()
    const memberSession = useSessionStore(memberPinia)
    memberSession.user = { id: 2, username: 'member_with_a_very_long_username_example', role: 'member' }
    const memberRouter = await createTestRouter('/admin/servers')

    const memberApp = createSSRApp({
      render: () => h(AdminLayout),
    })
    memberApp.use(memberPinia)
    memberApp.use(i18n)
    memberApp.use(memberRouter)

    const memberHtml = await renderToString(memberApp)
    expect(memberHtml).toContain('member_with_a_very_long_username_example')
    expect(memberHtml).toContain('返回前台')
    expect(memberHtml).toContain('服务器')
    expect(memberHtml).not.toContain('系统设置')
    expect(memberHtml).toContain('© Pikalot Monitor')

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
    expect(adminHtml).toContain('服务器')
    expect(adminHtml).not.toContain('系统设置')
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
