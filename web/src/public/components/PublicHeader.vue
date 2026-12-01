<script setup lang="ts">
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { RouterLink } from 'vue-router'
import { Languages, Moon, Sun } from '@lucide/vue'
import { locale, setLocale, type Locale } from '../../i18n'
import { PkButton, PkDropdownMenu, isThemeMode, type DropdownMenuItem } from '../../ui'
import { usePublicTheme } from '../theme'
import { usePublicHost } from '../themeHost'

defineOptions({
  name: 'PublicHeader',
})

const { t } = useI18n()
const host = usePublicHost()
const { mode: themeMode, resolved: resolvedTheme, setMode: setThemeMode } = usePublicTheme()

const displaySiteName = computed(() => {
  const siteName = host.site.value?.name?.trim()
  return siteName || t('public.siteName')
})

const isAuthenticated = computed(() => host.mode.value === 'auth')
const onlineCount = computed(() => host.online.value)

const authEntry = computed(() =>
  isAuthenticated.value
    ? { to: '/admin/servers', label: t('public.header.admin') }
    : { to: '/login', label: t('public.header.login') },
)

const languageItems = computed<DropdownMenuItem[]>(() => [
  {
    key: 'zh-CN',
    label: t('language.zh-CN'),
    checked: locale.value === 'zh-CN',
  },
  {
    key: 'en',
    label: t('language.en'),
    checked: locale.value === 'en',
  },
])

const themeItems = computed<DropdownMenuItem[]>(() => [
  {
    key: 'light',
    label: t('public.header.theme.light'),
    checked: themeMode.value === 'light',
  },
  {
    key: 'dark',
    label: t('public.header.theme.dark'),
    checked: themeMode.value === 'dark',
  },
  {
    key: 'system',
    label: t('public.header.theme.system'),
    checked: themeMode.value === 'system',
  },
])

function onSelectLocale(key: string): void {
  if (key === 'zh-CN' || key === 'en') {
    setLocale(key as Locale)
  }
}

function onSelectTheme(key: string): void {
  if (isThemeMode(key)) {
    setThemeMode(key)
  }
}

function onBrandClick(): void {
  host.clearHomeFilters()
}

defineExpose({
  onSelectLocale,
  onSelectTheme,
  onBrandClick,
})
</script>

<template>
  <header class="pk-public-header">
    <div class="pk-public-header__inner">
      <RouterLink
        to="/"
        class="pk-public-header__brand"
        @click="onBrandClick"
      >
        <span
          class="pk-public-header__logo"
          aria-hidden="true"
        >
          <svg
            width="24"
            height="24"
            viewBox="0 0 24 24"
            fill="none"
            xmlns="http://www.w3.org/2000/svg"
          >
            <rect
              width="24"
              height="24"
              rx="6"
              fill="currentColor"
            />
            <path
              d="M4.5 13H8L10.2 7.5L13.2 16.5L15.4 11.5H19.5"
              stroke="var(--pk-primary-fg)"
              stroke-width="2"
              stroke-linecap="round"
              stroke-linejoin="round"
            />
          </svg>
        </span>
        <span class="pk-public-header__name">{{ displaySiteName }}</span>
      </RouterLink>

      <RouterLink
        :to="authEntry.to"
        class="pk-public-header__auth-link"
      >
        {{ authEntry.label }}
      </RouterLink>

      <div class="pk-public-header__actions">
        <PkDropdownMenu
          :items="languageItems"
          align="end"
          @select="onSelectLocale"
        >
          <template #trigger>
            <PkButton
              variant="outline"
              size="sm"
              icon-only
              circle
              :aria-label="t('public.header.language')"
            >
              <Languages
                :size="16"
                aria-hidden="true"
              />
            </PkButton>
          </template>
        </PkDropdownMenu>

        <PkDropdownMenu
          :items="themeItems"
          align="end"
          @select="onSelectTheme"
        >
          <template #trigger>
            <PkButton
              variant="outline"
              size="sm"
              icon-only
              circle
              :aria-label="t('public.header.theme.toggle')"
            >
              <Moon
                v-if="resolvedTheme === 'dark'"
                :size="16"
                aria-hidden="true"
              />
              <Sun
                v-else
                :size="16"
                aria-hidden="true"
              />
            </PkButton>
          </template>
        </PkDropdownMenu>

        <div
          v-if="onlineCount !== null"
          class="pk-public-header__online"
        >
          <span class="pk-public-header__online-count">{{ onlineCount }}</span>
          <span class="pk-public-header__online-label">{{ t('public.header.online') }}</span>
          <span
            class="pk-public-header__online-dot"
            aria-hidden="true"
          />
        </div>
      </div>
    </div>
  </header>
</template>

<style scoped>
.pk-public-header {
  width: 100%;
}

.pk-public-header__inner {
  width: 100%;
  max-width: var(--pk-container-public);
  margin: 0 auto;
  padding: var(--pk-space-5) var(--pk-space-4) var(--pk-space-3);
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto auto;
  align-items: center;
  column-gap: var(--pk-space-3);
}

.pk-public-header__brand {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-2);
  min-width: 0;
  justify-self: start;
  color: var(--pk-foreground);
  text-decoration: none;
  border-radius: var(--pk-radius-sm);
}

.pk-public-header__brand:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-public-header__logo {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
  width: 24px;
  height: 24px;
  color: var(--pk-primary);
}

.pk-public-header__name {
  font-size: var(--pk-text-md);
  font-weight: 600;
  line-height: 1.35;
  overflow-wrap: anywhere;
  word-break: break-word;
}

.pk-public-header__auth-link {
  color: var(--pk-muted-foreground);
  font-size: var(--pk-text-base);
  font-weight: 500;
  line-height: 1.4;
  text-decoration: none;
  white-space: nowrap;
  border-radius: var(--pk-radius-sm);
  padding: 2px 4px;
}

.pk-public-header__auth-link:hover {
  color: var(--pk-foreground);
}

.pk-public-header__auth-link:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-public-header__actions {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-2);
  flex-shrink: 0;
}

.pk-public-header__online {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 32px;
  padding: 0 var(--pk-space-3);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-pill);
  background-color: var(--pk-card);
  font-size: var(--pk-text-sm);
  line-height: 1;
  white-space: nowrap;
}

.pk-public-header__online-count {
  color: var(--pk-foreground);
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}

.pk-public-header__online-label {
  color: var(--pk-muted-foreground);
  font-weight: 400;
}

.pk-public-header__online-dot {
  width: 8px;
  height: 8px;
  border-radius: var(--pk-radius-pill);
  background-color: var(--pk-online);
  flex-shrink: 0;
}

@media (max-width: 1023px) {
  .pk-public-header__inner {
    padding: var(--pk-space-4) var(--pk-space-4) var(--pk-space-2);
    grid-template-columns: minmax(0, 1fr) auto;
    grid-template-rows: auto auto;
    align-items: start;
    row-gap: var(--pk-space-1);
  }

  .pk-public-header__brand {
    grid-column: 1;
    grid-row: 1;
    align-items: flex-start;
  }

  .pk-public-header__logo {
    margin-top: 1px;
  }

  .pk-public-header__auth-link {
    grid-column: 1;
    grid-row: 2;
    justify-self: start;
    padding-left: 0;
  }

  .pk-public-header__actions {
    grid-column: 2;
    grid-row: 1;
  }
}
</style>
