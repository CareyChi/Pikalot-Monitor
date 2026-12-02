import { createSSRApp, h, proxyRefs } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import { describe, expect, test, vi } from 'vitest'
import { i18n } from '../i18n'
import { ApiError, useSessionStore, type HttpClient } from '../shared'
import TrafficConfigDialog from './components/TrafficConfigDialog.vue'
import { formatApiError } from './errors'
import { getSettingsTabItems } from './navigation'
import TrafficSettingsPage from './pages/TrafficSettingsPage.vue'
import { adminRoutes } from './routes'
import {
  computeExpiryRemainingDays,
  computeTrafficProgress,
  createTrafficController,
  formatTrafficBytes,
  parseTrafficBytesInput,
  splitBytesToUnit,
  type TrafficNodeItem,
} from './traffic'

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

function createMockHttp(overrides: { get?: unknown; put?: unknown; delete?: unknown } = {}) {
  return {
    get: (overrides.get ?? vi.fn()) as unknown as HttpClient['get'],
    put: (overrides.put ?? vi.fn()) as unknown as HttpClient['put'],
    delete: (overrides.delete ?? vi.fn()) as unknown as HttpClient['delete'],
  }
}

describe('流量与到期路由与分段标签', () => {
  test('路由标记为仅管理员可访问，分段标签位于系统设置之后', () => {
    const adminRoot = adminRoutes.find((route) => route.path === '/admin')
    const children = adminRoot?.children ?? []
    const trafficRoute = children.find((route) => route.name === 'admin-settings-traffic')

    expect(trafficRoute?.path).toBe('settings/traffic')
    expect(trafficRoute?.meta).toEqual({ area: 'admin', access: 'authenticated' })

    const tabs = getSettingsTabItems()
    expect(tabs.map((item) => item.value)).toEqual(['system', 'traffic', 'netcard', 'themes', 'online-users', 'waf', 'api-tokens'])
  })
})

describe('十进制单位换算、进度与北京时间到期天数', () => {
  test('formatTrafficBytes 按十进制格式化并省略 .00', () => {
    expect(formatTrafficBytes(0)).toBe('0 B')
    expect(formatTrafficBytes(512)).toBe('512 B')
    expect(formatTrafficBytes(1000)).toBe('1 K')
    expect(formatTrafficBytes(1500)).toBe('1.50 K')
    expect(formatTrafficBytes(1e9)).toBe('1 G')
    expect(formatTrafficBytes(1.25e12)).toBe('1.25 T')
  })

  test('parseTrafficBytesInput 与 splitBytesToUnit 正确换算十进制字节', () => {
    expect(parseTrafficBytesInput('500', 'GB')).toBe(500_000_000_000)
    expect(parseTrafficBytesInput('1.5', 'TB')).toBe(1_500_000_000_000)
    expect(parseTrafficBytesInput('0', 'GB', { allowZero: false })).toBeNull()
    expect(parseTrafficBytesInput('0', 'GB', { allowZero: true })).toBe(0)
    expect(parseTrafficBytesInput('-1', 'MB', { allowZero: true })).toBeNull()
    expect(splitBytesToUnit(500_000_000_000)).toEqual({ value: '500', unit: 'GB' })
    expect(splitBytesToUnit(2_000_000_000_000)).toEqual({ value: '2', unit: 'TB' })
  })

  test('computeTrafficProgress 正确判定颜色档位与流量用尽', () => {
    const green = computeTrafficProgress(200, 1000)
    expect(green.tone).toBe('green')
    expect(green.remainingPercentText).toBe('80.0')
    expect(green.usedUp).toBe(false)

    const amber = computeTrafficProgress(800, 1000)
    expect(amber.tone).toBe('amber')
    expect(amber.remainingPercentText).toBe('20.0')
    expect(amber.usedUp).toBe(false)

    const red = computeTrafficProgress(950, 1000)
    expect(red.tone).toBe('red')
    expect(red.remainingPercentText).toBe('5.0')
    expect(red.usedUp).toBe(false)

    const usedUp = computeTrafficProgress(1200, 1000)
    expect(usedUp.tone).toBe('red')
    expect(usedUp.remainingBytes).toBe(0)
    expect(usedUp.usedUp).toBe(true)
    expect(usedUp.remainingPercentText).toBe('0.0')
  })

  test('computeExpiryRemainingDays 按北京时间日历日计算', () => {
    // 2026-06-01 16:30 UTC == 2026-06-02 00:30 北京时间
    const nowMs = Date.UTC(2026, 5, 1, 16, 30, 0)
    expect(computeExpiryRemainingDays('2026-06-02', nowMs)).toBe(0)
    expect(computeExpiryRemainingDays('2026-06-05', nowMs)).toBe(3)
    expect(computeExpiryRemainingDays('2026-05-31', nowMs)).toBe(-2)
    expect(computeExpiryRemainingDays('invalid', nowMs)).toBeNull()
  })
})

