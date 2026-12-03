import { createSSRApp, h, ref, type Ref } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { afterEach, describe, expect, expectTypeOf, test, vi } from 'vitest'
import { DEFAULT_TIMEOUT_MS } from '../shared/http'
import { createStaticThemeHostContext, createThemeHostContext, THEME_CONTEXT_KEY } from './context'
import { useResourceHistory, type ResourceHistoryData, type ResourceHistoryState } from './index'
import { createResourceHistoryStore, parseResourceHistory, RESOURCE_METRICS } from './resourceHistory'

function data(value: number | null = 42): ResourceHistoryData {
  return {
    series: Object.fromEntries(RESOURCE_METRICS.map((key) => [
      key, { t: [1_800_000_000_000, 1_800_000_060_000], d: [value, null] },
    ])) as ResourceHistoryData['series'],
  }
}

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
}

async function flush(): Promise<void> {
  for (let count = 0; count < 10; count += 1) await Promise.resolve()
}

afterEach(() => {
  vi.useRealTimers()
  vi.restoreAllMocks()
})

describe('P5 resource history SDK', () => {
  test('exposes the independent hook signature and exact nine metrics with nullable points', async () => {
    expectTypeOf(useResourceHistory).toEqualTypeOf<
      (nodeId: number, range: '1d' | '7d' | '30d') => Readonly<Ref<ResourceHistoryState>>
    >()
    expectTypeOf<ResourceHistoryState['status']>().toEqualTypeOf<'loading' | 'ready' | 'error' | 'absent'>()
    expect(parseResourceHistory(data())).toEqual(data())
    expect(Object.keys(parseResourceHistory(data()).series)).toEqual(RESOURCE_METRICS)
    const host = createStaticThemeHostContext({
      settings: ref({}), nodes: ref([]), declaredExtensions: ref([]),
      trafficByNode: ref(new Map()), netcardByNode: ref(new Map()),
    })
    let state: Readonly<Ref<ResourceHistoryState>> | undefined
    const app = createSSRApp({
      setup() {
        state = useResourceHistory(1, '1d')
        return () => h('span', state!.value.status)
      },
    })
    app.provide(THEME_CONTEXT_KEY, host)
    await renderToString(app)
    expect(state!.value).toEqual({ status: 'absent', data: null })
    host.disposeResourceHistory()
  })

  test.each([
    { series: {} },
    { ...data(), series: { ...data().series, cpu: { t: [1], d: [] } } },
    { ...data(), series: { ...data().series, cpu: { t: [2, 1], d: [1, 2] } } },
    { ...data(), series: { ...data().series, cpu: { t: [1, 1], d: [1, 2] } } },
    { ...data(), series: { ...data().series, cpu: { t: [1], d: ['1'] } } },
  ])('rejects malformed or unordered series without converting missing values to zero', (payload) => {
    expect(() => parseResourceHistory(payload)).toThrow()
  })

  test('guests can read only the public 24-hour endpoint', async () => {
    const fetcher = vi.fn<typeof fetch>().mockResolvedValue(json({ data: data() }))
    const store = createResourceHistoryStore({ available: ref(true), mode: () => 'guest', fetcher, onUnauthorized: vi.fn() })
    expect(store.get(7, '7d').value.status).toBe('absent')
    expect(store.get(7, '30d').value.status).toBe('absent')
    const day = store.get(7, '1d')
    await flush()
    expect(day.value.status).toBe('ready')
    expect(fetcher).toHaveBeenCalledTimes(1)
    expect(fetcher.mock.calls[0]![0]).toBe('/data/v1/node/7/metrics-1d.json')
    store.dispose()
  })

  test('calls the supplied fetch function without binding an options receiver', async () => {
    const receivers: unknown[] = []
    const fetcher: typeof fetch = function (this: unknown, input) {
      receivers.push(this)
      expect(input).toBe('/api/v1/nodes/7/metrics?range=1d')
      return Promise.resolve(json({ data: data() }))
    }
    const store = createResourceHistoryStore({ available: ref(true), fetcher, onUnauthorized: vi.fn() })
    const state = store.get(7, '1d')
    await flush()
    expect(receivers).toEqual([undefined])
    expect(state.value).toEqual({ status: 'ready', data: data() })
    store.dispose()
  })

  test('reuses in-flight requests and caches for 60 seconds from success without automatic refresh', async () => {
    vi.useFakeTimers()
    vi.setSystemTime(1_000_000)
    const resolvers: Array<(response: Response) => void> = []
    const fetcher = vi.fn<typeof fetch>().mockImplementation(() => new Promise((resolve) => resolvers.push(resolve)))
    const store = createResourceHistoryStore({ available: ref(true), fetcher, onUnauthorized: vi.fn() })
    const first = store.get(7, '7d')
    const second = store.get(7, '7d')
    expect(fetcher).toHaveBeenCalledTimes(1)
    expect(fetcher.mock.calls[0]![0]).toBe('/api/v1/nodes/7/metrics?range=7d')
    expect(first.value.status).toBe('loading')
    await vi.advanceTimersByTimeAsync(2_000)
    resolvers[0]!(json({ data: data() }))
    await flush()
    expect(second.value.data).toEqual(data())
    await vi.advanceTimersByTimeAsync(59_999)
    expect(store.get(7, '7d').value.data).toEqual(data())
    expect(fetcher).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(1)
    expect(fetcher).toHaveBeenCalledTimes(1)
    expect(first.value.status).toBe('ready')
    const refreshed = store.get(7, '7d')
    expect(refreshed.value.status).toBe('loading')
    expect(fetcher).toHaveBeenCalledTimes(2)
    resolvers[1]!(json({ data: data(8) }))
    await flush()
    expect(refreshed.value.data?.series.cpu.d).toEqual([8, null])
    store.dispose()
    expect(vi.getTimerCount()).toBe(0)
  })

  test('unavailable never fetches; clearing removes held expired data and late replies across identities', async () => {
    vi.useFakeTimers()
    const available = ref(false)
    let resolveLate!: (response: Response) => void
    const fetcher = vi.fn<typeof fetch>()
      .mockResolvedValueOnce(json({ data: data() }))
      .mockImplementationOnce(() => new Promise((resolve) => { resolveLate = resolve }))
      .mockResolvedValueOnce(json({ data: data(9) }))
    const onUnauthorized = vi.fn()
    const store = createResourceHistoryStore({ available, fetcher, onUnauthorized })
    const held = store.get(1, '30d')
    expect(held.value.status).toBe('absent')
    expect(fetcher).not.toHaveBeenCalled()
    available.value = true
    expect(held.value.status).toBe('loading')
    await flush()
    expect(held.value.status).toBe('ready')
    await vi.advanceTimersByTimeAsync(60_000)
    const late = store.get(2, '1d')
    const signal = fetcher.mock.calls[1]![1]!.signal as AbortSignal
    available.value = false
    store.clear()
    expect(signal.aborted).toBe(true)
    expect(held.value).toEqual({ status: 'absent', data: null })
    expect(late.value).toEqual({ status: 'absent', data: null })
    resolveLate(json({}, 401))
    await flush()
    expect(onUnauthorized).not.toHaveBeenCalled()
    available.value = true
    expect(held.value.status).toBe('loading')
    await flush()
    expect(held.value.data?.series.cpu.d).toEqual([9, null])
    store.dispose()
    expect(held.value.status).toBe('absent')
    expect(vi.getTimerCount()).toBe(0)
  })

  test('errors are uncached, timeout aborts, and a live 401 clears the session once', async () => {
    vi.useFakeTimers()
    const available = ref(true)
    let resolveSlow!: (response: Response) => void
    const fetcher = vi.fn<typeof fetch>()
      .mockResolvedValueOnce(json({}, 404))
      .mockResolvedValueOnce(json({ data: data() }))
      .mockImplementationOnce(() => new Promise((resolve) => { resolveSlow = resolve }))
      .mockResolvedValueOnce(json({}, 401))
    const onUnauthorized = vi.fn(() => {
      available.value = false
      store.clear()
    })
    const store = createResourceHistoryStore({ available, fetcher, onUnauthorized })
    const missing = store.get(3, '1d')
    await flush()
    expect(missing.value).toEqual({ status: 'error', data: null })
    const retry = store.get(3, '1d')
    await flush()
    expect(retry.value.status).toBe('ready')
    const timedOut = store.get(4, '7d')
    const signal = fetcher.mock.calls[2]![1]!.signal as AbortSignal
    await vi.advanceTimersByTimeAsync(DEFAULT_TIMEOUT_MS)
    expect(signal.aborted).toBe(true)
    expect(timedOut.value).toEqual({ status: 'error', data: null })
    resolveSlow(json({ data: data(1) }))
    await flush()
    expect(timedOut.value.status).toBe('error')
    const expiredSession = store.get(5, '1d')
    await flush()
    expect(onUnauthorized).toHaveBeenCalledTimes(1)
    expect(expiredSession.value.status).toBe('absent')
    expect(retry.value.data).toBeNull()
    store.dispose()
  })

  test('invalid JSON and invalid data become errors without retaining data', async () => {
    const fetcher = vi.fn<typeof fetch>()
      .mockResolvedValueOnce(new Response('invalid', { status: 200 }))
      .mockResolvedValueOnce(json({ data: { series: {} } }))
    const store = createResourceHistoryStore({ available: ref(true), fetcher, onUnauthorized: vi.fn() })
    const first = store.get(1, '1d')
    await flush()
    expect(first.value.status).toBe('error')
    const second = store.get(1, '1d')
    await flush()
    expect(second.value).toEqual({ status: 'error', data: null })
    store.dispose()
  })

  test('host metadata and mode gate resources while the network history cache stays independent', async () => {
    let enabled = true
    let hash = 'p5-enabled'
    const calls: string[] = []
    const columns = [
      'id', 'online', 'last_active', 'cpu', 'mem_used', 'swap_used', 'disk_used',
      'net_up_speed', 'net_down_speed', 'net_up_total', 'net_down_total', 'uptime',
      'load1', 'load5', 'load15', 'tcp_count', 'udp_count', 'process_count', 'temperature',
    ]
    const fetcher = vi.fn<typeof fetch>().mockImplementation(async (input) => {
      const url = String(input)
      calls.push(url)
      if (url === '/api/v1/live') return json({ data: { v: 1, seq: Date.now(), at: 1, meta: hash, online: 0, nodes: [] } })
      if (url === '/api/v1/meta') return json({ data: {
        v: 1, hash, panel_version: 'fixture', poll_interval_secs: 3, columns, nodes: [],
        site: { name: 'Fixture', language: 'en', custom_code: '', dashboard_custom_code: '', resource_history: enabled, hide_footer: false },
        theme: { id: 'default', name: 'Fixture', version: 'fixture', sdk_version: '1.0', assets_base: null, settings: {}, fallback_enabled: false },
        extensions: [],
      } })
      if (url.includes('/metrics?')) return json({ data: data() })
      if (url.includes('/net?')) return json({ data: { node_id: 1, services: [], series: [] } })
      throw new Error('Unexpected URL')
    })
    const host = createThemeHostContext({ mode: 'auth', fetcher, autoFetch: false })
    const resource = host.getResourceHistory(1, '1d')
    expect(resource.value.status).toBe('absent')
    expect(await host.loadNodes()).toBe('ok')
    expect(resource.value.status).toBe('loading')
    await flush()
    expect(resource.value.status).toBe('ready')
    const network = host.getNodeHistory(1, '1d')
    await flush()
    expect(network.value.status).toBe('ready')
    enabled = false
    hash = 'p5-disabled'
    expect(await host.loadNodes()).toBe('ok')
    expect(resource.value).toEqual({ status: 'absent', data: null })
    expect(host.getNodeHistory(1, '1d').value).toEqual(network.value)
    expect(calls.filter((url) => url.includes('/net?'))).toHaveLength(1)
    host.setMode('guest')
    expect(host.getResourceHistory(2, '7d').value.status).toBe('absent')
    expect(calls.filter((url) => url.includes('/metrics?'))).toHaveLength(1)
    host.disposeResourceHistory()
  })
})
