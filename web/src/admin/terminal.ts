import { ref, type Ref } from 'vue'
import { isApiError, type HttpClient } from '../shared'
import { formatApiError } from './errors'

export const WS_CONNECTING = 0
export const WS_OPEN = 1
export const WS_CLOSING = 2
export const WS_CLOSED = 3

/** 上传二进制帧最大长度：1 MiB（docs/api.md API39） */
export const FILE_CHUNK_SIZE = 1024 * 1024
/** 发送缓冲区高水位阈值：4 MiB */
export const DEFAULT_MAX_BUFFERED_AMOUNT = 4 * 1024 * 1024
export const DEFAULT_BACKPRESSURE_POLL_MS = 16

export interface TerminalServerInfo {
  id: number
  name: string
  online: boolean
  /** 节点最后一次上报前为 null（未知，与不支持同样不可用） */
  supports_terminal: boolean | null
}

export interface SessionIdResponse {
  session_id: string
}

export interface FileEntry {
  name: string
  type: 'dir' | 'file'
}

export interface FileTransferState {
  kind: 'upload' | 'download'
  name: string
  loaded: number
  total: number
}

export type TerminalStatus =
  | 'idle'
  | 'connecting'
  | 'connected'
  | 'incompatible'
  | 'offline'
  | 'error'
  | 'disconnected'

export type FileSessionStatus =
  | 'idle'
  | 'connecting'
  | 'connected'
  | 'offline'
  | 'error'
  | 'disconnected'

export interface WebSocketLike {
  readonly readyState: number
  readonly bufferedAmount: number
  binaryType: BinaryType
  onopen: ((event: Event) => void) | null
  onmessage: ((event: MessageEvent) => void) | null
  onerror: ((event: Event) => void) | null
  onclose: ((event: CloseEvent) => void) | null
  send(data: string | ArrayBuffer | ArrayBufferView | Blob): void
  close(code?: number, reason?: string): void
}

export type WebSocketFactory = (url: string) => WebSocketLike

export class FileOperationError extends Error {
  readonly code: 'REMOTE_ERROR' | 'DISCONNECTED' | 'BUSY' | 'INVALID_FRAME'
  readonly detail: string

  constructor(
    code: 'REMOTE_ERROR' | 'DISCONNECTED' | 'BUSY' | 'INVALID_FRAME',
    detail: string,
  ) {
    super(detail || code)
    this.name = 'FileOperationError'
    this.code = code
    this.detail = detail
  }
}

export function buildWebSocketUrl(
  path: string,
  loc: Pick<Location, 'protocol' | 'host'> = window.location,
): string {
  const protocol = loc.protocol === 'https:' ? 'wss:' : 'ws:'
  const normalizedPath = path.startsWith('/') ? path : `/${path}`
  return `${protocol}//${loc.host}${normalizedPath}`
}

export function parseServerId(raw: unknown): number | null {
  const text = Array.isArray(raw) ? raw[0] : raw
  if (typeof text !== 'string' || !/^\d+$/.test(text)) {
    return null
  }
  const value = Number(text)
  if (!Number.isSafeInteger(value) || value <= 0) {
    return null
  }
  return value
}

export async function fetchTerminalServer(
  http: HttpClient,
  serverId: number,
  signal?: AbortSignal,
): Promise<TerminalServerInfo | null> {
  const list = await http.get<TerminalServerInfo[]>('/api/v1/servers', { signal })
  return list.find((item) => item.id === serverId) ?? null
}

/** API36 创建终端会话 */
export async function createTerminalSession(
  http: HttpClient,
  serverId: number,
  cols: number,
  rows: number,
  signal?: AbortSignal,
): Promise<SessionIdResponse> {
  const safeCols = Math.max(1, Math.floor(cols))
  const safeRows = Math.max(1, Math.floor(rows))
  return http.post<SessionIdResponse>(
    `/api/v1/servers/${serverId}/terminal`,
    { cols: safeCols, rows: safeRows },
    { signal },
  )
}

