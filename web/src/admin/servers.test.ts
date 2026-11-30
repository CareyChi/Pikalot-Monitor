import { createSSRApp, h } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createPinia } from 'pinia'
import { afterEach, describe, expect, test, vi } from 'vitest'
import { i18n } from '../i18n'
import { ApiError, useSessionStore, type HttpClient } from '../shared'
import ServersPage from './pages/ServersPage.vue'
import { buildRegionSelectOptions, getRegionDisplayName, getRegionFlagClass } from './regions'
import {
  createServersController,
  formatNodeErrorReason,
  formatServerIp,
  parseDdnsDomainOverride,
  parseDdnsProfileIds,
  parsePublicNoteForEditor,
  serializePublicNoteFromCustom,
  type AdminServer,
} from './servers'
import { useServerDelete } from './useServerDelete'
import { useServerEdit } from './useServerEdit'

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

afterEach(() => {
  vi.useRealTimers()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('地区数据与格式化工具', () => {
  test('按 architecture.md §4 返回 CLDR 中英文地区常用短名、US/GB 特例与 flag-icons 类名，且下拉默认留空不含空值项', () => {
    expect(getRegionDisplayName('US', 'en')).toBe('United States')
    expect(getRegionDisplayName('GB', 'en')).toBe('United Kingdom')
    expect(getRegionDisplayName('HK', 'en')).toBe('Hong Kong')
    expect(getRegionDisplayName('HK', 'zh-CN')).toBe('香港')
    expect(getRegionDisplayName('MO', 'zh-CN')).toBe('澳门')
    expect(getRegionDisplayName('MO', 'en')).toBe('Macao')
    expect(getRegionFlagClass('HK')).toEqual(['fi', 'fi-hk'])

    const options = buildRegionSelectOptions('zh-CN')
    expect(options.some((opt) => opt.value === '')).toBe(false)
    expect(options.some((opt) => opt.value === 'JP' && opt.label === '日本')).toBe(true)
    expect(options.length).toBeGreaterThan(200)
  })

  test('formatServerIp 与 formatNodeErrorReason 按文档规则输出', () => {
    expect(formatServerIp('192.0.2.1', '2001:db8::1')).toBe('192.0.2.1 / 2001:db8::1')
    expect(formatServerIp('192.0.2.1', null)).toBe('192.0.2.1')
    expect(formatServerIp(null, '2001:db8::1')).toBe('2001:db8::1')
    expect(formatServerIp(null, null)).toBe('—')

    expect(formatNodeErrorReason({ code: 'NODE_TIMEOUT' })).toBe('节点 10 秒内未返回')
    expect(formatNodeErrorReason({ code: 'NODE_DISABLED' })).toBe('节点本机禁用了该操作')
    expect(formatNodeErrorReason({ code: 'UPSTREAM_FAILED' })).toBe('节点返回失败')
    expect(
      formatNodeErrorReason({ code: 'UPSTREAM_FAILED', detail: 'checksum mismatch' }),
    ).toBe('checksum mismatch')
  })

  test('公开备注自定义字段解析与序列化', () => {
    const rawJson = JSON.stringify({
      billingDataMod: {
        startDate: '2026-01-01',
        endDate: '0000-00-00',
        autoRenewal: '1',
        cycle: '月',
        amount: '0',
      },
      planDataMod: {
        bandwidth: '1Gbps',
        trafficVol: '1TB/月',
        trafficType: 'both',
        IPv4: '1',
        IPv6: '0',
        networkRoute: 'CN2, CMI',
        extra: '原生IP, 解锁',
      },
    })

    const parsed = parsePublicNoteForEditor(rawJson)
    expect(parsed.mode).toBe('custom')
    expect(parsed.custom.noExpiry).toBe(true)
    expect(parsed.custom.autoRenewal).toBe(true)
    expect(parsed.custom.cycle).toBe('月')
    expect(parsed.custom.amount).toBe('0')
    expect(parsed.custom.ipv4).toBe(true)
    expect(parsed.custom.ipv6).toBe(false)

    const serialized = serializePublicNoteFromCustom(parsed.custom, parsed.raw)
    expect(JSON.parse(serialized)).toEqual(JSON.parse(rawJson))

    const plainText = parsePublicNoteForEditor('plain text note')
    expect(plainText.mode).toBe('raw')
    expect(plainText.raw).toBe('plain text note')

    const unrelatedJson = parsePublicNoteForEditor('{"foo":"bar"}')
    expect(unrelatedJson.mode).toBe('raw')
    expect(unrelatedJson.raw).toBe('{"foo":"bar"}')
  })

  test('DDNS 配置 ID 与覆盖域名解析校验', () => {
    expect(parseDdnsProfileIds('1, 2, 10')).toEqual({ ok: true, ids: [1, 2, 10] })
    expect(parseDdnsProfileIds('')).toEqual({ ok: true, ids: [] })
    expect(parseDdnsProfileIds('1, abc')).toEqual({ ok: false })
    expect(parseDdnsProfileIds('0')).toEqual({ ok: false })

    expect(parseDdnsDomainOverride('')).toEqual({ ok: true, value: null })
    expect(parseDdnsDomainOverride('{"1":["a.example.com"]}')).toEqual({
      ok: true,
      value: { '1': ['a.example.com'] },
    })
    expect(parseDdnsDomainOverride('{"1":"not-array"}')).toEqual({ ok: false })
    expect(parseDdnsDomainOverride('invalid-json')).toEqual({ ok: false })
  })
})

describe('服务器列表加载、错误与 3 秒在线轮询', () => {
  test('列表加载按权重降序、ID 升序排列，失败时记录错误', async () => {
    const get = vi.fn(async () => [
      makeServer({ id: 3, weight: 5, name: 'node-c' }),
      makeServer({ id: 2, weight: 20, name: 'node-b' }),
      makeServer({ id: 1, weight: 20, name: 'node-a' }),
    ])
    const controller = createServersController({
      http: {
        get: get as unknown as HttpClient['get'],
        post: vi.fn() as unknown as HttpClient['post'],
        patch: vi.fn() as unknown as HttpClient['patch'],
      },
    })

    const ok = await controller.load()
    expect(ok).toBe(true)
    expect(controller.loadError.value).toBe('')
    expect(controller.servers.value.map((s) => s.id)).toEqual([1, 2, 3])

    get.mockRejectedValueOnce(
      new ApiError({ status: 500, code: 'INTERNAL', message: 'db down', detail: 'sqlite busy' }),
    )
    const failed = await controller.load()
    expect(failed).toBe(false)
    expect(controller.loadError.value).toBe('服务内部错误: sqlite busy')
  })

  test('每 3 秒读取 API19 更新在线状态，乱序丢弃，离开页面时停止轮询', async () => {
    vi.useFakeTimers()

    let liveSeq = 100
    const get = vi.fn(async (path: string) => {
      if (path === '/api/v1/servers') {
        return [
          makeServer({ id: 1, online: true }),
          makeServer({ id: 2, online: false }),
        ]
      }
      if (path === '/api/v1/meta') {
        return { columns: ['id', 'online', 'last_active'] }
      }
      if (path === '/api/v1/live') {
        liveSeq += 1
        return {
          v: 1,
          seq: liveSeq,
          at: 1_700_000_000_000,
          meta: 'abcdef0123456789',
          online: 1,
          nodes: [
            [1, 0, 1_700_000_000_000],
            [2, 1, 1_700_000_000_000],
          ],
        }
      }
      throw new Error(`unexpected path: ${path}`)
    })

    const controller = createServersController({
      http: {
        get: get as unknown as HttpClient['get'],
        post: vi.fn() as unknown as HttpClient['post'],
        patch: vi.fn() as unknown as HttpClient['patch'],
      },
      pollIntervalMs: 3000,
    })

    await controller.load()
    controller.startPolling()

    await vi.advanceTimersByTimeAsync(3000)
    expect(controller.servers.value.find((s) => s.id === 1)?.online).toBe(false)
    expect(controller.servers.value.find((s) => s.id === 2)?.online).toBe(true)

    // 乱序快照（seq 更小）应被忽略
    const appliedStale = controller.applyLiveSnapshot({
      v: 1,
      seq: 50,
      at: 1_700_000_000_000,
      meta: 'abcdef0123456789',
      online: 1,
      nodes: [
        [1, 1, 0],
        [2, 0, 0],
      ],
    })
    expect(appliedStale).toBe(false)
    expect(controller.servers.value.find((s) => s.id === 1)?.online).toBe(false)

    // 离开页面停止轮询后，时间推进不再发起请求
    const callsBeforeStop = get.mock.calls.filter(([p]) => p === '/api/v1/live').length
    controller.dispose()
    await vi.advanceTimersByTimeAsync(9000)
    const callsAfterStop = get.mock.calls.filter(([p]) => p === '/api/v1/live').length
    expect(callsAfterStop).toBe(callsBeforeStop)
  })

  test('3 秒轮询失败时不改变列表，并将原始错误记录到控制台', async () => {
    const consoleErrorSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
    const liveErr = new ApiError({ status: 503, code: 'INTERNAL', message: 'live unavailable' })
    const metaErr = new Error('meta fetch failed')

    let liveAttempts = 0
    const get = vi.fn(async (path: string) => {
      if (path === '/api/v1/servers') {
        return [makeServer({ id: 1, online: true })]
      }
      if (path === '/api/v1/live') {
        liveAttempts += 1
        if (liveAttempts === 1) {
          throw liveErr
        }
        return {
          v: 1,
          seq: 1,
          at: 1_700_000_000_000,
          meta: 'hash-new',
          online: 1,
          nodes: [[1, 1, 1_700_000_000_000]],
        }
      }
      if (path === '/api/v1/meta') {
        throw metaErr
      }
      throw new Error(`unexpected path: ${path}`)
    })

    const controller = createServersController({
      http: {
        get: get as unknown as HttpClient['get'],
        post: vi.fn() as unknown as HttpClient['post'],
        patch: vi.fn() as unknown as HttpClient['patch'],
      },
    })

    await controller.load()
    const snapshotBefore = [...controller.servers.value]

    await controller.pollOnce()
    expect(controller.servers.value).toEqual(snapshotBefore)
    expect(consoleErrorSpy).toHaveBeenCalledWith(liveErr)

    await controller.pollOnce()
    expect(controller.servers.value).toEqual(snapshotBefore)
    expect(consoleErrorSpy).toHaveBeenCalledWith(metaErr)
  })
})

describe('编辑服务器、字段错误与刷新 IP 数据', () => {
  test.each(['  自由文本\n', '  {"foo":"bar"}\n'])(
    '切换模式和修改名称后原样提交公开备注 %j',
    async (raw) => {
      const server = makeServer({ public_note: raw })
      const patch = vi.fn().mockResolvedValue(server)
      const edit = useServerEdit({ http: { patch, post: vi.fn() }, t: (key) => key })
      edit.initFromServer(server)
      edit.name.value = 'demo-node-2'
      edit.switchPublicNoteMode('custom')
      await edit.submit()
      expect(patch).toHaveBeenLastCalledWith('/api/v1/servers/1', expect.objectContaining({
        name: 'demo-node-2',
        public_note: raw,
      }))
      edit.switchPublicNoteMode('raw')
      expect(edit.publicNoteRaw.value).toBe(raw)

      edit.publicNoteRaw.value = '{"billingDataMod":{"amount":"5"}}'
      edit.switchPublicNoteMode('custom')
      expect(edit.publicNoteCustom.value.amount).toBe('5')
      edit.switchPublicNoteMode('raw')
      edit.publicNoteRaw.value = raw
      edit.switchPublicNoteMode('custom')
      expect(edit.publicNoteCustom.value.amount).toBe('')
      await edit.submit()
      expect(patch).toHaveBeenLastCalledWith('/api/v1/servers/1', expect.objectContaining({
        public_note: raw,
      }))
    },
  )

  test.each([
    '日', '周', '月', 'month', 'm', 'mo', 'monthly', '季', 'q', 'qr', 'quarterly',
    '半年', 'h', 'half', 'semi-annually', '年', 'year', 'y', 'yr', 'annual', 'legacy-cycle',
  ])('编辑其他字段保留周期 %s 和下拉框未知的流量类型', async (cycle) => {
    const note = { billingDataMod: { cycle }, planDataMod: { trafficType: 'legacy-traffic' } }
    const server = makeServer({ public_note: JSON.stringify(note) })
    const patch = vi.fn().mockResolvedValue(server)
    const edit = useServerEdit({ http: { patch, post: vi.fn() }, t: (key) => key })
    edit.initFromServer(server)
    edit.name.value = 'demo-node-2'
    edit.publicNoteCustom.value.amount = ' 5 '
    await edit.submit()
    expect(patch).toHaveBeenLastCalledWith('/api/v1/servers/1', expect.objectContaining({
      name: 'demo-node-2',
      public_note: JSON.stringify({ ...note, billingDataMod: { cycle, amount: '5' } }),
    }))
  })

  test('保留只有默认值的对象，支持修改、清除已有选项且省略其他缺省字段', async () => {
    const server = makeServer({
      public_note: '{"billingDataMod":{"autoRenewal":"0"},"planDataMod":{"trafficType":"both"}}',
    })
    const patch = vi.fn().mockResolvedValue(server)
    const edit = useServerEdit({ http: { patch, post: vi.fn() }, t: (key) => key })
    edit.initFromServer(server)
    edit.publicNoteCustom.value.trafficType = 'in'
    edit.switchPublicNoteMode('raw')
    expect(edit.publicNoteRaw.value).toBe(
      '{"billingDataMod":{"autoRenewal":"0"},"planDataMod":{"trafficType":"in"}}',
    )
    edit.switchPublicNoteMode('custom')
    edit.publicNoteCustom.value.trafficType = ''
    edit.publicNoteCustom.value.bandwidth = '1Gbps'
    await edit.submit()
    expect(patch).toHaveBeenLastCalledWith('/api/v1/servers/1', expect.objectContaining({
      public_note: '{"billingDataMod":{"autoRenewal":"0"},"planDataMod":{"bandwidth":"1Gbps"}}',
    }))
  })

  test('主动清除最后一个自定义字段后，切回原始文本显示空备注', async () => {
    const server = makeServer({ public_note: '{"billingDataMod":{"cycle":"month"}}' })
    const patch = vi.fn().mockResolvedValue(server)
    const edit = useServerEdit({ http: { patch, post: vi.fn() }, t: (key) => key })
    edit.initFromServer(server)
    expect(edit.publicNoteCustom.value.cycle).toBe('月')
    edit.publicNoteCustom.value.cycle = ''
    edit.switchPublicNoteMode('raw')
    expect(edit.publicNoteRaw.value).toBe('')
    await edit.submit()
    expect(patch).toHaveBeenLastCalledWith('/api/v1/servers/1', expect.objectContaining({
      public_note: '',
    }))
  })

  test('编辑保存提交 API24 契约字段，并支持服务端字段错误回显', async () => {
    const server = makeServer({ id: 7, name: 'tokyo-01', weight: 5, region_manual: 'JP' })
    const savedCallback = vi.fn()

    const patch = vi.fn(async (_path: string, body: unknown) => ({
      ...server,
      ...(body as Partial<AdminServer>),
    }))

    const edit = useServerEdit({
      http: {
        patch: patch as unknown as HttpClient['patch'],
        post: vi.fn() as unknown as HttpClient['post'],
      },
      t: (key) => i18n.global.t(key),
      onSaved: savedCallback,
    })

    edit.initFromServer(server)
    edit.name.value = 'tokyo-02'
    edit.weight.value = '15'
    edit.regionManual.value = '' // 清空恢复按 IP 判定
    edit.enableDdns.value = true
    edit.ddnsProfileIdsText.value = '1, 3'
    edit.ddnsDomainOverrideText.value = '{"1":["node.example.com"]}'
    edit.hiddenForGuest.value = true
    edit.privateNote.value = 'internal note'

    const updated = await edit.submit()
    expect(updated).not.toBeNull()
    expect(patch).toHaveBeenCalledWith('/api/v1/servers/7', {
      name: 'tokyo-02',
      weight: 15,
      region_manual: null,
      enable_ddns: true,
      ddns_profile_ids: [1, 3],
      ddns_domain_override: { '1': ['node.example.com'] },
      hidden_for_guest: true,
      private_note: 'internal note',
      public_note: '',
    })
    expect(savedCallback).toHaveBeenCalledTimes(1)

    // 服务端 422 字段错误
    patch.mockRejectedValueOnce(
      new ApiError({
        status: 422,
        code: 'VALIDATION_FAILED',
        message: 'validation failed',
        fields: {
          name: 'VALIDATION_FAILED',
          region_manual: 'invalid region',
        },
      }),
    )

    const failed = await edit.submit()
    expect(failed).toBeNull()
    expect(edit.formError.value).toBe('请检查输入内容')
    expect(edit.fieldErrors.value).toEqual({
      name: '请检查输入内容',
      region_manual: 'invalid region',
    })
  })

  test('刷新 IP 数据立即调用 API26 并更新显示，失败时在按钮处报错', async () => {
    const server = makeServer({ id: 9, region_detected: 'US', region_ip: '198.51.100.1' })
    const onGeoRefreshed = vi.fn()
    const post = vi.fn(async () => ({
      region_detected: 'SG',
      region_ip: '203.0.113.8',
      region_checked_at: 1_700_000_123_000,
    }))

    const edit = useServerEdit({
      http: {
        patch: vi.fn() as unknown as HttpClient['patch'],
        post: post as unknown as HttpClient['post'],
      },
      t: (key) => i18n.global.t(key),
      onGeoRefreshed,
    })

    edit.initFromServer(server)
    expect(await edit.refreshGeo()).toBe(true)
    expect(post).toHaveBeenCalledWith('/api/v1/servers/9/geo/refresh')
    expect(edit.regionDetected.value).toBe('SG')
    expect(edit.regionIp.value).toBe('203.0.113.8')
    expect(edit.geoError.value).toBe('')
    expect(onGeoRefreshed).toHaveBeenCalledTimes(1)

    post.mockRejectedValueOnce(
      new ApiError({ status: 502, code: 'UPSTREAM_FAILED', message: 'timeout', detail: 'nexttrace timeout' }),
    )
    expect(await edit.refreshGeo()).toBe(false)
    expect(edit.geoError.value).toBe('节点返回失败: nexttrace timeout')
  })
})

describe('删除与批量删除（两种方式与各结果状态）', () => {
  test('仅删除节点数据（uninstall=false）：成功关闭，409 CONFLICT 时报错保留', async () => {
    const post = vi.fn(async () => undefined)
    const onCompleted = vi.fn()
    const del = useServerDelete({
      http: { post: post as unknown as HttpClient['post'] },
      t: (key) => i18n.global.t(key),
      te: (key) => i18n.global.te(key),
      onCompleted,
    })

    del.openFor([makeServer({ id: 1, name: 'node-1' })])
    expect(del.alsoUninstall.value).toBe(false)

    const resOk = await del.submitInitial()
    expect(resOk.closeDialog).toBe(true)
    expect(post).toHaveBeenCalledWith('/api/v1/servers/batch-delete', {
      ids: [1],
      uninstall: false,
    })
    expect(onCompleted).toHaveBeenCalledWith({
      allDeleted: true,
      hasPendingUninstall: false,
      hasFailures: false,
      deletedIds: [1],
    })

    post.mockRejectedValueOnce(
      new ApiError({ status: 409, code: 'CONFLICT', message: 'uninstall in progress' }),
    )
    del.openFor([makeServer({ id: 2, name: 'node-2' })])
    const resConflict = await del.submitInitial()
    expect(resConflict.closeDialog).toBe(false)
    expect(del.errorMessage.value).toBe('当前状态不允许此操作')
  })

  test('同时远程卸载（uninstall=true）：分类呈现各结果状态，离线节点二选一仅提交离线 ID', async () => {
    const post = vi.fn(async (_path: string, body: { offline_action?: string }) => {
      if (!body.offline_action) {
        return {
          results: [
            { id: 1, status: 'deleted' as const },
            { id: 2, status: 'failed' as const, code: 'CONFLICT' },
            { id: 3, status: 'failed' as const, code: 'NODE_TIMEOUT' },
            { id: 4, status: 'failed' as const, code: 'UPSTREAM_FAILED', detail: 'systemd error' },
            { id: 5, status: 'failed' as const, code: 'NODE_DISABLED', detail: 'disabled in agent.toml' },
            { id: 6, status: 'failed' as const, code: 'NODE_OFFLINE' },
            { id: 7, status: 'failed' as const, code: 'NODE_OFFLINE' },
          ],
        }
      }
      if (body.offline_action === 'wait') {
        return {
          results: [
            { id: 6, status: 'pending_uninstall' as const },
            { id: 7, status: 'pending_uninstall' as const },
          ],
        }
      }
      return {
        results: [
          { id: 6, status: 'deleted' as const },
          { id: 7, status: 'deleted' as const },
        ],
      }
    })

    const del = useServerDelete({
      http: { post: post as unknown as HttpClient['post'] },
      t: (key) => i18n.global.t(key),
      te: (key) => i18n.global.te(key),
    })

    del.openFor([
      makeServer({ id: 1, name: 'n1-ok' }),
      makeServer({ id: 2, name: 'n2-in-progress' }),
      makeServer({ id: 3, name: 'n3-timeout' }),
      makeServer({ id: 4, name: 'n4-failed' }),
      makeServer({ id: 5, name: 'n5-disabled' }),
      makeServer({ id: 6, name: 'n6-offline' }),
      makeServer({ id: 7, name: 'n7-offline' }),
    ])
    del.alsoUninstall.value = true

    const initial = await del.submitInitial()
    expect(initial.closeDialog).toBe(false)
    expect(del.phase.value).toBe('result')
    expect(del.results.value.deleted.map((i) => i.id)).toEqual([1])
    expect(del.results.value.disabled).toEqual([
      { id: 5, name: 'n5-disabled', code: 'NODE_DISABLED', reason: '此节点已禁用远程卸载' },
    ])
    expect(del.results.value.failed).toEqual([
      { id: 2, name: 'n2-in-progress', code: 'CONFLICT', reason: '当前状态不允许此操作' },
      { id: 3, name: 'n3-timeout', code: 'NODE_TIMEOUT', reason: '节点 10 秒内未返回' },
      { id: 4, name: 'n4-failed', code: 'UPSTREAM_FAILED', reason: 'systemd error' },
    ])
    expect(del.results.value.offline.map((i) => i.id)).toEqual([6, 7])

    // 离线节点选择“上线后卸载”只提交离线节点的 ID
    await del.submitOfflineAction('wait')
    expect(post).toHaveBeenLastCalledWith('/api/v1/servers/batch-delete', {
      ids: [6, 7],
      uninstall: true,
      offline_action: 'wait',
    })
    expect(del.results.value.pendingUninstall.map((i) => i.id)).toEqual([6, 7])
    expect(del.results.value.offline).toEqual([])

    // 另一场景：离线节点选择“立即删除节点数据”
    del.openFor([makeServer({ id: 6, name: 'n6-offline' }), makeServer({ id: 7, name: 'n7-offline' })])
    del.alsoUninstall.value = true
    post.mockResolvedValueOnce({
      results: [
        { id: 6, status: 'failed', code: 'NODE_OFFLINE' },
        { id: 7, status: 'failed', code: 'NODE_OFFLINE' },
      ],
    })
    await del.submitInitial()
    const afterDeleteNow = await del.submitOfflineAction('delete_now')
    expect(afterDeleteNow.closeDialog).toBe(true)
    expect(post).toHaveBeenLastCalledWith('/api/v1/servers/batch-delete', {
      ids: [6, 7],
      uninstall: true,
      offline_action: 'delete_now',
    })
  })
})

describe('安装命令生成与复制', () => {
  test('按 Linux 与 Windows 请求 API31 并复制，不持久化到浏览器存储也不写入控制台', async () => {
    const localSetItem = vi.fn()
    const sessionSetItem = vi.fn()
    vi.stubGlobal('localStorage', {
      getItem: vi.fn(() => null),
      setItem: localSetItem,
      removeItem: vi.fn(),
      clear: vi.fn(),
      key: vi.fn(() => null),
      length: 0,
    })
    vi.stubGlobal('sessionStorage', {
      getItem: vi.fn(() => null),
      setItem: sessionSetItem,
      removeItem: vi.fn(),
      clear: vi.fn(),
      key: vi.fn(() => null),
      length: 0,
    })

    const consoleLogSpy = vi.spyOn(console, 'log').mockImplementation(() => {})
    const consoleInfoSpy = vi.spyOn(console, 'info').mockImplementation(() => {})
    const consoleWarnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {})
    const consoleErrorSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
    const consoleDebugSpy = vi.spyOn(console, 'debug').mockImplementation(() => {})

    const copiedValues: string[] = []
    const get = vi.fn(async (path: string) => {
      if (path === '/api/v1/install-command?os=linux') {
        return { command: 'PIKALOT_AGENT_SECRET=fake_secret_linux sh install.sh --server agent.example.com:8008' }
      }
      if (path === '/api/v1/install-command?os=windows') {
        return { command: '$env:PIKALOT_AGENT_SECRET="fake_secret_win"; irm https://example.com/install.ps1 | iex' }
      }
      throw new Error(`unexpected path: ${path}`)
    })

    const controller = createServersController({
      http: {
        get: get as unknown as HttpClient['get'],
        post: vi.fn() as unknown as HttpClient['post'],
        patch: vi.fn() as unknown as HttpClient['patch'],
      },
      clipboardWrite: async (value) => {
        copiedValues.push(value)
      },
    })

    const linuxRes = await controller.copyInstallCommand('linux')
    expect(linuxRes).toEqual({ ok: true })
    expect(get).toHaveBeenCalledWith('/api/v1/install-command?os=linux')

    const winRes = await controller.copyInstallCommand('windows')
    expect(winRes).toEqual({ ok: true })
    expect(get).toHaveBeenCalledWith('/api/v1/install-command?os=windows')
    expect(copiedValues).toHaveLength(2)
    expect(copiedValues[0]).toContain('PIKALOT_AGENT_SECRET=fake_secret_linux')
    expect(copiedValues[1]).toContain('fake_secret_win')

    // 复制失败返回 copy_failed
    const failingController = createServersController({
      http: {
        get: get as unknown as HttpClient['get'],
        post: vi.fn() as unknown as HttpClient['post'],
        patch: vi.fn() as unknown as HttpClient['patch'],
      },
      clipboardWrite: async () => {
        throw new Error('clipboard denied')
      },
    })
    expect(await failingController.copyInstallCommand('linux')).toEqual({
      ok: false,
      reason: 'copy_failed',
    })

    expect(localSetItem).not.toHaveBeenCalled()
    expect(sessionSetItem).not.toHaveBeenCalled()
    expect(consoleLogSpy).not.toHaveBeenCalled()
    expect(consoleInfoSpy).not.toHaveBeenCalled()
    expect(consoleWarnSpy).not.toHaveBeenCalled()
    expect(consoleErrorSpy).not.toHaveBeenCalled()
    expect(consoleDebugSpy).not.toHaveBeenCalled()
  })
})

describe('ServersPage 渲染检查', () => {
  test('渲染页头、表格列头、空态且不包含 P4 运维操作入口', async () => {
    const pinia = createPinia()
    const session = useSessionStore(pinia)
    session.user = { id: 1, username: 'admin-demo', role: 'admin' }

    const app = createSSRApp({
      render: () => h(ServersPage),
    })
    app.use(pinia)
    app.use(i18n)

    const html = await renderToString(app)
    expect(html).toContain('服务器')
    expect(html).toContain('安装命令')
    expect(html).toContain('批量删除')
    expect(html).toContain('当前对接')
    expect(html).toContain('启用 DDNS')
    expect(html).toContain('对游客隐藏')
    expect(html).toContain('UUID')
    expect(html).toContain('没有内容')

    // 确认不包含 P4 运维操作入口
    expect(html).not.toContain('强制升级')
    expect(html).not.toContain('批量配置')
    expect(html).not.toContain('终端')
  })
})
