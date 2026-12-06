<script setup lang="ts">
import {
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuPortal,
  DropdownMenuRoot,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from 'reka-ui'
import { ChevronRight, Copy, Ellipsis, FileText, Settings, Terminal } from '@lucide/vue'
import { text as t } from '../../copy'
import { PkButton } from '../../ui'
import type { InstallCommandOs } from '../servers'

defineProps<{
  /** 仅 supports_terminal 为 true 时可用；未知与不支持同样禁用 */
  terminalEnabled: boolean
}>()

const emit = defineEmits<{
  terminal: []
  config: []
  'view-config': []
  installCommand: [os: InstallCommandOs]
}>()

</script>

<template>
  <DropdownMenuRoot>
    <DropdownMenuTrigger as-child>
      <PkButton
        variant="outline"
        icon-only
        :aria-label="t('servers.actions.moreActions')"
      >
        <Ellipsis
          :size="16"
          aria-hidden="true"
        />
      </PkButton>
    </DropdownMenuTrigger>

    <DropdownMenuPortal>
      <DropdownMenuContent
        class="pk-row-menu__content"
        align="end"
        :side-offset="6"
        :collision-padding="8"
      >
        <DropdownMenuItem
          class="pk-row-menu__item"
          :disabled="!terminalEnabled"
          @select="emit('terminal')"
        >
          <span class="pk-row-menu__item-main">
            <Terminal
              :size="15"
              class="pk-row-menu__icon"
              aria-hidden="true"
            />
            <span class="pk-row-menu__label">{{ t('servers.actions.terminal') }}</span>
          </span>
        </DropdownMenuItem>

        <DropdownMenuItem
          class="pk-row-menu__item"
          @select="emit('config')"
        >
          <span class="pk-row-menu__item-main">
            <Settings
              :size="15"
              class="pk-row-menu__icon"
              aria-hidden="true"
            />
            <span class="pk-row-menu__label">{{ t('servers.actions.config') }}</span>
          </span>
        </DropdownMenuItem>

        <DropdownMenuItem
          class="pk-row-menu__item"
          @select="emit('view-config')"
        >
          <span class="pk-row-menu__item-main">
            <FileText
              :size="15"
              class="pk-row-menu__icon"
              aria-hidden="true"
            />
            <span class="pk-row-menu__label">{{ t('servers.actions.viewConfig') }}</span>
          </span>
        </DropdownMenuItem>

        <DropdownMenuSub>
          <DropdownMenuSubTrigger class="pk-row-menu__item">
            <span class="pk-row-menu__item-main">
              <Copy
                :size="15"
                class="pk-row-menu__icon"
                aria-hidden="true"
              />
              <span class="pk-row-menu__label">{{ t('servers.actions.installCommand') }}</span>
            </span>
            <ChevronRight
              :size="14"
              class="pk-row-menu__chevron"
              aria-hidden="true"
            />
          </DropdownMenuSubTrigger>

          <DropdownMenuPortal>
            <DropdownMenuSubContent
              class="pk-row-menu__content"
              :side-offset="4"
              :collision-padding="8"
            >
              <DropdownMenuItem
                class="pk-row-menu__item"
                @select="emit('installCommand', 'linux')"
              >
                <span class="pk-row-menu__label">{{ t('servers.actions.installLinux') }}</span>
              </DropdownMenuItem>
              <DropdownMenuItem
                class="pk-row-menu__item"
                @select="emit('installCommand', 'windows')"
              >
                <span class="pk-row-menu__label">{{ t('servers.actions.installWindows') }}</span>
              </DropdownMenuItem>
            </DropdownMenuSubContent>
          </DropdownMenuPortal>
        </DropdownMenuSub>
      </DropdownMenuContent>
    </DropdownMenuPortal>
  </DropdownMenuRoot>
</template>

<style>
.pk-row-menu__content {
  z-index: 1100;
  min-width: min(148px, calc(100vw - 16px));
  max-width: calc(100vw - 16px);
  max-height: min(320px, var(--reka-dropdown-menu-content-available-height));
  overflow-y: auto;
  padding: var(--pk-space-1);
  background-color: var(--pk-card);
  color: var(--pk-foreground);
  border: 1px solid var(--pk-border);
  border-radius: var(--pk-radius-md);
  box-shadow: var(--pk-dialog-shadow);
}

.pk-row-menu__item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--pk-space-3);
  padding: 6px var(--pk-space-2);
  border-radius: var(--pk-radius-sm);
  font-size: var(--pk-text-base);
  line-height: 1.4;
  color: var(--pk-foreground);
  cursor: pointer;
  user-select: none;
  outline: none;
}

.pk-row-menu__item[data-highlighted],
.pk-row-menu__item[data-state='open'] {
  background-color: var(--pk-hover-bg);
}

.pk-row-menu__item[data-disabled] {
  opacity: 0.45;
  cursor: not-allowed;
}

.pk-row-menu__item-main {
  display: inline-flex;
  align-items: center;
  gap: var(--pk-space-2);
  min-width: 0;
}

.pk-row-menu__icon,
.pk-row-menu__chevron {
  flex-shrink: 0;
  color: var(--pk-muted-foreground);
}

.pk-row-menu__label {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
