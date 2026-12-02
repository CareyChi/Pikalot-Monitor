<script setup lang="ts">
import { computed, onMounted } from 'vue'
import { useI18n } from 'vue-i18n'
import { ArrowDown, ArrowUp, X } from '@lucide/vue'
import {
  PkBadge,
  PkButton,
  PkEmpty,
  PkInput,
  PkSelect,
  PkSpinner,
  PkSwitch,
  PkToast,
  type SelectOption,
} from '../../ui'
import NetcardServiceMultiSelect from '../components/NetcardServiceMultiSelect.vue'
import SettingsTabs from '../components/SettingsTabs.vue'
import { useAdminHttp } from '../http'
import {
  createNetcardController,
  REFERENCE_SERVICE_NONE,
} from '../netcard'
import { useToast } from '../useToast'

const { t } = useI18n()
const adminHttp = useAdminHttp()
const toast = useToast()

const controller = createNetcardController({
  http: adminHttp,
  t: (key) => t(key),
})

const showThemeUnusedNotice = computed(
  () =>
    controller.moduleState.value !== null
    && !controller.moduleState.value.used_by_theme
    && !controller.themeUnusedNoticed.value,
)

const referenceServiceOptions = computed<SelectOption[]>(() => {
  const options: SelectOption[] = [
    {
      value: REFERENCE_SERVICE_NONE,
      label: t('settings.netcard.referenceNone'),
    },
  ]
  for (const service of controller.services.value) {
    options.push({
      value: String(service.id),
      label: `${service.name} (#${service.id})`,
    })
  }
  return options
})

async function onToggleModule(nextEnabled: boolean): Promise<void> {
  const ok = await controller.setModuleEnabled(nextEnabled)
  if (ok) {
    toast.show(
      nextEnabled
        ? t('settings.netcard.toast.moduleEnabled')
        : t('settings.netcard.toast.moduleDisabled'),
      'success',
    )
  }
}

async function onSubmit(): Promise<void> {
  const ok = await controller.save()
  if (ok) {
    toast.show(t('settings.netcard.toast.saved'), 'success')
  }
}

function getGroupFieldError(index: number, field?: 'name' | 'service_ids'): string | undefined {
  const key = field ? `groups.${index}.${field}` : `groups.${index}`
  return controller.fieldErrors.value[key]
}

onMounted(() => {
  void controller.load()
})

defineExpose({
  controller,
  onToggleModule,
  onSubmit,
})
</script>

