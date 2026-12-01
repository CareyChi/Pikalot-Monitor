import { createMemoryHistory } from 'vue-router'
import { describe, expect, test, vi } from 'vitest'
import { i18n } from '../i18n'
import { ApiError, createAppRouter, type HttpClient } from '../shared'
import {
  buildWebSocketUrl,
  createFileSessionController,
  createTerminalController,
  FILE_CHUNK_SIZE,
  FileOperationError,
  getParentFilePath,
  joinFilePath,
  normalizeFilePath,
  WS_CLOSED,
  WS_CONNECTING,
  WS_OPEN,
  type TerminalServerInfo,
  type WebSocketLike,
} from './terminal'

class MockWebSocket implements WebSocketLike {
  readonly url: string
  readyState: number = WS_CONNECTING
  bufferedAmount = 0
  binaryType: BinaryType = 'blob'
  onopen: ((event: Event) => void) | null = null
  onmessage: ((event: MessageEvent) => void) | null = null
  onerror: ((event: Event) => void) | null = null
  onclose: ((event: CloseEvent) => void) | null = null

  readonly sent: Array<string | ArrayBuffer | ArrayBufferView | Blob> = []
  closeCount = 0

  constructor(url: string) {
    this.url = url
  }

  send(data: string | ArrayBuffer | ArrayBufferView | Blob): void {
    this.sent.push(data)
  }

  close(): void {
    this.closeCount += 1
    this.readyState = WS_CLOSED
  }

  emitOpen(): void {
    this.readyState = WS_OPEN
    this.onopen?.(new Event('open'))
  }

  emitText(payload: unknown): void {
    const data = typeof payload === 'string' ? payload : JSON.stringify(payload)
    this.onmessage?.({ data } as MessageEvent)
  }

  emitBinary(bytes: Uint8Array): void {
    const copy = new Uint8Array(new ArrayBuffer(bytes.byteLength))
    copy.set(bytes)
    this.onmessage?.({ data: copy.buffer } as MessageEvent)
  }

  emitClose(): void {
    this.readyState = WS_CLOSED
    this.onclose?.({ code: 1006, reason: '' } as CloseEvent)
  }
}

function createMockHttp(overrides: Partial<Record<keyof HttpClient, unknown>> = {}): HttpClient {
  return {
    request: vi.fn(),
    get: vi.fn(),
    getRaw: vi.fn(),
    post: vi.fn(),
    put: vi.fn(),
    patch: vi.fn(),
    delete: vi.fn(),
    ...overrides,
  } as unknown as HttpClient
}

const sampleLinuxServer: TerminalServerInfo = {
  id: 42,
  name: 'demo-node-1',
  online: true,
  supports_terminal: true,
}

const sampleLegacyWindowsServer: TerminalServerInfo = {
  id: 43,
  name: 'demo-win-2016',
  online: true,
  supports_terminal: false,
}

const sampleOfflineServer: TerminalServerInfo = {
  id: 44,
  name: 'demo-offline',
  online: false,
  supports_terminal: true,
}

