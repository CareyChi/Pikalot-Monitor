import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, posix, resolve } from 'node:path'
import { crc32, deflateRawSync } from 'node:zlib'
import vue from '@vitejs/plugin-vue'
import { build, type Plugin } from 'vite'

export interface ZipEntry {
  name: string
  data: Uint8Array
}

const ZIP_UTF8_FLAG = 0x0800
const ZIP_VERSION_20 = 20
// 固定 DOS 时间戳（1980-01-01 00:00:00），保证构建产物确定且不泄露本机时间
const ZIP_DOS_TIME = 0
const ZIP_DOS_DATE = 0x0021

function assertSafeZipEntryName(name: string): void {
  if (
    !name ||
    name.startsWith('/') ||
    name.includes('\\') ||
    name.includes('\0') ||
    posix.normalize(name).startsWith('..')
  ) {
    throw new Error(`非法的主题包条目路径: ${name}`)
  }
}

/** 将内存条目打包为标准 PKZIP（2.0，UTF-8 文件名，Deflate/Store）字节流 */
export function createZipBuffer(entries: ReadonlyArray<ZipEntry>): Buffer {
  const sorted = [...entries].sort((a, b) => a.name.localeCompare(b.name, 'en'))
  const localParts: Buffer[] = []
  const centralParts: Buffer[] = []
  let offset = 0

  for (const entry of sorted) {
    assertSafeZipEntryName(entry.name)
    const nameBytes = Buffer.from(entry.name, 'utf8')
    const raw = Buffer.from(entry.data)
    const checksum = crc32(raw) >>> 0
    const deflated = deflateRawSync(raw)
    const useDeflate = deflated.length < raw.length
    const method = useDeflate ? 8 : 0
    const payload = useDeflate ? deflated : raw

    const localHeader = Buffer.alloc(30)
    localHeader.writeUInt32LE(0x04034b50, 0)
    localHeader.writeUInt16LE(ZIP_VERSION_20, 4)
    localHeader.writeUInt16LE(ZIP_UTF8_FLAG, 6)
    localHeader.writeUInt16LE(method, 8)
    localHeader.writeUInt16LE(ZIP_DOS_TIME, 10)
    localHeader.writeUInt16LE(ZIP_DOS_DATE, 12)
    localHeader.writeUInt32LE(checksum, 14)
    localHeader.writeUInt32LE(payload.length, 18)
    localHeader.writeUInt32LE(raw.length, 22)
    localHeader.writeUInt16LE(nameBytes.length, 26)
    localHeader.writeUInt16LE(0, 28)

    localParts.push(localHeader, nameBytes, payload)

    const centralHeader = Buffer.alloc(46)
    centralHeader.writeUInt32LE(0x02014b50, 0)
    centralHeader.writeUInt16LE(ZIP_VERSION_20, 4)
    centralHeader.writeUInt16LE(ZIP_VERSION_20, 6)
    centralHeader.writeUInt16LE(ZIP_UTF8_FLAG, 8)
    centralHeader.writeUInt16LE(method, 10)
    centralHeader.writeUInt16LE(ZIP_DOS_TIME, 12)
    centralHeader.writeUInt16LE(ZIP_DOS_DATE, 14)
    centralHeader.writeUInt32LE(checksum, 16)
    centralHeader.writeUInt32LE(payload.length, 20)
    centralHeader.writeUInt32LE(raw.length, 24)
    centralHeader.writeUInt16LE(nameBytes.length, 28)
    centralHeader.writeUInt16LE(0, 30)
    centralHeader.writeUInt16LE(0, 32)
    centralHeader.writeUInt16LE(0, 34)
    centralHeader.writeUInt16LE(0, 36)
    centralHeader.writeUInt32LE(0, 38)
    centralHeader.writeUInt32LE(offset, 42)

    centralParts.push(centralHeader, nameBytes)
    offset += localHeader.length + nameBytes.length + payload.length
  }

  const centralDir = Buffer.concat(centralParts)
  const eocd = Buffer.alloc(22)
  eocd.writeUInt32LE(0x06054b50, 0)
  eocd.writeUInt16LE(0, 4)
  eocd.writeUInt16LE(0, 6)
  eocd.writeUInt16LE(sorted.length, 8)
  eocd.writeUInt16LE(sorted.length, 10)
  eocd.writeUInt32LE(centralDir.length, 12)
  eocd.writeUInt32LE(offset, 16)
  eocd.writeUInt16LE(0, 20)

  return Buffer.concat([...localParts, centralDir, eocd])
}