<template>
  <section class="pk-netcard-page">
    <SettingsTabs active="netcard" />

    <div class="pk-module-bar">
      <div class="pk-module-bar__main">
        <PkSwitch
          id="pk-netcard-module-switch"
          :model-value="controller.moduleState.value?.enabled ?? false"
          :disabled="controller.loading.value || controller.moduleUpdating.value || controller.moduleState.value === null"
          :label="t('settings.netcard.module.label')"
          @update:model-value="onToggleModule"
        />
        <PkBadge
          v-if="controller.moduleState.value && !controller.moduleState.value.enabled"
          variant="neutral"
        >
          {{ t('settings.netcard.module.disabledStatus') }}
        </PkBadge>
      </div>
      <p
        v-if="controller.moduleError.value"
        class="pk-module-bar__error"
        role="alert"
      >
        {{ controller.moduleError.value }}
      </p>
    </div>

    <div
      v-if="showThemeUnusedNotice"
      class="pk-netcard-notice"
      role="status"
    >
      <span class="pk-netcard-notice__text">
        {{ t('settings.netcard.themeUnusedNotice') }}
      </span>
      <PkButton
        variant="ghost"
        size="sm"
        icon-only
        :aria-label="t('settings.netcard.actions.dismissNotice')"
        @click="controller.dismissThemeUnusedNotice"
      >
        <X
          :size="14"
          aria-hidden="true"
        />
      </PkButton>
    </div>

    <div
      v-if="controller.loading.value"
      class="pk-netcard-state"
      aria-live="polite"
    >
      <PkSpinner />
    </div>

    <div
      v-else-if="controller.loadError.value"
      class="pk-netcard-error"
      role="alert"
    >
      <span class="pk-netcard-error__text">{{ controller.loadError.value }}</span>
      <PkButton
        variant="outline"
        size="sm"
        @click="controller.load()"
      >
        {{ t('settings.netcard.retry') }}
      </PkButton>
    </div>

    <form
      v-else-if="controller.loaded.value"
      class="pk-netcard-form"
      @submit.prevent="onSubmit"
    >
      <div
        v-if="controller.services.value.length === 0"
        class="pk-netcard-empty-services"
        role="status"
      >
        <PkEmpty :text="t('settings.netcard.emptyServices')" />
      </div>

      <p
        v-if="controller.formError.value"
        class="pk-netcard-form__error"
        role="alert"
      >
        {{ controller.formError.value }}
      </p>

      <div class="pk-netcard-section">
        <div class="pk-netcard-field">
          <PkSwitch
            id="netcard-auto-operator"
            v-model="controller.form.auto_by_operator"
            :label="t('settings.netcard.fields.autoByOperator')"
          />
        </div>
        <div class="pk-netcard-section__header">
          <h2 class="pk-netcard-section__title">
            {{ t('settings.netcard.groups.title') }}
          </h2>
        </div>

        <p
          v-if="controller.fieldErrors.value.groups"
          class="pk-netcard-field-error"
          role="alert"
        >
          {{ controller.fieldErrors.value.groups }}
        </p>

        <div
          v-if="controller.form.groups.length === 0"
          class="pk-netcard-groups-empty"
        >
          <PkEmpty :text="t('settings.netcard.groups.empty')" />
        </div>

        <div
          v-else
          class="pk-netcard-groups"
        >
          <div
            v-for="(group, index) in controller.form.groups"
            :key="group.uid"
            class="pk-netcard-group-card"
          >
            <div class="pk-netcard-group-card__header">
              <span class="pk-netcard-group-card__title">
                {{ group.name.trim() || t('settings.netcard.groups.unnamed', { index: index + 1 }) }}
              </span>
              <div class="pk-netcard-group-card__actions">
                <PkButton
                  variant="outline"
                  size="sm"
                  icon-only
                  type="button"
                  :disabled="index === 0"
                  :aria-label="t('settings.netcard.actions.moveUp', { name: group.name || group.key || index + 1 })"
                  @click="controller.moveGroup(index, -1)"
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
                  type="button"
                  :disabled="index === controller.form.groups.length - 1"
                  :aria-label="t('settings.netcard.actions.moveDown', { name: group.name || group.key || index + 1 })"
                  @click="controller.moveGroup(index, 1)"
                >
                  <ArrowDown
                    :size="14"
                    aria-hidden="true"
                  />
                </PkButton>
              </div>
            </div>

            <div class="pk-netcard-field">
              <label
                class="pk-netcard-field__label"
                :for="`netcard-group-name-${group.uid}`"
              >
                {{ t('settings.netcard.fields.groupName') }}
              </label>
              <PkInput
                :id="`netcard-group-name-${group.uid}`"
                v-model="group.name"
                :error="getGroupFieldError(index, 'name')"
              />
            </div>

            <div v-if="!controller.form.auto_by_operator" class="pk-netcard-field">
              <label
                class="pk-netcard-field__label"
                :for="`netcard-group-services-${group.uid}`"
              >
                {{ t('settings.netcard.fields.serviceIds') }}
              </label>
              <NetcardServiceMultiSelect
                :id="`netcard-group-services-${group.uid}`"
                v-model="group.service_ids"
                :options="controller.services.value"
                :error="getGroupFieldError(index, 'service_ids')"
              />
            </div>

            <p
              v-if="getGroupFieldError(index)"
              class="pk-netcard-field-error"
              role="alert"
            >
              {{ getGroupFieldError(index) }}
            </p>
          </div>
        </div>
      </div>

      <div class="pk-netcard-window-grid">
        <div class="pk-netcard-field">
          <label
            class="pk-netcard-field__label"
            for="netcard-window-start"
          >
            {{ t('settings.netcard.fields.windowStart') }}
          </label>
          <PkInput
            id="netcard-window-start"
            v-model="controller.form.window_start"
            placeholder="14:00"
            :error="controller.fieldErrors.value.window_start"
          />
        </div>

        <div class="pk-netcard-field">
          <label
            class="pk-netcard-field__label"
            for="netcard-window-hours"
          >
            {{ t('settings.netcard.fields.windowHours') }}
          </label>
          <PkInput
            id="netcard-window-hours"
            v-model="controller.form.window_hours"
            type="number"
            min="1"
            max="24"
            step="1"
            :error="controller.fieldErrors.value.window_hours"
          />
        </div>
      </div>

      <div class="pk-netcard-field pk-netcard-field--reference">
        <label
          class="pk-netcard-field__label"
          for="netcard-reference-service"
        >
          {{ t('settings.netcard.fields.referenceService') }}
        </label>
        <PkSelect
          id="netcard-reference-service"
          v-model="controller.form.reference_service_id"
          :options="referenceServiceOptions"
          :error="controller.fieldErrors.value.reference_service_id"
        />
      </div>

      <div class="pk-netcard-form__actions">
        <PkButton
          variant="primary"
          type="submit"
          :disabled="controller.saving.value"
        >
          {{
            controller.saving.value
              ? t('settings.netcard.actions.saving')
              : t('settings.netcard.actions.save')
          }}
        </PkButton>
      </div>
    </form>

    <PkToast
      v-model:open="toast.open.value"
      :message="toast.message.value"
      :variant="toast.variant.value"
    />
  </section>
