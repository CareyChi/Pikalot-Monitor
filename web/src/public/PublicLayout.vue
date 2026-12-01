<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, watch } from 'vue'
import { RouterView, useRoute } from 'vue-router'
import { useSessionStore } from '../shared'
import { provideThemeContext } from '../theme-sdk/context'
import PublicHeader from './components/PublicHeader.vue'
import ThemeErrorPage from './components/ThemeErrorPage.vue'
import {
  applyDocumentTitle,
  applyFavicon,
  applySiteLanguage,
  injectCustomCode,
} from './siteMeta'
import { usePublicTheme } from './theme'
import { createPresenceReporter } from './presence'
import { createPublicThemeHost, providePublicHost } from './themeHost'

const session = useSessionStore()
const route = useRoute()

usePublicTheme()

const host = createPublicThemeHost({ session })
const presence = createPresenceReporter()
provideThemeContext(host.themeContext)
providePublicHost(host)

let unmounted = false

function resolveCurrentNodeName(): string | null {
  if (route.name !== 'node-detail') return null
  const rawId = Array.isArray(route.params.id) ? route.params.id[0] : route.params.id
  const nodeId = Number(rawId)
  if (!Number.isInteger(nodeId)) return null
  return host.nodes.value.find((item) => item.id === nodeId)?.name ?? null
}

watch(
  () => host.site.value?.language,
  (language) => {
    applySiteLanguage(language)
  },
)

watch(
  [
    () => host.site.value?.name ?? '',
    () => route.name,
    () => route.params.id,
    () => host.nodes.value,
  ],
  ([siteName]) => {
    applyDocumentTitle(siteName, resolveCurrentNodeName())
  },
)

watch(
  () => host.metaReady.value,
  (ready) => {
    if (!ready) return
    injectCustomCode(host.site.value?.customCode ?? '')
    void nextTick(() => {
      if (!unmounted) {
        host.ensureExtensionsLoaded()
      }
    })
  },
)

watch(
  () => host.themeStatus.value,
  (status) => {
    if (status !== 'ready' && status !== 'fallback') return
    if (!host.metaReady.value) return
    void nextTick(() => {
      if (!unmounted) {
        host.ensureExtensionsLoaded()
      }
    })
  },
)

watch(
  () => route.fullPath,
  () => {
    if (!host.metaReady.value) return
    void nextTick(() => {
      if (!unmounted) {
        host.ensureExtensionsLoaded()
      }
    })
  },
)

onMounted(() => {
  applyFavicon()
  presence.start()
  void session
    .ensureInitialized()
    .catch(() => null)
    .then(() => {
      if (!unmounted) {
        host.start()
      }
    })
})

onBeforeUnmount(() => {
  unmounted = true
  presence.dispose()
  host.dispose()
})
</script>

<template>
  <div
    :class="[{ 'pk-theme': host.themeStatus.value !== 'error' }, 'pk-public-shell']"
  >
    <ThemeErrorPage v-if="host.themeStatus.value === 'error'" />
    <template v-else>
      <PublicHeader />
      <RouterView />
    </template>
  </div>
</template>

<style scoped>
.pk-public-shell {
  --pk-card-radius: var(--pk-radius-card);
  min-height: 100vh;
  background-color: var(--pk-background);
  color: var(--pk-foreground);
}
</style>