describe('路由与工具函数', () => {
  test('/admin/terminal/:serverId 仅管理员可访问且不套 AdminLayout', async () => {
    const guestRouter = createAppRouter({
      history: createMemoryHistory(),
      getSession: () => ({
        ensureInitialized: async () => null,
        isAuthenticated: false,
      }),
    })
    await guestRouter.push('/admin/terminal/42')
    await guestRouter.isReady()
    expect(guestRouter.currentRoute.value.name).toBe('login')
    expect(guestRouter.currentRoute.value.query.redirect).toBe('/admin/terminal/42')

    const adminRouter = createAppRouter({
      history: createMemoryHistory(),
      getSession: () => ({
        ensureInitialized: async () => null,
        isAuthenticated: true,
      }),
    })
    await adminRouter.push('/admin/terminal/42')
    await adminRouter.isReady()
    expect(adminRouter.currentRoute.value.name).toBe('admin-terminal')
    expect(adminRouter.currentRoute.value.matched).toHaveLength(1)
  })

  test('同源 WebSocket 地址与路径拼接规则', () => {
    expect(
      buildWebSocketUrl('/api/v1/terminal/abc/ws', {
        protocol: 'http:',
        host: 'panel.example.com:8008',
      }),
    ).toBe('ws://panel.example.com:8008/api/v1/terminal/abc/ws')
    expect(
      buildWebSocketUrl('/api/v1/files/xyz/ws', {
        protocol: 'https:',
        host: 'panel.example.com',
      }),
    ).toBe('wss://panel.example.com/api/v1/files/xyz/ws')

    expect(normalizeFilePath('  /var//log/  ')).toBe('/var/log')
    expect(normalizeFilePath('C:\\Users\\demo\\')).toBe('C:/Users/demo')
    expect(joinFilePath('/', 'etc')).toBe('/etc')
    expect(joinFilePath('/var/log', 'app.log')).toBe('/var/log/app.log')
    expect(getParentFilePath('/var/log')).toBe('/var')
    expect(getParentFilePath('/var')).toBe('/')
    expect(getParentFilePath('/')).toBe('/')
    expect(getParentFilePath('C:/Users')).toBe('C:/')
  })

  test('不兼容提示文案符合文档要求（中英文）', () => {
    expect(i18n.global.t('terminal.incompatible', {}, { locale: 'zh-CN' })).toBe(
      '此节点的操作系统不兼容远程终端',
    )
    expect(i18n.global.t('terminal.incompatible', {}, { locale: 'en' })).toBe(
      "This node's operating system is not compatible with remote terminal",
    )
    expect(i18n.global.t('terminal.offline', {}, { locale: 'zh-CN' })).toBe('服务器不在线')
  })
})

