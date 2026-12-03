import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { createSSRApp, h, type Component } from 'vue'
import { renderToString, type SSRContext } from 'vue/server-renderer'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import { i18n } from '../i18n'
import { ApiError } from '../shared'
import IpChangeNotifySettings from './components/IpChangeNotifySettings.vue'
import SettingsPage from './pages/SettingsPage.vue'
import {
  createSettingsController, normalizeCallbackHost, normalizeSettingHostname, validDnsServer,
  type ConnectionSettingsResponse, type SystemSettingsResponse,
  type SettingsFormState, type IpChangeNotifyForm,
} from './settings'
import type { AdminThemeItem } from './themes'

vi.mock('reka-ui', async (importOriginal) => {
  const actual = await importOriginal<typeof import('reka-ui')>()
  const portal = {
    setup(_props: unknown, { slots }: { slots: { default?: () => unknown } }) {
      return () => slots.default?.()
    },
  }
  return { ...actual, DialogPortal: portal, SelectPortal: portal, ComboboxPortal: portal }
})

const pageHttp = { get: vi.fn(), patch: vi.fn(), put: vi.fn(), post: vi.fn() }
vi.mock('./http', () => ({ useAdminHttp: () => pageHttp }))

function makeSystemSettings(
  overrides: Partial<SystemSettingsResponse> = {},
): SystemSettingsResponse {
  return {
    site_name: 'Pikalot Demo',
    language: 'zh-CN',
    custom_code: '<style>.front{}</style>',
    hide_footer: false,
    dashboard_custom_code: '<style>.dash{}</style>',
    default_packet_size: 1200,
    default_probe_mode: 'large',
    dispatch_timeout_secs: 60,
    web_real_ip_header: 'X-Forwarded-For',
    web_use_direct_ip: true,
    agent_real_ip_header: 'X-Real-IP',
    agent_use_direct_ip: true,
    oauth2_callback_host: '',
    reserved_hosts: [],
    ddns_dns_servers: [],
    ip_change_notify: { enabled: false, cover: 'exclude', server_ids: [], notification_group_id: null, show_full_ip: false },
    mcp_enabled: false,
    ...overrides,
  }
}

function makeConnectionSettings(
  overrides: Partial<ConnectionSettingsResponse> = {},
): ConnectionSettingsResponse {
  return {
    panel_port: 8008,
    agent_address: 'agent.example.com:8008',
    agent_tls: false,
    dispatch_timeout_secs: 60,
    migration: null,
    ...overrides,
  }
}

function makeThemes(): AdminThemeItem[] {
  return [
    {
      id: 'default',
      name: 'Official Default',
      version: '1.0.0',
      author: 'Pikalot',
      sdk_version: '1.0',
      requires: [],
      optional: ['traffic', 'netcard'],
      settings_schema: [],
      assets_base: null,
      official: true,
      builtin: true,
      active: true,
      missing_extensions: [],
      load_error: null,
    },
    {
      id: 'ocean',
      name: 'Ocean Theme',
      version: '2.0.0',
      author: 'Community',
      sdk_version: '1.0',
      requires: [],
      optional: [],
      settings_schema: [],
      assets_base: '/themes/ocean/v2/',
      official: false,
      builtin: false,
      active: false,
      missing_extensions: [],
      load_error: null,
    },
  ]
}


const group = { id: 3, name: 'Example notify group', owner_id: 1, notification_ids: [2], created_at: 0, updated_at: 0 }

function getResponse(path: string) {
  if (path === '/api/v1/settings') return Promise.resolve(makeSystemSettings())
  if (path === '/api/v1/settings/connection') return Promise.resolve(makeConnectionSettings())
  if (path === '/api/v1/themes') return Promise.resolve(makeThemes())
  if (path === '/api/v1/notification-groups') return Promise.resolve([group])
  throw new Error(`unexpected fixture path: ${path}`)
}

interface PageVm {
  form: SettingsFormState
  fieldErrors: Record<string, string>
  load: () => Promise<boolean>
  submitForm: () => Promise<boolean>
  p5FieldError: (field: string) => string | undefined
  dispose: () => void
}

