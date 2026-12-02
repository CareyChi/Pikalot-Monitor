import { createSSRApp, h } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createMemoryHistory, createRouter } from 'vue-router'
import { describe, expect, test } from 'vitest'
import { i18n } from '../i18n'
import { createAppRouter } from '../shared/router'
import SettingsTabs from './components/SettingsTabs.vue'
import {
  ADMIN_DEFAULT_GENERAL_PATH,
  getAdminNavItems,
  getSettingsTabItems,
  isAdminSystemPath,
  isValidAdminGeneralPath,
  resolveAdminSection,
  resolveGeneralReturnPath,
} from './navigation'
import { adminRoutes } from './routes'

const p5Routes = [
  ['/admin/tasks', 'admin-tasks'],
  ['/admin/notifications', 'admin-notifications'],
  ['/admin/alert-rules', 'admin-alert-rules'],
  ['/admin/ddns', 'admin-ddns'],
  ['/admin/nat', 'admin-nat'],
  ['/admin/groups', 'admin-groups'],
  ['/admin/settings/api-tokens', 'admin-settings-api-tokens'],
] as const

describe('P5 导航与路由', () => {
  test('主导航顺序与通知子菜单连接到各自页面', () => {
    const items = getAdminNavItems()
    expect(items.map((item) => item.to)).toEqual([
      '/admin/servers', '/admin/services', '/admin/tasks', '/admin/notifications',
      '/admin/ddns', '/admin/nat', '/admin/groups',
    ])
    expect(items[3]?.children?.map((item) => item.to)).toEqual([
      '/admin/notifications', '/admin/alert-rules',
    ])
    expect(items.some((item) => item.to.startsWith('/admin/settings'))).toBe(false)
  })

  test('设置分段保留已有顺序并在末尾提供 API 令牌入口', () => {
    const tabs = getSettingsTabItems()
    expect(tabs.map((item) => item.value)).toEqual([
      'system', 'traffic', 'netcard', 'themes', 'online-users', 'waf', 'api-tokens',
    ])
    expect(tabs.at(-1)).toEqual({
      value: 'api-tokens',
      to: '/admin/settings/api-tokens',
      labelKey: 'admin.nav.apiTokens',
    })
    const adminRoot = adminRoutes.find((route) => route.path === '/admin')
    expect(adminRoot?.children?.some((route) => route.path === 'settings/users')).toBe(false)
    expect(adminRoot?.children?.some((route) => route.path === 'profile')).toBe(false)
  })

  test('常规/系统分段归属与最近常规路由回退逻辑正确', () => {
    expect(isAdminSystemPath('/admin/settings')).toBe(true)
    expect(isAdminSystemPath('/admin/settings/netcard')).toBe(true)
    expect(isAdminSystemPath('/admin/settings/themes/default')).toBe(true)
    expect(isAdminSystemPath('/admin/servers')).toBe(false)

    expect(resolveAdminSection('/admin/settings')).toBe('system')
    expect(resolveAdminSection('/admin/settings/waf')).toBe('system')
    expect(resolveAdminSection('/admin/alert-rules')).toBe('general')

    expect(isValidAdminGeneralPath('/admin/tasks')).toBe(true)
    expect(isValidAdminGeneralPath('/admin/alert-rules?page=2')).toBe(true)
    expect(isValidAdminGeneralPath('/admin/settings')).toBe(false)
    expect(isValidAdminGeneralPath('/admin/profile')).toBe(false)
    expect(isValidAdminGeneralPath('/unknown')).toBe(false)

    expect(resolveGeneralReturnPath('/admin/ddns')).toBe('/admin/ddns')
    expect(resolveGeneralReturnPath('/admin/notifications?tab=1')).toBe('/admin/notifications?tab=1')
    expect(resolveGeneralReturnPath(null)).toBe(ADMIN_DEFAULT_GENERAL_PATH)
    expect(resolveGeneralReturnPath('/admin/settings')).toBe(ADMIN_DEFAULT_GENERAL_PATH)
    expect(resolveGeneralReturnPath('/admin/profile')).toBe(ADMIN_DEFAULT_GENERAL_PATH)
  })

  test.each(p5Routes)('已登录管理员可以访问 %s', async (path, name) => {
    const router = createAppRouter({
      history: createMemoryHistory(),
      getSession: () => ({
        isAuthenticated: true,
        ensureInitialized: async () => null,
      }),
    })
    await router.push(path)
    expect(router.currentRoute.value.name).toBe(name)
    expect(router.currentRoute.value.meta.access).toBe('authenticated')
  })

  test.each(p5Routes)('游客访问 %s 跳转登录页并保留回跳地址', async (path) => {
    const router = createAppRouter({
      history: createMemoryHistory(),
      getSession: () => ({
        isAuthenticated: false,
        ensureInitialized: async () => null,
      }),
    })
    await router.push(path)
    expect(router.currentRoute.value.name).toBe('login')
    expect(router.currentRoute.value.query.redirect).toBe(path)
  })

  test('API 令牌分段渲染为当前标签并保留已有设置入口', async () => {
    const router = createRouter({
      history: createMemoryHistory(),
      routes: [{ path: '/admin/settings/api-tokens', component: { render: () => null } }],
    })
    await router.push('/admin/settings/api-tokens')
    const app = createSSRApp({ render: () => h(SettingsTabs, { active: 'api-tokens' }) })
    app.use(i18n).use(router)
    const html = await renderToString(app)
    expect(html).toContain('API 令牌')
    expect(html).toContain('Web 应用防火墙')
    expect(html).not.toContain('用户管理')
    expect(html.match(/role="tab"/g)).toHaveLength(7)
    const activeTab = html.match(/<button\b[^>]*aria-selected="true"[^>]*>(.*?)<\/button>/s)?.[1]
    expect(activeTab).toContain('API 令牌')
  })
})
