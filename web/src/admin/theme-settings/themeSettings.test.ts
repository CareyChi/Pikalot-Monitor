import { afterEach, describe, expect, it, vi } from 'vitest'
import { createSSRApp, h } from 'vue'
import { renderToString } from 'vue/server-renderer'
import defaultThemeManifest from '../../themes/default/theme.json'
import { text as getText } from '../../copy'
import {
  ThemeSettingsForm,
  addLatencyBound,
  addLatencyTier,
  addListItem,
  addLossBound,
  canMoveTier,
  canRemoveTier,
  generateUniqueTierId,
  issuesToErrorMap,
  moveLatencyTier,
  moveListItem,
  removeLatencyBound,
  removeLatencyTier,
  removeListItem,
  removeLossBound,
  resolveSettingsWithDefaults,
  validateBuiltinDefault,
  validateStructure,
  validateThemeSettings,
  type LatencyBoundItem,
  type LatencyTierItem,
  type LossBoundItem,
  type SettingsSchemaItem,
  type ThemeSettings,
} from './index'

vi.mock('reka-ui', async (importOriginal) => {
  const actual = await importOriginal<typeof import('reka-ui')>()
  return {
    ...actual,
    SelectPortal: {
      name: 'SelectPortal',
      setup(_props: unknown, { slots }: { slots: { default?: () => unknown } }) {
        return () => slots.default?.()
      },
    },
  }
})

const defaultSchema = defaultThemeManifest.settingsSchema as SettingsSchemaItem[]

function buildDefaultThemeSettings(): ThemeSettings {
  return resolveSettingsWithDefaults(defaultSchema, {})
}

const genericSchema: SettingsSchemaItem[] = [
  { key: 'title', label: '标题', type: 'text', default: '示例' },
  { key: 'columns', label: '列数', type: 'number', default: 2 },
  { key: 'compact', label: '紧凑模式', type: 'boolean', default: false },
  {
    key: 'align',
    label: '对齐方式',
    type: 'enum',
    default: 'left',
    options: ['left', 'center', 'right'],
  },
  { key: 'accent', label: '强调色', type: 'color', default: '#22c55e' },
  {
    key: 'links',
    label: '链接列表',
    type: 'list',
    default: [
      { label: '首页', url: 'https://example.com', enabled: true, weight: 1, color: '#ef4444' },
    ],
    fields: [
      { key: 'label', label: '名称', type: 'text', default: '' },
      { key: 'url', label: '地址', type: 'text', default: '' },
      { key: 'enabled', label: '启用', type: 'boolean', default: true },
      { key: 'weight', label: '权重', type: 'number', default: 0 },
      { key: 'color', label: '颜色', type: 'color', default: '#22c55e' },
    ],
  },
]

async function renderForm(props: {
  schema: SettingsSchemaItem[]
  modelValue: ThemeSettings
  isBuiltinDefault?: boolean
  serverErrors?: Record<string, string>
}): Promise<string> {
  const app = createSSRApp({
    render() {
      return h(ThemeSettingsForm, props)
    },
  })

  return renderToString(app)
}

afterEach(() => {
})

