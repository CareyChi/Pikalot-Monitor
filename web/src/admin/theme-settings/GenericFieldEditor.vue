<script setup lang="ts">
import { computed, useId } from 'vue'
import { useI18n } from 'vue-i18n'
import { ArrowDown, ArrowUp, Plus, Trash2 } from '@lucide/vue'
import { PkButton, PkCheckbox, PkInput, PkSelect, type SelectOption } from '../../ui'
import ColorFieldInput from './ColorFieldInput.vue'
import { addListItem, moveListItem, removeListItem } from './operations'
import type {
  FieldErrorMap,
  SettingsListItem,
  SettingsSchemaItem,
  SettingsSchemaSubField,
  SettingValue,
} from './types'

const props = defineProps<{
  field: SettingsSchemaItem
  modelValue: SettingValue | undefined
  errors: FieldErrorMap
}>()

const emit = defineEmits<{
  'update:modelValue': [value: SettingValue]
  clearError: [path: string]
}>()

const { t } = useI18n()
const baseId = useId()

const effectiveValue = computed<SettingValue>(() =>
  props.modelValue === undefined ? props.field.default : props.modelValue,
)

const listValue = computed<SettingsListItem[]>(() => {
  if (props.field.type !== 'list') return []
  return Array.isArray(effectiveValue.value) ? effectiveValue.value : []
})

const subFields = computed<SettingsSchemaSubField[]>(() => props.field.fields ?? [])

const fieldError = computed(() => props.errors[props.field.key] ?? '')

function enumOptions(options: string[] | undefined): SelectOption[] {
  return (options ?? []).map((opt) => ({ value: opt, label: opt }))
}

function formatNumberInput(value: unknown): string {
  if (typeof value === 'number' && Number.isFinite(value)) {
    return String(value)
  }
  return ''
}

function parseNumberInput(raw: string): number {
  const trimmed = raw.trim()
  if (trimmed === '') return Number.NaN
  const parsed = Number(trimmed)
  return Number.isFinite(parsed) ? parsed : Number.NaN
}

function updateScalar(value: string | number | boolean): void {
  emit('update:modelValue', value)
  emit('clearError', props.field.key)
}

function updateListItemField(
  index: number,
  subKey: string,
  value: string | number | boolean,
): void {
  const next = listValue.value.map((item, i) =>
    i === index ? { ...item, [subKey]: value } : { ...item },
  )
  emit('update:modelValue', next)
  emit('clearError', `${props.field.key}.${index}.${subKey}`)
  emit('clearError', props.field.key)
}

function onAddListItem(): void {
  emit('update:modelValue', addListItem(listValue.value, subFields.value))
  emit('clearError', props.field.key)
}

function onRemoveListItem(index: number): void {
  emit('update:modelValue', removeListItem(listValue.value, index))
  emit('clearError', props.field.key)
}

function onMoveListItem(index: number, direction: 'up' | 'down'): void {
  emit('update:modelValue', moveListItem(listValue.value, index, direction))
  emit('clearError', props.field.key)
}

function subError(index: number, subKey: string): string {
  return props.errors[`${props.field.key}.${index}.${subKey}`] ?? ''
}

function itemError(index: number): string {
  return props.errors[`${props.field.key}.${index}`] ?? ''
}
</script>

