import { defineLocaleMessages } from '../types'

export default defineLocaleMessages('nat', {
  'zh-CN': {
    title: '内网穿透', create: '创建内网穿透配置', edit: '编辑内网穿透配置', delete: '删除内网穿透配置',
    fields: { name: '名称', server: '服务器 ID', localAddress: '本地服务', domain: '绑定域名', enabled: '启用' },
    validation: { name: '请输入名称', server: '请输入有效的服务器 ID', localAddress: '请输入地址和有效端口，IPv6 使用 [地址]:端口', domain: '请输入主机名，不含协议、端口或路径，且不能为 IP 或 localhost' },
  },
  en: {
    title: 'Reverse proxy', create: 'Create reverse proxy rule', edit: 'Edit reverse proxy rule', delete: 'Delete reverse proxy rules',
    fields: { name: 'Name', server: 'Server ID', localAddress: 'Local service', domain: 'Domain', enabled: 'Enabled' },
    validation: { name: 'Enter a name', server: 'Enter a valid server ID', localAddress: 'Enter an address and valid port; use [address]:port for IPv6', domain: 'Enter a hostname without a scheme, port, or path; IP addresses and localhost are not allowed' },
  },
})
