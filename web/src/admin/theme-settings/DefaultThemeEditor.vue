<script setup lang="ts">
import { computed, useId } from 'vue'
import { text as t } from '../../copy'
import { ArrowDown, ArrowUp, Plus, Trash2 } from '@lucide/vue'
import { PkButton, PkInput, PkSelect, PkSwitch, type SelectOption } from '../../ui'
import ColorFieldInput from './ColorFieldInput.vue'
import GenericFieldEditor from './GenericFieldEditor.vue'
import {
  BUILTIN_DEFAULT_MANAGED_KEYS,
  DARK_COLOR_KEYS,
  LIGHT_COLOR_KEYS,
  addLatencyBound,
  addLatencyTier,
  addLossBound,
  canMoveTier,
  canRemoveTier,
  moveLatencyTier,
  moveListItem,
  removeLatencyBound,
  removeLatencyTier,
  removeLossBound,
} from './operations'
import type {
  BoundOperator,
  CardBlockItem,
  FieldErrorMap,
  LatencyBoundItem,
  LatencyTierItem,
  LossBoundItem,
  SettingsSchemaItem,
  SettingValue,
  ThemeSettings,
} from './types'

const props = defineProps<{
  schema: SettingsSchemaItem[]
  settings: ThemeSettings
  errors: FieldErrorMap
}>()

const emit = defineEmits<{
  updateField: [key: string, value: SettingValue]
  updateFields: [patch: ThemeSettings]
  clearError: [path: string]
}>()

const baseId = useId()

const operatorOptions: SelectOption[] = [
  { value: 'le', label: '≤' },
  { value: 'lt', label: '<' },
]

const lightColorItems = computed(() => [
  { key: LIGHT_COLOR_KEYS[0], label: t('themeSettings.defaultTheme.colors.background') },
  { key: LIGHT_COLOR_KEYS[1], label: t('themeSettings.defaultTheme.colors.foreground') },
  { key: LIGHT_COLOR_KEYS[2], label: t('themeSettings.defaultTheme.colors.card') },
  { key: LIGHT_COLOR_KEYS[3], label: t('themeSettings.defaultTheme.colors.muted') },
  { key: LIGHT_COLOR_KEYS[4], label: t('themeSettings.defaultTheme.colors.mutedForeground') },
  { key: LIGHT_COLOR_KEYS[5], label: t('themeSettings.defaultTheme.colors.border') },
  { key: LIGHT_COLOR_KEYS[6], label: t('themeSettings.defaultTheme.colors.primary') },
])

const darkColorItems = computed(() => [
  { key: DARK_COLOR_KEYS[0], label: t('themeSettings.defaultTheme.colors.background') },
  { key: DARK_COLOR_KEYS[1], label: t('themeSettings.defaultTheme.colors.foreground') },
  { key: DARK_COLOR_KEYS[2], label: t('themeSettings.defaultTheme.colors.card') },
  { key: DARK_COLOR_KEYS[3], label: t('themeSettings.defaultTheme.colors.muted') },
  { key: DARK_COLOR_KEYS[4], label: t('themeSettings.defaultTheme.colors.mutedForeground') },
  { key: DARK_COLOR_KEYS[5], label: t('themeSettings.defaultTheme.colors.border') },
  { key: DARK_COLOR_KEYS[6], label: t('themeSettings.defaultTheme.colors.primary') },
])

const cardBlocks = computed<CardBlockItem[]>(() => {
  const raw = props.settings.cardBlocks
  if (!Array.isArray(raw)) return []
  return raw as unknown as CardBlockItem[]
})

const cardRadius = computed<number>(() => {
  const raw = props.settings.cardRadius
  return typeof raw === 'number' ? raw : Number.NaN
})

const latencyTiers = computed<LatencyTierItem[]>(() => {
  const raw = props.settings.latencyTiers
  if (!Array.isArray(raw)) return []
  return raw as unknown as LatencyTierItem[]
})

const latencyBounds = computed<LatencyBoundItem[]>(() => {
  const raw = props.settings.latencyBounds
  if (!Array.isArray(raw)) return []
  return raw as unknown as LatencyBoundItem[]
})

