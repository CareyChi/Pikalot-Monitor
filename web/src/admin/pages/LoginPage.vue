<script setup lang="ts">
import { useI18n } from 'vue-i18n'
import { RouterLink, useRoute, useRouter } from 'vue-router'
import { useSessionStore } from '../../shared'
import { PkButton, PkInput } from '../../ui'
import AdminBrand from '../components/AdminBrand.vue'
import AdminThemeToggle from '../components/AdminThemeToggle.vue'
import OAuthActions from '../components/OAuthActions.vue'
import { useAdminClock } from '../clock'
import { useLoginForm } from '../useLoginForm'

const { t } = useI18n()
const route = useRoute()
const router = useRouter()
const session = useSessionStore()
const currentTime = useAdminClock()

const { username, password, submitting, formError, fieldErrors, submit } = useLoginForm({
  login: (credentials) => session.login(credentials),
  getRedirectQuery: () => route.query.redirect,
  navigate: (path) => router.replace(path),
  t,
})

async function onSubmit() {
  await submit()
}
</script>

<template>
  <div class="pk-login-page">
    <header class="pk-login-header">
      <div class="pk-login-container pk-login-header__inner">
        <div class="pk-login-header__top">
          <AdminBrand to="/" />

          <div class="pk-login-header__actions">
            <RouterLink
              to="/"
              class="pk-login-link"
            >
              {{ t('admin.backToFront') }}
            </RouterLink>
            <AdminThemeToggle />
          </div>
        </div>

        <div class="pk-login-header__intro">
          <h1 class="pk-login-title">
            {{ t('admin.login.title') }}
          </h1>
          <p class="pk-login-clock">
            <span class="pk-login-clock__label">{{ t('admin.currentTime') }}</span>
            <span class="pk-login-clock__value">{{ currentTime }}</span>
          </p>
        </div>
      </div>
    </header>

    <main class="pk-login-main">
      <form
        class="pk-login-form"
        novalidate
        @submit.prevent="onSubmit"
      >
        <div class="pk-login-field">
          <label
            for="pk-login-username"
            class="pk-login-label"
          >
            {{ t('admin.login.username') }}
          </label>
          <PkInput
            id="pk-login-username"
            v-model="username"
            type="text"
            autocomplete="username"
            :disabled="submitting"
            :error="fieldErrors.username"
          />
        </div>

        <div class="pk-login-field">
          <label
            for="pk-login-password"
            class="pk-login-label"
          >
            {{ t('admin.login.password') }}
          </label>
          <PkInput
            id="pk-login-password"
            v-model="password"
            type="password"
            autocomplete="current-password"
            :disabled="submitting"
            :error="fieldErrors.password"
          />
        </div>

        <p
          v-if="formError"
          class="pk-login-error"
          role="alert"
        >
          {{ formError }}
        </p>

        <PkButton
          type="submit"
          variant="primary"
          block
          :loading="submitting"
          :disabled="submitting"
        >
          {{ submitting ? t('admin.login.submitting') : t('admin.login.submit') }}
        </PkButton>
        <OAuthActions
          mode="login"
          :disabled="submitting"
        />
      </form>
    </main>

    <footer class="pk-login-footer">
      <div class="pk-login-container">
        <span>{{ t('admin.footerCopyright') }}</span>
      </div>
    </footer>
  </div>
</template>

<style scoped>
.pk-login-page {
  min-height: 100vh;
  display: flex;
  flex-direction: column;
  background-color: var(--pk-card);
  color: var(--pk-foreground);
}

.pk-login-container {
  width: 100%;
  max-width: calc(var(--pk-container-admin) + var(--pk-space-6) * 2);
  margin: 0 auto;
  padding: 0 var(--pk-space-6);
}

.pk-login-header {
  background-color: var(--pk-admin-header-bg);
  border-bottom: 1px solid var(--pk-admin-header-border);
}

.pk-login-header__inner {
  display: flex;
  flex-direction: column;
  padding-top: var(--pk-space-4);
  padding-bottom: var(--pk-space-4);
}

.pk-login-header__top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
}

.pk-login-header__actions {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-2);
  flex-shrink: 0;
}

.pk-login-link {
  color: var(--pk-muted-foreground);
  font-size: var(--pk-text-base);
  text-decoration: none;
  white-space: nowrap;
  padding: 4px var(--pk-space-1);
  border-radius: var(--pk-radius-sm);
  transition: color var(--pk-transition-fast) ease;
}

.pk-login-link:hover {
  color: var(--pk-foreground);
}

.pk-login-link:focus-visible {
  outline: none;
  box-shadow: var(--pk-focus-ring);
}

.pk-login-header__intro {
  margin-top: var(--pk-space-4);
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-1);
}

.pk-login-title {
  margin: 0;
  font-size: var(--pk-text-lg);
  font-weight: 600;
  line-height: 1.35;
  color: var(--pk-foreground);
}

.pk-login-clock {
  margin: 0;
  display: flex;
  align-items: baseline;
  gap: var(--pk-space-2);
  font-size: var(--pk-text-sm);
  line-height: 1.4;
}

.pk-login-clock__label {
  color: var(--pk-muted-foreground);
}

.pk-login-clock__value {
  color: var(--pk-foreground);
  font-variant-numeric: tabular-nums;
}

.pk-login-main {
  flex: 1 0 auto;
  display: flex;
  align-items: flex-start;
  justify-content: center;
  padding: 80px var(--pk-space-4) var(--pk-space-6);
}

.pk-login-form {
  width: 100%;
  max-width: 384px;
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-5);
}

.pk-login-field {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
}

.pk-login-label {
  font-size: var(--pk-text-base);
  font-weight: 500;
  color: var(--pk-foreground);
}

.pk-login-error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  word-break: break-word;
}

.pk-login-footer {
  padding: var(--pk-space-5) 0;
  text-align: center;
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
}

@media (max-width: 889px) {
  .pk-login-container {
    padding: 0 var(--pk-space-4);
  }

  .pk-login-main {
    padding-top: 48px;
  }
}

@media (prefers-reduced-motion: reduce) {
  .pk-login-link {
    transition: none;
  }
}
</style>
