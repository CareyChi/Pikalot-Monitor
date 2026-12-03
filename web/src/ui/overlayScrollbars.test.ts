import { describe, expect, it } from 'vitest'
import { scrollbarGeometry } from './overlayScrollbars'

describe('覆盖式滚动条几何', () => {
  it('按可视比例确定滑块长度和位置', () => {
    expect(scrollbarGeometry(100, 400, 0, 100)).toEqual({ start: 0, length: 25, travel: 75 })
    expect(scrollbarGeometry(100, 400, 150, 100)).toEqual({ start: 37.5, length: 25, travel: 75 })
    expect(scrollbarGeometry(100, 400, 300, 100)).toEqual({ start: 75, length: 25, travel: 75 })
  })

  it('长内容使用最小滑块长度，短轨道仍可拖动', () => {
    expect(scrollbarGeometry(100, 10000, 9900, 100)).toEqual({ start: 80, length: 20, travel: 80 })
    expect(scrollbarGeometry(100, 10000, 9900, 12)).toEqual({ start: 1, length: 11, travel: 1 })
  })

  it('限制弹性滚动造成的越界位置', () => {
    expect(scrollbarGeometry(100, 400, -20, 100).start).toBe(0)
    expect(scrollbarGeometry(100, 400, 320, 100).start).toBe(75)
  })
})