const lossBounds = computed<LossBoundItem[]>(() => {
  const raw = props.settings.lossBounds
  if (!Array.isArray(raw)) return []
  return raw as unknown as LossBoundItem[]
})

const lossRestColor = computed<string>(() => {
  const raw = props.settings.lossRestColor
  return typeof raw === 'string' ? raw : ''
})

const extraSchemaFields = computed<SettingsSchemaItem[]>(() =>
  props.schema.filter((item) =>
    !BUILTIN_DEFAULT_MANAGED_KEYS.has(item.key) &&
    (item.key !== 'overviewTrafficTotalsAdminOnly' || props.settings.showOverviewTrafficTotals !== false),
  ),
)

interface IndexedLatencyBound {
  globalIndex: number
  item: LatencyBoundItem
}

const boundsByTierId = computed<Map<string, IndexedLatencyBound[]>>(() => {
  const map = new Map<string, IndexedLatencyBound[]>()
  latencyBounds.value.forEach((item, globalIndex) => {
    const list = map.get(item.tier)
    if (list) {
      list.push({ globalIndex, item })
    } else {
      map.set(item.tier, [{ globalIndex, item }])
    }
  })
  return map
})

/** 指向不存在档位的孤立 latencyBounds 错误（如服务端 422 返回） */
const orphanLatencyBoundErrors = computed<Array<{ path: string; message: string }>>(() => {
  const knownTierIds = new Set(latencyTiers.value.map((item) => item.id))
  const list: Array<{ path: string; message: string }> = []
  for (const [path, message] of Object.entries(props.errors)) {
    const match = /^latencyBounds\.(\d+)(?:\.(.+))?$/.exec(path)
    if (!match) continue
    const idx = Number(match[1])
    const bound = latencyBounds.value[idx]
    if (!bound || !knownTierIds.has(bound.tier)) {
      list.push({ path, message })
    }
  }
  return list
})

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

function getStringSetting(key: string): string {
  const val = props.settings[key]
  return typeof val === 'string' ? val : ''
}

function blockLabel(block: string): string {
  if (block === 'metrics' || block === 'network' || block === 'traffic') {
    return t(`themeSettings.defaultTheme.blocks.${block}`)
  }
  return block
}

function tierDisplayName(tier: LatencyTierItem): string {
  if (tier.preset === 'hk' || tier.preset === 'asia' || tier.preset === 'other') {
    return t(`themeSettings.defaultTheme.presets.${tier.preset}`)
  }
  return tier.name.trim() || t('themeSettings.defaultTheme.tier.untitled')
}

function onToggleCardBlock(index: number, visible: boolean): void {
  const next = cardBlocks.value.map((item, i) =>
    i === index ? { ...item, visible } : { ...item },
  )
  emit('updateField', 'cardBlocks', next as unknown as SettingValue)
  emit('clearError', `cardBlocks.${index}.visible`)
  emit('clearError', 'cardBlocks')
}

function onMoveCardBlock(index: number, direction: 'up' | 'down'): void {
  const next = moveListItem(cardBlocks.value, index, direction)
  emit('updateField', 'cardBlocks', next as unknown as SettingValue)
  emit('clearError', 'cardBlocks')
}

function onUpdateColor(key: string, value: string): void {
  emit('updateField', key, value)
  emit('clearError', key)
}

function onUpdateCardRadius(raw: string): void {
  emit('updateField', 'cardRadius', parseNumberInput(raw))
  emit('clearError', 'cardRadius')
}

function onAddTier(): void {
  const { tiers } = addLatencyTier(latencyTiers.value)
  emit('updateField', 'latencyTiers', tiers as unknown as SettingValue)
  emit('clearError', 'latencyTiers')
}

function onRemoveTier(index: number): void {
  const { tiers, bounds } = removeLatencyTier(latencyTiers.value, latencyBounds.value, index)
  emit('updateFields', {
    latencyTiers: tiers as unknown as SettingValue,
    latencyBounds: bounds as unknown as SettingValue,
  })
  emit('clearError', 'latencyTiers')
  emit('clearError', 'latencyBounds')
}

function onMoveTier(index: number, direction: 'up' | 'down'): void {
  const tiers = moveLatencyTier(latencyTiers.value, index, direction)
  emit('updateField', 'latencyTiers', tiers as unknown as SettingValue)
  emit('clearError', 'latencyTiers')
}

