import { createSSRApp, h } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import { describe, expect, test, vi } from 'vitest'
import { i18n } from '../i18n'
import { ApiError, type HttpClient } from '../shared'
import {
  buildNetcardSettingsPayload,
  createNetcardController,
  REFERENCE_SERVICE_NONE,
  type NetcardModuleState,
  type NetcardSettings,
} from './netcard'
import NetcardSettingsPage from './pages/NetcardSettingsPage.vue'
import { adminRoutes } from './routes'
import type { AdminService } from './services'

const SAMPLE_SERVICES: AdminService[] = [
  {
    id: 11,
    owner_id: 1,
    created_at: 1_764_200_000_000,
    updated_at: 1_764_200_000_000,
    name: '电信广州',
    weight: 10,
    type: 'tcp',
    target: 'ct-gz.example.com:443',
    operator: 'ct', ip_family: 'ipv4',
    interval_secs: 30,
    probe_mode: 'large',
    packet_size: null,
    cover: 'exclude',
    server_ids: [],
    hidden_for_guest: false,
    notification_group_id: null,
    notify_failure: false,
    max_latency_ms: 0,
    min_latency_ms: 0,
    notify_latency: false,
    enable_trigger_tasks: false,
    failure_task_ids: [],
    recover_task_ids: [],
  },
  {
    id: 12,
    owner_id: 1,
    created_at: 1_764_200_000_000,
    updated_at: 1_764_200_000_000,
    name: '联通上海',
    weight: 9,
    type: 'tcp',
    target: 'cu-sh.example.com:443',
    operator: 'cu', ip_family: 'ipv4',
    interval_secs: 30,
    probe_mode: 'large',
    packet_size: null,
    cover: 'exclude',
    server_ids: [],
    hidden_for_guest: false,
    notification_group_id: null,
    notify_failure: false,
    max_latency_ms: 0,
    min_latency_ms: 0,
    notify_latency: false,
    enable_trigger_tasks: false,
    failure_task_ids: [],
    recover_task_ids: [],
  },
  {
    id: 20,
    owner_id: 1,
    created_at: 1_764_200_000_000,
    updated_at: 1_764_200_000_000,
    name: '海外对照节点',
    weight: 5,
    type: 'icmp',
    target: 'ref.example.com',
    operator: 'other', ip_family: 'ipv4',
    interval_secs: 30,
    probe_mode: null,
    packet_size: null,
    cover: 'exclude',
    server_ids: [],
    hidden_for_guest: false,
    notification_group_id: null,
    notify_failure: false,
    max_latency_ms: 0,
    min_latency_ms: 0,
    notify_latency: false,
    enable_trigger_tasks: false,
    failure_task_ids: [],
    recover_task_ids: [],
  },
]

const FACTORY_SETTINGS: NetcardSettings = {
  auto_by_operator: true,
  groups: [
    { key: 'ct', name: '电信', service_ids: [] },
    { key: 'cu', name: '联通', service_ids: [] },
    { key: 'cm', name: '移动', service_ids: [] },
  ],
  window_start: '14:00',
  window_hours: 12,
  reference_service_id: null,
}

function createMockHttp(options: {
  moduleState?: NetcardModuleState
  settings?: NetcardSettings
  services?: AdminService[]
  putModuleImpl?: (body: unknown) => Promise<NetcardModuleState>
  putSettingsImpl?: (body: unknown) => Promise<NetcardSettings>
  loadError?: unknown
}) {
  const get = vi.fn(async (url: string) => {
    if (options.loadError) {
      throw options.loadError
    }
    if (url === '/api/v1/ext/netcard/module') {
      return options.moduleState ?? { enabled: true, used_by_theme: true }
    }
    if (url === '/api/v1/ext/netcard/settings') {
      return options.settings ?? FACTORY_SETTINGS
    }
    if (url === '/api/v1/services') {
      return options.services ?? SAMPLE_SERVICES
    }
    throw new Error(`Unexpected GET ${url}`)
  })

  const put = vi.fn(async (url: string, body?: unknown) => {
    if (url === '/api/v1/ext/netcard/module') {
      if (options.putModuleImpl) {
        return options.putModuleImpl(body)
      }
      const nextEnabled = Boolean((body as { enabled: boolean }).enabled)
      return {
        enabled: nextEnabled,
        used_by_theme: options.moduleState?.used_by_theme ?? true,
      }
    }
    if (url === '/api/v1/ext/netcard/settings') {
      if (options.putSettingsImpl) {
        return options.putSettingsImpl(body)
      }
      return body as NetcardSettings
    }
    throw new Error(`Unexpected PUT ${url}`)
  })

  return {
    get,
    put,
    http: {
      get: get as unknown as HttpClient['get'],
      put: put as unknown as HttpClient['put'],
    },
  }
}

