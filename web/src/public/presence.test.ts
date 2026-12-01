import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createPresenceReporter, generatePageId } from './presence'

describe('presence', () => {
  beforeEach(() => {
    vi.useFakeTimers()
  })

  afterEach(() => {
    vi.useRealTimers()
    vi.restoreAllMocks()
  })

  it('generates a 32-char lowercase hex page_id', () => {
    const id = generatePageId()
    expect(id).toMatch(/^[0-9a-f]{32}$/)
    expect(generatePageId()).not.toBe(id)
  })

  it('sends heartbeat immediately on start and every 30s thereafter', async () => {
    const fetchMock = vi.fn().mockResolvedValue(new Response(null, { status: 204 }))
    const reporter = createPresenceReporter({
      fetchFn: fetchMock,
      sendBeaconFn: vi.fn().mockReturnValue(true),
    })

    reporter.start()
    expect(fetchMock).toHaveBeenCalledTimes(1)
    expect(fetchMock).toHaveBeenLastCalledWith('/api/v1/presence', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ page_id: reporter.pageId }),
      credentials: 'same-origin',
    })

    await vi.advanceTimersByTimeAsync(30_000)
    expect(fetchMock).toHaveBeenCalledTimes(2)

    await vi.advanceTimersByTimeAsync(30_000)
    expect(fetchMock).toHaveBeenCalledTimes(3)

    reporter.dispose()
  })

  it('continues reporting when page is hidden', async () => {
    const docTarget = new EventTarget()
    Object.defineProperty(docTarget, 'visibilityState', {
      configurable: true,
      value: 'hidden',
    })
    vi.stubGlobal('document', docTarget)

    const fetchMock = vi.fn().mockResolvedValue(new Response(null, { status: 204 }))
    const reporter = createPresenceReporter({
      fetchFn: fetchMock,
      sendBeaconFn: vi.fn().mockReturnValue(true),
    })

    docTarget.dispatchEvent(new Event('visibilitychange'))

    reporter.start()
    expect(fetchMock).toHaveBeenCalledTimes(1)

    await vi.advanceTimersByTimeAsync(30_000)
    expect(fetchMock).toHaveBeenCalledTimes(2)

    reporter.dispose()
    vi.unstubAllGlobals()
  })

  it('does not retry on 429 and keeps the 30s interval', async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(new Response(null, { status: 429 }))
      .mockResolvedValue(new Response(null, { status: 204 }))
    const reporter = createPresenceReporter({
      fetchFn: fetchMock,
      sendBeaconFn: vi.fn().mockReturnValue(true),
    })

    reporter.start()
    expect(fetchMock).toHaveBeenCalledTimes(1)

    await vi.advanceTimersByTimeAsync(15_000)
    expect(fetchMock).toHaveBeenCalledTimes(1)

    await vi.advanceTimersByTimeAsync(15_000)
    expect(fetchMock).toHaveBeenCalledTimes(2)

    reporter.dispose()
  })

  it('sends leave via sendBeacon on pagehide', () => {
    const winTarget = new EventTarget()
    vi.stubGlobal('window', winTarget)

    const fetchMock = vi.fn().mockResolvedValue(new Response(null, { status: 204 }))
    const sendBeaconMock = vi.fn().mockReturnValue(true)
    const reporter = createPresenceReporter({
      fetchFn: fetchMock,
      sendBeaconFn: sendBeaconMock,
    })

    reporter.start()
    winTarget.dispatchEvent(new Event('pagehide'))

    expect(sendBeaconMock).toHaveBeenCalledTimes(1)
    expect(sendBeaconMock).toHaveBeenCalledWith(
      '/api/v1/presence',
      JSON.stringify({ page_id: reporter.pageId, leave: true }),
    )

    // 重复触发 pagehide 不重复发送
    winTarget.dispatchEvent(new Event('pagehide'))
    expect(sendBeaconMock).toHaveBeenCalledTimes(1)

    reporter.dispose()
    vi.unstubAllGlobals()
  })
})
