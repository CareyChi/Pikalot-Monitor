<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Check, ChevronDown, X } from '@lucide/vue'
import type { NetcardServiceOption } from '../netcard'

const props = withDefaults(
  defineProps<{
    id?: string
    modelValue: number[]
    options: NetcardServiceOption[]
    disabled?: boolean
    error?: string
  }>(),
  {
    id: undefined,
    disabled: false,
    error: undefined,
  },
)

const emit = defineEmits<{
  'update:modelValue': [value: number[]]
}>()

const { t } = useI18n()
const rootRef = ref<HTMLElement | null>(null)
const open = ref(false)
const searchQuery = ref('')

const optionMap = computed(() => {
  const map = new Map<number, NetcardServiceOption>()
  for (const item of props.options) {
    map.set(item.id, item)
  }
  return map
})

const selectedItems = computed(() => {
  return props.modelValue.map((id) => {
    const found = optionMap.value.get(id)
    return {
      id,
      name: found ? found.name : `#${id}`,
    }
  })
})

const filteredOptions = computed(() => {
  const query = searchQuery.value.trim().toLowerCase()
  if (!query) return props.options
  return props.options.filter(
    (item) =>
      item.name.toLowerCase().includes(query)
      || item.target.toLowerCase().includes(query)
      || String(item.id).includes(query),
  )
})

function toggleOpen(): void {
  if (props.disabled) return
  open.value = !open.value
  if (!open.value) {
    searchQuery.value = ''
  }
}

function closeMenu(): void {
  open.value = false
  searchQuery.value = ''
}

function isSelected(id: number): boolean {
  return props.modelValue.includes(id)
}

function toggleOption(id: number): void {
  if (props.disabled) return
  if (isSelected(id)) {
    emit(
      'update:modelValue',
      props.modelValue.filter((item) => item !== id),
    )
  } else {
    emit('update:modelValue', [...props.modelValue, id])
  }
}

function removeOption(id: number): void {
  if (props.disabled) return
  emit(
    'update:modelValue',
    props.modelValue.filter((item) => item !== id),
  )
}

function clearAll(): void {
  if (props.disabled || props.modelValue.length === 0) return
  emit('update:modelValue', [])
}

function handleKeydown(event: KeyboardEvent): void {
  if (event.key === 'Escape' && open.value) {
    event.preventDefault()
    closeMenu()
  }
}

function handleDocumentClick(event: MouseEvent): void {
  if (!open.value || !rootRef.value) return
  if (!rootRef.value.contains(event.target as Node)) {
    closeMenu()
  }
}

onMounted(() => {
  if (typeof document !== 'undefined') {
    document.addEventListener('mousedown', handleDocumentClick)
  }
})

onBeforeUnmount(() => {
  if (typeof document !== 'undefined') {
    document.removeEventListener('mousedown', handleDocumentClick)
  }
})
</script>

<template>
  <div
    ref="rootRef"
    class="pk-multi-select"
    @keydown="handleKeydown"
  >
    <div
      :id="id"
      class="pk-multi-select__trigger"
      :class="{
        'pk-multi-select__trigger--open': open,
        'pk-multi-select__trigger--disabled': disabled,
        'pk-multi-select__trigger--error': Boolean(error),
      }"
      role="combobox"
      :aria-expanded="open"
      aria-haspopup="listbox"
      :aria-disabled="disabled || undefined"
      :aria-invalid="Boolean(error) || undefined"
      :tabindex="disabled ? -1 : 0"
      @click="toggleOpen"
      @keydown.enter.prevent="toggleOpen"
      @keydown.space.prevent="toggleOpen"
    >
      <div class="pk-multi-select__values">
        <span
          v-if="selectedItems.length === 0"
          class="pk-multi-select__placeholder"
        >
          {{ t('settings.netcard.fields.serviceIdsPlaceholder') }}
        </span>
        <span
          v-for="item in selectedItems"
          :key="item.id"
          class="pk-multi-select__tag"
        >
          <span class="pk-multi-select__tag-label">{{ item.name }}</span>
          <button
            type="button"
            class="pk-multi-select__tag-remove"
            :disabled="disabled"
            :aria-label="t('settings.netcard.actions.removeService', { name: item.name })"
            @click.stop="removeOption(item.id)"
          >
            <X
              :size="12"
              aria-hidden="true"
            />
          </button>
        </span>
      </div>

      <div class="pk-multi-select__controls">
        <button
          v-if="selectedItems.length > 0"
          type="button"
          class="pk-multi-select__clear"
          :disabled="disabled"
          :aria-label="t('settings.netcard.actions.clearServices')"
          @click.stop="clearAll"
        >
          <X
            :size="14"
            aria-hidden="true"
          />
        </button>
        <ChevronDown
          :size="16"
          class="pk-multi-select__chevron"
          aria-hidden="true"
        />
      </div>
    </div>

    <div
      v-if="open"
      class="pk-multi-select__dropdown"
    >
      <div class="pk-multi-select__search">
        <input
          v-model="searchQuery"
          type="text"
          class="pk-multi-select__search-input"
          :placeholder="t('settings.netcard.fields.serviceSearchPlaceholder')"
          @click.stop
        >
      </div>

      <div
        class="pk-multi-select__list"
        role="listbox"
        aria-multiselectable="true"
      >
        <div
          v-if="options.length === 0"
          class="pk-multi-select__empty"
        >
          {{ t('settings.netcard.emptyServices') }}
        </div>
        <div
          v-else-if="filteredOptions.length === 0"
          class="pk-multi-select__empty"
        >
          {{ t('settings.netcard.noMatchingServices') }}
        </div>
        <button
          v-for="option in filteredOptions"
          :key="option.id"
          type="button"
          role="option"
          class="pk-multi-select__option"
          :class="{ 'pk-multi-select__option--selected': isSelected(option.id) }"
          :aria-selected="isSelected(option.id)"
          @click.stop="toggleOption(option.id)"
        >
          <span class="pk-multi-select__option-main">
            <span class="pk-multi-select__option-name">{{ option.name }}</span>
            <span class="pk-multi-select__option-meta">#{{ option.id }} · {{ option.target }}</span>
          </span>
          <Check
            v-if="isSelected(option.id)"
            :size="14"
            class="pk-multi-select__option-check"
            aria-hidden="true"
          />
        </button>
      </div>
    </div>

    <p
      v-if="error"
      class="pk-multi-select__error"
      role="alert"
    >
      {{ error }}
    </p>
  </div>