/** API38 创建文件会话 */
export async function createFileSession(
  http: HttpClient,
  serverId: number,
  signal?: AbortSignal,
): Promise<SessionIdResponse> {
  return http.post<SessionIdResponse>(
    `/api/v1/servers/${serverId}/files`,
    undefined,
    { signal },
  )
}

export function normalizeFilePath(raw: string): string {
  const trimmed = raw.trim().replace(/\\/g, '/')
  if (!trimmed) {
    return '/'
  }
  const driveMatch = /^([A-Za-z]:)(?:\/(.*))?$/.exec(trimmed)
  if (driveMatch) {
    const drive = driveMatch[1]
    const rest = (driveMatch[2] ?? '').replace(/\/+/g, '/').replace(/\/$/, '')
    return rest ? `${drive}/${rest}` : `${drive}/`
  }
  const collapsed = trimmed.replace(/\/+/g, '/')
  if (collapsed === '/') {
    return '/'
  }
  return collapsed.endsWith('/') ? collapsed.slice(0, -1) : collapsed
}

export function isRootFilePath(path: string): boolean {
  const normalized = normalizeFilePath(path)
  return normalized === '/' || /^[A-Za-z]:\/$/.test(normalized)
}

export function joinFilePath(dir: string, name: string): string {
  const normalizedDir = normalizeFilePath(dir)
  const cleanName = name.replace(/^\/+/, '')
  if (normalizedDir.endsWith('/')) {
    return `${normalizedDir}${cleanName}`
  }
  return `${normalizedDir}/${cleanName}`
}

export function getParentFilePath(path: string): string {
  const normalized = normalizeFilePath(path)
  if (isRootFilePath(normalized)) {
    return normalized
  }
  const lastSlash = normalized.lastIndexOf('/')
  if (lastSlash <= 0) {
    return '/'
  }
  const parent = normalized.slice(0, lastSlash)
  if (/^[A-Za-z]:$/.test(parent)) {
    return `${parent}/`
  }
  return parent
}

export function sortFileEntries(entries: FileEntry[]): FileEntry[] {
  return [...entries].sort((a, b) => {
    if (a.type !== b.type) {
      return a.type === 'dir' ? -1 : 1
    }
    return a.name.localeCompare(b.name)
  })
}

export function formatTransferBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return '0 B'
  }
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB']
  let value = bytes
  let index = 0
  while (value >= 1024 && index < units.length - 1) {
    value /= 1024
    index += 1
  }
  return index === 0 ? `${Math.round(value)} ${units[index]}` : `${value.toFixed(2)} ${units[index]}`
}

function defaultWebSocketFactory(url: string): WebSocketLike {
  return new WebSocket(url)
}

function defaultSaveBlob(blob: Blob, filename: string): void {
  const url = URL.createObjectURL(blob)
  const link = document.createElement('a')
  link.href = url
  link.download = filename
  link.style.display = 'none'
  document.body.appendChild(link)
  link.click()
  link.remove()
  setTimeout(() => {
    URL.revokeObjectURL(url)
  }, 1000)
}

function isAbortError(error: unknown): boolean {
  return error instanceof DOMException && error.name === 'AbortError'
}

export interface TerminalControllerOptions {
  http: HttpClient
  onOutput: (data: Uint8Array | string) => void
  createWebSocket?: WebSocketFactory
  getLocation?: () => Pick<Location, 'protocol' | 'host'>
}

export interface TerminalController {
  status: Ref<TerminalStatus>
  errorMessage: Ref<string>
  connect(server: TerminalServerInfo, dims: { cols: number; rows: number }): Promise<boolean>
  sendInput(data: string | Uint8Array): void
  sendResize(cols: number, rows: number): void
  disconnect(): void
  destroy(): void
}

