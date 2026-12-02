import { createSSRApp, h } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import { describe, expect, test, vi } from 'vitest'
import { i18n } from '../i18n'
import { ApiError, useSessionStore, type HttpClient } from '../shared'
import { getAdminUserMenuItems, getSettingsTabItems } from './navigation'
import {
  createOnlineUsersController,
  formatOnlineUserBlockError,
  ONLINE_USERS_PAGE_SIZE,
} from './onlineUsers'
import OnlineUsersPage from './pages/OnlineUsersPage.vue'
import WafPage from './pages/WafPage.vue'
import { adminRoutes } from './routes'
import {
  createWafController,
  formatWafReason,
  formatWafUnblockError,
  getWafRecordKey,
  WAF_PAGE_SIZE,
} from './waf'

function createAdminTestRouter(initialPath: string) {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/', name: 'home', component: { template: '<div />' } },
      ...adminRoutes,
    ],
  })
  return router.push(initialPath).then(() => router.isReady().then(() => router))
}

describe('在线用户与 WAF 权限与导航', () => {
  test('两个页面路由均标记为仅管理员可访问，且主导航不含它们', () => {
    const adminRoot = adminRoutes.find((route) => route.path === '/admin')
    const children = adminRoot?.children ?? []
    const onlineUsersRoute = children.find((route) => route.name === 'admin-settings-online-users')
    const wafRoute = children.find((route) => route.name === 'admin-settings-waf')

    expect(onlineUsersRoute?.path).toBe('settings/online-users')
    expect(onlineUsersRoute?.meta).toEqual({ area: 'admin', access: 'authenticated' })
    expect(wafRoute?.path).toBe('settings/waf')
    expect(wafRoute?.meta).toEqual({ area: 'admin', access: 'authenticated' })
  })

  test('管理员用户菜单显示系统设置入口，设置分段标签按文档顺序排列', () => {
    const adminMenu = getAdminUserMenuItems({
      username: 'admin-user',
      t: (key) => i18n.global.t(key),
    })
    expect(adminMenu.some((item) => item.key === 'settings')).toBe(true)

    const tabs = getSettingsTabItems()
    expect(tabs.map((item) => item.value)).toEqual(['system', 'traffic', 'netcard', 'themes', 'online-users', 'waf', 'api-tokens'])
    expect(tabs.map((item) => item.to)).toEqual([
      '/admin/settings',
      '/admin/settings/traffic',
      '/admin/settings/netcard',
      '/admin/settings/themes',
      '/admin/settings/online-users',
      '/admin/settings/waf',
      '/admin/settings/api-tokens',
    ])
  })
})

