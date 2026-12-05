<script setup lang="ts">
import { computed, watch } from 'vue'
import { text as t } from '../../copy'
import { CircleHelp, RefreshCw, X } from '@lucide/vue'
import { RegionFlagIcon } from '../../shared'
import {
  PkButton,
  PkCheckbox,
  PkDialog,
  PkInput,
  PkSelect,
  PkSwitch,
  PkTextarea,
  type SelectOption,
} from '../../ui'
import { useAdminHttp } from '../http'
import { buildRegionSelectOptions, getRegionDisplayName } from '../regions'
import type { AdminServer, BillingCycleValue, GeoRefreshResponse, PlanTrafficTypeValue, UpdateChannelSelection, AutoUpdateMode } from '../servers'
import { useServerEdit } from '../useServerEdit'

const props = defineProps<{
  open: boolean
  server: AdminServer | null
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
  saved: [server: AdminServer]
  geoRefreshed: [id: number, geo: GeoRefreshResponse]
}>()

const adminHttp = useAdminHttp()

const edit = useServerEdit({
  http: adminHttp,
  t,
  onSaved: (server) => {
    emit('saved', server)
    emit('update:open', false)
  },
  onGeoRefreshed: (id, geo) => {
    emit('geoRefreshed', id, geo)
  },
})

watch(
  () => [props.open, props.server] as const,
  ([isOpen, server]) => {
    if (isOpen && server) {
      edit.initFromServer(server)
    }
  },
  { immediate: true },
)

const regionOptions = computed<SelectOption[]>(() =>
  buildRegionSelectOptions(),
)

const channelOptions = computed<SelectOption[]>(() => [
  { value: 'default', label: t('servers.configDialog.defaultUpdateChannel', { channel: t('settings.update.channels.' + edit.defaultUpdateChannel.value) }) },
  { value: 'stable', label: t('settings.update.channels.stable') },
  { value: 'dev', label: t('settings.update.channels.dev') },
])
const automaticOptions = computed<SelectOption[]>(() => [
  { value: 'default', label: t('servers.configDialog.defaultUpdateChannel', { channel: t(edit.defaultAutoUpdate.value ? 'settings.update.enabled' : 'settings.update.disabled') }) },
  { value: 'enabled', label: t('settings.update.enabled') },
  { value: 'disabled', label: t('settings.update.disabled') },
])

const detectedRegionText = computed(() => {
  if (!edit.regionDetected.value) {
    return t('servers.editDialog.regionUnknown')
  }
  return `${getRegionDisplayName(edit.regionDetected.value)} (${edit.regionDetected.value})`
})

function clearRegionManual() {
  edit.regionManual.value = ''
}

const cycleOptions = computed<SelectOption[]>(() => [
  { value: '', label: t('servers.editDialog.cycleNone') },
  { value: '日', label: t('servers.editDialog.cycleDay') },
  { value: '周', label: t('servers.editDialog.cycleWeek') },
  { value: '月', label: t('servers.editDialog.cycleMonth') },
  { value: '季', label: t('servers.editDialog.cycleQuarter') },
  { value: '半年', label: t('servers.editDialog.cycleHalfYear') },
  { value: '年', label: t('servers.editDialog.cycleYear') },
])

const trafficTypeOptions = computed<SelectOption[]>(() => [
  { value: '', label: t('servers.editDialog.trafficTypeNoneSelected') },
  { value: 'in', label: t('servers.editDialog.trafficTypeIn') },
  { value: 'both', label: t('servers.editDialog.trafficTypeBoth') },
  { value: 'none', label: t('servers.editDialog.trafficTypeNone') },
])

function close() {
  emit('update:open', false)
}

function setCycle(value: string) {
  edit.publicNoteCustom.value.cycle = value as BillingCycleValue
}

function setTrafficType(value: string) {
  edit.publicNoteCustom.value.trafficType = value as PlanTrafficTypeValue
}

function setAmountPreset(value: '0' | '-1') {
  edit.publicNoteCustom.value.amount =
    edit.publicNoteCustom.value.amount === value ? '' : value
}

async function onSubmit() {
  await edit.submit()
}
</script>

