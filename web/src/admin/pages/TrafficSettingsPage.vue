<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Pencil, SlidersHorizontal, Trash2, X } from '@lucide/vue'
import {
  PkBadge,
  PkButton,
  PkEmpty,
  PkSwitch,
  PkTable,
  PkToast,
} from '../../ui'
import SettingsTabs from '../components/SettingsTabs.vue'
import TrafficCalibrationDialog from '../components/TrafficCalibrationDialog.vue'
import TrafficConfigDialog from '../components/TrafficConfigDialog.vue'
import TrafficDeleteDialog from '../components/TrafficDeleteDialog.vue'
import { useAdminHttp } from '../http'
import {
  computeExpiryRemainingDays,
  computeTrafficProgress,
  createTrafficController,
  formatTrafficBytes,
  type TrafficCalibrationPayload,
  type TrafficDirection,
  type TrafficNodeConfigPayload,
  type TrafficNodeItem,
} from '../traffic'
import { useToast } from '../useToast'

const { t } = useI18n()
const adminHttp = useAdminHttp()
const toast = useToast()

const controller = createTrafficController({
  http: adminHttp,
})

const configDialogOpen = ref(false)
const calibrationDialogOpen = ref(false)
const deleteDialogOpen = ref(false)
const activeNode = ref<TrafficNodeItem | null>(null)

const showThemeUnusedNotice = computed(
  () =>
    controller.moduleState.value !== null
    && !controller.moduleState.value.used_by_theme
    && !controller.themeUnusedNoticed.value,
)

async function onToggleModule(nextEnabled: boolean): Promise<void> {
  const ok = await controller.setModuleEnabled(nextEnabled)
  if (ok) {
    toast.show(
      nextEnabled
        ? t('settings.traffic.toast.moduleEnabled')
        : t('settings.traffic.toast.moduleDisabled'),
      'success',
    )
  }
}

function openConfig(node: TrafficNodeItem): void {
  activeNode.value = node
  configDialogOpen.value = true
}

function openCalibration(node: TrafficNodeItem): void {
  if (!node.config) return
  activeNode.value = node
  calibrationDialogOpen.value = true
}

function openDelete(node: TrafficNodeItem): void {
  if (!node.config) return
  activeNode.value = node
  deleteDialogOpen.value = true
}

async function handleSaveConfig(nodeId: number, payload: TrafficNodeConfigPayload): Promise<void> {
  await controller.saveNodeConfig(nodeId, payload)
}

function onConfigSaved(): void {
  toast.show(t('settings.traffic.toast.configSaved'), 'success')
  void controller.load()
}

async function handleDeleteConfig(nodeId: number): Promise<void> {
  await controller.deleteNodeConfig(nodeId)
}

function onConfigDeleted(): void {
  toast.show(t('settings.traffic.toast.configDeleted'), 'success')
  void controller.load()
}

async function handleSaveCalibration(
  nodeId: number,
  payload: TrafficCalibrationPayload,
): Promise<void> {
  await controller.saveCalibration(nodeId, payload)
}

async function handleClearCalibration(nodeId: number): Promise<void> {
  await controller.clearCalibration(nodeId)
}

function onCalibrationSaved(): void {
  toast.show(t('settings.traffic.toast.calibrationSaved'), 'success')
  void controller.load()
}

function onCalibrationCleared(): void {
  toast.show(t('settings.traffic.toast.calibrationCleared'), 'success')
  void controller.load()
}

function directionLabel(direction: TrafficDirection): string {
  return t(`settings.traffic.directions.${direction}`)
}

function expiryMeta(expiresOn: string | null): {
  date: string
  daysText: string
  urgent: boolean
} | null {
  if (!expiresOn) return null
  const days = computeExpiryRemainingDays(expiresOn)
  if (days === null) {
    return { date: expiresOn, daysText: '', urgent: false }
  }
  if (days < 0) {
    return {
      date: expiresOn,
      daysText: t('settings.traffic.expiry.expired', { days: Math.abs(days) }),
      urgent: true,
    }
  }
  if (days === 0) {
    return {
      date: expiresOn,
      daysText: t('settings.traffic.expiry.today'),
      urgent: true,
    }
  }
  return {
    date: expiresOn,
    daysText: t('settings.traffic.expiry.remaining', { days }),
    urgent: days <= 7,
  }
}