function onUpdateTierField(
  index: number,
  field: keyof LatencyTierItem,
  value: string,
): void {
  const next = latencyTiers.value.map((item, i) =>
    i === index ? { ...item, [field]: value } : { ...item },
  )
  emit('updateField', 'latencyTiers', next as unknown as SettingValue)
  emit('clearError', `latencyTiers.${index}.${field}`)
  if (field === 'keywords' || field === 'regions') {
    emit('clearError', `latencyTiers.${index}.keywords`)
    emit('clearError', `latencyTiers.${index}.regions`)
  }
}

function onAddLatencyBound(tierId: string): void {
  const next = addLatencyBound(latencyBounds.value, tierId)
  emit('updateField', 'latencyBounds', next as unknown as SettingValue)
  emit('clearError', 'latencyBounds')
}

function onRemoveLatencyBound(globalIndex: number): void {
  const next = removeLatencyBound(latencyBounds.value, globalIndex)
  emit('updateField', 'latencyBounds', next as unknown as SettingValue)
  emit('clearError', 'latencyBounds')
}

function onUpdateLatencyBound(
  globalIndex: number,
  field: 'color' | 'op' | 'value',
  value: string | number,
): void {
  const next = latencyBounds.value.map((item, i) => {
    if (i !== globalIndex) return { ...item }
    if (field === 'op') {
      return { ...item, op: (value === 'lt' ? 'lt' : 'le') as BoundOperator }
    }
    if (field === 'value') {
      return { ...item, value: typeof value === 'number' ? value : parseNumberInput(value) }
    }
    return { ...item, color: String(value) }
  })
  emit('updateField', 'latencyBounds', next as unknown as SettingValue)
  emit('clearError', `latencyBounds.${globalIndex}.${field}`)
  emit('clearError', 'latencyBounds')
}

function onAddLossBound(): void {
  const next = addLossBound(lossBounds.value)
  emit('updateField', 'lossBounds', next as unknown as SettingValue)
  emit('clearError', 'lossBounds')
}

function onRemoveLossBound(index: number): void {
  const next = removeLossBound(lossBounds.value, index)
  emit('updateField', 'lossBounds', next as unknown as SettingValue)
  emit('clearError', 'lossBounds')
}

function onUpdateLossBound(
  index: number,
  field: 'color' | 'op' | 'value',
  value: string | number,
): void {
  const next = lossBounds.value.map((item, i) => {
    if (i !== index) return { ...item }
    if (field === 'op') {
      return { ...item, op: (value === 'lt' ? 'lt' : 'le') as BoundOperator }
    }
    if (field === 'value') {
      return { ...item, value: typeof value === 'number' ? value : parseNumberInput(value) }
    }
    return { ...item, color: String(value) }
  })
  emit('updateField', 'lossBounds', next as unknown as SettingValue)
  emit('clearError', `lossBounds.${index}.${field}`)
  emit('clearError', 'lossBounds')
}

function tierHeaderErrors(tierIndex: number): string[] {
  const keys = [
    `latencyTiers.${tierIndex}`,
    `latencyTiers.${tierIndex}.id`,
    `latencyTiers.${tierIndex}.preset`,
  ]
  const msgs: string[] = []
  for (const key of keys) {
    const msg = props.errors[key]
    if (msg) msgs.push(msg)
  }
  return msgs
}
</script>

