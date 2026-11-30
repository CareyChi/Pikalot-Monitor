<script setup lang="ts">
import { useI18n } from 'vue-i18n'
import { PkButton } from '../../ui'
import type { ConnectionMigration } from '../settings'

defineProps<{
  migration: ConnectionMigration
  retryingAll: boolean
  retryingNodeIds: number[]
  closingAllPorts: boolean
  closingPorts: number[]
}>()

const emit = defineEmits<{
  retryNode: [nodeId: number]
  retryAll: []
  closePort: [port: number]
  closeAllPorts: []
}>()

const { t } = useI18n()
</script>

<template>
  <section
    class="migration-card"
    aria-labelledby="connection-migration-heading"
  >
    <header class="migration-card__header">
      <h2
        id="connection-migration-heading"
        class="migration-card__title"
      >
        {{ t('settings.migration.title') }}
      </h2>
      <PkButton
        v-if="migration.pending.length > 0"
        type="button"
        variant="outline"
        size="sm"
        :loading="retryingAll"
        :disabled="retryingAll"
        @click="emit('retryAll')"
      >
        {{ t('settings.migration.retryAll') }}
      </PkButton>
    </header>

    <div class="migration-card__target">
      <span class="migration-card__section-label">{{ t('settings.migration.targetTitle') }}</span>
      <dl class="migration-card__target-list">
        <div class="migration-card__target-item">
          <dt>{{ t('settings.migration.targetPort') }}</dt>
          <dd class="migration-card__mono">
            {{ migration.target.panel_port }}
          </dd>
        </div>
        <div class="migration-card__target-item">
          <dt>{{ t('settings.migration.targetAddress') }}</dt>
          <dd class="migration-card__mono">
            {{ migration.target.agent_address }}
          </dd>
        </div>
        <div class="migration-card__target-item">
          <dt>{{ t('settings.migration.targetTls') }}</dt>
          <dd>
            {{
              migration.target.agent_tls
                ? t('settings.connectionDialog.tlsEnabled')
                : t('settings.connectionDialog.tlsDisabled')
            }}
          </dd>
        </div>
      </dl>
    </div>

    <div
      v-if="migration.old_ports.length > 0"
      class="migration-card__group"
    >
      <div class="migration-card__group-header">
        <span class="migration-card__section-label">{{ t('settings.migration.oldPortsTitle') }}</span>
        <PkButton
          type="button"
          variant="danger"
          size="sm"
          :loading="closingAllPorts"
          :disabled="closingAllPorts"
          @click="emit('closeAllPorts')"
        >
          {{ t('settings.migration.closeAllPorts') }}
        </PkButton>
      </div>
      <ul class="migration-card__list">
        <li
          v-for="item in migration.old_ports"
          :key="item.port"
          class="migration-card__row"
        >
          <span class="migration-card__row-main migration-card__mono">
            {{ t('settings.migration.portInUse', { port: item.port, count: item.node_count }) }}
          </span>
          <PkButton
            type="button"
            variant="outline"
            size="sm"
            :loading="closingPorts.includes(item.port)"
            :disabled="closingAllPorts || closingPorts.includes(item.port)"
            @click="emit('closePort', item.port)"
          >
            {{ t('settings.migration.closePort') }}
          </PkButton>
        </li>
      </ul>
    </div>

    <div
      v-if="migration.pending.length > 0"
      class="migration-card__group"
    >
      <span class="migration-card__section-label">{{ t('settings.migration.pendingTitle') }}</span>
      <ul class="migration-card__list">
        <li
          v-for="node in migration.pending"
          :key="node.node_id"
          class="migration-card__row migration-card__row--pending"
        >
          <div class="migration-card__node-info">
            <span class="migration-card__node-name">{{ node.name }}</span>
            <span class="migration-card__node-reason">
              {{
                node.reason === 'connect_failed'
                  ? t('settings.migration.reasonConnectFailed')
                  : t('settings.migration.reasonNoResponse')
              }}
            </span>
            <p
              v-if="node.reason === 'connect_failed' && node.detail"
              class="migration-card__node-detail"
            >
              {{ node.detail }}
            </p>
          </div>
          <PkButton
            type="button"
            variant="outline"
            size="sm"
            :loading="retryingNodeIds.includes(node.node_id)"
            :disabled="retryingAll || retryingNodeIds.includes(node.node_id)"
            @click="emit('retryNode', node.node_id)"
          >
            {{ t('settings.migration.retryNode') }}
          </PkButton>
        </li>
      </ul>
    </div>
  </section>
</template>

<style scoped>
.migration-card {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
  padding: var(--pk-space-4);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-lg);
  background-color: var(--pk-card);
}

.migration-card__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  flex-wrap: wrap;
}

.migration-card__title {
  margin: 0;
  font-size: var(--pk-text-md);
  font-weight: 600;
  color: var(--pk-foreground);
}

.migration-card__section-label {
  font-size: var(--pk-text-sm);
  font-weight: 600;
  color: var(--pk-muted-foreground);
}

.migration-card__target {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  padding: var(--pk-space-3);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-muted);
}

.migration-card__target-list {
  margin: 0;
  display: flex;
  flex-wrap: wrap;
  gap: var(--pk-space-2) var(--pk-space-5);
}

.migration-card__target-item {
  display: inline-flex;
  align-items: baseline;
  gap: var(--pk-space-2);
  font-size: var(--pk-text-base);
  min-width: 0;
}

.migration-card__target-item dt {
  color: var(--pk-muted-foreground);
}

.migration-card__target-item dd {
  margin: 0;
  color: var(--pk-foreground);
  font-weight: 500;
  overflow-wrap: anywhere;
}

.migration-card__mono {
  font-variant-numeric: tabular-nums;
}

.migration-card__group {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
}

.migration-card__group-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  flex-wrap: wrap;
}

.migration-card__list {
  margin: 0;
  padding: 0;
  list-style: none;
  display: flex;
  flex-direction: column;
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
}

.migration-card__row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  padding: var(--pk-space-2) var(--pk-space-3);
  border-bottom: 1px solid var(--pk-border);
}

.migration-card__row:last-child {
  border-bottom: 0;
}

.migration-card__row--pending {
  align-items: flex-start;
}

.migration-card__row-main {
  font-size: var(--pk-text-base);
  color: var(--pk-foreground);
  min-width: 0;
  overflow-wrap: anywhere;
}

.migration-card__node-info {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  min-width: 0;
  flex: 1 1 auto;
}

.migration-card__node-name {
  font-size: var(--pk-text-base);
  font-weight: 600;
  color: var(--pk-foreground);
  overflow-wrap: anywhere;
}

.migration-card__node-reason {
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
}

.migration-card__node-detail {
  margin: 0;
  font-family: var(--pk-font-mono);
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
  word-break: break-word;
  overflow-wrap: anywhere;
}
</style>
