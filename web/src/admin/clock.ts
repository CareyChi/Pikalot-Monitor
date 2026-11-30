import { onMounted, onUnmounted, ref, type Ref } from 'vue'

/** 格式化为 12 小时制时刻（如 6:56 AM），使用浏览器本地时区 */
export function formatClock12h(date: Date): string {
  const rawHours = date.getHours()
  const period = rawHours >= 12 ? 'PM' : 'AM'
  const hours = rawHours % 12 || 12
  const minutes = String(date.getMinutes()).padStart(2, '0')
  return `${hours}:${minutes} ${period}`
}

export function useAdminClock(): Readonly<Ref<string>> {
  const currentTime = ref(formatClock12h(new Date()))
  let timer: ReturnType<typeof setInterval> | null = null

  function tick() {
    currentTime.value = formatClock12h(new Date())
  }

  onMounted(() => {
    tick()
    timer = setInterval(tick, 15_000)
  })

  onUnmounted(() => {
    if (timer !== null) {
      clearInterval(timer)
      timer = null
    }
  })

  return currentTime
}
