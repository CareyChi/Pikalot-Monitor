import '../ui/tokens.css'
import '../ui/base.css'
import { installOverlayScrollbars } from '../ui/overlayScrollbars'
import { createApp } from 'vue'
import { createPinia } from 'pinia'
import { i18n } from '../i18n'
import { createAppRouter, useSessionStore } from '../shared'
import App from './App.vue'

const app = createApp(App)
const pinia = createPinia()
app.use(pinia)
app.use(i18n)

const session = useSessionStore(pinia)
const router = createAppRouter({
  getSession: () => session,
})

session.configure({
  getUnauthorizedScope: () =>
    router.currentRoute.value.meta.area === 'admin' && router.currentRoute.value.name !== 'login'
      ? 'admin'
      : 'public',
  onAdminUnauthorized: async () => {
    const current = router.currentRoute.value
    if (current.name === 'login') return
    await router.push({
      name: 'login',
      query: current.fullPath ? { redirect: current.fullPath } : undefined,
    })
  },
})

app.use(router)

// 启动时读取当前会话（API10）
void session.ensureInitialized().catch((error: unknown) => {
  console.error(error)
})

app.mount('#app')
installOverlayScrollbars()