describe('validateStructure', () => {
  it('六种类型均合法且缺省键取默认值、忽略未知键时通过', () => {
    const issues = validateStructure(genericSchema, {
      title: '演示',
      columns: 3,
      compact: true,
      align: 'center',
      accent: '#1a2b3c',
      links: [
        { label: '文档', url: 'https://example.com', enabled: false, weight: 2, color: '#ABCDEF' },
      ],
      unknownExtraKey: 'ignored',
    })
    expect(issues).toEqual([])

    const withDefaults = validateStructure(genericSchema, {})
    expect(withDefaults).toEqual([])
  })

  it('检测全部六种标量与列表类型的非法值并返回准确路径', () => {
    const issues = validateStructure(genericSchema, {
      title: 123,
      columns: Number.NaN,
      compact: 'yes',
      align: 'justify',
      accent: '#fff',
      links: [
        {
          label: 42,
          url: 'https://example.com',
          enabled: 'true',
          weight: Number.POSITIVE_INFINITY,
          color: 'red',
        },
      ],
    })

    expect(issues).toEqual([
      { path: 'title', code: 'invalidText' },
      { path: 'columns', code: 'invalidNumber' },
      { path: 'compact', code: 'invalidBoolean' },
      { path: 'align', code: 'invalidEnum' },
      { path: 'accent', code: 'invalidColor' },
      { path: 'links.0.label', code: 'invalidText' },
      { path: 'links.0.enabled', code: 'invalidBoolean' },
      { path: 'links.0.weight', code: 'invalidNumber' },
      { path: 'links.0.color', code: 'invalidColor' },
    ])
  })

  it('列表值非数组或列表项非对象时报错', () => {
    expect(validateStructure(genericSchema, { links: 'not-array' })).toEqual([
      { path: 'links', code: 'invalidList' },
    ])
    expect(validateStructure(genericSchema, { links: ['bad-item'] })).toEqual([
      { path: 'links.0', code: 'invalidListItem' },
    ])
  })
})

describe('列表增删排序纯函数', () => {
  it('通用列表支持新增、删除、上移与下移', () => {
    const subFields = genericSchema[5]!.fields!
    const initial = [
      { label: 'A', url: '', enabled: true, weight: 1, color: '#22c55e' },
      { label: 'B', url: '', enabled: true, weight: 2, color: '#ef4444' },
    ]

    const added = addListItem(initial, subFields)
    expect(added).toHaveLength(3)
    expect(added[2]).toEqual({
      label: '',
      url: '',
      enabled: true,
      weight: 0,
      color: '#22c55e',
    })

    const movedUp = moveListItem(added, 1, 'up')
    expect(movedUp.map((i) => i.label)).toEqual(['B', 'A', ''])

    const movedDown = moveListItem(movedUp, 0, 'down')
    expect(movedDown.map((i) => i.label)).toEqual(['A', 'B', ''])

    const removed = removeListItem(movedDown, 1)
    expect(removed.map((i) => i.label)).toEqual(['A', ''])
  })
})