interface IpVm {
  groups: typeof group[]
  loading: boolean
  loadError: string
  loadGroups: () => Promise<boolean>
  update: (value: Partial<IpChangeNotifyForm>) => void
  dispose: () => void
}

async function renderComponent<T>(component: Component, props: Record<string, unknown> = {}, prepare?: (vm: T) => Promise<void>) {
  let vm: T | null = null
  const app = createSSRApp({ render: () => h(component, props) })
  app.use(i18n)
  app.use(createPinia())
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
      if (prepare && internal.type === component) await prepare(internal.setupState as T)
    },
  })
  const context: SSRContext = {}
  const main = await renderToString(app, context)
  return { html: main + Object.values(context.teleports ?? {}).join(''), vm: vm! }
}


function controller() {
  return createSettingsController({ http: pageHttp, t: (key) => i18n.global.t(key) })
}

beforeEach(() => {
  vi.clearAllMocks()
  pageHttp.get.mockImplementation(getResponse)
  pageHttp.patch.mockImplementation(async (_path: string, body: object) => ({ ...makeSystemSettings(), ...body }))
  pageHttp.put.mockReset()
  pageHttp.post.mockReset()
  i18n.global.locale.value = 'zh-CN'
})

afterEach(() => { vi.unstubAllGlobals() })

