import { resolve } from 'node:path'
import { brotliCompressSync, gzipSync } from 'node:zlib'
import vue from '@vitejs/plugin-vue'
import { defineConfig, type Plugin } from 'vite'
import { buildDefaultThemePackage } from './scripts/buildDefaultTheme'

function outputModules(): Plugin {
  return {
    name: 'output-modules',
    enforce: 'post',
    generateBundle(_options, bundle) {
      const chunks = Object.values(bundle).filter((item) => item.type === 'chunk')
      const vueModule = chunks.find((item) => item.isEntry && item.name === 'vue')
      const sdkModule = chunks.find((item) => item.isEntry && item.name === 'theme-sdk')
      if (!vueModule || !sdkModule) {
        throw new Error('缺少独立的 vue 或 theme-sdk 入口产物，无法生成 import map')
      }
      const html = bundle['index.html']
      if (html?.type === 'asset') {
        html.source = String(html.source)
          .replace('/node_modules/vue/dist/vue.esm-browser.js', `/${vueModule.fileName}`)
          .replace('/src/theme-sdk/index.ts', `/${sdkModule.fileName}`)
      }
      for (const item of Object.values(bundle)) {
        if (item.type !== 'asset' && item.type !== 'chunk') continue
        if (!/\.(html|js|css|json|svg)$/.test(item.fileName)) continue
        const data = item.type === 'chunk' ? item.code : item.source
        const bytes = typeof data === 'string' ? Buffer.from(data) : data
        this.emitFile({ type: 'asset', fileName: `${item.fileName}.br`, source: brotliCompressSync(bytes) })
        this.emitFile({ type: 'asset', fileName: `${item.fileName}.gz`, source: gzipSync(bytes) })
      }
    },
    async closeBundle() {
      await buildDefaultThemePackage(import.meta.dirname)
    },
  }
}

export default defineConfig({
  base: '/',
  plugins: [vue(), outputModules()],
  server: {
    proxy: Object.fromEntries(['/api', '/data', '/themes'].map((path) => [path, { target: 'http://localhost:8008', ws: true }])),
  },
  build: {
    // 国旗 SVG（flag-icons）不内联进 CSS，其余资源沿用默认内联阈值
    assetsInlineLimit: (filePath) => (filePath.includes('flag-icons') ? false : undefined),
    rollupOptions: {
      preserveEntrySignatures: 'strict',
      input: {
        main: resolve(import.meta.dirname, 'index.html'),
        vue: resolve(import.meta.dirname, 'node_modules/vue/dist/vue.esm-browser.prod.js'),
        'theme-sdk': resolve(import.meta.dirname, 'src/theme-sdk/index.ts'),
      },
      external: ['vue'],
    },
  },
})
