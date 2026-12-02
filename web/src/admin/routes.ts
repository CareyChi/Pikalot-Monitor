import type { RouteRecordRaw } from 'vue-router'
import AdminLayout from './AdminLayout.vue'
import AlertRulesPage from './pages/AlertRulesPage.vue'
import ApiTokensPage from './pages/ApiTokensPage.vue'
import DdnsPage from './pages/DdnsPage.vue'
import LoginPage from './pages/LoginPage.vue'
import NatPage from './pages/NatPage.vue'
import NetcardSettingsPage from './pages/NetcardSettingsPage.vue'
import NotificationGroupsPage from './pages/NotificationGroupsPage.vue'
import NotificationsPage from './pages/NotificationsPage.vue'
import OnlineUsersPage from './pages/OnlineUsersPage.vue'
import ProfilePage from './pages/ProfilePage.vue'
import ServersPage from './pages/ServersPage.vue'
import ServicesPage from './pages/ServicesPage.vue'
import SettingsPage from './pages/SettingsPage.vue'
import TasksPage from './pages/TasksPage.vue'
import TerminalPage from './pages/TerminalPage.vue'
import ThemeSettingsPage from './pages/ThemeSettingsPage.vue'
import ThemesPage from './pages/ThemesPage.vue'
import TrafficSettingsPage from './pages/TrafficSettingsPage.vue'
import WafPage from './pages/WafPage.vue'

export const adminRoutes: RouteRecordRaw[] = [
  {
    path: '/login',
    name: 'login',
    component: LoginPage,
    meta: { area: 'admin', access: 'guest' },
  },
  {
    path: '/admin/terminal/:serverId',
    name: 'admin-terminal',
    component: TerminalPage,
    meta: { area: 'admin', access: 'authenticated' },
  },
  {
    path: '/admin',
    component: AdminLayout,
    redirect: { name: 'admin-servers' },
    meta: { area: 'admin', access: 'authenticated' },
    children: [
      {
        path: 'servers',
        name: 'admin-servers',
        component: ServersPage,
        meta: { area: 'admin', access: 'authenticated' },
      },
      {
        path: 'services',
        name: 'admin-services',
        component: ServicesPage,
        meta: { area: 'admin', access: 'authenticated' },
      },
      {
        path: 'tasks',
        name: 'admin-tasks',
        component: TasksPage,
        meta: { area: 'admin', access: 'authenticated' },
      },
      {
        path: 'notifications',
        name: 'admin-notifications',
        component: NotificationsPage,
        meta: { area: 'admin', access: 'authenticated' },
      },
      {
        path: 'alert-rules',
        name: 'admin-alert-rules',
        component: AlertRulesPage,
        meta: { area: 'admin', access: 'authenticated' },
      },
      {
        path: 'ddns',
        name: 'admin-ddns',
        component: DdnsPage,
        meta: { area: 'admin', access: 'authenticated' },
      },
      {
        path: 'nat',
        name: 'admin-nat',
        component: NatPage,
        meta: { area: 'admin', access: 'authenticated' },
      },
      {
        path: 'groups',
        name: 'admin-groups',
        component: NotificationGroupsPage,
        meta: { area: 'admin', access: 'authenticated' },
      },
      {
        path: 'profile',
        name: 'admin-profile',
        component: ProfilePage,
        meta: { area: 'admin', access: 'authenticated' },
      },
      {
        path: 'settings',
        name: 'admin-settings',
        component: SettingsPage,
        meta: { area: 'admin', access: 'authenticated' },
      },
      {
        path: 'settings/traffic',
        name: 'admin-settings-traffic',
        component: TrafficSettingsPage,
        meta: { area: 'admin', access: 'authenticated' },
      },
      {
        path: 'settings/netcard',
        name: 'admin-settings-netcard',
        component: NetcardSettingsPage,
        meta: { area: 'admin', access: 'authenticated' },
      },
      {
        path: 'settings/themes',
        name: 'admin-settings-themes',
        component: ThemesPage,
        meta: { area: 'admin', access: 'authenticated' },
      },
      {
        path: 'settings/themes/:id',
        name: 'admin-settings-theme-detail',
        component: ThemeSettingsPage,
        meta: { area: 'admin', access: 'authenticated' },
      },
      {
        path: 'settings/online-users',
        name: 'admin-settings-online-users',
        component: OnlineUsersPage,
        meta: { area: 'admin', access: 'authenticated' },
      },
      {
        path: 'settings/waf',
        name: 'admin-settings-waf',
        component: WafPage,
        meta: { area: 'admin', access: 'authenticated' },
      },
      {
        path: 'settings/api-tokens',
        name: 'admin-settings-api-tokens',
        component: ApiTokensPage,
        meta: { area: 'admin', access: 'authenticated' },
      },
    ],
  },
]
