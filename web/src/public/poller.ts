/** 前台数据轮询器（data-delivery.md §2.5、D05） */

export const DEFAULT_POLL_INTERVAL_MS = 3_000
export const EXTENSION_POLL_INTERVAL_MS = 60_000
export const POLL_BACKOFF_DELAYS_MS = [3_000, 6_000, 12_000, 30_000] as const

export type PollResult = 'ok' | 'stale' | 'error' | 'aborted'

export interface VisibilitySource {
  readonly hidden: boolean
  addEventListener(type: 'visibilitychange', listener: () => void): void
  removeEventListener(type: 'visibilitychange', listener: () => void): void
}

export interface DataPollerOptions {
  /** 拉取实时快照与元数据（由宿主封装 loadNodes 与结果判定） */
  pollLive: () => Promise<PollResult>
  /** 拉取扩展数据（由宿主调用 refreshExtensions） */
  pollExtensions: () => Promise<void>
  /** 实时轮询周期（毫秒），默认 3000，随 meta.poll_interval_secs 更新 */
  intervalMs?: number
  /** 扩展数据轮询周期（毫秒），默认 60000 */
  extensionIntervalMs?: number
  /** 连续失败退避序列（毫秒），默认 [3000, 6000, 12000, 30000] */
  backoffDelaysMs?: readonly number[]
  /** 随机数生成函数（[0, 1)），用于 0–10% 随机抖动 */
  random?: () => number
  /** 当前时间戳（毫秒），用于可见性恢复时判断是否应立即刷新扩展 */
  now?: () => number
  /** 页面可见性事件源，默认 document */
  visibilitySource?: VisibilitySource | null
}

export interface DataPoller {
  start(): void
  stop(): void
  setIntervalMs(ms: number): void
  handleModeChange(): void
  refreshExtensionsNow(): void
  isRunning(): boolean
  getFailureCount(): number
}

export function createDataPoller(options: DataPollerOptions): DataPoller {
  let intervalMs = options.intervalMs ?? DEFAULT_POLL_INTERVAL_MS
  const extensionIntervalMs = options.extensionIntervalMs ?? EXTENSION_POLL_INTERVAL_MS
  const backoffDelaysMs = options.backoffDelaysMs ?? POLL_BACKOFF_DELAYS_MS
  const random = options.random ?? Math.random
  const now = options.now ?? Date.now
  const visibilitySource =
    options.visibilitySource !== undefined
      ? options.visibilitySource
      : typeof document !== 'undefined'
        ? document
        : null

  let running = false
  let epoch = 0
  let liveInFlight = false
  let extInFlight = false
  let extRefreshPending = false
  let liveTimer: ReturnType<typeof setTimeout> | null = null
  let extTimer: ReturnType<typeof setTimeout> | null = null
  let failureCount = 0
  let lastExtAt: number | null = null

  function isHidden(): boolean {
    return Boolean(visibilitySource?.hidden)
  }

  function clearLiveTimer(): void {
    if (liveTimer !== null) {
      clearTimeout(liveTimer)
      liveTimer = null
    }
  }

  function clearExtTimer(): void {
    if (extTimer !== null) {
      clearTimeout(extTimer)
      extTimer = null
    }
  }

  function computeNormalDelay(): number {
    return Math.round(intervalMs * (1 + 0.1 * random()))
  }

  function computeBackoffDelay(failures: number): number {
    const idx = Math.min(failures - 1, backoffDelaysMs.length - 1)
    return backoffDelaysMs[idx]!
  }

  function scheduleLive(delayMs: number, scheduledEpoch: number): void {
    clearLiveTimer()
    if (!running || scheduledEpoch !== epoch || isHidden()) return
    liveTimer = setTimeout(() => {
      liveTimer = null
      void runLivePoll(scheduledEpoch)
    }, delayMs)
  }

  function scheduleExt(delayMs: number, scheduledEpoch: number): void {
    clearExtTimer()
    if (!running || scheduledEpoch !== epoch || isHidden()) return
    extTimer = setTimeout(() => {
      extTimer = null
      void runExtPoll(scheduledEpoch)
    }, delayMs)
  }

  async function runLivePoll(currentEpoch: number): Promise<void> {
    if (!running || currentEpoch !== epoch || isHidden() || liveInFlight) return
    clearLiveTimer()
    liveInFlight = true
    let result: PollResult = 'error'
    try {
      result = await options.pollLive()
    } catch {
      result = 'error'
    } finally {
      if (currentEpoch === epoch) {
        liveInFlight = false
      }
    }

    if (!running || currentEpoch !== epoch || isHidden()) return

    if (result === 'aborted') {
      return
    }
    if (result === 'error') {
      failureCount += 1
      scheduleLive(computeBackoffDelay(failureCount), currentEpoch)
      return
    }
    if (result === 'ok') {
      failureCount = 0
    }
    scheduleLive(computeNormalDelay(), currentEpoch)
  }

  async function runExtPoll(currentEpoch: number): Promise<void> {
    if (!running || currentEpoch !== epoch || isHidden() || extInFlight) return
    clearExtTimer()
    extRefreshPending = false
    extInFlight = true
    try {
      await options.pollExtensions()
    } catch (error: unknown) {
      console.error(error)
    } finally {
      if (currentEpoch === epoch) {
        extInFlight = false
      }
    }

    if (!running || currentEpoch !== epoch) return
    lastExtAt = now()
    if (isHidden()) return
    if (extRefreshPending) {
      void runExtPoll(currentEpoch)
      return
    }
    scheduleExt(extensionIntervalMs, currentEpoch)
  }

  function onVisibilityChange(): void {
    if (!running) return
    if (isHidden()) {
      clearLiveTimer()
      clearExtTimer()
      return
    }
    void runLivePoll(epoch)
    if (!extInFlight) {
      if (extRefreshPending || lastExtAt === null || now() - lastExtAt >= extensionIntervalMs) {
        void runExtPoll(epoch)
      } else {
        const remaining = Math.max(0, extensionIntervalMs - (now() - lastExtAt))
        scheduleExt(remaining, epoch)
      }
    }
  }

  function start(): void {
    if (running) return
    running = true
    epoch += 1
    failureCount = 0
    liveInFlight = false
    extInFlight = false
    extRefreshPending = false
    lastExtAt = null
    visibilitySource?.addEventListener('visibilitychange', onVisibilityChange)
    if (!isHidden()) {
      void runLivePoll(epoch)
      scheduleExt(extensionIntervalMs, epoch)
    }
  }

  function stop(): void {
    if (!running) return
    running = false
    epoch += 1
    liveInFlight = false
    extInFlight = false
    extRefreshPending = false
    lastExtAt = null
    clearLiveTimer()
    clearExtTimer()
    visibilitySource?.removeEventListener('visibilitychange', onVisibilityChange)
  }

  function setIntervalMs(ms: number): void {
    intervalMs = ms
  }

  function handleModeChange(): void {
    epoch += 1
    failureCount = 0
    liveInFlight = false
    extInFlight = false
    extRefreshPending = false
    lastExtAt = null
    clearLiveTimer()
    clearExtTimer()
    if (!running || isHidden()) return
    void runLivePoll(epoch)
    void runExtPoll(epoch)
  }

  function refreshExtensionsNow(): void {
    if (!running) return
    if (isHidden() || extInFlight) {
      extRefreshPending = true
      return
    }
    void runExtPoll(epoch)
  }

  return {
    start,
    stop,
    setIntervalMs,
    handleModeChange,
    refreshExtensionsNow,
    isRunning: () => running,
    getFailureCount: () => failureCount,
  }
}
