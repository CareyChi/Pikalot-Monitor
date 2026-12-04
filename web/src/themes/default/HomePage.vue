<script setup lang="ts">
import { computed } from 'vue'
import { text as t } from '../../theme-sdk'
import { PkEmpty, PkSpinner } from '../../theme-sdk'
import HomeFilterBar from './HomeFilterBar.vue'
import { filterHomeNodes } from '../../theme-sdk'
import { usePublicPage } from '../../theme-sdk'
import ThemeNodeCard from './ThemeNodeCard.vue'

defineOptions({
  name: 'HomePage',
})

const host = usePublicPage()

const filteredNodes = computed(() =>
  filterHomeNodes(host.nodes.value, {
    filter: host.filter.value,
    region: host.selectedRegion.value,
    searchQuery: host.searchQuery.value,
  }),
)

const emptyText = computed(() => {
  if (host.searchQuery.value !== '') return t('public.home.emptySearch')
  if (host.filter.value === 'online') return t('public.home.emptyOnline')
  if (host.filter.value === 'offline') return t('public.home.emptyOffline')
  return t('public.home.empty')
})
</script>

<template>
  <main class="pk-home">
    <section
      v-if="!host.metaReady.value && host.loadError.value"
      class="pk-home__status pk-home__status--error"
      role="alert"
    >
      <p class="pk-home__status-text">
        {{ t('public.home.loadError') }}
      </p>
    </section>

    <section
      v-else-if="!host.metaReady.value || host.themeStatus.value === 'loading'"
      class="pk-home__status"
      role="status"
      aria-live="polite"
    >
      <PkSpinner
        size="md"
        :aria-label="t('public.home.loading')"
      />
      <p class="pk-home__status-text">
        {{ t('public.home.loading') }}
      </p>
    </section>

    <template v-else>
      <component
        :is="host.slots.value.Overview"
        :summary="host.summary.value"
      />

      <HomeFilterBar />

      <section
        v-if="filteredNodes.length > 0"
        class="pk-home__nodes"
        :aria-label="t('public.home.nodeListLabel')"
      >
        <ThemeNodeCard
          v-for="node in filteredNodes"
          :key="node.id"
          :node="node"
        />
      </section>

      <PkEmpty
        v-else
        :text="emptyText"
      />

      <div
        :class="{ 'pk-home__footer--hidden': host.hideFooter.value }"
        :inert="host.hideFooter.value"
      >
        <component :is="host.slots.value.Footer" />
      </div>
    </template>
  </main>
</template>

<style scoped>
.pk-home {
  width: 100%;
  max-width: var(--pk-container-public);
  margin: 0 auto;
  padding: var(--pk-space-5) var(--pk-space-4) var(--pk-space-6);
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-5);
}

.pk-home__footer--hidden {
  visibility: hidden;
}

.pk-home__nodes {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  row-gap: 10px;
  column-gap: var(--pk-space-4, 16px);
  align-items: stretch;
}

.pk-home__status {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--pk-space-3);
  padding: var(--pk-space-6) var(--pk-space-4);
  min-height: 160px;
  color: var(--pk-muted-foreground);
  text-align: center;
}

.pk-home__status--error {
  color: var(--pk-status-red);
}

.pk-home__status-text {
  margin: 0;
  font-size: var(--pk-text-base);
  line-height: 1.5;
  overflow-wrap: anywhere;
}

@media (max-width: 1023px) {
  .pk-home {
    padding-top: var(--pk-space-4);
    gap: var(--pk-space-4);
  }

  .pk-home__nodes {
    grid-template-columns: minmax(0, 1fr);
    row-gap: var(--pk-space-2);
    column-gap: var(--pk-space-2);
  }
}
</style>
