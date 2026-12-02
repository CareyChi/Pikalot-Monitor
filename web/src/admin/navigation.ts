import type { DropdownMenuItem } from '../ui'

export interface AdminNavItem {
  name: string
  to: string
  labelKey: string
  children?: AdminNavItem[]
}

/**
 * 导航行不含系统设置（仅在用户菜单中，docs/ui.md §4.1）；抽屉菜单与导航行同源。
 */
export function getAdminNavItems(): AdminNavItem[] {
  return [
    {
      name: 'admin-servers',
      to: '/admin/servers',
      labelKey: 'admin.nav.servers',
    },
    {
      name: 'admin-services',
      to: '/admin/services',
      labelKey: 'admin.nav.services',
    },
    {
      name: 'admin-tasks',
      to: '/admin/tasks',
      labelKey: 'admin.nav.tasks',
    },
    {
      name: 'admin-notifications',
      to: '/admin/notifications',
      labelKey: 'admin.nav.notifications',
      children: [
        {
          name: 'admin-notifications',
          to: '/admin/notifications',
          labelKey: 'admin.nav.notifications',
        },
        {
          name: 'admin-alert-rules',
          to: '/admin/alert-rules',
          labelKey: 'admin.nav.alertRules',
        },
      ],
    },
    {
      name: 'admin-ddns',
      to: '/admin/ddns',
      labelKey: 'admin.nav.ddns',
    },
    {
      name: 'admin-nat',
      to: '/admin/nat',
      labelKey: 'admin.nav.nat',
    },
    {
      name: 'admin-groups',
      to: '/admin/groups',
      labelKey: 'admin.nav.groups',
    },
  ]
}

export type SettingsTabKey =
  | 'system'
  | 'traffic'
  | 'netcard'
  | 'themes'
  | 'online-users'
  | 'waf'
  | 'api-tokens'

export interface SettingsTabItem {
  value: SettingsTabKey
  to: string
  labelKey: string
}

/**
 * 返回已实现的系统设置分段标签（按 docs/ui.md §4.3 顺序）。
 * 仅管理员可见；尚未到里程碑或未实现的分段不列出。
 */
export function getSettingsTabItems(): SettingsTabItem[] {
  return [
    {
      value: 'system',
      to: '/admin/settings',
      labelKey: 'settings.tabs.system',
    },
    {
      value: 'traffic',
      to: '/admin/settings/traffic',
      labelKey: 'settings.tabs.traffic',
    },
    {
      value: 'netcard',
      to: '/admin/settings/netcard',
      labelKey: 'settings.tabs.netcard',
    },
    {
      value: 'themes',
      to: '/admin/settings/themes',
      labelKey: 'settings.tabs.themes',
    },
    {
      value: 'online-users',
      to: '/admin/settings/online-users',
      labelKey: 'settings.tabs.onlineUsers',
    },
    {
      value: 'waf',
      to: '/admin/settings/waf',
      labelKey: 'settings.tabs.waf',
    },
    {
      value: 'api-tokens',
      to: '/admin/settings/api-tokens',
      labelKey: 'admin.nav.apiTokens',
    },
  ]
}

export type AdminUserMenuAction = 'profile' | 'settings' | 'logout'

/**
 * 返回用户菜单项：顶部显示用户名（不可点击）、个人信息、系统设置、登出。
 */
export function getAdminUserMenuItems(
  options: {
    username: string
    t: (key: string) => string
  },
): DropdownMenuItem[] {
  return [
    {
      key: 'username',
      label: options.username,
      disabled: true,
    },
    {
      key: 'profile',
      label: options.t('admin.nav.profile'),
    },
    {
      key: 'settings',
      label: options.t('admin.nav.settings'),
    },
    {
      key: 'logout',
      label: options.t('admin.nav.logout'),
    },
  ]
}
