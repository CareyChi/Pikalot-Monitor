<script setup lang="ts">
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkDialog } from '../../ui'
import { formatApiError } from '../errors'
import ResourceFormError from './ResourceFormError.vue'
import '../resourceForms.css'

const props = defineProps<{
  open: boolean
  title: string
  items: { id: number; name: string }[]
  onDelete: (ids: number[]) => Promise<void>
}>()
const emit = defineEmits<{
  'update:open': [value: boolean]
  deleted: [ids: number[]]
}>()
const { t } = useI18n()
const deleting = ref(false)
const errorMessage = ref('')

watch(() => props.open, () => { errorMessage.value = '' })

function setOpen(open: boolean): void {
  if (!deleting.value) emit('update:open', open)
}

async function confirm(): Promise<boolean> {
  if (deleting.value || props.items.length === 0) return false
  deleting.value = true
  errorMessage.value = ''
  const ids = props.items.map((item) => item.id)
  try {
    await props.onDelete(ids)
    emit('deleted', ids)
    emit('update:open', false)
    return true
  } catch (error) {
    errorMessage.value = formatApiError(error).message
    return false
  } finally {
    deleting.value = false
  }
}

defineExpose({ deleting, errorMessage, confirm })
</script>

<template>
  <PkDialog
    :open="open"
    :title="title"
    @update:open="setOpen"
  >
    <div class="pk-resource-form">
      <p>{{ t('notifications.dialog.deleteConfirm', { count: items.length }) }}</p>
      <ul class="pk-resource-delete-list">
        <li
          v-for="item in items"
          :key="item.id"
        >
          {{ item.name }}
        </li>
      </ul>
      <ResourceFormError
        v-if="errorMessage"
        :message="errorMessage"
      />
    </div>
    <template #footer>
      <PkButton
        variant="outline"
        :disabled="deleting"
        @click="setOpen(false)"
      >
        {{ t('notifications.actions.close') }}
      </PkButton>
      <PkButton
        variant="danger"
        :loading="deleting"
        :disabled="deleting"
        @click="confirm"
      >
        {{ t(deleting ? 'notifications.actions.deleting' : 'notifications.actions.confirmDelete') }}
      </PkButton>
    </template>
  </PkDialog>
</template>
