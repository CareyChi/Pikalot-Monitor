<script setup lang="ts">
import type { BillingView } from './billing'
import type { DefaultThemeMessages } from './locales'

defineProps<{
  billing: BillingView
  messages: DefaultThemeMessages
}>()
</script>

<template>
  <div class="pk-default-billing">
    <span
      v-if="billing.amount.kind === 'free'"
      class="pk-default-billing__amount pk-default-billing__amount--free"
    >
      {{ messages.billingFree }}
    </span>
    <span
      v-else-if="billing.amount.kind === 'payg'"
      class="pk-default-billing__amount pk-default-billing__amount--payg"
    >
      {{ messages.billingPayg }}
    </span>
    <span
      v-else-if="billing.amount.kind === 'price'"
      class="pk-default-billing__amount pk-default-billing__amount--price"
    >
      {{ messages.billingPrice(billing.amount.text) }}
    </span>

    <span
      v-if="billing.status.kind === 'permanent'"
      class="pk-default-billing__status"
    >
      {{ messages.billingPermanent }}
    </span>
    <span
      v-else-if="billing.status.kind === 'error'"
      class="pk-default-billing__status pk-default-billing__status--danger"
    >
      {{ messages.billingCalcError }}
    </span>
    <span
      v-else-if="billing.status.kind === 'expired'"
      class="pk-default-billing__status pk-default-billing__status--danger"
    >
      {{ messages.billingExpiredDays(billing.status.days) }}
    </span>
    <template v-else-if="billing.status.kind === 'active'">
      <span class="pk-default-billing__status">
        {{ messages.billingRemainingDays(billing.status.days) }}
      </span>
      <span class="pk-default-billing__track">
        <span
          class="pk-default-billing__fill"
          :class="`pk-default-billing__fill--${billing.status.level}`"
          :style="{ width: `${Math.round(billing.status.ratio * 1000) / 10}%` }"
        />
      </span>
    </template>
  </div>
</template>
