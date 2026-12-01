<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import DefaultThemeEditor from './DefaultThemeEditor.vue'
import GenericFieldEditor from './GenericFieldEditor.vue'
import type { FieldErrorMap, SettingsSchemaItem, SettingValue, ThemeSettings } from './types'
import {
  issuesToErrorMap,
  resolveSettingsWithDefaults,
  validateThemeSettings,
} from './validation'

const props = withDefaults(
  defineProps<{
    schema: SettingsSchemaItem[]
    modelValue: ThemeSettings
    isBuiltinDefault?: boolean
    serverErrors?: Record<string, string>
  }>(),
  {
    isBuiltinDefault: false,
    serverErrors: () => ({}),
  },
)

const emit = defineEmits<{
  'update:modelValue': [value: ThemeSettings]
}>()

const { t } = useI18n()
const clientErrors = ref<FieldErrorMap>({})

// 切换 schema 或主题类型时清空上次本地校验错误
watch(
  () => [props.schema, props.isBuiltinDefault] as const,
  () => {
    clientErrors.value = {}
  },
)

const resolvedSettings = computed<ThemeSettings>(() =>
  resolveSettingsWithDefaults(props.schema, props.modelValue ?? {}),
)

const mergedErrors = computed<FieldErrorMap>(() => ({
  ...(props.serverErrors ?? {}),
  ...clientErrors.value,
}))

function updateField(key: string, value: SettingValue): void {
  const next: ThemeSettings = {
    ...resolvedSettings.value,
    [key]: value,
  }
  emit('update:modelValue', next)
}

function updateFields(patch: ThemeSettings): void {
  const next: ThemeSettings = {
    ...resolvedSettings.value,
    ...patch,
  }
  emit('update:modelValue', next)
}

function clearClientError(path: string): void {
  if (!(path in clientErrors.value)) return
  const next = { ...clientErrors.value }
  delete next[path]
  clientErrors.value = next
}

function validate(): boolean {
  const issues = validateThemeSettings(
    props.schema,
    resolvedSettings.value,
    props.isBuiltinDefault,
  )
  clientErrors.value = issuesToErrorMap(issues, (key) => t(key))
  return issues.length === 0
}

defineExpose({
  validate,
})
</script>

<template>
  <div class="theme-settings-form">
    <DefaultThemeEditor
      v-if="isBuiltinDefault"
      :schema="schema"
      :settings="resolvedSettings"
      :errors="mergedErrors"
      @update-field="updateField"
      @update-fields="updateFields"
      @clear-error="clearClientError"
    />

    <div
      v-else
      class="theme-settings-form__generic"
    >
      <GenericFieldEditor
        v-for="field in schema"
        :key="field.key"
        :field="field"
        :model-value="resolvedSettings[field.key]"
        :errors="mergedErrors"
        @update:model-value="(val) => updateField(field.key, val)"
        @clear-error="clearClientError"
      />
    </div>
  </div>
</template>

<style scoped>
.theme-settings-form {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-5);
  min-width: 0;
  width: 100%;
}

.theme-settings-form__generic {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-5);
  min-width: 0;
}
</style>
