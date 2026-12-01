<template>
  <main class="profile-page">
    <div v-if="loading" class="profile-page__state" aria-live="polite">
      <PkSpinner />
    </div>

    <div v-else-if="loadError" class="profile-page__state" role="alert">
      <p class="profile-page__error-text">{{ loadError }}</p>
      <PkButton variant="outline" @click="loadProfile">
        {{ t('profile.retry') }}
      </PkButton>
    </div>

    <div v-else-if="profile" class="profile-layout">
      <section class="profile-sidebar">
        <div class="profile-avatar" aria-hidden="true">
          <svg
            class="profile-avatar__icon"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.5"
            stroke-linecap="round"
            stroke-linejoin="round"
          >
            <path d="M20 21v-2a4 4 0 0 0-4-4H8a4 4 0 0 0-4 4v2" />
            <circle cx="12" cy="7" r="4" />
          </svg>
        </div>

        <h1 class="profile-username">{{ profile.username }}</h1>
        <p class="profile-ip">{{ t('profile.ipLabel', { ip: profile.ip || '—' }) }}</p>

        <PkButton
          variant="outline"
          class="profile-edit-btn"
          @click="openEditDialog"
        >
          {{ t('profile.editButton') }}
        </PkButton>
      </section>

      <section class="profile-cards">
        <PkCard class="profile-stat-card">
          <div class="profile-stat-card__header">
            <svg
              class="profile-stat-card__icon"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              stroke-width="2"
              stroke-linecap="round"
              stroke-linejoin="round"
              aria-hidden="true"
            >
              <rect x="2" y="2" width="20" height="8" rx="2" ry="2" />
              <rect x="2" y="14" width="20" height="8" rx="2" ry="2" />
              <line x1="6" y1="6" x2="6.01" y2="6" />
              <line x1="6" y1="18" x2="6.01" y2="18" />
            </svg>
            <h2 class="profile-stat-card__title">{{ t('profile.serverCountTitle') }}</h2>
          </div>
          <p class="profile-stat-card__value">{{ profile.server_count }}</p>
        </PkCard>

        <PkCard class="profile-stat-card">
          <div class="profile-stat-card__header">
            <svg
              class="profile-stat-card__icon"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              stroke-width="2"
              stroke-linecap="round"
              stroke-linejoin="round"
              aria-hidden="true"
            >
              <path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71" />
              <path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71" />
            </svg>
            <h2 class="profile-stat-card__title">{{ t('profile.oauthBindingsTitle') }}</h2>
          </div>
          <ul v-if="profile.oauth_bindings.length > 0" class="profile-bindings-list">
            <li
              v-for="provider in profile.oauth_bindings"
              :key="provider"
              class="profile-bindings-list__item"
            >
              {{ provider }}
            </li>
          </ul>
          <p v-else class="profile-stat-card__value">{{ t('profile.noBindings') }}</p>
        </PkCard>
      </section>
    </div>

    <ProfileEditDialog
      v-if="profile"
      v-model:open="editOpen"
      :initial-username="profile.username"
      :initial-reject-password="profile.reject_password"
      :submitting="submitting"
      :error-message="submitError"
      :field-errors="fieldErrors"
      @submit="handleEditSubmit"
    />
  </main>
</template>

<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { useSessionStore } from '../../shared'
import { PkButton, PkCard, PkSpinner } from '../../ui'
import ProfileEditDialog, { type ProfileEditPayload } from '../components/ProfileEditDialog.vue'
import { formatApiError } from '../errors'
import { useAdminHttp } from '../http'

export interface ProfileData {
  id: number
  username: string
  role: string
  ip: string
  server_count: number
  reject_password: boolean
  oauth_bindings: string[]
}

const { t } = useI18n()
const http = useAdminHttp()
const session = useSessionStore()

const loading = ref(true)
const loadError = ref('')
const profile = ref<ProfileData | null>(null)

const editOpen = ref(false)
const submitting = ref(false)
const submitError = ref('')
const fieldErrors = ref<Record<string, string>>({})

