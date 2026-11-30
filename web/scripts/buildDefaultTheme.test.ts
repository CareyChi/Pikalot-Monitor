import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { inflateRawSync } from 'node:zlib'
import { describe, expect, test } from 'vitest'
import { buildDefaultThemePackage, createZipBuffer } from './buildDefaultTheme'

interface ParsedZipEntry {
  name: string
  method: number
  data: Buffer
}

/** 最小 ZIP 解析器，验证中央目录与本地文件头一致且可完整解压 */
function parseZipEntries(zip: Buffer): ParsedZipEntry[] {
  const eocdOffset = zip.lastIndexOf(Buffer.from([0x50, 0x4b, 0x05, 0x06]))
  expect(eocdOffset).toBeGreaterThanOrEqual(0)

  const totalEntries = zip.readUInt16LE(eocdOffset + 10)
  const cdOffset = zip.readUInt32LE(eocdOffset + 16)
  const results: ParsedZipEntry[] = []

  let cursor = cdOffset
  for (let i = 0; i < totalEntries; i += 1) {
    expect(zip.readUInt32LE(cursor)).toBe(0x02014b50)
    const method = zip.readUInt16LE(cursor + 10)
    const compSize = zip.readUInt32LE(cursor + 20)
    const uncompSize = zip.readUInt32LE(cursor + 24)
    const nameLen = zip.readUInt16LE(cursor + 28)
    const extraLen = zip.readUInt16LE(cursor + 30)
    const commentLen = zip.readUInt16LE(cursor + 32)
    const localOffset = zip.readUInt32LE(cursor + 42)
    const name = zip.subarray(cursor + 46, cursor + 46 + nameLen).toString('utf8')

    expect(zip.readUInt32LE(localOffset)).toBe(0x04034b50)
    const localNameLen = zip.readUInt16LE(localOffset + 26)
    const localExtraLen = zip.readUInt16LE(localOffset + 28)
    const dataStart = localOffset + 30 + localNameLen + localExtraLen
    const rawPayload = zip.subarray(dataStart, dataStart + compSize)
    const data = method === 8 ? inflateRawSync(rawPayload) : Buffer.from(rawPayload)
    expect(data.length).toBe(uncompSize)

    results.push({ name, method, data })
    cursor += 46 + nameLen + extraLen + commentLen
  }

  return results
}

describe('内置默认主题导出包构建（H03）', () => {
  test('createZipBuffer 拒绝路径穿越与绝对路径条目', () => {
    expect(() => createZipBuffer([{ name: '../evil.js', data: Buffer.from('x') }])).toThrow()
    expect(() => createZipBuffer([{ name: '/abs.js', data: Buffer.from('x') }])).toThrow()
    expect(() => createZipBuffer([{ name: 'a\\b.js', data: Buffer.from('x') }])).toThrow()
  })

  test('buildDefaultThemePackage 生成标准 zip，包含 theme.json、index.js、style.css，且外置 vue 与 @pikalot/theme-sdk', async () => {
    const webDir = resolve(import.meta.dirname, '..')
    const built = await buildDefaultThemePackage(webDir)
    const zipBytes = readFileSync(built.zipPath)
    const entries = parseZipEntries(zipBytes)
    const byName = new Map(entries.map((item) => [item.name, item]))

    expect(byName.has('theme.json')).toBe(true)
    expect(byName.has('index.js')).toBe(true)
    expect(byName.has('style.css')).toBe(true)

    const manifest = JSON.parse(byName.get('theme.json')!.data.toString('utf8')) as {
      id: string
      sdkVersion: string
      requires: string[]
      optional: string[]
    }
    expect(manifest.id).toBe('default')
    expect(manifest.sdkVersion).toBe('1.0')
    expect(manifest.requires).toEqual([])
    expect(manifest.optional).toEqual(['traffic', 'netcard'])

    const indexJs = byName.get('index.js')!.data.toString('utf8')
    // Vue 与主题 SDK 作为外部 ES 模块导入，不打进包内
    expect(indexJs).toMatch(/from\s*["']vue["']/)
    expect(indexJs).toMatch(/from\s*["']@pikalot\/theme-sdk["']/)
    // 不包含 theme-sdk 内部实现标识与绝对路径
    expect(indexJs).not.toContain('pikalot-theme-context')
    expect(indexJs).not.toContain('/data/v1/live.json')
    expect(indexJs).not.toContain(webDir)
    expect(indexJs).not.toContain(webDir.replace(/\\/g, '/'))

    const styleCss = byName.get('style.css')!.data.toString('utf8')
    expect(styleCss).toContain('.pk-theme')
    expect(styleCss).toContain('.pk-default-card')
  })
})
