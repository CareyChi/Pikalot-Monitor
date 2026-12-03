import { runInNewContext } from 'node:vm'
import { createRenderer, createSSRApp, defineComponent, h, ssrContextKey } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createPinia, setActivePinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { locale, setLocale } from '../i18n'
import { useSessionStore } from '../shared'
import { DEFAULT_TIMEOUT_MS } from '../shared/http'
import { defineTheme, type NodeView } from '../theme-sdk'
import { provideThemeContext } from '../theme-sdk/context'
import { isFromInteractiveDescendant } from '../ui/interaction'
import PublicLayout from './PublicLayout.vue'
import {
  applyDocumentTitle,
  applyFavicon,
  applySiteLanguage,
  DEFAULT_DOCUMENT_TITLE,
  DEFAULT_FAVICON_DATA_URL,
  injectCustomCode,
} from './siteMeta'
import BaseDetailExtraSlot from './slots/BaseDetailExtraSlot.vue'
import BaseFooterSlot from './slots/BaseFooterSlot.vue'
import BaseNodeCard from './slots/BaseNodeCard.vue'
import BaseOverviewSlot from './slots/BaseOverviewSlot.vue'
import { createPublicThemeHost, providePublicHost } from './themeHost'
import ThemeNodeCard from './ThemeNodeCard.vue'

const COLUMNS = [
  'id',
  'online',
  'last_active',
  'cpu',
  'mem_used',
  'swap_used',
  'disk_used',
  'net_up_speed',
  'net_down_speed',
  'net_up_total',
  'net_down_total',
  'uptime',
  'load1',
  'load5',
  'load15',
  'tcp_count',
  'udp_count',
  'process_count',
  'temperature',
]

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  })
}

function makeLiveRow(id: number, online: 0 | 1, cpu: number): Array<number | null> {
  return [
    id,
    online,
    1_795_820_000_000,
    cpu,
    1_000_000_000,
    0,
    20_000_000_000,
    10_000,
    20_000,
    100_000,
    200_000,
    3600,
    0.1,
    0.2,
    0.3,
    10,
    2,
    50,
    null,
  ]
}

function makePublicMeta(overrides: {
  siteName?: string
  language?: string
  customCode?: string
  pollIntervalSecs?: number
  nodeName?: string
} = {}) {
  return {
    v: 1,
    site: {
      name: overrides.siteName ?? 'Example Status',
      language: overrides.language ?? 'zh-CN',
      custom_code: overrides.customCode ?? '',
      resource_history: false,
      hide_footer: false,
    },
    poll_interval_secs: overrides.pollIntervalSecs ?? 3,
    columns: COLUMNS,
    nodes: [
      {
        id: 1,
        name: overrides.nodeName ?? 'Public Alpha',
        weight: 10,
        region: 'hk',
        platform: 'debian',
        arch: 'amd64',
        cpu_model: 'Virtual CPU',
        cpu_cores: 2,
        mem_total: 2_000_000_000,
        swap_total: 0,
        disk_total: 40_000_000_000,
        virtualization: 'kvm',
        boot_time: 1_795_800_000_000,
        public_note: '',
      },
    ],
    theme: {
      id: 'default',
      name: '默认主题',
      version: '0.1.0',
      sdk_version: '1.0',
      assets_base: null,
      settings: {},
      fallback_enabled: false,
    },
    extensions: [],
  }
}

function makeAuthMeta(hash: string) {
  return {
    data: {
      v: 1,
      hash,
      panel_version: '0.1.0',
      site: {
        name: 'Example Status Auth',
        language: 'en',
        custom_code: '',
        resource_history: true,
        hide_footer: true,
        dashboard_custom_code: '',
      },
      poll_interval_secs: 3,
      columns: COLUMNS,
      nodes: [
        {
          id: 1,
          name: 'Public Alpha',
          weight: 10,
          region: 'hk',
          platform: 'debian',
          arch: 'amd64',
          cpu_model: 'Virtual CPU',
          cpu_cores: 2,
          mem_total: 2_000_000_000,
          swap_total: 0,
          disk_total: 40_000_000_000,
          virtualization: 'kvm',
          boot_time: 1_795_800_000_000,
          public_note: '',
          agent_version: '0.1.0',
          platform_version: '12',
        },
        {
          id: 2,
          name: 'Hidden Beta',
          weight: 5,
          region: 'jp',
          platform: 'ubuntu',
          arch: 'arm64',
          cpu_model: 'Virtual CPU',
          cpu_cores: 4,
          mem_total: 4_000_000_000,
          swap_total: 0,
          disk_total: 80_000_000_000,
          virtualization: 'kvm',
          boot_time: 1_795_800_000_000,
          public_note: '',
          agent_version: '0.1.0',
          platform_version: '24.04',
        },
      ],
      theme: {
        id: 'default',
        name: '默认主题',
        version: '0.1.0',
        sdk_version: '1.0',
        assets_base: null,
        settings: {},
        fallback_enabled: false,
      },
      extensions: [],
    },
  }
}

