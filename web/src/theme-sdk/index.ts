import 'flag-icons/css/flag-icons.min.css'
import { defineComponent, h, inject, type Component, type PropType, type Ref } from 'vue'
import { THEME_CONTEXT_KEY, type ThemeHostContext } from './context'
import type {
  ExtensionState,
  HistoryState,
  NodeView,
  ResourceHistoryState,
  ThemeDefinition,
  ThemeSettings,
} from './types'

export const sdkVersion = '1.0'

export type {
  ExtensionDataMap,
  ExtensionState,
  HistoryData,
  HistorySeries,
  HistoryService,
  HistoryState,
  ListFilter,
  NetcardData,
  NetcardGroup,
  NodeBilling,
  NodeHost,
  NodeLive,
  NodePlan,
  NodeView,
  ResourceHistoryData,
  ResourceHistorySeries,
  ResourceHistoryState,
  ResourceMetric,
  SettingValue,
  Summary,
  ThemeDefinition,
  ThemeSettings,
  TrafficData,
} from './types'

function requireHostContext(): ThemeHostContext {
  const ctx = inject(THEME_CONTEXT_KEY, null)
  if (!ctx) {
    throw new Error('主题 SDK 组合式函数必须在主题宿主上下文的 setup 中调用')
  }
  return ctx
}

/** 注册主题槽位组件 */
export function defineTheme(theme: {
  slots?: {
    Home?: Component
    Header?: Component
    NodeCard?: Component
    Overview?: Component
    DetailExtra?: Component
    Footer?: Component
  }
}): ThemeDefinition {
  return {
    slots: {
      ...(theme.slots ?? {}),
    },
  }
}

/** 读取当前主题设置（缺省项已补默认值） */
export function useThemeSettings<T extends ThemeSettings = ThemeSettings>(): Readonly<Ref<T>> {
  return requireHostContext().settings as Readonly<Ref<T>>
}

/** 读取当前界面语言 */
export function useLocale(): Readonly<Ref<'zh-CN' | 'en'>> {
  return requireHostContext().locale
}

/** 读取当前会话可见的全部节点（按权重降序、ID 升序排列） */
export function useNodes(): Readonly<Ref<NodeView[]>> {
  const ctx = requireHostContext()
  ctx.ensureNodesLoaded()
  return ctx.nodes
}

/** 读取指定扩展模块在某节点上的状态与数据 */
export function useExtension<M extends 'traffic' | 'netcard'>(
  module: M,
  nodeId: number,
): Readonly<Ref<ExtensionState<M>>> {
  return requireHostContext().getExtension(module, nodeId)
}

/** 读取指定节点的网络历史状态与数据 */
export function useNodeHistory(
  nodeId: number,
  range: '1d' | '7d' | '30d',
): Readonly<Ref<HistoryState>> {
  return requireHostContext().getNodeHistory(nodeId, range)
}

/** 读取指定节点的资源历史状态与数据 */
export function useResourceHistory(
  nodeId: number,
  range: '1d' | '7d' | '30d',
): Readonly<Ref<ResourceHistoryState>> {
  return requireHostContext().getResourceHistory(nodeId, range)
}

/** 国旗组件；region 为 null 时不渲染 */
export const RegionFlag: Component = defineComponent({
  name: 'RegionFlag',
  props: {
    region: {
      type: String as PropType<string | null>,
      default: null,
    },
  },
  setup(props) {
    return () => {
      if (!props.region) return null
      const code = props.region.trim().toLowerCase()
      if (!code) return null
      return h('span', {
        class: ['fi', `fi-${code}`],
        'aria-hidden': 'true',
      })
    }
  },
})

export { usePublicPage, type PublicPageContext } from './page'
export { filterHomeNodes, extractRegionTabs } from '../public/components/nodeFilter'
export { usePublicTheme } from '../public/theme'
export { locale, setLocale, type Locale } from '../i18n'
export { useI18n } from 'vue-i18n'
export { RouterLink, useRouter } from 'vue-router'
export { TabsList, TabsRoot, TabsTrigger } from 'reka-ui'
export { PkButton, PkDropdownMenu, PkEmpty, PkSpinner, type DropdownMenuItem } from '../ui'
export { isFromInteractiveDescendant } from '../ui/interaction'
