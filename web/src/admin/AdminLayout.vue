<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { RouterLink, RouterView, useRoute, useRouter } from 'vue-router'
import { ChevronDown, Menu, X } from '@lucide/vue'
import { useSessionStore } from '../shared'
import { PkButton, PkDropdownMenu } from '../ui'
import { formatApiError } from './errors'
import AdminBrand from './components/AdminBrand.vue'
import AdminThemeToggle from './components/AdminThemeToggle.vue'
import { useAdminClock } from './clock'
import { fetchAdminMeta, injectDashboardCustomCode } from './dashboardCustomCode'
import { useAdminHttp } from './http'
import {
  ADMIN_DEFAULT_SYSTEM_PATH,
  getAdminNavItems,
  getSettingsTabItems,
  isValidAdminGeneralPath,
  resolveAdminSection,
  resolveGeneralReturnPath,
  type AdminNavItem,
  type AdminSection,
} from './navigation'

const { t } = useI18n()
const route = useRoute()
const router = useRouter()
const session = useSessionStore()
const adminHttp = useAdminHttp()
const currentTime = useAdminClock()

const drawerOpen = ref(false)
const loggingOut = ref(false)
const logoutError = ref('')
const panelVersion = ref<string | null>(null)
let metaAbortController: AbortController | null = null

const username = computed(() => session.user?.username ?? '')
const navItems = computed(() => getAdminNavItems())
const settingsTabItems = computed(() => getSettingsTabItems())
const activeSection = computed<AdminSection>(() => resolveAdminSection(route.path))
const lastGeneralPath = ref<string | null>(
  isValidAdminGeneralPath(route.fullPath) ? route.fullPath : null,
)

function isNavActive(to: string): boolean {
  return route.path === to || route.path.startsWith(`${to}/`)
}

function isSettingsTabActive(to: string): boolean {
  if (to === ADMIN_DEFAULT_SYSTEM_PATH) {
    return route.path === ADMIN_DEFAULT_SYSTEM_PATH
  }
  return route.path === to || route.path.startsWith(`${to}/`)
}

function isNavItemActive(item: AdminNavItem): boolean {
  return item.children ? item.children.some((child) => isNavActive(child.to)) : isNavActive(item.to)
}

function navMenuItems(children: AdminNavItem[]) {
  return children.map((child) => ({ key: child.to, label: t(child.labelKey) }))
}

function onNavSelect(path: string): void {
  closeDrawer()
  void router.push(path)
}

async function switchSection(section: AdminSection): Promise<void> {
  if (section === activeSection.value) return
  if (section === 'system') {
    await router.push(ADMIN_DEFAULT_SYSTEM_PATH)
    return
  }
  await router.push(resolveGeneralReturnPath(lastGeneralPath.value))
}

function onSectionKeydown(event: KeyboardEvent, current: AdminSection): void {
  if (event.key === 'ArrowRight' || event.key === 'ArrowLeft') {
    event.preventDefault()
    const next: AdminSection = current === 'general' ? 'system' : 'general'
    void switchSection(next)
  } else if (event.key === 'Home') {
    event.preventDefault()
    void switchSection('general')
  } else if (event.key === 'End') {
    event.preventDefault()
    void switchSection('system')
  }
}

function closeDrawer() {
  drawerOpen.value = false
}

function toggleDrawer() {
  drawerOpen.value = !drawerOpen.value
}

async function handleLogout() {
  if (loggingOut.value) return
  loggingOut.value = true
  logoutError.value = ''
  try {
    await session.logout()
    await router.replace({ name: 'login' })
  } catch (error) {
    logoutError.value = formatApiError(error).message
  } finally {
    loggingOut.value = false
  }
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape' && drawerOpen.value) {
    closeDrawer()
  }
}

watch(
  () => route.fullPath,
  (nextFullPath) => {
    closeDrawer()
    if (isValidAdminGeneralPath(nextFullPath)) {
      lastGeneralPath.value = nextFullPath
    }
  },
)