</template>

<style scoped>
.pk-multi-select {
  position: relative;
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  width: 100%;
  min-width: 0;
}

.pk-multi-select__trigger {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-2);
  min-height: 36px;
  padding: 4px var(--pk-space-2);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  font-size: var(--pk-text-sm);
  cursor: pointer;
  transition: border-color var(--pk-transition-fast) ease,
    box-shadow var(--pk-transition-fast) ease;
}

.pk-multi-select__trigger:focus-visible,
.pk-multi-select__trigger--open {
  outline: none;
  border-color: var(--pk-primary);
  box-shadow: var(--pk-focus-ring);
}

.pk-multi-select__trigger--error {
  border-color: var(--pk-danger);
}

.pk-multi-select__trigger--disabled {
  opacity: 0.6;
  cursor: not-allowed;
}

.pk-multi-select__values {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--pk-space-1);
  flex: 1 1 auto;
  min-width: 0;
}

.pk-multi-select__placeholder {
  padding: 2px var(--pk-space-1);
  color: var(--pk-muted-foreground);
}

.pk-multi-select__tag {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  max-width: 100%;
  padding: 2px 6px;
  border-radius: var(--pk-radius-sm);
  background-color: var(--pk-muted);
  color: var(--pk-foreground);
  font-size: var(--pk-text-xs);
  line-height: 1.4;
}

.pk-multi-select__tag-label {
  min-width: 0;
  overflow-wrap: anywhere;
}

.pk-multi-select__tag-remove,
.pk-multi-select__clear {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 2px;
  border: none;
  border-radius: var(--pk-radius-sm);
  background: transparent;
  color: var(--pk-muted-foreground);
  cursor: pointer;
}

.pk-multi-select__tag-remove:hover,
.pk-multi-select__clear:hover {
  color: var(--pk-foreground);
  background-color: var(--pk-border);
}

.pk-multi-select__controls {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  flex-shrink: 0;
  color: var(--pk-muted-foreground);
}

.pk-multi-select__dropdown {
  position: absolute;
  top: calc(100% + 4px);
  left: 0;
  right: 0;
  z-index: 30;
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
  box-shadow: var(--pk-dialog-shadow);
  overflow: hidden;
}

.pk-multi-select__search {
  padding: var(--pk-space-2);
  border-bottom: 1px solid var(--pk-border);
}

.pk-multi-select__search-input {
  width: 100%;
  height: 32px;
  padding: 0 var(--pk-space-2);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-sm);
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  font-size: var(--pk-text-sm);
  box-sizing: border-box;
}

.pk-multi-select__search-input:focus-visible {
  outline: none;
  border-color: var(--pk-primary);
  box-shadow: var(--pk-focus-ring);
}

.pk-multi-select__list {
  max-height: 220px;
  overflow-y: auto;
  padding: var(--pk-space-1);
}

.pk-multi-select__empty {
  padding: var(--pk-space-3);
  text-align: center;
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
}

.pk-multi-select__option {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-2);
  width: 100%;
  padding: var(--pk-space-2);
  border: none;
  border-radius: var(--pk-radius-sm);
  background: transparent;
  color: var(--pk-foreground);
  font-size: var(--pk-text-sm);
  text-align: left;
  cursor: pointer;
}

.pk-multi-select__option:hover,
.pk-multi-select__option--selected {
  background-color: var(--pk-muted);
}

.pk-multi-select__option-main {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.pk-multi-select__option-name {
  font-weight: 500;
  overflow-wrap: anywhere;
}

.pk-multi-select__option-meta {
  font-size: var(--pk-text-xs);
  color: var(--pk-muted-foreground);
  overflow-wrap: anywhere;
}

.pk-multi-select__option-check {
  flex-shrink: 0;
  color: var(--pk-primary);
}

.pk-multi-select__error {
  margin: 0;
  font-size: var(--pk-text-xs);
  color: var(--pk-danger);
  overflow-wrap: anywhere;
}

@media (prefers-reduced-motion: reduce) {
  .pk-multi-select__trigger {
    transition-duration: 0.01ms !important;
  }
}
</style>
