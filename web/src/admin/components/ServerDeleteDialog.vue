<script setup lang="ts">
import { watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkCheckbox, PkDialog } from '../../ui'
import { useAdminHttp } from '../http'
import type { AdminServer, BatchDeleteOfflineAction } from '../servers'
import { useServerDelete } from '../useServerDelete'

const props = defineProps<{
  open: boolean
  servers: AdminServer[]
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  completed: [summary: {
    allDeleted: boolean
    hasPendingUninstall: boolean
    hasFailures: boolean
    deletedIds: number[]
  }]
}>()

const { t, te } = useI18n()
const adminHttp = useAdminHttp()

const del = useServerDelete({
  http: adminHttp,
  t,
  te,
  onCompleted: (summary) => {
    emit('completed', summary)
  },
})

watch(
  () => [props.open, props.servers] as const,
  ([isOpen, servers]) => {
    if (isOpen) {
      del.openFor(servers)
    }
  },
  { immediate: true },
)

function close() {
  emit('update:open', false)
}

async function onConfirmDelete() {
  const { closeDialog } = await del.submitInitial()
  if (closeDialog) {
    close()
  }
}

async function onOfflineAction(action: BatchDeleteOfflineAction) {
  const { closeDialog } = await del.submitOfflineAction(action)
  if (closeDialog) {
    close()
  }
}
</script>