<template>
  <PkDialog
    :open="open"
    :title="t('servers.editDialog.title')"
    @update:open="emit('update:open', $event)"
  >
    <form
      id="pk-server-edit-form"
      class="pk-server-form"
      novalidate
      @submit.prevent="onSubmit"
    >
      <div class="pk-form-field">
        <label
          for="pk-server-name"
          class="pk-form-label"
        >
          {{ t('servers.editDialog.name') }}
        </label>
        <PkInput
          id="pk-server-name"
          v-model="edit.name.value"
          :disabled="edit.submitting.value"
          :error="edit.fieldErrors.value.name"
        />
      </div>

      <div class="pk-form-field" v-if="server?.auto_update_mode !== undefined">
        <label class="pk-form-label" for="pk-server-update-channel">{{ t('servers.configDialog.updateChannel') }}</label>
        <PkSelect id="pk-server-update-channel" :model-value="edit.updateChannel.value" :options="channelOptions" :disabled="edit.submitting.value" :error="edit.fieldErrors.value.update_channel" @update:model-value="edit.updateChannel.value = $event as UpdateChannelSelection" />
      </div>
      <div class="pk-form-field" v-if="server?.auto_update_mode !== undefined">
        <label class="pk-form-label" for="pk-server-auto-update">{{ t('servers.columns.autoUpdate') }}</label>
        <PkSelect id="pk-server-auto-update" :model-value="edit.autoUpdateMode.value" :options="automaticOptions" :disabled="edit.submitting.value" :error="edit.fieldErrors.value.auto_update_mode" @update:model-value="edit.autoUpdateMode.value = $event as AutoUpdateMode" />
      </div>

      <div class="pk-form-field">
        <label
          for="pk-server-region"
          class="pk-form-label"
        >
          {{ t('servers.editDialog.region') }}
        </label>
        <div class="pk-region-select-row">
          <PkSelect
            id="pk-server-region"
            v-model="edit.regionManual.value"
            :options="regionOptions"
            :disabled="edit.submitting.value"
            :error="edit.fieldErrors.value.region_manual"
          >
            <template #value="{ option }">
              <span class="pk-region-option">
                <RegionFlagIcon
                  :region="option.value"
                  class="pk-region-flag"
                />
                <span>{{ option.label }}</span>
              </span>
            </template>
            <template #option="{ option }">
              <span class="pk-region-option">
                <RegionFlagIcon
                  :region="option.value"
                  class="pk-region-flag"
                />
                <span>{{ option.label }}</span>
              </span>
            </template>
          </PkSelect>
          <PkButton
            v-if="edit.regionManual.value"
            variant="outline"
            icon-only
            :disabled="edit.submitting.value"
            :aria-label="t('servers.editDialog.clearRegion')"
            @click="clearRegionManual"
          >
            <X
              :size="16"
              aria-hidden="true"
            />
          </PkButton>
        </div>
        <div class="pk-geo-row">
          <span class="pk-geo-row__detected">
            <span>{{ t('servers.editDialog.regionDetectedLabel') }}:</span>
            <RegionFlagIcon
              v-if="edit.regionDetected.value"
              :region="edit.regionDetected.value"
              class="pk-region-flag"
            />
            <span>{{ detectedRegionText }}</span>
            <span
              v-if="edit.regionIp.value"
              class="pk-geo-row__ip"
            >
              ({{ edit.regionIp.value }})
            </span>
          </span>
          <div class="pk-geo-row__action">
            <PkButton
              variant="outline"
              size="sm"
              :loading="edit.refreshingGeo.value"
              :disabled="edit.submitting.value || edit.refreshingGeo.value"
              @click="edit.refreshGeo()"
            >
              <RefreshCw
                v-if="!edit.refreshingGeo.value"
                :size="14"
                aria-hidden="true"
              />
              <span>
                {{
                  edit.refreshingGeo.value
                    ? t('servers.editDialog.refreshingIpData')
                    : t('servers.editDialog.refreshIpData')
                }}
              </span>
            </PkButton>
            <span
              v-if="edit.geoError.value"
              class="pk-geo-row__error"
              role="alert"
            >
              {{ edit.geoError.value }}
            </span>
          </div>
        </div>
      </div>

      <div class="pk-form-field">
        <label
          for="pk-server-weight"
          class="pk-form-label"
        >
          {{ t('servers.editDialog.weight') }}
        </label>
        <PkInput
          id="pk-server-weight"
          v-model="edit.weight.value"
          type="number"
          :disabled="edit.submitting.value"
          :error="edit.fieldErrors.value.weight"
        />
      </div>

      <div class="pk-form-field">
        <PkCheckbox
          v-model="edit.enableDdns.value"
          :disabled="edit.submitting.value"
          :label="t('servers.editDialog.enableDdns')"
        />
      </div>

      <template v-if="edit.enableDdns.value">
        <div class="pk-form-field">
          <label
            for="pk-server-ddns-profiles"
            class="pk-form-label"
          >
            {{ t('servers.editDialog.ddnsProfileIds') }}
          </label>
          <PkInput
            id="pk-server-ddns-profiles"
            v-model="edit.ddnsProfileIdsText.value"
            :placeholder="t('servers.editDialog.ddnsProfileIdsPlaceholder')"
            :disabled="edit.submitting.value"
            :error="edit.fieldErrors.value.ddns_profile_ids"
          />
        </div>

        <div class="pk-form-field">
          <label
            for="pk-server-ddns-override"
            class="pk-form-label"
          >
            {{ t('servers.editDialog.ddnsDomainOverride') }}
          </label>
          <PkTextarea
            id="pk-server-ddns-override"
            v-model="edit.ddnsDomainOverrideText.value"
            :rows="3"
            monospace
            :placeholder="t('servers.editDialog.ddnsDomainOverridePlaceholder')"
            :disabled="edit.submitting.value"
            :error="edit.fieldErrors.value.ddns_domain_override"
          />
        </div>
      </template>

      <div class="pk-form-field">
        <PkCheckbox
          v-model="edit.hiddenForGuest.value"
          :disabled="edit.submitting.value"
          :label="t('servers.editDialog.hiddenForGuest')"
        />
      </div>

      <div class="pk-form-field">
        <label
          for="pk-server-private-note"
          class="pk-form-label"
        >
          {{ t('servers.editDialog.privateNote') }}
        </label>
        <PkTextarea
          id="pk-server-private-note"
          v-model="edit.privateNote.value"
          :rows="3"
          :disabled="edit.submitting.value"
          :error="edit.fieldErrors.value.private_note"
        />
      </div>

      <div class="pk-form-field">
        <div class="pk-public-note__header">
          <span class="pk-form-label pk-form-label--inline">
            <span>{{ t('servers.editDialog.publicNote') }}</span>
            <span
              class="pk-help-icon"
              :title="t('servers.editDialog.publicNoteHelp')"
              :aria-label="t('servers.editDialog.publicNoteHelp')"
              role="img"
            >
              <CircleHelp
                :size="15"
                aria-hidden="true"
              />
            </span>
          </span>

          <div
            class="pk-mode-switch"
            role="group"
            :aria-label="t('servers.editDialog.publicNote')"
          >
            <PkButton
              size="sm"
              :variant="edit.publicNoteMode.value === 'custom' ? 'primary' : 'outline'"
              :disabled="edit.submitting.value"
              @click="edit.switchPublicNoteMode('custom')"
            >
              {{ t('servers.editDialog.modeCustom') }}
            </PkButton>
            <PkButton
              size="sm"
              :variant="edit.publicNoteMode.value === 'raw' ? 'primary' : 'outline'"
              :disabled="edit.submitting.value"
              @click="edit.switchPublicNoteMode('raw')"
            >
              {{ t('servers.editDialog.modeRaw') }}
            </PkButton>
          </div>
        </div>

        <PkTextarea
          v-if="edit.publicNoteMode.value === 'raw'"
          id="pk-server-public-note-raw"
          v-model="edit.publicNoteRaw.value"
          :rows="6"
          monospace
          :disabled="edit.submitting.value"
          :error="edit.fieldErrors.value.public_note"
        />

        <div
          v-else
          class="pk-custom-note"
        >
          <fieldset class="pk-custom-note__group">
            <legend class="pk-custom-note__legend">
              {{ t('servers.editDialog.billingSection') }}
            </legend>

            <div class="pk-form-field">
              <label
                for="pk-billing-start"
                class="pk-form-label"
              >
                {{ t('servers.editDialog.startDate') }}
              </label>
              <PkInput
                id="pk-billing-start"
                v-model="edit.publicNoteCustom.value.startDate"
                :placeholder="t('servers.editDialog.datePlaceholder')"
                :disabled="edit.submitting.value"
              />
            </div>

            <div class="pk-form-field">
              <label
                for="pk-billing-end"
                class="pk-form-label"
              >
                {{ t('servers.editDialog.endDate') }}
              </label>
              <div class="pk-inline-row">
                <PkInput
                  id="pk-billing-end"
                  v-model="edit.publicNoteCustom.value.endDate"
                  :placeholder="t('servers.editDialog.datePlaceholder')"
                  :disabled="edit.submitting.value || edit.publicNoteCustom.value.noExpiry"
                />
                <PkSwitch
                  v-model="edit.publicNoteCustom.value.noExpiry"
                  :disabled="edit.submitting.value"
                  :label="t('servers.editDialog.noExpiry')"
                />
              </div>
            </div>

            <div class="pk-form-field">
              <PkSwitch
                v-model="edit.publicNoteCustom.value.autoRenewal"
                :disabled="edit.submitting.value"
                :label="t('servers.editDialog.autoRenewal')"
              />
            </div>

            <div class="pk-form-field">
              <label
                for="pk-billing-cycle"
                class="pk-form-label"
              >
                {{ t('servers.editDialog.cycle') }}
              </label>
              <PkSelect
                id="pk-billing-cycle"
                :model-value="edit.publicNoteCustom.value.cycle"
                :options="cycleOptions"
                :disabled="edit.submitting.value"
                @update:model-value="setCycle"
              />
            </div>

            <div class="pk-form-field">
              <label
                for="pk-billing-amount"
                class="pk-form-label"
              >
                {{ t('servers.editDialog.amount') }}
              </label>
              <div class="pk-inline-row">
                <PkInput
                  id="pk-billing-amount"
                  v-model="edit.publicNoteCustom.value.amount"
                  :disabled="edit.submitting.value"
                />
                <PkButton
                  size="sm"
                  :variant="edit.publicNoteCustom.value.amount === '0' ? 'primary' : 'outline'"
                  :disabled="edit.submitting.value"
                  @click="setAmountPreset('0')"
                >
                  {{ t('servers.editDialog.amountFree') }}
                </PkButton>
                <PkButton
                  size="sm"
                  :variant="edit.publicNoteCustom.value.amount === '-1' ? 'primary' : 'outline'"
                  :disabled="edit.submitting.value"
                  @click="setAmountPreset('-1')"
                >
                  {{ t('servers.editDialog.amountUsage') }}
                </PkButton>
              </div>
            </div>
          </fieldset>

          <fieldset class="pk-custom-note__group">
            <legend class="pk-custom-note__legend">
              {{ t('servers.editDialog.planSection') }}
            </legend>

            <div class="pk-form-field">
              <label
                for="pk-plan-bandwidth"
                class="pk-form-label"
              >
                {{ t('servers.editDialog.bandwidth') }}
              </label>
              <PkInput
                id="pk-plan-bandwidth"
                v-model="edit.publicNoteCustom.value.bandwidth"
                :disabled="edit.submitting.value"
              />
            </div>

            <div class="pk-form-field">
              <label
                for="pk-plan-traffic-vol"
                class="pk-form-label"
              >
                {{ t('servers.editDialog.trafficVol') }}
              </label>
              <PkInput
                id="pk-plan-traffic-vol"
                v-model="edit.publicNoteCustom.value.trafficVol"
                :disabled="edit.submitting.value"
              />
            </div>

            <div class="pk-form-field">
              <label
                for="pk-plan-traffic-type"
                class="pk-form-label"
              >
                {{ t('servers.editDialog.trafficType') }}
              </label>
              <PkSelect
                id="pk-plan-traffic-type"
                :model-value="edit.publicNoteCustom.value.trafficType"
                :options="trafficTypeOptions"
                :disabled="edit.submitting.value"
                @update:model-value="setTrafficType"
              />
            </div>

            <div class="pk-binary-grid">
              <div class="pk-form-field">
                <span class="pk-form-label">
                  {{ t('servers.editDialog.ipv4') }}
                </span>
                <div
                  class="pk-mode-switch"
                  role="radiogroup"
                  :aria-label="t('servers.editDialog.ipv4')"
                >
                  <PkButton
                    size="sm"
                    role="radio"
                    :aria-checked="edit.publicNoteCustom.value.ipv4"
                    :variant="edit.publicNoteCustom.value.ipv4 ? 'primary' : 'outline'"
                    :disabled="edit.submitting.value"
                    @click="edit.publicNoteCustom.value.ipv4 = true"
                  >
                    {{ t('servers.editDialog.optionYes') }}
                  </PkButton>
                  <PkButton
                    size="sm"
                    role="radio"
                    :aria-checked="!edit.publicNoteCustom.value.ipv4"
                    :variant="!edit.publicNoteCustom.value.ipv4 ? 'primary' : 'outline'"
                    :disabled="edit.submitting.value"
                    @click="edit.publicNoteCustom.value.ipv4 = false"
                  >
                    {{ t('servers.editDialog.optionNo') }}
                  </PkButton>
                </div>
              </div>

              <div class="pk-form-field">
                <span class="pk-form-label">
                  {{ t('servers.editDialog.ipv6') }}
                </span>
                <div
                  class="pk-mode-switch"
                  role="radiogroup"
                  :aria-label="t('servers.editDialog.ipv6')"
                >
                  <PkButton
                    size="sm"
                    role="radio"
                    :aria-checked="edit.publicNoteCustom.value.ipv6"
                    :variant="edit.publicNoteCustom.value.ipv6 ? 'primary' : 'outline'"
                    :disabled="edit.submitting.value"
                    @click="edit.publicNoteCustom.value.ipv6 = true"
                  >
                    {{ t('servers.editDialog.optionYes') }}
                  </PkButton>
                  <PkButton
                    size="sm"
                    role="radio"
                    :aria-checked="!edit.publicNoteCustom.value.ipv6"
                    :variant="!edit.publicNoteCustom.value.ipv6 ? 'primary' : 'outline'"
                    :disabled="edit.submitting.value"
                    @click="edit.publicNoteCustom.value.ipv6 = false"
                  >
                    {{ t('servers.editDialog.optionNo') }}
                  </PkButton>
                </div>
              </div>
            </div>

            <div class="pk-form-field">
              <label
                for="pk-plan-route"
                class="pk-form-label"
              >
                {{ t('servers.editDialog.networkRoute') }}
              </label>
              <PkInput
                id="pk-plan-route"
                v-model="edit.publicNoteCustom.value.networkRoute"
                :placeholder="t('servers.editDialog.networkRoutePlaceholder')"
                :disabled="edit.submitting.value"
              />
            </div>

            <div class="pk-form-field">
              <label
                for="pk-plan-extra"
                class="pk-form-label"
              >
                {{ t('servers.editDialog.extra') }}
              </label>
              <PkInput
                id="pk-plan-extra"
                v-model="edit.publicNoteCustom.value.extra"
                :placeholder="t('servers.editDialog.extraPlaceholder')"
                :disabled="edit.submitting.value"
              />
            </div>
          </fieldset>

          <p
            v-if="edit.fieldErrors.value.public_note"
            class="pk-form-error"
            role="alert"
          >
            {{ edit.fieldErrors.value.public_note }}
          </p>
        </div>
      </div>

      <p
        v-if="edit.formError.value"
        class="pk-form-error"
        role="alert"
      >
        {{ edit.formError.value }}
      </p>
    </form>

    <template #footer>
      <PkButton
        variant="secondary"
        :disabled="edit.submitting.value"
        @click="close"
      >
        {{ t('servers.actions.close') }}
      </PkButton>
      <PkButton
        type="button"
        variant="primary"
        :loading="edit.submitting.value"
        :disabled="edit.submitting.value"
        @click="onSubmit"
      >
        {{
          edit.submitting.value ? t('servers.actions.submitting') : t('servers.actions.submit')
        }}
      </PkButton>
    </template>
  </PkDialog>
