import { computed, shallowRef, watch, type ComputedRef, type Ref } from 'vue'
import type { NodeView } from '../../theme-sdk'
import type { SessionMode } from '../../theme-sdk/parse'
import { calcRatioPercent } from './format'

/** 单次实时采样点 */
export interface RealtimeSample {
  /** 采样时间戳（秒，单调递增） */
  readonly timeSec: number
  readonly cpu: number | null
  readonly memPercent: number | null
  readonly swapPercent: number | null
  readonly diskPercent: number | null
  readonly processCount: number | null
  readonly netUpSpeed: number | null
  readonly netDownSpeed: number | null
  readonly tcpCount: number | null
  readonly udpCount: number | null
}

/** 六张实时图表所需的列式数据 */
export interface RealtimeChartDatasets {
  readonly cpu: [number[], Array<number | null>]
  readonly memory: [number[], Array<number | null>, Array<number | null>]
  readonly disk: [number[], Array<number | null>]
  readonly processes: [number[], Array<number | null>]
  readonly network: [number[], Array<number | null>, Array<number | null>]
  readonly connections: [number[], Array<number | null>, Array<number | null>]
}

function finiteOrNull(value: number | null | undefined): number | null {
  return value !== null && value !== undefined && Number.isFinite(value) ? value : null
}

function clampPercent(value: number | null): number | null {
  if (value === null || !Number.isFinite(value)) return null
  if (value < 0) return 0
  if (value > 100) return 100
  return value
}

/** 从节点当前快照提取单次实时采样点 */
export function extractRealtimeSample(node: NodeView, timestampMs: number, prevTimeSec: number | null): RealtimeSample {
  let timeSec = timestampMs / 1000
  if (prevTimeSec !== null && timeSec <= prevTimeSec) {
    // 保证横轴时间严格递增，避免同毫秒更新导致 uPlot 横轴重叠
    timeSec = prevTimeSec + 0.001
  }
  return {
    timeSec,
    cpu: clampPercent(finiteOrNull(node.live.cpu)),
    memPercent: clampPercent(calcRatioPercent(node.live.memUsed, node.host.memTotal)),
    swapPercent: clampPercent(calcRatioPercent(node.live.swapUsed, node.host.swapTotal)),
    diskPercent: clampPercent(calcRatioPercent(node.live.diskUsed, node.host.diskTotal)),
    processCount: finiteOrNull(node.live.processCount),
    netUpSpeed: finiteOrNull(node.live.netUpSpeed),
    netDownSpeed: finiteOrNull(node.live.netDownSpeed),
    tcpCount: finiteOrNull(node.live.tcpCount),
    udpCount: finiteOrNull(node.live.udpCount),
  }
}

/** 将累积的采样点转为六张图表所需的列式序列（不降采样、不截断） */
export function buildChartDatasets(samples: ReadonlyArray<RealtimeSample>): RealtimeChartDatasets {
  const times: number[] = []
  const cpu: Array<number | null> = []
  const mem: Array<number | null> = []
  const swap: Array<number | null> = []
  const disk: Array<number | null> = []
  const processes: Array<number | null> = []
  const netUp: Array<number | null> = []
  const netDown: Array<number | null> = []
  const tcp: Array<number | null> = []
  const udp: Array<number | null> = []

  for (const s of samples) {
    times.push(s.timeSec)
    cpu.push(s.cpu)
    mem.push(s.memPercent)
    swap.push(s.swapPercent)
    disk.push(s.diskPercent)
    processes.push(s.processCount)
    netUp.push(s.netUpSpeed)
    netDown.push(s.netDownSpeed)
    tcp.push(s.tcpCount)
    udp.push(s.udpCount)
  }

  return {
    cpu: [times, cpu],
    memory: [times, mem, swap],
    disk: [times, disk],
    processes: [times, processes],
    network: [times, netUp, netDown],
    connections: [times, tcp, udp],
  }
}

export interface UseRealtimeSamplesOptions {
  mode: Readonly<Ref<SessionMode>>
  nodeId: Readonly<Ref<number | null>>
  ready: Readonly<Ref<boolean>>
  node: Readonly<Ref<NodeView | null>>
  now?: () => number
}

export interface UseRealtimeSamplesResult {
  readonly samples: Readonly<Ref<ReadonlyArray<RealtimeSample>>>
  readonly datasets: ComputedRef<RealtimeChartDatasets>
}

/** 从打开详情页起在浏览器累积当前节点的实时数据；身份切换或节点切换时清空（不降采样、不截断） */
export function useRealtimeSamples(options: UseRealtimeSamplesOptions): UseRealtimeSamplesResult {
  const now = options.now ?? (() => Date.now())
  const samples = shallowRef<RealtimeSample[]>([])
  let trackedMode: SessionMode = options.mode.value
  let trackedNodeId: number | null = options.nodeId.value

  watch(
    [options.mode, options.nodeId, options.ready, options.node],
    ([mode, nodeId, ready, node]) => {
      if (mode !== trackedMode || nodeId !== trackedNodeId) {
        trackedMode = mode
        trackedNodeId = nodeId
        samples.value = []
      }
      if (!ready || !node) {
        return
      }
      const prev = samples.value
      const lastTimeSec = prev.length > 0 ? prev[prev.length - 1]!.timeSec : null
      const nextSample = extractRealtimeSample(node, now(), lastTimeSec)
      samples.value = [...prev, nextSample]
    },
    { immediate: true },
  )

  const datasets = computed(() => buildChartDatasets(samples.value))
  return {
    samples,
    datasets,
  }
}
