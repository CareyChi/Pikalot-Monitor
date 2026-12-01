<script setup lang="ts">
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronLeft, ChevronRight } from '@lucide/vue'

const props = withDefaults(
  defineProps<{
    total: number
    page: number
    totalPages: number
    disabled?: boolean
  }>(),
  {
    disabled: false,
  },
)

const emit = defineEmits<{
  'update:page': [page: number]
}>()

const { t } = useI18n()

const pageNumbers = computed<Array<number | 'ellipsis'>>(() => {
  const total = Math.max(1, props.totalPages)
  const current = Math.min(Math.max(1, props.page), total)
  if (total <= 7) {
    return Array.from({ length: total }, (_, index) => index + 1)
  }

  const pages: Array<number | 'ellipsis'> = [1]
  const start = Math.max(2, current - 1)
  const end = Math.min(total - 1, current + 1)

  if (start > 2) {
    pages.push('ellipsis')
  }
  for (let p = start; p <= end; p += 1) {
    pages.push(p)
  }
  if (end < total - 1) {
    pages.push('ellipsis')
  }
  pages.push(total)
  return pages
})

const canPrev = computed(() => !props.disabled && props.page > 1)
const canNext = computed(() => !props.disabled && props.page < props.totalPages)

function go(nextPage: number): void {
  if (props.disabled) return
  if (nextPage < 1 || nextPage > props.totalPages || nextPage === props.page) return
  emit('update:page', nextPage)
}
</script>

<template>
  <div class="pk-admin-pagination">
    <div class="pk-admin-pagination__total">
      {{ t('settings.pagination.total', { total }) }}
    </div>

    <nav
      class="pk-admin-pagination__nav"
      :aria-label="t('settings.pagination.navLabel')"
    >
      <button
        type="button"
        class="pk-admin-pagination__btn pk-admin-pagination__nav-btn"
        :disabled="!canPrev"
        @click="go(page - 1)"
      >
        <ChevronLeft
          :size="15"
          aria-hidden="true"
        />
        <span>{{ t('settings.pagination.previous') }}</span>
      </button>

      <template
        v-for="(item, index) in pageNumbers"
        :key="item === 'ellipsis' ? `ellipsis-${index}` : `page-${item}`"
      >
        <span
          v-if="item === 'ellipsis'"
          class="pk-admin-pagination__ellipsis"
          aria-hidden="true"
        >…</span>
        <button
          v-else
          type="button"
          class="pk-admin-pagination__btn pk-admin-pagination__page"
          :class="{ 'pk-admin-pagination__page--active': item === page }"
          :disabled="disabled"
          :aria-current="item === page ? 'page' : undefined"
          @click="go(item)"
        >
          {{ item }}
        </button>
      </template>

      <button
        type="button"
        class="pk-admin-pagination__btn pk-admin-pagination__nav-btn"
        :disabled="!canNext"
        @click="go(page + 1)"
      >
        <span>{{ t('settings.pagination.next') }}</span>
        <ChevronRight
          :size="15"
          aria-hidden="true"
        />
      </button>
    </nav>

    <div
      class="pk-admin-pagination__spacer"
      aria-hidden="true"
    />
  </div>
</template>

<style scoped>
.pk-admin-pagination {
  display: grid;
  grid-template-columns: 1fr auto 1fr;
  align-items: center;
  gap: var(--pk-space-3);
  padding-top: var(--pk-space-4);
}

.pk-admin-pagination__total {
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
  font-variant-numeric: tabular-nums;
}

.pk-admin-pagination__nav {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: var(--pk-space-1);
  flex-wrap: wrap;
}

.pk-admin-pagination__btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: var(--pk-space-1);
  min-height: 32px;
  padding: 0 var(--pk-space-2);
  border-radius: var(--pk-radius-md);
  border: 1px solid transparent;
  background: transparent;
  color: var(--pk-foreground);
  font-size: var(--pk-text-sm);
  cursor: pointer;
  transition: background-color var(--pk-transition-fast) ease,
    border-color var(--pk-transition-fast) ease,
    color var(--pk-transition-fast) ease;
}

.pk-admin-pagination__btn:hover:not(:disabled) {
  background-color: var(--pk-muted);
}

.pk-admin-pagination__btn:focus-visible {
  outline: 2px solid var(--pk-primary);
  outline-offset: 2px;
}

.pk-admin-pagination__btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

.pk-admin-pagination__page {
  min-width: 32px;
  font-variant-numeric: tabular-nums;
}

.pk-admin-pagination__page--active {
  border-color: var(--pk-border);
  background-color: var(--pk-card);
  font-weight: 600;
}

.pk-admin-pagination__ellipsis {
  padding: 0 var(--pk-space-1);
  color: var(--pk-muted-foreground);
  font-size: var(--pk-text-sm);
}

.pk-admin-pagination__spacer {
  min-width: 0;
}

@media (max-width: 640px) {
  .pk-admin-pagination {
    grid-template-columns: 1fr;
    justify-items: center;
  }

  .pk-admin-pagination__spacer {
    display: none;
  }
}

@media (prefers-reduced-motion: reduce) {
  .pk-admin-pagination__btn {
    transition: none;
  }
}
</style>