describe('流量与到期控制器（API71–API73）', () => {
  test('模块开关切换与 409 冲突错误处理', async () => {
    const get = vi.fn(async (url: string) => {
      if (url === '/api/v1/ext/traffic/module') {
        return { enabled: true, used_by_theme: true }
      }
      return []
    })
    const put = vi.fn(async (_url: string, body: { enabled: boolean }) => {
      if (!body.enabled) {
        throw new ApiError({
          status: 409,
          code: 'CONFLICT',
          message: 'active theme requires traffic module',
        })
      }
      return { enabled: true, used_by_theme: true }
    })

    const controller = createTrafficController({ http: createMockHttp({ get, put }) })
    await controller.load()
    expect(controller.moduleState.value).toEqual({ enabled: true, used_by_theme: true })

    const ok = await controller.setModuleEnabled(false)
    expect(ok).toBe(false)
    expect(put).toHaveBeenCalledWith('/api/v1/ext/traffic/module', { enabled: false })
    expect(controller.moduleState.value?.enabled).toBe(true)
    expect(controller.moduleError.value).toBeTruthy()
  })

  test('停用模块时保留配置，且 used_by_theme 为假时可关闭一次性提示', async () => {
    const sampleNodes: TrafficNodeItem[] = [
      {
        id: 1,
        name: 'Tokyo-01',
        config: {
          quota_bytes: 1_000_000_000_000,
          direction: 'both',
          reset_day: 1,
          expires_on: '2026-12-31',
          count_from: 1_764_000_000_000,
        },
        used_bytes: 250_000_000_000,
        period_start: '2026-12-01',
        calibration: null,
      },
    ]
    const get = vi.fn(async (url: string) => {
      if (url === '/api/v1/ext/traffic/module') {
        return { enabled: true, used_by_theme: false }
      }
      return sampleNodes
    })
    const put = vi.fn(async () => ({ enabled: false, used_by_theme: false }))

    const controller = createTrafficController({ http: createMockHttp({ get, put }) })
    await controller.load()
    expect(controller.moduleState.value?.used_by_theme).toBe(false)
    expect(controller.themeUnusedNoticed.value).toBe(false)

    controller.dismissThemeUnusedNotice()
    expect(controller.themeUnusedNoticed.value).toBe(true)

    const disabled = await controller.setModuleEnabled(false)
    expect(disabled).toBe(true)
    expect(controller.moduleState.value?.enabled).toBe(false)
    expect(controller.nodes.value).toHaveLength(1)
  })

  test('配置保存请求体（含单位换算与 null 值）、422 字段错误与删除配置', async () => {
    const put = vi.fn(async () => ({}))
    const del = vi.fn(async () => undefined)
    const controller = createTrafficController({ http: createMockHttp({ put, delete: del }) })

    const quotaBytes = parseTrafficBytesInput('2', 'TB')
    await controller.saveNodeConfig(7, {
      quota_bytes: quotaBytes,
      direction: 'out',
      reset_day: 15,
      expires_on: null,
      count_from: 1_764_285_620_000,
    })
    expect(put).toHaveBeenCalledWith('/api/v1/ext/traffic/nodes/7', {
      quota_bytes: 2_000_000_000_000,
      direction: 'out',
      reset_day: 15,
      expires_on: null,
      count_from: 1_764_285_620_000,
    })

    await controller.saveNodeConfig(8, {
      quota_bytes: null,
      direction: 'both',
      reset_day: 1,
      expires_on: '2027-01-01',
      count_from: 1_764_285_620_000,
    })
    expect(put).toHaveBeenCalledWith('/api/v1/ext/traffic/nodes/8', {
      quota_bytes: null,
      direction: 'both',
      reset_day: 1,
      expires_on: '2027-01-01',
      count_from: 1_764_285_620_000,
    })

    const err422 = new ApiError({
      status: 422,
      code: 'VALIDATION_FAILED',
      message: 'validation failed',
      fields: {
        reset_day: 'out_of_range',
        count_from: 'required',
      },
    })
    const formatted = formatApiError(err422)
    expect(formatted.fieldErrors).toEqual({
      reset_day: 'out_of_range',
      count_from: 'required',
    })

    await controller.deleteNodeConfig(7)
    expect(del).toHaveBeenCalledWith('/api/v1/ext/traffic/nodes/7')
  })

  test('校准录入、清除与未配置节点 404 错误', async () => {
    const put = vi.fn(async (url: string) => {
      if (url.endsWith('/99/calibration')) {
        throw new ApiError({ status: 404, code: 'NOT_FOUND', message: 'node not configured' })
      }
      return undefined
    })
    const del = vi.fn(async () => undefined)
    const controller = createTrafficController({ http: createMockHttp({ put, delete: del }) })

    const usedBytes = parseTrafficBytesInput('120', 'GB', { allowZero: true })!
    await controller.saveCalibration(3, { used_bytes: usedBytes })
    expect(put).toHaveBeenCalledWith('/api/v1/ext/traffic/nodes/3/calibration', {
      used_bytes: 120_000_000_000,
    })

    await controller.clearCalibration(3)
    expect(del).toHaveBeenCalledWith('/api/v1/ext/traffic/nodes/3/calibration')

    await expect(controller.saveCalibration(99, { used_bytes: 0 })).rejects.toMatchObject({
      status: 404,
      code: 'NOT_FOUND',
    })
  })

  test('空状态与列表加载错误状态', async () => {
    const getEmpty = vi.fn(async (url: string) => {
      if (url === '/api/v1/ext/traffic/module') {
        return { enabled: true, used_by_theme: true }
      }
      return []
    })
    const emptyController = createTrafficController({ http: createMockHttp({ get: getEmpty }) })
    await emptyController.load()
    expect(emptyController.nodes.value).toEqual([])
    expect(emptyController.loadError.value).toBe('')

    const getFail = vi.fn(async () => {
      throw new ApiError({ status: 500, code: 'INTERNAL', message: 'boom' })
    })
    const failController = createTrafficController({ http: createMockHttp({ get: getFail }) })
    await failController.load()
    expect(failController.loadError.value).toBe('服务内部错误')
    expect(failController.nodes.value).toEqual([])
  })

  test('并发 load 时旧响应不覆盖新数据', async () => {
    let resolveFirstNodes!: (val: unknown) => void
    let resolveSecondNodes!: (val: unknown) => void
    let call = 0
    const get = vi.fn((url: string) => {
      if (url === '/api/v1/ext/traffic/module') {
        return Promise.resolve({ enabled: true, used_by_theme: true })
      }
      call += 1
      if (call === 1) {
        return new Promise((resolve) => {
          resolveFirstNodes = resolve
        })
      }
      return new Promise((resolve) => {
        resolveSecondNodes = resolve
      })
    })
    const controller = createTrafficController({ http: createMockHttp({ get }) })

    const p1 = controller.load()
    const p2 = controller.load()

    resolveSecondNodes([{ id: 2, name: 'new-node', config: null, used_bytes: null, period_start: null, calibration: null }])
    await p2
    expect(controller.nodes.value.map((n) => n.id)).toEqual([2])
    expect(controller.loading.value).toBe(false)

    resolveFirstNodes([{ id: 1, name: 'stale-node', config: null, used_bytes: null, period_start: null, calibration: null }])
    await p1
    expect(controller.nodes.value.map((n) => n.id)).toEqual([2])
  })
})

