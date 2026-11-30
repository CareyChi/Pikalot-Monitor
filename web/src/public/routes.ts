import type { RouteRecordRaw } from 'vue-router'
import PublicLayout from './PublicLayout.vue'
import HomePage from './pages/HomePage.vue'
import NodeDetailPage from './pages/NodeDetailPage.vue'

/** 前台 P1 路由；后续页面任务直接填充对应页面组件与 PublicLayout */
export const publicRoutes: RouteRecordRaw[] = [
  {
    path: '/',
    component: PublicLayout,
    meta: { area: 'public', access: 'guest' },
    children: [
      {
        path: '',
        name: 'home',
        component: HomePage,
        meta: { area: 'public', access: 'guest' },
      },
      {
        path: 'node/:id',
        name: 'node-detail',
        component: NodeDetailPage,
        meta: { area: 'public', access: 'guest' },
      },
    ],
  },
]
