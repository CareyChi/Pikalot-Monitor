import { beforeEach, describe, expect, test, vi } from 'vitest'
import { createSSRApp, h, type Component } from 'vue'
import { renderToString, type SSRContext } from 'vue/server-renderer'
import { createMemoryHistory, createRouter } from 'vue-router'
import { i18n } from '../i18n'
import { ApiError, type HttpClient } from '../shared'
import DdnsFormDialog from './components/DdnsFormDialog.vue'
import NatFormDialog from './components/NatFormDialog.vue'
import DdnsPage from './pages/DdnsPage.vue'
import NatPage from './pages/NatPage.vue'
import { buildDdnsPayload, createDdnsController, createDdnsForm, validateDdnsForm, type AdminDdns, type DdnsForm } from './ddns'
import { buildNatPayload, createNatController, createNatForm, normalizeNatDomain, validateNatForm, type AdminNat, type NatForm } from './nat'
import type { AdminServer } from './servers'
import { useServerEdit } from './useServerEdit'

vi.mock('reka-ui', async (importOriginal) => {
  const actual = await importOriginal<typeof import('reka-ui')>()
  const portal = {
    setup(_props: unknown, { slots }: { slots: { default?: () => unknown } }) {
      return () => slots.default?.()
    },
  }
  return { ...actual, DialogPortal: portal, SelectPortal: portal }
})

const pageHttp = { get: vi.fn(), post: vi.fn(), put: vi.fn() }
vi.mock('./http', () => ({ useAdminHttp: () => pageHttp }))

function profile(overrides: Partial<AdminDdns> = {}): AdminDdns {
  return {
    id: 3, owner_id: 1, created_at: 1767225600000, updated_at: 1767225600000,
    name: 'Example DDNS', provider: 'cloudflare', domains: ['node.example.com'],
    access_id: '', has_access_secret: true, max_retries: 3, enable_ipv4: true, enable_ipv6: false,
    webhook_url: '', webhook_method: 'GET', webhook_content_type: 'json',
    webhook_headers: '{}', webhook_body: '{}', ...overrides,
  }
}

function rule(overrides: Partial<AdminNat> = {}): AdminNat {
  return {
    id: 5, owner_id: 1, created_at: 1767225600000, updated_at: 1767225600000,
    name: 'Example proxy', server_id: 7, local_address: '127.0.0.1:8080', domain: 'service.example.com',
    enabled: true, ...overrides,
  }
}

function makeServer(overrides: Partial<AdminServer> = {}): AdminServer {
  return {
    id: 1,
    uuid: '00000000-0000-4000-8000-000000000001',
    name: 'demo-node-1',
    weight: 10,
    owner: { id: 1, username: 'admin-demo' },
    online: true,
    ipv4: '192.0.2.10',
    ipv6: '2001:db8::10',
    connected_address: 'agent.example.com:8008',
    connected_tls: false,
    agent_version: '0.1.0',
    protocol_state: 'current',
    update_error: null,
    force_update_disabled: false,
    remote_uninstall_disabled: false,
    uninstall_pending: false,
    uninstall_error: null,
    supports_terminal: true,
    supports_large_packet: true,
    enable_ddns: false,
    ddns_profile_ids: [],
    ddns_domain_override: null,
    hidden_for_guest: false,
    private_note: '',
    public_note: '',
    region_manual: null,
    region_detected: 'HK',
    region_ip: '192.0.2.10',
    region_checked_at: 1_700_000_000_000,
    ...overrides,
  }
}

interface FormVm<T> {
  form: T
  formError: string
  fieldErrors: Record<string, string>
  fieldError: (field: string) => string | undefined
  submit: () => Promise<boolean>
}

async function renderComponent<T>(component: Component, props: Record<string, unknown> = {}, load = false) {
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
      if (load && internal.type === component) await internal.setupState.controller?.load()
    },
  })
  const context: SSRContext = {}
  const main = await renderToString(app, context)
  return { html: main + Object.values(context.teleports ?? {}).join(''), vm: vm! }
}


beforeEach(() => {
  vi.clearAllMocks()
  pageHttp.get.mockImplementation((path: string) => Promise.resolve(path === '/api/v1/ddns' ? [profile()] : [rule()]))
  pageHttp.post.mockReset()
  pageHttp.put.mockReset()
  i18n.global.locale.value = 'zh-CN'
})