describe('P5 设置字段', () => {
  test('回调与保留Host按ASCII主机名校验，DNS只接受IP及有效端口', () => {
    expect(normalizeSettingHostname('Panel.Example.')).toBe('panel.example')
    expect(normalizeSettingHostname('localhost')).toBe('localhost')
    expect(normalizeCallbackHost('')).toBe('')
    expect(normalizeCallbackHost('Panel.Example.:8443')).toBe('panel.example:8443')
    for (const value of ['127.0.0.1', '[::1]:443', 'https://panel.example', 'panel.example/path', 'panel.example:0', 'panel.example:65536']) {
      expect(normalizeCallbackHost(value), value).toBeNull()
    }
    for (const value of ['192.0.2.53', '192.0.2.53:5353', '2001:db8::53', '[2001:db8::53]:53', '::ffff:192.0.2.53']) {
      expect(validDnsServer(value), value).toBe(true)
    }
    for (const value of ['dns.example.com', '192.0.2.256', '192.0.2.01', '192.0.2.53:0', '[2001:db8::53]:65536', 'https://192.0.2.53']) {
      expect(validDnsServer(value), value).toBe(false)
    }
  })

  test('读取五个新增字段到控件并与已保存对象隔离，原三请求不增加依赖', async () => {
    const current = makeSystemSettings({
      oauth2_callback_host: 'panel.example', reserved_hosts: ['panel.example', 'api.example'],
      ddns_dns_servers: ['192.0.2.53', '[2001:db8::53]:5353'],
      ip_change_notify: { enabled: true, cover: 'include', server_ids: [1, 2], notification_group_id: 3, show_full_ip: true },
      mcp_enabled: true,
    })
    pageHttp.get.mockImplementation((path: string) => path === '/api/v1/settings' ? Promise.resolve(current) : getResponse(path))
    const ctrl = controller()
    expect(await ctrl.load()).toBe(true)
    expect(pageHttp.get).toHaveBeenCalledTimes(3)
    expect(ctrl.form.oauth2_callback_host).toBe('panel.example')
    expect(ctrl.form.reserved_hosts).toBe('panel.example, api.example')
    expect(ctrl.form.ddns_dns_servers).toBe('192.0.2.53, [2001:db8::53]:5353')
    expect(ctrl.form.ip_change_notify).toEqual({ enabled: true, cover: 'include', server_ids: '1, 2', notification_group_id: 3, show_full_ip: true })
    ctrl.form.ip_change_notify.enabled = false
    expect(ctrl.savedSettings.value?.ip_change_notify.enabled).toBe(true)
    ctrl.savedSettings.value?.ip_change_notify.server_ids.push(4)
    expect(current.ip_change_notify.server_ids).toEqual([1, 2])
    ctrl.dispose()
  })

  test('整页保存包含完整IP通知对象，允许空通知组且不清除停用配置', async () => {
    const ctrl = controller()
    await ctrl.load()
    Object.assign(ctrl.form, {
      oauth2_callback_host: 'Panel.Example.:8443', reserved_hosts: 'Panel.Example., api.example',
      ddns_dns_servers: '192.0.2.53, [2001:db8::53]:5353', mcp_enabled: true,
      ip_change_notify: { enabled: false, cover: 'include', server_ids: '1, 2', notification_group_id: null, show_full_ip: true },
    })
    expect(await ctrl.submitForm()).toBe(true)
    expect(pageHttp.patch).toHaveBeenCalledWith('/api/v1/settings', {
      ...makeSystemSettings(), oauth2_callback_host: 'panel.example:8443', reserved_hosts: ['panel.example', 'api.example'],
      ddns_dns_servers: ['192.0.2.53', '[2001:db8::53]:5353'], mcp_enabled: true,
      ip_change_notify: { enabled: false, cover: 'include', server_ids: [1, 2], notification_group_id: null, show_full_ip: true },
    })
    expect(pageHttp.put).not.toHaveBeenCalled()
    expect(pageHttp.post).not.toHaveBeenCalled()
    expect(ctrl.savedSettings.value?.ip_change_notify.server_ids).toEqual([1, 2])
    ctrl.dispose()
  })

  test('P5字段格式错误在提交前准确定位，未发送请求', async () => {
    const ctrl = controller()
    await ctrl.load()
    Object.assign(ctrl.form, { oauth2_callback_host: '127.0.0.1:443', reserved_hosts: 'panel.example,', ddns_dns_servers: '192.0.2.53:0' })
    ctrl.form.ip_change_notify.server_ids = '1, -2'
    expect(await ctrl.submitForm()).toBe(false)
    expect(Object.keys(ctrl.fieldErrors.value).sort()).toEqual(['ddns_dns_servers', 'ip_change_notify.server_ids', 'oauth2_callback_host', 'reserved_hosts'])
    expect(pageHttp.patch).not.toHaveBeenCalled()
    ctrl.dispose()
  })

  test('端口确认路径保留P5整页字段，确认前P5值非法时不提交', async () => {
    const ctrl = controller()
    await ctrl.load()
    ctrl.form.panel_port = '9009'
    ctrl.form.mcp_enabled = true
    expect(await ctrl.submitForm()).toBe(true)
    expect(ctrl.dialogOpen.value).toBe(true)
    ctrl.form.reserved_hosts = '127.0.0.1'
    const confirmation = { agentAddress: 'agent.example.com:9009', oldPortMode: 'coexist' as const, keepPorts: [] }
    expect(await ctrl.confirmConnectionDialog(confirmation)).toBe(false)
    expect(ctrl.fieldErrors.value.reserved_hosts).toBeTruthy()
    expect(pageHttp.patch).not.toHaveBeenCalled()
    ctrl.form.reserved_hosts = 'panel.example'
    await ctrl.submitForm()
    pageHttp.put.mockResolvedValue(makeConnectionSettings({ panel_port: 9009, agent_address: confirmation.agentAddress }))
    expect(await ctrl.confirmConnectionDialog(confirmation)).toBe(true)
    expect(pageHttp.patch).toHaveBeenCalledWith('/api/v1/settings', expect.objectContaining({ mcp_enabled: true, reserved_hosts: ['panel.example'] }))
    ctrl.dispose()
  })

  test('服务端403保持输入和原已保存设置', async () => {
    const ctrl = controller()
    await ctrl.load()
    ctrl.form.ip_change_notify.enabled = true
    pageHttp.patch.mockRejectedValue(new ApiError({ status: 403, code: 'FORBIDDEN', message: 'scope rejected' }))
    expect(await ctrl.submitForm()).toBe(false)
    expect(ctrl.formError.value).not.toBe('')
    expect(ctrl.form.ip_change_notify.enabled).toBe(true)
    expect(ctrl.savedSettings.value?.ip_change_notify.enabled).toBe(false)
    ctrl.dispose()
  })

  test('嵌套422显示在对应输入与IP通知卡片，失败保留修改', async () => {
    pageHttp.patch.mockRejectedValue(new ApiError({
      status: 422, code: 'VALIDATION_FAILED', message: 'invalid',
      fields: { 'reserved_hosts.0': 'fixture reserved error', 'ddns_dns_servers.0': 'fixture dns error', 'ip_change_notify.server_ids.0': 'fixture node missing', 'ip_change_notify.notification_group_id': 'fixture group missing' },
    }))
    const { html, vm } = await renderComponent<PageVm>(SettingsPage, {}, async (current) => {
      await current.load()
      current.form.reserved_hosts = 'panel.example'
      current.form.ip_change_notify.server_ids = '9'
      await current.submitForm()
    })
    for (const message of ['fixture reserved error', 'fixture dns error', 'fixture node missing', 'fixture group missing']) expect(html).toContain(message)
    expect(vm.form.reserved_hosts).toBe('panel.example')
    vm.dispose()
  })
})