describe('卡片网络信息路由与权限', () => {
  test('路由 /admin/settings/netcard 仅管理员可访问', () => {
    const adminRoot = adminRoutes.find((route) => route.path === '/admin')
    const netcardRoute = adminRoot?.children?.find(
      (route) => route.name === 'admin-settings-netcard',
    )
    expect(netcardRoute?.path).toBe('settings/netcard')
    expect(netcardRoute?.meta).toEqual({ area: 'admin', access: 'authenticated' })
  })
})

describe('卡片网络信息控制器（API71、API75、API40）', () => {
  test('模块开关：停用后保留配置，409 按接口错误展示且不改变状态', async () => {
    const { http, put } = createMockHttp({
      moduleState: { enabled: true, used_by_theme: true },
      putModuleImpl: async (body) => {
        const enabled = (body as { enabled: boolean }).enabled
        if (!enabled) {
          throw new ApiError({
            status: 409,
            code: 'CONFLICT',
            message: 'Module is required by active theme',
          })
        }
        return { enabled: true, used_by_theme: true }
      },
    })

    const controller = createNetcardController({
      http,
      t: (key) => i18n.global.t(key),
    })
    await controller.load()

    expect(controller.moduleState.value?.enabled).toBe(true)
    const ok = await controller.setModuleEnabled(false)
    expect(ok).toBe(false)
    expect(put).toHaveBeenCalledWith('/api/v1/ext/netcard/module', { enabled: false })
    expect(controller.moduleState.value?.enabled).toBe(true)
    expect(controller.moduleError.value).toBeTruthy()
    expect(controller.form.groups).toHaveLength(3)
  })

  test('主题未使用提示条件：used_by_theme 为 false 时提示一次，关闭后不再提示', async () => {
    const { http } = createMockHttp({
      moduleState: { enabled: true, used_by_theme: false },
    })

    const controller = createNetcardController({
      http,
      t: (key) => i18n.global.t(key),
    })
    await controller.load()

    expect(controller.moduleState.value?.used_by_theme).toBe(false)
    expect(controller.themeUnusedNoticed.value).toBe(false)
    controller.dismissThemeUnusedNotice()
    expect(controller.themeUnusedNoticed.value).toBe(true)
  })

  test('读取与保存请求体：固定电信/联通/移动三组顺序与空对照目标', async () => {
    const { http, get, put } = createMockHttp({
      settings: FACTORY_SETTINGS,
      services: SAMPLE_SERVICES,
    })

    const controller = createNetcardController({
      http,
      t: (key) => i18n.global.t(key),
    })
    await controller.load()

    expect(get).toHaveBeenCalledWith('/api/v1/ext/netcard/module')
    expect(get).toHaveBeenCalledWith('/api/v1/ext/netcard/settings')
    expect(get).toHaveBeenCalledWith('/api/v1/services')
    expect(controller.form.window_start).toBe('14:00')
    expect(controller.form.window_hours).toBe('12')
    expect(controller.form.reference_service_id).toBe(REFERENCE_SERVICE_NONE)

    expect(controller.form.auto_by_operator).toBe(true)
    expect(controller.form.groups.map((g) => g.key)).toEqual(['ct', 'cu', 'cm'])
    controller.form.auto_by_operator = false
    controller.form.groups[0]!.service_ids = [11]
    controller.form.groups[1]!.service_ids = [12]
    controller.form.window_start = '08:30'
    controller.form.window_hours = '6'
    controller.form.reference_service_id = REFERENCE_SERVICE_NONE

    const saved = await controller.save()
    expect(saved).toBe(true)
    expect(put).toHaveBeenCalledWith('/api/v1/ext/netcard/settings', {
      auto_by_operator: false,
      groups: [
        { key: 'ct', name: '电信', service_ids: [11] },
        { key: 'cu', name: '联通', service_ids: [12] },
        { key: 'cm', name: '移动', service_ids: [] },
      ],
      window_start: '08:30',
      window_hours: 6,
      reference_service_id: null,
    })

    controller.form.reference_service_id = '20'
    expect(buildNetcardSettingsPayload(controller.form).reference_service_id).toBe(20)
  })

  test('旧组规范化去重，未处理的遗留映射阻止保存', async () => {
    const legacySettings: NetcardSettings = {
      auto_by_operator: false,
      groups: [
        { key: 'unicom', name: 'China Unicom', service_ids: [12] },
        { key: 'telecom', name: '中国电信', service_ids: [11, 11] },
        { key: 'ct', name: '电信', service_ids: [11] },
        { key: 'custom-hk', name: '香港专线', service_ids: [20] },
      ],
      window_start: '14:00',
      window_hours: 12,
      reference_service_id: 20,
    }
    const { http, put } = createMockHttp({
      settings: legacySettings,
      services: SAMPLE_SERVICES,
    })

    const controller = createNetcardController({
      http,
      t: (key) => i18n.global.t(key),
    })
    await controller.load()

    expect(controller.form.groups.map((g) => ({ key: g.key, name: g.name, service_ids: g.service_ids }))).toEqual([
      { key: 'ct', name: '电信', service_ids: [11] },
      { key: 'cu', name: '联通', service_ids: [12] },
      { key: 'cm', name: '移动', service_ids: [] },
    ])

    expect(controller.form.legacy_groups).toEqual([
      { key: 'custom-hk', name: '香港专线', service_ids: [20] },
    ])
    expect(await controller.save()).toBe(false)
    expect(controller.formError.value).toBeTruthy()
    expect(put).not.toHaveBeenCalled()
    controller.form.groups[0]!.service_ids.push(20)
    controller.form.legacy_groups.splice(0, 1)
    expect(await controller.save()).toBe(true)
    expect(put).toHaveBeenCalledWith('/api/v1/ext/netcard/settings', {
      auto_by_operator: false,
      groups: [
        { key: 'ct', name: '电信', service_ids: [11, 20] },
        { key: 'cu', name: '联通', service_ids: [12] },
        { key: 'cm', name: '移动', service_ids: [] },
      ],
      window_start: '14:00',
      window_hours: 12,
      reference_service_id: 20,
    })
  })

  test('422 字段错误按点号路径对应到表单项', async () => {
    const { http } = createMockHttp({
      putSettingsImpl: async () => {
        throw new ApiError({
          status: 422,
          code: 'VALIDATION_FAILED',
          message: 'Validation failed',
          fields: {
            'groups.0.service_ids': 'INVALID_SERVICE',
            window_hours: 'OUT_OF_RANGE',
            reference_service_id: 'NOT_FOUND',
          },
        })
      },
    })

    const controller = createNetcardController({
      http,
      t: (key) => i18n.global.t(key),
    })
    await controller.load()

    const saved = await controller.save()
    expect(saved).toBe(false)
    expect(controller.fieldErrors.value['groups.0.service_ids']).toBe('INVALID_SERVICE')
    expect(controller.fieldErrors.value.window_hours).toBe('OUT_OF_RANGE')
    expect(controller.fieldErrors.value.reference_service_id).toBeTruthy()
    expect(controller.formError.value).toBe('')
  })

  test('422 含无法定位到输入框的字段错误时显示表单级错误，可定位的错误仍保留在字段上', async () => {
    const { http } = createMockHttp({
      putSettingsImpl: async () => {
        throw new ApiError({
          status: 422,
          code: 'VALIDATION_FAILED',
          message: 'Validation failed',
          fields: {
            'groups.0.key': 'DUPLICATE',
            window_hours: 'OUT_OF_RANGE',
          },
        })
      },
    })

    const controller = createNetcardController({
      http,
      t: (key) => i18n.global.t(key),
    })
    await controller.load()

    const saved = await controller.save()
    expect(saved).toBe(false)
    expect(controller.fieldErrors.value['groups.0.key']).toBe('DUPLICATE')
    expect(controller.fieldErrors.value.window_hours).toBe('OUT_OF_RANGE')
    expect(controller.formError.value).toContain('（DUPLICATE）')
  })

  test('空监测服务状态与加载错误状态', async () => {
    const emptyMock = createMockHttp({
      services: [],
    })
    const emptyController = createNetcardController({
      http: emptyMock.http,
      t: (key) => i18n.global.t(key),
    })
    await emptyController.load()
    expect(emptyController.loaded.value).toBe(true)
    expect(emptyController.services.value).toEqual([])
    expect(emptyController.loadError.value).toBe('')

    const errorMock = createMockHttp({
      loadError: new ApiError({
        status: 500,
        code: 'INTERNAL',
        message: 'Server error',
      }),
    })
    const errorController = createNetcardController({
      http: errorMock.http,
      t: (key) => i18n.global.t(key),
    })
    await errorController.load()
    expect(errorController.loaded.value).toBe(false)
    expect(errorController.loadError.value).toBeTruthy()
  })

  test('并发 load 时旧响应不覆盖新数据', async () => {
    let resolveFirstSettings!: (val: NetcardSettings) => void
    let resolveSecondSettings!: (val: NetcardSettings) => void
    let settingsCall = 0

    const http: Pick<HttpClient, 'get' | 'put'> = {
      get: vi.fn((url: string) => {
        if (url === '/api/v1/ext/netcard/module') {
          return Promise.resolve({ enabled: true, used_by_theme: true })
        }
        if (url === '/api/v1/services') {
          return Promise.resolve([])
        }
        settingsCall += 1
        if (settingsCall === 1) {
          return new Promise<NetcardSettings>((resolve) => {
            resolveFirstSettings = resolve
          })
        }
        return new Promise<NetcardSettings>((resolve) => {
          resolveSecondSettings = resolve
        })
      }) as HttpClient['get'],
      put: vi.fn() as HttpClient['put'],
    }

    const controller = createNetcardController({
      http,
      t: (key) => i18n.global.t(key),
    })

    const p1 = controller.load()
    const p2 = controller.load()

    resolveSecondSettings({
      auto_by_operator: true,
      groups: [],
      window_start: '09:00',
      window_hours: 12,
      reference_service_id: null,
    })
    await p2
    expect(controller.form.window_start).toBe('09:00')
    expect(controller.loading.value).toBe(false)

    resolveFirstSettings({
      auto_by_operator: true,
      groups: [],
      window_start: '01:00',
      window_hours: 6,
      reference_service_id: null,
    })
    await p1
    expect(controller.form.window_start).toBe('09:00')
  })

  test('页面组件 SSR 渲染包含分段标签、模块开关与按当前语言显示的固定三组（无改名与排序控件）', async () => {
    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/', name: 'home', component: { template: '<div />' } },
        ...adminRoutes,
      ],
    })
    await router.push('/admin/settings/netcard')
    await router.isReady()

    const previousLocale = i18n.global.locale.value
    try {
      for (const [locale, expectedLabels] of [
        ['zh-CN', ['电信', '联通', '移动']],
        ['en', ['China Telecom', 'China Unicom', 'China Mobile']],
      ] as const) {
        i18n.global.locale.value = locale
        const app = createSSRApp({
          render: () => h(NetcardSettingsPage),
        })
        app.use(createPinia())
        app.use(i18n)
        app.use(router)
        app.mixin({
          created() {
            const internal = (this as unknown as {
              $?: {
                type?: unknown
                setupState?: {
                  controller?: ReturnType<typeof createNetcardController>
                }
              }
            }).$
            if (internal?.type === NetcardSettingsPage && internal.setupState?.controller) {
              const ctrl = internal.setupState.controller
              ctrl.loaded.value = true
              ctrl.form.auto_by_operator = false
              ctrl.form.groups = [
                { uid: 1, key: 'ct', name: '电信', service_ids: [11] },
                { uid: 2, key: 'cu', name: '联通', service_ids: [] },
                { uid: 3, key: 'cm', name: '移动', service_ids: [] },
              ]
              ctrl.form.window_start = '14:00'
              ctrl.form.window_hours = '12'
              ctrl.services.value = SAMPLE_SERVICES.map((s) => ({
                id: s.id,
                name: s.name,
                type: s.type,
                target: s.target,
              }))
            }
          },
        })

        const html = await renderToString(app)
        expect(html).toContain('pk-netcard-module-switch')
        expect(html).toContain(i18n.global.t('settings.tabs.netcard'))
        const [ct, cu, cm] = expectedLabels
        expect(html.indexOf(ct)).toBeGreaterThan(-1)
        expect(html.indexOf(cu)).toBeGreaterThan(html.indexOf(ct))
        expect(html.indexOf(cm)).toBeGreaterThan(html.indexOf(cu))
        expect(html).not.toContain('netcard-group-name-')
        expect(html).not.toContain('pk-netcard-group-card__actions')
        expect(html).toContain('netcard-group-services-')
      }
    } finally {
      i18n.global.locale.value = previousLocale
    }
  })
})