describe('在线用户控制器（API52、API53）', () => {
  test('列表加载与分页参数符合 limit=25 与 offset 计算', async () => {
    const get = vi.fn(async (url: string) => {
      if (url.includes('offset=25')) {
        return {
          total: 30,
          items: [
            {
              ip: '2001:db8:85a3::8a2e:370:7334',
              user_id: null,
              connected_at: 1_764_285_620_708,
            },
          ],
        }
      }
      return {
        total: 30,
        items: [
          {
            ip: '198.51.100.10',
            user_id: 1,
            connected_at: 1_764_285_620_708,
          },
          {
            ip: '198.51.100.10',
            user_id: 1,
            connected_at: 1_764_285_630_000,
          },
        ],
      }
    })
    const post = vi.fn(async () => undefined)
    const controller = createOnlineUsersController({
      http: {
        get: get as unknown as HttpClient['get'],
        post: post as unknown as HttpClient['post'],
      },
    })

    expect(controller.pageSize).toBe(ONLINE_USERS_PAGE_SIZE)
    await controller.load(1)
    expect(get).toHaveBeenCalledWith('/api/v1/online-users?limit=25&offset=0')
    expect(controller.total.value).toBe(30)
    expect(controller.totalPages.value).toBe(2)
    expect(controller.items.value).toHaveLength(2)

    await controller.goToPage(2)
    expect(get).toHaveBeenCalledWith('/api/v1/online-users?limit=25&offset=25')
    expect(controller.page.value).toBe(2)
    expect(controller.items.value[0]?.ip).toBe('2001:db8:85a3::8a2e:370:7334')
    expect(controller.items.value[0]?.user_id).toBeNull()
  })

  test('批量封禁发送去重后的 ips 数组到 API53', async () => {
    const get = vi.fn(async () => ({
      total: 3,
      items: [
        { ip: '198.51.100.10', user_id: 1, connected_at: 1_764_285_620_000 },
        { ip: '198.51.100.10', user_id: 1, connected_at: 1_764_285_621_000 },
        { ip: '203.0.113.5', user_id: null, connected_at: 1_764_285_622_000 },
      ],
    }))
    const post = vi.fn(async () => undefined)
    const controller = createOnlineUsersController({
      http: {
        get: get as unknown as HttpClient['get'],
        post: post as unknown as HttpClient['post'],
      },
    })

    await controller.load(1)
    controller.toggleSelectAll(true)
    expect(controller.selectedIps.value).toEqual(['198.51.100.10', '203.0.113.5'])

    await controller.blockIps(controller.selectedIps.value)
    expect(post).toHaveBeenCalledWith('/api/v1/online-users/batch-block', {
      ips: ['198.51.100.10', '203.0.113.5'],
    })
  })

  test('API53 返回 409 与 422 时展示清晰错误，列表加载失败进入错误状态', async () => {
    const err409 = new ApiError({
      status: 409,
      code: 'CONFLICT',
      message: 'cannot block current ip',
    })
    expect(formatOnlineUserBlockError(err409, (key) => i18n.global.t(key))).toBe(
      '不能封禁当前请求的来源地址',
    )

    const err422 = new ApiError({
      status: 422,
      code: 'VALIDATION_FAILED',
      message: 'invalid ip',
      fields: { ips: 'invalid address' },
    })
    expect(formatOnlineUserBlockError(err422, (key) => i18n.global.t(key))).toContain('请检查输入内容')
    expect(formatOnlineUserBlockError(err422, (key) => i18n.global.t(key))).toContain('invalid address')

    const getFail = vi.fn(async () => {
      throw new ApiError({ status: 500, code: 'INTERNAL', message: 'boom' })
    })
    const controller = createOnlineUsersController({
      http: {
        get: getFail as unknown as HttpClient['get'],
        post: vi.fn() as unknown as HttpClient['post'],
      },
    })
    await controller.load(1)
    expect(controller.loadError.value).toBe('服务内部错误')
    expect(controller.items.value).toEqual([])
  })
})

