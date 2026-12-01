import { defineLocaleMessages } from '../types'

export default defineLocaleMessages('public', {
  'zh-CN': {
    siteName: 'Pikalot Monitor',
    header: {
      login: '登录',
      admin: '管理后台',
      online: '在线',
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
      emptySearch: '未找到匹配的节点',
      nodeListLabel: '节点列表',
      allRegions: '全部',
      regionTabsLabel: '按国家或地区筛选',
      searchPlaceholder: '搜索节点',
      searchInputLabel: '搜索节点',
      searchButton: '搜索',
      searchClear: '清空搜索',
    },
    themeError: {
      title: '主题加载失败',
      detailLabel: '错误详情',
    },
  },
  en: {
    siteName: 'Pikalot Monitor',
    header: {
      login: 'Sign in',
      admin: 'Admin',
      online: 'Online',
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
      emptySearch: 'No matching nodes',
      nodeListLabel: 'Node list',
      allRegions: 'All',
      regionTabsLabel: 'Filter by region',
      searchPlaceholder: 'Search nodes',
      searchInputLabel: 'Search nodes',
      searchButton: 'Search',
      searchClear: 'Clear search',
    },
    themeError: {
      title: 'Failed to load theme',
      detailLabel: 'Error details',
    },
  },
})
