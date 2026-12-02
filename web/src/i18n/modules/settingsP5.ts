import { defineLocaleMessages } from '../types'

export default defineLocaleMessages('settingsP5', {
  'zh-CN': {
    ipNotify: 'IP 变更通知',
    fields: { callbackHost: '面板 OAuth2 回调域名（可含端口）', reservedHosts: '保留 Host（以英文逗号分隔）', dnsServers: 'DDNS 自定义公共 DNS 服务器（以英文逗号分隔）', cover: '覆盖范围', servers: '特定服务器（以英文逗号分隔）', group: '通知组', enabled: '启用', showFullIp: '在通知消息中显示完整的 IP 地址', mcpEnabled: '启用 MCP 接入' },
    covers: { include: '仅特定服务器', exclude: '排除特定服务器' },
    mcpHint: '默认关闭。启用前请确认 API 令牌的权限范围与节点限制。',
    validation: { callbackHost: '请输入主机名或主机名:端口，不含协议或路径', reservedHosts: '请输入以英文逗号分隔的主机名，不含 IP、协议、端口或路径', dnsServers: '请输入 IP 或 IP:端口，IPv6 带端口时使用 [IP]:端口', serverIds: '请输入以英文逗号分隔的有效服务器 ID' },
  },
  en: {
    ipNotify: 'IP change notifications',
    fields: { callbackHost: 'Panel OAuth2 callback hostname (optional port)', reservedHosts: 'Reserved hosts (comma-separated)', dnsServers: 'Custom public DNS servers for DDNS (comma-separated)', cover: 'Scope', servers: 'Specific servers (comma-separated)', group: 'Notification group', enabled: 'Enabled', showFullIp: 'Show full IP addresses in notifications', mcpEnabled: 'Enable MCP access' },
    covers: { include: 'Only specific servers', exclude: 'Except specific servers' },
    mcpHint: 'Disabled by default. Check API token permissions and server limits before enabling.',
    validation: { callbackHost: 'Enter a hostname or hostname:port without a scheme or path', reservedHosts: 'Enter comma-separated hostnames without IP addresses, schemes, ports, or paths', dnsServers: 'Enter IP addresses or IP:port; use [IP]:port for IPv6 with a port', serverIds: 'Enter valid server IDs separated by commas' },
  },
})
