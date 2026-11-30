import { defineLocaleMessages } from '../types'

export default defineLocaleMessages('public', {
  'zh-CN': {
    siteName: 'Pikalot Monitor',
    header: {
      login: '登录',
      admin: '管理后台',
      language: '切换语言',
      theme: {
        toggle: '切换明暗主题',
        light: '亮色',
        dark: '暗色',
        system: '跟随系统',
      },
    },
    home: {
      loading: '加载中...',
      loadError: '数据加载失败，正在重试',
      empty: '暂无节点',
      emptyOnline: '暂无在线节点',
      emptyOffline: '暂无离线节点',
      nodeListLabel: '节点列表',
    },
  },
  en: {
    siteName: 'Pikalot Monitor',
    header: {
      login: 'Sign in',
      admin: 'Admin',
      language: 'Switch language',
      theme: {
        toggle: 'Toggle theme',
        light: 'Light',
        dark: 'Dark',
        system: 'System',
      },
    },
    home: {
      loading: 'Loading...',
      loadError: 'Failed to load data, retrying...',
      empty: 'No nodes',
      emptyOnline: 'No online nodes',
      emptyOffline: 'No offline nodes',
      nodeListLabel: 'Node list',
    },
  },
})
