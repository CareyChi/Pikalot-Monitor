<script setup lang="ts">
/* 后台列表页通用页头（docs/ui.md §4.1：左上大号粗体约 30px 标题，右上图标按钮组间距 8px） */
defineProps<{
  title: string
}>()
</script>

<template>
  <div class="pk-admin-list-header">
    <h1 class="pk-admin-list-header__title">
      {{ title }}
    </h1>
    <div
      v-if="$slots.actions"
      class="pk-admin-list-header__actions"
    >
      <slot name="actions" />
    </div>
  </div>
</template>

<style scoped>
.pk-admin-list-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-4);
  margin-bottom: var(--pk-space-5);
  flex-wrap: wrap;
}

.pk-admin-list-header__title {
  margin: 0;
  font-size: var(--pk-text-2xl);
  font-weight: 700;
  line-height: 1.2;
  color: var(--pk-foreground);
  min-width: 0;
  word-break: break-word;
}

.pk-admin-list-header__actions {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-2);
  flex-wrap: wrap;
}
</style>
