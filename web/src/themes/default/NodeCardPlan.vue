<script setup lang="ts">
import type { PlanTag } from './billing'

defineProps<{
  tags: readonly PlanTag[]
}>()
</script>

<template>
  <div class="pk-default-plan">
    <span
      v-for="tag in tags"
      :key="tag.key"
      class="pk-default-plan__tag"
      :class="`pk-default-plan__tag--${tag.color}`"
    >
      {{ tag.text }}
    </span>
  </div>
</template>
