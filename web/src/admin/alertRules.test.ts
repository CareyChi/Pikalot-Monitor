import { beforeEach, describe, expect, test, vi } from 'vitest'
import { createSSRApp, h, reactive, type Component } from 'vue'
import { renderToString, type SSRContext } from 'vue/server-renderer'
import { createMemoryHistory, createRouter } from 'vue-router'
import { i18n } from '../i18n'
import { ApiError, type HttpClient } from '../shared'
import AlertRuleFormDialog from './components/AlertRuleFormDialog.vue'
import NotificationGroupSelect from './components/NotificationGroupSelect.vue'
import AlertRulesPage from './pages/AlertRulesPage.vue'
import {
  alertTypes, buildAlertRulePayload, createAlertCondition, createAlertRuleForm,
  createAlertRulesController, parseAlertConditionsJson, parseResourceIds,
  serializeAlertConditions, setAlertConditionType, validateAlertConditions, validateAlertRuleForm,
  type AdminAlertRule, type AlertCondition, type AlertRuleForm, type AlertRuleWritePayload,
} from './alertRules'

vi.mock('reka-ui', async (importOriginal) => {
  const actual = await importOriginal<typeof import('reka-ui')>()
  const portal = {
    setup(_props: unknown, { slots }: { slots: { default?: () => unknown } }) {
      return () => slots.default?.()
    },
  }
  return { ...actual, DialogPortal: portal, SelectPortal: portal, ComboboxPortal: portal }
})

const pageHttp = { get: vi.fn(), post: vi.fn(), put: vi.fn() }
vi.mock('./http', () => ({ useAdminHttp: () => pageHttp }))

function condition(overrides: Partial<AlertCondition> = {}): AlertCondition {
  return { type: 'cpu', duration: 3, min: 0, max: 80, cover: 'all', servers: {}, ...overrides }
}

function rule(overrides: Partial<AdminAlertRule> = {}): AdminAlertRule {
  return {
    id: 5, owner_id: 1, created_at: 1767225600000, updated_at: 1767225600000,
    name: 'Example alert', rules: [condition()], notification_group_id: 3,
    trigger_mode: 'always', failure_task_ids: [2], recover_task_ids: [4], enabled: true,
    ...overrides,
  }
}

const group = {
  id: 3, owner_id: 1, name: 'Example group', notification_ids: [1],
  created_at: 1767225600000, updated_at: 1767225600000,
}

interface DialogVm {
  form: AlertRuleForm
  mode: string
  jsonText: string
  formError: string
  fieldErrors: Record<string, string>
  setMode: (value: string) => boolean
  addCondition: () => void
  removeCondition: (index: number) => void
  submit: () => Promise<boolean>
}

async function renderComponent<T>(component: Component, props: Record<string, unknown> = {}, load = false) {
  let vm: T | null = null
  const app = createSSRApp({ render: () => h(component, props) })
  app.use(i18n)
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [{ path: '/', component: { render: () => null } }],
  })
  await router.push('/')
  app.use(router)
  app.mixin({
    created() {
      const internal = (this as unknown as { $: { type: unknown; setupState: unknown } }).$
      if (internal.type === component) vm = internal.setupState as T
    },
    async serverPrefetch() {
      const internal = (this as unknown as {
        $: { type: unknown; setupState: { controller?: { load: () => Promise<boolean> } } }
      }).$
      if (load && internal.type === component) await internal.setupState.controller?.load()
    },
  })
  const context: SSRContext = {}
  const main = await renderToString(app, context)
  return { html: main + Object.values(context.teleports ?? {}).join(''), vm: vm! }
}

beforeEach(() => {
  vi.clearAllMocks()
  pageHttp.get.mockImplementation((path: string) => Promise.resolve(path === '/api/v1/alert-rules' ? [rule()] : [group]))
  pageHttp.post.mockReset()
  pageHttp.put.mockReset()
  i18n.global.locale.value = 'zh-CN'
})

