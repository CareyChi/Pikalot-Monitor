export interface AdminNavItem {
  name: string
  to: string
  labelKey: string
  children?: AdminNavItem[]
}

export type AdminSection = 'general' | 'system'

export const ADMIN_DEFAULT_GENERAL_PATH = '/admin/servers'
export const ADMIN_DEFAULT_SYSTEM_PATH = '/admin/settings'

/**
 * 常规导航项（docs/ui.md §4.1）；抽屉菜单与顶栏常规导航同源。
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

/** 判断路径是否属于系统设置分段（/admin/settings 及其任意子路由） */
export function isAdminSystemPath(path: string): boolean {
  const normalized = path.split(/[?#]/, 1)[0] ?? ''
  return normalized === ADMIN_DEFAULT_SYSTEM_PATH || normalized.startsWith(`${ADMIN_DEFAULT_SYSTEM_PATH}/`)
}

/** 根据当前路径返回所属后台分段 */
export function resolveAdminSection(path: string): AdminSection {
  return isAdminSystemPath(path) ? 'system' : 'general'
}

/** 判断路径是否为有效的后台常规页路由（匹配常规导航项或其子项） */
export function isValidAdminGeneralPath(path: string): boolean {
  const normalized = path.split(/[?#]/, 1)[0] ?? ''
  if (!normalized || isAdminSystemPath(normalized)) return false
  return getAdminNavItems().some((item) => {
    if (item.children) {
      return item.children.some((child) => normalized === child.to || normalized.startsWith(`${child.to}/`))
    }
    return normalized === item.to || normalized.startsWith(`${item.to}/`)
  })
}

/** 解析切回常规分段时的目标路径：优先返回本次记录的最近有效常规页，否则回到默认服务器页 */
export function resolveGeneralReturnPath(lastGeneralPath: string | null | undefined): string {
  if (lastGeneralPath && isValidAdminGeneralPath(lastGeneralPath)) {
    return lastGeneralPath
  }
  return ADMIN_DEFAULT_GENERAL_PATH
}