describe('validateBuiltinDefault 全部业务校验规则', () => {
  it('默认主题出厂值通过结构校验与业务校验', () => {
    const defaults = buildDefaultThemeSettings()
    expect(validateThemeSettings(defaultSchema, defaults, true)).toEqual([])
  })

  it('cardBlocks 必须包含 metrics、network、traffic 各一次', () => {
    const base = buildDefaultThemeSettings()

    const missing = {
      ...base,
      cardBlocks: [
        { block: 'metrics', visible: true },
        { block: 'network', visible: true },
      ],
    }
    expect(validateBuiltinDefault(missing)).toContainEqual({
      path: 'cardBlocks',
      code: 'cardBlocksInvalid',
    })

    const duplicated = {
      ...base,
      cardBlocks: [
        { block: 'metrics', visible: true },
        { block: 'metrics', visible: false },
        { block: 'traffic', visible: true },
      ],
    }
    expect(validateBuiltinDefault(duplicated)).toContainEqual({
      path: 'cardBlocks',
      code: 'cardBlocksInvalid',
    })
  })

  it('cardRadius 必须在 0–32 之间（含边界）', () => {
    const base = buildDefaultThemeSettings()
    expect(validateBuiltinDefault({ ...base, cardRadius: 0 })).toEqual([])
    expect(validateBuiltinDefault({ ...base, cardRadius: 32 })).toEqual([])
    expect(validateBuiltinDefault({ ...base, cardRadius: -1 })).toContainEqual({
      path: 'cardRadius',
      code: 'cardRadiusRange',
    })
    expect(validateBuiltinDefault({ ...base, cardRadius: 33 })).toContainEqual({
      path: 'cardRadius',
      code: 'cardRadiusRange',
    })
  })

  it('latencyTiers：id 非空且唯一', () => {
    const base = buildDefaultThemeSettings()
    const tiers = structuredClone(base.latencyTiers as unknown as LatencyTierItem[])
    tiers[0]!.id = '   '
    expect(validateBuiltinDefault({ ...base, latencyTiers: tiers })).toContainEqual({
      path: 'latencyTiers.0.id',
      code: 'tierIdRequired',
    })

    const dupTiers = structuredClone(base.latencyTiers as unknown as LatencyTierItem[])
    dupTiers[1]!.id = dupTiers[0]!.id
    expect(validateBuiltinDefault({ ...base, latencyTiers: dupTiers })).toContainEqual({
      path: 'latencyTiers.1.id',
      code: 'tierIdDuplicate',
    })
  })

  it('latencyTiers：other 档位有且只有一个、位于末尾且无匹配条件', () => {
    const base = buildDefaultThemeSettings()
    const tiers = structuredClone(base.latencyTiers as unknown as LatencyTierItem[])

    // 缺少 other
    const noOther = tiers.filter((item) => item.preset !== 'other')
    expect(validateBuiltinDefault({ ...base, latencyTiers: noOther })).toContainEqual({
      path: 'latencyTiers',
      code: 'otherTierRequired',
    })

    // 多个 other
    const twoOther = [
      ...tiers.slice(0, 2),
      { id: 'other2', preset: 'other', name: '', keywords: '', regions: '', restColor: '#ef4444' },
      tiers[2]!,
    ]
    expect(validateBuiltinDefault({ ...base, latencyTiers: twoOther })).toContainEqual({
      path: 'latencyTiers',
      code: 'otherTierDuplicate',
    })

    // other 不在末尾
    const otherFirst = [tiers[2]!, tiers[0]!, tiers[1]!]
    expect(validateBuiltinDefault({ ...base, latencyTiers: otherFirst })).toContainEqual({
      path: 'latencyTiers',
      code: 'otherTierMustBeLast',
    })

    // other 含匹配条件
    const otherWithCond = structuredClone(tiers)
    otherWithCond[2]!.keywords = '测试'
    otherWithCond[2]!.regions = 'us'
    const condIssues = validateBuiltinDefault({ ...base, latencyTiers: otherWithCond })
    expect(condIssues).toContainEqual({
      path: 'latencyTiers.2.keywords',
      code: 'otherTierNoConditions',
    })
    expect(condIssues).toContainEqual({
      path: 'latencyTiers.2.regions',
      code: 'otherTierNoConditions',
    })
  })

  it('latencyTiers：非 other 至少一项条件、custom 名称非空、regions 两位小写字母', () => {
    const base = buildDefaultThemeSettings()
    const tiers = structuredClone(base.latencyTiers as unknown as LatencyTierItem[])
    tiers.splice(2, 0, {
      id: 'custom_1',
      preset: 'custom',
      name: '  ',
      keywords: '',
      regions: '',
      restColor: '#ef4444',
    })
    const emptyIssues = validateBuiltinDefault({ ...base, latencyTiers: tiers })
    expect(emptyIssues).toContainEqual({
      path: 'latencyTiers.2.name',
      code: 'customTierNameRequired',
    })
    expect(emptyIssues).toContainEqual({
      path: 'latencyTiers.2.keywords',
      code: 'tierConditionRequired',
    })

    // 非法地区代码（大写、三位、空段）
    const badRegionTiers = structuredClone(base.latencyTiers as unknown as LatencyTierItem[])
    badRegionTiers[0]!.regions = 'HK,usa'
    expect(validateBuiltinDefault({ ...base, latencyTiers: badRegionTiers })).toContainEqual({
      path: 'latencyTiers.0.regions',
      code: 'regionCodeInvalid',
    })

    // 中文逗号分隔两位小写合法
    const zhCommaTiers = structuredClone(base.latencyTiers as unknown as LatencyTierItem[])
    zhCommaTiers[0]!.regions = 'hk，sg, jp'
    expect(validateBuiltinDefault({ ...base, latencyTiers: zhCommaTiers })).toEqual([])
  })

  it('latencyBounds：tier 存在、非负、同档位严格递增', () => {
    const base = buildDefaultThemeSettings()
    const bounds = structuredClone(base.latencyBounds as unknown as LatencyBoundItem[])

    bounds[0]!.tier = 'missing_tier'
    expect(validateBuiltinDefault({ ...base, latencyBounds: bounds })).toContainEqual({
      path: 'latencyBounds.0.tier',
      code: 'boundTierNotFound',
    })

    const negativeBounds = structuredClone(base.latencyBounds as unknown as LatencyBoundItem[])
    negativeBounds[0]!.value = -5
    expect(validateBuiltinDefault({ ...base, latencyBounds: negativeBounds })).toContainEqual({
      path: 'latencyBounds.0.value',
      code: 'latencyValueNonNegative',
    })

    // 同一档位相等或递减不通过
    const equalBounds = structuredClone(base.latencyBounds as unknown as LatencyBoundItem[])
    equalBounds[1]!.value = equalBounds[0]!.value
    expect(validateBuiltinDefault({ ...base, latencyBounds: equalBounds })).toContainEqual({
      path: 'latencyBounds.1.value',
      code: 'boundNotStrictlyIncreasing',
    })
  })

  it('lossBounds：0–100 之间且严格递增', () => {
    const base = buildDefaultThemeSettings()
    expect(
      validateBuiltinDefault({
        ...base,
        lossBounds: [
          { color: '#22c55e', op: 'le', value: 0 },
          { color: '#fb923c', op: 'lt', value: 100 },
        ],
      }),
    ).toEqual([])

    expect(
      validateBuiltinDefault({
        ...base,
        lossBounds: [{ color: '#22c55e', op: 'le', value: -1 }],
      }),
    ).toContainEqual({ path: 'lossBounds.0.value', code: 'lossValueRange' })

    expect(
      validateBuiltinDefault({
        ...base,
        lossBounds: [{ color: '#22c55e', op: 'le', value: 101 }],
      }),
    ).toContainEqual({ path: 'lossBounds.0.value', code: 'lossValueRange' })

    expect(
      validateBuiltinDefault({
        ...base,
        lossBounds: [
          { color: '#22c55e', op: 'le', value: 10 },
          { color: '#fb923c', op: 'lt', value: 10 },
        ],
      }),
    ).toContainEqual({ path: 'lossBounds.1.value', code: 'boundNotStrictlyIncreasing' })
  })
})

