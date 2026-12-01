<script setup lang="ts">
import { computed } from 'vue'
import defaultThemeManifest from '../../themes/default/theme.json'
import { usePublicHost } from '../themeHost'

const host = usePublicHost()

const panelVersion = computed(() => {
  const value = host.panelVersion.value?.trim() ?? ''
  return value.length > 0 ? value : null
})

const themeInfo = computed<{ name: string; version: string } | null>(() => {
  if (host.themeStatus.value === 'fallback') {
    return {
      name: defaultThemeManifest.name,
      version: defaultThemeManifest.version,
    }
  }
  const meta = host.themeContext.hostTheme.value
  if (!meta) return null
  return {
    name: meta.name,
    version: meta.version,
  }
})
</script>

<template>
  <footer class="pk-footer-mount pk-footer">
    <div class="pk-footer__left">
      <span class="pk-footer__copyright">© Pikalot Monitor</span>
      <span
        v-if="panelVersion"
        class="pk-footer__version"
      >
        {{ panelVersion }}
      </span>
    </div>

    <div
      v-if="themeInfo"
      class="pk-footer__right"
    >
      <span class="pk-footer__theme">{{ themeInfo.name }}</span>
      <span class="pk-footer__theme-version">{{ themeInfo.version }}</span>
    </div>
  </footer>
</template>

<style scoped>
.pk-footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: var(--pk-space-2) var(--pk-space-4);
  padding: var(--pk-space-4) 0 var(--pk-space-2);
  font-size: var(--pk-text-sm);
  line-height: 1.5;
  color: var(--pk-muted-foreground);
  font-variant-numeric: tabular-nums;
}

.pk-footer__left,
.pk-footer__right {
  display: inline-flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--pk-space-2);
  min-width: 0;
  overflow-wrap: anywhere;
}
</style>
