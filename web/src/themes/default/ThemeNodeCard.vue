<script setup lang="ts">
import { useRouter } from '../../theme-sdk'
import type { NodeView } from '../../theme-sdk'
import { isFromInteractiveDescendant } from '../../theme-sdk'
import { usePublicPage } from '../../theme-sdk'

const props = defineProps<{
  node: NodeView
}>()

const router = useRouter()
const host = usePublicPage()

function openDetail(): void {
  void router.push({
    name: 'node-detail',
    params: { id: String(props.node.id) },
  })
}

function onClick(event: MouseEvent): void {
  if (isFromInteractiveDescendant(event.target, event.currentTarget)) return
  openDetail()
}

function onKeydown(event: KeyboardEvent): void {
  if (isFromInteractiveDescendant(event.target, event.currentTarget)) return
  if (event.key === 'Enter' || event.key === ' ') {
    event.preventDefault()
    openDetail()
  }
}
</script>

<template>
  <div
    v-if="host.metaReady.value && host.themeStatus.value !== 'loading' && host.themeStatus.value !== 'error'"
    class="pk-node-card-host"
    role="button"
    tabindex="0"
    :aria-label="node.name"
    :data-node-id="node.id"
    @click="onClick"
    @keydown="onKeydown"
  >
    <component
      :is="host.slots.value.NodeCard"
      :node="node"
    />
  </div>
</template>

<style scoped>
.pk-node-card-host {
  display: grid;
  height: 100%;
  min-width: 0;
  cursor: pointer;
  border-radius: var(--pk-card-radius);
}

.pk-node-card-host:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}
</style>