describe('P5 IP通知与设置界面', () => {
  test('通知组独立加载和重试，不覆盖停用时的覆盖范围、节点和组', async () => {
    const value: IpChangeNotifyForm = { enabled: false, cover: 'exclude', server_ids: '2', notification_group_id: 3, show_full_ip: true }
    const changed = vi.fn()
    const { vm } = await renderComponent<IpVm>(IpChangeNotifySettings, { modelValue: value, disabled: false, errors: {}, 'onUpdate:modelValue': changed })
    pageHttp.get.mockRejectedValueOnce(new Error('fixture group failure'))
    expect(await vm.loadGroups()).toBe(false)
    expect(vm.loadError).toBe('fixture group failure')
    expect(value.notification_group_id).toBe(3)
    expect(await vm.loadGroups()).toBe(true)
    expect(vm.groups).toEqual([group])
    vm.update({ enabled: true })
    expect(changed).toHaveBeenCalledWith({ ...value, enabled: true })
    vm.dispose()
  })

  test('通知组晚到结果与卸载请求均丢弃', async () => {
    const pending: ((value: typeof group[]) => void)[] = []
    pageHttp.get.mockImplementation(() => new Promise<typeof group[]>((resolve) => pending.push(resolve)))
    const value: IpChangeNotifyForm = { enabled: false, cover: 'exclude', server_ids: '', notification_group_id: null, show_full_ip: false }
    const { vm } = await renderComponent<IpVm>(IpChangeNotifySettings, { modelValue: value, disabled: false, errors: {} })
    const first = vm.loadGroups()
    const second = vm.loadGroups()
    pending[1]([group])
    expect(await second).toBe(true)
    pending[0]([])
    expect(await first).toBe(false)
    expect(vm.groups).toEqual([group])
    const last = vm.loadGroups()
    vm.dispose()
    pending[2]([])
    expect(await last).toBe(false)
    expect(vm.groups).toEqual([group])
  })

  test.each(['zh-CN', 'en'] as const)('正式字段在 %s 按规定顺序呈现并保留默认MCP关闭', async (locale) => {
    i18n.global.locale.value = locale
    const { html, vm } = await renderComponent<PageVm>(SettingsPage, {}, async (current) => { await current.load() })
    const ids = ['settings-panel-port', 'settings-oauth-callback-host', 'settings-reserved-hosts', 'settings-agent-tls', 'settings-dispatch-timeout', 'settings-ddns-dns-servers', 'settings-web-real-ip-header', 'settings-agent-real-ip-header', 'settings-ip-notify-cover', 'settings-ip-notify-servers', 'settings-ip-notify-group', 'settings-mcp-enabled']
    const positions = ids.map((id) => html.indexOf(`id="${id}"`))
    expect(positions.every((position) => position >= 0)).toBe(true)
    expect(positions).toEqual([...positions].sort((a, b) => a - b))
    expect(html).toContain(locale === 'en' ? 'IP change notifications' : 'IP 变更通知')
    expect(html).toContain(locale === 'en' ? 'Check API token permissions' : '启用前请确认 API 令牌')
    expect(vm.form.mcp_enabled).toBe(false)
    vm.dispose()
  })
})