function externalizeThemeSdkPlugin(webDir: string): Plugin {
  const sdkDir = resolve(webDir, 'src/theme-sdk')
  const sdkEntry = resolve(sdkDir, 'index.ts')

  return {
    name: 'pikalot-externalize-theme-sdk',
    enforce: 'pre',
    resolveId(source, importer) {
      if (source === 'vue' || source === '@pikalot/theme-sdk') {
        return { id: source, external: true }
      }
      if (importer && source.startsWith('.')) {
        const cleanImporter = importer.split('?')[0]
        const resolvedPath = resolve(dirname(cleanImporter), source)
        if (resolvedPath === sdkDir || resolvedPath === sdkEntry) {
          return { id: '@pikalot/theme-sdk', external: true }
        }
      }
      return null
    },
  }
}

export interface BuiltThemePackage {
  zipPath: string
  entries: ZipEntry[]
}

/** 构建内置默认主题的独立导出包（zip），输出至 web/dist-theme/default-theme.zip */
export async function buildDefaultThemePackage(webDir: string): Promise<BuiltThemePackage> {
  const themeDir = resolve(webDir, 'src/themes/default')
  const entryFile = resolve(themeDir, 'index.ts')
  const manifestFile = resolve(themeDir, 'theme.json')
  const outDir = resolve(webDir, 'dist-theme')
  const zipPath = resolve(outDir, 'default-theme.zip')

  const prevNodeEnv = process.env.NODE_ENV
  process.env.NODE_ENV = 'production'
  let result: Awaited<ReturnType<typeof build>>
  try {
    result = await build({
      configFile: false,
      mode: 'production',
      root: webDir,
      logLevel: 'warn',
      plugins: [externalizeThemeSdkPlugin(webDir), vue({ isProduction: true })],
      build: {
        write: false,
        minify: true,
        cssCodeSplit: false,
        sourcemap: false,
        assetsDir: 'assets',
        lib: {
          entry: entryFile,
          formats: ['es'],
          fileName: () => 'index.js',
          cssFileName: 'style',
        },
        rollupOptions: {
          external: ['vue', '@pikalot/theme-sdk'],
          output: {
            assetFileNames: (assetInfo) => {
              const names = assetInfo.names ?? (assetInfo.name ? [assetInfo.name] : [])
              if (names.some((n) => n.endsWith('.css'))) {
                return 'style.css'
              }
              return 'assets/[name]-[hash][extname]'
            },
            chunkFileNames: 'assets/[name]-[hash].js',
          },
        },
      },
    })
  } finally {
    if (prevNodeEnv === undefined) {
      delete process.env.NODE_ENV
    } else {
      process.env.NODE_ENV = prevNodeEnv
    }
  }

  const outputs = Array.isArray(result) ? result : [result]
  const entries: ZipEntry[] = [
    {
      name: 'theme.json',
      data: readFileSync(manifestFile),
    },
  ]

  let hasIndexJs = false
  let hasStyleCss = false

  for (const output of outputs) {
    if (!('output' in output)) continue
    for (const item of output.output) {
      const normalizedName = item.fileName.replace(/\\/g, '/')
      if (item.type === 'chunk') {
        const bytes = Buffer.from(item.code, 'utf8')
        if (normalizedName === 'index.js') {
          hasIndexJs = true
        }
        entries.push({ name: normalizedName, data: bytes })
      } else {
        const bytes =
          typeof item.source === 'string' ? Buffer.from(item.source, 'utf8') : Buffer.from(item.source)
        if (normalizedName === 'style.css') {
          hasStyleCss = true
        }
        entries.push({ name: normalizedName, data: bytes })
      }
    }
  }

  if (!hasIndexJs || !hasStyleCss) {
    throw new Error(
      `默认主题导出包缺少必需文件（index.js=${String(hasIndexJs)}, style.css=${String(hasStyleCss)}）`,
    )
  }

  const normalizedWebDir = webDir.replace(/\\/g, '/')
  for (const entry of entries) {
    if (entry.name.endsWith('.js') || entry.name.endsWith('.css') || entry.name.endsWith('.json')) {
      const text = Buffer.from(entry.data).toString('utf8')
      if (text.includes(webDir) || text.includes(normalizedWebDir)) {
        const idx = Math.max(text.indexOf(webDir), text.indexOf(normalizedWebDir))
        const snippet = text.slice(Math.max(0, idx - 60), idx + 120)
        throw new Error(`默认主题导出包文件 ${entry.name} 包含绝对路径: ${snippet}`)
      }
    }
  }

  const zipBuffer = createZipBuffer(entries)
  mkdirSync(outDir, { recursive: true })
  writeFileSync(zipPath, zipBuffer)

  return {
    zipPath,
    entries,
  }
}