function createMemoryStorage(initial?: Record<string, string>): Storage {
  const map = new Map<string, string>(Object.entries(initial ?? {}))
  return {
    get length() {
      return map.size
    },
    clear: () => map.clear(),
    getItem: (key) => map.get(key) ?? null,
    key: (index) => Array.from(map.keys())[index] ?? null,
    removeItem: (key) => {
      map.delete(key)
    },
    setItem: (key, value) => {
      map.set(key, value)
    },
  }
}

async function flushMicrotasks(): Promise<void> {
  await vi.advanceTimersByTimeAsync(0)
  for (let i = 0; i < 30; i += 1) {
    await Promise.resolve()
  }
}

interface FakeNode {
  children: FakeNode[]
  parent: FakeNode | null
}

const createNode = (): FakeNode => ({ children: [], parent: null })

function createTestRenderer() {
  return createRenderer<FakeNode, FakeNode>({
    patchProp() {},
    insert(child, parent) {
      child.parent = parent
      parent.children.push(child)
    },
    remove(child) {
      if (!child.parent) return
      const idx = child.parent.children.indexOf(child)
      if (idx >= 0) child.parent.children.splice(idx, 1)
      child.parent = null
    },
    createElement: createNode,
    createText: createNode,
    createComment: createNode,
    setText() {},
    setElementText() {},
    parentNode: (node) => node.parent,
    nextSibling: (node) => {
      if (!node.parent) return null
      const idx = node.parent.children.indexOf(node)
      return idx >= 0 ? (node.parent.children[idx + 1] ?? null) : null
    },
  })
}

beforeEach(() => {
  setActivePinia(createPinia())
})

