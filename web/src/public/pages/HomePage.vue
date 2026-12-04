<script setup lang="ts">
import { usePublicHost } from '../themeHost'
const host = usePublicHost()
</script>
<template><component :is="host.slots.value.Home" /></template>
