type Axis = 'x' | 'y'
type Bounds = { left: number; top: number; right: number; bottom: number }

export function scrollbarGeometry(viewport: number, content: number, offset: number, track: number) {
  const length = Math.min(track - 1, Math.max(20, track * viewport / content))
  const travel = track - length
  return { start: travel * Math.max(0, Math.min(1, offset / (content - viewport))), length, travel }
}

export function installOverlayScrollbars() {
  const root = document.documentElement
  const layer = document.createElement('div')
  layer.className = 'pk-scrollbar-layer'
  layer.setAttribute('aria-hidden', 'true')
  document.body.append(layer)

  const active = new Map<Element, number>()
  const bars = new Map<Element, Map<Axis, HTMLDivElement>>()
  let pointer: { x: number; y: number } | null = null
  let frame = 0
  let timer = 0
  let dragging: { element: Element; axis: Axis; pointer: number; origin: number; offset: number; ratio: number } | null = null

  function scrollable(element: Element, axis: Axis) {
    if (element.closest('.xterm')) return false
    const style = getComputedStyle(element)
    const overflow = axis === 'x' ? style.overflowX : style.overflowY
    const overflowed = axis === 'x'
      ? element.scrollWidth > element.clientWidth
      : element.scrollHeight > element.clientHeight
    if (!overflowed) return false
    if (element === root) {
      const bodyStyle = getComputedStyle(document.body)
      const effective = overflow === 'visible' ? (axis === 'x' ? bodyStyle.overflowX : bodyStyle.overflowY) : overflow
      return !/^(hidden|clip)$/.test(effective)
    }
    return /^(auto|scroll|overlay)$/.test(overflow)
  }

  function underlying(x: number, y: number) {
    return document.elementsFromPoint(x, y).find(element => !layer.contains(element))
  }

  function ancestors(target: Element | null | undefined) {
    const result: Element[] = []
    for (let element = target; element; element = element.parentElement) {
      if (scrollable(element, 'x') || scrollable(element, 'y')) result.push(element)
    }
    return result
  }

  function bounds(element: Element): Bounds {
    if (element === root) return { left: 0, top: 0, right: root.clientWidth, bottom: root.clientHeight }
    const rect = element.getBoundingClientRect()
    const sx = element instanceof HTMLElement && element.offsetWidth ? rect.width / element.offsetWidth : 1
    const sy = element instanceof HTMLElement && element.offsetHeight ? rect.height / element.offsetHeight : 1
    const left = rect.left + element.clientLeft * sx
    const top = rect.top + element.clientTop * sy
    return { left, top, right: left + element.clientWidth * sx, bottom: top + element.clientHeight * sy }
  }

  function clipping(element: Element): Bounds {
    const clip = bounds(root)
    for (let parent = element.parentElement; parent && parent !== root; parent = parent.parentElement) {
      const style = getComputedStyle(parent)
      const rect = bounds(parent)
      if (style.overflowX !== 'visible') {
        clip.left = Math.max(clip.left, rect.left)
        clip.right = Math.min(clip.right, rect.right)
      }
      if (style.overflowY !== 'visible') {
        clip.top = Math.max(clip.top, rect.top)
        clip.bottom = Math.min(clip.bottom, rect.bottom)
      }
    }
    return clip
  }

  function queue() {
    if (!frame) frame = requestAnimationFrame(render)
  }

  function reveal(element: Element) {
    active.set(element, performance.now() + 900)
    window.clearTimeout(timer)
    timer = window.setTimeout(queue, 910)
    queue()
  }

  function makeThumb(element: Element, axis: Axis) {
    const thumb = document.createElement('div')
    thumb.className = 'pk-scrollbar-thumb'
    thumb.dataset.axis = axis
    thumb.addEventListener('pointerdown', event => {
      if (event.button !== 0) return
      event.preventDefault()
      event.stopPropagation()
      const viewport = axis === 'x' ? element.clientWidth : element.clientHeight
      const content = axis === 'x' ? element.scrollWidth : element.scrollHeight
      dragging = {
        element, axis, pointer: event.pointerId,
        origin: axis === 'x' ? event.clientX : event.clientY,
        offset: axis === 'x' ? element.scrollLeft : element.scrollTop,
        ratio: (content - viewport) / Number(thumb.dataset.travel),
      }
      thumb.dataset.dragging = ''
      thumb.setPointerCapture(event.pointerId)
    })
    thumb.addEventListener('pointermove', event => {
      if (!dragging || dragging.pointer !== event.pointerId) return
      event.stopPropagation()
      if (event.pointerType !== 'touch') pointer = { x: event.clientX, y: event.clientY }
      const { origin, offset, ratio } = dragging
      if (axis === 'x') element.scrollTo({ left: offset + (event.clientX - origin) * ratio, behavior: 'instant' })
      else element.scrollTo({ top: offset + (event.clientY - origin) * ratio, behavior: 'instant' })
      reveal(element)
    })
    thumb.addEventListener('lostpointercapture', () => {
      dragging = null
      delete thumb.dataset.dragging
      reveal(element)
    })
    thumb.addEventListener('click', event => event.stopPropagation())
    thumb.addEventListener('wheel', event => {
      if (event.ctrlKey) return
      event.preventDefault()
      event.stopPropagation()
      const multiplier = event.deltaMode === 1 ? 16 : event.deltaMode === 2
        ? (axis === 'x' ? element.clientWidth : element.clientHeight) : 1
      const left = (event.deltaX || (axis === 'x' ? event.deltaY : 0)) * multiplier
      const top = (axis === 'y' ? event.deltaY : 0) * multiplier
      element.scrollBy({ left, top, behavior: 'instant' })
      reveal(element)
    }, { passive: false })
    layer.append(thumb)
    return thumb
  }

  function render() {
    frame = 0
    const now = performance.now()
    for (const [element, until] of active) if (until <= now || !element.isConnected) active.delete(element)
    const hovered = pointer ? ancestors(underlying(pointer.x, pointer.y)) : []
    const focused = document.activeElement !== document.body ? ancestors(document.activeElement) : []
    const visible = new Set([...active.keys(), ...focused, ...hovered, ...(dragging ? [dragging.element] : [])])
    for (const [element, axes] of bars) {
      if (!visible.has(element) || !element.isConnected) {
        axes.forEach(thumb => thumb.remove())
        bars.delete(element)
      }
    }
    for (const element of visible) {
      if (!element.isConnected) continue
      const { left, top, right, bottom } = bounds(element)
      const clip = clipping(element)
      const axes = bars.get(element) ?? new Map<Axis, HTMLDivElement>()
      bars.set(element, axes)
      const x = scrollable(element, 'x')
      const y = scrollable(element, 'y')
      for (const axis of ['x', 'y'] as const) {
        const horizontal = axis === 'x'
        const track = (horizontal ? right - left : bottom - top) - 4 - ((horizontal ? y : x) ? 8 : 0)
        const remove = () => { axes.get(axis)?.remove(); axes.delete(axis) }
        if (!(horizontal ? x : y) || track <= 1 || right - left < 8 || bottom - top < 8) {
          remove()
          continue
        }
        const viewport = horizontal ? element.clientWidth : element.clientHeight
        const content = horizontal ? element.scrollWidth : element.scrollHeight
        const rtl = horizontal && getComputedStyle(element).direction === 'rtl'
        const offset = horizontal ? element.scrollLeft + (rtl ? content - viewport : 0) : element.scrollTop
        const geometry = scrollbarGeometry(viewport, content, offset, track)
        const width = horizontal ? geometry.length : 8
        const height = horizontal ? 8 : geometry.length
        const px = horizontal ? left + 2 + geometry.start : right - 8
        const py = horizontal ? bottom - 8 : top + 2 + geometry.start
        const visibleLeft = Math.max(px, clip.left)
        const visibleTop = Math.max(py, clip.top)
        const visibleRight = Math.min(px + width, clip.right)
        const visibleBottom = Math.min(py + height, clip.bottom)
        const hit = underlying((visibleLeft + visibleRight) / 2, (visibleTop + visibleBottom) / 2)
        const exposed = visibleRight > visibleLeft && visibleBottom > visibleTop && hit && element.contains(hit)
        if (!exposed && dragging?.element !== element) {
          remove()
          continue
        }
        const thumb = axes.get(axis) ?? makeThumb(element, axis)
        axes.set(axis, thumb)
        thumb.dataset.travel = String(geometry.travel)
        thumb.style.width = `${width}px`
        thumb.style.height = `${height}px`
        thumb.style.transform = `translate(${px}px, ${py}px)`
        thumb.style.clipPath = `inset(${Math.max(0, clip.top - py)}px ${Math.max(0, px + width - clip.right)}px ${Math.max(0, py + height - clip.bottom)}px ${Math.max(0, clip.left - px)}px)`
        const color = getComputedStyle(element).getPropertyValue('--pk-foreground-hsl')
        thumb.style.setProperty('--pk-scrollbar-color', `hsl(${color} / 0.3)`)
        thumb.style.setProperty('--pk-scrollbar-active-color', `hsl(${color} / 0.55)`)
        let depth = 0
        for (let parent = element.parentElement; parent; parent = parent.parentElement) depth++
        thumb.style.zIndex = String(depth)
      }
    }
  }

  document.addEventListener('pointermove', event => {
    if (event.pointerType !== 'touch') pointer = { x: event.clientX, y: event.clientY }
    queue()
  }, { passive: true })
  root.addEventListener('pointerleave', () => { pointer = null; queue() })
  window.addEventListener('blur', () => { pointer = null; queue() })
  document.addEventListener('focusin', queue)
  document.addEventListener('focusout', queue)
  document.addEventListener('scroll', event => {
    const element = event.target === document ? root : event.target
    if (element instanceof Element && !element.closest('.xterm')) reveal(element)
    else queue()
  }, { capture: true, passive: true })
  window.addEventListener('resize', queue, { passive: true })
  document.addEventListener('load', queue, true)
  const observer = new MutationObserver(records => {
    if (records.some(record => !layer.contains(record.target))) queue()
  })
  observer.observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true })
  observer.observe(root, { attributes: true })
}