afterEach(() => {
  const session = useSessionStore()
  session.stopRefreshTimer()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('前台主题宿主：meta 切换、乱序、身份切换与 401 防循环', () => {
  test('meta 哈希变化先取新 meta 成功后才切换渲染，失败时保留旧渲染并退避；乱序 seq 丢弃', async () => {
    vi.useFakeTimers()
    const session = useSessionStore()

    let liveCall = 0
    let metaV2Calls = 0
    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/data/v1/live.json') {
        liveCall += 1
        if (liveCall === 1) {
          return jsonResponse({
            v: 1,
            seq: 200,
            at: 200,
            meta: 'hash_v1',
            online: 5,
            nodes: [makeLiveRow(1, 1, 12.5)],
          })
        }
        if (liveCall === 2) {
          // 乱序响应（seq 150 < 200）
          return jsonResponse({
            v: 1,
            seq: 150,
            at: 150,
            meta: 'hash_v1',
            online: 1,
            nodes: [makeLiveRow(1, 1, 99.9)],
          })
        }
        // liveCall >= 3：meta 哈希切换为 hash_v2
        return jsonResponse({
          v: 1,
          seq: 250 + liveCall,
          at: 250 + liveCall,
          meta: 'hash_v2',
          online: 9,
          nodes: [makeLiveRow(1, 1, 33.3)],
        })
      }
      if (url === '/data/v1/meta/hash_v1.json') {
        return jsonResponse(
          makePublicMeta({ siteName: 'Site V1', pollIntervalSecs: 3, nodeName: 'Node V1' }),
        )
      }
      if (url === '/data/v1/meta/hash_v2.json') {
        metaV2Calls += 1
        if (metaV2Calls === 1) {
          return jsonResponse({ error: { code: 'NOT_FOUND', message: 'gone' } }, 404)
        }
        return jsonResponse(
          makePublicMeta({ siteName: 'Site V2', pollIntervalSecs: 5, nodeName: 'Node V2' }),
        )
      }
      return jsonResponse({}, 404)
    })

    const host = createPublicThemeHost({
      session,
      fetcher,
      random: () => 0,
      visibilitySource: null,
    })

    expect(host.metaReady.value).toBe(false)
    host.start()
    await flushMicrotasks()

    expect(host.metaReady.value).toBe(true)
    expect(host.site.value?.name).toBe('Site V1')
    expect(host.nodes.value[0]?.name).toBe('Node V1')
    expect(host.nodes.value[0]?.live.cpu).toBe(12.5)
    expect(host.online.value).toBe(5)

    // 第 2 次轮询收到乱序 seq=150：丢弃，不覆盖节点与在线人数，不计入失败退避
    await vi.advanceTimersByTimeAsync(3_000)
    await flushMicrotasks()
    expect(host.nodes.value[0]?.live.cpu).toBe(12.5)
    expect(host.online.value).toBe(5)
    expect(host.poller.getFailureCount()).toBe(0)

    // 第 3 次轮询 meta 变为 hash_v2，但首次取 hash_v2 失败（404）：保留 V1 渲染并计入退避
    await vi.advanceTimersByTimeAsync(3_000)
    await flushMicrotasks()
    expect(host.site.value?.name).toBe('Site V1')
    expect(host.nodes.value[0]?.name).toBe('Node V1')
    expect(host.poller.getFailureCount()).toBe(1)

    // 退避 3 秒后重试取 hash_v2 成功：切换至 V2 渲染、更新周期为 5 秒、退避清零
    await vi.advanceTimersByTimeAsync(3_000)
    await flushMicrotasks()
    expect(host.site.value?.name).toBe('Site V2')
    expect(host.nodes.value[0]?.name).toBe('Node V2')
    expect(host.nodes.value[0]?.live.cpu).toBe(33.3)
    expect(host.online.value).toBe(9)
    expect(host.pollIntervalMs.value).toBe(5_000)
    expect(host.poller.getFailureCount()).toBe(0)

    host.dispose()
  })

  test('身份切换（登录与退出）立即切换数据源并清理隐藏节点', async () => {
    vi.useFakeTimers()
    const sessionFetch = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(
        jsonResponse({
          data: {
            user: { id: 1, username: 'admin', role: 'admin' },
            csrf_token: 'csrf-1',
            expires_at: 1_900_000_000_000,
          },
        }),
      )
      .mockResolvedValueOnce(new Response(null, { status: 204 }))

    const session = useSessionStore()
    session.configure({ fetchImpl: sessionFetch })

    const requestedUrls: string[] = []
    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      requestedUrls.push(url)
      if (url === '/data/v1/live.json') {
        return jsonResponse({
          v: 1,
          seq: 10,
          at: 10,
          meta: 'pub_hash',
          online: 3,
          nodes: [makeLiveRow(1, 1, 10)],
        })
      }
      if (url === '/data/v1/meta/pub_hash.json') {
        return jsonResponse(makePublicMeta())
      }
      if (url === '/api/v1/live') {
        return jsonResponse({
          data: {
            v: 1,
            seq: 20,
            at: 20,
            meta: 'auth_hash',
            online: 3,
            nodes: [makeLiveRow(1, 1, 11), makeLiveRow(2, 1, 22)],
          },
        })
      }
      if (url === '/api/v1/meta') {
        return jsonResponse(makeAuthMeta('auth_hash'))
      }
      return jsonResponse({}, 404)
    })

    const host = createPublicThemeHost({
      session,
      fetcher,
      random: () => 0,
      visibilitySource: null,
    })

    host.start()
    await flushMicrotasks()
    expect(host.mode.value).toBe('guest')
    expect(host.nodes.value.map((n) => n.id)).toEqual([1])
    expect(host.panelVersion.value).toBeNull()

    // 登录：切换到 auth 数据源，包含隐藏节点 2 与 panelVersion
    await session.login({ username: 'admin', password: 'secret' })
    await flushMicrotasks()
    expect(host.mode.value).toBe('auth')
    expect(host.nodes.value.map((n) => n.id)).toEqual([1, 2])
    expect(host.panelVersion.value).toBe('0.1.0')
    expect(requestedUrls).toContain('/api/v1/live')
    expect(requestedUrls).toContain('/api/v1/meta')

    // 退出：切回 guest 数据源，隐藏节点 2 与 panelVersion 立即清除
    await session.logout()
    await flushMicrotasks()
    expect(host.mode.value).toBe('guest')
    expect(host.nodes.value.map((n) => n.id)).toEqual([1])
    expect(host.panelVersion.value).toBeNull()

    host.dispose()
  })

  test('SDK onUnauthorized 与会话 401 互相协同且不重复切换、不循环', async () => {
    vi.useFakeTimers()
    const sessionFetch = vi.fn<typeof fetch>().mockResolvedValueOnce(
      jsonResponse({
        data: {
          user: { id: 1, username: 'admin', role: 'admin' },
          csrf_token: 'csrf-401',
          expires_at: 1_900_000_000_000,
        },
      }),
    )
    const session = useSessionStore()
    session.configure({ fetchImpl: sessionFetch })
    await session.login({ username: 'admin', password: 'secret' })

    const handleUnauthorizedSpy = vi.spyOn(session, 'handleUnauthorized')
    let authLiveCalls = 0
    let guestLiveCalls = 0

    const fetcher = vi.fn<typeof fetch>(async (input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/api/v1/live') {
        authLiveCalls += 1
        return jsonResponse({ error: { code: 'UNAUTHENTICATED', message: 'expired' } }, 401)
      }
      if (url === '/data/v1/live.json') {
        guestLiveCalls += 1
        return jsonResponse({
          v: 1,
          seq: 100,
          at: 100,
          meta: 'pub_after_401',
          online: 2,
          nodes: [makeLiveRow(1, 1, 15)],
        })
      }
      if (url === '/data/v1/meta/pub_after_401.json') {
        return jsonResponse(makePublicMeta({ siteName: 'Guest After 401' }))
      }
      return jsonResponse({}, 404)
    })

    const host = createPublicThemeHost({
      session,
      fetcher,
      random: () => 0,
      visibilitySource: null,
    })

    host.start()
    await flushMicrotasks()

    expect(authLiveCalls).toBe(1)
    expect(handleUnauthorizedSpy).toHaveBeenCalledTimes(1)
    expect(handleUnauthorizedSpy).toHaveBeenCalledWith('public')
    expect(session.isAuthenticated).toBe(false)
    expect(host.mode.value).toBe('guest')
    expect(guestLiveCalls).toBe(1)
    expect(host.site.value?.name).toBe('Guest After 401')
    expect(host.nodes.value.map((n) => n.id)).toEqual([1])

    host.dispose()
  })

  test('退出登录后认证专有元数据立即清除，且迟到的认证响应不写回', async () => {
    vi.useFakeTimers()
    const sessionFetch = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(
        jsonResponse({
          data: {
            user: { id: 1, username: 'admin', role: 'admin' },
            csrf_token: 'csrf-logout',
            expires_at: 1_900_000_000_000,
          },
        }),
      )
      .mockResolvedValueOnce(new Response(null, { status: 204 }))

    const session = useSessionStore()
    session.configure({ fetchImpl: sessionFetch })
    await session.login({ username: 'admin', password: 'secret' })

    let authLiveCall = 0
    let resolveLateAuthLive: ((res: Response) => void) | null = null
    let resolveGuestLive: ((res: Response) => void) | null = null

    const fetcher = vi.fn<typeof fetch>((input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/api/v1/live') {
        authLiveCall += 1
        if (authLiveCall === 1) {
          return Promise.resolve(
            jsonResponse({
              data: {
                v: 1,
                seq: 100,
                at: 100,
                meta: 'auth_h1',
                online: 7,
                nodes: [makeLiveRow(1, 1, 10), makeLiveRow(2, 1, 20)],
              },
            }),
          )
        }
        return new Promise<Response>((resolve) => {
          resolveLateAuthLive = resolve
        })
      }
      if (url === '/api/v1/meta') {
        const meta = makeAuthMeta('auth_h1')
        meta.data.site.dashboard_custom_code = '<script>window.__adminOnly=1</script>'
        return Promise.resolve(jsonResponse(meta))
      }
      if (url === '/data/v1/live.json') {
        return new Promise<Response>((resolve) => {
          resolveGuestLive = resolve
        })
      }
      if (url === '/data/v1/meta/guest_h1.json') {
        return Promise.resolve(jsonResponse(makePublicMeta({ siteName: 'Public Only' })))
      }
      return Promise.resolve(jsonResponse({}, 404))
    })

    const host = createPublicThemeHost({
      session,
      fetcher,
      random: () => 0,
      visibilitySource: null,
    })

    host.start()
    await flushMicrotasks()
    expect(host.mode.value).toBe('auth')
    expect(host.panelVersion.value).toBe('0.1.0')
    expect(host.site.value?.dashboardCustomCode).toBe('<script>window.__adminOnly=1</script>')
    expect(host.online.value).toBe(7)

    // 触发第二次认证轮询并保持挂起
    await vi.advanceTimersByTimeAsync(3_000)
    expect(resolveLateAuthLive).not.toBeNull()

    // 退出登录：认证专有元数据立即清除（在游客响应到达前）
    await session.logout()
    expect(host.mode.value).toBe('guest')
    expect(host.panelVersion.value).toBeNull()
    expect(host.site.value).toBeNull()
    expect(host.online.value).toBeNull()
    expect(host.nodes.value).toEqual([])

    // 迟到的认证响应返回：不得写回
    resolveLateAuthLive!(
      jsonResponse({
        data: {
          v: 1,
          seq: 200,
          at: 200,
          meta: 'auth_h1',
          online: 88,
          nodes: [makeLiveRow(1, 1, 90), makeLiveRow(2, 1, 95)],
        },
      }),
    )
    await flushMicrotasks()
    expect(host.panelVersion.value).toBeNull()
    expect(host.site.value).toBeNull()
    expect(host.online.value).toBeNull()
    expect(host.nodes.value).toEqual([])

    // 游客响应到达后仅写入公开元数据
    resolveGuestLive!(
      jsonResponse({
        v: 1,
        seq: 10,
        at: 10,
        meta: 'guest_h1',
        online: 4,
        nodes: [makeLiveRow(1, 1, 15)],
      }),
    )
    await flushMicrotasks()
    expect(host.site.value?.name).toBe('Public Only')
    expect(host.site.value?.dashboardCustomCode).toBeNull()
    expect(host.panelVersion.value).toBeNull()
    expect(host.online.value).toBe(4)
    expect(host.nodes.value.map((n) => n.id)).toEqual([1])

    host.dispose()
  })

  test('数据请求超时后轮询按失败退避并继续恢复', async () => {
    vi.useFakeTimers()
    const session = useSessionStore()

    let liveCalls = 0
    const fetcher = vi.fn<typeof fetch>((input, init) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/data/v1/live.json') {
        liveCalls += 1
        if (liveCalls === 1) {
          // 首次请求挂起直到超时中止
          return new Promise<Response>((_resolve, reject) => {
            init?.signal?.addEventListener('abort', () => {
              reject(new DOMException('Aborted', 'AbortError'))
            })
          })
        }
        return Promise.resolve(
          jsonResponse({
            v: 1,
            seq: 50 + liveCalls,
            at: 50 + liveCalls,
            meta: 'ok_hash',
            online: 6,
            nodes: [makeLiveRow(1, 1, 25)],
          }),
        )
      }
      if (url === '/data/v1/meta/ok_hash.json') {
        return Promise.resolve(jsonResponse(makePublicMeta({ siteName: 'Recovered Site', pollIntervalSecs: 4 })))
      }
      return Promise.resolve(jsonResponse({}, 404))
    })

    const host = createPublicThemeHost({
      session,
      fetcher,
      random: () => 0,
      visibilitySource: null,
    })

    host.start()
    expect(liveCalls).toBe(1)

    // 推进到超时时间：请求超时失败，计入退避（1 次失败 -> 3 秒后重试）
    await vi.advanceTimersByTimeAsync(DEFAULT_TIMEOUT_MS)
    await flushMicrotasks()
    expect(host.poller.getFailureCount()).toBe(1)
    expect(host.metaReady.value).toBe(false)

    // 退避 3 秒前不重试，3 秒后重试并成功恢复
    await vi.advanceTimersByTimeAsync(2_999)
    expect(liveCalls).toBe(1)
    await vi.advanceTimersByTimeAsync(1)
    await flushMicrotasks()

    expect(liveCalls).toBe(2)
    expect(host.poller.getFailureCount()).toBe(0)
    expect(host.metaReady.value).toBe(true)
    expect(host.site.value?.name).toBe('Recovered Site')
    expect(host.online.value).toBe(6)
    expect(host.pollIntervalMs.value).toBe(4_000)

    // 恢复后按 4 秒周期继续轮询
    await vi.advanceTimersByTimeAsync(4_000)
    await flushMicrotasks()
    expect(liveCalls).toBe(3)

    host.dispose()
  })
})

