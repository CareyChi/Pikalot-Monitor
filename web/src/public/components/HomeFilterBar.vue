<script setup lang="ts">
import { Search, X } from '@lucide/vue'
import { TabsList, TabsRoot, TabsTrigger } from 'reka-ui'
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch, type ComponentPublicInstance, type CSSProperties } from 'vue'
import { useI18n } from 'vue-i18n'
import type { Locale } from '../../i18n'
import { RegionFlag } from '../../theme-sdk'
import { usePublicHost } from '../themeHost'
import { extractRegionTabs } from './nodeFilter'

defineOptions({
  name: 'HomeFilterBar',
})

const ALL_REGION_VALUE = '__all__'

const { t, locale } = useI18n()
const host = usePublicHost()

const inputText = ref(host.searchQuery.value)
const isComposing = ref(false)

watch(
  () => host.searchQuery.value,
  (nextQuery) => {
    if (nextQuery !== inputText.value.trim()) {
      inputText.value = nextQuery
    }
  },
)

watch(
  () => host.filterResetVersion.value,
  () => {
    inputText.value = ''
  },
  { flush: 'sync' },
)

const currentLocale = computed<Locale>(() => (locale.value === 'en' ? 'en' : 'zh-CN'))

const regionTabs = computed(() => extractRegionTabs(host.nodes.value, currentLocale.value))

const activeTabValue = computed(() => host.selectedRegion.value || ALL_REGION_VALUE)

export interface IndicatorRect {
  left: number
  top: number
  width: number
  height: number
  visible: boolean
}

const tabsListRef = ref<ComponentPublicInstance | HTMLElement | null>(null)
const indicatorRect = ref<IndicatorRect>({
  left: 0,
  top: 0,
  width: 0,
  height: 0,
  visible: false,
})
const indicatorAnimated = ref(false)
let resizeObserver: ResizeObserver | null = null

function getTabsListEl(): HTMLElement | null {
  const target = tabsListRef.value
  if (!target) return null
  if (typeof HTMLElement !== 'undefined' && target instanceof HTMLElement) {
    return target
  }
  const el = (target as ComponentPublicInstance).$el
  return typeof HTMLElement !== 'undefined' && el instanceof HTMLElement ? el : null
}

function updateIndicator(animate = false, listEl?: HTMLElement | null): void {
  const container = listEl ?? getTabsListEl()
  if (!container) {
    indicatorRect.value = { left: 0, top: 0, width: 0, height: 0, visible: false }
    return
  }
  const activeEl = container.querySelector<HTMLElement>('.pk-region-tab--active')
  if (!activeEl || activeEl.offsetWidth <= 0 || activeEl.offsetHeight <= 0) {
    indicatorRect.value = { left: 0, top: 0, width: 0, height: 0, visible: false }
    return
  }
  indicatorAnimated.value = animate && indicatorRect.value.visible
  indicatorRect.value = {
    left: activeEl.offsetLeft,
    top: activeEl.offsetTop,
    width: activeEl.offsetWidth,
    height: activeEl.offsetHeight,
    visible: true,
  }
}

const indicatorStyle = computed<CSSProperties>(() => {
  const rect = indicatorRect.value
  if (!rect.visible) {
    return {
      opacity: 0,
      width: '0px',
      height: '0px',
      transform: 'translate3d(0px, 0px, 0)',
    }
  }
  return {
    opacity: 1,
    width: `${rect.width}px`,
    height: `${rect.height}px`,
    transform: `translate3d(${rect.left}px, ${rect.top}px, 0)`,
  }
})

watch(activeTabValue, () => {
  void nextTick(() => updateIndicator(true))
})

watch([regionTabs, currentLocale], () => {
  void nextTick(() => updateIndicator(false))
})

onMounted(() => {
  void nextTick(() => {
    const container = getTabsListEl()
    updateIndicator(false, container)
    if (container && typeof ResizeObserver !== 'undefined') {
      resizeObserver = new ResizeObserver(() => {
        updateIndicator(false, container)
      })
      resizeObserver.observe(container)
    }
  })
})

onBeforeUnmount(() => {
  resizeObserver?.disconnect()
  resizeObserver = null
})

function onSelectRegion(value: string | number): void {
  const next = String(value)
  host.setSelectedRegion(next === ALL_REGION_VALUE ? '' : next)
}

function submitSearch(): void {
  host.setSearchQuery(inputText.value)
}

function clearSearch(): void {
  inputText.value = ''
  if (host.searchQuery.value !== '') {
    host.setSearchQuery('')
  }
}

function setInputValue(value: string): void {
  inputText.value = value
}

function onInput(event: Event): void {
  const target = event.target as HTMLInputElement
  inputText.value = target.value
}

function onCompositionStart(): void {
  isComposing.value = true
}

function onCompositionEnd(): void {
  isComposing.value = false
}

function onKeydown(event: KeyboardEvent): void {
  if (event.key === 'Enter' && !event.isComposing && !isComposing.value) {
    event.preventDefault()
    submitSearch()
  }
}

defineExpose({
  inputText,
  submitSearch,
  clearSearch,
  setInputValue,
  onSelectRegion,
  indicatorRect,
  indicatorStyle,
  indicatorAnimated,
  updateIndicator,
})
</script>