describe('TrafficSettingsPage SSR 渲染', () => {
  test('页面正常渲染分段标签、模块开关与表格列', async () => {
    const router = await createAdminTestRouter('/admin/settings/traffic')
    const pinia = createPinia()
    const session = useSessionStore(pinia)
    session.user = { id: 1, username: 'admin', role: 'admin' }

    const app = createSSRApp({
      render: () => h(TrafficSettingsPage),
    })
    app.use(pinia)
    app.use(router)
    app.use(i18n)

    const html = await renderToString(app)
    expect(html).toContain('流量与到期')
    expect(html).toContain('启用流量与到期模块')
    expect(html).toContain('计费方向')
    expect(html).toContain('本期用量与进度')
    expect(html).toContain('到期与剩余天数')
  })
})

describe('TrafficConfigDialog 未修改字段原样提交', () => {
  test('打开后不修改直接保存时原样提交原始 quota_bytes 与 count_from；修改后按输入换算', async () => {
    const rawQuotaBytes = 1_234_567_890_123 // 1.234567890123 TB，四位小数会截断
    const rawCountFromMs = 1_760_000_045_678 // 含秒和毫秒
    const node: TrafficNodeItem = {
      id: 7,
      name: 'node-alpha',
      config: {
        quota_bytes: rawQuotaBytes,
        direction: 'both',
        reset_day: 15,
        expires_on: '2026-12-31',
        count_from: rawCountFromMs,
      },
      used_bytes: 0,
      period_start: null,
      calibration: null,
    }
    const onSave = vi.fn().mockResolvedValue(undefined)

    let captured: {
      quotaValue: string
      quotaUnit: string
      countFrom: string
      onSubmit: () => Promise<void>
    } | null = null

    const app = createSSRApp({
      render: () => h(TrafficConfigDialog, { open: true, node, onSave }),
    })
    app.use(createPinia())
    app.use(i18n)
    app.mixin({
      serverPrefetch() {
        const internal = (this as unknown as { $?: { type?: unknown; exposed?: unknown } }).$
        if (internal?.type === TrafficConfigDialog && internal.exposed) {
          captured = proxyRefs(internal.exposed as Record<string, unknown>) as typeof captured
        }
      },
    })
    await renderToString(app)
    expect(captured).not.toBeNull()

    // 不修改任何字段直接保存：原样提交原始字节数与原始毫秒值
    await captured!.onSubmit()
    expect(onSave).toHaveBeenLastCalledWith(7, {
      quota_bytes: rawQuotaBytes,
      direction: 'both',
      reset_day: 15,
      expires_on: '2026-12-31',
      count_from: rawCountFromMs,
    })

    // 修改配额与起始时间后再保存：按输入换算
    captured!.quotaValue = '2'
    captured!.quotaUnit = 'TB'
    captured!.countFrom = '2026-05-01T10:30'
    await captured!.onSubmit()
    expect(onSave).toHaveBeenLastCalledWith(7, {
      quota_bytes: 2_000_000_000_000,
      direction: 'both',
      reset_day: 15,
      expires_on: '2026-12-31',
      count_from: new Date('2026-05-01T10:30').getTime(),
    })
  })
})
