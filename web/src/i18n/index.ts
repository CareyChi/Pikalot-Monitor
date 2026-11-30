import { computed, type Ref } from 'vue'
import { createI18n } from 'vue-i18n'
import type { Locale, LocaleMessageModule, LocaleMessages } from './types'

export { defineLocaleMessages } from './types'
export type { Locale, LocaleMessageModule, LocaleMessages, LocaleMessageTree } from './types'

const storageKey = 'language'
const registeredNamespaces = new Set<string>(['language', 'common'])

const baseMessages: LocaleMessages = {
  'zh-CN': {
    language: { 'zh-CN': '简体中文', en: '英文' },
    common: { close: '关闭' },
  },
  en: {
    language: { 'zh-CN': 'Simplified Chinese', en: 'English' },
    common: { close: 'Close' },
  },
}

export const i18n = createI18n({
  legacy: false,
  locale: 'zh-CN',
  fallbackLocale: 'zh-CN',
  messages: baseMessages,
})

export const locale: Readonly<Ref<Locale>> = computed(() => i18n.global.locale.value as Locale)

/** 注册独立命名空间的文案模块；重复注册同名命名空间时抛错 */
export function registerLocaleMessages(namespace: string, messages: LocaleMessages): void {
  const key = namespace.trim()
  if (!key) {
    throw new Error('文案命名空间不能为空')
  }
  if (registeredNamespaces.has(key)) {
    throw new Error(`文案命名空间已存在: ${key}`)
  }
  registeredNamespaces.add(key)
  i18n.global.mergeLocaleMessage('zh-CN', { [key]: messages['zh-CN'] })
  i18n.global.mergeLocaleMessage('en', { [key]: messages.en })
}

export function registerMessageModule(mod: LocaleMessageModule): void {
  registerLocaleMessages(mod.namespace, mod.messages)
}

function syncDocumentLang(value: Locale): void {
  if (typeof document !== 'undefined' && document.documentElement) {
    document.documentElement.lang = value
  }
}

export function setSiteLocale(siteLocale: Locale): void {
  const saved = localStorage.getItem(storageKey)
  const resolved: Locale = saved === 'zh-CN' || saved === 'en' ? saved : siteLocale
  i18n.global.locale.value = resolved
  syncDocumentLang(resolved)
}

export function setLocale(value: Locale): void {
  localStorage.setItem(storageKey, value)
  i18n.global.locale.value = value
  syncDocumentLang(value)
}

export function translate(key: string): string {
  return i18n.global.t(key)
}

// 自动加载 web/src/i18n/modules/*.ts 中的各功能文案模块，后续页面任务无需修改本文件
const discoveredModules = import.meta.glob<{ default?: LocaleMessageModule }>('./modules/*.ts', {
  eager: true,
})
for (const mod of Object.values(discoveredModules)) {
  if (mod.default) {
    registerMessageModule(mod.default)
  }
}