describe('Web 应用防火墙控制器（API54、API55）', () => {
  test('列表分页、批量解封请求体、原因翻译与 422 错误处理', async () => {
    const get = vi.fn(async (url: string) => {
      if (url.includes('offset=25')) {
        return {
          total: 26,
          items: [
            {
              ip: '2001:db8::1',
              count: 5,
              last_reason: 'manual',
              block_identifier: 'manual',
              last_blocked_at: 1_764_285_620_000,
            },
          ],
        }
      }
      return {
        total: 26,
        items: [
          {
            ip: '198.51.100.20',
            count: 3,
            last_reason: 'login_failed',
            block_identifier: 'user:2',
            last_blocked_at: 1_764_285_610_000,
          },
        ],
      }
    })
    const post = vi.fn(async () => undefined)
    const controller = createWafController({
      http: {
        get: get as unknown as HttpClient['get'],
        post: post as unknown as HttpClient['post'],
      },
    })

    expect(controller.pageSize).toBe(WAF_PAGE_SIZE)
    await controller.load(1)
    expect(get).toHaveBeenCalledWith('/api/v1/waf?limit=25&offset=0')
    expect(controller.total.value).toBe(26)
    expect(controller.totalPages.value).toBe(2)

    controller.toggleRowSelection(
      { ip: '198.51.100.20', block_identifier: 'user:2' },
      true,
    )
    await controller.unblockIps(controller.selectedIps.value)
    expect(post).toHaveBeenCalledWith('/api/v1/waf/batch-unblock', {
      ips: ['198.51.100.20'],
    })

    await controller.goToPage(2)
    expect(get).toHaveBeenCalledWith('/api/v1/waf?limit=25&offset=25')

    expect(formatWafReason('login_failed', (key) => i18n.global.t(key))).toBe('登录失败')
    expect(formatWafReason('manual', (key) => i18n.global.t(key))).toBe('手动封禁')
    expect(formatWafReason('custom_reason', (key) => i18n.global.t(key))).toBe('custom_reason')

    const err422 = new ApiError({
      status: 422,
      code: 'VALIDATION_FAILED',
      message: 'invalid ip',
      fields: { ips: 'invalid address' },
    })
    expect(formatWafUnblockError(err422)).toContain('请检查输入内容')
    expect(formatWafUnblockError(err422)).toContain('invalid address')
  })

  test('同一 IP 多条封禁记录按 (ip, block_identifier) 独立选择，全选/半选按行计，解封提交按 IP 去重', async () => {
    const rowA = {
      ip: '198.51.100.30',
      count: 2,
      last_reason: 'login_failed',
      block_identifier: 'user:1',
      last_blocked_at: 1_764_285_610_000,
    }
    const rowB = {
      ip: '198.51.100.30',
      count: 4,
      last_reason: 'token_invalid',
      block_identifier: 'token',
      last_blocked_at: 1_764_285_620_000,
    }
    const rowC = {
      ip: '203.0.113.40',
      count: 1,
      last_reason: 'manual',
      block_identifier: 'manual',
      last_blocked_at: 1_764_285_630_000,
    }

    expect(getWafRecordKey(rowA)).not.toBe(getWafRecordKey(rowB))

    const get = vi.fn(async () => ({
      total: 3,
      items: [rowA, rowB, rowC],
    }))
    const post = vi.fn(async () => undefined)
    const controller = createWafController({
      http: {
        get: get as unknown as HttpClient['get'],
        post: post as unknown as HttpClient['post'],
      },
    })

    await controller.load(1)
    expect(controller.allSelected.value).toBe(false)
    expect(controller.someSelected.value).toBe(false)

    // 只勾选同 IP 的第一行，不应影响第二行，半选为 true
    controller.toggleRowSelection(rowA, true)
    expect(controller.isRowSelected(rowA)).toBe(true)
    expect(controller.isRowSelected(rowB)).toBe(false)
    expect(controller.allSelected.value).toBe(false)
    expect(controller.someSelected.value).toBe(true)
    expect(controller.selectedIps.value).toEqual(['198.51.100.30'])

    // 再勾选同 IP 的第二行，仍为半选（2/3 行），但 selectedIps 去重为 1 个 IP
    controller.toggleRowSelection(rowB, true)
    expect(controller.isRowSelected(rowA)).toBe(true)
    expect(controller.isRowSelected(rowB)).toBe(true)
    expect(controller.allSelected.value).toBe(false)
    expect(controller.someSelected.value).toBe(true)
    expect(controller.selectedIps.value).toEqual(['198.51.100.30'])

    // 全选（3/3 行）
    controller.toggleSelectAll(true)
    expect(controller.allSelected.value).toBe(true)
    expect(controller.someSelected.value).toBe(false)
    expect(controller.selectedKeys.value).toHaveLength(3)
    expect(controller.selectedIps.value).toEqual(['198.51.100.30', '203.0.113.40'])

    await controller.unblockIps(controller.selectedIps.value)
    expect(post).toHaveBeenCalledWith('/api/v1/waf/batch-unblock', {
      ips: ['198.51.100.30', '203.0.113.40'],
    })
  })

  test('空状态与错误状态可正确渲染', async () => {
    const pinia = createPinia()
    const session = useSessionStore(pinia)
    session.user = { id: 1, username: 'admin-demo', role: 'admin' }

    const onlineRouter = await createAdminTestRouter('/admin/settings/online-users')
    const onlineApp = createSSRApp({ render: () => h(OnlineUsersPage) })
    onlineApp.use(pinia)
    onlineApp.use(i18n)
    onlineApp.use(onlineRouter)
    const onlineHtml = await renderToString(onlineApp)
    expect(onlineHtml).toContain('在线用户')
    expect(onlineHtml).toContain('Web 应用防火墙')
    expect(onlineHtml).toContain('没有内容')
    expect(onlineHtml).toContain('总数：0')

    const wafRouter = await createAdminTestRouter('/admin/settings/waf')
    const wafApp = createSSRApp({ render: () => h(WafPage) })
    wafApp.use(pinia)
    wafApp.use(i18n)
    wafApp.use(wafRouter)
    const wafHtml = await renderToString(wafApp)
    expect(wafHtml).toContain('最后封禁原因')
    expect(wafHtml).toContain('封禁标识')
    expect(wafHtml).toContain('没有内容')
    expect(wafHtml).toContain('总数：0')
  })
})