onMounted(() => {
  window.addEventListener('keydown', onKeydown)
  metaAbortController = new AbortController()
  const controller = metaAbortController
  void fetchAdminMeta(adminHttp, controller.signal).then((meta) => {
    if (controller.signal.aborted) return
    panelVersion.value = meta.panelVersion
    injectDashboardCustomCode(meta.dashboardCustomCode)
  })
})

onUnmounted(() => {
  window.removeEventListener('keydown', onKeydown)
  metaAbortController?.abort()
  metaAbortController = null
})

defineExpose({
  activeSection,
  lastGeneralPath,
  switchSection,
  handleLogout,
})
</script>

<template>
  <div class="pk-admin-shell">
    <header class="pk-admin-header">
      <div class="pk-admin-container pk-admin-header__inner">
        <div class="pk-admin-header__top">
          <AdminBrand to="/admin/servers" />

          <div class="pk-admin-header__actions">
            <RouterLink
              to="/"
              class="pk-admin-link"
            >
              {{ t('admin.backToFront') }}
            </RouterLink>

            <AdminThemeToggle />

            <button
              type="button"
              class="pk-admin-link pk-admin-logout-btn"
              :disabled="loggingOut"
              @click="handleLogout"
            >
              {{ t('admin.nav.logout') }}
            </button>

            <PkButton
              class="pk-admin-menu-btn"
              variant="ghost"
              size="sm"
              icon-only
              :aria-label="t('admin.nav.menu')"
              :aria-expanded="drawerOpen"
              aria-controls="pk-admin-drawer"
              @click="toggleDrawer"
            >
              <Menu
                :size="18"
                aria-hidden="true"
              />
            </PkButton>
          </div>
        </div>

        <p
          v-if="logoutError"
          role="alert"
          class="pk-admin-link"
        >
          {{ logoutError }}
        </p>

        <div class="pk-admin-header__middle">
          <div class="pk-admin-header__welcome">
            <p class="pk-admin-greeting">
              <span aria-hidden="true">👋</span>
              {{ t('admin.greeting', { name: username }) }}
            </p>
            <p class="pk-admin-clock">
              <span class="pk-admin-clock__label">{{ t('admin.currentTime') }}</span>
              <span class="pk-admin-clock__value">{{ currentTime }}</span>
            </p>
          </div>

          <div
            class="pk-admin-section-switch"
            :class="{ 'pk-admin-section-switch--system': activeSection === 'system' }"
            role="tablist"
            :aria-label="t('admin.nav.sectionLabel')"
          >
            <span
              class="pk-admin-section-switch__thumb"
              aria-hidden="true"
            />
            <button
              type="button"
              role="tab"
              class="pk-admin-section-switch__btn"
              :class="{ 'pk-admin-section-switch__btn--active': activeSection === 'general' }"
              :aria-selected="activeSection === 'general'"
              :tabindex="activeSection === 'general' ? 0 : -1"
              @click="switchSection('general')"
              @keydown="onSectionKeydown($event, 'general')"
            >
              {{ t('admin.nav.general') }}
            </button>
            <button
              type="button"
              role="tab"
              class="pk-admin-section-switch__btn"
              :class="{ 'pk-admin-section-switch__btn--active': activeSection === 'system' }"
              :aria-selected="activeSection === 'system'"
              :tabindex="activeSection === 'system' ? 0 : -1"
              @click="switchSection('system')"
              @keydown="onSectionKeydown($event, 'system')"
            >
              {{ t('admin.nav.system') }}
            </button>
          </div>

          <div
            class="pk-admin-header__spacer"
            aria-hidden="true"
          />
        </div>

        <nav
          v-if="activeSection === 'general'"
          class="pk-admin-nav"
          :aria-label="t('admin.nav.menu')"
        >
          <template
            v-for="item in navItems"
            :key="item.name"
          >
            <PkDropdownMenu
              v-if="item.children"
              :items="navMenuItems(item.children)"
              align="start"
              @select="onNavSelect"
            >
              <template #trigger>
                <button
                  type="button"
                  class="pk-admin-nav__item pk-admin-nav__trigger"
                  :class="{ 'pk-admin-nav__item--active': isNavItemActive(item) }"
                  :aria-label="t(item.labelKey)"
                >
                  {{ t(item.labelKey) }}
                  <ChevronDown
                    :size="14"
                    aria-hidden="true"
                  />
                </button>
              </template>
            </PkDropdownMenu>
            <RouterLink
              v-else
              :to="item.to"
              class="pk-admin-nav__item"
              :class="{ 'pk-admin-nav__item--active': isNavActive(item.to) }"
              :aria-current="isNavActive(item.to) ? 'page' : undefined"
            >
              {{ t(item.labelKey) }}
            </RouterLink>
          </template>
        </nav>
      </div>
    </header>

    <div
      v-if="drawerOpen"
      class="pk-admin-drawer-backdrop"
      @click="closeDrawer"
    >
      <aside
        id="pk-admin-drawer"
        class="pk-admin-drawer"
        role="dialog"
        aria-modal="true"
        :aria-label="t('admin.nav.menu')"
        @click.stop
      >
        <div class="pk-admin-drawer__header">
          <AdminBrand to="/admin/servers" />
          <PkButton
            variant="ghost"
            size="sm"
            icon-only
            :aria-label="t('admin.nav.closeMenu')"
            @click="closeDrawer"
          >
            <X
              :size="18"
              aria-hidden="true"
            />
          </PkButton>
        </div>

        <div
          class="pk-admin-section-switch pk-admin-section-switch--drawer"
          :class="{ 'pk-admin-section-switch--system': activeSection === 'system' }"
          role="tablist"
          :aria-label="t('admin.nav.sectionLabel')"
        >
          <span
            class="pk-admin-section-switch__thumb"
            aria-hidden="true"
          />
          <button
            type="button"
            role="tab"
            class="pk-admin-section-switch__btn"
            :class="{ 'pk-admin-section-switch__btn--active': activeSection === 'general' }"
            :aria-selected="activeSection === 'general'"
            :tabindex="activeSection === 'general' ? 0 : -1"
            @click="switchSection('general')"
            @keydown="onSectionKeydown($event, 'general')"
          >
            {{ t('admin.nav.general') }}
          </button>
          <button
            type="button"
            role="tab"
            class="pk-admin-section-switch__btn"
            :class="{ 'pk-admin-section-switch__btn--active': activeSection === 'system' }"
            :aria-selected="activeSection === 'system'"
            :tabindex="activeSection === 'system' ? 0 : -1"
            @click="switchSection('system')"
            @keydown="onSectionKeydown($event, 'system')"
          >
            {{ t('admin.nav.system') }}
          </button>
        </div>

        <nav
          v-if="activeSection === 'general'"
          class="pk-admin-drawer__nav"
          :aria-label="t('admin.nav.menu')"
        >
          <template
            v-for="item in navItems"
            :key="item.name"
          >
            <PkDropdownMenu
              v-if="item.children"
              :items="navMenuItems(item.children)"
              align="start"
              @select="onNavSelect"
            >
              <template #trigger>
                <button
                  type="button"
                  class="pk-admin-drawer__item pk-admin-drawer__trigger"
                  :class="{ 'pk-admin-drawer__item--active': isNavItemActive(item) }"
                >
                  {{ t(item.labelKey) }}
                  <ChevronDown
                    :size="14"
                    aria-hidden="true"
                  />
                </button>
              </template>
            </PkDropdownMenu>
            <RouterLink
              v-else
              :to="item.to"
              class="pk-admin-drawer__item"
              :class="{ 'pk-admin-drawer__item--active': isNavActive(item.to) }"
              :aria-current="isNavActive(item.to) ? 'page' : undefined"
              @click="closeDrawer"
            >
              {{ t(item.labelKey) }}
            </RouterLink>
          </template>
        </nav>

        <nav
          v-else
          class="pk-admin-drawer__nav"
          :aria-label="t('settings.tabs.system')"
        >
          <RouterLink
            v-for="tab in settingsTabItems"
            :key="tab.value"
            :to="tab.to"
            class="pk-admin-drawer__item"
            :class="{ 'pk-admin-drawer__item--active': isSettingsTabActive(tab.to) }"
            :aria-current="isSettingsTabActive(tab.to) ? 'page' : undefined"
            @click="closeDrawer"
          >
            {{ t(tab.labelKey) }}
          </RouterLink>
        </nav>
      </aside>
    </div>

    <main class="pk-admin-main">
      <div class="pk-admin-container">
        <RouterView />
      </div>
    </main>

    <footer class="pk-admin-footer">
      <div class="pk-admin-container pk-admin-footer__inner">
        <span>{{ t('admin.footerCopyright') }}</span>
        <span
          v-if="panelVersion"
          class="pk-admin-footer__version"
        >
          {{ panelVersion }}
        </span>
      </div>
    </footer>
  </div>
