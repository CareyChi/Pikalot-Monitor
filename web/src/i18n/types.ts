export type Locale = 'zh-CN' | 'en'
export type LocaleMessageValue = string | { [key: string]: LocaleMessageValue }
export type LocaleMessageTree = { [key: string]: LocaleMessageValue }
export type LocaleMessages = Record<Locale, LocaleMessageTree>

export interface LocaleMessageModule {
  readonly namespace: string
  readonly messages: LocaleMessages
}

/** 定义页面或功能模块的独立文案，供自动加载或显式注册使用 */
export function defineLocaleMessages(namespace: string, messages: LocaleMessages): LocaleMessageModule {
  return { namespace, messages }
}