describe('主题插槽挂载位、首个元数据门控与 NodeCard 宿主包裹', () => {
  test('主题未提供的槽位使用基础实现挂载位；首个元数据到达前不渲染 NodeCard 插槽', async () => {
    const session = useSessionStore()
    const emptyTheme = defineTheme({ slots: {} })
    const host = createPublicThemeHost({
      session,
      theme: emptyTheme,
      fetcher: vi.fn<typeof fetch>(),
      visibilitySource: null,
    })

    expect(host.slots.value.NodeCard).toBe(BaseNodeCard)
    expect(host.slots.value.Overview).toBe(BaseOverviewSlot)
    expect(host.slots.value.DetailExtra).toBe(BaseDetailExtraSlot)
    expect(host.slots.value.Footer).toBe(BaseFooterSlot)

    const sampleNode: NodeView = {
      id: 7,
      name: 'Sample Node',
      region: 'HK',
      online: true,
      lastActive: 1_795_820_000_000,
      publicNote: '',
      host: {
        platform: 'debian',
        arch: 'amd64',
        cpuModel: null,
        cpuCores: 2,
        memTotal: 1024,
        swapTotal: 0,
        diskTotal: 2048,
        virtualization: 'kvm',
        bootTime: null,
      },
      agentVersion: null,
      platformVersion: null,
      billing: null,
      plan: null,
      live: {
        cpu: 10,
        memUsed: 512,
        swapUsed: 0,
        diskUsed: 1024,
        netUpSpeed: 100,
        netDownSpeed: 200,
        netUpTotal: 1000,
        netDownTotal: 2000,
        uptime: 100,
        load1: null,
        load5: null,
        load15: null,
        tcpCount: null,
        udpCount: null,
        processCount: null,
        temperature: null,
      },
    }

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/', name: 'home', component: { template: '<div />' } },
        { path: '/node/:id', name: 'node-detail', component: { template: '<div />' } },
      ],
    })
    await router.push('/')
    await router.isReady()

    const Root = defineComponent({
      setup() {
        provideThemeContext(host.themeContext)
        providePublicHost(host)
        return () => h(ThemeNodeCard, { node: sampleNode })
      },
    })

    // metaReady 为 false 时不渲染插槽
    const appBefore = createSSRApp(Root)
    appBefore.use(router)
    const htmlBefore = await renderToString(appBefore)
    expect(htmlBefore).not.toContain('pk-node-card-host')
    expect(htmlBefore).not.toContain('Sample Node')

    // 交互控件事件判定复用 interaction.ts：内部 button 被忽略，普通内容区域放行
    const cardEl = {
      contains: (node: unknown) => node === innerTextEl || node === innerBtnEl,
    }
    const innerTextEl = {
      closest: () => null,
    }
    const innerBtnEl = {
      closest: () => innerBtnEl,
    }
    expect(isFromInteractiveDescendant(innerBtnEl as unknown as EventTarget, cardEl as unknown as EventTarget)).toBe(true)
    expect(isFromInteractiveDescendant(innerTextEl as unknown as EventTarget, cardEl as unknown as EventTarget)).toBe(false)

    host.dispose()
  })
})