export function createTerminalController(options: TerminalControllerOptions): TerminalController {
  const status = ref<TerminalStatus>('idle')
  const errorMessage = ref('')
  const createWs = options.createWebSocket ?? defaultWebSocketFactory
  const getLocation = options.getLocation ?? (() => window.location)
  const encoder = new TextEncoder()

  let activeWs: WebSocketLike | null = null
  let abortController: AbortController | null = null
  let destroyed = false
  let pendingCols = 80
  let pendingRows = 24
  let sentCols = 0
  let sentRows = 0

  function closeActiveSocket() {
    if (!activeWs) return
    const ws = activeWs
    activeWs = null
    ws.onopen = null
    ws.onmessage = null
    ws.onerror = null
    ws.onclose = null
    if (ws.readyState === WS_CONNECTING || ws.readyState === WS_OPEN) {
      ws.close()
    }
  }

  function abortPendingRequest() {
    if (!abortController) return
    abortController.abort()
    abortController = null
  }

  function sendResizeFrame(ws: WebSocketLike, cols: number, rows: number) {
    if (ws.readyState !== WS_OPEN) return
    const safeCols = Math.max(1, Math.floor(cols))
    const safeRows = Math.max(1, Math.floor(rows))
    if (safeCols === sentCols && safeRows === sentRows) return
    sentCols = safeCols
    sentRows = safeRows
    ws.send(JSON.stringify({ type: 'resize', cols: safeCols, rows: safeRows }))
  }

  async function connect(
    server: TerminalServerInfo,
    dims: { cols: number; rows: number },
  ): Promise<boolean> {
    if (destroyed) return false
    abortPendingRequest()
    closeActiveSocket()
    errorMessage.value = ''

    if (server.supports_terminal !== true) {
      status.value = 'incompatible'
      return false
    }

    if (!server.online) {
      status.value = 'offline'
      return false
    }

    pendingCols = Math.max(1, Math.floor(dims.cols || 80))
    pendingRows = Math.max(1, Math.floor(dims.rows || 24))
    sentCols = pendingCols
    sentRows = pendingRows
    status.value = 'connecting'

    const controller = new AbortController()
    abortController = controller

    let sessionId: string
    try {
      const response = await createTerminalSession(
        options.http,
        server.id,
        pendingCols,
        pendingRows,
        controller.signal,
      )
      if (destroyed || controller.signal.aborted) return false
      sessionId = response.session_id
    } catch (error) {
      if (destroyed || controller.signal.aborted || isAbortError(error)) {
        return false
      }
      if (isApiError(error) && error.code === 'NODE_OFFLINE') {
        status.value = 'offline'
        return false
      }
      status.value = 'error'
      errorMessage.value = formatApiError(error).message
      return false
    } finally {
      if (abortController === controller) {
        abortController = null
      }
    }

    const wsUrl = buildWebSocketUrl(
      `/api/v1/terminal/${encodeURIComponent(sessionId)}/ws`,
      getLocation(),
    )
    const ws = createWs(wsUrl)
    ws.binaryType = 'arraybuffer'
    activeWs = ws

    ws.onopen = () => {
      if (destroyed || activeWs !== ws) return
      status.value = 'connected'
      sendResizeFrame(ws, pendingCols, pendingRows)
    }

    ws.onmessage = (event: MessageEvent) => {
      if (destroyed || activeWs !== ws) return
      const payload = event.data
      if (payload instanceof ArrayBuffer) {
        options.onOutput(new Uint8Array(payload))
        return
      }
      if (ArrayBuffer.isView(payload)) {
        options.onOutput(new Uint8Array(payload.buffer, payload.byteOffset, payload.byteLength))
        return
      }
      if (typeof Blob !== 'undefined' && payload instanceof Blob) {
        void payload.arrayBuffer().then((buffer) => {
          if (destroyed || activeWs !== ws) return
          options.onOutput(new Uint8Array(buffer))
        })
        return
      }
      if (typeof payload === 'string') {
        options.onOutput(payload)
      }
    }

    ws.onerror = () => {
      if (destroyed || activeWs !== ws) return
      closeActiveSocket()
      status.value = 'disconnected'
    }

    ws.onclose = () => {
      if (destroyed || activeWs !== ws) return
      closeActiveSocket()
      status.value = 'disconnected'
    }

    return true
  }

  function sendInput(data: string | Uint8Array): void {
    if (destroyed || !activeWs || activeWs.readyState !== WS_OPEN) return
    const bytes = typeof data === 'string' ? encoder.encode(data) : data
    activeWs.send(bytes)
  }

  function sendResize(cols: number, rows: number): void {
    if (destroyed) return
    pendingCols = Math.max(1, Math.floor(cols))
    pendingRows = Math.max(1, Math.floor(rows))
    if (activeWs && activeWs.readyState === WS_OPEN) {
      sendResizeFrame(activeWs, pendingCols, pendingRows)
    }
  }

  function disconnect(): void {
    abortPendingRequest()
    closeActiveSocket()
    if (status.value === 'connected' || status.value === 'connecting') {
      status.value = 'disconnected'
    }
  }

  function destroy(): void {
    destroyed = true
    abortPendingRequest()
    closeActiveSocket()
  }

  return {
    status,
    errorMessage,
    connect,
    sendInput,
    sendResize,
    disconnect,
    destroy,
  }
}

