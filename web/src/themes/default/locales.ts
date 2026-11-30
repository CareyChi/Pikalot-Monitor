export type ThemeLocale = 'zh-CN' | 'en'

export interface DefaultThemeMessages {
  statusOnline: string
  statusOffline: string
  overviewTotal: string
  overviewOnline: string
  overviewOffline: string
  overviewNetwork: string
  overviewLabel: string
}

const MESSAGES: Record<ThemeLocale, DefaultThemeMessages> = {
  'zh-CN': {
    statusOnline: '在线',
    statusOffline: '离线',
    overviewTotal: '服务器总数',
    overviewOnline: '在线服务器',
    overviewOffline: '离线服务器',
    overviewNetwork: '网络',
    overviewLabel: '概览',
  },
  en: {
    statusOnline: 'Online',
    statusOffline: 'Offline',
    overviewTotal: 'Total Servers',
    overviewOnline: 'Online Servers',
    overviewOffline: 'Offline Servers',
    overviewNetwork: 'Network',
    overviewLabel: 'Overview',
  },
}

export function getThemeMessages(locale: ThemeLocale): DefaultThemeMessages {
  return MESSAGES[locale]
}
