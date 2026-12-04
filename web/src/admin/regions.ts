import {
  REGION_CODES,
  buildRegionOptions,
  getRegionDisplayName,
  getRegionFlagClass,
} from '../shared'
import type { SelectOption } from '../ui'

export { REGION_CODES, getRegionDisplayName, getRegionFlagClass }

/** 生成后台地区下拉选项（按中文排序，不含空值占位项，默认留空即按 IP 判定） */
export function buildRegionSelectOptions(): SelectOption[] {
  return buildRegionOptions()
}