describe('默认主题延迟档位与分级操作（“其他”不可删除与移动）', () => {
  const sampleTiers: LatencyTierItem[] = [
    { id: 'hk', preset: 'hk', name: '', keywords: '香港', regions: 'hk', restColor: '#ef4444' },
    { id: 'asia', preset: 'asia', name: '', keywords: '日本', regions: 'jp', restColor: '#ef4444' },
    { id: 'other', preset: 'other', name: '', keywords: '', regions: '', restColor: '#ef4444' },
  ]
  const sampleBounds: LatencyBoundItem[] = [
    { tier: 'hk', color: '#22c55e', op: 'le', value: 55 },
    { tier: 'asia', color: '#22c55e', op: 'le', value: 90 },
    { tier: 'other', color: '#22c55e', op: 'le', value: 175 },
  ]

  it('“其他”档位不可删除、不可上移或下移，且非“其他”末项不可下移越过“其他”', () => {
    expect(canRemoveTier(sampleTiers[0]!)).toBe(true)
    expect(canRemoveTier(sampleTiers[2]!)).toBe(false)

    expect(canMoveTier(sampleTiers, 2, 'up')).toBe(false)
    expect(canMoveTier(sampleTiers, 2, 'down')).toBe(false)
    expect(canMoveTier(sampleTiers, 1, 'down')).toBe(false)
    expect(canMoveTier(sampleTiers, 1, 'up')).toBe(true)

    const triedMoveOther = moveLatencyTier(sampleTiers, 2, 'up')
    expect(triedMoveOther.map((item) => item.id)).toEqual(['hk', 'asia', 'other'])

    const triedPassOther = moveLatencyTier(sampleTiers, 1, 'down')
    expect(triedPassOther.map((item) => item.id)).toEqual(['hk', 'asia', 'other'])

    const swapped = moveLatencyTier(sampleTiers, 1, 'up')
    expect(swapped.map((item) => item.id)).toEqual(['asia', 'hk', 'other'])

    const triedRemoveOther = removeLatencyTier(sampleTiers, sampleBounds, 2)
    expect(triedRemoveOther.tiers.map((item) => item.id)).toEqual(['hk', 'asia', 'other'])
    expect(triedRemoveOther.bounds).toHaveLength(3)
  })

  it('新增档位生成唯一 ID 并插在“其他”之前；删除非“其他”档位级联清理分级', () => {
    expect(generateUniqueTierId(['hk', 'custom_1', 'custom_2'])).toBe('custom_3')

    const { tiers, added } = addLatencyTier(sampleTiers)
    expect(added.preset).toBe('custom')
    expect(added.id).toBe('custom_1')
    expect(tiers.map((item) => item.id)).toEqual(['hk', 'asia', 'custom_1', 'other'])

    const afterRemove = removeLatencyTier(tiers, sampleBounds, 0)
    expect(afterRemove.tiers.map((item) => item.id)).toEqual(['asia', 'custom_1', 'other'])
    expect(afterRemove.bounds.map((item) => item.tier)).toEqual(['asia', 'other'])
  })

  it('延迟分级与丢包分级支持增删', () => {
    const addedLat = addLatencyBound(sampleBounds, 'hk')
    expect(addedLat).toHaveLength(4)
    expect(addedLat[3]).toMatchObject({ tier: 'hk', value: 105 })
    expect(removeLatencyBound(addedLat, 3)).toHaveLength(3)

    const loss: LossBoundItem[] = [{ color: '#22c55e', op: 'le', value: 6 }]
    const addedLoss = addLossBound(loss)
    expect(addedLoss).toHaveLength(2)
    expect(addedLoss[1]!.value).toBe(11)
    expect(removeLossBound(addedLoss, 0)).toHaveLength(1)
  })
})

