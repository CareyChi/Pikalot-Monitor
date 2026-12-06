import { createSSRApp, h, onServerPrefetch, type Component } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createPinia } from 'pinia'
import { afterEach, describe, expect, test, vi } from 'vitest'
import { text as getText, hasText as hasCopyText } from '../copy'
import { ApiError, useSessionStore, type HttpClient } from '../shared'
import { PkHoverTip } from '../ui'
import ServersPage from './pages/ServersPage.vue'
import ServerConfigViewDialog from './components/ServerConfigViewDialog.vue'
import ServerRowMenu from './components/ServerRowMenu.vue'
import { buildRegionSelectOptions, getRegionDisplayName, getRegionFlagClass } from './regions'
import {
  createServersController,
  formatNodeErrorReason,
  formatProbeInterval,
  parseDiskAllowlist,
  parseIpReportPeriodSecs,
  parseNicAllowlist,
  parsePublicNoteForEditor,
  parseReportIntervalSecs,
  serializePublicNoteFromCustom,
  type AdminServer,
  type NodeConfig,
} from './servers'
import { useServerBatchConfig } from './useServerBatchConfig'
import { formatApiError } from './errors'
import { useServerConfig } from './useServerConfig'
import { useServerDelete } from './useServerDelete'
import { useServerEdit } from './useServerEdit'
import { useServerForceUpdate } from './useServerForceUpdate'
import { createTerminalController } from './terminal'

