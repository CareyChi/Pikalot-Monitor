import { defineLocaleMessages } from '../types'

export default defineLocaleMessages('oauth', {
  'zh-CN': {
    loginProvider: '使用 {provider} 登录', bindProvider: '绑定 {provider}', unbindProvider: '解绑 {provider}', unbind: '解绑',
    errors: { invalid_state: '认证状态无效或已过期，请重新发起认证', not_bound: '该第三方账号未绑定管理员', exchange_failed: '第三方认证失败，请重试', already_bound: '该第三方账号或提供方已经绑定', unknown: '第三方认证失败，请重新发起认证', lastBinding: '密码登录已禁用，无法解除最后一个第三方绑定' },
  },
  en: {
    loginProvider: 'Sign in with {provider}', bindProvider: 'Bind {provider}', unbindProvider: 'Unbind {provider}', unbind: 'Unbind',
    errors: { invalid_state: 'The authentication state is invalid or expired. Start again', not_bound: 'This external account is not bound to the administrator', exchange_failed: 'External authentication failed. Try again', already_bound: 'This external account or provider is already bound', unknown: 'External authentication failed. Start again', lastBinding: 'Password login is disabled. The last external binding cannot be removed' },
  },
})
