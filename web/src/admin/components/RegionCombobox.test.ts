import {
  createSSRApp,
  defineComponent,
  getCurrentInstance,
  h,
  inject,
  nextTick,
  provide,
  ref,
  type ComponentInternalInstance,
  type Ref,
} from 'vue'
import { renderToString } from 'vue/server-renderer'
import { describe, expect, test, vi } from 'vitest'

interface ComboboxCtx {
  disabled: Ref<boolean>
  select: (value: unknown) => void
}

const COMBOBOX_KEY = Symbol('mock-combobox')

interface CapturedHandlers {
  instance: ComponentInternalInstance | null
  inputValue: string
  inputDisabled: boolean
  onInput: ((val: string) => void) | null
  onBlur: (() => void) | null
  options: Array<{ value: string; label: string; select: () => void }>
}

let captured: CapturedHandlers = {
  instance: null,
  inputValue: '',
  inputDisabled: false,
  onInput: null,
  onBlur: null,
  options: [],
}

function resetCaptured(): void {
  captured = {
    instance: null,
    inputValue: '',
    inputDisabled: false,
    onInput: null,
    onBlur: null,
    options: [],
  }
}

vi.mock('reka-ui', () => {
  const ComboboxRoot = defineComponent({
    name: 'ComboboxRoot',
    props: {
      open: { type: Boolean, default: false },
      modelValue: { type: [String, Number, Object], default: undefined },
      disabled: { type: Boolean, default: false },
      ignoreFilter: { type: Boolean, default: false },
      openOnClick: { type: Boolean, default: false },
    },
    emits: ['update:open', 'update:modelValue'],
    setup(props, { emit, slots }) {
      const inst = getCurrentInstance()
      if (inst?.parent) {
        captured.instance = inst.parent
      }
      const disabled = ref(props.disabled)
      provide<ComboboxCtx>(COMBOBOX_KEY, {
        disabled,
        select(value: unknown) {
          if (props.disabled) return
          emit('update:modelValue', value)
          emit('update:open', false)
        },
      })
      return () => {
        disabled.value = props.disabled
        return h('div', { 'data-role': 'combobox-root' }, slots.default?.())
      }
    },
  })

  const ComboboxAnchor = defineComponent({
    name: 'ComboboxAnchor',
    setup(_, { slots, attrs }) {
      return () => h('div', attrs, slots.default?.())
    },
  })

  const ComboboxInput = defineComponent({
    name: 'ComboboxInput',
    props: {
      modelValue: { type: String, default: '' },
      displayValue: { type: Function, default: undefined },
    },
    emits: ['update:modelValue', 'blur'],
    setup(props, { emit, attrs }) {
      const ctx = inject<ComboboxCtx>(COMBOBOX_KEY)
      return () => {
        const isDisabled = ctx?.disabled.value ?? false
        captured.inputValue = props.modelValue
        captured.inputDisabled = isDisabled
        captured.onInput = (val: string) => {
          if (isDisabled) return
          emit('update:modelValue', val)
        }
        captured.onBlur = () => emit('blur')
        return h('input', {
          ...attrs,
          value: props.modelValue,
          disabled: isDisabled,
        })
      }
    },
  })

  const ComboboxTrigger = defineComponent({
    name: 'ComboboxTrigger',
    setup(_, { slots, attrs }) {
      const ctx = inject<ComboboxCtx>(COMBOBOX_KEY)
      return () => h('button', { ...attrs, disabled: ctx?.disabled.value ?? false }, slots.default?.())
    },
  })

  const ComboboxPortal = defineComponent({
    name: 'ComboboxPortal',
    setup(_, { slots }) {
      return () => h('div', { 'data-role': 'portal' }, slots.default?.())
    },
  })

  const ComboboxContent = defineComponent({
    name: 'ComboboxContent',
    setup(_, { slots, attrs }) {
      return () => h('div', { ...attrs, 'data-role': 'content' }, slots.default?.())
    },
  })

  const ComboboxItem = defineComponent({
    name: 'ComboboxItem',
    props: {
      value: { type: String, required: true },
      textValue: { type: String, default: '' },
    },
    setup(props, { slots, attrs }) {
      const ctx = inject<ComboboxCtx>(COMBOBOX_KEY)
      return () => {
        captured.options.push({
          value: props.value,
          label: props.textValue,
          select: () => ctx?.select(props.value),
        })
        return h(
          'div',
          {
            ...attrs,
            'data-role': 'option',
            'data-value': props.value,
          },
          slots.default?.(),
        )
      }
    },
  })

  const ComboboxItemIndicator = defineComponent({
    name: 'ComboboxItemIndicator',
    setup(_, { slots, attrs }) {
      return () => h('span', attrs, slots.default?.())
    },
  })

  return {
    ComboboxAnchor,
    ComboboxContent,
    ComboboxInput,
    ComboboxItem,
    ComboboxItemIndicator,
    ComboboxPortal,
    ComboboxRoot,
    ComboboxTrigger,
  }
})

