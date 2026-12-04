import type { Component } from 'vue'

/** 主题设置项的值类型 */
export type SettingValue =
  | string
  | number
  | boolean
  | Array<Record<string, string | number | boolean>>

/** 主题设置值对象，缺省项已补默认值 */
export type ThemeSettings = Record<string, SettingValue>

/** 主题定义结构 */
export interface ThemeDefinition {
  readonly slots: {
    Home?: Component
    Header?: Component
    NodeCard?: Component
    Overview?: Component
    DetailExtra?: Component
    Footer?: Component
  }
}

/** 节点计费信息（由 publicNote 按 API23 解析） */
export interface NodeBilling {
  startDate: string | null
  endDate: string | null
  autoRenewal: boolean
  cycle: string | null
  amount: string | null
}

/** 节点套餐信息（由 publicNote 按 API23 解析） */
export interface NodePlan {
  bandwidth: string | null
  trafficVol: string | null
  trafficType: 'in' | 'both' | 'none' | null
  ipv4: boolean
  ipv6: boolean
  networkRoute: string[]
  extra: string[]
}

/** 节点主机静态信息 */
export interface NodeHost {
  platform: string | null
  arch: string | null
  cpuModel: string | null
  cpuCores: number | null
  memTotal: number | null
  swapTotal: number | null
  diskTotal: number | null
  virtualization: string | null
  bootTime: number | null
}

/** 节点实时动态指标（API01 的 16 个动态列） */
export interface NodeLive {
  cpu: number
  memUsed: number
  swapUsed: number
  diskUsed: number
  netUpSpeed: number
  netDownSpeed: number
  netUpTotal: number
  netDownTotal: number
  uptime: number
  load1: number | null
  load5: number | null
  load15: number | null
  tcpCount: number | null
  udpCount: number | null
  processCount: number | null
  temperature: number | null
}

/** 面向主题的节点视图（不含任何私有字段） */
export interface NodeView {
  id: number
  name: string
  region: string | null
  online: boolean
  lastActive: number
  publicNote: string
  host: NodeHost
  agentVersion: string | null
  platformVersion: string | null
  billing: NodeBilling | null
  plan: NodePlan | null
  live: NodeLive
}

/** 节点列表在线/离线过滤条件 */
export type ListFilter = 'all' | 'online' | 'offline'

/** 概览区汇总数据 */
export interface Summary {
  total: number
  online: number
  offline: number
  netUpSpeed: number
  netDownSpeed: number
  netUpTotal: number
  netDownTotal: number
  filter: ListFilter
  setFilter(value: ListFilter): void
}

/** 流量与到期扩展单节点数据 */
export interface TrafficData {
  id: number
  quotaBytes: number | null
  direction: 'in' | 'out' | 'both'
  resetDay: number
  expiresOn: string | null
  usedBytes: number | null
}

/** 卡片网络信息单个运营商分组数据 */
export interface NetcardGroup {
  key: string
  name: string
  latencyMs: number | null
  loss: number | null
}

/** 卡片网络信息扩展单节点数据 */
export interface NetcardData {
  windowStart: number
  windowStartTime: string
  blocked: boolean
  groups: NetcardGroup[]
}

/** 扩展模块名称到单节点数据类型的映射 */
export interface ExtensionDataMap {
  traffic: TrafficData
  netcard: NetcardData
}

/** 扩展模块状态 */
export interface ExtensionState<M extends keyof ExtensionDataMap> {
  status: 'loading' | 'ready' | 'error' | 'absent'
  data: ExtensionDataMap[M] | null
}

/** 网络历史监测服务项 */
export interface HistoryService {
  id: number
  name: string
}

/** 网络历史单条延迟序列 */
export interface HistorySeries {
  serviceId: number
  t: number[]
  d: number[]
  loss?: (number | null)[]
}

/** 网络历史数据 */
export interface HistoryData {
  nodeId: number
  services: HistoryService[]
  series: HistorySeries[]
}

/** 网络历史请求状态 */
export interface HistoryState {
  status: 'loading' | 'ready' | 'error'
  data: HistoryData | null
}

export type ResourceMetric =
  | 'cpu'
  | 'mem_used'
  | 'swap_used'
  | 'disk_used'
  | 'process_count'
  | 'net_up_speed'
  | 'net_down_speed'
  | 'tcp_count'
  | 'udp_count'

export interface ResourceHistorySeries {
  t: number[]
  d: Array<number | null>
}

export interface ResourceHistoryData {
  series: Record<ResourceMetric, ResourceHistorySeries>
}

export interface ResourceHistoryState {
  status: 'loading' | 'ready' | 'error' | 'absent'
  data: ResourceHistoryData | null
}