describe('终端会话控制器（API36 + API37）', () => {
  test('supports_terminal 为假时标记不兼容且不发起 API36 与 WebSocket', async () => {
    const post = vi.fn()
    const createWs = vi.fn()
    const ctrl = createTerminalController({
      http: createMockHttp({ post }),
      onOutput: vi.fn(),
      createWebSocket: createWs,
    })

    const ok = await ctrl.connect(sampleLegacyWindowsServer, { cols: 120, rows: 40 })
    expect(ok).toBe(false)
    expect(ctrl.status.value).toBe('incompatible')
    expect(post).not.toHaveBeenCalled()
    expect(createWs).not.toHaveBeenCalled()
  })

  test('节点离线时不发起会话；API36 返回错误与 UPSTREAM_FAILED detail 正确展示', async () => {
    const post = vi.fn()
    const ctrl = createTerminalController({
      http: createMockHttp({ post }),
      onOutput: vi.fn(),
    })

    const offlineOk = await ctrl.connect(sampleOfflineServer, { cols: 80, rows: 24 })
    expect(offlineOk).toBe(false)
    expect(ctrl.status.value).toBe('offline')
    expect(post).not.toHaveBeenCalled()

    post.mockRejectedValueOnce(
      new ApiError({
        status: 502,
        code: 'UPSTREAM_FAILED',
        message: 'upstream error',
        detail: 'pty open failed: EACCES',
      }),
    )
    const errOk = await ctrl.connect(sampleLinuxServer, { cols: 80, rows: 24 })
    expect(errOk).toBe(false)
    expect(ctrl.status.value).toBe('error')
    expect(ctrl.errorMessage.value).toContain('pty open failed: EACCES')

    post.mockRejectedValueOnce(
      new ApiError({
        status: 409,
        code: 'NODE_OFFLINE',
        message: 'offline',
      }),
    )
    await ctrl.connect(sampleLinuxServer, { cols: 80, rows: 24 })
    expect(ctrl.status.value).toBe('offline')
  })

  test('二进制帧收发、resize 帧、断开处理与卸载释放连接', async () => {
    const post = vi.fn(async () => ({ session_id: 'term-001' }))
    const sockets: MockWebSocket[] = []
    const outputs: Array<Uint8Array | string> = []

    const ctrl = createTerminalController({
      http: createMockHttp({ post }),
      onOutput: (data) => outputs.push(data),
      createWebSocket: (url) => {
        const ws = new MockWebSocket(url)
        sockets.push(ws)
        return ws
      },
      getLocation: () => ({ protocol: 'https:', host: 'panel.example.com' }),
    })

    const ok = await ctrl.connect(sampleLinuxServer, { cols: 100, rows: 30 })
    expect(ok).toBe(true)
    expect(post).toHaveBeenCalledWith(
      '/api/v1/servers/42/terminal',
      { cols: 100, rows: 30 },
      expect.any(Object),
    )
    expect(sockets).toHaveLength(1)
    const ws = sockets[0]!
    expect(ws.url).toBe('wss://panel.example.com/api/v1/terminal/term-001/ws')
    expect(ws.binaryType).toBe('arraybuffer')
    expect(ctrl.status.value).toBe('connecting')

    ws.emitOpen()
    expect(ctrl.status.value).toBe('connected')

    // 二进制输入输出
    ctrl.sendInput('ls -la\n')
    expect(ws.sent[0]).toBeInstanceOf(Uint8Array)
    expect(new TextDecoder().decode(ws.sent[0] as Uint8Array)).toBe('ls -la\n')

    ws.emitBinary(new TextEncoder().encode('hello\r\n'))
    expect(outputs).toHaveLength(1)
    expect(new TextDecoder().decode(outputs[0] as Uint8Array)).toBe('hello\r\n')

    // resize 文本帧
    ctrl.sendResize(132, 42)
    expect(ws.sent[1]).toBe(JSON.stringify({ type: 'resize', cols: 132, rows: 42 }))

    // 相同尺寸不重复发送
    ctrl.sendResize(132, 42)
    expect(ws.sent).toHaveLength(2)

    // 断开处理
    ws.emitClose()
    expect(ctrl.status.value).toBe('disconnected')

    // 重新连接后卸载销毁，确认关闭 WS
    await ctrl.connect(sampleLinuxServer, { cols: 132, rows: 42 })
    const ws2 = sockets[1]!
    ws2.emitOpen()
    expect(ctrl.status.value).toBe('connected')
    ctrl.destroy()
    expect(ws2.closeCount).toBe(1)
  })
})

