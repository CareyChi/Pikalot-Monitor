<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { PkButton, PkCheckbox } from '../../ui'
import { useAdminHttp } from '../http'

interface UpdateStatus {
  version: string
  channel: string
  available: boolean
  automatic: boolean
  automatic_state: string
  state: string
}
interface VersionCheck {
  latest: string | null
  update_available: boolean
}

const { t } = useI18n()
const http = useAdminHttp()
const endpoint = '/api/v1/settings/update'
const status = ref<UpdateStatus>()
const checked = ref<VersionCheck>()
const busy = ref(false)
const error = ref('')
const checkboxKey = ref(0)
const automaticChanging = computed(() => ['pending', 'running'].includes(status.value?.automatic_state ?? ''))
const updating = computed(() => automaticChanging.value || ['pending', 'running'].includes(status.value?.state ?? ''))
let timer: ReturnType<typeof setInterval> | undefined

async function load(): Promise<void> {
  try {
    status.value = await http.get<UpdateStatus>(endpoint)
    error.value = ''
  } catch (e) {
    if (!updating.value) error.value = e instanceof Error ? e.message : String(e)
  }
}

async function run(action: () => Promise<void>): Promise<void> {
  busy.value = true
  error.value = ''
  try {
    await action()
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e)
  } finally {
    busy.value = false
  }
}

function check(): void {
  void run(async () => {
    checked.value = await http.get<VersionCheck>(`${endpoint}/check`)
  })
}

function setAutomatic(automatic: boolean): void {
  void run(async () => {
    try {
      status.value = await http.patch<UpdateStatus>(endpoint, { automatic })
    } catch (e) {
      await load()
      throw e
    } finally {
      checkboxKey.value += 1
    }
  })
}

function update(): void {
  if (!window.confirm(t('settings.update.confirm'))) return
  void run(async () => {
    status.value = await http.post<UpdateStatus>(endpoint, {})
    checked.value = undefined
  })
}

onMounted(() => {
  void load()
  timer = setInterval(() => { if (updating.value && !busy.value) void load() }, 3000)
})
onUnmounted(() => clearInterval(timer))
</script>

<template>
  <section class="master-update">
    <h3>{{ t('settings.update.title') }}</h3>
    <template v-if="status">
      <p>{{ t('settings.update.current') }}: v{{ status.version }} · {{ status.channel }}</p>
      <PkCheckbox
        :key="checkboxKey"
        :model-value="status.automatic"
        :disabled="busy || !status.available || updating"
        :label="t('settings.update.automatic')"
        @update:model-value="setAutomatic"
      />
      <p v-if="!status.available">{{ t('settings.update.unavailable') }}</p>
      <p v-if="automaticChanging || status.automatic_state === 'failed'">
        {{ t('settings.update.automaticStates.' + status.automatic_state) }}
      </p>
      <p v-if="status.state !== 'idle'">{{ t('settings.update.states.' + status.state) }}</p>
      <div class="master-update__actions">
        <PkButton variant="outline" :disabled="busy || updating" @click="check">
          {{ t('settings.update.check') }}
        </PkButton>
        <PkButton :disabled="busy || updating || !status.available" @click="update">
          {{ t('settings.update.manual') }}
        </PkButton>
      </div>
      <p v-if="checked">
        {{ checked.latest ? t(checked.update_available ? 'settings.update.newVersion' : 'settings.update.latest', { version: checked.latest }) : t('settings.update.noRelease') }}
      </p>
    </template>
    <p v-else-if="!error">{{ t('settings.update.loading') }}</p>
    <p v-if="error" role="alert">{{ error }}</p>
  </section>
</template>

<style scoped>
.master-update {
  display: grid;
  gap: 8px;
  margin-bottom: 24px;
}
.master-update__actions {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}
</style>