interface ListFrame {
  type: 'list'
  path: string
  entries: FileEntry[]
}

interface DownloadBeginFrame {
  type: 'download_begin'
  size: number
}

interface DoneFrame {
  type: 'done'
}

interface ErrorFrame {
  type: 'error'
  detail?: string
}

type FileControlFrame = ListFrame | DownloadBeginFrame | DoneFrame | ErrorFrame

interface ActiveFileOperation {
  kind: 'list' | 'download' | 'upload'
  cancelled: boolean
  wakeWaiters: () => void
  handleText: (frame: FileControlFrame) => void
  handleBinary: (chunk: Uint8Array) => void
  handleDisconnect: () => void
}

export interface FileSessionControllerOptions {
  http: HttpClient
  createWebSocket?: WebSocketFactory
  getLocation?: () => Pick<Location, 'protocol' | 'host'>
  saveBlob?: (blob: Blob, filename: string) => void
  chunkSize?: number
  maxBufferedAmount?: number
  backpressurePollMs?: number
}

export interface FileSessionController {
  status: Ref<FileSessionStatus>
  errorMessage: Ref<string>
  currentPath: Ref<string>
  entries: Ref<FileEntry[]>
  busy: Ref<boolean>
  transfer: Ref<FileTransferState | null>
  connect(server: TerminalServerInfo, initialPath?: string): Promise<boolean>
  list(path: string): Promise<FileEntry[]>
  download(path: string, filename: string): Promise<Blob>
  upload(file: File | Blob, dirPath: string, filename?: string): Promise<void>
  disconnect(): void
  destroy(): void
}