</template>

<style scoped>
.pk-admin-shell {
  min-height: 100vh;
  display: flex;
  flex-direction: column;
  background-color: var(--pk-card);
  color: var(--pk-foreground);
}

.pk-admin-container {
  width: 100%;
  max-width: calc(var(--pk-container-admin) + var(--pk-space-6) * 2);
  margin: 0 auto;
  padding: 0 var(--pk-space-6);
}

.pk-admin-header {
  background-color: var(--pk-admin-header-bg);
  border-bottom: 1px solid var(--pk-admin-header-border);
}

.pk-admin-header__inner {
  display: flex;
  flex-direction: column;
  padding-top: var(--pk-space-4);
}

.pk-admin-header__top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
}

.pk-admin-header__actions {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-2);
  flex-shrink: 0;
}

.pk-admin-link {
  color: var(--pk-muted-foreground);
  font-size: var(--pk-text-base);
  text-decoration: none;
  white-space: nowrap;
  padding: 4px var(--pk-space-1);
  border-radius: var(--pk-radius-sm);
  transition: color var(--pk-transition-fast) ease;
}

.pk-admin-link:hover {
  color: var(--pk-foreground);
}

.pk-admin-link:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-admin-logout-btn {
  border: 0;
  background: none;
  font-family: inherit;
  cursor: pointer;
}

