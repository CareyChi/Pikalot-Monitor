import {
  computed,
  onBeforeUnmount,
  onErrorCaptured,
  onMounted,
  ref,
  shallowRef,
  watch,
  type Component,
  type ComputedRef,
  type Ref,
  type ShallowRef,
} from 'vue'
import { locale as i18nLocale } from '../../i18n'
import BaseNodeCard from '../../public/slots/BaseNodeCard.vue'
import { loadInstalledTheme } from '../../public/themeLoader'
import type { NodeView, ThemeSettings } from '../../theme-sdk'
import { createStaticThemeHostContext, provideThemeContext } from '../../theme-sdk/context'
import defaultTheme from '../../themes/default'
import type { ResolvedTheme } from '../../ui'
import { useAdminTheme } from '../theme'
import {
  buildPreviewStyleVars,
  extractDeclaredExtensions,
  generatePreviewSample,
  resolvePreviewSettings,
} from './fixture'
import type { ThemePreviewTarget } from './types'

export interface UseThemeCardPreviewProps {
  readonly theme: ThemePreviewTarget
  readonly settings?: ThemeSettings
}

export interface UseThemeCardPreviewResult {
  readonly status: Ref<'loading' | 'ready' | 'error'>
  readonly errorKind: Ref<'load' | 'render'>
  readonly errorDetail: Ref<string | null>
  readonly activeCardComponent: ShallowRef<Component>
  readonly renderGeneration: Ref<number>
  readonly sampleNodes: ComputedRef<NodeView[]>
  readonly resolvedColorMode: Ref<ResolvedTheme>
  readonly stageStyleVars: ComputedRef<Record<string, string>>
}

function formatError(error: unknown): string {
  if (error instanceof Error && error.message) {
    return error.message
  }
  return String(error)
}

/** 主题列表卡片样例的核心状态、静态 SDK 注入、主题加载与错误隔离 */
export function useThemeCardPreview(props: UseThemeCardPreviewProps): UseThemeCardPreviewResult {
  const adminTheme = useAdminTheme()

  function readDocumentResolvedTheme(): ResolvedTheme {
    if (typeof document !== 'undefined' && document.documentElement) {
      const attr = document.documentElement.getAttribute('data-theme')
      if (attr === 'dark' || attr === 'light') {
        return attr
      }
      if (document.documentElement.classList.contains('dark')) {
        return 'dark'
      }
    }
    return adminTheme.resolved.value
  }

  const resolvedColorMode = ref<ResolvedTheme>(readDocumentResolvedTheme())
  let themeAttrObserver: MutationObserver | null = null

  watch(
    () => adminTheme.resolved.value,
    () => {
      resolvedColorMode.value = readDocumentResolvedTheme()
    },
  )

  onMounted(() => {
    resolvedColorMode.value = readDocumentResolvedTheme()
    if (
      typeof document !== 'undefined' &&
      document.documentElement &&
      typeof MutationObserver !== 'undefined'
    ) {
      themeAttrObserver = new MutationObserver(() => {
        resolvedColorMode.value = readDocumentResolvedTheme()
      })
      themeAttrObserver.observe(document.documentElement, {
        attributes: true,
        attributeFilter: ['data-theme', 'class'],
      })
    }
  })

  const resolvedSettings = computed<ThemeSettings>(() =>
    resolvePreviewSettings(props.theme.settings_schema, props.settings),
  )

  const declaredExtensions = computed(() =>
    extractDeclaredExtensions(props.theme.requires, props.theme.optional),
  )

  const sample = computed(() =>
    generatePreviewSample(resolvedSettings.value, {
      locale: i18nLocale.value,
    }),
  )

  const sampleNodes = computed(() => sample.value.nodes)
  const sampleTraffic = computed(() => sample.value.trafficByNode)
  const sampleNetcard = computed(() => sample.value.netcardByNode)

  const previewContext = createStaticThemeHostContext({
    settings: resolvedSettings,
    nodes: sampleNodes,
    declaredExtensions,
    trafficByNode: sampleTraffic,
    netcardByNode: sampleNetcard,
  })
  provideThemeContext(previewContext)

  const stageStyleVars = computed(() =>
    buildPreviewStyleVars(resolvedSettings.value, resolvedColorMode.value),
  )

  const status = ref<'loading' | 'ready' | 'error'>('ready')
  const errorKind = ref<'load' | 'render'>('load')
  const errorDetail = ref<string | null>(null)
  const activeCardComponent = shallowRef<Component>(BaseNodeCard)
  const renderGeneration = ref(0)

  let unmounted = false
  let loadSeq = 0
  let activeStyleCleanup: (() => void) | null = null
  let activeLoadController: AbortController | null = null

  function cleanupActiveStyle(): void {
    if (activeStyleCleanup) {
      const fn = activeStyleCleanup
      activeStyleCleanup = null
      fn()
    }
  }

  function abortActiveLoad(): void {
    if (activeLoadController) {
      activeLoadController.abort()
      activeLoadController = null
    }
  }

  watch(
    () => [props.theme.id, props.theme.assets_base] as const,
    ([themeId, assetsBase]) => {
      const seq = (loadSeq += 1)
      abortActiveLoad()
      cleanupActiveStyle()
      errorDetail.value = null
      renderGeneration.value += 1

      const trimmedBase = assetsBase?.trim() ?? ''
      if (!trimmedBase) {
        activeCardComponent.value =
          themeId === 'default' ? (defaultTheme.slots.NodeCard ?? BaseNodeCard) : BaseNodeCard
        status.value = 'ready'
        return
      }

      status.value = 'loading'
      const controller = new AbortController()
      activeLoadController = controller

      void loadInstalledTheme(trimmedBase, { signal: controller.signal }).then(
        (loaded) => {
          if (unmounted || seq !== loadSeq) {
            loaded.removeStyle()
            return
          }
          activeLoadController = null
          activeStyleCleanup = loaded.removeStyle
          activeCardComponent.value = loaded.theme.slots.NodeCard ?? BaseNodeCard
          errorDetail.value = null
          status.value = 'ready'
        },
        (error: unknown) => {
          if (unmounted || seq !== loadSeq) {
            return
          }
          activeLoadController = null
          errorKind.value = 'load'
          errorDetail.value = formatError(error)
          status.value = 'error'
        },
      )
    },
    { immediate: true },
  )

  watch(
    () => props.settings,
    () => {
      if (status.value === 'error' && errorKind.value === 'render') {
        errorDetail.value = null
        renderGeneration.value += 1
        status.value = 'ready'
      }
    },
    { deep: true },
  )

  onErrorCaptured((error: unknown) => {
    errorKind.value = 'render'
    errorDetail.value = formatError(error)
    status.value = 'error'
    return false
  })

  onBeforeUnmount(() => {
    unmounted = true
    loadSeq += 1
    abortActiveLoad()
    cleanupActiveStyle()
    if (themeAttrObserver) {
      themeAttrObserver.disconnect()
      themeAttrObserver = null
    }
  })

  return {
    status,
    errorKind,
    errorDetail,
    activeCardComponent,
    renderGeneration,
    sampleNodes,
    resolvedColorMode,
    stageStyleVars,
  }
}