export function createFileSessionController(
  options: FileSessionControllerOptions,
): FileSessionController {
  const status = ref<FileSessionStatus>('idle')
  const errorMessage = ref('')
  const currentPath = ref('/')
  const entries = ref<FileEntry[]>([])
  const busy = ref(false)
  const transfer = ref<FileTransferState | null>(null)

  const createWs = options.createWebSocket ?? defaultWebSocketFactory
  const getLocation = options.getLocation ?? (() => window.location)
  const saveBlob = options.saveBlob ?? defaultSaveBlob
  const chunkSize = Math.min(FILE_CHUNK_SIZE, Math.max(1, options.chunkSize ?? FILE_CHUNK_SIZE))
  const maxBufferedAmount = Math.max(0, options.maxBufferedAmount ?? DEFAULT_MAX_BUFFERED_AMOUNT)
  const backpressurePollMs = Math.max(1, options.backpressurePollMs ?? DEFAULT_BACKPRESSURE_POLL_MS)

  let activeWs: WebSocketLike | null = null
  let abortController: AbortController | null = null
  let activeOp: ActiveFileOperation | null = null
  let destroyed = false

  function clearOperation(op: ActiveFileOperation) {
    if (activeOp === op) {
      activeOp = null
      busy.value = false
      transfer.value = null
    }
  }

  function abortActiveOperationForDisconnect() {
    if (!activeOp) return
    const op = activeOp
    op.cancelled = true
    op.wakeWaiters()
    clearOperation(op)
    op.handleDisconnect()
  }

  function closeActiveSocket() {
    if (!activeWs) return
    const ws = activeWs
    activeWs = null
    ws.onopen = null
    ws.onmessage = null
    ws.onerror = null
    ws.onclose = null
    if (ws.readyState === WS_CONNECTING || ws.readyState === WS_OPEN) {
      ws.close()
    }
  }

  function abortPendingRequest() {
    if (!abortController) return
    abortController.abort()
    abortController = null
  }

  function parseControlFrame(raw: string): FileControlFrame | null {
    try {
      const parsed = JSON.parse(raw) as Record<string, unknown>
      if (!parsed || typeof parsed !== 'object' || typeof parsed.type !== 'string') {
        return null
      }
      if (parsed.type === 'list' && typeof parsed.path === 'string' && Array.isArray(parsed.entries)) {
        const listEntries: FileEntry[] = parsed.entries
          .filter(
            (item): item is FileEntry =>
              Boolean(item) &&
              typeof item === 'object' &&
              typeof (item as FileEntry).name === 'string' &&
              ((item as FileEntry).type === 'dir' || (item as FileEntry).type === 'file'),
          )
          .map((item) => ({ name: item.name, type: item.type }))
        return { type: 'list', path: parsed.path, entries: listEntries }
      }
      if (parsed.type === 'download_begin' && typeof parsed.size === 'number') {
        return { type: 'download_begin', size: parsed.size }
      }
      if (parsed.type === 'done') {
        return { type: 'done' }
      }
      if (parsed.type === 'error') {
        return {
          type: 'error',
          detail: typeof parsed.detail === 'string' ? parsed.detail : '',
        }
      }
      return null
    } catch {
      return null
    }
  }

  function handleIncomingMessage(ws: WebSocketLike, event: MessageEvent) {
    if (destroyed || activeWs !== ws || !activeOp) return
    const payload = event.data
    if (typeof payload === 'string') {
      const frame = parseControlFrame(payload)
      if (!frame) return
      activeOp.handleText(frame)
      return
    }
    if (payload instanceof ArrayBuffer) {
      activeOp.handleBinary(new Uint8Array(payload))
      return
    }
    if (ArrayBuffer.isView(payload)) {
      activeOp.handleBinary(new Uint8Array(payload.buffer, payload.byteOffset, payload.byteLength))
      return
    }
    if (typeof Blob !== 'undefined' && payload instanceof Blob) {
      const op = activeOp
      void payload.arrayBuffer().then((buffer) => {
        if (destroyed || activeWs !== ws || activeOp !== op || op.cancelled) return
        op.handleBinary(new Uint8Array(buffer))
      })
    }
  }

  async function connect(server: TerminalServerInfo, initialPath = '/'): Promise<boolean> {
    if (destroyed) return false
    abortPendingRequest()
    abortActiveOperationForDisconnect()
    closeActiveSocket()
    errorMessage.value = ''

    if (!server.online) {
      status.value = 'offline'
      return false
    }

    status.value = 'connecting'
    const controller = new AbortController()
    abortController = controller

    let sessionId: string
    try {
      const response = await createFileSession(options.http, server.id, controller.signal)
      if (destroyed || controller.signal.aborted) return false
      sessionId = response.session_id
    } catch (error) {
      if (destroyed || controller.signal.aborted || isAbortError(error)) {
        return false
      }
      if (isApiError(error) && error.code === 'NODE_OFFLINE') {
        status.value = 'offline'
        return false
      }
      status.value = 'error'
      errorMessage.value = formatApiError(error).message
      return false
    } finally {
      if (abortController === controller) {
        abortController = null
      }
    }

    const wsUrl = buildWebSocketUrl(
      `/api/v1/files/${encodeURIComponent(sessionId)}/ws`,
      getLocation(),
    )
    const ws = createWs(wsUrl)
    ws.binaryType = 'arraybuffer'
    activeWs = ws

    const opened = await new Promise<boolean>((resolve) => {
      let settled = false
      const settle = (value: boolean) => {
        if (settled) return
        settled = true
        resolve(value)
      }

      ws.onopen = () => {
        if (destroyed || activeWs !== ws) {
          settle(false)
          return
        }
        status.value = 'connected'
        settle(true)
      }

      ws.onmessage = (event: MessageEvent) => {
        handleIncomingMessage(ws, event)
      }

      ws.onerror = () => {
        if (destroyed || activeWs !== ws) {
          settle(false)
          return
        }
        closeActiveSocket()
        abortActiveOperationForDisconnect()
        status.value = 'disconnected'
        settle(false)
      }

      ws.onclose = () => {
        if (destroyed || activeWs !== ws) {
          settle(false)
          return
        }
        closeActiveSocket()
        abortActiveOperationForDisconnect()
        status.value = 'disconnected'
        settle(false)
      }
    })

    if (!opened || destroyed || activeWs !== ws) {
      return false
    }

    try {
      await list(initialPath)
      return true
    } catch {
      return activeWs === ws && ws.readyState === WS_OPEN
    }
  }

  function ensureReadyForOp(): WebSocketLike {
    if (destroyed || !activeWs || activeWs.readyState !== WS_OPEN || status.value !== 'connected') {
      throw new FileOperationError('DISCONNECTED', 'File session is not connected')
    }
    if (activeOp) {
      throw new FileOperationError('BUSY', 'Another operation is in progress')
    }
    return activeWs
  }

  function list(path: string): Promise<FileEntry[]> {
    const ws = ensureReadyForOp()
    const targetPath = normalizeFilePath(path)

    return new Promise<FileEntry[]>((resolve, reject) => {
      const op: ActiveFileOperation = {
        kind: 'list',
        cancelled: false,
        wakeWaiters: () => {},
        handleText(frame) {
          if (frame.type === 'list') {
            clearOperation(op)
            currentPath.value = frame.path
            const sorted = sortFileEntries(frame.entries)
            entries.value = sorted
            resolve(sorted)
            return
          }
          if (frame.type === 'error') {
            clearOperation(op)
            reject(new FileOperationError('REMOTE_ERROR', frame.detail ?? ''))
          }
        },
        handleBinary() {},
        handleDisconnect() {
          reject(new FileOperationError('DISCONNECTED', 'File session disconnected'))
        },
      }

      activeOp = op
      busy.value = true
      ws.send(JSON.stringify({ op: 'list', path: targetPath }))
    })
  }

  function download(path: string, filename: string): Promise<Blob> {
    const ws = ensureReadyForOp()
    const targetPath = normalizeFilePath(path)

    return new Promise<Blob>((resolve, reject) => {
      const chunks: Uint8Array<ArrayBuffer>[] = []
      let loaded = 0
      let total = 0

      const op: ActiveFileOperation = {
        kind: 'download',
        cancelled: false,
        wakeWaiters: () => {},
        handleText(frame) {
          if (frame.type === 'download_begin') {
            total = Math.max(0, frame.size)
            transfer.value = {
              kind: 'download',
              name: filename,
              loaded,
              total,
            }
            return
          }
          if (frame.type === 'done') {
            const blob = new Blob(chunks, { type: 'application/octet-stream' })
            chunks.length = 0
            clearOperation(op)
            saveBlob(blob, filename)
            resolve(blob)
            return
          }
          if (frame.type === 'error') {
            chunks.length = 0
            clearOperation(op)
            reject(new FileOperationError('REMOTE_ERROR', frame.detail ?? ''))
          }
        },
        handleBinary(chunk) {
          if (op.cancelled) return
          const copy = new Uint8Array(new ArrayBuffer(chunk.byteLength))
          copy.set(chunk)
          chunks.push(copy)
          loaded += copy.byteLength
          transfer.value = {
            kind: 'download',
            name: filename,
            loaded,
            total,
          }
        },
        handleDisconnect() {
          chunks.length = 0
          reject(new FileOperationError('DISCONNECTED', 'File session disconnected'))
        },
      }

      activeOp = op
      busy.value = true
      transfer.value = {
        kind: 'download',
        name: filename,
        loaded: 0,
        total: 0,
      }
      ws.send(JSON.stringify({ op: 'download', path: targetPath }))
    })
  }

  function upload(file: File | Blob, dirPath: string, filename?: string): Promise<void> {
    const ws = ensureReadyForOp()
    const resolvedName = filename || ('name' in file && file.name ? file.name : 'file')
    const targetPath = joinFilePath(dirPath, resolvedName)

    return new Promise<void>((resolve, reject) => {
      let wakeTimer: (() => void) | null = null

      const waitBackpressure = (): Promise<void> =>
        new Promise<void>((res) => {
          const timer = setTimeout(() => {
            wakeTimer = null
            res()
          }, backpressurePollMs)
          wakeTimer = () => {
            clearTimeout(timer)
            wakeTimer = null
            res()
          }
        })

      const op: ActiveFileOperation = {
        kind: 'upload',
        cancelled: false,
        wakeWaiters() {
          wakeTimer?.()
        },
        handleText(frame) {
          if (frame.type === 'done') {
            op.cancelled = true
            op.wakeWaiters()
            clearOperation(op)
            resolve()
            return
          }
          if (frame.type === 'error') {
            op.cancelled = true
            op.wakeWaiters()
            clearOperation(op)
            reject(new FileOperationError('REMOTE_ERROR', frame.detail ?? ''))
          }
        },
        handleBinary() {},
        handleDisconnect() {
          reject(new FileOperationError('DISCONNECTED', 'File session disconnected'))
        },
      }

      activeOp = op
      busy.value = true
      transfer.value = {
        kind: 'upload',
        name: resolvedName,
        loaded: 0,
        total: file.size,
      }

      ws.send(JSON.stringify({ op: 'upload', path: targetPath, size: file.size }))

      if (file.size === 0) {
        return
      }

      void (async () => {
        let offset = 0
        while (offset < file.size) {
          if (op.cancelled || destroyed || activeWs !== ws || ws.readyState !== WS_OPEN) {
            return
          }
          while (ws.bufferedAmount > maxBufferedAmount) {
            await waitBackpressure()
            if (op.cancelled || destroyed || activeWs !== ws || ws.readyState !== WS_OPEN) {
              return
            }
          }
          const end = Math.min(offset + chunkSize, file.size)
          const buffer = await file.slice(offset, end).arrayBuffer()
          if (op.cancelled || destroyed || activeWs !== ws || ws.readyState !== WS_OPEN) {
            return
          }
          ws.send(buffer)
          offset = end
          if (activeOp === op) {
            transfer.value = {
              kind: 'upload',
              name: resolvedName,
              loaded: offset,
              total: file.size,
            }
          }
        }
      })()
    })
  }

  function disconnect(): void {
    abortPendingRequest()
    abortActiveOperationForDisconnect()
    closeActiveSocket()
    if (status.value === 'connected' || status.value === 'connecting') {
      status.value = 'disconnected'
    }
  }

  function destroy(): void {
    destroyed = true
    abortPendingRequest()
    abortActiveOperationForDisconnect()
    closeActiveSocket()
  }

  return {
    status,
    errorMessage,
    currentPath,
    entries,
    busy,
    transfer,
    connect,
    list,
    download,
    upload,
    disconnect,
    destroy,
  }
}