<template>
  <div
    class="generic-field"
    :data-field-key="field.key"
  >
    <template v-if="field.type === 'boolean'">
      <PkCheckbox
        :id="`ts-${baseId}-${field.key}`"
        :model-value="Boolean(effectiveValue)"
        :label="field.label"
        @update:model-value="updateScalar"
      />
      <p
        v-if="fieldError"
        class="generic-field__error"
        role="alert"
      >
        {{ fieldError }}
      </p>
    </template>

    <template v-else-if="field.type === 'list'">
      <div class="generic-field__header">
        <span class="generic-field__label">{{ field.label }}</span>
        <PkButton
          variant="outline"
          size="sm"
          @click="onAddListItem"
        >
          <Plus
            :size="14"
            aria-hidden="true"
          />
          <span>{{ t('themeSettings.common.addItem') }}</span>
        </PkButton>
      </div>

      <p
        v-if="fieldError"
        class="generic-field__error"
        role="alert"
      >
        {{ fieldError }}
      </p>

      <div
        v-if="listValue.length === 0"
        class="generic-field__empty"
      >
        {{ t('themeSettings.common.emptyList') }}
      </div>

      <div
        v-else
        class="generic-field__list"
      >
        <div
          v-for="(item, index) in listValue"
          :key="index"
          class="generic-field__list-card"
          :data-list-index="index"
        >
          <div class="generic-field__list-toolbar">
            <span class="generic-field__list-index">#{{ index + 1 }}</span>
            <div class="generic-field__list-actions">
              <PkButton
                variant="outline"
                size="sm"
                icon-only
                :disabled="index === 0"
                :aria-label="t('themeSettings.common.moveUp', { index: index + 1 })"
                @click="onMoveListItem(index, 'up')"
              >
                <ArrowUp
                  :size="14"
                  aria-hidden="true"
                />
              </PkButton>
              <PkButton
                variant="outline"
                size="sm"
                icon-only
                :disabled="index === listValue.length - 1"
                :aria-label="t('themeSettings.common.moveDown', { index: index + 1 })"
                @click="onMoveListItem(index, 'down')"
              >
                <ArrowDown
                  :size="14"
                  aria-hidden="true"
                />
              </PkButton>
              <PkButton
                variant="outline"
                size="sm"
                icon-only
                :aria-label="t('themeSettings.common.removeItem', { index: index + 1 })"
                @click="onRemoveListItem(index)"
              >
                <Trash2
                  :size="14"
                  aria-hidden="true"
                />
              </PkButton>
            </div>
          </div>

          <p
            v-if="itemError(index)"
            class="generic-field__error"
            role="alert"
          >
            {{ itemError(index) }}
          </p>

          <div class="generic-field__subgrid">
            <div
              v-for="sub in subFields"
              :key="sub.key"
              class="generic-field__subfield"
              :data-subfield-path="`${field.key}.${index}.${sub.key}`"
            >
              <template v-if="sub.type === 'boolean'">
                <PkCheckbox
                  :id="`ts-${baseId}-${field.key}-${index}-${sub.key}`"
                  :model-value="Boolean(item[sub.key])"
                  :label="sub.label"
                  @update:model-value="(val) => updateListItemField(index, sub.key, val)"
                />
                <p
                  v-if="subError(index, sub.key)"
                  class="generic-field__error"
                  role="alert"
                >
                  {{ subError(index, sub.key) }}
                </p>
              </template>

              <template v-else>
                <label
                  class="generic-field__sublabel"
                  :for="`ts-${baseId}-${field.key}-${index}-${sub.key}`"
                >
                  {{ sub.label }}
                </label>

                <PkInput
                  v-if="sub.type === 'text'"
                  :id="`ts-${baseId}-${field.key}-${index}-${sub.key}`"
                  :model-value="typeof item[sub.key] === 'string' ? String(item[sub.key]) : ''"
                  :error="subError(index, sub.key)"
                  @update:model-value="(val) => updateListItemField(index, sub.key, val)"
                />

                <PkInput
                  v-else-if="sub.type === 'number'"
                  :id="`ts-${baseId}-${field.key}-${index}-${sub.key}`"
                  type="number"
                  :model-value="formatNumberInput(item[sub.key])"
                  :error="subError(index, sub.key)"
                  @update:model-value="
                    (val) => updateListItemField(index, sub.key, parseNumberInput(val))
                  "
                />

                <PkSelect
                  v-else-if="sub.type === 'enum'"
                  :id="`ts-${baseId}-${field.key}-${index}-${sub.key}`"
                  :model-value="typeof item[sub.key] === 'string' ? String(item[sub.key]) : ''"
                  :options="enumOptions(sub.options)"
                  :error="subError(index, sub.key)"
                  @update:model-value="(val) => updateListItemField(index, sub.key, val)"
                />

                <ColorFieldInput
                  v-else-if="sub.type === 'color'"
                  :id="`ts-${baseId}-${field.key}-${index}-${sub.key}`"
                  :model-value="typeof item[sub.key] === 'string' ? String(item[sub.key]) : ''"
                  :label="sub.label"
                  :error="subError(index, sub.key)"
                  @update:model-value="(val) => updateListItemField(index, sub.key, val)"
                />
              </template>
            </div>
          </div>
        </div>
      </div>
    </template>

    <template v-else>
      <label
        class="generic-field__label"
        :for="`ts-${baseId}-${field.key}`"
      >
        {{ field.label }}
      </label>

      <PkInput
        v-if="field.type === 'text'"
        :id="`ts-${baseId}-${field.key}`"
        :model-value="typeof effectiveValue === 'string' ? effectiveValue : ''"
        :error="fieldError"
        @update:model-value="updateScalar"
      />

      <PkInput
        v-else-if="field.type === 'number'"
        :id="`ts-${baseId}-${field.key}`"
        type="number"
        :model-value="formatNumberInput(effectiveValue)"
        :error="fieldError"
        @update:model-value="(val) => updateScalar(parseNumberInput(val))"
      />

      <PkSelect
        v-else-if="field.type === 'enum'"
        :id="`ts-${baseId}-${field.key}`"
        :model-value="typeof effectiveValue === 'string' ? effectiveValue : ''"
        :options="enumOptions(field.options)"
        :error="fieldError"
        @update:model-value="updateScalar"
      />

      <ColorFieldInput
        v-else-if="field.type === 'color'"
        :id="`ts-${baseId}-${field.key}`"
        :model-value="typeof effectiveValue === 'string' ? effectiveValue : ''"
        :label="field.label"
        :error="fieldError"
        @update:model-value="updateScalar"
      />
    </template>
  </div>
</template>

<style scoped>
.generic-field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  min-width: 0;
}

.generic-field__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  flex-wrap: wrap;
}

.generic-field__label {
  font-size: var(--pk-text-base);
  font-weight: 500;
  color: var(--pk-foreground);
  word-break: break-word;
}

.generic-field__sublabel {
  font-size: var(--pk-text-sm);
  font-weight: 500;
  color: var(--pk-muted-foreground);
  word-break: break-word;
}

.generic-field__empty {
  padding: var(--pk-space-3);
  border: 1px dashed var(--pk-border);
  border-radius: var(--pk-radius-md);
  color: var(--pk-muted-foreground);
  font-size: var(--pk-text-sm);
  text-align: center;
}

.generic-field__list {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
  min-width: 0;
}

.generic-field__list-card {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
  padding: var(--pk-space-3);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
  min-width: 0;
}

.generic-field__list-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-2);
}

.generic-field__list-index {
  font-size: var(--pk-text-sm);
  font-weight: 500;
  color: var(--pk-muted-foreground);
  font-family: var(--pk-font-mono);
}

.generic-field__list-actions {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-1);
}

.generic-field__subgrid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
  gap: var(--pk-space-3);
  min-width: 0;
}

.generic-field__subfield {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  min-width: 0;
}

.generic-field__error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  word-break: break-word;
}
</style>