onMounted(() => {
  void controller.load()
})

defineExpose({
  controller,
  configDialogOpen,
  calibrationDialogOpen,
  deleteDialogOpen,
  activeNode,
  openConfig,
  openCalibration,
  openDelete,
  onToggleModule,
})
</script>

<template>
  <section class="pk-traffic-page">
    <SettingsTabs active="traffic" />

    <div class="pk-module-bar">
      <div class="pk-module-bar__main">
        <PkSwitch
          id="pk-traffic-module-switch"
          :model-value="controller.moduleState.value?.enabled ?? false"
          :disabled="controller.loading.value || controller.moduleUpdating.value || controller.moduleState.value === null"
          :label="t('settings.traffic.module.label')"
          @update:model-value="onToggleModule"
        />
        <PkBadge
          v-if="controller.moduleState.value && !controller.moduleState.value.enabled"
          variant="neutral"
        >
          {{ t('settings.traffic.module.disabledStatus') }}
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
      class="pk-traffic-notice"
      role="status"
    >
      <span class="pk-traffic-notice__text">
        {{ t('settings.traffic.themeUnusedNotice') }}
      </span>
      <PkButton
        variant="ghost"
        size="sm"
        icon-only
        :aria-label="t('settings.traffic.actions.dismissNotice')"
        @click="controller.dismissThemeUnusedNotice"
      >
        <X
          :size="14"
          aria-hidden="true"
        />
      </PkButton>
    </div>

    <div
      v-if="controller.loadError.value"
      class="pk-traffic-error"
      role="alert"
    >
      <span class="pk-traffic-error__text">{{ controller.loadError.value }}</span>
      <PkButton
        variant="outline"
        size="sm"
        @click="controller.load()"
      >
        {{ t('settings.traffic.retry') }}
      </PkButton>
    </div>

    <PkTable
      class="pk-traffic-table"
      role="region"
      :aria-label="t('settings.traffic.title')"
      tabindex="0"
      :loading="controller.loading.value"
    >
      <thead>
        <tr>
          <th class="pk-col-name">
            {{ t('settings.traffic.columns.name') }}
          </th>
          <th class="pk-col-quota">
            {{ t('settings.traffic.columns.quota') }}
          </th>
          <th class="pk-col-direction">
            {{ t('settings.traffic.columns.direction') }}
          </th>
          <th class="pk-col-reset">
            {{ t('settings.traffic.columns.resetDay') }}
          </th>
          <th class="pk-col-usage">
            {{ t('settings.traffic.columns.usage') }}
          </th>
          <th class="pk-col-expiry">
            {{ t('settings.traffic.columns.expiry') }}
          </th>
          <th class="pk-col-actions">
            {{ t('settings.traffic.columns.actions') }}
          </th>
        </tr>
      </thead>
      <tbody>
        <tr v-if="!controller.loading.value && controller.nodes.value.length === 0">
          <td
            colspan="7"
            class="pk-traffic-empty"
          >
            <PkEmpty :text="t('settings.traffic.empty')" />
          </td>
        </tr>
        <tr
          v-for="row in controller.nodes.value"
          :key="row.id"
        >
          <td class="pk-col-name">
            <span class="pk-node-name">{{ row.name }}</span>
          </td>
          <td class="pk-col-quota">
            <PkBadge
              v-if="!row.config"
              variant="neutral"
            >
              {{ t('settings.traffic.unconfigured') }}
            </PkBadge>
            <PkBadge
              v-else-if="row.config.quota_bytes === null"
              variant="blue"
            >
              {{ t('settings.traffic.unlimited') }}
            </PkBadge>
            <span
              v-else
              class="pk-numeric"
            >
              {{ formatTrafficBytes(row.config.quota_bytes) }}
            </span>
          </td>
          <td class="pk-col-direction">
            <span v-if="row.config">{{ directionLabel(row.config.direction) }}</span>
            <span
              v-else
              class="pk-muted-cell"
            >—</span>
          </td>
          <td class="pk-col-reset">
            <span
              v-if="row.config"
              class="pk-numeric"
            >
              {{ t('settings.traffic.resetDayValue', { day: row.config.reset_day }) }}
            </span>
            <span
              v-else
              class="pk-muted-cell"
            >—</span>
          </td>
          <td class="pk-col-usage">
            <span
              v-if="!row.config"
              class="pk-muted-cell"
            >—</span>
            <div
              v-else-if="row.used_bytes === null"
              class="pk-usage-cell"
            >
              <span class="pk-muted-cell">{{ t('settings.traffic.noData') }}</span>
            </div>
            <div
              v-else-if="row.config.quota_bytes === null"
              class="pk-usage-cell"
            >
              <div class="pk-usage-meta">
                <span class="pk-numeric">
                  {{ t('settings.traffic.usedOnly', { used: formatTrafficBytes(row.used_bytes) }) }}
                </span>
                <PkBadge
                  v-if="row.calibration"
                  variant="neutral"
                >
                  {{ t('settings.traffic.calibrated') }}
                </PkBadge>
              </div>
            </div>
            <div
              v-else
              class="pk-usage-cell"
            >
              <template
                v-for="progress in [computeTrafficProgress(row.used_bytes, row.config.quota_bytes)]"
                :key="`${row.id}-${progress.remainingPercentText}`"
              >
                <div class="pk-usage-meta">
                  <span class="pk-numeric">
                    {{
                      t('settings.traffic.usedOfQuota', {
                        used: formatTrafficBytes(row.used_bytes),
                        quota: formatTrafficBytes(row.config.quota_bytes),
                      })
                    }}
                  </span>
                  <span
                    class="pk-usage-percent pk-numeric"
                    :class="{ 'pk-usage-percent--danger': progress.usedUp }"
                  >
                    {{
                      progress.usedUp
                        ? t('settings.traffic.usedUp')
                        : `${progress.remainingPercentText}%`
                    }}
                  </span>
                  <PkBadge
                    v-if="row.calibration"
                    variant="neutral"
                  >
                    {{ t('settings.traffic.calibrated') }}
                  </PkBadge>
                </div>
                <div
                  class="pk-progress-track"
                  :class="{ 'pk-progress-track--used-up': progress.usedUp }"
                  role="progressbar"
                  :aria-valuenow="Math.round(progress.remainingPercent)"
                  aria-valuemin="0"
                  aria-valuemax="100"
                >
                  <div
                    class="pk-progress-fill"
                    :class="`pk-progress-fill--${progress.tone}`"
                    :style="{ width: `${progress.remainingPercent}%` }"
                  />
                </div>
              </template>
            </div>
          </td>
          <td class="pk-col-expiry">
            <template v-if="row.config && expiryMeta(row.config.expires_on)">
              <div
                v-for="info in [expiryMeta(row.config.expires_on)!]"
                :key="info.date"
                class="pk-expiry-cell"
              >
                <span class="pk-numeric">{{ info.date }}</span>
                <span
                  v-if="info.daysText"
                  class="pk-expiry-days"
                  :class="{ 'pk-expiry-days--urgent': info.urgent }"
                >
                  {{ info.daysText }}
                </span>
              </div>
            </template>
            <span
              v-else
              class="pk-muted-cell"
            >—</span>
          </td>
          <td class="pk-col-actions">
            <div class="pk-row-actions">
              <PkButton
                variant="outline"
                icon-only
                size="sm"
                :aria-label="t('settings.traffic.actions.edit', { name: row.name })"
                @click="openConfig(row)"
              >
                <Pencil
                  :size="14"
                  aria-hidden="true"
                />
              </PkButton>
              <PkButton
                variant="outline"
                icon-only
                size="sm"
                :disabled="!row.config"
                :aria-label="t('settings.traffic.actions.calibrate', { name: row.name })"
                @click="openCalibration(row)"
              >
                <SlidersHorizontal
                  :size="14"
                  aria-hidden="true"
                />
              </PkButton>
              <PkButton
                v-if="row.config"
                variant="danger"
                icon-only
                size="sm"
                :aria-label="t('settings.traffic.actions.delete', { name: row.name })"
                @click="openDelete(row)"
              >
                <Trash2
                  :size="14"
                  aria-hidden="true"
                />
              </PkButton>
            </div>
          </td>
        </tr>
      </tbody>
    </PkTable>

    <TrafficConfigDialog
      v-model:open="configDialogOpen"
      :node="activeNode"
      :on-save="handleSaveConfig"
      @saved="onConfigSaved"
    />

    <TrafficCalibrationDialog
      v-model:open="calibrationDialogOpen"
      :node="activeNode"
      :on-save="handleSaveCalibration"
      :on-clear="handleClearCalibration"
      @saved="onCalibrationSaved"
      @cleared="onCalibrationCleared"
    />

    <TrafficDeleteDialog
      v-model:open="deleteDialogOpen"
      :node="activeNode"
      :on-confirm="handleDeleteConfig"
      @deleted="onConfigDeleted"
    />

    <PkToast
      v-model:open="toast.open.value"
      :message="toast.message.value"
      :variant="toast.variant.value"
    />
  </section>