describe('文件会话控制器（API38 + API39）', () => {
  async function setupConnectedFiles(options: {
    chunkSize?: number
    maxBufferedAmount?: number
    saveBlob?: (blob: Blob, filename: string) => void
  } = {}) {
    let seq = 0
    const post = vi.fn(async () => ({ session_id: `file-sess-${++seq}` }))
    const sockets: MockWebSocket[] = []

    const ctrl = createFileSessionController({
      http: createMockHttp({ post }),
      createWebSocket: (url) => {
        const ws = new MockWebSocket(url)
        sockets.push(ws)
        return ws
      },
      getLocation: () => ({ protocol: 'http:', host: 'panel.example.com:8008' }),
      saveBlob: options.saveBlob ?? vi.fn(),
      chunkSize: options.chunkSize,
      maxBufferedAmount: options.maxBufferedAmount,
      backpressurePollMs: 5,
    })

    const connectPromise = ctrl.connect(sampleLegacyWindowsServer, '/')
    await vi.waitFor(() => expect(sockets).toHaveLength(1))
    const ws = sockets[0]!
    ws.emitOpen()
    await vi.waitFor(() => expect(ws.sent).toHaveLength(1))
    expect(ws.sent[0]).toBe(JSON.stringify({ op: 'list', path: '/' }))

    ws.emitText({
      type: 'list',
      path: '/',
      entries: [
        { name: 'readme.txt', type: 'file' },
        { name: 'etc', type: 'dir' },
      ],
    })

    const ok = await connectPromise
    expect(ok).toBe(true)
    return { ctrl, ws, sockets, post }
  }

  test('打开默认列 /、目录排序、跳转路径且不支持终端的节点仍可用', async () => {
    const { ctrl, ws } = await setupConnectedFiles()
    expect(ctrl.status.value).toBe('connected')
    expect(ctrl.currentPath.value).toBe('/')
    // 目录排在文件之前
    expect(ctrl.entries.value).toEqual([
      { name: 'etc', type: 'dir' },
      { name: 'readme.txt', type: 'file' },
    ])

    // 跳转到 /var/log
    const listPromise = ctrl.list('/var/log/')
    expect(ws.sent[1]).toBe(JSON.stringify({ op: 'list', path: '/var/log' }))

    // 同一会话一次只执行一个操作
    expect(() => ctrl.list('/tmp')).toThrow(FileOperationError)

    ws.emitText({
      type: 'list',
      path: '/var/log',
      entries: [{ name: 'sys.log', type: 'file' }],
    })
    const entries = await listPromise
    expect(entries).toEqual([{ name: 'sys.log', type: 'file' }])
    expect(ctrl.currentPath.value).toBe('/var/log')
  })

  test('上传分块不超过 1 MiB、遵循 bufferedAmount 背压，并在 error 后停止发送且会话保持', async () => {
    const chunkSize = 4
    const { ctrl, ws } = await setupConnectedFiles({
      chunkSize,
      maxBufferedAmount: 4,
    })

    // 1. 正常分块上传 + bufferedAmount 背压
    const data = new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8, 9, 10])
    const file = new Blob([data])
    ws.bufferedAmount = 8 // 高于阈值，阻塞发送

    const uploadPromise = ctrl.upload(file, '/tmp', 'demo.bin')
    expect(ws.sent[1]).toBe(JSON.stringify({ op: 'upload', path: '/tmp/demo.bin', size: 10 }))

    // 背压期间不发送二进制帧
    await new Promise((r) => setTimeout(r, 20))
    expect(ws.sent).toHaveLength(2)

    // 释放缓冲区后分 3 块发送（4 + 4 + 2，每块 <= chunkSize <= 1 MiB）
    ws.bufferedAmount = 0
    await vi.waitFor(() => expect(ws.sent).toHaveLength(5))

    const chunk1 = new Uint8Array(ws.sent[2] as ArrayBuffer)
    const chunk2 = new Uint8Array(ws.sent[3] as ArrayBuffer)
    const chunk3 = new Uint8Array(ws.sent[4] as ArrayBuffer)
    expect(chunk1.byteLength).toBeLessThanOrEqual(FILE_CHUNK_SIZE)
    expect(Array.from(chunk1)).toEqual([1, 2, 3, 4])
    expect(Array.from(chunk2)).toEqual([5, 6, 7, 8])
    expect(Array.from(chunk3)).toEqual([9, 10])
    expect(ctrl.transfer.value).toEqual({
      kind: 'upload',
      name: 'demo.bin',
      loaded: 10,
      total: 10,
    })

    ws.emitText({ type: 'done' })
    await uploadPromise
    expect(ctrl.transfer.value).toBeNull()
    expect(ctrl.busy.value).toBe(false)

    // 2. 0 字节文件不发二进制帧，直接等 done
    const emptyUpload = ctrl.upload(new Blob([]), '/tmp', 'empty.txt')
    const sentBeforeEmpty = ws.sent.length
    expect(ws.sent[sentBeforeEmpty - 1]).toBe(
      JSON.stringify({ op: 'upload', path: '/tmp/empty.txt', size: 0 }),
    )
    await new Promise((r) => setTimeout(r, 15))
    expect(ws.sent).toHaveLength(sentBeforeEmpty)
    ws.emitText({ type: 'done' })
    await emptyUpload

    // 3. 传输中途收到 error：停止发送后续分块，会话保持可继续操作
    ws.bufferedAmount = 16 // 卡住等待，模拟中途出错
    const failUpload = ctrl.upload(new Blob([new Uint8Array(12)]), '/tmp', 'big.bin')
    const sentAtFailStart = ws.sent.length
    ws.emitText({ type: 'error', detail: 'disk full' })

    await expect(failUpload).rejects.toMatchObject({
      code: 'REMOTE_ERROR',
      detail: 'disk full',
    })
    ws.bufferedAmount = 0
    await new Promise((r) => setTimeout(r, 20))
    // 没有再发任何二进制帧
    expect(ws.sent).toHaveLength(sentAtFailStart)
    expect(ctrl.status.value).toBe('connected')
    expect(ctrl.busy.value).toBe(false)

    // 会话保持，可以继续 list
    const nextList = ctrl.list('/tmp')
    ws.emitText({ type: 'list', path: '/tmp', entries: [] })
    expect(await nextList).toEqual([])
  })

  test('下载按 download_begin.size 计进度并拼接 Blob 保存', async () => {
    const saved: Array<{ blob: Blob; filename: string }> = []
    const { ctrl, ws } = await setupConnectedFiles({
      saveBlob: (blob, filename) => saved.push({ blob, filename }),
    })

    const downloadPromise = ctrl.download('/var/log/app.log', 'app.log')
    expect(ws.sent[1]).toBe(JSON.stringify({ op: 'download', path: '/var/log/app.log' }))

    ws.emitText({ type: 'download_begin', size: 11 })
    expect(ctrl.transfer.value).toEqual({
      kind: 'download',
      name: 'app.log',
      loaded: 0,
      total: 11,
    })

    ws.emitBinary(new TextEncoder().encode('hello '))
    expect(ctrl.transfer.value).toEqual({
      kind: 'download',
      name: 'app.log',
      loaded: 6,
      total: 11,
    })

    ws.emitBinary(new TextEncoder().encode('world'))
    expect(ctrl.transfer.value).toEqual({
      kind: 'download',
      name: 'app.log',
      loaded: 11,
      total: 11,
    })

    ws.emitText({ type: 'done' })
    const blob = await downloadPromise
    expect(await blob.text()).toBe('hello world')
    expect(saved).toHaveLength(1)
    expect(saved[0]!.filename).toBe('app.log')
    expect(ctrl.transfer.value).toBeNull()
    expect(ctrl.busy.value).toBe(false)
  })

  test('连接断开结束进行中操作，支持重连新会话，销毁时释放连接', async () => {
    const { ctrl, ws, sockets } = await setupConnectedFiles()

    const pendingDownload = ctrl.download('/var/log/a.bin', 'a.bin')
    ws.emitText({ type: 'download_begin', size: 100 })
    ws.emitBinary(new Uint8Array([1, 2, 3]))
    ws.emitClose()

    await expect(pendingDownload).rejects.toMatchObject({
      code: 'DISCONNECTED',
    })
    expect(ctrl.status.value).toBe('disconnected')
    expect(ctrl.busy.value).toBe(false)
    expect(ctrl.transfer.value).toBeNull()

    // 重新建立会话
    const reconnectPromise = ctrl.connect(sampleLegacyWindowsServer, '/')
    await vi.waitFor(() => expect(sockets).toHaveLength(2))
    const ws2 = sockets[1]!
    ws2.emitOpen()
    await vi.waitFor(() => expect(ws2.sent).toHaveLength(1))
    ws2.emitText({ type: 'list', path: '/', entries: [] })
    expect(await reconnectPromise).toBe(true)
    expect(ctrl.status.value).toBe('connected')

    // 卸载销毁释放连接
    ctrl.destroy()
    expect(ws2.closeCount).toBe(1)
  })
})
