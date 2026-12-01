<script setup lang="ts">
import { AlertTriangle } from '@lucide/vue'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { RouterLink } from 'vue-router'
import { usePublicHost } from '../themeHost'

defineOptions({
  name: 'ThemeErrorPage',
})

const { t } = useI18n()
const host = usePublicHost()

const isAuthenticated = computed(() => host.mode.value === 'auth')

const adminEntry = computed(() =>
  isAuthenticated.value
    ? { to: '/admin/servers', label: t('public.header.admin') }
    : { to: '/login', label: t('public.header.login') },
)

const errorDetail = computed(() => host.themeErrorDetail.value)
</script>

<template>
  <main class="pk-theme-error">
    <section
      class="pk-theme-error__card"
      role="alert"
    >
      <div
        class="pk-theme-error__icon"
        aria-hidden="true"
      >
        <AlertTriangle :size="24" />
      </div>

      <h1 class="pk-theme-error__title">
        {{ t('public.themeError.title') }}
      </h1>

      <div
        v-if="errorDetail"
        class="pk-theme-error__detail-box"
      >
        <p class="pk-theme-error__detail-label">
          {{ t('public.themeError.detailLabel') }}
        </p>
        <pre class="pk-theme-error__detail">{{ errorDetail }}</pre>
      </div>

      <div class="pk-theme-error__actions">
        <RouterLink
          :to="adminEntry.to"
          class="pk-theme-error__link"
        >
          {{ adminEntry.label }}
        </RouterLink>
      </div>
    </section>
  </main>
</template>

<style scoped>
.pk-theme-error {
  min-height: 100vh;
  width: 100%;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: var(--pk-space-6) var(--pk-space-4);
  background-color: var(--pk-background);
  color: var(--pk-foreground);
}

.pk-theme-error__card {
  width: 100%;
  max-width: 480px;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--pk-space-4);
  padding: var(--pk-space-6);
  background-color: var(--pk-card);
  border: 1px solid var(--pk-card-ring);
  border-radius: var(--pk-radius-card);
  box-shadow: var(--pk-card-shadow);
  text-align: center;
}

.pk-theme-error__icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 44px;
  height: 44px;
  border-radius: var(--pk-radius-pill);
  background-color: var(--pk-muted);
  color: var(--pk-danger);
  flex-shrink: 0;
}

.pk-theme-error__title {
  margin: 0;
  font-size: var(--pk-text-lg);
  font-weight: 600;
  line-height: 1.35;
  color: var(--pk-foreground);
  overflow-wrap: anywhere;
}

.pk-theme-error__detail-box {
  width: 100%;
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  text-align: left;
}

.pk-theme-error__detail-label {
  margin: 0;
  font-size: var(--pk-text-sm);
  font-weight: 500;
  color: var(--pk-muted-foreground);
}

.pk-theme-error__detail {
  margin: 0;
  padding: var(--pk-space-3);
  border-radius: var(--pk-radius-md);
  border: 1px solid var(--pk-border);
  background-color: var(--pk-muted);
  color: var(--pk-foreground);
  font-family: var(--pk-font-mono);
  font-size: var(--pk-text-sm);
  line-height: 1.5;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  word-break: break-word;
  max-height: 240px;
  overflow-y: auto;
}

.pk-theme-error__actions {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 100%;
}

.pk-theme-error__link {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-height: var(--pk-control-height-sm);
  padding: 0 var(--pk-space-4);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-primary);
  color: var(--pk-primary-fg);
  font-size: var(--pk-text-base);
  font-weight: 500;
  text-decoration: none;
  transition: opacity var(--pk-transition-fast) ease;
}

.pk-theme-error__link:hover {
  opacity: 0.9;
}

.pk-theme-error__link:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

@media (prefers-reduced-motion: reduce) {
  .pk-theme-error__link {
    transition: none;
  }
}
</style>
