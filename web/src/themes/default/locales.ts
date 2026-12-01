export type ThemeLocale = 'zh-CN' | 'en'

export interface DefaultThemeMessages {
  statusOnline: string
  statusOffline: string
  overviewTotal: string
  overviewOnline: string
  overviewOffline: string
  overviewNetwork: string
  overviewLabel: string
  netcardBlocked: string
  netcardDefaultCarriers: readonly [string, string, string]
  trafficTitle: string
  trafficUnlimited: string
  trafficNoData: string
  trafficUsedUp: string
  trafficRemaining: (amount: string) => string
  trafficUsed: (amount: string) => string
  trafficUsedOf: (used: string, quota: string) => string
  trafficDirection: Record<'in' | 'out' | 'both', string>
  trafficResetDay: (day: number) => string
  trafficExpiresOn: (date: string) => string
  trafficExpiredDays: (days: number) => string
  trafficExpiresToday: string
  trafficRemainingDays: (days: number) => string
  billingFree: string
  billingPayg: string
  billingPrice: (price: string) => string
  billingRemainingDays: (days: number) => string
  billingPermanent: string
  billingExpiredDays: (days: number) => string
  billingCalcError: string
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
    netcardBlocked: 'IP被墙',
    netcardDefaultCarriers: ['电信', '联通', '移动'],
    trafficTitle: '月流量',
    trafficUnlimited: '无限',
    trafficNoData: '暂无数据',
    trafficUsedUp: '流量用尽',
    trafficRemaining: (amount) => `剩余 ${amount}`,
    trafficUsed: (amount) => `已用 ${amount}`,
    trafficUsedOf: (used, quota) => `已用 ${used} / ${quota}`,
    trafficDirection: {
      in: '入站',
      out: '出站',
      both: '双向',
    },
    trafficResetDay: (day) => `${day}号重置`,
    trafficExpiresOn: (date) => `到期 ${date}`,
    trafficExpiredDays: (days) => `已过期 ${days} 天`,
    trafficExpiresToday: '今天到期',
    trafficRemainingDays: (days) => `剩余 ${days} 天`,
    billingFree: '免费',
    billingPayg: '按量计费',
    billingPrice: (price) => `价格: ${price}`,
    billingRemainingDays: (days) => `剩余天数: ${days} 天`,
    billingPermanent: '剩余天数: 永久',
    billingExpiredDays: (days) => `已过期: ${days} 天`,
    billingCalcError: '剩余天数: 计算错误',
  },
  en: {
    statusOnline: 'Online',
    statusOffline: 'Offline',
    overviewTotal: 'Total Servers',
    overviewOnline: 'Online Servers',
    overviewOffline: 'Offline Servers',
    overviewNetwork: 'Network',
    overviewLabel: 'Overview',
    netcardBlocked: 'IP Blocked',
    netcardDefaultCarriers: ['CT', 'CU', 'CM'],
    trafficTitle: 'Monthly Traffic',
    trafficUnlimited: 'Unlimited',
    trafficNoData: 'No data',
    trafficUsedUp: 'Data used up',
    trafficRemaining: (amount) => `Left ${amount}`,
    trafficUsed: (amount) => `Used ${amount}`,
    trafficUsedOf: (used, quota) => `Used ${used} / ${quota}`,
    trafficDirection: {
      in: 'Inbound',
      out: 'Outbound',
      both: 'Both',
    },
    trafficResetDay: (day) => `Reset ${day}`,
    trafficExpiresOn: (date) => `Expires ${date}`,
    trafficExpiredDays: (days) => `Expired ${days}d`,
    trafficExpiresToday: 'Expires today',
    trafficRemainingDays: (days) => `${days}d left`,
    billingFree: 'Free',
    billingPayg: 'Pay-as-you-go',
    billingPrice: (price) => `Price: ${price}`,
    billingRemainingDays: (days) => `Remaining: ${days}d`,
    billingPermanent: 'Remaining: Permanent',
    billingExpiredDays: (days) => `Expired: ${days}d`,
    billingCalcError: 'Remaining: Calc error',
  },
}

export function getThemeMessages(locale: ThemeLocale): DefaultThemeMessages {
  return MESSAGES[locale]
}
