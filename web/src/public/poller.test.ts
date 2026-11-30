import { afterEach, describe, expect, test, vi } from 'vitest'
import {
  createDataPoller,
  DEFAULT_POLL_INTERVAL_MS,
  EXTENSION_POLL_INTERVAL_MS,
  type PollResult,
  type VisibilitySource,
} from './poller'

function createFakeVisibility(initialHidden = false): VisibilitySource & {
  setHidden(value: boolean): void
} {
  let hidden = initialHidden
  const listeners = new Set<() => void>()
  return {
    get hidden() {
      return hidden
    },
    addEventListener(_type, listener) {
      listeners.add(listener)
    },
    removeEventListener(_type, listener) {
      listeners.delete(listener)
    },
    setHidden(value: boolean) {
      hidden = value
      for (const listener of listeners) {
        listener()
      }
    },
  }
}

afterEach(() => {
  vi.useRealTimers()
})

describe('D05 前端轮询器（poller）', () => {
  test('按周期加 0–10% 随机抖动顺序轮询且不并发重叠，扩展每 60 秒读取一次', async () => {
    vi.useFakeTimers()
    const visibility = createFakeVisibility(false)

    let resolveFirst!: (value: PollResult) => void
    const pollLive = vi
      .fn<() => Promise<PollResult>>()
      .mockImplementationOnce(
        () =>
          new Promise<PollResult>((resolve) => {
            resolveFirst = resolve
          }),
      )
      .mockResolvedValue('ok')
    const pollExtensions = vi.fn<() => Promise<void>>().mockResolvedValue(undefined)

    // random = 0.5 => 3000 * (1 + 0.05) = 3150ms
    const poller = createDataPoller({
      pollLive,
      pollExtensions,
      random: () => 0.5,
      visibilitySource: visibility,
    })

    poller.start()
    expect(pollLive).toHaveBeenCalledTimes(1)
    expect(pollExtensions).toHaveBeenCalledTimes(0)

    // 首次请求未完成前，即使推进很长时间也不会并发重入
    await vi.advanceTimersByTimeAsync(10_000)
    expect(pollLive).toHaveBeenCalledTimes(1)

    // 完成后才计划下一次（3150ms）
    resolveFirst('ok')
    await Promise.resolve()
    await Promise.resolve()

    await vi.advanceTimersByTimeAsync(3_149)
    expect(pollLive).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(1)
    expect(pollLive).toHaveBeenCalledTimes(2)

    // 推进至 60 秒，扩展轮询触发一次（总计 60_000ms）
    await vi.advanceTimersByTimeAsync(EXTENSION_POLL_INTERVAL_MS - 13_150)
    expect(pollExtensions).toHaveBeenCalledTimes(1)

    // 再推进 60 秒，扩展轮询触发第二次
    await vi.advanceTimersByTimeAsync(EXTENSION_POLL_INTERVAL_MS)
    expect(pollExtensions).toHaveBeenCalledTimes(2)

    poller.stop()
  })

  test('页面不可见时停止数据轮询，恢复可见时立即拉取一次', async () => {
    vi.useFakeTimers()
    const visibility = createFakeVisibility(false)
    let fakeNow = 1_000_000

    const pollLive = vi.fn<() => Promise<PollResult>>().mockResolvedValue('ok')
    const pollExtensions = vi.fn<() => Promise<void>>().mockResolvedValue(undefined)

    const poller = createDataPoller({
      pollLive,
      pollExtensions,
      random: () => 0,
      now: () => fakeNow,
      visibilitySource: visibility,
    })

    poller.start()
    await Promise.resolve()
    await Promise.resolve()
    expect(pollLive).toHaveBeenCalledTimes(1)

    // 切到后台：停止实时与扩展轮询
    visibility.setHidden(true)
    fakeNow += 120_000
    await vi.advanceTimersByTimeAsync(120_000)
    expect(pollLive).toHaveBeenCalledTimes(1)
    expect(pollExtensions).toHaveBeenCalledTimes(0)

    // 恢复可见：立即拉取一次实时数据，且因已超 60 秒立即拉取一次扩展数据
    visibility.setHidden(false)
    await Promise.resolve()
    await Promise.resolve()
    expect(pollLive).toHaveBeenCalledTimes(2)
    expect(pollExtensions).toHaveBeenCalledTimes(1)

    // 之后按正常 3 秒周期继续
    await vi.advanceTimersByTimeAsync(DEFAULT_POLL_INTERVAL_MS)
    expect(pollLive).toHaveBeenCalledTimes(3)

    poller.stop()
  })

  test('连续失败按 3、6、12、30 秒退避并封顶，成功后恢复默认周期', async () => {
    vi.useFakeTimers()
    const visibility = createFakeVisibility(false)

    const results: PollResult[] = ['error', 'error', 'error', 'error', 'error', 'ok', 'ok']
    const pollLive = vi
      .fn<() => Promise<PollResult>>()
      .mockImplementation(async () => results.shift() ?? 'ok')
    const pollExtensions = vi.fn<() => Promise<void>>().mockResolvedValue(undefined)

    const poller = createDataPoller({
      pollLive,
      pollExtensions,
      intervalMs: 4_000,
      random: () => 0,
      visibilitySource: visibility,
    })

    poller.start()
    await Promise.resolve()
    await Promise.resolve()
    expect(pollLive).toHaveBeenCalledTimes(1)
    expect(poller.getFailureCount()).toBe(1)

    // 第 1 次失败后 3s
    await vi.advanceTimersByTimeAsync(2_999)
    expect(pollLive).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(1)
    expect(pollLive).toHaveBeenCalledTimes(2)
    expect(poller.getFailureCount()).toBe(2)

    // 第 2 次失败后 6s
    await vi.advanceTimersByTimeAsync(5_999)
    expect(pollLive).toHaveBeenCalledTimes(2)
    await vi.advanceTimersByTimeAsync(1)
    expect(pollLive).toHaveBeenCalledTimes(3)
    expect(poller.getFailureCount()).toBe(3)

    // 第 3 次失败后 12s
    await vi.advanceTimersByTimeAsync(11_999)
    expect(pollLive).toHaveBeenCalledTimes(3)
    await vi.advanceTimersByTimeAsync(1)
    expect(pollLive).toHaveBeenCalledTimes(4)
    expect(poller.getFailureCount()).toBe(4)

    // 第 4 次失败后 30s
    await vi.advanceTimersByTimeAsync(29_999)
    expect(pollLive).toHaveBeenCalledTimes(4)
    await vi.advanceTimersByTimeAsync(1)
    expect(pollLive).toHaveBeenCalledTimes(5)
    expect(poller.getFailureCount()).toBe(5)

    // 第 5 次失败仍封顶 30s
    await vi.advanceTimersByTimeAsync(29_999)
    expect(pollLive).toHaveBeenCalledTimes(5)
    await vi.advanceTimersByTimeAsync(1)
    expect(pollLive).toHaveBeenCalledTimes(6)
    // 第 6 次成功，退避清零并恢复 4000ms 周期
    expect(poller.getFailureCount()).toBe(0)

    await vi.advanceTimersByTimeAsync(3_999)
    expect(pollLive).toHaveBeenCalledTimes(6)
    await vi.advanceTimersByTimeAsync(1)
    expect(pollLive).toHaveBeenCalledTimes(7)

    poller.stop()
  })

  test('乱序（stale）响应不计入失败退避，按正常周期继续轮询', async () => {
    vi.useFakeTimers()
    const visibility = createFakeVisibility(false)

    const results: PollResult[] = ['ok', 'stale', 'ok']
    const pollLive = vi
      .fn<() => Promise<PollResult>>()
      .mockImplementation(async () => results.shift() ?? 'ok')
    const pollExtensions = vi.fn<() => Promise<void>>().mockResolvedValue(undefined)

    const poller = createDataPoller({
      pollLive,
      pollExtensions,
      intervalMs: 5_000,
      random: () => 0,
      visibilitySource: visibility,
    })

    poller.start()
    await Promise.resolve()
    await Promise.resolve()
    expect(pollLive).toHaveBeenCalledTimes(1)

    await vi.advanceTimersByTimeAsync(5_000)
    expect(pollLive).toHaveBeenCalledTimes(2)
    expect(poller.getFailureCount()).toBe(0)

    // 若错误计入退避会在 3000ms 重试；乱序应保持 5000ms 正常周期
    await vi.advanceTimersByTimeAsync(4_999)
    expect(pollLive).toHaveBeenCalledTimes(2)
    await vi.advanceTimersByTimeAsync(1)
    expect(pollLive).toHaveBeenCalledTimes(3)

    poller.stop()
  })

  test('扩展请求在途时调用 refreshExtensionsNow 记录待补拉，本轮结束后立即再拉一次；stop 与身份切换清除标记', async () => {
    vi.useFakeTimers()
    const visibility = createFakeVisibility(false)

    const resolvers: Array<() => void> = []
    const pollLive = vi.fn<() => Promise<PollResult>>().mockResolvedValue('ok')
    const pollExtensions = vi.fn<() => Promise<void>>(
      () =>
        new Promise<void>((resolve) => {
          resolvers.push(resolve)
        }),
    )

    const poller = createDataPoller({
      pollLive,
      pollExtensions,
      random: () => 0,
      visibilitySource: visibility,
    })

    poller.start()
    await Promise.resolve()
    await Promise.resolve()

    // 首次扩展请求在途时再次调用 refreshExtensionsNow，记录待补拉标记
    poller.refreshExtensionsNow()
    expect(pollExtensions).toHaveBeenCalledTimes(1)
    poller.refreshExtensionsNow()
    expect(pollExtensions).toHaveBeenCalledTimes(1)

    // 第一轮结束后立即触发第二轮补拉，不等待 60 秒
    resolvers.shift()!()
    await Promise.resolve()
    await Promise.resolve()
    expect(pollExtensions).toHaveBeenCalledTimes(2)

    // 第二轮结束且无新补拉请求时，恢复 60 秒排期
    resolvers.shift()!()
    await Promise.resolve()
    await Promise.resolve()
    await vi.advanceTimersByTimeAsync(EXTENSION_POLL_INTERVAL_MS - 1)
    expect(pollExtensions).toHaveBeenCalledTimes(2)
    await vi.advanceTimersByTimeAsync(1)
    expect(pollExtensions).toHaveBeenCalledTimes(3)

    // 身份切换清除待补拉标记：旧 epoch 在途请求结束不补拉，新 epoch 仅拉一次
    poller.refreshExtensionsNow()
    poller.handleModeChange()
    expect(pollExtensions).toHaveBeenCalledTimes(4)
    const oldEpochResolve = resolvers.shift()!
    const newEpochResolve = resolvers.shift()!
    oldEpochResolve()
    await Promise.resolve()
    await Promise.resolve()
    expect(pollExtensions).toHaveBeenCalledTimes(4)
    newEpochResolve()
    await Promise.resolve()
    await Promise.resolve()
    expect(pollExtensions).toHaveBeenCalledTimes(4)

    // stop 清除待补拉标记：在途请求结束不补拉，重新 start 后也不携带旧标记
    poller.refreshExtensionsNow()
    expect(pollExtensions).toHaveBeenCalledTimes(5)
    poller.refreshExtensionsNow()
    poller.stop()
    resolvers.shift()!()
    await Promise.resolve()
    await Promise.resolve()
    expect(pollExtensions).toHaveBeenCalledTimes(5)

    poller.start()
    await Promise.resolve()
    await Promise.resolve()
    expect(pollExtensions).toHaveBeenCalledTimes(5)

    poller.stop()
  })

  test('不可见时跳过的扩展补拉在恢复可见后立即执行；从未发起过扩展请求时恢复可见不等待 60 秒', async () => {
    vi.useFakeTimers()
    const visibility = createFakeVisibility(false)
    let fakeNow = 1_000_000

    const pollLive = vi.fn<() => Promise<PollResult>>().mockResolvedValue('ok')
    const pollExtensions = vi.fn<() => Promise<void>>().mockResolvedValue(undefined)

    const poller = createDataPoller({
      pollLive,
      pollExtensions,
      random: () => 0,
      now: () => fakeNow,
      visibilitySource: visibility,
    })

    // 场景 1：start() 尚未拉过扩展数据，切后台 2 秒后恢复可见，不按 60 秒等待
    poller.start()
    await Promise.resolve()
    await Promise.resolve()
    expect(pollExtensions).toHaveBeenCalledTimes(0)

    visibility.setHidden(true)
    fakeNow += 2_000
    await vi.advanceTimersByTimeAsync(2_000)
    expect(pollExtensions).toHaveBeenCalledTimes(0)

    visibility.setHidden(false)
    await Promise.resolve()
    await Promise.resolve()
    expect(pollExtensions).toHaveBeenCalledTimes(1)

    // 场景 2：已拉过一次扩展数据，切后台期间未补拉，2 秒后恢复可见仍按剩余时间等待
    visibility.setHidden(true)
    fakeNow += 2_000
    await vi.advanceTimersByTimeAsync(2_000)
    visibility.setHidden(false)
    await Promise.resolve()
    await Promise.resolve()
    expect(pollExtensions).toHaveBeenCalledTimes(1)

    // 场景 3：已拉过扩展数据，切后台期间调用 refreshExtensionsNow 被跳过并记录标记，2 秒后恢复可见立即执行
    visibility.setHidden(true)
    poller.refreshExtensionsNow()
    expect(pollExtensions).toHaveBeenCalledTimes(1)
    fakeNow += 2_000
    await vi.advanceTimersByTimeAsync(2_000)

    visibility.setHidden(false)
    await Promise.resolve()
    await Promise.resolve()
    expect(pollExtensions).toHaveBeenCalledTimes(2)

    poller.stop()
  })
})