describe('报警规则数据契约', () => {
  test('覆盖 API48 的全部 21 种类型且不启用 GPU', () => {
    expect(alertTypes).toHaveLength(21)
    expect(alertTypes).not.toContain('gpu_max')
    for (const type of alertTypes) {
      const draft = createAlertCondition()
      setAlertConditionType(draft, type)
      if (type.endsWith('_cycle')) draft.cycle_start = '2026-01-01T00:00:00+08:00'
      expect(validateAlertConditions([draft], (key) => key)).toEqual({})
    }
  })

  test('新建规则为空并阻止提交，新增条件及周期字段遵守默认值', () => {
    const form = createAlertRuleForm(null)
    expect(form).toEqual({
      name: '', rules: [], notification_group_id: null, trigger_mode: 'always',
      failure_task_ids: '', recover_task_ids: '', enabled: true,
    })
    expect(validateAlertRuleForm(form, (key) => key)).toHaveProperty('rules')
    const draft = createAlertCondition()
    expect(draft).toEqual({ type: 'cpu', duration: 1, min: 0, max: 0, cover: 'all', servers: '{}', ignore: '{}' })
    setAlertConditionType(draft, 'transfer_in_cycle')
    expect(draft).toMatchObject({ cycle_start: '', cycle_interval: 1, cycle_unit: 'hour' })
    expect(validateAlertConditions([draft], (key) => key)).toHaveProperty('rules.0.cycle_start')
  })

  test('克隆响应式记录，保留高级字段、false 和 0，不回写原始数据', () => {
    const original = reactive(rule({ rules: [condition({ servers: { 1: true, 2: false }, extra: { value: 0 } })] }))
    const form = createAlertRuleForm(original)
    ;(form.rules[0].extra as { value: number }).value = 7
    form.rules[0].duration = '4'
    form.name = '  Alert  '
    const payload = buildAlertRulePayload(form)
    expect(payload).toEqual({
      name: 'Alert', rules: [condition({ duration: 4, servers: { 1: true, 2: false }, extra: { value: 7 } })],
      notification_group_id: 3, trigger_mode: 'always', failure_task_ids: [2], recover_task_ids: [4], enabled: true,
    })
    expect(original.rules[0].extra).toEqual({ value: 0 })
  })

  test('校验次数、数值、节点映射及周期字段，缺省 cycle_unit 保留 API 的 hour 默认', () => {
    const draft = createAlertCondition()
    Object.assign(draft, { duration: 0, min: '', max: Infinity, cover: 'invalid', servers: '{"1":"true"}' })
    expect(Object.keys(validateAlertConditions([draft], (key) => key)).sort()).toEqual([
      'rules.0.cover', 'rules.0.duration', 'rules.0.max', 'rules.0.min', 'rules.0.servers',
    ])
    setAlertConditionType(draft, 'transfer_all_cycle')
    draft.cycle_start = '2026-01-01 00:00:00'
    draft.cycle_interval = '1.5'
    draft.cycle_unit = 'minute'
    const errors = validateAlertConditions([draft], (key) => key)
    expect(errors).toHaveProperty('rules.0.cycle_start')
    expect(errors).toHaveProperty('rules.0.cycle_interval')
    expect(errors).toHaveProperty('rules.0.cycle_unit')
    const missingUnit = condition({
      type: 'transfer_in_cycle', cycle_start: '2026-01-01T00:00:00Z', cycle_interval: 1,
    })
    const parsed = parseAlertConditionsJson(JSON.stringify([missingUnit]), (key) => key)
    expect(parsed.errors).toEqual({})
    expect(serializeAlertConditions(parsed.rules)).toEqual([missingUnit])
  })

  test('高级 JSON 拒绝错误结构和伪数字，任务 ID 拒绝空段和不安全整数', () => {
    for (const text of ['{', '{}', '[null]', JSON.stringify([condition({ duration: '2' as unknown as number })]), JSON.stringify([condition({ servers: { 0: true } })])]) {
      expect(parseAlertConditionsJson(text, (key) => key).errors).toHaveProperty('rules')
    }
    expect(parseAlertConditionsJson('[]', (key) => key)).toEqual({ rules: [], errors: {} })
    expect(parseResourceIds(' 1, 23 ')).toEqual([1, 23])
    expect(parseResourceIds('')).toEqual([])
    for (const value of ['1,', ',2', '0', '-1', '1.5', '9007199254740992']) expect(parseResourceIds(value)).toBeNull()
  })
})