<template>
  <div class="default-theme-editor">
    <!-- 1. 卡片区块 -->
    <section
      class="dt-section"
      data-section="cardBlocks"
    >
      <h3 class="dt-section__title">
        {{ t('themeSettings.defaultTheme.sections.cardBlocks') }}
      </h3>
      <p
        v-if="errors.cardBlocks"
        class="dt-error"
        role="alert"
        data-error-path="cardBlocks"
      >
        {{ errors.cardBlocks }}
      </p>
      <div class="dt-card">
        <div
          v-for="(block, index) in cardBlocks"
          :key="`${block.block}-${index}`"
          class="dt-block-row"
          :data-block-key="block.block"
        >
          <div class="dt-block-row__main">
            <span class="dt-block-row__name">{{ blockLabel(block.block) }}</span>
            <div class="dt-block-row__controls">
              <PkSwitch
                :id="`dt-${baseId}-block-${index}`"
                :model-value="Boolean(block.visible)"
                :label="t('themeSettings.defaultTheme.blocks.visible')"
                @update:model-value="(val) => onToggleCardBlock(index, val)"
              />
              <div class="dt-icon-group">
                <PkButton
                  variant="outline"
                  size="sm"
                  icon-only
                  :disabled="index === 0"
                  :aria-label="
                    t('themeSettings.defaultTheme.blocks.moveUp', {
                      name: blockLabel(block.block),
                    })
                  "
                  @click="onMoveCardBlock(index, 'up')"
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
                  :disabled="index === cardBlocks.length - 1"
                  :aria-label="
                    t('themeSettings.defaultTheme.blocks.moveDown', {
                      name: blockLabel(block.block),
                    })
                  "
                  @click="onMoveCardBlock(index, 'down')"
                >
                  <ArrowDown
                    :size="14"
                    aria-hidden="true"
                  />
                </PkButton>
              </div>
            </div>
          </div>
          <p
            v-if="errors[`cardBlocks.${index}.block`] || errors[`cardBlocks.${index}.visible`]"
            class="dt-error"
            role="alert"
          >
            {{ errors[`cardBlocks.${index}.block`] || errors[`cardBlocks.${index}.visible`] }}
          </p>
        </div>
      </div>
    </section>

    <!-- 2. 亮色设计变量 -->
    <section
      class="dt-section"
      data-section="lightColors"
    >
      <h3 class="dt-section__title">
        {{ t('themeSettings.defaultTheme.sections.lightColors') }}
      </h3>
      <div class="dt-card dt-color-grid">
        <div
          v-for="item in lightColorItems"
          :key="item.key"
          class="dt-field"
          :data-field-key="item.key"
        >
          <label
            class="dt-label"
            :for="`dt-${baseId}-${item.key}`"
          >
            {{ item.label }}
          </label>
          <ColorFieldInput
            :id="`dt-${baseId}-${item.key}`"
            :model-value="getStringSetting(item.key)"
            :label="item.label"
            :error="errors[item.key] ?? ''"
            @update:model-value="(val) => onUpdateColor(item.key, val)"
          />
        </div>
      </div>
    </section>

    <!-- 3. 暗色设计变量 -->
    <section
      class="dt-section"
      data-section="darkColors"
    >
      <h3 class="dt-section__title">
        {{ t('themeSettings.defaultTheme.sections.darkColors') }}
      </h3>
      <div class="dt-card dt-color-grid">
        <div
          v-for="item in darkColorItems"
          :key="item.key"
          class="dt-field"
          :data-field-key="item.key"
        >
          <label
            class="dt-label"
            :for="`dt-${baseId}-${item.key}`"
          >
            {{ item.label }}
          </label>
          <ColorFieldInput
            :id="`dt-${baseId}-${item.key}`"
            :model-value="getStringSetting(item.key)"
            :label="item.label"
            :error="errors[item.key] ?? ''"
            @update:model-value="(val) => onUpdateColor(item.key, val)"
          />
        </div>
      </div>
    </section>

    <!-- 4. 卡片圆角 -->
    <section
      class="dt-section"
      data-section="cardRadius"
    >
      <h3 class="dt-section__title">
        {{ t('themeSettings.defaultTheme.sections.layout') }}
      </h3>
      <div class="dt-card">
        <div
          class="dt-field dt-field--narrow"
          data-field-key="cardRadius"
        >
          <label
            class="dt-label"
            :for="`dt-${baseId}-cardRadius`"
          >
            {{ t('themeSettings.defaultTheme.cardRadius') }}
          </label>
          <PkInput
            :id="`dt-${baseId}-cardRadius`"
            type="number"
            :model-value="formatNumberInput(cardRadius)"
            :error="errors.cardRadius ?? ''"
            @update:model-value="onUpdateCardRadius"
          >
            <template #suffix>
              px
            </template>
          </PkInput>
        </div>
      </div>
    </section>

    <!-- 5. 延迟档位与分级 -->
    <section
      class="dt-section"
      data-section="latencyTiers"
    >
      <div class="dt-section__header">
        <h3 class="dt-section__title">
          {{ t('themeSettings.defaultTheme.sections.latencyTiers') }}
        </h3>
        <PkButton
          variant="outline"
          size="sm"
          @click="onAddTier"
        >
          <Plus
            :size="14"
            aria-hidden="true"
          />
          <span>{{ t('themeSettings.defaultTheme.tier.addTier') }}</span>
        </PkButton>
      </div>

      <p
        v-if="errors.latencyTiers"
        class="dt-error"
        role="alert"
        data-error-path="latencyTiers"
      >
        {{ errors.latencyTiers }}
      </p>
      <p
        v-if="errors.latencyBounds"
        class="dt-error"
        role="alert"
        data-error-path="latencyBounds"
      >
        {{ errors.latencyBounds }}
      </p>

      <div class="dt-tier-list">
        <div
          v-for="(tier, tierIndex) in latencyTiers"
          :key="tier.id || `tier-${tierIndex}`"
          class="dt-card dt-tier-card"
          :data-tier-id="tier.id"
          :data-tier-preset="tier.preset"
          :data-tier-index="tierIndex"
        >
          <div class="dt-tier-card__header">
            <div class="dt-tier-card__title-area">
              <template v-if="tier.preset === 'custom'">
                <label
                  class="dt-label"
                  :for="`dt-${baseId}-tier-name-${tierIndex}`"
                >
                  {{ t('themeSettings.defaultTheme.tier.name') }}
                </label>
                <PkInput
                  :id="`dt-${baseId}-tier-name-${tierIndex}`"
                  :model-value="tier.name"
                  :error="errors[`latencyTiers.${tierIndex}.name`] ?? ''"
                  @update:model-value="(val) => onUpdateTierField(tierIndex, 'name', val)"
                />
              </template>
              <span
                v-else
                class="dt-tier-card__preset-name"
              >
                {{ tierDisplayName(tier) }}
              </span>
            </div>

            <div
              v-if="canRemoveTier(tier)"
              class="dt-icon-group"
            >
              <PkButton
                variant="outline"
                size="sm"
                icon-only
                :disabled="!canMoveTier(latencyTiers, tierIndex, 'up')"
                :aria-label="
                  t('themeSettings.defaultTheme.tier.moveUp', { name: tierDisplayName(tier) })
                "
                @click="onMoveTier(tierIndex, 'up')"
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
                :disabled="!canMoveTier(latencyTiers, tierIndex, 'down')"
                :aria-label="
                  t('themeSettings.defaultTheme.tier.moveDown', { name: tierDisplayName(tier) })
                "
                @click="onMoveTier(tierIndex, 'down')"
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
                :aria-label="
                  t('themeSettings.defaultTheme.tier.removeTier', { name: tierDisplayName(tier) })
                "
                @click="onRemoveTier(tierIndex)"
              >
                <Trash2
                  :size="14"
                  aria-hidden="true"
                />
              </PkButton>
            </div>
          </div>

          <p
            v-for="(msg, msgIdx) in tierHeaderErrors(tierIndex)"
            :key="msgIdx"
            class="dt-error"
            role="alert"
          >
            {{ msg }}
          </p>

          <!-- 非“其他”档位的匹配条件 -->
          <div
            v-if="tier.preset !== 'other'"
            class="dt-tier-conditions"
          >
            <div
              class="dt-field"
              :data-field-path="`latencyTiers.${tierIndex}.keywords`"
            >
              <label
                class="dt-label"
                :for="`dt-${baseId}-tier-keywords-${tierIndex}`"
              >
                {{ t('themeSettings.defaultTheme.tier.keywords') }}
              </label>
              <PkInput
                :id="`dt-${baseId}-tier-keywords-${tierIndex}`"
                :model-value="tier.keywords"
                :placeholder="t('themeSettings.defaultTheme.tier.keywordsPlaceholder')"
                :error="errors[`latencyTiers.${tierIndex}.keywords`] ?? ''"
                @update:model-value="(val) => onUpdateTierField(tierIndex, 'keywords', val)"
              />
            </div>

            <div
              class="dt-field"
              :data-field-path="`latencyTiers.${tierIndex}.regions`"
            >
              <label
                class="dt-label"
                :for="`dt-${baseId}-tier-regions-${tierIndex}`"
              >
                {{ t('themeSettings.defaultTheme.tier.regions') }}
              </label>
              <PkInput
                :id="`dt-${baseId}-tier-regions-${tierIndex}`"
                :model-value="tier.regions"
                :placeholder="t('themeSettings.defaultTheme.tier.regionsPlaceholder')"
                :error="errors[`latencyTiers.${tierIndex}.regions`] ?? ''"
                @update:model-value="(val) => onUpdateTierField(tierIndex, 'regions', val)"
              />
            </div>
          </div>

          <template v-else>
            <p
              v-if="errors[`latencyTiers.${tierIndex}.keywords`]"
              class="dt-error"
              role="alert"
            >
              {{ errors[`latencyTiers.${tierIndex}.keywords`] }}
            </p>
            <p
              v-if="errors[`latencyTiers.${tierIndex}.regions`]"
              class="dt-error"
              role="alert"
            >
              {{ errors[`latencyTiers.${tierIndex}.regions`] }}
            </p>
          </template>

          <!-- 该档位的延迟分级 -->
          <div class="dt-bounds-block">
            <div class="dt-bounds-block__header">
              <span class="dt-label">{{ t('themeSettings.defaultTheme.tier.bounds') }}</span>
              <PkButton
                variant="outline"
                size="sm"
                @click="onAddLatencyBound(tier.id)"
              >
                <Plus
                  :size="14"
                  aria-hidden="true"
                />
                <span>{{ t('themeSettings.defaultTheme.tier.addBound') }}</span>
              </PkButton>
            </div>

            <div class="dt-bound-list">
              <div
                v-for="(entry, localIdx) in boundsByTierId.get(tier.id) ?? []"
                :key="entry.globalIndex"
                class="dt-bound-row"
                :data-bound-index="entry.globalIndex"
              >
                <div class="dt-bound-row__fields">
                  <div class="dt-bound-row__color">
                    <ColorFieldInput
                      :id="`dt-${baseId}-lb-color-${entry.globalIndex}`"
                      :model-value="entry.item.color"
                      :label="t('themeSettings.defaultTheme.tier.color')"
                      :error="errors[`latencyBounds.${entry.globalIndex}.color`] ?? ''"
                      @update:model-value="
                        (val) => onUpdateLatencyBound(entry.globalIndex, 'color', val)
                      "
                    />
                  </div>
                  <div class="dt-bound-row__op">
                    <PkSelect
                      :id="`dt-${baseId}-lb-op-${entry.globalIndex}`"
                      :model-value="entry.item.op"
                      :options="operatorOptions"
                      :aria-label="t('themeSettings.defaultTheme.tier.op')"
                      :error="errors[`latencyBounds.${entry.globalIndex}.op`] ?? ''"
                      @update:model-value="
                        (val) => onUpdateLatencyBound(entry.globalIndex, 'op', val)
                      "
                    />
                  </div>
                  <div class="dt-bound-row__value">
                    <PkInput
                      :id="`dt-${baseId}-lb-val-${entry.globalIndex}`"
                      type="number"
                      :model-value="formatNumberInput(entry.item.value)"
                      :aria-label="t('themeSettings.defaultTheme.tier.valueMs')"
                      :error="errors[`latencyBounds.${entry.globalIndex}.value`] ?? ''"
                      @update:model-value="
                        (val) => onUpdateLatencyBound(entry.globalIndex, 'value', val)
                      "
                    >
                      <template #suffix>
                        ms
                      </template>
                    </PkInput>
                  </div>
                  <PkButton
                    variant="outline"
                    size="sm"
                    icon-only
                    class="dt-bound-row__remove"
                    :aria-label="
                      t('themeSettings.defaultTheme.tier.removeBound', { index: localIdx + 1 })
                    "
                    @click="onRemoveLatencyBound(entry.globalIndex)"
                  >
                    <Trash2
                      :size="14"
                      aria-hidden="true"
                    />
                  </PkButton>
                </div>
                <p
                  v-if="
                    errors[`latencyBounds.${entry.globalIndex}.tier`] ||
                      errors[`latencyBounds.${entry.globalIndex}`]
                  "
                  class="dt-error"
                  role="alert"
                >
                  {{
                    errors[`latencyBounds.${entry.globalIndex}.tier`] ||
                      errors[`latencyBounds.${entry.globalIndex}`]
                  }}
                </p>
              </div>
            </div>

            <div
              class="dt-rest-color"
              :data-field-path="`latencyTiers.${tierIndex}.restColor`"
            >
              <label
                class="dt-label"
                :for="`dt-${baseId}-tier-rest-${tierIndex}`"
              >
                {{ t('themeSettings.defaultTheme.tier.restColor') }}
              </label>
              <ColorFieldInput
                :id="`dt-${baseId}-tier-rest-${tierIndex}`"
                :model-value="tier.restColor"
                :label="t('themeSettings.defaultTheme.tier.restColor')"
                :error="errors[`latencyTiers.${tierIndex}.restColor`] ?? ''"
                @update:model-value="(val) => onUpdateTierField(tierIndex, 'restColor', val)"
              />
            </div>
          </div>
        </div>
      </div>

      <p
        v-for="orphan in orphanLatencyBoundErrors"
        :key="orphan.path"
        class="dt-error"
        role="alert"
        :data-error-path="orphan.path"
      >
        {{ orphan.message }}
      </p>
    </section>

    <!-- 6. 丢包分级 -->
    <section
      class="dt-section"
      data-section="lossBounds"
    >
      <div class="dt-section__header">
        <h3 class="dt-section__title">
          {{ t('themeSettings.defaultTheme.sections.lossBounds') }}
        </h3>
        <PkButton
          variant="outline"
          size="sm"
          @click="onAddLossBound"
        >
          <Plus
            :size="14"
            aria-hidden="true"
          />
          <span>{{ t('themeSettings.defaultTheme.loss.addBound') }}</span>
        </PkButton>
      </div>

      <p
        v-if="errors.lossBounds"
        class="dt-error"
        role="alert"
        data-error-path="lossBounds"
      >
        {{ errors.lossBounds }}
      </p>

      <div class="dt-card dt-bounds-block">
        <div class="dt-bound-list">
          <div
            v-for="(bound, index) in lossBounds"
            :key="index"
            class="dt-bound-row"
            :data-loss-bound-index="index"
          >
            <div class="dt-bound-row__fields">
              <div class="dt-bound-row__color">
                <ColorFieldInput
                  :id="`dt-${baseId}-loss-color-${index}`"
                  :model-value="bound.color"
                  :label="t('themeSettings.defaultTheme.tier.color')"
                  :error="errors[`lossBounds.${index}.color`] ?? ''"
                  @update:model-value="(val) => onUpdateLossBound(index, 'color', val)"
                />
              </div>
              <div class="dt-bound-row__op">
                <PkSelect
                  :id="`dt-${baseId}-loss-op-${index}`"
                  :model-value="bound.op"
                  :options="operatorOptions"
                  :aria-label="t('themeSettings.defaultTheme.tier.op')"
                  :error="errors[`lossBounds.${index}.op`] ?? ''"
                  @update:model-value="(val) => onUpdateLossBound(index, 'op', val)"
                />
              </div>
              <div class="dt-bound-row__value">
                <PkInput
                  :id="`dt-${baseId}-loss-val-${index}`"
                  type="number"
                  :model-value="formatNumberInput(bound.value)"
                  :aria-label="t('themeSettings.defaultTheme.tier.valuePercent')"
                  :error="errors[`lossBounds.${index}.value`] ?? ''"
                  @update:model-value="(val) => onUpdateLossBound(index, 'value', val)"
                >
                  <template #suffix>
                    %
                  </template>
                </PkInput>
              </div>
              <PkButton
                variant="outline"
                size="sm"
                icon-only
                class="dt-bound-row__remove"
                :aria-label="t('themeSettings.defaultTheme.loss.removeBound', { index: index + 1 })"
                @click="onRemoveLossBound(index)"
              >
                <Trash2
                  :size="14"
                  aria-hidden="true"
                />
              </PkButton>
            </div>
            <p
              v-if="errors[`lossBounds.${index}`]"
              class="dt-error"
              role="alert"
            >
              {{ errors[`lossBounds.${index}`] }}
            </p>
          </div>
        </div>

        <div
          class="dt-rest-color"
          data-field-key="lossRestColor"
        >
          <label
            class="dt-label"
            :for="`dt-${baseId}-lossRestColor`"
          >
            {{ t('themeSettings.defaultTheme.loss.restColor') }}
          </label>
          <ColorFieldInput
            :id="`dt-${baseId}-lossRestColor`"
            :model-value="lossRestColor"
            :label="t('themeSettings.defaultTheme.loss.restColor')"
            :error="errors.lossRestColor ?? ''"
            @update:model-value="(val) => onUpdateColor('lossRestColor', val)"
          />
        </div>
      </div>
    </section>

    <!-- 7. 若 schema 含其他扩展字段，回退通用渲染 -->
    <template v-if="extraSchemaFields.length > 0">
      <GenericFieldEditor
        v-for="field in extraSchemaFields"
        :key="field.key"
        :field="field"
        :model-value="settings[field.key]"
        :errors="errors"
        @update:model-value="(val) => emit('updateField', field.key, val)"
        @clear-error="(path) => emit('clearError', path)"
      />
    </template>
  </div>