</template>

<style scoped>
.pk-server-form {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
}

.pk-form-field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
}

.pk-form-label {
  font-size: var(--pk-text-base);
  font-weight: 500;
  color: var(--pk-foreground);
}

.pk-form-label--inline {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-1);
}

.pk-help-icon {
  display: inline-flex;
  align-items: center;
  color: var(--pk-muted-foreground);
}

.pk-region-select-row {
  display: flex;
  align-items: flex-start;
  gap: var(--pk-space-2);
}

.pk-region-select-row > :first-child {
  flex: 1 1 auto;
  min-width: 0;
}

.pk-region-option {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-2);
  min-width: 0;
}

.pk-region-flag {
  flex-shrink: 0;
  border-radius: 2px;
}

.pk-geo-row {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: var(--pk-space-2);
  flex-wrap: wrap;
}

.pk-geo-row__detected {
  display: inline-flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--pk-space-1);
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
  word-break: break-word;
  padding-top: 6px;
}

.pk-geo-row__action {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: var(--pk-space-1);
  max-width: 100%;
}

.pk-geo-row__error {
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  text-align: right;
  word-break: break-word;
}

.pk-geo-row__ip {
  font-family: var(--pk-font-mono);
}

.pk-binary-grid {
  display: flex;
  flex-wrap: wrap;
  gap: var(--pk-space-4);
}

.pk-public-note__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-2);
  flex-wrap: wrap;
}

.pk-mode-switch {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-1);
}

.pk-custom-note {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
}

.pk-custom-note__group {
  margin: 0;
  padding: var(--pk-space-3);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
}

.pk-custom-note__legend {
  padding: 0 var(--pk-space-1);
  font-size: var(--pk-text-sm);
  font-weight: 600;
  color: var(--pk-muted-foreground);
}

.pk-inline-row {
  display: flex;
  align-items: center;
  gap: var(--pk-space-2);
  flex-wrap: wrap;
}

.pk-inline-row > :first-child {
  flex: 1 1 180px;
}

.pk-form-error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  word-break: break-word;
}
</style>