</template>

<style scoped>
.pk-traffic-page {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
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

.pk-traffic-notice {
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

.pk-traffic-notice__text {
  min-width: 0;
  overflow-wrap: anywhere;
}

.pk-traffic-error {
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

.pk-traffic-error__text {
  min-width: 0;
  overflow-wrap: anywhere;
}

.pk-traffic-empty {
  padding: var(--pk-space-6) var(--pk-space-4);
}

.pk-col-name {
  min-width: 140px;
  max-width: 240px;
}

.pk-node-name {
  display: block;
  font-weight: 500;
  overflow-wrap: anywhere;
}

.pk-col-quota {
  min-width: 96px;
  white-space: nowrap;
}

.pk-col-direction {
  min-width: 76px;
  white-space: nowrap;
}

.pk-col-reset {
  min-width: 84px;
  white-space: nowrap;
}

.pk-col-usage {
  min-width: 220px;
}

.pk-usage-cell {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
}

.pk-usage-meta {
  display: flex;
  align-items: center;
  gap: var(--pk-space-2);
  flex-wrap: wrap;
  font-size: var(--pk-text-xs);
}

.pk-usage-percent {
  color: var(--pk-muted-foreground);
}

.pk-usage-percent--danger {
  color: var(--pk-status-red);
  font-weight: 500;
}

.pk-progress-track {
  width: 100%;
  height: 6px;
  border-radius: var(--pk-radius-pill);
  background-color: var(--pk-muted);
  overflow: hidden;
  box-sizing: border-box;
}

.pk-progress-track--used-up {
  border: 1px solid var(--pk-status-red);
  background-color: transparent;
}

.pk-progress-fill {
  height: 100%;
  border-radius: var(--pk-radius-pill);
  transition: width var(--pk-transition-fast) ease;
}

.pk-progress-fill--green {
  background-color: var(--pk-status-green);
}

.pk-progress-fill--amber {
  background-color: var(--pk-status-amber);
}

.pk-progress-fill--red {
  background-color: var(--pk-status-red);
}

.pk-col-expiry {
  min-width: 150px;
  white-space: nowrap;
}

.pk-expiry-cell {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.pk-expiry-days {
  font-size: var(--pk-text-xs);
  color: var(--pk-muted-foreground);
}

.pk-expiry-days--urgent {
  color: var(--pk-status-red);
  font-weight: 500;
}

.pk-col-actions {
  width: 124px;
  white-space: nowrap;
}

.pk-row-actions {
  display: flex;
  align-items: center;
  gap: var(--pk-space-1);
}

.pk-muted-cell {
  color: var(--pk-muted-foreground);
}

.pk-numeric {
  font-variant-numeric: tabular-nums;
}

@media (prefers-reduced-motion: reduce) {
  .pk-progress-fill {
    transition-duration: 0.01ms !important;
  }
}
</style>