describe('报警规则双模式编辑', () => {
  test('JSON 与卡片往返保留全部合法字段，提交使用最后编辑的规则', async () => {
    const save = vi.fn().mockResolvedValue(rule())
    const { vm } = await renderComponent<DialogVm>(AlertRuleFormDialog, {
      open: true, rule: rule(), groups: [group], onSubmitRule: save,
    })
    expect(vm.setMode('json')).toBe(true)
    vm.jsonText = JSON.stringify([condition({ servers: { 1: false }, extra: { retained: true } })])
    expect(vm.setMode('editor')).toBe(true)
    vm.form.rules[0].max = '95'
    expect(vm.setMode('json')).toBe(true)
    expect(JSON.parse(vm.jsonText)[0]).toEqual(condition({ max: 95, servers: { 1: false }, extra: { retained: true } }))
    expect(await vm.submit()).toBe(true)
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ rules: JSON.parse(vm.jsonText) }), 5)
  })

  test('非法 JSON 保留输入并阻止切回与提交，不使用旧规则', async () => {
    const save = vi.fn()
    const { vm } = await renderComponent<DialogVm>(AlertRuleFormDialog, {
      open: true, rule: rule(), groups: [group], onSubmitRule: save,
    })
    vm.setMode('json')
    vm.jsonText = '[{'
    expect(vm.setMode('editor')).toBe(false)
    expect(vm.mode).toBe('json')
    expect(vm.jsonText).toBe('[{')
    expect(await vm.submit()).toBe(false)
    expect(save).not.toHaveBeenCalled()
    expect(vm.fieldErrors).toHaveProperty('rules')
    vm.jsonText = '[]'
    expect(await vm.submit()).toBe(false)
    expect(vm.fieldErrors).toHaveProperty('rules')
    expect(save).not.toHaveBeenCalled()
  })

  test('无效卡片阻止 JSON 切换，添加删除及任务 ID 校验影响实际提交', async () => {
    const save = vi.fn().mockResolvedValue(rule())
    const { vm } = await renderComponent<DialogVm>(AlertRuleFormDialog, {
      open: true, rule: null, groups: [], onSubmitRule: save,
    })
    vm.form.name = 'New alert'
    vm.addCondition()
    vm.form.rules[0].servers = '['
    expect(vm.setMode('json')).toBe(false)
    expect(vm.mode).toBe('editor')
    vm.form.rules[0].servers = '{}'
    vm.form.failure_task_ids = '1,'
    expect(await vm.submit()).toBe(false)
    vm.form.failure_task_ids = '1, 2'
    expect(await vm.submit()).toBe(true)
    expect(save).toHaveBeenLastCalledWith(expect.objectContaining({ failure_task_ids: [1, 2], recover_task_ids: [] }), null)
    vm.removeCondition(0)
    expect(await vm.submit()).toBe(false)
    expect(vm.form.rules).toEqual([])
  })

  test('接口字段错误保留表单，仅成功后发送保存与关闭事件', async () => {
    const save = vi.fn().mockRejectedValueOnce(new ApiError({
      status: 422, code: 'VALIDATION_ERROR', message: 'Invalid reference',
      fields: { notification_group_id: 'not found' },
    })).mockResolvedValueOnce(rule())
    const saved = vi.fn()
    const changed = vi.fn()
    const { vm } = await renderComponent<DialogVm>(AlertRuleFormDialog, {
      open: true, rule: rule(), groups: [group], onSubmitRule: save,
      onSaved: saved, 'onUpdate:open': changed,
    })
    expect(await vm.submit()).toBe(false)
    expect(vm.formError).not.toBe('')
    expect(vm.form.name).toBe('Example alert')
    expect(saved).not.toHaveBeenCalled()
    expect(changed).not.toHaveBeenCalled()
    expect(await vm.submit()).toBe(true)
    expect(saved).toHaveBeenCalledOnce()
    expect(changed).toHaveBeenCalledWith(false)
  })
})