.pk-admin-logout-btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.pk-admin-header__middle {
  margin-top: var(--pk-space-4);
  margin-bottom: var(--pk-space-4);
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr);
  align-items: center;
  gap: var(--pk-space-3);
}

.pk-admin-header__welcome {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
  min-width: 0;
}

.pk-admin-header__spacer {
  min-width: 0;
}

.pk-admin-section-switch {
  position: relative;
  display: inline-grid;
  grid-template-columns: repeat(2, minmax(84px, 1fr));
  align-items: center;
  padding: 3px;
  border-radius: var(--pk-radius-pill);
  border: 1px solid var(--pk-border);
  background-color: var(--pk-muted);
  justify-self: center;
}

.pk-admin-section-switch--drawer {
  width: 100%;
  grid-template-columns: repeat(2, minmax(0, 1fr));
}

.pk-admin-section-switch__thumb {
  position: absolute;
  top: 3px;
  bottom: 3px;
  left: 3px;
  width: calc(50% - 3px);
  border-radius: var(--pk-radius-pill);
  background-color: var(--pk-tab-active-bg);
  box-shadow: var(--pk-tab-active-shadow);
  transform: translateX(0);
  transition: transform var(--pk-transition-base) cubic-bezier(0.22, 1, 0.36, 1);
  pointer-events: none;
}

.pk-admin-section-switch--system .pk-admin-section-switch__thumb {
  transform: translateX(100%);
}

.pk-admin-section-switch__btn {
  position: relative;
  z-index: 1;
  border: 0;
  background: transparent;
  padding: 6px var(--pk-space-4);
  border-radius: var(--pk-radius-pill);
  color: var(--pk-muted-foreground);
  font-family: inherit;
  font-size: var(--pk-text-base);
  font-weight: 500;
  line-height: 1.35;
  white-space: nowrap;
  cursor: pointer;
  transition: color var(--pk-transition-fast) ease;
}

.pk-admin-section-switch__btn:hover:not(.pk-admin-section-switch__btn--active) {
  color: var(--pk-foreground);
}

.pk-admin-section-switch__btn--active {
  color: var(--pk-foreground);
  font-weight: 600;
}

