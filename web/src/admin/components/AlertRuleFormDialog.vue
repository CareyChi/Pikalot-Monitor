<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkCheckbox, PkDialog, PkInput, PkSelect, PkTabs, PkTextarea } from '../../ui'
import {
  alertTypes, buildAlertRulePayload, createAlertCondition, createAlertRuleForm,
  cycleUnits, isCycleType, parseAlertConditionsJson, serializeAlertConditions,
  setAlertConditionType, validateAlertConditions, validateAlertRuleForm,
  type AdminAlertRule, type AlertRuleWritePayload,
} from '../alertRules'
import { formatApiError } from '../errors'
import type { AdminNotificationGroup } from '../notifications'
import NotificationGroupSelect from './NotificationGroupSelect.vue'
import ResourceFormError from './ResourceFormError.vue'
import '../resourceForms.css'

const props = defineProps<{
  open: boolean
  rule: AdminAlertRule | null
  groups: AdminNotificationGroup[]
  onSubmitRule: (payload: AlertRuleWritePayload, id: number | null) => Promise<AdminAlertRule>
}>()
const emit = defineEmits<{ 'update:open': [value: boolean]; saved: [] }>()
const { t } = useI18n()
const form = reactive(createAlertRuleForm(null))
const mode = ref('editor')
const jsonText = ref('[]')
const submitting = ref(false)
const formError = ref('')
const fieldErrors = ref<Record<string, string>>({})
const title = computed(() => t(props.rule ? 'alertRules.edit' : 'alertRules.create'))
const modes = computed(() => [
  { value: 'editor', label: t('alertRules.editor') },
  { value: 'json', label: t('alertRules.json') },
])
const typeOptions = computed(() => alertTypes.map((value) => ({ value, label: t(`alertRules.types.${value}`) })))
const coverOptions = computed(() => ['all', 'only'].map((value) => ({ value, label: t(`alertRules.covers.${value}`) })))
const unitOptions = computed(() => cycleUnits.map((value) => ({ value, label: t(`alertRules.units.${value}`) })))
const triggerOptions = computed(() => ['always', 'once'].map((value) => ({ value, label: t(`alertRules.triggerModes.${value}`) })))
const jsonError = computed(() => Object.entries(fieldErrors.value)
  .filter(([key]) => key === 'rules' || key.startsWith('rules.'))
  .map(([key, message]) => `${key}: ${message}`).join('\n'))

watch(() => [props.open, props.rule] as const, ([open]) => {
  if (!open) return
  Object.assign(form, createAlertRuleForm(props.rule))
  mode.value = 'editor'
  jsonText.value = JSON.stringify(props.rule?.rules ?? [], null, 2)
  formError.value = ''
  fieldErrors.value = {}
}, { immediate: true })

function setOpen(open: boolean): void {
  if (!submitting.value) emit('update:open', open)
}

function readJson(): boolean {
  const parsed = parseAlertConditionsJson(jsonText.value, t)
  fieldErrors.value = parsed.errors
  if (Object.keys(parsed.errors).length > 0) return false
  form.rules = parsed.rules
  return true
}

function setMode(next: string): boolean {
  if (next === mode.value) return true
  if (submitting.value) return false
  if (next === 'editor') {
    if (!readJson()) return false
  } else {
    fieldErrors.value = validateAlertConditions(form.rules, t, true)
    if (Object.keys(fieldErrors.value).length > 0) return false
    jsonText.value = JSON.stringify(serializeAlertConditions(form.rules), null, 2)
  }
  mode.value = next
  return true
}

function addCondition(): void {
  form.rules.push(createAlertCondition())
}

function removeCondition(index: number): void {
  form.rules.splice(index, 1)
  fieldErrors.value = {}
}

async function submit(): Promise<boolean> {
  if (submitting.value) return false
  formError.value = ''
  if (mode.value === 'json' && !readJson()) return false
  fieldErrors.value = validateAlertRuleForm(form, t)
  if (Object.keys(fieldErrors.value).length > 0) return false
  submitting.value = true
  try {
    await props.onSubmitRule(buildAlertRulePayload(form), props.rule?.id ?? null)
    emit('saved')
    emit('update:open', false)
    return true
  } catch (error) {
    const formatted = formatApiError(error)
    formError.value = formatted.message
    fieldErrors.value = formatted.fieldErrors
    return false
  } finally {
    submitting.value = false
  }
}

defineExpose({ form, mode, jsonText, formError, fieldErrors, setMode, addCondition, removeCondition, submit })
</script>

