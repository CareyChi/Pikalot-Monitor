<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { text as t } from '../../copy'
import { PkButton, PkCheckbox, PkSelect, PkTextarea } from '../../ui'
import { useAdminHttp } from '../http'

interface UpdateStatus {
  version: string
  channel: string
  default_agent_channel: string
  default_agent_automatic: boolean
  github_mirrors: string[]
  available: boolean
  automatic: boolean
  automatic_state: string
  state: string
}
interface VersionCheck {
  latest: string | null
  update_available: boolean
}

const http = useAdminHttp()
const endpoint = '/api/v1/settings/update'
const status = ref<UpdateStatus>()
const checked = ref<VersionCheck>()
const mirrorText = ref('')
const channelOptions = [
  { value: 'stable', label: t('settings.update.channels.stable') },
  { value: 'dev', label: t('settings.update.channels.dev') },
]
const automaticOptions = [
  { value: 'enabled', label: t('settings.update.enabled') },
  { value: 'disabled', label: t('settings.update.disabled') },
]
const mirrorsChanged = computed(() => mirrorText.value !== status.value?.github_mirrors?.join('\n'))
const busy = ref(false)
const error = ref('')
const checkboxKey = ref(0)
const automaticChanging = computed(() => ['pending', 'running'].includes(status.value?.automatic_state ?? ''))
const updating = computed(() => automaticChanging.value || ['pending', 'running'].includes(status.value?.state ?? ''))
let timer: ReturnType<typeof setInterval> | undefined

async function load(): Promise<void> {
  try {
    const next = await http.get<UpdateStatus>(endpoint)
    if (!status.value || !mirrorsChanged.value) mirrorText.value = (next.github_mirrors ?? []).join('\n')
    status.value = next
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

function saveChannels(patch: Partial<Pick<UpdateStatus, 'channel' | 'default_agent_channel' | 'default_agent_automatic' | 'github_mirrors'>>): void {
  void run(async () => {
    status.value = await http.patch<UpdateStatus>(`${endpoint}/channels`, patch)
    if (patch.channel !== undefined) checked.value = undefined
    if (patch.github_mirrors !== undefined) mirrorText.value = status.value.github_mirrors.join('\n')
  })
}

function saveMirrors(): void {
  saveChannels({ github_mirrors: mirrorText.value.split('\n').map((line) => line.trim()).filter(Boolean) })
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
      <div class="master-update__summary">
        <span class="master-update__version">{{ t('settings.update.current') }}: v{{ status.version }}</span>
        <PkCheckbox
          :key="checkboxKey"
          :model-value="status.automatic"
          :disabled="busy || !status.available || updating"
          :label="t('settings.update.automatic')"
          @update:model-value="setAutomatic"
        />
        <div class="master-update__actions">
          <PkButton variant="outline" :disabled="busy || updating" @click="check">
            {{ t('settings.update.check') }}
          </PkButton>
          <PkButton :disabled="busy || updating || !status.available" @click="update">
            {{ t('settings.update.manual') }}
          </PkButton>
        </div>
        <span v-if="!status.available" class="master-update__status">{{ t('settings.update.unavailable') }}</span>
        <span v-if="automaticChanging || status.automatic_state === 'failed'" class="master-update__status">
          {{ t('settings.update.automaticStates.' + status.automatic_state) }}
        </span>
        <span v-if="status.state !== 'idle'" class="master-update__status">{{ t('settings.update.states.' + status.state) }}</span>
        <span v-if="checked" class="master-update__status">
          {{ checked.latest ? t(checked.update_available ? 'settings.update.newVersion' : 'settings.update.latest', { version: checked.latest }) : t('settings.update.noRelease') }}
        </span>
      </div>
      <div class="master-update__fields">
        <div class="master-update__field">
          <label for="master-update-channel">{{ t('settings.update.masterChannel') }}</label>
          <PkSelect id="master-update-channel" :model-value="status.channel" :options="channelOptions" :disabled="busy || updating" @update:model-value="saveChannels({ channel: $event })" />
        </div>
        <div class="master-update__field">
          <label for="default-agent-update-channel">{{ t('settings.update.defaultAgentChannel') }}</label>
          <PkSelect id="default-agent-update-channel" :model-value="status.default_agent_channel ?? 'stable'" :options="channelOptions" :disabled="busy" @update:model-value="saveChannels({ default_agent_channel: $event })" />
        </div>
        <div class="master-update__field">
          <label for="default-agent-auto-update">{{ t('settings.update.defaultAgentAutomatic') }}</label>
          <PkSelect id="default-agent-auto-update" :model-value="status.default_agent_automatic ? 'enabled' : 'disabled'" :options="automaticOptions" :disabled="busy" @update:model-value="saveChannels({ default_agent_automatic: $event === 'enabled' })" />
        </div>
      </div>
      <div class="master-update__field">
        <label for="github-mirror-priority">{{ t('settings.update.githubMirrors') }}</label>
        <PkTextarea id="github-mirror-priority" v-model="mirrorText" :disabled="busy" :placeholder="t('settings.update.githubMirrorsPlaceholder')" :rows="4" />
        <div class="master-update__actions">
          <PkButton variant="outline" :disabled="busy || !mirrorsChanged" @click="saveMirrors">{{ t('settings.update.saveMirrors') }}</PkButton>
        </div>
      </div>
    </template>
    <p v-else-if="!error">{{ t('settings.update.loading') }}</p>
    <p v-if="error" role="alert">{{ error }}</p>
  </section>
</template>

<style scoped>
.master-update {
  display: grid;
  gap: var(--pk-space-3);
  margin-bottom: var(--pk-space-6);
}
.master-update__summary {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--pk-space-3);
}
.master-update__status {
  color: var(--pk-muted-foreground);
  font-size: var(--pk-text-base);
}
.master-update__fields {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 200px), 1fr));
  gap: var(--pk-space-4);
}
.master-update__field {
  display: grid;
  gap: var(--pk-space-2);
}
.master-update__actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--pk-space-2);
}
</style>
