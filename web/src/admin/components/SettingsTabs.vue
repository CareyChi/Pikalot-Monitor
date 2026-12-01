<script setup lang="ts">
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { PkTabs, type TabItem } from '../../ui'
import { getSettingsTabItems, type SettingsTabKey } from '../navigation'

const props = defineProps<{
  active: SettingsTabKey
}>()

const { t } = useI18n()
const router = useRouter()

const tabs = getSettingsTabItems()

const tabItems = computed<TabItem[]>(() =>
  tabs.map((item) => ({
    value: item.value,
    label: t(item.labelKey),
  })),
)

function onChange(value: string): void {
  if (value === props.active) return
  const target = tabs.find((item) => item.value === value)
  if (target) {
    void router.push(target.to)
  }
}
</script>

<template>
  <PkTabs
    :model-value="active"
    :items="tabItems"
    full-width
    :aria-label="t('settings.tabs.system')"
    @update:model-value="onChange"
  />
</template>