describe('DDNS 表单与密钥契约', () => {
  test('默认提供商、地址族与 Webhook 默认值，创建提交全部写入字段', () => {
    const form = createDdnsForm(null)
    expect(form).toEqual({
      name: '', provider: 'dummy', domains: '', access_id: '', access_secret: '', max_retries: '3',
      enable_ipv4: true, enable_ipv6: false, webhook_url: '', webhook_method: 'GET',
      webhook_content_type: 'json', webhook_headers: '{}', webhook_body: '{}',
    })
    Object.assign(form, { name: '  Example  ', domains: 'node.example.com, home.example.com', max_retries: '4' })
    expect(buildDdnsPayload(form, false)).toEqual({
      ...form, name: 'Example', domains: ['node.example.com', 'home.example.com'], max_retries: 4,
    })
  })

  test('明确可空字段回填控件默认值，提交采用完整表单值', () => {
    const form = createDdnsForm(profile({
      access_id: null, webhook_url: null, webhook_method: null,
      webhook_content_type: null, webhook_headers: null, webhook_body: null,
    }))
    expect(form.access_id).toBe('')
    expect(form.webhook_url).toBe('')
    expect(form.webhook_method).toBe('GET')
    expect(form.webhook_content_type).toBe('json')
    expect(form.webhook_headers).toBe('{}')
    expect(form.webhook_body).toBe('{}')
  })

  test('编辑不回填密钥，空输入省略保留，重新输入才更新，不发送只读字段', () => {
    const form = createDdnsForm(profile())
    expect(form.access_secret).toBe('')
    expect(validateDdnsForm(form, true, (key) => key)).toEqual({})
    const payload = buildDdnsPayload(form, true)
    for (const key of ['access_secret', 'id', 'owner_id', 'has_access_secret', 'created_at', 'updated_at']) expect(payload).not.toHaveProperty(key)
    form.access_secret = 'fixture-token'
    expect(buildDdnsPayload(form, true).access_secret).toBe('fixture-token')
  })

  test('域名、尝试次数和提供商凭据校验保留准确字段', () => {
    const form = createDdnsForm(null)
    expect(Object.keys(validateDdnsForm(form, false, (key) => key)).sort()).toEqual(['domains', 'name'])
    Object.assign(form, { name: 'DDNS', domains: 'node.example.com,', max_retries: '0', provider: 'tencentcloud' })
    expect(Object.keys(validateDdnsForm(form, false, (key) => key)).sort()).toEqual(['access_id', 'access_secret', 'domains', 'max_retries'])
    Object.assign(form, { domains: 'node.example.com', max_retries: '1', access_id: 'fixture-id', access_secret: 'fixture-key' })
    expect(validateDdnsForm(form, false, (key) => key)).toEqual({})
    for (const provider of ['cloudflare', 'he'] as const) {
      form.provider = provider
      form.access_id = ''
      expect(validateDdnsForm(form, false, (key) => key)).toEqual({})
      form.access_secret = ''
      expect(validateDdnsForm(form, false, (key) => key)).toHaveProperty('access_secret')
      form.access_secret = 'fixture-key'
    }
  })

  test('Webhook 校验地址与对象模板，保留变量原文并禁止非字符串请求头', () => {
    const form = createDdnsForm(profile({ provider: 'webhook' }))
    Object.assign(form, { webhook_url: 'file:///fixture', webhook_headers: '{"X":1}', webhook_body: '[]' })
    expect(Object.keys(validateDdnsForm(form, false, (key) => key)).sort()).toEqual(['webhook_body', 'webhook_headers', 'webhook_url'])
    Object.assign(form, { webhook_url: 'https://example.com/#DOMAIN#', webhook_headers: '{"Authorization":"#ACCESS_SECRET#"}', webhook_body: '{"ip":"#IP#","type":"#TYPE#"}' })
    expect(validateDdnsForm(form, false, (key) => key)).toEqual({})
    expect(buildDdnsPayload(form, true).webhook_body).toBe(form.webhook_body)
  })

  test('422 嵌套域名错误显示且不关闭或清空编辑内容', async () => {
    const save = vi.fn().mockRejectedValueOnce(new ApiError({
      status: 422, code: 'VALIDATION_FAILED', message: 'invalid', fields: { 'domains.0': 'fixture domain error' },
    })).mockResolvedValueOnce(profile())
    const changed = vi.fn()
    const { vm } = await renderComponent<FormVm<DdnsForm>>(DdnsFormDialog, {
      open: true, profile: profile(), onSubmitDdns: save, 'onUpdate:open': changed,
    })
    expect(await vm.submit()).toBe(false)
    expect(vm.fieldError('domains')).toBe('fixture domain error')
    expect(vm.form.domains).toBe('node.example.com')
    expect(changed).not.toHaveBeenCalled()
    expect(save.mock.calls[0]?.[0]).not.toHaveProperty('access_secret')
    expect(await vm.submit()).toBe(true)
    expect(changed).toHaveBeenCalledWith(false)
  })
})

