<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkCheckbox, PkInput, PkSelect } from '../../ui'
import { formatApiError } from '../errors'
import { useAdminHttp } from '../http'
import type { AdminNotificationGroup } from '../notifications'
import type { IpChangeNotifyForm } from '../settings'
import NotificationGroupSelect from './NotificationGroupSelect.vue'

const props = defineProps<{
  modelValue: IpChangeNotifyForm
  disabled: boolean
  errors: Record<string, string>
}>()
const emit = defineEmits<{ 'update:modelValue': [value: IpChangeNotifyForm] }>()
const { t } = useI18n()
const http = useAdminHttp()
const groups = ref<AdminNotificationGroup[]>([])
const loading = ref(true)
const loadError = ref('')
let activeLoad: AbortController | null = null

const covers = computed(() => [
  { value: 'exclude', label: t('settingsP5.covers.exclude') },
  { value: 'include', label: t('settingsP5.covers.include') },
])

function update(value: Partial<IpChangeNotifyForm>): void {
  emit('update:modelValue', { ...props.modelValue, ...value })
}

function fieldError(field: string): string | undefined {
  const key = `ip_change_notify.${field}`
  return Object.entries(props.errors).filter(([field]) => field === key || field.startsWith(`${key}.`)).map(([, message]) => message).join(' ') || undefined
}

async function loadGroups(): Promise<boolean> {
  activeLoad?.abort()
  const request = new AbortController()
  activeLoad = request
  loading.value = true
  loadError.value = ''
  try {
    const result = await http.get<AdminNotificationGroup[]>('/api/v1/notification-groups', { signal: request.signal })
    if (request.signal.aborted) return false
    groups.value = result
    return true
  } catch (error) {
    if (!request.signal.aborted) loadError.value = formatApiError(error).message
    return false
  } finally {
    if (activeLoad === request) loading.value = false
  }
}

function dispose(): void { activeLoad?.abort() }

onMounted(() => { void loadGroups() })
onUnmounted(dispose)
defineExpose({ groups, loading, loadError, loadGroups, update, dispose })
</script>

<template>
  <fieldset class="pk-ip-notify-card">
    <legend>{{ t('settingsP5.ipNotify') }}</legend>
    <p
      v-if="errors.ip_change_notify"
      class="pk-ip-notify-error"
      role="alert"
    >
      {{ errors.ip_change_notify }}
    </p>
    <div class="pk-ip-notify-field">
      <label for="settings-ip-notify-cover">{{ t('settingsP5.fields.cover') }}</label>
      <PkSelect
        id="settings-ip-notify-cover"
        :model-value="modelValue.cover"
        :options="covers"
        :disabled="disabled"
        :error="fieldError('cover')"
        @update:model-value="(cover) => update({ cover: cover as IpChangeNotifyForm['cover'] })"
      />
    </div>
    <div class="pk-ip-notify-field">
      <label for="settings-ip-notify-servers">{{ t('settingsP5.fields.servers') }}</label>
      <PkInput
        id="settings-ip-notify-servers"
        :model-value="modelValue.server_ids"
        placeholder="1, 2"
        :disabled="disabled"
        :error="fieldError('server_ids')"
        @update:model-value="(server_ids) => update({ server_ids })"
      />
    </div>
    <div class="pk-ip-notify-field">
      <label for="settings-ip-notify-group">{{ t('settingsP5.fields.group') }}</label>
      <NotificationGroupSelect
        id="settings-ip-notify-group"
        :model-value="modelValue.notification_group_id"
        :groups="groups"
        :disabled="disabled || loading || Boolean(loadError)"
        :error="fieldError('notification_group_id')"
        @update:model-value="(notification_group_id) => update({ notification_group_id })"
      />
      <div
        v-if="loadError"
        class="pk-ip-notify-load-error"
        role="alert"
      >
        <span>{{ loadError }}</span>
        <PkButton
          variant="outline"
          size="sm"
          :disabled="disabled"
          @click="loadGroups"
        >
          {{ t('notifications.retry') }}
        </PkButton>
      </div>
    </div>
    <div class="pk-ip-notify-field">
      <PkCheckbox
        :model-value="modelValue.enabled"
        :label="t('settingsP5.fields.enabled')"
        :disabled="disabled"
        @update:model-value="(enabled) => update({ enabled })"
      />
      <p
        v-if="fieldError('enabled')"
        class="pk-ip-notify-error"
        role="alert"
      >
        {{ fieldError('enabled') }}
      </p>
    </div>
  </fieldset>
  <div class="pk-ip-notify-field">
    <PkCheckbox
      :model-value="modelValue.show_full_ip"
      :label="t('settingsP5.fields.showFullIp')"
      :disabled="disabled"
      @update:model-value="(show_full_ip) => update({ show_full_ip })"
    />
    <p
      v-if="fieldError('show_full_ip')"
      class="pk-ip-notify-error"
      role="alert"
    >
      {{ fieldError('show_full_ip') }}
    </p>
  </div>
</template>

<style scoped>
.pk-ip-notify-card {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
  min-width: 0;
  margin: 0;
  padding: var(--pk-space-4);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
}

.pk-ip-notify-card legend {
  padding: 0 var(--pk-space-2);
  font-size: var(--pk-text-sm);
  font-weight: 600;
}

.pk-ip-notify-field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  min-width: 0;
}

.pk-ip-notify-field label {
  font-size: var(--pk-text-sm);
  font-weight: 500;
}

.pk-ip-notify-error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
}

.pk-ip-notify-load-error {
  display: flex;
  align-items: center;
  gap: var(--pk-space-2);
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
}
</style>
