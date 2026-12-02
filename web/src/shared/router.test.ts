import { describe, expect, test, vi } from 'vitest'
import { createMemoryHistory } from 'vue-router'
import { createAppRouter, resolveSafeRedirect } from './router'

function createMockSession(state: {
  isAuthenticated: boolean
  ensureInitialized?: () => Promise<null>
}) {
  return {
    get isAuthenticated() {
      return state.isAuthenticated
    },
    ensureInitialized: state.ensureInitialized ?? vi.fn(async () => null),
  }
}

describe('router 路由表与权限守卫', () => {
  test('游客可访问首页、节点详情与登录页，未知路径跳回首页，后台服务页跳登录页', async () => {
    const session = createMockSession({ isAuthenticated: false })
    const router = createAppRouter({
      history: createMemoryHistory(),
      getSession: () => session,
    })

    await router.push('/')
    expect(router.currentRoute.value.name).toBe('home')

    await router.push('/node/42?tab=network')
    expect(router.currentRoute.value.name).toBe('node-detail')
    expect(router.currentRoute.value.params.id).toBe('42')
    expect(router.currentRoute.value.query.tab).toBe('network')

    await router.push('/login')
    expect(router.currentRoute.value.name).toBe('login')

    await router.push('/not-found-page')
    expect(router.currentRoute.value.path).toBe('/')

    // 后台服务监控页需要登录，游客访问跳转登录页并携带 redirect
    await router.push('/admin/services')
    expect(router.currentRoute.value.name).toBe('login')
    expect(router.currentRoute.value.query.redirect).toBe('/admin/services')

    // 未知后台路径仍由兜底路由跳回首页
    await router.push('/admin/not-exist')
    expect(router.currentRoute.value.path).toBe('/')
  })

  test('未登录访问后台路由跳转 /login 并携带 redirect', async () => {
    const ensureInitialized = vi.fn(async () => null)
    const session = createMockSession({
      isAuthenticated: false,
      ensureInitialized,
    })
    const router = createAppRouter({
      history: createMemoryHistory(),
      getSession: () => session,
    })

    await router.push('/admin')
    expect(router.currentRoute.value.name).toBe('login')
    expect(router.currentRoute.value.query.redirect).toBe('/admin/servers')
    expect(ensureInitialized).toHaveBeenCalled()

    await router.push('/admin/settings')
    expect(router.currentRoute.value.name).toBe('login')
    expect(router.currentRoute.value.query.redirect).toBe('/admin/settings')
  })

  test('管理员可访问服务器与系统设置页，已移除的个人信息路径跳回首页', async () => {
    const session = createMockSession({ isAuthenticated: true })
    const router = createAppRouter({
      history: createMemoryHistory(),
      getSession: () => session,
    })

    await router.push('/admin')
    expect(router.currentRoute.value.name).toBe('admin-servers')

    expect(router.hasRoute('admin-profile')).toBe(false)
    await router.push('/admin/profile')
    expect(router.currentRoute.value.path).toBe('/')

    await router.push('/admin/settings')
    expect(router.currentRoute.value.name).toBe('admin-settings')
  })

  test('resolveSafeRedirect 只接受站内相对路径', () => {
    expect(resolveSafeRedirect('/admin/settings?tab=1')).toBe('/admin/settings?tab=1')
    expect(resolveSafeRedirect('https://example.com/evil')).toBe('/admin/servers')
    expect(resolveSafeRedirect('//example.com/evil')).toBe('/admin/servers')
    expect(resolveSafeRedirect(undefined)).toBe('/admin/servers')
  })
})