</template>

<style scoped>
.pk-netcard-page {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
  min-width: 0;
}

.pk-module-bar {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  padding: var(--pk-space-3) var(--pk-space-4);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
}

.pk-module-bar__main {
  display: flex;
  align-items: center;
  gap: var(--pk-space-3);
  flex-wrap: wrap;
}

.pk-module-bar__error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  overflow-wrap: anywhere;
}

.pk-netcard-notice {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  padding: var(--pk-space-2) var(--pk-space-4);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-muted);
  color: var(--pk-foreground);
  font-size: var(--pk-text-sm);
}

.pk-netcard-notice__text {
  min-width: 0;
  overflow-wrap: anywhere;
}

.pk-netcard-state {
  display: flex;
  align-items: center;
  justify-content: center;
  padding: var(--pk-space-6) var(--pk-space-4);
}

.pk-netcard-error {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  padding: var(--pk-space-3) var(--pk-space-4);
  border-radius: var(--pk-radius-md);
  border: 1px solid var(--pk-danger);
  background-color: var(--pk-card);
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
}

.pk-netcard-error__text {
  min-width: 0;
  overflow-wrap: anywhere;
}

.pk-netcard-form {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-5);
  max-width: 780px;
  min-width: 0;
}

.pk-netcard-form__error,
.pk-netcard-field-error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  overflow-wrap: anywhere;
}

.pk-netcard-empty-services,
.pk-netcard-groups-empty {
  padding: var(--pk-space-4);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
}

.pk-netcard-section {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
  min-width: 0;
}

.pk-netcard-section__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  flex-wrap: wrap;
}

.pk-netcard-section__title {
  margin: 0;
  font-size: var(--pk-text-base);
  font-weight: 600;
  color: var(--pk-foreground);
}

.pk-netcard-groups {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
}

.pk-netcard-group-card {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
  padding: var(--pk-space-4);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
  min-width: 0;
}

.pk-netcard-group-card__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-2);
  flex-wrap: wrap;
}

.pk-netcard-group-card__title {
  font-size: var(--pk-text-sm);
  font-weight: 600;
  color: var(--pk-foreground);
  min-width: 0;
  overflow-wrap: anywhere;
}

.pk-netcard-group-card__actions {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-1);
  flex-shrink: 0;
}

.pk-netcard-window-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--pk-space-3);
}

.pk-netcard-field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  min-width: 0;
}

.pk-netcard-field--reference {
  max-width: 420px;
}

.pk-netcard-field__label {
  font-size: var(--pk-text-sm);
  font-weight: 500;
  color: var(--pk-foreground);
}

.pk-netcard-form__actions {
  display: flex;
  align-items: center;
  justify-content: flex-start;
}

@media (max-width: 640px) {
  .pk-netcard-window-grid {
    grid-template-columns: minmax(0, 1fr);
  }

  .pk-netcard-field--reference {
    max-width: none;
  }

  .pk-netcard-error {
    flex-direction: column;
    align-items: flex-start;
  }
}
</style>