</template>

<style scoped>
.default-theme-editor {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-6);
  min-width: 0;
}

.dt-section {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
  min-width: 0;
}

.dt-section__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  flex-wrap: wrap;
}

.dt-section__title {
  margin: 0;
  font-size: var(--pk-text-md);
  font-weight: 600;
  color: var(--pk-foreground);
}

.dt-card {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
  padding: var(--pk-space-4);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  background-color: var(--pk-card);
  min-width: 0;
}

.dt-block-row {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  padding-bottom: var(--pk-space-3);
  border-bottom: 1px solid var(--pk-border);
}

.dt-block-row:last-child {
  padding-bottom: 0;
  border-bottom: 0;
}

.dt-block-row__main {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  flex-wrap: wrap;
}

.dt-block-row__name {
  font-size: var(--pk-text-base);
  font-weight: 500;
  color: var(--pk-foreground);
}

.dt-block-row__controls {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-4);
  flex-wrap: wrap;
}

.dt-icon-group {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-1);
  flex-shrink: 0;
}

.dt-color-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
  gap: var(--pk-space-4);
}

.dt-field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  min-width: 0;
}

.dt-field--narrow {
  max-width: 240px;
}

.dt-label {
  font-size: var(--pk-text-sm);
  font-weight: 500;
  color: var(--pk-foreground);
  word-break: break-word;
}

