import { defineLocaleMessages } from '../types'

export default defineLocaleMessages('profile', {
  'zh-CN': {
    ipLabel: 'IP: {ip}',
    editButton: '更新个人资料',
    serverCountTitle: '服务器数',
    oauthBindingsTitle: '第三方绑定',
    noBindings: '—',
    loadFailed: '加载个人信息失败',
    retry: '重试',
    dialog: {
      title: '更新个人资料',
      username: '新用户名',
      oldPassword: '原始密码',
      newPassword: '新密码',
      rejectPassword: '禁止密码登录',
      close: '关闭',
      submit: '提交',
      submitting: '提交中...',
    },
  },
  en: {
    ipLabel: 'IP: {ip}',
    editButton: 'Update Profile',
    serverCountTitle: 'Servers',
    oauthBindingsTitle: 'OAuth Bindings',
    noBindings: '—',
    loadFailed: 'Failed to load profile',
    retry: 'Retry',
    dialog: {
      title: 'Update Profile',
      username: 'New Username',
      oldPassword: 'Old Password',
      newPassword: 'New Password',
      rejectPassword: 'Disable password login',
      close: 'Close',
      submit: 'Submit',
      submitting: 'Submitting...',
    },
  },
})