describe('内网穿透表单契约', () => {
  test('默认启用，域名去大小写和末尾点，保存仅包含 API50 写入字段', () => {
    expect(createNatForm(null)).toEqual({ name: '', server_id: '', local_address: '', domain: '', enabled: true })
    const form = createNatForm(rule())
    Object.assign(form, { name: '  Proxy  ', domain: 'SERVICE.Example.Com.', local_address: ' [::1]:8080 ' })
    expect(validateNatForm(form, (key) => key)).toEqual({})
    expect(buildNatPayload(form)).toEqual({ name: 'Proxy', server_id: 7, local_address: '[::1]:8080', domain: 'service.example.com', enabled: true })
  })

  test('拒绝 IP/localhost/协议/端口/路径与无效节点或本地端口', () => {
    for (const domain of ['127.0.0.1', '[::1]', 'localhost', 'LOCALHOST.', 'https://service.example.com', 'service.example.com:80', 'service.example.com/path', 'a..example', '-bad.example']) {
      expect(normalizeNatDomain(domain), domain).toBeNull()
    }
    const form = createNatForm(rule())
    Object.assign(form, { server_id: '9007199254740992', local_address: '127.0.0.1:0', domain: 'service.example.com:80' })
    expect(Object.keys(validateNatForm(form, (key) => key)).sort()).toEqual(['domain', 'local_address', 'server_id'])
    form.local_address = 'host/path:80'
    expect(validateNatForm(form, (key) => key)).toHaveProperty('local_address')
  })

  test('409 域名冲突保持弹窗与输入，成功后才关闭', async () => {
    const save = vi.fn().mockRejectedValueOnce(new ApiError({
      status: 409, code: 'CONFLICT', message: 'fixture conflict', detail: 'host reserved',
    })).mockResolvedValueOnce(rule())
    const changed = vi.fn()
    const { vm } = await renderComponent<FormVm<NatForm>>(NatFormDialog, {
      open: true, rule: rule(), onSubmitNat: save, 'onUpdate:open': changed,
    })
    expect(await vm.submit()).toBe(false)
    expect(vm.formError).toContain('host reserved')
    expect(vm.form.domain).toBe('service.example.com')
    expect(changed).not.toHaveBeenCalled()
    expect(await vm.submit()).toBe(true)
    expect(changed).toHaveBeenCalledWith(false)
  })
})

describe('DDNS 与内网穿透请求', () => {
  test('独立加载列表并准确调用 API49/50 创建、修改、批量删除', async () => {
    const ddns = createDdnsController(pageHttp)
    const nat = createNatController(pageHttp)
    expect(await ddns.load()).toBe(true)
    expect(await nat.load()).toBe(true)
    expect(ddns.profiles.value).toEqual([profile()])
    expect(nat.rules.value).toEqual([rule()])
    const ddnsPayload = buildDdnsPayload(createDdnsForm(profile()), true)
    await ddns.save(ddnsPayload, null)
    expect(pageHttp.post).toHaveBeenLastCalledWith('/api/v1/ddns', ddnsPayload)
    await ddns.save(ddnsPayload, 3)
    expect(pageHttp.put).toHaveBeenLastCalledWith('/api/v1/ddns/3', ddnsPayload)
    await ddns.remove([3])
    expect(pageHttp.post).toHaveBeenLastCalledWith('/api/v1/ddns/batch-delete', { ids: [3] })
    const natPayload = buildNatPayload(createNatForm(rule()))
    await nat.save(natPayload, null)
    expect(pageHttp.post).toHaveBeenLastCalledWith('/api/v1/nat', natPayload)
    await nat.save(natPayload, 5)
    expect(pageHttp.put).toHaveBeenLastCalledWith('/api/v1/nat/5', natPayload)
    await nat.remove([5])
    expect(pageHttp.post).toHaveBeenLastCalledWith('/api/v1/nat/batch-delete', { ids: [5] })
  })

  test('旧请求及卸载后的返回不覆盖两类列表', async () => {
    for (const kind of ['ddns', 'nat'] as const) {
      const pending: ((value: unknown) => void)[] = []
      const get = vi.fn<(path: string, options?: { signal?: AbortSignal }) => Promise<unknown>>(
        () => new Promise((resolve) => pending.push(resolve)),
      )
      const http = { ...pageHttp, get: get as unknown as HttpClient['get'] }
      const controller = kind === 'ddns' ? createDdnsController(http) : createNatController(http)
      const list = 'profiles' in controller ? controller.profiles : controller.rules
      const record = kind === 'ddns' ? profile : rule
      const old = record({ id: 11, name: 'Old request fixture' })
      const latest = record({ id: 22, name: 'Latest request fixture' })
      const disposed = record({ id: 33, name: 'Disposed request fixture' })
      const first = controller.load()
      const firstSignal = get.mock.calls[0]?.[1]?.signal
      expect(firstSignal?.aborted).toBe(false)
      const second = controller.load()
      expect(firstSignal?.aborted).toBe(true)
      pending[1]([latest])
      expect(await second).toBe(true)
      expect(list.value).toEqual([latest])
      pending[0]([old])
      expect(await first).toBe(false)
      expect(list.value).toEqual([latest])
      const last = controller.load()
      const lastSignal = get.mock.calls[2]?.[1]?.signal
      expect(lastSignal?.aborted).toBe(false)
      controller.dispose()
      expect(lastSignal?.aborted).toBe(true)
      pending[2]([disposed])
      expect(await last).toBe(false)
      expect(list.value).toEqual([latest])
      expect(controller.loadError.value).toBe('')
    }
  })
})

