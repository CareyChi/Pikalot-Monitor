import { defineLocaleMessages } from '../types'

export default defineLocaleMessages('ddns', {
  'zh-CN': {
    title: '动态域名解析', create: '创建 DDNS', edit: '编辑 DDNS', delete: '删除 DDNS',
    secretSaved: '已保存，留空保留',
    fields: { name: '名称', provider: '提供商', domains: '域名（以英文逗号分隔）', accessId: '凭据 1', accessSecret: '凭据 2', maxRetries: '最大尝试次数（含首次）', webhookUrl: 'Webhook URL', webhookMethod: 'Webhook 请求方式', webhookContentType: 'Webhook 请求类型', webhookHeaders: 'Webhook 请求头', webhookBody: 'Webhook 请求体', enableIpv4: '启用 IPv4', enableIpv6: '启用 IPv6' },
    columns: { ipv4: 'IPv4', ipv6: 'IPv6', domains: '域名' },
    validation: { name: '请输入名称', domains: '请输入域名，以英文逗号分隔且不包含空项', retries: '请输入不小于 1 的整数', accessId: '请输入 SecretId', accessSecret: '请输入所选提供商的密钥或令牌', url: '请输入 HTTP 或 HTTPS 地址' },
  },
  en: {
    title: 'Dynamic DNS', create: 'Create DDNS', edit: 'Edit DDNS', delete: 'Delete DDNS',
    secretSaved: 'Saved; leave blank to keep',
    fields: { name: 'Name', provider: 'Provider', domains: 'Domains (comma-separated)', accessId: 'Credential 1', accessSecret: 'Credential 2', maxRetries: 'Maximum attempts (including the first)', webhookUrl: 'Webhook URL', webhookMethod: 'Webhook method', webhookContentType: 'Webhook content type', webhookHeaders: 'Webhook headers', webhookBody: 'Webhook body', enableIpv4: 'Enable IPv4', enableIpv6: 'Enable IPv6' },
    columns: { ipv4: 'IPv4', ipv6: 'IPv6', domains: 'Domains' },
    validation: { name: 'Enter a name', domains: 'Enter comma-separated domains without empty entries', retries: 'Enter an integer of at least 1', accessId: 'Enter the SecretId', accessSecret: 'Enter the selected provider’s key or token', url: 'Enter an HTTP or HTTPS URL' },
  },
})
