export interface PresenceReporterOptions {
  endpoint?: string
  intervalMs?: number
  fetchFn?: typeof fetch
  sendBeaconFn?: (url: string, data?: BodyInit | null) => boolean
}

export interface PresenceReporter {
  readonly pageId: string
  start(): void
  dispose(): void
}

const DEFAULT_ENDPOINT = '/api/v1/presence'
const DEFAULT_INTERVAL_MS = 30_000

/**
 * 使用 crypto.getRandomValues 生成 32 位十六进制页面 ID，仅保存在内存中。
 */
export function generatePageId(): string {
  const bytes = new Uint8Array(16)
  crypto.getRandomValues(bytes)
  return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('')
}

/**
 * 创建前台在线心跳上报器：启动时与每 30 秒上报一次，页面关闭时通过 sendBeacon 注销。
 */
export function createPresenceReporter(
  options: PresenceReporterOptions = {},
): PresenceReporter {
  const endpoint = options.endpoint ?? DEFAULT_ENDPOINT
  const intervalMs = options.intervalMs ?? DEFAULT_INTERVAL_MS
  const fetchFn = options.fetchFn ?? ((input: RequestInfo | URL, init?: RequestInit) => fetch(input, init))
  const sendBeaconFn =
    options.sendBeaconFn ??
    ((url: string, data?: BodyInit | null) =>
      typeof navigator !== 'undefined' && typeof navigator.sendBeacon === 'function'
        ? navigator.sendBeacon(url, data)
        : false)

  const pageId = generatePageId()
  let timerId: ReturnType<typeof setInterval> | null = null
  let started = false
  let left = false

  function sendHeartbeat(): void {
    void fetchFn(endpoint, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
      },
      body: JSON.stringify({ page_id: pageId }),
      credentials: 'same-origin',
    }).catch(() => {
      // 429 与网络错误均不重试、不提示，按原周期继续
    })
  }

  function sendLeave(): void {
    if (left) return
    left = true
    sendBeaconFn(endpoint, JSON.stringify({ page_id: pageId, leave: true }))
  }

  function onPageHide(): void {
    sendLeave()
  }

  function start(): void {
    if (started) return
    started = true
    left = false
    sendHeartbeat()
    timerId = setInterval(sendHeartbeat, intervalMs)
    if (typeof window !== 'undefined') {
      window.addEventListener('pagehide', onPageHide)
    }
  }

  function dispose(): void {
    if (!started) return
    started = false
    if (timerId !== null) {
      clearInterval(timerId)
      timerId = null
    }
    if (typeof window !== 'undefined') {
      window.removeEventListener('pagehide', onPageHide)
    }
  }

  return {
    pageId,
    start,
    dispose,
  }
}
