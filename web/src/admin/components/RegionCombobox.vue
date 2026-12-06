<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import {
  ComboboxAnchor,
  ComboboxContent,
  ComboboxInput,
  ComboboxItem,
  ComboboxItemIndicator,
  ComboboxPortal,
  ComboboxRoot,
  ComboboxTrigger,
} from 'reka-ui'
import { text as t } from '../../copy'
import { RegionFlagIcon } from '../../shared'
import { filterRegions, getRegionDisplayName } from '../../shared/regions'

const props = defineProps<{
  id: string
  modelValue: string
  disabled?: boolean
  error?: string
}>()

const emit = defineEmits<{
  'update:modelValue': [value: string]
}>()

const open = ref(false)
const search = ref('')

const selectedLabel = computed(() =>
  props.modelValue ? getRegionDisplayName(props.modelValue) : '',
)

const filteredOptions = computed(() => filterRegions(search.value))

function displayValue(value: unknown): string {
  return typeof value === 'string' && value ? getRegionDisplayName(value) : ''
}

watch(
  [selectedLabel, open],
  ([label, isOpen]) => {
    if (!isOpen) search.value = label
  },
  { immediate: true },
)

function onBlur(): void {
  search.value = selectedLabel.value
}

function select(value: unknown): void {
  if (typeof value === 'string' && value) {
    emit('update:modelValue', value)
    search.value = getRegionDisplayName(value)
  }
}
</script>

<template>
  <div class="pk-region-field">
    <ComboboxRoot
      v-model:open="open"
      :model-value="modelValue || undefined"
      :disabled="disabled"
      ignore-filter
      open-on-click
      @update:model-value="select"
    >
      <ComboboxAnchor
        class="pk-region-combobox"
        :class="{
          'pk-region-combobox--error': Boolean(error),
          'pk-region-combobox--disabled': Boolean(disabled),
        }"
      >
        <ComboboxInput
          :id="id"
          v-model="search"
          class="pk-region-combobox__input"
          :display-value="displayValue"
          :aria-invalid="error ? 'true' : undefined"
          :aria-describedby="error ? `${id}-error` : undefined"
          @blur="onBlur"
        />
        <ComboboxTrigger
          class="pk-region-combobox__trigger"
          :aria-label="t('servers.editDialog.region')"
        >
          <span aria-hidden="true">▾</span>
        </ComboboxTrigger>
      </ComboboxAnchor>

      <ComboboxPortal>
        <ComboboxContent
          class="pk-region-combobox__content"
          position="popper"
          :side-offset="4"
          :collision-padding="8"
        >
          <div
            v-if="filteredOptions.length === 0"
            class="pk-region-combobox__empty"
          >
            {{ t('notifications.empty') }}
          </div>
          <ComboboxItem
            v-for="option in filteredOptions"
            :key="option.value"
            :value="option.value"
            :text-value="option.label"
            class="pk-region-combobox__option"
          >
            <span class="pk-region-combobox__option-label">
              <RegionFlagIcon
                :region="option.value"
                class="pk-region-combobox__flag"
              />
              <span>{{ option.label }}</span>
            </span>
            <ComboboxItemIndicator class="pk-region-combobox__indicator">
              ✓
            </ComboboxItemIndicator>
          </ComboboxItem>
        </ComboboxContent>
      </ComboboxPortal>
    </ComboboxRoot>

    <p
      v-if="error"
      :id="`${id}-error`"
      class="pk-region-combobox__error"
      role="alert"
    >
      {{ error }}
    </p>
  </div>
</template>

<style scoped>
.pk-region-field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  min-width: 0;
  width: 100%;
}

.pk-region-combobox {
  display: flex;
  align-items: center;
  width: 100%;
  height: var(--pk-control-height);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background: var(--pk-card);
}

.pk-region-combobox:focus-within {
  border-color: var(--pk-primary);
  box-shadow: var(--pk-focus-ring);
}

.pk-region-combobox--error,
.pk-region-combobox--error:focus-within {
  border-color: var(--pk-danger);
}

.pk-region-combobox--disabled {
  background-color: var(--pk-muted);
  opacity: 0.6;
  cursor: not-allowed;
}

.pk-region-combobox__input {
  width: 100%;
  min-width: 0;
  height: 100%;
  padding: 0 var(--pk-space-3);
  border: none;
  outline: none;
  border-radius: inherit;
  color: var(--pk-foreground);
  background: transparent;
  font: inherit;
}

.pk-region-combobox__input:disabled {
  cursor: not-allowed;
}

.pk-region-combobox__trigger {
  height: 100%;
  padding: 0 var(--pk-space-3);
  border: none;
  background: transparent;
  color: var(--pk-muted-foreground);
  cursor: pointer;
}

.pk-region-combobox__trigger:disabled {
  cursor: not-allowed;
}

.pk-region-combobox__content {
  z-index: 1100;
  min-width: var(--reka-combobox-trigger-width);
  max-width: calc(100vw - 16px);
  max-height: 280px;
  overflow-y: auto;
  padding: var(--pk-space-1);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background: var(--pk-card);
  color: var(--pk-foreground);
  box-shadow: var(--pk-dialog-shadow);
}

.pk-region-combobox__empty {
  padding: var(--pk-space-2);
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
}

.pk-region-combobox__option {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-2);
  padding: var(--pk-space-2);
  border-radius: var(--pk-radius-sm);
  font-size: var(--pk-text-sm);
  overflow-wrap: anywhere;
  cursor: pointer;
}

.pk-region-combobox__option[data-highlighted] {
  background: var(--pk-hover-bg);
  outline: none;
}

.pk-region-combobox__option-label {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-2);
  min-width: 0;
}

.pk-region-combobox__flag {
  flex-shrink: 0;
  border-radius: 2px;
}

.pk-region-combobox__indicator {
  flex-shrink: 0;
  color: var(--pk-primary);
  font-size: var(--pk-text-sm);
}

.pk-region-combobox__error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  word-break: break-word;
}
</style>
