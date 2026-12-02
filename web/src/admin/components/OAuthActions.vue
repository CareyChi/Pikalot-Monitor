<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute } from 'vue-router'
import { PkButton } from '../../ui'
import { useAdminHttp } from '../http'
import { createOAuthController, formatUnbindError, oauthCallbackError, oauthStartUrl, type OAuthMode } from '../oauth'

const props = withDefaults(defineProps<{
  mode: OAuthMode
  bindings?: string[]
  disabled?: boolean
}>(), { bindings: () => [], disabled: false })
const emit = defineEmits<{ unbound: [] }>()
const { t } = useI18n()
const route = useRoute()
const controller = createOAuthController(useAdminHttp())
const pendingProvider = ref<string | null>(null)
const unbindError = ref('')
const callbackError = computed(() => oauthCallbackError(route.query.oauth_error, t))
const available = computed(() => controller.providers.value.filter((provider) => props.mode === 'login' || !props.bindings.includes(provider)))
let alive = true

function start(provider: string): void {
  if (props.disabled || pendingProvider.value) return
  window.location.assign(oauthStartUrl(provider, props.mode))
}

async function unbind(provider: string): Promise<boolean> {
  if (props.disabled || pendingProvider.value) return false
  pendingProvider.value = provider
  unbindError.value = ''
  try {
    await controller.unbind(provider)
    if (!alive) return false
    emit('unbound')
    return true
  } catch (error) {
    if (alive) unbindError.value = formatUnbindError(error, t)
    return false
  } finally {
    pendingProvider.value = null
  }
}

function dispose(): void {
  alive = false
  controller.dispose()
}

onMounted(() => { void controller.load() })
onUnmounted(dispose)
defineExpose({ controller, available, callbackError, pendingProvider, unbindError, start, unbind, dispose })
</script>

<template>
  <div
    v-if="mode === 'bind' || available.length || callbackError || controller.loadError.value"
    class="pk-oauth-actions"
  >
    <p
      v-if="callbackError"
      class="pk-oauth-error"
      role="alert"
    >
      {{ callbackError }}
    </p>
    <template v-if="mode === 'bind'">
      <ul
        v-if="bindings.length"
        class="pk-oauth-bindings"
      >
        <li
          v-for="provider in bindings"
          :key="provider"
          class="pk-oauth-binding"
        >
          <span>{{ provider }}</span>
          <PkButton
            variant="outline"
            size="sm"
            :loading="pendingProvider === provider"
            :disabled="disabled || pendingProvider !== null"
            :aria-label="t('oauth.unbindProvider', { provider })"
            @click="unbind(provider)"
          >
            {{ t('oauth.unbind') }}
          </PkButton>
        </li>
      </ul>
      <p
        v-else
        class="pk-oauth-empty"
      >
        {{ t('profile.noBindings') }}
      </p>
    </template>
    <p
      v-if="unbindError"
      class="pk-oauth-error"
      role="alert"
    >
      {{ unbindError }}
    </p>
    <div
      v-if="controller.loadError.value"
      class="pk-oauth-load-error"
      role="alert"
    >
      <span>{{ controller.loadError.value }}</span>
      <PkButton
        variant="outline"
        size="sm"
        :disabled="disabled"
        @click="controller.load()"
      >
        {{ t('notifications.retry') }}
      </PkButton>
    </div>
    <div
      v-if="available.length"
      class="pk-oauth-providers"
      :class="{ 'pk-oauth-providers--login': mode === 'login' }"
    >
      <PkButton
        v-for="provider in available"
        :key="provider"
        variant="outline"
        :disabled="disabled || pendingProvider !== null"
        @click="start(provider)"
      >
        {{ t(mode === 'login' ? 'oauth.loginProvider' : 'oauth.bindProvider', { provider }) }}
      </PkButton>
    </div>
  </div>
</template>

<style scoped>
.pk-oauth-actions {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-3);
  min-width: 0;
}

.pk-oauth-error,
.pk-oauth-load-error {
  margin: 0;
  font-size: var(--pk-text-sm);
  color: var(--pk-danger);
  overflow-wrap: anywhere;
}

.pk-oauth-load-error {
  display: flex;
  align-items: center;
  gap: var(--pk-space-2);
}

.pk-oauth-bindings {
  display: flex;
  flex-direction: column;
  gap: var(--pk-space-2);
  margin: 0;
  padding: 0;
  list-style: none;
}

.pk-oauth-binding {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  overflow-wrap: anywhere;
}

.pk-oauth-empty {
  margin: 0;
  font-size: calc(var(--pk-text-xl) + var(--pk-text-sm));
  font-weight: 700;
}

.pk-oauth-providers {
  display: flex;
  flex-wrap: wrap;
  gap: var(--pk-space-2);
}

.pk-oauth-providers--login {
  flex-direction: column;
}
</style>