<template>
  <div class="pk-filter-bar">
    <div class="pk-search">
      <input
        type="text"
        class="pk-search-input"
        :value="inputText"
        :placeholder="t('public.home.searchPlaceholder')"
        :aria-label="t('public.home.searchInputLabel')"
        autocomplete="off"
        @input="onInput"
        @compositionstart="onCompositionStart"
        @compositionend="onCompositionEnd"
        @keydown="onKeydown"
      >
      <div class="pk-search__actions">
        <button
          v-if="inputText.length > 0"
          type="button"
          class="pk-search-clear"
          :aria-label="t('public.home.searchClear')"
          @click="clearSearch"
        >
          <X
            :size="14"
            aria-hidden="true"
          />
        </button>
        <button
          type="button"
          class="pk-search-button"
          :aria-label="t('public.home.searchButton')"
          @click="submitSearch"
        >
          <Search
            :size="15"
            aria-hidden="true"
          />
        </button>
      </div>
    </div>

    <TabsRoot
      class="pk-region-tabs-root"
      :model-value="activeTabValue"
      @update:model-value="onSelectRegion"
    >
      <TabsList
        ref="tabsListRef"
        class="pk-region-tabs"
        :aria-label="t('public.home.regionTabsLabel')"
      >
        <span
          class="pk-region-tabs__indicator"
          :class="{ 'pk-region-tabs__indicator--animated': indicatorAnimated }"
          :style="indicatorStyle"
          aria-hidden="true"
        />
        <TabsTrigger
          :value="ALL_REGION_VALUE"
          class="pk-region-tab"
          :class="{ 'pk-region-tab--active': activeTabValue === ALL_REGION_VALUE }"
        >
          <span class="pk-region-tab__label">{{ t('public.home.allRegions') }}</span>
        </TabsTrigger>
        <TabsTrigger
          v-for="tab in regionTabs"
          :key="tab.code"
          :value="tab.code"
          class="pk-region-tab"
          :class="{ 'pk-region-tab--active': activeTabValue === tab.code }"
        >
          <RegionFlag
            :region="tab.code"
            class="pk-region-tab__flag"
          />
          <span class="pk-region-tab__label">{{ tab.label }}</span>
        </TabsTrigger>
      </TabsList>
    </TabsRoot>
  </div>
</template>

<style scoped>
.pk-filter-bar {
  display: flex;
  align-items: center;
  gap: var(--pk-space-3);
  min-width: 0;
  width: 100%;
}

.pk-search {
  position: relative;
  display: flex;
  align-items: center;
  flex: 0 0 220px;
  min-width: 0;
  height: var(--pk-control-height-sm);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-pill);
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  transition: border-color var(--pk-transition-fast) ease, box-shadow var(--pk-transition-fast) ease;
}

.pk-search:focus-within {
  border-color: var(--pk-primary);
  box-shadow: var(--pk-focus-ring);
}

.pk-search-input {
  flex: 1 1 auto;
  min-width: 0;
  width: 100%;
  height: 100%;
  padding: 0 var(--pk-space-2) 0 var(--pk-space-3);
  border: 0;
  background: transparent;
  outline: none;
  font-size: var(--pk-text-sm);
  color: var(--pk-foreground);
}

.pk-search-input::placeholder {
  color: var(--pk-muted-foreground);
}

.pk-search__actions {
  display: inline-flex;
  align-items: center;
  flex-shrink: 0;
  gap: 2px;
  padding-right: var(--pk-space-1);
}

.pk-search-clear,
.pk-search-button {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 28px;
  height: 28px;
  padding: 0;
  border: 0;
  border-radius: var(--pk-radius-pill);
  background: transparent;
  color: var(--pk-muted-foreground);
  cursor: pointer;
  transition: color var(--pk-transition-fast) ease, background-color var(--pk-transition-fast) ease;
}

.pk-search-clear:hover,
.pk-search-button:hover {
  color: var(--pk-foreground);
  background-color: var(--pk-hover-bg);
}

.pk-search-clear:focus-visible,
.pk-search-button:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-region-tabs-root {
  flex: 1 1 auto;
  min-width: 0;
  max-width: 100%;
}

.pk-region-tabs {
  position: relative;
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-1);
  max-width: 100%;
  padding: 3px;
  border-radius: var(--pk-radius-pill);
  background-color: var(--pk-muted);
  overflow-x: auto;
  scrollbar-width: none;
}

.pk-region-tabs::-webkit-scrollbar {
  display: none;
}

.pk-region-tabs__indicator {
  position: absolute;
  top: 0;
  left: 0;
  z-index: 0;
  border-radius: var(--pk-radius-pill);
  background-color: var(--pk-tab-active-bg);
  box-shadow: var(--pk-tab-active-shadow);
  pointer-events: none;
  will-change: transform, width;
}

.pk-region-tabs__indicator--animated {
  transition: transform 500ms ease-in-out, width 500ms ease-in-out;
}

.pk-region-tab {
  position: relative;
  z-index: 1;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
  padding: 8px 10px;
  border: 0;
  border-radius: var(--pk-radius-pill);
  background: transparent;
  color: var(--pk-muted-foreground);
  font-size: 13px;
  font-weight: 600;
  line-height: 1.5;
  white-space: nowrap;
  cursor: pointer;
  transition: color 500ms ease-in-out;
}

.pk-region-tab:hover:not(.pk-region-tab--active) {
  color: var(--pk-foreground);
}

.pk-region-tab--active {
  color: var(--pk-foreground);
}

.pk-region-tab:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-region-tab__flag {
  flex-shrink: 0;
}

.pk-region-tab__label {
  white-space: nowrap;
}

@media (max-width: 1023px) {
  .pk-filter-bar {
    flex-direction: column;
    align-items: stretch;
    gap: var(--pk-space-2);
  }

  .pk-search {
    flex: 0 0 auto;
    width: 100%;
  }

  .pk-region-tabs-root {
    width: 100%;
  }

  .pk-region-tabs {
    display: flex;
    width: 100%;
  }
}

@media (prefers-reduced-motion: reduce) {
  .pk-search,
  .pk-search-clear,
  .pk-search-button,
  .pk-region-tabs__indicator,
  .pk-region-tab {
    transition: none;
  }
}
</style>
