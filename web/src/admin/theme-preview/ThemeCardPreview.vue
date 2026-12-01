<script setup lang="ts">
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import type { ThemeSettings } from '../../theme-sdk'
import { PkSpinner } from '../../ui'
import type { ThemePreviewTarget } from './types'
import { useThemeCardPreview } from './useThemeCardPreview'

defineOptions({
  name: 'ThemeCardPreview',
})

const props = defineProps<{
  theme: ThemePreviewTarget
  settings?: ThemeSettings
}>()

const { t } = useI18n()

const {
  status,
  errorKind,
  errorDetail,
  activeCardComponent,
  renderGeneration,
  sampleNodes,
  resolvedColorMode,
  stageStyleVars,
} = useThemeCardPreview(props)

const errorTitle = computed(() =>
  errorKind.value === 'load' ? t('themePreview.loadError') : t('themePreview.renderError'),
)
</script>

<template>
  <section
    class="pk-theme-preview"
    :aria-label="t('themePreview.regionLabel')"
  >
    <div
      v-if="status === 'loading'"
      class="pk-theme-preview__status"
      role="status"
      aria-live="polite"
    >
      <PkSpinner
        size="md"
        :aria-label="t('themePreview.loading')"
      />
      <p class="pk-theme-preview__status-text">
        {{ t('themePreview.loading') }}
      </p>
    </div>

    <div
      v-else-if="status === 'error'"
      class="pk-theme-preview__error"
      role="alert"
    >
      <p class="pk-theme-preview__error-title">
        {{ errorTitle }}
      </p>
      <p
        v-if="errorDetail"
        class="pk-theme-preview__error-detail"
      >
        {{ errorDetail }}
      </p>
    </div>

    <div
      v-else
      class="pk-theme-preview__stage pk-theme"
      :data-theme="resolvedColorMode"
      :style="stageStyleVars"
    >
      <div
        :key="`${theme.id}:${renderGeneration}`"
        class="pk-theme-preview__grid"
      >
        <div
          v-for="node in sampleNodes"
          :key="node.id"
          class="pk-theme-preview__item"
        >
          <component
            :is="activeCardComponent"
            :node="node"
          />
        </div>
      </div>
    </div>
  </section>
</template>

<style scoped>
.pk-theme-preview {
  width: 100%;
  min-width: 0;
  isolation: isolate;
}

.pk-theme-preview__stage {
  --pk-card-radius: var(--pk-radius-card);
  width: 100%;
  min-width: 0;
  padding: var(--pk-space-3);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-lg);
  background-color: var(--pk-background);
  color: var(--pk-foreground);
  box-sizing: border-box;
}

.pk-theme-preview__grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--pk-space-2);
  align-items: stretch;
}

.pk-theme-preview__item {
  min-width: 0;
  display: flex;
}

.pk-theme-preview__item > :deep(*) {
  width: 100%;
}

.pk-theme-preview__status {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--pk-space-2);
  min-height: 120px;
  padding: var(--pk-space-5) var(--pk-space-4);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-lg);
  background-color: var(--pk-card);
  color: var(--pk-muted-foreground);
  text-align: center;
}

.pk-theme-preview__status-text {
  margin: 0;
  font-size: var(--pk-text-base);
  line-height: 1.5;
}

.pk-theme-preview__error {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  padding: var(--pk-space-4);
  border: 1px solid var(--pk-status-red);
  border-radius: var(--pk-radius-lg);
  background-color: var(--pk-card);
  color: var(--pk-status-red);
}

.pk-theme-preview__error-title {
  margin: 0;
  font-size: var(--pk-text-base);
  font-weight: 600;
  line-height: 1.5;
}

.pk-theme-preview__error-detail {
  margin: 0;
  font-size: var(--pk-text-sm);
  line-height: 1.5;
  color: var(--pk-foreground);
  overflow-wrap: anywhere;
  word-break: break-word;
}

@media (max-width: 1023px) {
  .pk-theme-preview__grid {
    grid-template-columns: minmax(0, 1fr);
  }
}

@media (prefers-reduced-motion: reduce) {
  .pk-theme-preview *,
  .pk-theme-preview *::before,
  .pk-theme-preview *::after {
    transition-duration: 0.01ms !important;
    animation-duration: 0.01ms !important;
  }
}
</style>