async function loadProfile(): Promise<void> {
  loading.value = true
  loadError.value = ''
  try {
    profile.value = await http.get<ProfileData>('/api/v1/profile')
  } catch (error) {
    loadError.value = formatApiError(error).message || t('profile.loadFailed')
  } finally {
    loading.value = false
  }
}

function openEditDialog(): void {
  submitError.value = ''
  fieldErrors.value = {}
  editOpen.value = true
}

async function handleEditSubmit(payload: ProfileEditPayload): Promise<void> {
  submitting.value = true
  submitError.value = ''
  fieldErrors.value = {}
  try {
    await http.patch<void>('/api/v1/profile', payload)
    editOpen.value = false
    await session.handleUnauthorized('admin')
  } catch (error) {
    const formatted = formatApiError(error)
    submitError.value = formatted.message
    fieldErrors.value = formatted.fieldErrors
  } finally {
    submitting.value = false
  }
}

onMounted(() => {
  void loadProfile()
})
</script>

<style scoped>
.profile-page {
  width: 100%;
  max-width: 960px;
  margin: 0 auto;
  padding: var(--pk-space-6) var(--pk-space-4);
}

.profile-page__state {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--pk-space-3);
  min-height: 240px;
}

.profile-page__error-text {
  margin: 0;
  color: var(--pk-danger);
  font-size: var(--pk-text-sm);
  text-align: center;
}

.profile-layout {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--pk-space-6);
}

@media (min-width: 768px) {
  .profile-layout {
    flex-direction: row;
    align-items: flex-start;
    justify-content: center;
    gap: calc(var(--pk-space-6) + var(--pk-space-2));
  }
}

.profile-sidebar {
  width: 100%;
  max-width: 300px;
  display: flex;
  flex-direction: column;
  align-items: center;
  text-align: center;
  gap: var(--pk-space-3);
}

.profile-avatar {
  width: 300px;
  height: 300px;
  max-width: 100%;
  aspect-ratio: 1 / 1;
  border-radius: 50%;
  border: 1px solid var(--pk-border);
  background-color: var(--pk-muted);
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--pk-muted-foreground);
}

.profile-avatar__icon {
  width: 96px;
  height: 96px;
}

.profile-username {
  margin: 0;
  font-size: var(--pk-text-2xl);
  font-weight: 700;
  color: var(--pk-foreground);
  word-break: break-word;
  overflow-wrap: anywhere;
  max-width: 100%;
}

.profile-ip {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-muted-foreground);
  word-break: break-word;
  overflow-wrap: anywhere;
  max-width: 100%;
}

.profile-edit-btn {
  width: 100%;
}

.profile-cards {
  width: 100%;
  max-width: 596px;
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-4);
}

.profile-stat-card {
  width: 100%;
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
}

.profile-stat-card__header {
  display: flex;
  align-items: center;
  gap: var(--pk-space-2);
  color: var(--pk-foreground);
}

.profile-stat-card__icon {
  width: 20px;
  height: 20px;
  flex-shrink: 0;
}

.profile-stat-card__title {
  margin: 0;
  font-size: var(--pk-text-base);
  font-weight: 600;
}

.profile-stat-card__value {
  margin: 0;
  font-size: calc(var(--pk-text-xl) + var(--pk-text-sm));
  font-weight: 700;
  color: var(--pk-foreground);
  word-break: break-word;
  overflow-wrap: anywhere;
}

.profile-bindings-list {
  margin: 0;
  padding: 0;
  list-style: none;
  display: flex;
  flex-wrap: wrap;
  gap: var(--pk-space-2);
}

.profile-bindings-list__item {
  padding: var(--pk-space-1) var(--pk-space-2);
  border-radius: var(--pk-radius-md);
  border: 1px solid var(--pk-border);
  background-color: var(--pk-muted);
  font-size: var(--pk-text-sm);
  color: var(--pk-foreground);
  word-break: break-word;
  overflow-wrap: anywhere;
}
</style>
