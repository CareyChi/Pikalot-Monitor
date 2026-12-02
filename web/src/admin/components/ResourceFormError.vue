<script setup lang="ts">
import { onMounted, ref } from 'vue'

defineProps<{ message: string }>()
const element = ref<HTMLParagraphElement | null>(null)

onMounted(() => { element.value?.focus() })
</script>

<template>
  <p
    ref="element"
    class="pk-resource-error"
    role="alert"
    tabindex="-1"
  >
    {{ message }}
  </p>
</template>
