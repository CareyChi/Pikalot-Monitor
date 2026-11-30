/* 基础组件共用类型定义 */

export type ButtonVariant =
  | 'primary'
  | 'secondary'
  | 'outline'
  | 'danger'
  | 'warning'
  | 'info'
  | 'ghost'

export type ButtonSize = 'sm' | 'md'

export type BadgeVariant =
  | 'neutral'
  | 'green'
  | 'orange'
  | 'red'
  | 'yellow'
  | 'amber'
  | 'blue'
  | 'purple'
  | 'pink'

export interface SelectOption {
  label: string
  value: string
  disabled?: boolean
}

export interface TabItem {
  label: string
  value: string
  disabled?: boolean
}

export interface DropdownMenuItem {
  key: string
  label: string
  disabled?: boolean
  checked?: boolean
}

export type ToastVariant = 'info' | 'success' | 'error'