describe('站点元数据应用（标题、图标、语言、自定义代码）', () => {
  test('页面标题：首页为站点名，详情页为“节点名 - 站点名称”，均为空时重置为默认标题', () => {
    const fakeDoc = { title: '' } as unknown as Document
    applyDocumentTitle('Pikalot Demo', null, fakeDoc)
    expect(fakeDoc.title).toBe('Pikalot Demo')

    applyDocumentTitle('Pikalot Demo', 'Tokyo 01', fakeDoc)
    expect(fakeDoc.title).toBe('Tokyo 01 - Pikalot Demo')

    applyDocumentTitle('', null, fakeDoc)
    expect(fakeDoc.title).toBe(DEFAULT_DOCUMENT_TITLE)
  })

  test('PublicLayout 隐藏节点详情页退出登录或会话过期时立即重置标题，不残留隐藏节点名与认证站点名', async () => {
    vi.useFakeTimers()

    const fakeDoc = {
      title: DEFAULT_DOCUMENT_TITLE,
      hidden: false,
      head: {
        querySelector: () => null,
        appendChild: (node: unknown) => node,
      },
      createElement: () => ({ rel: '', type: '', href: '' }),
      addEventListener: () => undefined,
      removeEventListener: () => undefined,
    }
    vi.stubGlobal('document', fakeDoc)
    vi.stubGlobal('localStorage', createMemoryStorage())

    let guestLiveMode: 'pending' | 'error' = 'pending'
    let authLiveCount = 0
    const globalFetch = vi.fn<typeof fetch>((input) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url === '/api/v1/live') {
        authLiveCount += 1
        if (authLiveCount >= 3) {
          return Promise.resolve(
            jsonResponse({ error: { code: 'UNAUTHENTICATED', message: 'expired' } }, 401),
          )
        }
        return Promise.resolve(
          jsonResponse({
            data: {
              v: 1,
              seq: 100 + authLiveCount,
              at: 100 + authLiveCount,
              meta: 'auth_title_hash',
              online: 2,
              nodes: [makeLiveRow(1, 1, 10), makeLiveRow(2, 1, 20)],
            },
          }),
        )
      }
      if (url === '/api/v1/meta') {
        return Promise.resolve(jsonResponse(makeAuthMeta('auth_title_hash')))
      }
      if (url === '/data/v1/live.json') {
        if (guestLiveMode === 'pending') {
          return new Promise<Response>(() => {})
        }
        return Promise.resolve(jsonResponse({ error: { code: 'INTERNAL', message: 'fail' } }, 500))
      }
      return Promise.resolve(jsonResponse({}, 404))
    })
    vi.stubGlobal('fetch', globalFetch)

    const sessionFetch = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(
        jsonResponse({
          data: {
            user: { id: 1, username: 'admin', role: 'admin' },
            csrf_token: 'csrf-title-1',
            expires_at: 1_900_000_000_000,
          },
        }),
      )
      .mockResolvedValueOnce(new Response(null, { status: 204 }))
      .mockResolvedValueOnce(
        jsonResponse({
          data: {
            user: { id: 1, username: 'admin', role: 'admin' },
            csrf_token: 'csrf-title-2',
            expires_at: 1_900_000_000_000,
          },
        }),
      )

    const pinia = createPinia()
    setActivePinia(pinia)
    const session = useSessionStore(pinia)
    session.configure({ fetchImpl: sessionFetch })
    await session.login({ username: 'admin', password: 'secret' })

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        {
          path: '/',
          component: PublicLayout,
          children: [
            { path: '', name: 'home', component: defineComponent({ render: () => null }) },
            { path: 'node/:id', name: 'node-detail', component: defineComponent({ render: () => null }) },
          ],
        },
      ],
    })
    await router.push('/node/2')
    await router.isReady()

    const app = createTestRenderer().createApp(defineComponent({ render: () => h(PublicLayout) }))
    app.provide(ssrContextKey, { modules: new Set() })
    app.use(pinia)
    app.use(router)
    app.mount(createNode())

    await flushMicrotasks()
    expect(fakeDoc.title).toBe('Hidden Beta - Example Status Auth')

    // 场景 1：退出登录，游客响应尚未返回，标题立即重置
    guestLiveMode = 'pending'
    await session.logout()
    await flushMicrotasks()
    expect(fakeDoc.title).toBe(DEFAULT_DOCUMENT_TITLE)
    expect(fakeDoc.title).not.toContain('Hidden Beta')
    expect(fakeDoc.title).not.toContain('Example Status Auth')

    // 场景 2：重新登录后会话过期（401）且游客请求失败，标题同样立即重置
    await session.login({ username: 'admin', password: 'secret' })
    await flushMicrotasks()
    expect(fakeDoc.title).toBe('Hidden Beta - Example Status Auth')

    guestLiveMode = 'error'
    await vi.advanceTimersByTimeAsync(3_500)
    await flushMicrotasks()
    expect(session.isAuthenticated).toBe(false)
    expect(fakeDoc.title).toBe(DEFAULT_DOCUMENT_TITLE)
    expect(fakeDoc.title).not.toContain('Hidden Beta')
    expect(fakeDoc.title).not.toContain('Example Status Auth')

    app.unmount()
  })

  test('首页进入登录页再返回后，前台自定义脚本只执行一次', async () => {
    vi.useFakeTimers()

    const recordExecution = vi.fn()
    const appendScript = vi.fn((script: { textContent: string }) => {
      runInNewContext(script.textContent, { recordExecution })
    })
    vi.stubGlobal('document', {
      hidden: false,
      head: {
        querySelector: () => null,
        appendChild: () => undefined,
      },
      body: { appendChild: appendScript },
      createElement(tag: string) {
        if (tag !== 'template') return { nodeType: 1, tagName: tag.toUpperCase(), textContent: '' }
        const childNodes: unknown[] = []
        const fragment = {
          childNodes,
          querySelectorAll: () => childNodes,
          replaceChild: (script: unknown) => { childNodes[0] = script },
        }
        return {
          content: fragment,
          set innerHTML(html: string) {
            childNodes.push({
              attributes: [],
              textContent: html.slice('<script>'.length, -'</script>'.length),
              parentNode: fragment,
            })
          },
        }
      },
      addEventListener: () => undefined,
      removeEventListener: () => undefined,
    })
    vi.stubGlobal('localStorage', createMemoryStorage())

    const fetchMeta = vi.fn()
      .mockResolvedValueOnce(jsonResponse(makePublicMeta({ customCode: '<script>recordExecution(1)</script>' })))
      .mockResolvedValueOnce(jsonResponse(makePublicMeta({ customCode: '<script>recordExecution(2)</script>' })))
    vi.stubGlobal('fetch', vi.fn<typeof fetch>(async (input) => {
      if (input === '/data/v1/live.json') {
        return jsonResponse({ v: 1, seq: 1, at: 1, meta: 'custom_code', online: 1, nodes: [makeLiveRow(1, 1, 10)] })
      }
      if (input === '/data/v1/meta/custom_code.json') return fetchMeta()
      return jsonResponse({}, 401)
    }))

    const page = defineComponent({ render: () => null })
    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/', component: PublicLayout, children: [{ path: '', name: 'home', component: page }] },
        { path: '/login', name: 'login', component: page },
      ],
    })
    await router.push('/')
    const pinia = createPinia()
    await useSessionStore(pinia).ensureInitialized()
    const app = createTestRenderer().createApp(defineComponent({
      render: () => router.currentRoute.value.name === 'home' ? h(PublicLayout) : h(page),
    }))
    app.provide(ssrContextKey, { modules: new Set() })
    app.use(pinia)
    app.use(router)
    app.mount(createNode())

    try {
      await flushMicrotasks()
      expect(recordExecution).toHaveBeenCalledExactlyOnceWith(1)

      await router.push('/login')
      await flushMicrotasks()
      await router.push('/')
      await flushMicrotasks()

      expect(fetchMeta).toHaveBeenCalledTimes(2)
      expect(appendScript).toHaveBeenCalledTimes(1)
      expect(recordExecution).toHaveBeenCalledExactlyOnceWith(1)
    } finally {
      app.unmount()
    }
  })

  test('站点图标：写入本项目自有 SVG 图标', () => {
    const appended: Array<{ rel: string; type: string; href: string }> = []
    const fakeDoc = {
      head: {
        querySelector: () => null,
        appendChild: (node: { rel: string; type: string; href: string }) => {
          appended.push(node)
          return node
        },
      },
      createElement: () => ({ rel: '', type: '', href: '' }),
    } as unknown as Document

    applyFavicon(fakeDoc)
    expect(appended).toHaveLength(1)
    expect(appended[0]?.rel).toBe('icon')
    expect(appended[0]?.type).toBe('image/svg+xml')
    expect(appended[0]?.href).toBe(DEFAULT_FAVICON_DATA_URL)
  })

  test('站点语言：浏览器保存的选择优先，未保存时采用元数据站点语言', () => {
    vi.stubGlobal('localStorage', createMemoryStorage())
    applySiteLanguage('en')
    expect(locale.value).toBe('en')

    setLocale('zh-CN')
    applySiteLanguage('en')
    expect(locale.value).toBe('zh-CN')
  })

  test('自定义代码：style 插入 head，script 重建可执行节点插入 body', () => {
    const headNodes: unknown[] = []
    const bodyNodes: unknown[] = []

    const styleNode = { nodeType: 1, tagName: 'STYLE', textContent: '.a{color:red}' }
    const oldScript = {
      nodeType: 1,
      tagName: 'SCRIPT',
      attributes: [{ name: 'type', value: 'text/javascript' }],
      textContent: 'window.__pkCustom = 1',
      parentNode: null as { replaceChild: (n: unknown, o: unknown) => void } | null,
    }
    const childList: unknown[] = [styleNode, oldScript]
    const fragment = {
      childNodes: childList,
      querySelectorAll: (selector: string) => (selector === 'script' ? [oldScript] : []),
      replaceChild: (next: unknown, prev: unknown) => {
        const idx = childList.indexOf(prev)
        if (idx >= 0) childList[idx] = next
      },
    }
    oldScript.parentNode = fragment

    const createdScripts: Array<{ attrs: Record<string, string>; textContent: string | null }> = []

    const fakeDoc = {
      head: {
        appendChild: (node: unknown) => {
          headNodes.push(node)
          return node
        },
      },
      body: {
        appendChild: (node: unknown) => {
          bodyNodes.push(node)
          return node
        },
      },
      createElement: (tag: string) => {
        if (tag === 'template') {
          return { innerHTML: '', content: fragment }
        }
        const script = {
          nodeType: 1,
          tagName: 'SCRIPT',
          attrs: {} as Record<string, string>,
          textContent: null as string | null,
          setAttribute(name: string, value: string) {
            this.attrs[name] = value
          },
        }
        createdScripts.push(script)
        return script
      },
    } as unknown as Document

    injectCustomCode(' \n ', fakeDoc)
    expect(headNodes).toHaveLength(0)
    expect(bodyNodes).toHaveLength(0)

    injectCustomCode('<style>.a{color:red}</style><script type="text/javascript">window.__pkCustom = 1</script>', fakeDoc)

    expect(headNodes).toEqual([styleNode])
    expect(createdScripts).toHaveLength(1)
    expect(createdScripts[0]?.attrs.type).toBe('text/javascript')
    expect(createdScripts[0]?.textContent).toBe('window.__pkCustom = 1')
    expect(bodyNodes).toEqual([createdScripts[0]])
  })
})
