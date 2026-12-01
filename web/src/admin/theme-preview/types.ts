import type { ExtensionState, NodeView, SettingValue } from '../../theme-sdk'

/** 主题设置标量字段类型（docs/themes.md §1） */
export type ThemeSettingScalarType = 'text' | 'number' | 'boolean' | 'enum' | 'color'

/** 主题设置字段类型（docs/themes.md §1） */
export type ThemeSettingFieldType = ThemeSettingScalarType | 'list'

/** 列表子字段结构（docs/themes.md §1） */
export interface ThemeSettingSchemaSubField {
  readonly key: string
  readonly label: string
  readonly type: ThemeSettingScalarType
  readonly default: string | number | boolean
  readonly options?: readonly string[]
}

/** 主题清单中的设置项结构（docs/themes.md §1、api.md API63） */
export interface ThemeSettingSchemaItem {
  readonly key: string
  readonly label: string
  readonly type: ThemeSettingFieldType
  readonly default: SettingValue
  readonly options?: readonly string[]
  readonly fields?: readonly ThemeSettingSchemaSubField[]
}

/** 样例组件所需的主题信息（对齐 api.md API63） */
export interface ThemePreviewTarget {
  readonly id: string
  readonly name: string
  readonly requires: readonly string[]
  readonly optional: readonly string[]
  readonly assets_base: string | null
  readonly settings_schema?: readonly ThemeSettingSchemaItem[]
}

/** 样例生成结果 */
export interface PreviewSampleData {
  readonly nodes: NodeView[]
  readonly trafficByNode: Map<number, ExtensionState<'traffic'>>
  readonly netcardByNode: Map<number, ExtensionState<'netcard'>>
}
