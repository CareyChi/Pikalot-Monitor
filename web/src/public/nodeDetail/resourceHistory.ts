import { computed, ref, shallowRef, watch, type Ref, type ShallowRef } from 'vue'
import type { ResourceHistoryData, ResourceHistoryState } from '../../theme-sdk'
import type { HistoryRange, SessionMode } from '../../theme-sdk/parse'
import { buildChartDatasets, type RealtimeChartDatasets } from './series'

export type ResourceRange = 'realtime' | '7d' | '30d'

export function buildResourceChartDatasets(data: ResourceHistoryData | null): RealtimeChartDatasets {
  if (!data) return buildChartDatasets([])
  const series = data.series
  const times = [...new Set(Object.values(series).flatMap((item) => item.t))].sort((a, b) => a - b)
  const column = (key: keyof typeof series): Array<number | null> => {
    const item = series[key]
    const values = new Map(item.t.map((time, index) => [time, item.d[index]!]))
    return times.map((time) => values.get(time) ?? null)
  }
  const seconds = times.map((time) => time / 1000)
  return {
    cpu: [seconds, column('cpu')],
    memory: [seconds, column('mem_used'), column('swap_used')],
    disk: [seconds, column('disk_used')],
    processes: [seconds, column('process_count')],
    network: [seconds, column('net_up_speed'), column('net_down_speed')],
    connections: [seconds, column('tcp_count'), column('udp_count')],
  }
}

export function formatResourceTime(seconds: number): string {
  const date = new Date(seconds * 1000)
  const pad = (value: number) => String(value).padStart(2, '0')
  return `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`
}

export interface ResourceHistorySelectionOptions {
  mode: Readonly<Ref<SessionMode>>
  nodeId: Readonly<Ref<number | null>>
  enabled: Readonly<Ref<boolean>>
  networkActive?: Readonly<Ref<boolean>>
  getHistory(nodeId: number, range: HistoryRange): Readonly<Ref<ResourceHistoryState>>
}

export function useResourceHistorySelection(options: ResourceHistorySelectionOptions) {
  const range = ref<ResourceRange>('realtime')
  const historyRef: ShallowRef<Readonly<Ref<ResourceHistoryState>> | null> = shallowRef(null)
  const canViewHistory = computed(() => options.mode.value === 'auth' && (options.enabled.value || options.networkActive?.value === true))
  const historyState = computed<ResourceHistoryState>(() =>
    historyRef.value?.value ?? { status: 'absent', data: null },
  )

  watch(
    [options.mode, options.nodeId, options.enabled],
    () => {
      range.value = 'realtime'
      loadRange()
    },
    { flush: 'sync', immediate: true },
  )

  watch(canViewHistory, (allowed) => {
    if (!allowed && range.value !== 'realtime') selectRange('realtime')
  }, { flush: 'sync' })

  function loadRange(): void {
    const nodeId = options.nodeId.value
    historyRef.value = nodeId !== null && options.enabled.value
      ? options.getHistory(nodeId, range.value === 'realtime' ? '1d' : range.value)
      : null
  }

  function selectRange(value: string): void {
    if (value !== 'realtime' && value !== '7d' && value !== '30d') return
    if (value !== 'realtime' && (!canViewHistory.value || options.nodeId.value === null)) return
    range.value = value
    loadRange()
  }

  const hasData = computed(() => {
    const data = historyState.value.data
    return data !== null && Object.values(data.series).some((item) => item.d.some((value) => value !== null))
  })

  return { range, canViewHistory, historyState, hasData, selectRange }
}
