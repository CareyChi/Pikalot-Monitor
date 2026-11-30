import type { RouteRecordRaw } from 'vue-router'
import AdminLayout from './AdminLayout.vue'
import LoginPage from './pages/LoginPage.vue'
import ProfilePage from './pages/ProfilePage.vue'
import ServersPage from './pages/ServersPage.vue'
import SettingsPage from './pages/SettingsPage.vue'

/** 后台 P1 路由；后续页面任务直接填充对应页面组件与 AdminLayout */
export const adminRoutes: RouteRecordRaw[] = [
  {
    path: '/login',
    name: 'login',
    component: LoginPage,
    meta: { area: 'admin', access: 'guest' },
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
        path: 'profile',
        name: 'admin-profile',
        component: ProfilePage,
        meta: { area: 'admin', access: 'authenticated' },
      },
      {
        path: 'settings',
        name: 'admin-settings',
        component: SettingsPage,
        meta: { area: 'admin', access: 'admin' },
      },
    ],
  },
]
