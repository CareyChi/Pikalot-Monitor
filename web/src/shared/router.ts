import {
  createRouter,
  createWebHistory,
  type Router,
  type RouterHistory,
  type RouteRecordRaw,
} from 'vue-router'
import { adminRoutes } from '../admin/routes'
import { publicRoutes } from '../public/routes'
import type { SessionStore } from './session'

export type RouteArea = 'public' | 'admin'
export type RouteAccess = 'guest' | 'authenticated' | 'admin'

declare module 'vue-router' {
  interface RouteMeta {
    area?: RouteArea
    access?: RouteAccess
  }
}

export interface CreateAppRouterOptions {
  history?: RouterHistory
  getSession: () => Pick<SessionStore, 'ensureInitialized' | 'isAuthenticated' | 'isAdmin'>
}

/** 校验登录回跳地址，只允许站内相对路径 */
export function resolveSafeRedirect(raw: unknown, fallback = '/admin/servers'): string {
  const value = Array.isArray(raw) ? raw[0] : raw
  if (typeof value !== 'string') return fallback
  if (!value.startsWith('/') || value.startsWith('//')) return fallback
  return value
}

export const appRoutes: RouteRecordRaw[] = [
  ...publicRoutes,
  ...adminRoutes,
  {
    path: '/:pathMatch(.*)*',
    redirect: '/',
  },
]

export function createAppRouter(options: CreateAppRouterOptions): Router {
  const router = createRouter({
    history: options.history ?? createWebHistory(),
    routes: appRoutes,
  })

  router.beforeEach(async (to) => {
    const access: RouteAccess = to.meta.access ?? 'guest'
    if (access === 'guest') {
      return true
    }

    const session = options.getSession()
    await session.ensureInitialized()

    if (!session.isAuthenticated) {
      return {
        name: 'login',
        query: { redirect: to.fullPath },
      }
    }

    if (access === 'admin' && !session.isAdmin) {
      return { name: 'admin-servers' }
    }

    return true
  })

  return router
}
