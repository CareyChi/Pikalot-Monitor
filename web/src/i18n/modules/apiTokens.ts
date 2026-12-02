import { defineLocaleMessages } from '../types'

export default defineLocaleMessages('apiTokens', {
  'zh-CN': {
    title: 'API 令牌', create: '创建 API 令牌', created: 'API 令牌已创建',
    fields: { name: '名称', scopes: '权限', servers: '限定服务器 ID（可选，逗号分隔）', days: '有效天数（0 表示永不过期）' },
    servers: '服务器', expiresAt: '过期时间', lastUsedAt: '最近使用',
    allServers: '全部', neverExpires: '永不过期', neverUsed: '从未使用',
    cancel: '取消', revoke: '吊销', revokeName: '吊销 {name}', revokeTitle: '吊销 API 令牌',
    revokeConfirm: '确认吊销“{name}”？该令牌将立即失效。', revoked: '令牌已吊销',
    once: '明文令牌只显示一次，请立即保存。', token: '令牌', copy: '复制令牌', copied: '已复制', copyFailed: '复制失败，请手动复制令牌',
    validation: { name: '请输入名称，最长 128 字节', scopes: '请选择 1–32 项有效权限', servers: '请输入不超过 1000 个有效服务器 ID，以英文逗号分隔', expiry: '请输入 0–3650 的整数' },
  },
  en: {
    title: 'API tokens', create: 'Create API token', created: 'API token created',
    fields: { name: 'Name', scopes: 'Permissions', servers: 'Server IDs (optional, comma-separated)', days: 'Valid days (0 means never expires)' },
    servers: 'Servers', expiresAt: 'Expires at', lastUsedAt: 'Last used',
    allServers: 'All', neverExpires: 'Never expires', neverUsed: 'Never used',
    cancel: 'Cancel', revoke: 'Revoke', revokeName: 'Revoke {name}', revokeTitle: 'Revoke API token',
    revokeConfirm: 'Revoke “{name}”? The token will stop working immediately.', revoked: 'Token revoked',
    once: 'This token is shown only once. Save it now.', token: 'Token', copy: 'Copy token', copied: 'Copied', copyFailed: 'Copy failed. Copy the token manually',
    validation: { name: 'Enter a name of at most 128 bytes', scopes: 'Select 1–32 valid permissions', servers: 'Enter up to 1,000 valid server IDs, separated by commas', expiry: 'Enter an integer from 0 to 3650' },
  },
})