describe('报警规则列表与请求生命周期', () => {
  test('API48 请求路径和完整写入对象正确，读取失败保留原数据', async () => {
    const controller = createAlertRulesController(pageHttp)
    expect(await controller.load()).toBe(true)
    const payload: AlertRuleWritePayload = buildAlertRulePayload(createAlertRuleForm(rule()))
    pageHttp.post.mockResolvedValue(rule())
    pageHttp.put.mockResolvedValue(rule())
    await controller.save(payload, null)
    expect(pageHttp.post).toHaveBeenLastCalledWith('/api/v1/alert-rules', payload)
    await controller.save(payload, 5)
    expect(pageHttp.put).toHaveBeenLastCalledWith('/api/v1/alert-rules/5', payload)
    await controller.remove([5])
    expect(pageHttp.post).toHaveBeenLastCalledWith('/api/v1/alert-rules/batch-delete', { ids: [5] })
    pageHttp.get.mockRejectedValue(new Error('fixture error'))
    expect(await controller.load()).toBe(false)
    expect(controller.rules.value).toEqual([rule()])
    expect(controller.groups.value).toEqual([group])
    expect(controller.loadError.value).toBe('fixture error')
  })

  test('被取代和卸载后的请求不能覆盖当前规则', async () => {
    const pending: ((value: unknown) => void)[] = []
    const get = vi.fn<(path: string, options?: { signal?: AbortSignal }) => Promise<unknown>>(() => new Promise((resolve) => pending.push(resolve)))
    const controller = createAlertRulesController({ ...pageHttp, get: get as unknown as HttpClient['get'] })
    const first = controller.load()
    const signal = get.mock.calls[0]?.[1]?.signal
    const second = controller.load()
    pending[2]([rule({ id: 8 })])
    pending[3]([])
    expect(await second).toBe(true)
    pending[0]([rule()])
    pending[1]([group])
    expect(await first).toBe(false)
    expect(signal?.aborted).toBe(true)
    expect(controller.rules.value[0]?.id).toBe(8)
    const last = controller.load()
    controller.dispose()
    pending[4]([rule()])
    pending[5]([group])
    expect(await last).toBe(false)
    expect(controller.rules.value[0]?.id).toBe(8)
  })

  test('列表显示规则查看、通知组、任务及状态，空列表和读取失败可见', async () => {
    const data = await renderComponent(AlertRulesPage, {}, true)
    for (const text of ['Example alert', 'Example group', '查看规则', '告警时要触发的任务', '恢复后要触发的任务', '启用']) expect(data.html).toContain(text)
    expect(data.html).toContain('aria-label="批量删除"')
    pageHttp.get.mockResolvedValue([])
    const empty = await renderComponent(AlertRulesPage, {}, true)
    expect(empty.html).toContain('没有内容')
    pageHttp.get.mockRejectedValue(new Error('fixture list error'))
    const failed = await renderComponent(AlertRulesPage, {}, true)
    expect(failed.html).toContain('fixture list error')
    expect(failed.html).toContain('role="alert"')
  })

  test.each(['zh-CN', 'en'] as const)('规则表单在 %s 呈现周期字段、搜索组输入及全部模式', async (locale) => {
    i18n.global.locale.value = locale
    const result = await renderComponent(AlertRuleFormDialog, {
      open: true, groups: [group], onSubmitRule: vi.fn(),
      rule: rule({ rules: [condition({ type: 'transfer_all_cycle', cycle_start: '2026-01-01T00:00:00Z', cycle_interval: 2, cycle_unit: 'month' })] }),
    })
    for (const id of ['alert-cycle_start-0', 'alert-cycle_interval-0', 'alert-cycle_unit-0', 'alert-notification-group']) expect(result.html).toContain(`id="${id}"`)
    expect(result.html).toContain('role="combobox"')
    expect(result.html).toContain(locale === 'en' ? 'Advanced JSON' : '高级 JSON')
    const groupInput = await renderComponent(NotificationGroupSelect, {
      id: 'group-search', modelValue: null, groups: [group],
    })
    expect(groupInput.html).toContain('id="group-search"')
    expect(groupInput.html).toContain('role="combobox"')
  })
})

describe('R029 包含与排除映射', () => {
  test('all/only 独立保留 ignore/servers，拒绝第三种 cover 与非法排除映射', () => {
    for (const cover of ['all', 'only'] as const) {
      const original = condition({ cover, servers: { 1: true, 2: false }, ignore: { 3: true, 4: false } })
      const parsed = parseAlertConditionsJson(JSON.stringify([original]), (key) => key)
      expect(parsed.errors).toEqual({})
      expect(parsed.rules[0].servers).toContain('"2": false')
      expect(parsed.rules[0].ignore).toContain('"4": false')
      expect(serializeAlertConditions(parsed.rules)).toEqual([original])
    }
    const draft = createAlertCondition()
    draft.cover = 'ignore'
    draft.ignore = '{"3":"true"}'
    expect(validateAlertConditions([draft], (key) => key)).toMatchObject({
      'rules.0.cover': 'alertRules.validation.cover',
      'rules.0.ignore': 'alertRules.validation.servers',
    })
    for (const ignore of [null, [], { 0: true }, { 1: 'true' }]) {
      expect(parseAlertConditionsJson(JSON.stringify([condition({ ignore } as unknown as Partial<AlertCondition>)]), (key) => key).errors).toHaveProperty('rules')
    }
    const missing = condition()
    const parsed = parseAlertConditionsJson(JSON.stringify([missing]), (key) => key)
    expect(parsed.errors).toEqual({})
    expect(serializeAlertConditions(parsed.rules)[0]).not.toHaveProperty('ignore')
  })

  test('卡片可编辑排除映射，双模式提交保留 false 并呈现中英字段', async () => {
    const save = vi.fn().mockResolvedValue(rule())
    for (const locale of ['zh-CN', 'en'] as const) {
      i18n.global.locale.value = locale
      const { vm, html } = await renderComponent<DialogVm>(AlertRuleFormDialog, {
        open: true, groups: [group], onSubmitRule: save,
        rule: rule({ rules: [condition({ ignore: { 3: true, 4: false } })] }),
      })
      expect(html).toContain('id="alert-ignore-0"')
      expect(html).toContain(locale === 'en' ? 'Excluded server IDs (all)' : '排除服务器 ID 映射（all）')
      vm.form.rules[0].ignore = '{"3":false,"5":true}'
      expect(vm.setMode('json')).toBe(true)
      expect(JSON.parse(vm.jsonText)[0].ignore).toEqual({ 3: false, 5: true })
      expect(vm.setMode('editor')).toBe(true)
      expect(await vm.submit()).toBe(true)
      expect(save).toHaveBeenLastCalledWith(expect.objectContaining({
        rules: [condition({ ignore: { 3: false, 5: true } })],
      }), 5)
    }
  })
})

