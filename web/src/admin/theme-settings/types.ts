import type { SettingValue, ThemeSettings } from '../../theme-sdk'

export type { SettingValue, ThemeSettings }

/** 标量设置字段类型（list 的子字段只允许这五种） */
export type SettingsScalarType = 'text' | 'number' | 'boolean' | 'enum' | 'color'

/** 设置项类型 */
export type SettingsFieldType = SettingsScalarType | 'list'

/** 列表子字段定义（docs/themes.md §1） */
export interface SettingsSchemaSubField {
  key: string
  label: string
  type: SettingsScalarType
  default: string | number | boolean
  options?: string[]
}

/** 顶层设置项定义（docs/themes.md §1） */
export interface SettingsSchemaItem {
  key: string
  label: string
  type: SettingsFieldType
  default: SettingValue
  options?: string[]
  fields?: SettingsSchemaSubField[]
}

/** 列表项记录 */
export type SettingsListItem = Record<string, string | number | boolean>

/** 默认主题卡片区块项 */
export type CardBlockKey = 'metrics' | 'network' | 'traffic'

export interface CardBlockItem {
  block: CardBlockKey
  visible: boolean
}

/** 默认主题延迟档位预设 */
export type LatencyTierPreset = 'hk' | 'asia' | 'other' | 'custom'

export interface LatencyTierItem {
  id: string
  preset: LatencyTierPreset
  name: string
  keywords: string
  regions: string
  restColor: string
}

/** 比较符 */
export type BoundOperator = 'le' | 'lt'

/** 默认主题延迟分级项 */
export interface LatencyBoundItem {
  tier: string
  color: string
  op: BoundOperator
  value: number
}

/** 默认主题丢包分级项 */
export interface LossBoundItem {
  color: string
  op: BoundOperator
  value: number
}

/** 校验错误码 */
export type ValidationErrorCode =
  | 'invalidText'
  | 'invalidNumber'
  | 'invalidBoolean'
  | 'invalidEnum'
  | 'invalidColor'
  | 'invalidList'
  | 'invalidListItem'
  | 'cardBlocksInvalid'
  | 'cardRadiusRange'
  | 'tierIdRequired'
  | 'tierIdDuplicate'
  | 'otherTierRequired'
  | 'otherTierDuplicate'
  | 'otherTierMustBeLast'
  | 'otherTierNoConditions'
  | 'tierConditionRequired'
  | 'customTierNameRequired'
  | 'regionCodeInvalid'
  | 'boundTierNotFound'
  | 'latencyValueNonNegative'
  | 'lossValueRange'
  | 'boundNotStrictlyIncreasing'

/** 单条校验问题 */
export interface ValidationIssue {
  /** 路径格式：<键> 或 <键>.<序号>.<子字段> */
  path: string
  code: ValidationErrorCode
}

/** 字段错误映射（键为 <键> 或 <键>.<序号>.<子字段>） */
export type FieldErrorMap = Record<string, string>
