/* 可点击卡片内部交互控件与外部 Portal 事件判定 */

const INTERACTIVE_DESCENDANT_SELECTOR = [
  'a[href]',
  'button',
  'input',
  'select',
  'textarea',
  'label',
  '[role="button"]',
  '[role="checkbox"]',
  '[role="combobox"]',
  '[role="menuitem"]',
  '[role="tab"]',
].join(', ')

export function isFromInteractiveDescendant(
  target: EventTarget | null,
  currentTarget: EventTarget | null,
): boolean {
  if (!target || !currentTarget || target === currentTarget) {
    return false
  }
  const targetEl = target as Partial<Element>
  const currentEl = currentTarget as Partial<Element>
  if (typeof targetEl.closest !== 'function' || typeof currentEl.contains !== 'function') {
    return false
  }
  // Portal 渲染到卡片 DOM 之外的内容（如弹窗、下拉菜单）经 Vue 事件冒泡到此，直接忽略
  if (!currentEl.contains(targetEl as Node)) {
    return true
  }
  const interactive = targetEl.closest(INTERACTIVE_DESCENDANT_SELECTOR)
  return interactive !== null && interactive !== currentTarget && currentEl.contains(interactive)
}
