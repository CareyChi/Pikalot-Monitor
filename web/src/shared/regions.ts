import enTerritoriesJson from 'cldr-localenames-full/main/en/territories.json'
import zhHansTerritoriesJson from 'cldr-localenames-full/main/zh-Hans/territories.json'

/**
 * ISO 3166-1 alpha-2 全部正式分配的两位国家/地区代码（与 flag-icons 的 ISO 旗帜一致）
 * 按 docs/architecture.md §4：下拉候选为全部有两位代码和旗帜的国家/地区
 */
export const REGION_CODES: readonly string[] = [
  'AD', 'AE', 'AF', 'AG', 'AI', 'AL', 'AM', 'AO', 'AQ', 'AR', 'AS', 'AT', 'AU', 'AW', 'AX', 'AZ',
  'BA', 'BB', 'BD', 'BE', 'BF', 'BG', 'BH', 'BI', 'BJ', 'BL', 'BM', 'BN', 'BO', 'BQ', 'BR', 'BS',
  'BT', 'BV', 'BW', 'BY', 'BZ', 'CA', 'CC', 'CD', 'CF', 'CG', 'CH', 'CI', 'CK', 'CL', 'CM', 'CN',
  'CO', 'CR', 'CU', 'CV', 'CW', 'CX', 'CY', 'CZ', 'DE', 'DJ', 'DK', 'DM', 'DO', 'DZ', 'EC', 'EE',
  'EG', 'EH', 'ER', 'ES', 'ET', 'FI', 'FJ', 'FK', 'FM', 'FO', 'FR', 'GA', 'GB', 'GD', 'GE', 'GF',
  'GG', 'GH', 'GI', 'GL', 'GM', 'GN', 'GP', 'GQ', 'GR', 'GS', 'GT', 'GU', 'GW', 'GY', 'HK', 'HM',
  'HN', 'HR', 'HT', 'HU', 'ID', 'IE', 'IL', 'IM', 'IN', 'IO', 'IQ', 'IR', 'IS', 'IT', 'JE', 'JM',
  'JO', 'JP', 'KE', 'KG', 'KH', 'KI', 'KM', 'KN', 'KP', 'KR', 'KW', 'KY', 'KZ', 'LA', 'LB', 'LC',
  'LI', 'LK', 'LR', 'LS', 'LT', 'LU', 'LV', 'LY', 'MA', 'MC', 'MD', 'ME', 'MF', 'MG', 'MH', 'MK',
  'ML', 'MM', 'MN', 'MO', 'MP', 'MQ', 'MR', 'MS', 'MT', 'MU', 'MV', 'MW', 'MX', 'MY', 'MZ', 'NA',
  'NC', 'NE', 'NF', 'NG', 'NI', 'NL', 'NO', 'NP', 'NR', 'NU', 'NZ', 'OM', 'PA', 'PE', 'PF', 'PG',
  'PH', 'PK', 'PL', 'PM', 'PN', 'PR', 'PS', 'PT', 'PW', 'PY', 'QA', 'RE', 'RO', 'RS', 'RU', 'RW',
  'SA', 'SB', 'SC', 'SD', 'SE', 'SG', 'SH', 'SI', 'SJ', 'SK', 'SL', 'SM', 'SN', 'SO', 'SR', 'SS',
  'ST', 'SV', 'SX', 'SY', 'SZ', 'TC', 'TD', 'TF', 'TG', 'TH', 'TJ', 'TK', 'TL', 'TM', 'TN', 'TO',
  'TR', 'TT', 'TV', 'TW', 'TZ', 'UA', 'UG', 'UM', 'US', 'UY', 'UZ', 'VA', 'VC', 'VE', 'VG', 'VI',
  'VN', 'VU', 'WF', 'WS', 'YE', 'YT', 'ZA', 'ZM', 'ZW',
] as const

export const REGION_CODE_SET: ReadonlySet<string> = new Set(REGION_CODES)

const EN_FULL_NAME_EXCEPTIONS = new Set(['US', 'GB'])

const zhTerritories: Record<string, string> =
  zhHansTerritoriesJson.main['zh-Hans'].localeDisplayNames.territories
const enTerritories: Record<string, string> =
  enTerritoriesJson.main.en.localeDisplayNames.territories

function resolveCldrShortName(
  territories: Record<string, string>,
  code: string,
  preferFull: boolean,
): string | null {
  if (!preferFull) {
    const shortName = territories[`${code}-alt-short`]
    if (shortName) return shortName
  }
  return territories[code] ?? null
}

const REGION_NAMES_ZH: Record<string, string> = Object.fromEntries(
  REGION_CODES.map((code) => [code, code === 'CN' ? '中国大陆' : resolveCldrShortName(zhTerritories, code, false) ?? code]),
)

const REGION_NAMES_EN: Record<string, string> = Object.fromEntries(
  REGION_CODES.map((code) => [
    code,
    resolveCldrShortName(enTerritories, code, EN_FULL_NAME_EXCEPTIONS.has(code)) ?? code,
  ]),
)

/** 规范化两位大写地区代码；非合法两位代码返回 null */
export function normalizeRegionCode(code: string | null | undefined): string | null {
  if (!code) return null
  const upper = code.trim().toUpperCase()
  return REGION_CODE_SET.has(upper) ? upper : null
}

/** 判定是否为有效的两位国家/地区代码 */
export function isValidRegionCode(code: string | null | undefined): boolean {
  return normalizeRegionCode(code) !== null
}

/**
 * 按 docs/architecture.md §4 从 CLDR 数据获取地区常用短名：
 * CN 显示为中国大陆；其余有简称取简称，否则取全称。
 */
export function getRegionDisplayName(code: string): string {
  const upper = code.trim().toUpperCase()
  if (!upper) return ''
  return REGION_NAMES_ZH[upper] ?? upper
}

/** 英文地区名称仅用于节点搜索。 */
export function getRegionEnglishName(code: string): string {
  const upper = code.trim().toUpperCase()
  return REGION_NAMES_EN[upper] ?? upper
}

/** 返回与 theme-sdk RegionFlag 同源的 flag-icons 类名 */
export function getRegionFlagClass(code: string | null | undefined): [string, string] | null {
  if (!code) return null
  const normalized = code.trim().toLowerCase()
  if (!normalized) return null
  return ['fi', `fi-${normalized}`]
}

export interface RegionOption {
  value: string
  label: string
}

/** 生成按中文排序的全部国家/地区下拉选项（不含空值占位项，默认留空由调用方控制） */
export function buildRegionOptions(): RegionOption[] {
  const items = REGION_CODES.map((code) => ({
    value: code,
    label: getRegionDisplayName(code),
  }))

  items.sort((a, b) => a.label.localeCompare(b.label, 'zh-CN'))
  return items
}

/**
 * 按中文短名、英文名包含匹配或两位代码精确匹配过滤国家/地区。
 * 代码精确命中项排在最前，其余保持原排序。
 */
export function filterRegions(query: string): RegionOption[] {
  const normalized = query.trim().toLowerCase()
  const all = buildRegionOptions()
  if (!normalized) return all

  const exactMatches: RegionOption[] = []
  const partialMatches: RegionOption[] = []

  for (const option of all) {
    if (option.value.toLowerCase() === normalized) {
      exactMatches.push(option)
      continue
    }
    if (
      option.label.toLowerCase().includes(normalized)
      || getRegionEnglishName(option.value).toLowerCase().includes(normalized)
    ) {
      partialMatches.push(option)
    }
  }

  return [...exactMatches, ...partialMatches]
}