describe('警报规则缺省映射与小数阈值', () => {
  test('两种覆盖模式均接受缺省映射，JSON 导入、表单和提交保留字段缺省', () => {
    for (const cover of ['all', 'only'] as const) {
      for (const maps of [{}, { servers: { 1: false } }, { ignore: { 2: true } }]) {
        const original: AlertCondition = { type: 'cpu', duration: 2, min: 0.25, max: 80.5, cover, ...maps }
        const parsed = parseAlertConditionsJson(JSON.stringify([original]), (key) => key)
        expect(parsed.errors).toEqual({})
        expect(serializeAlertConditions(parsed.rules)).toEqual([original])
        const form = createAlertRuleForm(rule({ rules: [original] }))
        expect(validateAlertRuleForm(form, (key) => key)).toEqual({})
        expect(buildAlertRulePayload(form).rules).toEqual([original])
        for (const key of ['servers', 'ignore'] as const) {
          expect(Object.hasOwn(form.rules[0], key)).toBe(Object.hasOwn(original, key))
        }
      }
    }
    for (const servers of [null, [], { 0: true }, { 1: 'true' }]) {
      expect(parseAlertConditionsJson(JSON.stringify([{ type: 'cpu', duration: 1, min: 0, max: 1, cover: 'all', servers }]), (key) => key).errors).toHaveProperty('rules')
    }
  })

  test('缺省映射呈现空对象且切换不补字段，编辑后才提交映射', async () => {
    const original: AlertCondition = { type: 'cpu', duration: 2, min: 0, max: 80, cover: 'all' }
    const save = vi.fn().mockResolvedValue(rule())
    const { html, vm } = await renderComponent<DialogVm>(AlertRuleFormDialog, {
      open: true, rule: rule({ rules: [original] }), groups: [group], onSubmitRule: save,
    })
    for (const key of ['servers', 'ignore']) {
      expect(html).toMatch(new RegExp('id="alert-' + key + '-0"[^>]*>\\{\\}</textarea>'))
    }
    expect(vm.setMode('json')).toBe(true)
    expect(JSON.parse(vm.jsonText)).toEqual([original])
    expect(vm.setMode('editor')).toBe(true)
    expect(await vm.submit()).toBe(true)
    expect(save).toHaveBeenLastCalledWith(expect.objectContaining({ rules: [original] }), 5)
    vm.form.rules[0].servers = '{"1":true}'
    vm.form.rules[0].ignore = '{"2":false}'
    expect(await vm.submit()).toBe(true)
    expect(save).toHaveBeenLastCalledWith(expect.objectContaining({
      rules: [{ ...original, servers: { 1: true }, ignore: { 2: false } }],
    }), 5)
  })

  test('表单启用自定义校验，合法小数阈值保留原数值提交', async () => {
    const save = vi.fn().mockResolvedValue(rule())
    const { html, vm } = await renderComponent<DialogVm>(AlertRuleFormDialog, {
      open: true, rule: rule(), groups: [group], onSubmitRule: save,
    })
    expect(html).toMatch(/<form[^>]*id="alert-rule-form"[^>]*novalidate/)
    vm.form.rules[0].min = '0.25'
    vm.form.rules[0].max = '80.5'
    expect(await vm.submit()).toBe(true)
    expect(save).toHaveBeenCalledWith(expect.objectContaining({
      rules: [condition({ min: 0.25, max: 80.5 })],
    }), 5)
  })
})
