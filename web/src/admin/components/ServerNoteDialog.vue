<script setup lang="ts">
import { useI18n } from 'vue-i18n'
import { PkButton, PkDialog } from '../../ui'
import type { AdminServer } from '../servers'

defineProps<{
  open: boolean
  server: AdminServer | null
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
}>()

const { t } = useI18n()

function close() {
  emit('update:open', false)
}
</script>

<template>
  <PkDialog
    :open="open"
    :title="server ? `${t('servers.noteDialog.title')} - ${server.name}` : t('servers.noteDialog.title')"
    @update:open="emit('update:open', $event)"
  >
    <div
      v-if="server"
      class="pk-note-dialog"
    >
      <section class="pk-note-dialog__section">
        <h3 class="pk-note-dialog__heading">
          {{ t('servers.noteDialog.privateNote') }}
        </h3>
        <pre
          v-if="server.private_note"
          class="pk-note-dialog__content"
        >{{ server.private_note }}</pre>
        <p
          v-else
          class="pk-note-dialog__empty"
        >
          {{ t('servers.noteDialog.empty') }}
        </p>
      </section>

      <section class="pk-note-dialog__section">
        <h3 class="pk-note-dialog__heading">
          {{ t('servers.noteDialog.publicNote') }}
        </h3>
        <pre
          v-if="server.public_note"
          class="pk-note-dialog__content"
        >{{ server.public_note }}</pre>
        <p
          v-else
          class="pk-note-dialog__empty"
        >
          {{ t('servers.noteDialog.empty') }}
        </p>
      </section>
    </div>

    <template #footer>
      <PkButton
        variant="secondary"
        @click="close"
      >
        {{ t('servers.actions.close') }}
      </PkButton>
    </template>
  </PkDialog>
</template>

<style scoped>
.pk-note-dialog {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
}

.pk-note-dialog__section {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
}

.pk-note-dialog__heading {
  margin: 0;
  font-size: var(--pk-text-base);
  font-weight: 600;
  color: var(--pk-foreground);
}

.pk-note-dialog__content {
  margin: 0;
  padding: var(--pk-space-3);
  border-radius: var(--pk-radius-md);
  border: 1px solid var(--pk-border);
  background-color: var(--pk-muted);
  color: var(--pk-foreground);
  font-family: var(--pk-font-mono);
  font-size: var(--pk-text-sm);
  line-height: 1.5;
  white-space: pre-wrap;
  word-break: break-word;
}

.pk-note-dialog__empty {
  margin: 0;
  font-size: var(--pk-text-base);
  color: var(--pk-muted-foreground);
}
</style>
