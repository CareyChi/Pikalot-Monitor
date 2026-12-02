<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import type { HistoryRange } from '../../theme-sdk/parse'
import { PkSwitch, PkTabs, type TabItem } from '../../ui'
import NetworkHistoryContent from './NetworkHistoryContent.vue'

const props = defineProps<{
  nodeId: number
  nodeName: string
  isAuthenticated: boolean
}>()

const { t } = useI18n()

const activeRange = ref<HistoryRange>('1d')
const peakShaving = ref(false)

const rangeItems = computed<TabItem[]>(() => [
  {
    value: '1d',
    label: t('nodeDetail.network.range1d'),
  },
  {
    value: '7d',
    label: t('nodeDetail.network.range7d'),
    disabled: !props.isAuthenticated,
  },
  {
    value: '30d',
    label: t('nodeDetail.network.range30d'),
    disabled: !props.isAuthenticated,
  },
])

// 游客仅允许查看 1 天范围；退出登录时自动退回 1 天
watch(
  () => props.isAuthenticated,
  (authed) => {
    if (!authed && activeRange.value !== '1d') {
      activeRange.value = '1d'
    }
  },
  { immediate: true },
)

function onRangeChange(value: string): void {
  if (value !== '1d' && value !== '7d' && value !== '30d') return
  if (!props.isAuthenticated && value !== '1d') return
  activeRange.value = value
}

defineExpose({
  activeRange,
  peakShaving,
  onRangeChange,
})
</script>

<template>
  <section
    class="pk-net-panel"
    :aria-label="t('nodeDetail.tabs.network')"
  >
    <div class="pk-net-toolbar">
      <PkTabs
        :model-value="activeRange"
        :items="rangeItems"
        :aria-label="t('nodeDetail.network.rangeLabel')"
        @update:model-value="onRangeChange"
      />
      <PkSwitch
        v-model="peakShaving"
        :label="t('nodeDetail.network.peakShaving')"
      />
    </div>

    <NetworkHistoryContent
      :key="`${nodeId}:${activeRange}`"
      :node-id="nodeId"
      :node-name="nodeName"
      :range="activeRange"
      :peak-shaving="peakShaving"
    />
  </section>
</template>

<style scoped>
.pk-net-panel {
  /* 网络延迟曲线系列色（全部基于 tokens.css 设计变量，循环 10 色） */
  --pk-net-series-0: var(--pk-badge-blue);
  --pk-net-series-1: var(--pk-status-green);
  --pk-net-series-2: var(--pk-badge-purple);
  --pk-net-series-3: var(--pk-status-orange);
  --pk-net-series-4: var(--pk-badge-pink);
  --pk-net-series-5: var(--pk-status-amber);
  --pk-net-series-6: var(--pk-info);
  --pk-net-series-7: var(--pk-status-red);
  --pk-net-series-8: var(--pk-warning);
  --pk-net-series-9: var(--pk-status-yellow);
  --pk-net-loss-color: var(--pk-status-yellow);

  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
  min-width: 0;
}

.pk-net-toolbar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--pk-space-4);
}
</style>