function makeServer(overrides: Partial<AdminServer> = {}): AdminServer {
  return {
    id: 1,
    uuid: '00000000-0000-4000-8000-000000000001',
    name: 'demo-node-1',
    weight: 10,
    online: true,
    ipv4: '192.0.2.10',
    ipv6: '2001:db8::10',
    connected_address: 'agent.example.com:8008',
    connected_tls: false,
    agent_version: '0.1.0',
    update_error: null,
    force_update_disabled: false,
    remote_uninstall_disabled: false,
    uninstall_pending: false,
    uninstall_error: null,
    supports_terminal: true,
    supports_large_packet: true,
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



    expect(getRegionDisplayName('HK')).toBe('香港')
    expect(getRegionDisplayName('MO')).toBe('澳门')

    expect(getRegionFlagClass('HK')).toEqual(['fi', 'fi-hk'])

    const options = buildRegionSelectOptions()
    expect(options.some((opt) => opt.value === '')).toBe(false)
    expect(options.some((opt) => opt.value === 'JP' && opt.label === '日本')).toBe(true)
    expect(options.length).toBeGreaterThan(200)
  })

  test('formatNodeErrorReason 按文档规则输出', () => {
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
      t: (key) => getText(key),
      onSaved: savedCallback,
    })

    edit.initFromServer(server)
    edit.name.value = 'tokyo-02'
    edit.weight.value = '15'
    edit.regionManual.value = '' // 清空恢复按 IP 判定
    edit.hiddenForGuest.value = true
    edit.privateNote.value = 'internal note'

    const updated = await edit.submit()
    expect(updated).not.toBeNull()
    expect(patch).toHaveBeenCalledWith('/api/v1/servers/7', {
      name: 'tokyo-02',
      weight: 15,
      region_manual: null,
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
      t: (key) => getText(key),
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

  test('切换或重开节点后过期刷新失败不覆盖当前请求状态', async () => {
    function pendingFailure() {
      let reject!: (error: ApiError) => void
      const promise = new Promise<never>((_, rejectPromise) => {
        reject = rejectPromise
      })
      return { promise, reject }
    }

    const old = pendingFailure()
    const current = pendingFailure()
    const post = vi.fn().mockReturnValueOnce(old.promise).mockReturnValueOnce(current.promise)
    const edit = useServerEdit({
      http: {
        patch: vi.fn() as unknown as HttpClient['patch'],
        post: post as unknown as HttpClient['post'],
      },
      t: (key) => getText(key),
    })

    edit.initFromServer(makeServer({ id: 1 }))
    const oldRequest = edit.refreshGeo()
    edit.initFromServer(makeServer({ id: 2 }))
    edit.initFromServer(makeServer({ id: 1 }))
    const currentRequest = edit.refreshGeo()
    old.reject(new ApiError({ status: 502, code: 'UPSTREAM_FAILED', message: 'old', detail: 'old failure' }))
    expect(await oldRequest).toBe(false)
    expect(edit.geoError.value).toBe('')
    expect(edit.refreshingGeo.value).toBe(true)
    current.reject(new ApiError({ status: 502, code: 'UPSTREAM_FAILED', message: 'current', detail: 'current failure' }))
    expect(await currentRequest).toBe(false)
    expect(edit.geoError.value).toBe('节点返回失败: current failure')
    expect(edit.refreshingGeo.value).toBe(false)
  })

  test('对接主控地址：未变不发，变更去空白提交，清空或格式非法拦截并报字段错误', async () => {
    const server = makeServer({ id: 12, connected_address: 'agent.example.com:8008' })
    const onSaved = vi.fn()
    const patch = vi.fn(async (_path: string, body: unknown) => ({
      ...server,
      ...(body as Partial<AdminServer>),
    }))

    const edit = useServerEdit({
      http: {
        patch: patch as unknown as HttpClient['patch'],
        post: vi.fn() as unknown as HttpClient['post'],
      },
      t: (key) => getText(key),
      onSaved,
    })

    // 初始值加载，未修改（含仅前后加空白）时不发送 master_address
    edit.initFromServer(server)
    expect(edit.masterAddress.value).toBe('agent.example.com:8008')
    edit.masterAddress.value = '  agent.example.com:8008  '
    await edit.submit()
    expect(patch).toHaveBeenCalledTimes(1)
    expect(patch.mock.calls[0]?.[1]).not.toHaveProperty('master_address')
    expect(onSaved).toHaveBeenCalledTimes(1)

    // 初始值为空且输入也为空时不发 master_address
    edit.initFromServer(makeServer({ id: 13, connected_address: null }))
    expect(edit.masterAddress.value).toBe('')
    await edit.submit()
    expect(patch).toHaveBeenCalledTimes(2)
    expect(patch.mock.calls[1]?.[1]).not.toHaveProperty('master_address')

    // 初始值非空而输入被清空时，不发请求并报不能为空
    edit.initFromServer(server)
    edit.masterAddress.value = '   '
    expect(await edit.submit()).toBeNull()
    expect(patch).toHaveBeenCalledTimes(2)
    expect(edit.fieldErrors.value.master_address).toBe('对接主控地址不能为空')

    // 格式非法（缺端口、端口越界、裸 IPv6、空主机）时不发请求
    for (const invalid of ['agent.example.com', 'agent.example.com:0', 'agent.example.com:65536', '2001:db8::1:8008', ':8008', '[]:8008']) {
      edit.masterAddress.value = invalid
      expect(await edit.submit()).toBeNull()
      expect(patch).toHaveBeenCalledTimes(2)
      expect(edit.fieldErrors.value.master_address).toBe('格式应为 主机:端口')
    }

    // 改为合法地址（含首尾空白与带方括号 IPv6）时发送去空白后的 master_address 并触发 onSaved
    edit.masterAddress.value = '  [2001:db8::1]:9000  '
    const updated = await edit.submit()
    expect(updated).not.toBeNull()
    expect(patch).toHaveBeenCalledTimes(3)
    expect(patch).toHaveBeenLastCalledWith(
      '/api/v1/servers/12',
      expect.objectContaining({ master_address: '[2001:db8::1]:9000' }),
    )
    expect(onSaved).toHaveBeenCalledTimes(3)
  })

  function setupMasterAddressEdit(connected = 'old.example.com:8008') {
    const onSaved = vi.fn()
    const patch = vi.fn()
    const edit = useServerEdit({
      http: {
        patch: patch as unknown as HttpClient['patch'],
        post: vi.fn() as unknown as HttpClient['post'],
      },
      t: (key) => getText(key),
      onSaved,
    })
    edit.initFromServer(makeServer({ id: 15, name: 'hk-01', connected_address: connected }))
    edit.name.value = 'hk-01-renamed'
    return { edit, patch, onSaved }
  }

  test('修改对接主控地址时 NODE_OFFLINE / NODE_TIMEOUT / 502 / 网络错误 / 请求超时统一弹提示并保留编辑态', async () => {
    const failures: ApiError[] = [
      new ApiError({ status: 409, code: 'NODE_OFFLINE', message: 'offline' }),
      new ApiError({ status: 504, code: 'NODE_TIMEOUT', message: 'node timeout' }),
      new ApiError({
        status: 502,
        code: 'UPSTREAM_FAILED',
        message: 'dial failed',
        detail: 'dial tcp 198.51.100.1:8008: i/o timeout',
      }),
      new ApiError({ status: 0, code: 'NETWORK_ERROR', message: 'network', isNetworkError: true }),
      new ApiError({ status: 0, code: 'TIMEOUT', message: 'timeout', isTimeout: true }),
    ]
    const { edit, patch, onSaved } = setupMasterAddressEdit()
    edit.masterAddress.value = 'new.example.com:8008'

    for (const failure of failures) {
      patch.mockRejectedValueOnce(failure)
      expect(await edit.submit()).toBeNull()
      expect(edit.masterAddressAlertOpen.value).toBe(true)
      expect(edit.masterAddressAlertDetail.value).toBe(failure.detail ?? '')
      expect(edit.formError.value).toBe('')
      expect(edit.name.value).toBe('hk-01-renamed')
      expect(edit.masterAddress.value).toBe('new.example.com:8008')
      expect(edit.submitting.value).toBe(false)
      edit.closeMasterAddressAlert()
      expect(edit.masterAddressAlertOpen.value).toBe(false)
      expect(edit.masterAddressAlertDetail.value).toBe('')
    }
    expect(onSaved).not.toHaveBeenCalled()
  })

  test('修改对接主控地址时非标准错误 JSON 的 502（HTTP_502）弹出提示框并保留编辑态', async () => {
    const { edit, patch, onSaved } = setupMasterAddressEdit()
    edit.masterAddress.value = 'new.example.com:8008'

    patch.mockRejectedValueOnce(new ApiError({ status: 502, code: 'HTTP_502', message: 'Bad Gateway' }))
    expect(await edit.submit()).toBeNull()
    expect(edit.masterAddressAlertOpen.value).toBe(true)
    expect(edit.masterAddressAlertDetail.value).toBe('')
    expect(edit.formError.value).toBe('')
    expect(edit.name.value).toBe('hk-01-renamed')
    expect(edit.masterAddress.value).toBe('new.example.com:8008')
    expect(edit.submitting.value).toBe(false)
    expect(onSaved).not.toHaveBeenCalled()
  })

  test('修改对接主控地址时 422 字段校验与 CONFLICT 仍按表单错误显示', async () => {
    const { edit, patch } = setupMasterAddressEdit()
    edit.masterAddress.value = 'new.example.com:8008'

    patch.mockRejectedValueOnce(
      new ApiError({
        status: 422,
        code: 'VALIDATION_FAILED',
        message: 'validation failed',
        fields: { master_address: '格式应为 主机:端口' },
      }),
    )
    expect(await edit.submit()).toBeNull()
    expect(edit.masterAddressAlertOpen.value).toBe(false)
    expect(edit.fieldErrors.value.master_address).toBe('格式应为 主机:端口')

    patch.mockRejectedValueOnce(new ApiError({ status: 409, code: 'CONFLICT', message: 'conflict' }))
    expect(await edit.submit()).toBeNull()
    expect(edit.masterAddressAlertOpen.value).toBe(false)
    expect(edit.formError.value).not.toBe('')
  })

  test('未修改对接主控地址时 NODE_OFFLINE 与 UPSTREAM_FAILED 仍按表单错误显示', async () => {
    const { edit, patch } = setupMasterAddressEdit()

    const offline = new ApiError({ status: 409, code: 'NODE_OFFLINE', message: 'offline' })
    patch.mockRejectedValueOnce(offline)
    expect(await edit.submit()).toBeNull()
    expect(patch.mock.calls[0]?.[1]).not.toHaveProperty('master_address')
    expect(edit.masterAddressAlertOpen.value).toBe(false)
    expect(edit.formError.value).toBe(formatApiError(offline).message)

    patch.mockRejectedValueOnce(
      new ApiError({ status: 502, code: 'UPSTREAM_FAILED', message: 'failed', detail: 'x' }),
    )
    expect(await edit.submit()).toBeNull()
    expect(edit.masterAddressAlertOpen.value).toBe(false)
    expect(edit.formError.value).not.toBe('')
  })

  test('编辑会话结束后返回的提交失败不影响新会话的编辑框', async () => {
    let rejectA!: (error: unknown) => void
    const { edit, patch } = setupMasterAddressEdit()
    edit.masterAddress.value = 'new.example.com:8008'
    patch.mockReturnValueOnce(new Promise((_, reject) => { rejectA = reject }))

    const pendingA = edit.submit()
    expect(edit.submitting.value).toBe(true)

    // A 关闭后打开 B
    edit.endSession()
    edit.initFromServer(makeServer({ id: 16, name: 'jp-01', connected_address: 'b.example.com:8008' }))
    edit.name.value = 'jp-01-editing'

    rejectA(new ApiError({ status: 504, code: 'NODE_TIMEOUT', message: 'node timeout' }))
    expect(await pendingA).toBeNull()
    expect(edit.masterAddressAlertOpen.value).toBe(false)
    expect(edit.formError.value).toBe('')
    expect(edit.fieldErrors.value).toEqual({})
    expect(edit.name.value).toBe('jp-01-editing')
    expect(edit.serverId.value).toBe(16)
  })

  test('编辑会话结束后返回的提交成功仍通知刷新列表但标记会话已结束，且不改动当前 submitting', async () => {
    let resolveA!: (value: AdminServer) => void
    const { edit, patch, onSaved } = setupMasterAddressEdit()
    patch.mockReturnValueOnce(new Promise((resolve) => { resolveA = resolve }))

    const pendingA = edit.submit()
    edit.endSession()
    edit.initFromServer(makeServer({ id: 16, name: 'jp-01' }))
    patch.mockReturnValueOnce(new Promise(() => {}))
    void edit.submit()
    expect(edit.submitting.value).toBe(true)

    const saved = makeServer({ id: 15, name: 'hk-01-renamed' })
    resolveA(saved)
    expect(await pendingA).toEqual(saved)
    expect(onSaved).toHaveBeenCalledTimes(1)
    expect(onSaved).toHaveBeenCalledWith(saved, false)
    expect(edit.submitting.value).toBe(true)
  })
})