<template>
  <PkDialog
    :open="open"
    :title="
      del.phase.value === 'confirm'
        ? t('servers.deleteDialog.title')
        : t('servers.deleteDialog.resultTitle')
    "
    @update:open="emit('update:open', $event)"
  >
    <div
      v-if="del.phase.value === 'confirm'"
      class="pk-delete-body"
    >
      <p class="pk-delete-message">
        {{
          del.targets.value.length === 1
            ? t('servers.deleteDialog.confirmSingle', { name: del.targets.value[0]?.name ?? '' })
            : t('servers.deleteDialog.confirmBatch', { count: del.targets.value.length })
        }}
      </p>

      <ul
        v-if="del.targets.value.length > 1"
        class="pk-delete-list"
      >
        <li
          v-for="item in del.targets.value"
          :key="item.id"
          class="pk-delete-list__item"
        >
          {{ item.name }}
        </li>
      </ul>

      <PkCheckbox
        v-model="del.alsoUninstall.value"
        :disabled="del.submitting.value"
        :label="t('servers.deleteDialog.alsoUninstall')"
      />

      <p
        v-if="del.errorMessage.value"
        class="pk-delete-error"
        role="alert"
      >
        {{ del.errorMessage.value }}
      </p>
    </div>

    <div
      v-else
      class="pk-delete-body"
    >
      <section
        v-if="del.results.value.deleted.length > 0"
        class="pk-delete-section"
      >
        <h3 class="pk-delete-section__title">
          {{ t('servers.deleteDialog.deletedHeading') }}
        </h3>
        <ul class="pk-delete-list">
          <li
            v-for="item in del.results.value.deleted"
            :key="item.id"
            class="pk-delete-list__item"
          >
            {{ item.name }}
          </li>
        </ul>
      </section>

      <section
        v-if="del.results.value.pendingUninstall.length > 0"
        class="pk-delete-section"
      >
        <h3 class="pk-delete-section__title">
          {{ t('servers.deleteDialog.pendingHeading') }}
        </h3>
        <ul class="pk-delete-list">
          <li
            v-for="item in del.results.value.pendingUninstall"
            :key="item.id"
            class="pk-delete-list__item"
          >
            {{ item.name }}
          </li>
        </ul>
      </section>

      <section
        v-if="del.hasDisabled.value"
        class="pk-delete-section"
      >
        <h3 class="pk-delete-section__title pk-delete-section__title--danger">
          {{ t('servers.deleteDialog.disabledHeading') }}
        </h3>
        <ul class="pk-delete-list">
          <li
            v-for="item in del.results.value.disabled"
            :key="item.id"
            class="pk-delete-list__item"
          >
            <strong>{{ item.name }}</strong>
            <span class="pk-delete-list__reason">{{ item.reason }}</span>
          </li>
        </ul>
        <p class="pk-delete-hint">
          {{ t('servers.deleteDialog.disabledActionHint') }}
        </p>
      </section>

      <section
        v-if="del.hasFailed.value"
        class="pk-delete-section"
      >
        <h3 class="pk-delete-section__title pk-delete-section__title--danger">
          {{ t('servers.deleteDialog.failedHeading') }}
        </h3>
        <ul class="pk-delete-list">
          <li
            v-for="item in del.results.value.failed"
            :key="item.id"
            class="pk-delete-list__item"
          >
            <strong>{{ item.name }}</strong>
            <span class="pk-delete-list__reason">{{ item.reason }}</span>
          </li>
        </ul>
      </section>

      <section
        v-if="del.hasOffline.value"
        class="pk-delete-section"
      >
        <h3 class="pk-delete-section__title">
          {{ t('servers.deleteDialog.offlineHeading') }}
        </h3>
        <ul class="pk-delete-list">
          <li
            v-for="item in del.results.value.offline"
            :key="item.id"
            class="pk-delete-list__item"
          >
            {{ item.name }}
          </li>
        </ul>
      </section>

      <p
        v-if="del.errorMessage.value"
        class="pk-delete-error"
        role="alert"
      >
        {{ del.errorMessage.value }}
      </p>
    </div>

    <template #footer>
      <template v-if="del.phase.value === 'confirm'">
        <PkButton
          variant="secondary"
          :disabled="del.submitting.value"
          @click="close"
        >
          {{ t('servers.actions.close') }}
        </PkButton>
        <PkButton
          variant="danger"
          :loading="del.submitting.value"
          :disabled="del.submitting.value"
          @click="onConfirmDelete"
        >
          {{ del.submitting.value ? t('servers.actions.deleting') : t('servers.actions.delete') }}
        </PkButton>
      </template>

      <template v-else-if="del.hasOffline.value">
        <PkButton
          variant="secondary"
          :disabled="del.submitting.value"
          @click="close"
        >
          {{ t('servers.actions.cancel') }}
        </PkButton>
        <PkButton
          variant="primary"
          :loading="del.submitting.value"
          :disabled="del.submitting.value"
          @click="onOfflineAction('wait')"
        >
          {{ t('servers.deleteDialog.uninstallWhenOnline') }}
        </PkButton>
        <PkButton
          variant="danger"
          :loading="del.submitting.value"
          :disabled="del.submitting.value"
          @click="onOfflineAction('delete_now')"
        >
          {{ t('servers.deleteDialog.deleteNodeDataNow') }}
        </PkButton>
      </template>

      <template v-else>
        <PkButton
          variant="secondary"
          @click="close"
        >
          {{ t('servers.actions.close') }}
        </PkButton>
      </template>
    </template>
  </PkDialog>
</template>

<style scoped>
.pk-delete-body {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
}

.pk-delete-message {
  margin: 0;
  font-size: var(--pk-text-base);
  color: var(--pk-foreground);
  line-height: 1.5;
  word-break: break-word;
}

.pk-delete-section {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
}

.pk-delete-section__title {
  margin: 0;
  font-size: var(--pk-text-base);
  font-weight: 600;
  color: var(--pk-foreground);
}

.pk-delete-section__title--danger {
  color: var(--pk-danger);
}

.pk-delete-list {
  margin: 0;
  padding-left: var(--pk-space-5);
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  font-size: var(--pk-text-base);
  color: var(--pk-foreground);
}

.pk-delete-list__item {
  word-break: break-word;
}

.pk-delete-list__reason {
  margin-left: var(--pk-space-2);
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
}

.pk-delete-hint {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
}

.pk-delete-error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  word-break: break-word;
}
</style>
