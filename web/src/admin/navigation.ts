import type { DropdownMenuItem } from '../ui'

export interface AdminNavItem {
  name: string
  to: string
  labelKey: string
}

/**
 * 返回本批（P1）已注册的后台主导航项。
 * 导航行不含系统设置（仅在用户菜单中，docs/ui.md §4.1）；抽屉菜单与导航行同源。
 */
export function getAdminNavItems(): AdminNavItem[] {
  return [
    {
      name: 'admin-servers',
      to: '/admin/servers',
      labelKey: 'admin.nav.servers',
    },
  ]
}

export type AdminUserMenuAction = 'profile' | 'settings' | 'logout'

/**
 * 返回用户菜单项：顶部显示用户名（不可点击）、个人信息、系统设置（仅管理员）、登出。
 */
export function getAdminUserMenuItems(
  options: {
    username: string
    isAdmin: boolean
    t: (key: string) => string
  },
): DropdownMenuItem[] {
  const items: DropdownMenuItem[] = [
    {
      key: 'username',
      label: options.username,
      disabled: true,
    },
    {
      key: 'profile',
      label: options.t('admin.nav.profile'),
    },
  ]

  if (options.isAdmin) {
    items.push({
      key: 'settings',
      label: options.t('admin.nav.settings'),
    })
  }

  items.push({
    key: 'logout',
    label: options.t('admin.nav.logout'),
  })

  return items
}
