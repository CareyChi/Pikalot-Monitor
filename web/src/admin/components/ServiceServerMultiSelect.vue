<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Check, ChevronDown, X } from '@lucide/vue'
import type { ServiceServerOption } from '../services'

const props = withDefaults(
  defineProps<{
    id?: string
    modelValue: number[]
    options: ServiceServerOption[]
    disabled?: boolean
    error?: string
    highlightUnsupportedLargePacket?: boolean
  }>(),
  {
    id: undefined,
    disabled: false,
    error: undefined,
    highlightUnsupportedLargePacket: false,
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
  const map = new Map<number, ServiceServerOption>()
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
      supports_large_packet: found ? found.supports_large_packet : true,
    }
  })
})

const filteredOptions = computed(() => {
  const query = searchQuery.value.trim().toLowerCase()
  if (!query) return props.options
  return props.options.filter(
    (item) =>
      item.name.toLowerCase().includes(query) || String(item.id).includes(query),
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
          {{ t('services.fields.serverIdsPlaceholder') }}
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
            :aria-label="t('services.fields.removeServer', { name: item.name })"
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
          :aria-label="t('services.actions.clearAll')"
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
          :placeholder="t('services.fields.serverSearchPlaceholder')"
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
          {{ t('services.fields.noServers') }}
        </div>
        <div
          v-else-if="filteredOptions.length === 0"
          class="pk-multi-select__empty"
        >
          {{ t('services.fields.noMatchingServers') }}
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
            <span class="pk-multi-select__option-id">#{{ option.id }}</span>
            <span
              v-if="highlightUnsupportedLargePacket && !option.supports_large_packet"
              class="pk-multi-select__option-warn"
            >
              {{ t('services.unsupportedLargePacket') }}
            </span>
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
  min-width: 0;
}

.pk-multi-select__trigger {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-2);
  min-height: var(--pk-control-height);
  padding: var(--pk-space-1) var(--pk-space-3);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-background);
  color: var(--pk-foreground);
  cursor: pointer;
  transition: border-color var(--pk-transition-fast) ease;
}

.pk-multi-select__trigger:focus-visible,
.pk-multi-select__trigger--open {
  outline: 2px solid var(--pk-focus-ring);
  outline-offset: 1px;
  border-color: var(--pk-foreground);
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
  flex: 1;
  min-width: 0;
}

.pk-multi-select__placeholder {
  color: var(--pk-muted-foreground);
  font-size: var(--pk-text-sm);
}

.pk-multi-select__tag {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-1);
  max-width: 100%;
  padding: 2px var(--pk-space-2);
  border-radius: var(--pk-radius-sm);
  border: 1px solid var(--pk-border);
  background-color: var(--pk-muted);
  color: var(--pk-foreground);
  font-size: var(--pk-text-xs);
  font-weight: 500;
}

.pk-multi-select__tag-label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.pk-multi-select__tag-remove {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 0;
  border: none;
  background: transparent;
  color: var(--pk-muted-foreground);
  cursor: pointer;
}

.pk-multi-select__tag-remove:hover:not(:disabled) {
  color: var(--pk-foreground);
}

.pk-multi-select__controls {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-1);
  flex-shrink: 0;
}

.pk-multi-select__clear {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 2px;
  border: none;
  background: transparent;
  color: var(--pk-muted-foreground);
  cursor: pointer;
}

.pk-multi-select__clear:hover:not(:disabled) {
  color: var(--pk-foreground);
}

.pk-multi-select__chevron {
  color: var(--pk-muted-foreground);
}

.pk-multi-select__dropdown {
  position: absolute;
  top: calc(100% + 4px);
  left: 0;
  right: 0;
  z-index: 40;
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
  background-color: var(--pk-background);
  color: var(--pk-foreground);
  font-size: var(--pk-text-sm);
}

.pk-multi-select__search-input:focus {
  outline: 2px solid var(--pk-focus-ring);
  outline-offset: -1px;
}

.pk-multi-select__list {
  max-height: 220px;
  overflow-y: auto;
  padding: var(--pk-space-1);
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.pk-multi-select__empty {
  padding: var(--pk-space-3);
  text-align: center;
  color: var(--pk-muted-foreground);
  font-size: var(--pk-text-sm);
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

.pk-multi-select__option:hover {
  background-color: var(--pk-muted);
}

.pk-multi-select__option--selected {
  background-color: var(--pk-muted);
  font-weight: 500;
}

.pk-multi-select__option-main {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--pk-space-1);
  min-width: 0;
}

.pk-multi-select__option-name {
  word-break: break-word;
}

.pk-multi-select__option-id {
  color: var(--pk-muted-foreground);
  font-size: var(--pk-text-xs);
}

.pk-multi-select__option-warn {
  color: var(--pk-warning);
  font-size: var(--pk-text-xs);
}

.pk-multi-select__option-check {
  flex-shrink: 0;
  color: var(--pk-foreground);
}

.pk-multi-select__error {
  margin: 0;
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
  word-break: break-word;
}
</style>