import RegionCombobox from './RegionCombobox.vue'

async function mountCombobox(initialProps: {
  id?: string
  modelValue: string
  disabled?: boolean
  error?: string
}) {
  resetCaptured()
  const model = ref(initialProps.modelValue)
  const emitted: string[] = []

  const app = createSSRApp({
    render: () =>
      h(RegionCombobox, {
        id: initialProps.id ?? 'pk-server-region',
        modelValue: model.value,
        disabled: initialProps.disabled,
        error: initialProps.error,
        'onUpdate:modelValue': (val: string) => {
          emitted.push(val)
          model.value = val
        },
      }),
  })

  await renderToString(app)
  const rawInstance = captured.instance
  if (!rawInstance) {
    throw new Error('Failed to capture RegionCombobox instance')
  }
  const instance: ComponentInternalInstance = rawInstance

  async function rerender(): Promise<string> {
    await nextTick()
    captured.options = []
    const ssrRender = (
      instance.type as {
        ssrRender?: (
          ctx: unknown,
          push: (chunk: string) => void,
          parent: ComponentInternalInstance,
          attrs?: Record<string, unknown>,
          props?: Record<string, unknown>,
          setup?: Record<string, unknown>,
        ) => void
      }
    ).ssrRender
    if (!ssrRender) {
      throw new Error('RegionCombobox ssrRender not found')
    }
    const chunks: string[] = []
    // 更新 props.modelValue 以便模板与 watcher 反映父组件同步后的值
    ;(instance.props as Record<string, unknown>).modelValue = model.value
    await nextTick()
    ssrRender(
      instance.proxy,
      (chunk) => chunks.push(chunk),
      instance,
      {},
      instance.props as Record<string, unknown>,
      (instance as unknown as { setupState: Record<string, unknown> }).setupState,
    )
    return chunks.join('')
  }

  return {
    model,
    emitted,
    rerender,
    getState: () => captured,
  }
}

describe('RegionCombobox', () => {
  test('输入“日本”后下拉项含日本、不含美国，选中后触发 update:modelValue 为 JP', async () => {
    const vm = await mountCombobox({ modelValue: '' })
    expect(vm.getState().inputValue).toBe('')

    vm.getState().onInput?.('日本')
    const html = await vm.rerender()

    expect(html).toContain('日本')
    expect(html).not.toContain('美国')
    expect(vm.getState().options.some((o) => o.value === 'JP')).toBe(true)
    expect(vm.getState().options.some((o) => o.value === 'US')).toBe(false)

    const jpOption = vm.getState().options.find((o) => o.value === 'JP')
    expect(jpOption).toBeDefined()
    jpOption!.select()
    await vm.rerender()

    expect(vm.emitted).toEqual(['JP'])
    expect(vm.getState().inputValue).toBe('日本')
  })

  test('失焦后输入框文字还原为所选地区名', async () => {
    const vm = await mountCombobox({ modelValue: 'JP' })
    expect(vm.getState().inputValue).toBe('日本')

    vm.getState().onInput?.('随便输入')
    await vm.rerender()
    expect(vm.getState().inputValue).toBe('随便输入')
    expect(vm.getState().options).toHaveLength(0)

    vm.getState().onBlur?.()
    await vm.rerender()
    expect(vm.getState().inputValue).toBe('日本')
    expect(vm.emitted).toEqual([])
  })

  test('disabled 时不可输入', async () => {
    const vm = await mountCombobox({ modelValue: 'JP', disabled: true })
    expect(vm.getState().inputDisabled).toBe(true)

    vm.getState().onInput?.('美国')
    await vm.rerender()
    expect(vm.getState().inputValue).toBe('日本')
  })
})
