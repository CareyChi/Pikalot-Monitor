<script setup lang="ts">
import { watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkDialog } from '../../ui'
import { useAdminHttp } from '../http'
import type { AdminServer } from '../servers'
import type { BatchOperationSummary } from '../useServerBatchConfig'
import { useServerForceUpdate } from '../useServerForceUpdate'

const props = defineProps<{
  open: boolean
  servers: AdminServer[]
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  completed: [summary: BatchOperationSummary]
}>()

const { t, te } = useI18n()
const adminHttp = useAdminHttp()

const forceUpdate = useServerForceUpdate({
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
      forceUpdate.openFor(servers)
    }
  },
  { immediate: true },
)

function close() {
  emit('update:open', false)
}

async function onConfirm() {
  const { closeDialog } = await forceUpdate.submit()
  if (closeDialog) {
    close()
  }
}
</script>

<template>
  <PkDialog
    :open="open"
    :title="
      forceUpdate.phase.value === 'confirm'
        ? t('servers.forceUpdateDialog.title')
        : t('servers.forceUpdateDialog.resultTitle')
    "
    @update:open="emit('update:open', $event)"
  >
    <div
      v-if="forceUpdate.phase.value === 'confirm'"
      class="pk-force-update-body"
    >
      <p class="pk-force-update-message">
        {{ t('servers.forceUpdateDialog.confirmBatch', { count: forceUpdate.targets.value.length }) }}
      </p>

      <ul class="pk-force-update-list">
        <li
          v-for="item in forceUpdate.targets.value"
          :key="item.id"
          class="pk-force-update-list__item"
        >
          {{ item.name }}
        </li>
      </ul>

      <p
        v-if="forceUpdate.errorMessage.value"
        class="pk-force-update-error"
        role="alert"
      >
        {{ forceUpdate.errorMessage.value }}
      </p>
    </div>

    <div
      v-else
      class="pk-force-update-body"
    >
      <section
        v-if="forceUpdate.succeeded.value.length > 0"
        class="pk-force-update-section"
      >
        <h3 class="pk-force-update-section__title">
          {{ t('servers.forceUpdateDialog.succeededHeading') }}
        </h3>
        <ul class="pk-force-update-list">
          <li
            v-for="item in forceUpdate.succeeded.value"
            :key="item.id"
            class="pk-force-update-list__item"
          >
            {{ item.name }}
          </li>
        </ul>
      </section>

      <section
        v-if="forceUpdate.failed.value.length > 0"
        class="pk-force-update-section"
      >
        <h3 class="pk-force-update-section__title pk-force-update-section__title--danger">
          {{ t('servers.forceUpdateDialog.failedHeading') }}
        </h3>
        <ul class="pk-force-update-list">
          <li
            v-for="item in forceUpdate.failed.value"
            :key="item.id"
            class="pk-force-update-list__item"
          >
            <strong>{{ item.name }}</strong>
            <span class="pk-force-update-list__reason">{{ item.reason }}</span>
          </li>
        </ul>
      </section>
    </div>

    <template #footer>
      <template v-if="forceUpdate.phase.value === 'confirm'">
        <PkButton
          variant="secondary"
          :disabled="forceUpdate.submitting.value"
          @click="close"
        >
          {{ t('servers.actions.close') }}
        </PkButton>
        <PkButton
          variant="primary"
          :loading="forceUpdate.submitting.value"
          :disabled="forceUpdate.submitting.value"
          @click="onConfirm"
        >
          {{
            forceUpdate.submitting.value
              ? t('servers.actions.submitting')
              : t('servers.actions.submit')
          }}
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
.pk-force-update-body {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
}

.pk-force-update-message {
  margin: 0;
  font-size: var(--pk-text-base);
  color: var(--pk-foreground);
  line-height: 1.5;
  word-break: break-word;
}

.pk-force-update-section {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
}

.pk-force-update-section__title {
  margin: 0;
  font-size: var(--pk-text-base);
  font-weight: 600;
  color: var(--pk-foreground);
}

.pk-force-update-section__title--danger {
  color: var(--pk-danger);
}

.pk-force-update-list {
  margin: 0;
  padding-left: var(--pk-space-5);
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  font-size: var(--pk-text-base);
  color: var(--pk-foreground);
}

.pk-force-update-list__item {
  word-break: break-word;
}

.pk-force-update-list__reason {
  margin-left: var(--pk-space-2);
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
}

.pk-force-update-error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  word-break: break-word;
}
</style>
