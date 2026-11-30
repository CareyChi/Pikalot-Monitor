<script setup lang="ts">
import 'flag-icons/css/flag-icons.min.css'
import { computed } from 'vue'
import { getRegionFlagClass } from './regions'

const props = defineProps<{
  region: string | null | undefined
}>()

const flagClasses = computed(() => getRegionFlagClass(props.region))
</script>

<template>
  <span
    v-if="flagClasses"
    :class="flagClasses"
    aria-hidden="true"
  />
</template>
