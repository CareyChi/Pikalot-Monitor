<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  ComboboxAnchor, ComboboxContent, ComboboxEmpty, ComboboxInput,
  ComboboxItem, ComboboxItemIndicator, ComboboxPortal, ComboboxRoot, ComboboxTrigger,
} from 'reka-ui'

const props = defineProps<{
  id: string
  modelValue: number | null
  groups: { id: number; name: string }[]
  disabled?: boolean
  error?: string
}>()
const emit = defineEmits<{ 'update:modelValue': [value: number | null] }>()
const { t } = useI18n()
const open = ref(false)
const search = ref('')
const options = computed(() => [
  { id: 0, name: t('alertRules.noGroup') },
  ...props.groups,
])

function displayValue(value: unknown): string {
  const id = Number(value)
  return options.value.find((item) => item.id === id)?.name ?? `#${id}`
}

watch([() => displayValue(props.modelValue ?? 0), open], ([label, isOpen]) => {
  if (!isOpen) search.value = label
}, { immediate: true })

function select(value: unknown): void {
  const id = Number(value)
  emit('update:modelValue', id === 0 ? null : id)
}
</script>

<template>
  <div class="pk-resource-field">
    <ComboboxRoot
      v-model:open="open"
      :model-value="modelValue ?? 0"
      :disabled="disabled"
      open-on-click
      @update:model-value="select"
    >
      <ComboboxAnchor
        class="pk-group-select"
        :class="{ 'pk-group-select--error': error }"
      >
        <ComboboxInput
          :id="id"
          v-model="search"
          class="pk-group-select__input"
          :display-value="displayValue"
          :aria-invalid="error ? 'true' : undefined"
          :aria-describedby="error ? `${id}-error` : undefined"
        />
        <ComboboxTrigger
          class="pk-group-select__trigger"
          :aria-label="t('alertRules.fields.notificationGroup')"
        >
          <span aria-hidden="true">▾</span>
        </ComboboxTrigger>
      </ComboboxAnchor>
      <ComboboxPortal>
        <ComboboxContent
          class="pk-group-select__content"
          position="popper"
          :side-offset="4"
        >
          <ComboboxEmpty class="pk-group-select__option">
            {{ t('notifications.empty') }}
          </ComboboxEmpty>
          <ComboboxItem
            v-for="option in options"
            :key="option.id"
            :value="option.id"
            :text-value="`${option.name} ${option.id}`"
            class="pk-group-select__option"
          >
            <span>{{ option.name }}</span>
            <ComboboxItemIndicator>✓</ComboboxItemIndicator>
          </ComboboxItem>
        </ComboboxContent>
      </ComboboxPortal>
    </ComboboxRoot>
    <p
      v-if="error"
      :id="`${id}-error`"
      class="pk-resource-error"
      role="alert"
    >
      {{ error }}
    </p>
  </div>
</template>

<style scoped>
.pk-group-select {
  display: flex;
  align-items: center;
  width: 100%;
  height: var(--pk-control-height);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background: var(--pk-card);
}
.pk-group-select:focus-within {
  border-color: var(--pk-primary);
  box-shadow: var(--pk-focus-ring);
}
.pk-group-select--error {
  border-color: var(--pk-danger);
}
.pk-group-select__input {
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
.pk-group-select__trigger {
  height: 100%;
  padding: 0 var(--pk-space-3);
  border: none;
  background: transparent;
  color: var(--pk-muted-foreground);
  cursor: pointer;
}
.pk-group-select__content {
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
.pk-group-select__option {
  display: flex;
  justify-content: space-between;
  gap: var(--pk-space-2);
  padding: var(--pk-space-2);
  border-radius: var(--pk-radius-sm);
  font-size: var(--pk-text-sm);
  overflow-wrap: anywhere;
  cursor: pointer;
}
.pk-group-select__option[data-highlighted] {
  background: var(--pk-hover-bg);
  outline: none;
}
</style>