.dt-tier-list {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
  min-width: 0;
}

.dt-tier-card__header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: var(--pk-space-3);
}

.dt-tier-card__title-area {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  flex: 1 1 auto;
  min-width: 0;
}

.dt-tier-card__preset-name {
  font-size: var(--pk-text-base);
  font-weight: 600;
  color: var(--pk-foreground);
  line-height: var(--pk-control-height-sm);
}

.dt-tier-conditions {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--pk-space-3);
  min-width: 0;
}

.dt-bounds-block {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
  min-width: 0;
}

.dt-bounds-block__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  flex-wrap: wrap;
}

.dt-bound-list {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
  min-width: 0;
}

.dt-bound-row {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  min-width: 0;
}

.dt-bound-row__fields {
  display: grid;
  grid-template-columns: minmax(150px, 1.2fr) 88px minmax(110px, 1fr) auto;
  gap: var(--pk-space-2);
  align-items: start;
  min-width: 0;
}

.dt-bound-row__color,
.dt-bound-row__op,
.dt-bound-row__value {
  min-width: 0;
}

.dt-bound-row__remove {
  margin-top: 2px;
}

.dt-rest-color {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  max-width: 260px;
  min-width: 0;
}

.dt-error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  word-break: break-word;
}

@media (max-width: 640px) {
  .dt-tier-conditions {
    grid-template-columns: 1fr;
  }

  .dt-bound-row__fields {
    grid-template-columns: 1fr 84px;
  }

  .dt-bound-row__value {
    grid-column: 1 / 2;
  }

  .dt-bound-row__remove {
    grid-column: 2 / 3;
    justify-self: end;
  }
}
</style>
