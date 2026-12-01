import type {
  CardBlockKey,
  FieldErrorMap,
  SettingsListItem,
  SettingsScalarType,
  SettingsSchemaItem,
  SettingsSchemaSubField,
  ThemeSettings,
  ValidationIssue,
} from './types'

const HEX_COLOR_RE = /^#[0-9a-fA-F]{6}$/
const REGION_CODE_RE = /^[a-z]{2}$/
const REQUIRED_CARD_BLOCKS: readonly CardBlockKey[] = ['metrics', 'network', 'traffic']

export function isValidHexColor(value: unknown): value is string {
  return typeof value === 'string' && HEX_COLOR_RE.test(value)
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** 按中英文逗号拆分并去除首尾空白 */
export function splitCommaTokens(raw: string): string[] {
  if (raw.trim() === '') return []
  return raw.split(/[,，]/).map((part) => part.trim())
}

/** 判断逗号分隔文本是否包含至少一个非空项 */
function hasNonEmptyToken(raw: string): boolean {
  return splitCommaTokens(raw).some((part) => part.length > 0)
}

/** 校验地区代码字符串：非空时每项必须为两位小写字母 */
function isValidRegionsText(raw: string): boolean {
  if (raw.trim() === '') return true
  const parts = splitCommaTokens(raw)
  return parts.length > 0 && parts.every((part) => REGION_CODE_RE.test(part))
}

function validateScalarValue(
  type: SettingsScalarType,
  value: unknown,
  options: string[] | undefined,
  path: string,
  issues: ValidationIssue[],
): void {
  switch (type) {
    case 'text':
      if (typeof value !== 'string') {
        issues.push({ path, code: 'invalidText' })
      }
      break
    case 'number':
      if (typeof value !== 'number' || !Number.isFinite(value)) {
        issues.push({ path, code: 'invalidNumber' })
      }
      break
    case 'boolean':
      if (typeof value !== 'boolean') {
        issues.push({ path, code: 'invalidBoolean' })
      }
      break
    case 'enum':
      if (typeof value !== 'string' || !Array.isArray(options) || !options.includes(value)) {
        issues.push({ path, code: 'invalidEnum' })
      }
      break
    case 'color':
      if (!isValidHexColor(value)) {
        issues.push({ path, code: 'invalidColor' })
      }
      break
  }
}

function cloneDefaultValue(value: SettingsSchemaItem['default']): SettingsSchemaItem['default'] {
  if (Array.isArray(value)) {
    return value.map((item) => ({ ...item }))
  }
  return value
}

/** 按 schema 补齐缺省键并忽略 schema 中不存在的键 */
export function resolveSettingsWithDefaults(
  schema: SettingsSchemaItem[],
  value: ThemeSettings,
): ThemeSettings {
  const result: ThemeSettings = {}
  for (const field of schema) {
    const raw = value[field.key]
    if (raw === undefined) {
      result[field.key] = cloneDefaultValue(field.default)
      continue
    }
    if (field.type === 'list' && Array.isArray(raw)) {
      const subFields = field.fields ?? []
      result[field.key] = raw.map((entry) => {
        const next: SettingsListItem = {}
        const record = isPlainRecord(entry) ? entry : {}
        for (const sub of subFields) {
          next[sub.key] =
            record[sub.key] === undefined
              ? sub.default
              : (record[sub.key] as string | number | boolean)
        }
        return next
      })
      continue
    }
    result[field.key] = raw
  }
  return result
}

/** 按 docs/themes.md §1 做结构校验 */
export function validateStructure(
  schema: SettingsSchemaItem[],
  value: Record<string, unknown>,
): ValidationIssue[] {
  const issues: ValidationIssue[] = []

  for (const field of schema) {
    const raw = value[field.key]
    const effective = raw === undefined ? field.default : raw

    if (field.type !== 'list') {
      validateScalarValue(field.type, effective, field.options, field.key, issues)
      continue
    }

    if (!Array.isArray(effective)) {
      issues.push({ path: field.key, code: 'invalidList' })
      continue
    }

    const subFields: SettingsSchemaSubField[] = field.fields ?? []
    effective.forEach((item, index) => {
      if (!isPlainRecord(item)) {
        issues.push({ path: `${field.key}.${index}`, code: 'invalidListItem' })
        return
      }
      for (const sub of subFields) {
        const subRaw = item[sub.key]
        const subEffective = subRaw === undefined ? sub.default : subRaw
        validateScalarValue(
          sub.type,
          subEffective,
          sub.options,
          `${field.key}.${index}.${sub.key}`,
          issues,
        )
      }
    })
  }

  return issues
}

/** 按 docs/themes.md §1 做内置默认主题业务校验 */
export function validateBuiltinDefault(value: Record<string, unknown>): ValidationIssue[] {
  const issues: ValidationIssue[] = []

  // 1. cardBlocks：metrics、network、traffic 各出现一次
  const cardBlocks = value.cardBlocks
  if (Array.isArray(cardBlocks)) {
    const seen = new Set<string>()
    let validBlocks = cardBlocks.length === REQUIRED_CARD_BLOCKS.length
    for (const item of cardBlocks) {
      if (!isPlainRecord(item) || typeof item.block !== 'string') {
        validBlocks = false
        continue
      }
      if (
        !(REQUIRED_CARD_BLOCKS as readonly string[]).includes(item.block) ||
        seen.has(item.block)
      ) {
        validBlocks = false
      }
      seen.add(item.block)
    }
    if (!validBlocks || seen.size !== REQUIRED_CARD_BLOCKS.length) {
      issues.push({ path: 'cardBlocks', code: 'cardBlocksInvalid' })
    }
  }

  // 2. cardRadius：0–32 之间
  const cardRadius = value.cardRadius
  if (typeof cardRadius === 'number' && Number.isFinite(cardRadius)) {
    if (cardRadius < 0 || cardRadius > 32) {
      issues.push({ path: 'cardRadius', code: 'cardRadiusRange' })
    }
  }

  // 3. latencyTiers
  const validTierIds = new Set<string>()
  const latencyTiers = value.latencyTiers
  if (Array.isArray(latencyTiers)) {
    const seenIds = new Set<string>()
    const otherIndices: number[] = []

    latencyTiers.forEach((entry, index) => {
      if (!isPlainRecord(entry)) return
      const id = typeof entry.id === 'string' ? entry.id.trim() : ''
      const preset = typeof entry.preset === 'string' ? entry.preset : ''
      const name = typeof entry.name === 'string' ? entry.name : ''
      const keywords = typeof entry.keywords === 'string' ? entry.keywords : ''
      const regions = typeof entry.regions === 'string' ? entry.regions : ''

      if (id === '') {
        issues.push({ path: `latencyTiers.${index}.id`, code: 'tierIdRequired' })
      } else if (seenIds.has(id)) {
        issues.push({ path: `latencyTiers.${index}.id`, code: 'tierIdDuplicate' })
      } else {
        seenIds.add(id)
        validTierIds.add(id)
      }

      if (preset === 'other') {
        otherIndices.push(index)
        if (keywords.trim() !== '') {
          issues.push({ path: `latencyTiers.${index}.keywords`, code: 'otherTierNoConditions' })
        }
        if (regions.trim() !== '') {
          issues.push({ path: `latencyTiers.${index}.regions`, code: 'otherTierNoConditions' })
        }
      } else {
        if (preset === 'custom' && name.trim() === '') {
          issues.push({ path: `latencyTiers.${index}.name`, code: 'customTierNameRequired' })
        }
        const hasKeywords = hasNonEmptyToken(keywords)
        const hasRegions = hasNonEmptyToken(regions)
        if (!hasKeywords && !hasRegions) {
          issues.push({ path: `latencyTiers.${index}.keywords`, code: 'tierConditionRequired' })
        }
        if (!isValidRegionsText(regions)) {
          issues.push({ path: `latencyTiers.${index}.regions`, code: 'regionCodeInvalid' })
        }
      }
    })

    if (otherIndices.length === 0) {
      issues.push({ path: 'latencyTiers', code: 'otherTierRequired' })
    } else if (otherIndices.length > 1) {
      issues.push({ path: 'latencyTiers', code: 'otherTierDuplicate' })
      for (const idx of otherIndices.slice(1)) {
        issues.push({ path: `latencyTiers.${idx}.preset`, code: 'otherTierDuplicate' })
      }
    } else if (otherIndices[0] !== latencyTiers.length - 1) {
      issues.push({ path: 'latencyTiers', code: 'otherTierMustBeLast' })
      issues.push({ path: `latencyTiers.${otherIndices[0]}.preset`, code: 'otherTierMustBeLast' })
    }
  }

  // 4. latencyBounds：tier 存在、非负、同档位内严格递增
  const latencyBounds = value.latencyBounds
  if (Array.isArray(latencyBounds)) {
    const lastValueByTier = new Map<string, number>()

    latencyBounds.forEach((entry, index) => {
      if (!isPlainRecord(entry)) return
      const tier = typeof entry.tier === 'string' ? entry.tier : ''
      const boundValue = entry.value

      if (!validTierIds.has(tier)) {
        issues.push({ path: `latencyBounds.${index}.tier`, code: 'boundTierNotFound' })
      }

      if (typeof boundValue === 'number' && Number.isFinite(boundValue)) {
        if (boundValue < 0) {
          issues.push({ path: `latencyBounds.${index}.value`, code: 'latencyValueNonNegative' })
          return
        }
        const prev = lastValueByTier.get(tier)
        if (prev !== undefined && boundValue <= prev) {
          issues.push({
            path: `latencyBounds.${index}.value`,
            code: 'boundNotStrictlyIncreasing',
          })
          return
        }
        lastValueByTier.set(tier, boundValue)
      }
    })
  }

  // 5. lossBounds：0–100 之间、严格递增
  const lossBounds = value.lossBounds
  if (Array.isArray(lossBounds)) {
    let prev: number | undefined
    lossBounds.forEach((entry, index) => {
      if (!isPlainRecord(entry)) return
      const boundValue = entry.value
      if (typeof boundValue === 'number' && Number.isFinite(boundValue)) {
        if (boundValue < 0 || boundValue > 100) {
          issues.push({ path: `lossBounds.${index}.value`, code: 'lossValueRange' })
          return
        }
        if (prev !== undefined && boundValue <= prev) {
          issues.push({
            path: `lossBounds.${index}.value`,
            code: 'boundNotStrictlyIncreasing',
          })
          return
        }
        prev = boundValue
      }
    })
  }

  return issues
}

/** 组合执行结构校验与默认主题业务校验，同一路径保留首条错误 */
export function validateThemeSettings(
  schema: SettingsSchemaItem[],
  value: Record<string, unknown>,
  isBuiltinDefault = false,
): ValidationIssue[] {
  const issues = validateStructure(schema, value)
  if (!isBuiltinDefault) {
    return deduplicateIssues(issues)
  }

  // 业务校验基于补齐默认值的快照进行，与结构校验语义一致
  const resolved: Record<string, unknown> = {}
  for (const field of schema) {
    resolved[field.key] = value[field.key] === undefined ? field.default : value[field.key]
  }
  const businessIssues = validateBuiltinDefault(resolved)
  return deduplicateIssues([...issues, ...businessIssues])
}

function deduplicateIssues(issues: ValidationIssue[]): ValidationIssue[] {
  const seen = new Set<string>()
  const unique: ValidationIssue[] = []
  for (const issue of issues) {
    if (seen.has(issue.path)) continue
    seen.add(issue.path)
    unique.push(issue)
  }
  return unique
}

/** 将校验问题转为路径到文案的映射 */
export function issuesToErrorMap(
  issues: ValidationIssue[],
  t: (key: string) => string,
): FieldErrorMap {
  const map: FieldErrorMap = {}
  for (const issue of issues) {
    if (!(issue.path in map)) {
      map[issue.path] = t(`themeSettings.validation.${issue.code}`)
    }
  }
  return map
}