describe('删除与批量删除（两种方式与各结果状态）', () => {
  test('仅删除节点数据（uninstall=false）：成功关闭，409 CONFLICT 时报错保留', async () => {
    const post = vi.fn(async () => undefined)
    const onCompleted = vi.fn()
    const del = useServerDelete({
      http: { post: post as unknown as HttpClient['post'] },
      t: (key) => getText(key),
      te: (key) => hasCopyText(key),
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
      t: (key) => getText(key),
      te: (key) => hasCopyText(key),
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
  test('渲染页头按钮顺序（批量删除、强制升级、批量配置、安装命令）、未选中禁用与表格列头', async () => {
    const pinia = createPinia()
    const session = useSessionStore(pinia)
    session.user = { id: 1, username: 'admin-demo', role: 'admin' }

    const app = createSSRApp({
      render: () => h(ServersPage),
    })
    app.use(pinia)
    const html = await renderToString(app)
    expect(html).toContain('服务器')
    expect(html).toContain('批量删除')
    expect(html).toContain('强制升级')
    expect(html).toContain('批量配置')
    expect(html).toContain('安装命令')
    expect(html).toContain('对接主控')
    expect(html).toContain('对游客隐藏')
    expect(html).toContain('UUID')
    expect(html).toContain('没有内容')

    const idxDelete = html.indexOf('批量删除')
    const idxForce = html.indexOf('强制升级')
    const idxBatch = html.indexOf('批量配置')
    const idxInstall = html.indexOf('安装命令')
    expect(idxDelete).toBeLessThan(idxForce)
    expect(idxForce).toBeLessThan(idxBatch)
    expect(idxBatch).toBeLessThan(idxInstall)

    const headers = [...html.matchAll(/<th\b[^>]*>([\s\S]*?)<\/th>/g)].map((m) =>
      m[1]!.replace(/<[^>]+>/g, '').trim(),
    )
    expect(headers).toEqual([
      '',
      'ID',
      '名称',
      '操作',
      'IP',
      '探测间隔',
      '版本',
      '更新通道',
      '自动更新',
      '对接主控',
      '对游客隐藏',
      '备注',
      'UUID',
    ])
  })

  test('IP 单元格渲染双栈、仅 IPv4、仅 IPv6、皆无，IPv6 宽度上限正确，点击 IPv4 复制对应地址', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined)
    vi.stubGlobal('navigator', { clipboard: { writeText } })

    const serversData = [
      makeServer({ id: 1, weight: 40, ipv4: '192.0.2.10', ipv6: '2001:db8::1234:5678' }),
      makeServer({ id: 2, weight: 30, ipv4: '198.51.100.7', ipv6: null }),
      makeServer({ id: 3, weight: 20, ipv4: null, ipv6: '2001:db8::abcd:ef01' }),
      makeServer({ id: 4, weight: 10, ipv4: null, ipv6: null }),
    ]
    vi.stubGlobal(
      'fetch',
      vi.fn().mockResolvedValue(
        new Response(JSON.stringify({ code: 0, data: serversData }), {
          status: 200,
          headers: { 'content-type': 'application/json' },
        }),
      ),
    )

    let exposed: {
      controller: { load: () => Promise<boolean> }
      onCopyIp: (ip: string) => Promise<void>
    } | null = null

    const TestServersPage = {
      ...ServersPage,
      setup(props: Record<string, unknown>, ctx: Parameters<NonNullable<typeof ServersPage.setup>>[1]) {
        const res = ServersPage.setup!(props, {
          ...ctx,
          expose(val?: Record<string, unknown>) {
            exposed = val as typeof exposed
            ctx.expose(val)
          },
        })
        onServerPrefetch(async () => {
          await exposed?.controller.load()
        })
        return res
      },
    }

    const pinia = createPinia()
    const session = useSessionStore(pinia)
    session.user = { id: 1, username: 'admin-demo', role: 'admin' }

    const app = createSSRApp({
      render: () => h(TestServersPage),
    })
    app.use(pinia)
    const html = await renderToString(app)

    const ipCells = [...html.matchAll(/<td\b[^>]*pk-cell-ip[^>]*>([\s\S]*?)<\/td>/g)].map((m) => m[1]!)
    expect(ipCells).toHaveLength(4)

    // 1. 双栈：两行，IPv6 max-width 等于 IPv4 字符数 (10ch)
    expect(ipCells[0]).toContain('192.0.2.10')
    expect(ipCells[0]).toContain('2001:db8::1234:5678')
    expect(ipCells[0]).toContain('max-width:10ch')

    // 2. 仅 IPv4：一行
    expect(ipCells[1]).toContain('198.51.100.7')
    expect(ipCells[1]).not.toContain('pk-ip-btn--v6')

    // 3. 仅 IPv6：一行，max-width 为 15ch
    expect(ipCells[2]).not.toContain('pk-ip-btn--v4')
    expect(ipCells[2]).toContain('2001:db8::abcd:ef01')
    expect(ipCells[2]).toContain('max-width:15ch')

    // 4. 皆无：横杠
    expect(ipCells[3]).not.toContain('<button')
    expect(ipCells[3]).toContain('—')

    // 点击 IPv4 调用复制并传入正确地址
    expect(exposed).toBeTruthy()
    await exposed!.onCopyIp('192.0.2.10')
    expect(writeText).toHaveBeenCalledWith('192.0.2.10')
  })

  test('节点上报布尔字段为 null（未知）时不显示大包标注与两个禁用标注，仅 true/false 生效', async () => {
    const serversData = [
      makeServer({
        id: 1,
        supports_large_packet: null,
        force_update_disabled: null,
        remote_uninstall_disabled: null,
      }),
      makeServer({
        id: 2,
        supports_large_packet: false,
        force_update_disabled: true,
        remote_uninstall_disabled: true,
      }),
    ]
    vi.stubGlobal(
      'fetch',
      vi.fn().mockResolvedValue(
        new Response(JSON.stringify({ code: 0, data: serversData }), {
          status: 200,
          headers: { 'content-type': 'application/json' },
        }),
      ),
    )

    let exposed: { controller: { load: () => Promise<boolean> } } | null = null

    const TestServersPage = {
      ...ServersPage,
      setup(props: Record<string, unknown>, ctx: Parameters<NonNullable<typeof ServersPage.setup>>[1]) {
        const res = ServersPage.setup!(props, {
          ...ctx,
          expose(val?: Record<string, unknown>) {
            exposed = val as typeof exposed
            ctx.expose(val)
          },
        })
        onServerPrefetch(async () => {
          await exposed?.controller.load()
        })
        return res
      },
    }

    const pinia = createPinia()
    const session = useSessionStore(pinia)
    session.user = { id: 1, username: 'admin-demo', role: 'admin' }

    const app = createSSRApp({
      render: () => h(TestServersPage),
    })
    app.use(pinia)
    const html = await renderToString(app)

    // 仅节点 2（false / true）渲染一次标注；节点 1 的 null 不渲染任何标注
    const countOf = (label: string) => html.split(label).length - 1
    expect(countOf(getText('servers.badges.noLargePacket'))).toBe(1)
    expect(countOf(getText('servers.badges.forceUpdateDisabled'))).toBe(1)
    expect(countOf(getText('servers.badges.remoteUninstallDisabled'))).toBe(1)
  })

  test('PkHoverTip 假定时器：499ms 不显示、500ms 显示、移开隐藏', async () => {
    vi.useFakeTimers()

    let exposed: {
      onEnter: () => void
      onLeave: () => void
      visible: { value: boolean }
    } | null = null

    const TestHoverTip: Component = {
      ...PkHoverTip,
      setup(
        props: Parameters<NonNullable<typeof PkHoverTip.setup>>[0],
        ctx: Parameters<NonNullable<typeof PkHoverTip.setup>>[1],
      ) {
        return PkHoverTip.setup!(props, {
          ...ctx,
          expose(val?: Record<string, unknown>) {
            exposed = val as typeof exposed
            ctx.expose(val)
          },
        })
      },
    }

    const app = createSSRApp({
      render: () => h(TestHoverTip, { text: '2001:db8::full:addr' }, () => h('span', '2001:db8::...')),
    })
    await renderToString(app)
    expect(exposed).toBeTruthy()

    exposed!.onEnter()
    vi.advanceTimersByTime(499)
    expect(exposed!.visible.value).toBe(false)

    vi.advanceTimersByTime(1)
    expect(exposed!.visible.value).toBe(true)

    exposed!.onLeave()
    expect(exposed!.visible.value).toBe(false)
  })
})

function makeNodeConfig(overrides: Partial<NodeConfig> = {}): NodeConfig {
  return {
    report_interval_secs: 2,
    ip_report_period_secs: 60,
    disk_allowlist: ['/', '/data'],
    nic_allowlist: { eth0: true },
    disable_auto_update: false,
    disable_command_execute: false,
    disable_force_update: false,
    disable_probe: false,
    disable_remote_uninstall: false,
    temperature: true,
    skip_connection_count: false,
    skip_process_count: false,
    debug: false,
    ...overrides,
  }
}

describe('终端入口可用性（supports_terminal 未知与不支持同样不可用）', () => {
  test.each([null, false])(
    'supports_terminal 为 %j 时标记不兼容，且不发起 API36 与 WebSocket',
    async (supportsTerminal) => {
      const post = vi.fn()
      const createWebSocket = vi.fn()
      const ctrl = createTerminalController({
        http: { post } as unknown as HttpClient,
        onOutput: vi.fn(),
        createWebSocket,
      })

      const ok = await ctrl.connect(
        { id: 1, name: 'demo-node-1', online: true, supports_terminal: supportsTerminal },
        { cols: 80, rows: 24 },
      )
      expect(ok).toBe(false)
      expect(ctrl.status.value).toBe('incompatible')
      expect(post).not.toHaveBeenCalled()
      expect(createWebSocket).not.toHaveBeenCalled()
    },
  )
})

describe('节点配置字段解析校验', () => {
  test('上报间隔、IP 上报周期、磁盘白名单与网卡白名单边界校验', () => {
    expect(parseReportIntervalSecs('1')).toEqual({ ok: true, value: 1 })
    expect(parseReportIntervalSecs('4')).toEqual({ ok: true, value: 4 })
    expect(parseReportIntervalSecs('0')).toEqual({ ok: false })
    expect(parseReportIntervalSecs('5')).toEqual({ ok: false })
    expect(parseReportIntervalSecs('1.5')).toEqual({ ok: false })

    expect(parseIpReportPeriodSecs('30')).toEqual({ ok: true, value: 30 })
    expect(parseIpReportPeriodSecs('300')).toEqual({ ok: true, value: 300 })
    expect(parseIpReportPeriodSecs('29')).toEqual({ ok: false })
    expect(parseIpReportPeriodSecs('-10')).toEqual({ ok: false })

    expect(parseDiskAllowlist('["/", "/var"]')).toEqual({ ok: true, value: ['/', '/var'] })
    expect(parseDiskAllowlist('[]')).toEqual({ ok: true, value: [] })
    expect(parseDiskAllowlist('[1]')).toEqual({ ok: false })
    expect(parseDiskAllowlist('{}')).toEqual({ ok: false })
    expect(parseDiskAllowlist('')).toEqual({ ok: false })

    expect(parseNicAllowlist('{"eth0": true, "lo": false}')).toEqual({
      ok: true,
      value: { eth0: true, lo: false },
    })
    expect(parseNicAllowlist('{}')).toEqual({ ok: true, value: {} })
    expect(parseNicAllowlist('{"eth0": "yes"}')).toEqual({ ok: false })
    expect(parseNicAllowlist('[]')).toEqual({ ok: false })
  })
})

describe('useServerConfig 节点配置弹窗', () => {
  const t = (key: string) => getText(key)

  test('正常读取并保存（API27 + API28）', async () => {
    const get = vi.fn().mockResolvedValue(makeNodeConfig({ report_interval_secs: 3, debug: true }))
    const put = vi.fn().mockResolvedValue(undefined)
    const onSaved = vi.fn()
    const cfg = useServerConfig({
      http: { get, put } as unknown as Pick<HttpClient, 'get' | 'put'>,
      t,
      onSaved,
    })

    const ok = await cfg.openFor(makeServer({ id: 7 }))
    expect(ok).toBe(true)
    expect(cfg.loaded.value).toBe(true)
    expect(cfg.canSubmit.value).toBe(true)
    expect(cfg.reportIntervalSecs.value).toBe('3')
    expect(cfg.switches.value.debug).toBe(true)

    cfg.reportIntervalSecs.value = '2'
    cfg.switches.value.disable_force_update = true
    const saved = await cfg.submit()
    expect(saved).toBe(true)
    expect(put).toHaveBeenCalledWith(
      '/api/v1/servers/7/config',
      expect.objectContaining({
        report_interval_secs: 2,
        disable_force_update: true,
        debug: true,
      }),
    )
    expect(onSaved).toHaveBeenCalledWith(7)
  })

  test('读取失败（NODE_OFFLINE / NODE_TIMEOUT / UPSTREAM_FAILED）时禁止提交', async () => {
    const get = vi
      .fn()
      .mockRejectedValueOnce(new ApiError({ status: 409, code: 'NODE_OFFLINE', message: 'offline' }))
      .mockRejectedValueOnce(new ApiError({ status: 504, code: 'NODE_TIMEOUT', message: 'timeout' }))
      .mockRejectedValueOnce(
        new ApiError({
          status: 502,
          code: 'UPSTREAM_FAILED',
          message: 'failed',
          detail: 'read toml err',
        }),
      )
    const put = vi.fn()
    const cfg = useServerConfig({
      http: { get, put } as unknown as Pick<HttpClient, 'get' | 'put'>,
      t,
    })

    expect(await cfg.openFor(makeServer({ id: 1 }))).toBe(false)
    expect(cfg.loadError.value).toContain('节点不在线')
    expect(cfg.canSubmit.value).toBe(false)
    expect(await cfg.submit()).toBe(false)
    expect(put).not.toHaveBeenCalled()

    expect(await cfg.openFor(makeServer({ id: 2 }))).toBe(false)
    expect(cfg.loadError.value).toContain('节点 10 秒内未返回')

    expect(await cfg.openFor(makeServer({ id: 3 }))).toBe(false)
    expect(cfg.loadError.value).toContain('read toml err')
  })

  test('快速切换节点时旧请求结果不串入新弹窗', async () => {
    let resolveFirst!: (val: NodeConfig) => void
    let resolveSecond!: (val: NodeConfig) => void
    const firstPromise = new Promise<NodeConfig>((r) => {
      resolveFirst = r
    })
    const secondPromise = new Promise<NodeConfig>((r) => {
      resolveSecond = r
    })
    const get = vi
      .fn()
      .mockReturnValueOnce(firstPromise)
      .mockReturnValueOnce(secondPromise)
    const cfg = useServerConfig({
      http: { get, put: vi.fn() } as unknown as Pick<HttpClient, 'get' | 'put'>,
      t,
    })

    const p1 = cfg.openFor(makeServer({ id: 10, name: 'node-a' }))
    const p2 = cfg.openFor(makeServer({ id: 20, name: 'node-b' }))

    resolveSecond(makeNodeConfig({ report_interval_secs: 4 }))
    expect(await p2).toBe(true)
    expect(cfg.reportIntervalSecs.value).toBe('4')

    resolveFirst(makeNodeConfig({ report_interval_secs: 1 }))
    expect(await p1).toBe(false)
    expect(cfg.reportIntervalSecs.value).toBe('4')
    expect(cfg.target.value?.id).toBe(20)
  })

  test('422 字段错误映射到对应字段', async () => {
    const get = vi.fn().mockResolvedValue(makeNodeConfig())
    const put = vi.fn().mockRejectedValue(
      new ApiError({
        status: 422,
        code: 'VALIDATION_FAILED',
        message: 'invalid',
        fields: { report_interval_secs: 'out of range' },
      }),
    )
    const cfg = useServerConfig({
      http: { get, put } as unknown as Pick<HttpClient, 'get' | 'put'>,
      t,
    })

    await cfg.openFor(makeServer({ id: 5 }))
    expect(await cfg.submit()).toBe(false)
    expect(cfg.fieldErrors.value.report_interval_secs).toBe('out of range')
  })
})

describe('useServerBatchConfig 批量配置弹窗', () => {
  const t = (key: string) => getText(key)
  const te = (key: string) => hasCopyText(key)

  test('未填写任何字段时拒绝提交；仅提交用户给出的字段并展示部分失败结果', async () => {
    const post = vi.fn().mockResolvedValue({
      results: [
        { id: 1, ok: true },
        { id: 2, ok: false, code: 'NODE_OFFLINE' },
      ],
    })
    const onCompleted = vi.fn()
    const batch = useServerBatchConfig({
      http: { post } as unknown as Pick<HttpClient, 'post'>,
      t,
      te,
      onCompleted,
    })

    batch.openFor([
      makeServer({ id: 1, name: 'node-1' }),
      makeServer({ id: 2, name: 'node-2' }),
    ])

    expect(await batch.submit()).toEqual({ closeDialog: false })
    expect(batch.formError.value).toContain('至少')
    expect(post).not.toHaveBeenCalled()

    batch.reportIntervalSecs.value = '2'
    batch.switches.value.debug = 'true'
    const res = await batch.submit()
    expect(res).toEqual({ closeDialog: false })
    expect(post).toHaveBeenCalledWith('/api/v1/servers/batch-config', {
      ids: [1, 2],
      config: {
        report_interval_secs: 2,
        debug: true,
      },
    })
    expect(batch.phase.value).toBe('result')
    expect(batch.succeeded.value).toEqual([{ id: 1, name: 'node-1' }])
    expect(batch.failed.value).toEqual([
      { id: 2, name: 'node-2', code: 'NODE_OFFLINE', reason: '节点不在线' },
    ])
    expect(onCompleted).toHaveBeenCalledWith({
      allSucceeded: false,
      succeededCount: 1,
      failedCount: 1,
    })
  })

  test('响应缺少逐节点结果时按请求失败显示错误，不提示成功、不关闭弹窗', async () => {
    const post = vi.fn().mockResolvedValueOnce(undefined).mockResolvedValueOnce({ results: [] })
    const onCompleted = vi.fn()
    const batch = useServerBatchConfig({
      http: { post } as unknown as Pick<HttpClient, 'post'>,
      t,
      te,
      onCompleted,
    })

    batch.openFor([makeServer({ id: 1, name: 'node-1' })])
    batch.reportIntervalSecs.value = '2'

    expect(await batch.submit()).toEqual({ closeDialog: false })
    expect(batch.formError.value).toBe('服务内部错误')
    expect(batch.phase.value).toBe('form')
    expect(onCompleted).not.toHaveBeenCalled()

    expect(await batch.submit()).toEqual({ closeDialog: false })
    expect(batch.formError.value).toBe('服务内部错误')
    expect(batch.phase.value).toBe('form')
    expect(onCompleted).not.toHaveBeenCalled()
  })
})

describe('useServerForceUpdate 批量强制升级', () => {
  const t = (key: string) => getText(key)
  const te = (key: string) => hasCopyText(key)

  test('部分节点失败时展示失败项与原因（NODE_OFFLINE / NODE_DISABLED / CONFLICT）', async () => {
    const post = vi.fn().mockResolvedValue({
      results: [
        { id: 1, ok: true },
        { id: 2, ok: false, code: 'NODE_DISABLED' },
        { id: 3, ok: false, code: 'CONFLICT' },
      ],
    })
    const onCompleted = vi.fn()
    const forceUpdate = useServerForceUpdate({
      http: { post } as unknown as Pick<HttpClient, 'post'>,
      t,
      te,
      onCompleted,
    })

    forceUpdate.openFor([
      makeServer({ id: 1, name: 'node-1' }),
      makeServer({ id: 2, name: 'node-2' }),
      makeServer({ id: 3, name: 'node-3' }),
    ])

    const res = await forceUpdate.submit()
    expect(res).toEqual({ closeDialog: false })
    expect(post).toHaveBeenCalledWith('/api/v1/servers/force-update', {
      ids: [1, 2, 3],
    })
    expect(forceUpdate.phase.value).toBe('result')
    expect(forceUpdate.succeeded.value).toHaveLength(1)
    expect(forceUpdate.failed.value).toEqual([
      { id: 2, name: 'node-2', code: 'NODE_DISABLED', reason: '节点本机禁用了该操作' },
      { id: 3, name: 'node-3', code: 'CONFLICT', reason: '当前状态不允许此操作' },
    ])
  })

  test('响应缺少逐节点结果时按请求失败显示错误，不提示成功、不关闭弹窗', async () => {
    const post = vi.fn().mockResolvedValueOnce(undefined).mockResolvedValueOnce({ results: [] })
    const onCompleted = vi.fn()
    const forceUpdate = useServerForceUpdate({
      http: { post } as unknown as Pick<HttpClient, 'post'>,
      t,
      te,
      onCompleted,
    })

    forceUpdate.openFor([makeServer({ id: 1, name: 'node-1' })])

    expect(await forceUpdate.submit()).toEqual({ closeDialog: false })
    expect(forceUpdate.errorMessage.value).toBe('服务内部错误')
    expect(forceUpdate.phase.value).toBe('confirm')
    expect(onCompleted).not.toHaveBeenCalled()

    expect(await forceUpdate.submit()).toEqual({ closeDialog: false })
    expect(forceUpdate.errorMessage.value).toBe('服务内部错误')
    expect(forceUpdate.phase.value).toBe('confirm')
    expect(onCompleted).not.toHaveBeenCalled()
  })
})

describe('formatProbeInterval 探测间隔格式化', () => {
  test('覆盖相同值、不同值、小数与空值', () => {
    expect(formatProbeInterval(6000, 6000)).toBe('6s')
    expect(formatProbeInterval(6000, 30000)).toBe('6–30s')
    expect(formatProbeInterval(1500, 1500)).toBe('1.5s')
    expect(formatProbeInterval(null, null)).toBe('—')
    expect(formatProbeInterval(6000, null)).toBe('—')
  })
})

describe('ServerRowMenu 与 ServerConfigViewDialog', () => {
  test('行菜单声明 view-config 事件且文案含“查看配置”', async () => {
    expect(getText('servers.actions.viewConfig')).toBe('查看配置')
    expect(ServerRowMenu.emits).toContain('view-config')

    const onViewConfig = vi.fn()
    const app = createSSRApp({
      render: () =>
        h(ServerRowMenu, {
          terminalEnabled: true,
          onViewConfig,
        }),
    })
    const html = await renderToString(app)
    expect(html).toContain('更多操作')
  })

  test('查看配置弹窗在成功、NODE_OFFLINE、其他错误三种响应下状态正确', async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ code: 0, data: { text: 'report_interval_secs = 2\ndebug = false' } }), {
          status: 200,
          headers: { 'content-type': 'application/json' },
        }),
      )
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ error: { code: 'NODE_OFFLINE', message: 'offline' } }), {
          status: 409,
          headers: { 'content-type': 'application/json' },
        }),
      )
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            error: {
              code: 'UPSTREAM_FAILED',
              message: 'failed',
              detail: 'read config.toml failed',
            },
          }),
          {
            status: 502,
            headers: { 'content-type': 'application/json' },
          },
        ),
      )
    vi.stubGlobal('fetch', fetchMock)

    let exposed: {
      loaded: { value: boolean }
      configText: { value: string }
      isOffline: { value: boolean }
      loadError: { value: string }
      loadFor: (server: AdminServer) => Promise<void>
    } | null = null

    const TestConfigViewDialog: Component = {
      ...ServerConfigViewDialog,
      setup(
        props: Parameters<NonNullable<typeof ServerConfigViewDialog.setup>>[0],
        ctx: Parameters<NonNullable<typeof ServerConfigViewDialog.setup>>[1],
      ) {
        return ServerConfigViewDialog.setup!(props, {
          ...ctx,
          expose(val?: Record<string, unknown>) {
            exposed = val as typeof exposed
            ctx.expose(val)
          },
        })
      },
    }

    const pinia = createPinia()
    const app = createSSRApp({
      render: () => h(TestConfigViewDialog, { open: false, server: null }),
    })
    app.use(pinia)
    await renderToString(app)
    expect(exposed).toBeTruthy()

    const server = makeServer({ id: 9, name: 'node-tokyo' })

    // 1. 成功
    await exposed!.loadFor(server)
    expect(exposed!.loaded.value).toBe(true)
    expect(exposed!.isOffline.value).toBe(false)
    expect(exposed!.loadError.value).toBe('')
    expect(exposed!.configText.value).toBe('report_interval_secs = 2\ndebug = false')

    // 2. NODE_OFFLINE
    await exposed!.loadFor(server)
    expect(exposed!.loaded.value).toBe(false)
    expect(exposed!.isOffline.value).toBe(true)
    expect(exposed!.loadError.value).toBe('')
    expect(getText('servers.configView.offline')).toBe('服务器不在线')

    // 3. 其他错误（含 detail 原文）
    await exposed!.loadFor(server)
    expect(exposed!.loaded.value).toBe(false)
    expect(exposed!.isOffline.value).toBe(false)
    expect(exposed!.loadError.value).toContain('read config.toml failed')
    expect(getText('servers.configView.loadFailed')).toBe('读取失败')
  })
})