<template>
  <PkDialog
    :open="open"
    :title="title"
    @update:open="setOpen"
  >
    <form
      id="alert-rule-form"
      class="pk-resource-form"
      novalidate
      @submit.prevent="submit"
    >
      <ResourceFormError
        v-if="formError"
        :message="formError"
      />
      <div class="pk-resource-field">
        <label
          for="alert-rule-name"
          class="pk-resource-label"
        >
          {{ t('alertRules.fields.name') }}
        </label>
        <PkInput
          id="alert-rule-name"
          v-model="form.name"
          :disabled="submitting"
          :error="fieldErrors.name"
        />
      </div>
      <PkTabs
        :model-value="mode"
        :items="modes"
        :aria-label="t('alertRules.rules')"
        full-width
        @update:model-value="setMode"
      />
      <template v-if="mode === 'editor'">
        <p
          v-if="fieldErrors.rules"
          class="pk-resource-error"
          role="alert"
        >
          {{ fieldErrors.rules }}
        </p>
        <fieldset
          v-for="(condition, index) in form.rules"
          :key="index"
          class="pk-alert-condition"
          :disabled="submitting"
        >
          <legend>{{ t('alertRules.rules') }} {{ index + 1 }}</legend>
          <div class="pk-alert-condition__grid">
            <div class="pk-resource-field">
              <label
                :for="`alert-type-${index}`"
                class="pk-resource-label"
              >
                {{ t('alertRules.fields.type') }}
              </label>
              <PkSelect
                :id="`alert-type-${index}`"
                :model-value="condition.type"
                :options="typeOptions"
                :disabled="submitting"
                :error="fieldErrors[`rules.${index}.type`]"
                @update:model-value="(value) => setAlertConditionType(condition, value)"
              />
            </div>
            <div class="pk-resource-field">
              <label
                :for="`alert-duration-${index}`"
                class="pk-resource-label"
              >
                {{ t('alertRules.fields.duration') }}
              </label>
              <PkInput
                :id="`alert-duration-${index}`"
                v-model="condition.duration"
                type="number"
                :disabled="submitting"
                :error="fieldErrors[`rules.${index}.duration`]"
              />
            </div>
            <div
              v-for="field in (['min', 'max'] as const)"
              :key="field"
              class="pk-resource-field"
            >
              <label
                :for="`alert-${field}-${index}`"
                class="pk-resource-label"
              >
                {{ t(`alertRules.fields.${field}`) }}
              </label>
              <PkInput
                :id="`alert-${field}-${index}`"
                v-model="condition[field]"
                type="number"
                :disabled="submitting"
                :error="fieldErrors[`rules.${index}.${field}`]"
              />
            </div>
            <div class="pk-resource-field">
              <label
                :for="`alert-cover-${index}`"
                class="pk-resource-label"
              >
                {{ t('alertRules.fields.cover') }}
              </label>
              <PkSelect
                :id="`alert-cover-${index}`"
                v-model="condition.cover"
                :options="coverOptions"
                :disabled="submitting"
                :error="fieldErrors[`rules.${index}.cover`]"
              />
            </div>
            <div class="pk-resource-field">
              <label
                :for="`alert-servers-${index}`"
                class="pk-resource-label"
              >
                {{ t('alertRules.fields.servers') }}
              </label>
              <PkTextarea
                :id="`alert-servers-${index}`"
                :model-value="condition.servers ?? '{}'"
                :rows="3"
                monospace
                :disabled="submitting"
                :error="fieldErrors[`rules.${index}.servers`]"
                @update:model-value="(value) => condition.servers = value"
              />
            </div>
            <div class="pk-resource-field">
              <label
                :for="`alert-ignore-${index}`"
                class="pk-resource-label"
              >
                {{ t('alertRules.fields.ignore') }}
              </label>
              <PkTextarea
                :id="`alert-ignore-${index}`"
                :model-value="condition.ignore ?? '{}'"
                :rows="3"
                monospace
                :disabled="submitting"
                :error="fieldErrors[`rules.${index}.ignore`]"
                @update:model-value="(value) => condition.ignore = value"
              />
            </div>
            <template v-if="isCycleType(condition.type)">
              <div class="pk-resource-field pk-alert-condition__wide">
                <label
                  :for="`alert-cycle_start-${index}`"
                  class="pk-resource-label"
                >
                  {{ t('alertRules.fields.cycle_start') }}
                </label>
                <PkInput
                  :id="`alert-cycle_start-${index}`"
                  v-model="condition.cycle_start"
                  placeholder="2026-01-01T00:00:00Z"
                  :disabled="submitting"
                  :error="fieldErrors[`rules.${index}.cycle_start`]"
                />
              </div>
              <div class="pk-resource-field">
                <label
                  :for="`alert-cycle_interval-${index}`"
                  class="pk-resource-label"
                >
                  {{ t('alertRules.fields.cycle_interval') }}
                </label>
                <PkInput
                  :id="`alert-cycle_interval-${index}`"
                  v-model="condition.cycle_interval"
                  type="number"
                  :disabled="submitting"
                  :error="fieldErrors[`rules.${index}.cycle_interval`]"
                />
              </div>
              <div class="pk-resource-field">
                <label
                  :for="`alert-cycle_unit-${index}`"
                  class="pk-resource-label"
                >
                  {{ t('alertRules.fields.cycle_unit') }}
                </label>
                <PkSelect
                  :id="`alert-cycle_unit-${index}`"
                  :model-value="condition.cycle_unit ?? 'hour'"
                  :options="unitOptions"
                  :disabled="submitting"
                  :error="fieldErrors[`rules.${index}.cycle_unit`]"
                  @update:model-value="(value) => condition.cycle_unit = value"
                />
              </div>
            </template>
          </div>
          <PkButton
            variant="danger"
            size="sm"
            :disabled="submitting"
            @click="removeCondition(index)"
          >
            {{ t('alertRules.removeCondition') }}
          </PkButton>
        </fieldset>
        <PkButton
          variant="outline"
          :disabled="submitting"
          @click="addCondition"
        >
          {{ t('alertRules.addCondition') }}
        </PkButton>
      </template>
      <div
        v-else
        class="pk-resource-field"
      >
        <label
          for="alert-rules-json"
          class="pk-resource-label"
        >
          {{ t('alertRules.json') }}
        </label>
        <PkTextarea
          id="alert-rules-json"
          v-model="jsonText"
          :rows="10"
          monospace
          :disabled="submitting"
          :error="jsonError"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="alert-notification-group"
          class="pk-resource-label"
        >
          {{ t('alertRules.fields.notificationGroup') }}
        </label>
        <NotificationGroupSelect
          id="alert-notification-group"
          v-model="form.notification_group_id"
          :groups="groups"
          :disabled="submitting"
          :error="fieldErrors.notification_group_id"
        />
      </div>
      <div class="pk-resource-field">
        <label
          for="alert-trigger-mode"
          class="pk-resource-label"
        >
          {{ t('alertRules.fields.triggerMode') }}
        </label>
        <PkSelect
          id="alert-trigger-mode"
          :model-value="form.trigger_mode"
          :options="triggerOptions"
          :disabled="submitting"
          :error="fieldErrors.trigger_mode"
          @update:model-value="(value) => form.trigger_mode = value as 'always' | 'once'"
        />
      </div>
      <div
        v-for="field in (['failure_task_ids', 'recover_task_ids'] as const)"
        :key="field"
        class="pk-resource-field"
      >
        <label
          :for="`alert-${field}`"
          class="pk-resource-label"
        >
          {{ t(field === 'failure_task_ids' ? 'alertRules.fields.failureTasks' : 'alertRules.fields.recoverTasks') }}
        </label>
        <PkInput
          :id="`alert-${field}`"
          v-model="form[field]"
          :disabled="submitting"
          :error="fieldErrors[field]"
        />
      </div>
      <PkCheckbox
        v-model="form.enabled"
        :label="t('alertRules.fields.enabled')"
        :disabled="submitting"
      />
    </form>
    <template #footer>
      <PkButton
        variant="outline"
        :disabled="submitting"
        @click="setOpen(false)"
      >
        {{ t('notifications.actions.close') }}
      </PkButton>
      <PkButton
        type="submit"
        form="alert-rule-form"
        variant="primary"
        :disabled="submitting"
        :loading="submitting"
      >
        {{ t(submitting ? 'notifications.actions.submitting' : 'notifications.actions.submit') }}
      </PkButton>
    </template>
  </PkDialog>
</template>

<style scoped>
.pk-alert-condition {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
  min-width: 0;
  margin: 0;
  padding: var(--pk-space-3);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
}
.pk-alert-condition legend {
  padding: 0 var(--pk-space-1);
  font-size: var(--pk-text-sm);
}
.pk-alert-condition__grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--pk-space-3);
}
.pk-alert-condition__wide {
  grid-column: 1 / -1;
}
@media (max-width: 480px) {
  .pk-alert-condition__grid {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