.pk-admin-section-switch__btn:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-admin-greeting {
  margin: 0;
  font-size: var(--pk-text-lg);
  font-weight: 600;
  line-height: 1.35;
  color: var(--pk-foreground);
  overflow-wrap: anywhere;
}

.pk-admin-clock {
  margin: 0;
  display: flex;
  align-items: baseline;
  gap: var(--pk-space-2);
  font-size: var(--pk-text-sm);
  line-height: 1.4;
}

.pk-admin-clock__label {
  color: var(--pk-muted-foreground);
}

.pk-admin-clock__value {
  color: var(--pk-foreground);
  font-variant-numeric: tabular-nums;
}

.pk-admin-nav {
  display: flex;
  align-items: center;
  gap: var(--pk-space-5);
  overflow-x: auto;
}

.pk-admin-nav__item {
  position: relative;
  display: inline-flex;
  align-items: center;
  padding: var(--pk-space-2) 0 var(--pk-space-3);
  color: var(--pk-muted-foreground);
  font-size: var(--pk-text-base);
  font-weight: 500;
  text-decoration: none;
  white-space: nowrap;
  border-bottom: 2px solid transparent;
  transition: color var(--pk-transition-fast) ease, border-color var(--pk-transition-fast) ease;
}

.pk-admin-nav__trigger,
.pk-admin-drawer__trigger {
  gap: var(--pk-space-1);
  border-top: 0;
  border-left: 0;
  border-right: 0;
  background: none;
  font-family: inherit;
  cursor: pointer;
}

.pk-admin-nav__item:hover {
  color: var(--pk-foreground);
}

.pk-admin-nav__item:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-admin-nav__item--active {
  color: var(--pk-foreground);
  border-bottom-color: var(--pk-primary);
}

.pk-admin-menu-btn {
  display: none;
}

.pk-admin-drawer-backdrop {
  position: fixed;
  inset: 0;
  z-index: 1000;
  background-color: var(--pk-overlay);
  display: flex;
  justify-content: flex-end;
}

.pk-admin-drawer {
  width: min(280px, 85vw);
  height: 100%;
  background-color: var(--pk-card);
  border-left: 1px solid var(--pk-border);
  display: flex;
  flex-direction: column;
  padding: var(--pk-space-4);
  gap: var(--pk-space-4);
}

.pk-admin-drawer__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-2);
}

.pk-admin-drawer__nav {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
}

.pk-admin-drawer__item {
  display: flex;
  align-items: center;
  padding: var(--pk-space-2) var(--pk-space-3);
  border-radius: var(--pk-radius-md);
  color: var(--pk-muted-foreground);
  font-size: var(--pk-text-base);
  font-weight: 500;
  text-decoration: none;
}

.pk-admin-drawer__trigger {
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-bottom: 0;
  text-align: left;
  width: 100%;
}

.pk-admin-drawer__item:hover {
  background-color: var(--pk-hover-bg);
  color: var(--pk-foreground);
}

.pk-admin-drawer__item--active {
  background-color: var(--pk-muted);
  color: var(--pk-foreground);
}

.pk-admin-main {
  flex: 1 0 auto;
  padding: var(--pk-space-6) 0;
}

.pk-admin-footer {
  padding: var(--pk-space-5) 0;
  text-align: center;
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
}

.pk-admin-footer__inner {
  display: flex;
  align-items: center;
  justify-content: center;
  flex-wrap: wrap;
  gap: var(--pk-space-2);
}

@media (max-width: 889px) {
  .pk-admin-container {
    padding: 0 var(--pk-space-4);
  }

  .pk-admin-header__middle {
    grid-template-columns: minmax(0, 1fr);
    justify-items: start;
  }

  .pk-admin-header__spacer {
    display: none;
  }

  .pk-admin-section-switch {
    justify-self: start;
  }

  .pk-admin-nav {
    display: none;
  }

  .pk-admin-menu-btn {
    display: inline-flex;
  }
}

@media (prefers-reduced-motion: reduce) {
  .pk-admin-link,
  .pk-admin-nav__item,
  .pk-admin-section-switch__thumb,
  .pk-admin-section-switch__btn {
    transition: none;
  }
}
</style>