describe('DDNS 与内网穿透界面', () => {
  test.each([DdnsPage, NatPage])('呈现数据、空态和错误态', async (component) => {
    const loaded = await renderComponent(component, {}, true)
    expect(loaded.html).toContain(component === DdnsPage ? 'node.example.com' : '127.0.0.1:8080')
    expect(loaded.html).toContain('批量删除')
    expect(loaded.html).toContain('新增')
    pageHttp.get.mockResolvedValue([])
    expect((await renderComponent(component, {}, true)).html).toContain('没有内容')
    pageHttp.get.mockRejectedValue(new Error('fixture list error'))
    expect((await renderComponent(component, {}, true)).html).toContain('fixture list error')
  })

  test.each(['zh-CN', 'en'] as const)('双语表单全部正式字段与密钥保留提示 %s', async (locale) => {
    i18n.global.locale.value = locale
    const ddns = await renderComponent(DdnsFormDialog, { open: true, profile: profile(), onSubmitDdns: vi.fn() })
    for (const id of ['ddns-name', 'ddns-provider', 'ddns-domains', 'ddns-access-id', 'ddns-access-secret', 'ddns-max-retries', 'ddns-webhook-url', 'ddns-webhook-method', 'ddns-webhook-content-type', 'ddns-webhook-headers', 'ddns-webhook-body']) expect(ddns.html).toContain(`id="${id}"`)
    expect(ddns.html).toContain('type="password"')
    expect(ddns.html).toContain('placeholder="https://example.com/ddns"')
    expect(ddns.html).toContain(locale === 'en' ? 'Saved; leave blank to keep' : '已保存，留空保留')
    expect(ddns.html).toContain(locale === 'en' ? 'Enable IPv6' : '启用 IPv6')
    expect(ddns.html).toContain(locale === 'en' ? 'Maximum attempts (including the first)' : '最大尝试次数（含首次）')
    const nat = await renderComponent(NatFormDialog, { open: true, rule: rule(), onSubmitNat: vi.fn() })
    for (const id of ['nat-name', 'nat-server-id', 'nat-local-address', 'nat-domain']) expect(nat.html).toContain(`id="${id}"`)
    expect(nat.html).toContain(locale === 'en' ? 'Enabled' : '启用')
  })

  test('节点编辑保持既有 DDNS 保存接线，禁用不清除已存配置', async () => {
    const server = makeServer({ id: 7, enable_ddns: true, ddns_profile_ids: [3], ddns_domain_override: { '3': ['node.example.com'] } })
    const patch = vi.fn<(path: string, body: unknown) => Promise<AdminServer>>(async () => server)
    const edit = useServerEdit({ http: { patch: patch as unknown as HttpClient['patch'], post: vi.fn() }, t: (key) => key })
    edit.initFromServer(server)
    expect(edit.ddnsProfileIdsText.value).toBe('3')
    edit.ddnsProfileIdsText.value = '3, 4'
    edit.ddnsDomainOverrideText.value = '{"4":["home.example.com"]}'
    await edit.submit()
    expect(patch).toHaveBeenLastCalledWith('/api/v1/servers/7', expect.objectContaining({
      enable_ddns: true, ddns_profile_ids: [3, 4], ddns_domain_override: { '4': ['home.example.com'] },
    }))
    edit.enableDdns.value = false
    await edit.submit()
    expect(patch.mock.calls[1]?.[1]).not.toHaveProperty('ddns_profile_ids')
    expect(patch.mock.calls[1]?.[1]).not.toHaveProperty('ddns_domain_override')
  })
})
