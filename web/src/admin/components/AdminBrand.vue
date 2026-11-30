<script setup lang="ts">
import { useI18n } from 'vue-i18n'
import { RouterLink } from 'vue-router'

withDefaults(
  defineProps<{
    to?: string
  }>(),
  {
    to: '/',
  },
)

const { t } = useI18n()
</script>

<template>
  <RouterLink
    :to="to"
    class="pk-admin-brand"
  >
    <span
      class="pk-admin-brand__logo"
      aria-hidden="true"
    >
      <svg
        width="20"
        height="20"
        viewBox="0 0 24 24"
        fill="none"
        xmlns="http://www.w3.org/2000/svg"
      >
        <rect
          x="2"
          y="2"
          width="20"
          height="20"
          rx="5"
          stroke="currentColor"
          stroke-width="2"
        />
        <path
          d="M6 14H9L11 9L13.5 15L15.5 12H18"
          stroke="currentColor"
          stroke-width="2"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
    </span>
    <span class="pk-admin-brand__name">{{ t('admin.siteName') }}</span>
  </RouterLink>
</template>

<style scoped>
.pk-admin-brand {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-2);
  min-width: 0;
  color: var(--pk-foreground);
  text-decoration: none;
  font-size: var(--pk-text-md);
  font-weight: 600;
  line-height: 1.25;
  border-radius: var(--pk-radius-sm);
}

.pk-admin-brand:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-admin-brand__logo {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
  width: 24px;
  height: 24px;
  color: var(--pk-primary);
}

.pk-admin-brand__name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