describe('ThemeSettingsForm 渲染与 serverErrors 定位', () => {
  it('通用主题渲染全部六种类型并将 serverErrors 显示在对应字段与列表行', async () => {
    const html = await renderForm({
      schema: genericSchema,
      modelValue: resolveSettingsWithDefaults(genericSchema, {}),
      isBuiltinDefault: false,
      serverErrors: {
        title: '服务端标题错误',
        columns: '服务端列数错误',
        accent: '服务端颜色错误',
        'links.0.url': '服务端链接地址错误',
      },
    })

    expect(html).toContain('data-field-key="title"')
    expect(html).toContain('data-field-key="columns"')
    expect(html).toContain('data-field-key="compact"')
    expect(html).toContain('data-field-key="align"')
    expect(html).toContain('data-field-key="accent"')
    expect(html).toContain('data-field-key="links"')
    expect(html).toContain('服务端标题错误')
    expect(html).toContain('服务端列数错误')
    expect(html).toContain('服务端颜色错误')
    expect(html).toContain('服务端链接地址错误')
  })

  it('内置默认主题随界面语言显示内置档位名称、“其他”无删除/移动按钮并正确定位 serverErrors', async () => {
    const settings = buildDefaultThemeSettings()

    const zhHtml = await renderForm({
      schema: defaultSchema,
      modelValue: settings,
      isBuiltinDefault: true,
      serverErrors: {
        cardBlocks: '服务端区块错误',
        cardRadius: '服务端圆角错误',
        lightPrimary: '服务端亮色主色错误',
        'latencyTiers.0.keywords': '服务端关键词错误',
        'latencyBounds.1.value': '服务端延迟分界错误',
        'lossBounds.0.value': '服务端丢包分界错误',
        lossRestColor: '服务端丢包末级颜色错误',
        'latencyBounds.99.tier': '服务端孤立分级错误',
      },
    })

    expect(zhHtml).toContain('香港')
    expect(zhHtml).toContain('亚洲近距离')
    expect(zhHtml).toContain('其他')
    expect(zhHtml).not.toContain('删除档位 其他')
    expect(zhHtml).not.toContain('上移档位 其他')
    expect(zhHtml).toContain('删除档位 香港')

    expect(zhHtml).toContain('服务端区块错误')
    expect(zhHtml).toContain('服务端圆角错误')
    expect(zhHtml).toContain('服务端亮色主色错误')
    expect(zhHtml).toContain('服务端关键词错误')
    expect(zhHtml).toContain('服务端延迟分界错误')
    expect(zhHtml).toContain('服务端丢包分界错误')
    expect(zhHtml).toContain('服务端丢包末级颜色错误')
    expect(zhHtml).toContain('服务端孤立分级错误')

  })

  it('默认主题的管理员累计流量开关仅在启用累计流量时显示，并保留设置值', async () => {
    const defaults = buildDefaultThemeSettings()
    expect(defaults.showOverviewTrafficTotals).toBe(true)
    expect(defaults.overviewTrafficTotalsAdminOnly).toBe(false)
    const enabled = await renderForm({
      schema: defaultSchema,
      modelValue: { ...defaults, overviewTrafficTotalsAdminOnly: true },
      isBuiltinDefault: true,
    })
    expect(enabled).toContain('data-field-key="showOverviewTrafficTotals"')
    expect(enabled).toContain('data-field-key="overviewTrafficTotalsAdminOnly"')
    const disabledSettings = { ...defaults, showOverviewTrafficTotals: false, overviewTrafficTotalsAdminOnly: true }
    const disabled = await renderForm({
      schema: defaultSchema,
      modelValue: disabledSettings,
      isBuiltinDefault: true,
    })
    expect(disabled).toContain('data-field-key="showOverviewTrafficTotals"')
    expect(disabled).not.toContain('data-field-key="overviewTrafficTotalsAdminOnly"')
    expect(validateThemeSettings(defaultSchema, disabledSettings, true)).toEqual([])
  })

  it('默认主题削峰开关默认隐藏且可独立配置', async () => {
    const defaults = buildDefaultThemeSettings()
    expect(defaults.showPeakShavingSwitch).toBe(false)
    for (const showPeakShavingSwitch of [true, false]) {
      const settings = { ...defaults, showPeakShavingSwitch }
      const html = await renderForm({ schema: defaultSchema, modelValue: settings, isBuiltinDefault: true })
      expect(html).toContain('data-field-key="showPeakShavingSwitch"')
      expect(html).toContain('显示削峰开关')
      expect(validateThemeSettings(defaultSchema, settings, true)).toEqual([])
    }
  })

  it('issuesToErrorMap 将校验问题转换为当前语言文案映射', () => {
    const map = issuesToErrorMap(
      [
        { path: 'cardRadius', code: 'cardRadiusRange' },
        { path: 'latencyBounds.1.value', code: 'boundNotStrictlyIncreasing' },
      ],
      (key) => getText(key),
    )
    expect(map).toEqual({
      cardRadius: '卡片圆角必须在 0–32 之间',
      'latencyBounds.1.value': '同一套分级内的分界值必须严格递增',
    })
  })
})
