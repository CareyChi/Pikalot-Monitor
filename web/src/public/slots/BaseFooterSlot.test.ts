import { createSSRApp, h, ref } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { describe, expect, test } from 'vitest'
import defaultThemeManifest from '../../themes/default/theme.json'
import { PUBLIC_HOST_KEY, type PublicThemeHost, type PublicThemeStatus } from '../themeHost'
import BaseFooterSlot from './BaseFooterSlot.vue'

function makeHostStub(options: {
  panelVersion?: string | null
  themeStatus?: PublicThemeStatus
  themeName?: string
  themeVersion?: string
  hasThemeMeta?: boolean
} = {}): PublicThemeHost {
  const hasThemeMeta = options.hasThemeMeta ?? true
  return {
    panelVersion: ref(options.panelVersion ?? null),
    themeStatus: ref<PublicThemeStatus>(options.themeStatus ?? 'ready'),
    themeContext: {
      hostTheme: ref(
        hasThemeMeta
          ? {
              id: 'default',
              name: options.themeName ?? '默认主题',
              version: options.themeVersion ?? '0.1.0',
              sdkVersion: '1.0',
              assetsBase: null,
              fallbackEnabled: false,
              loadError: null,
            }
          : null,
      ),
    },
  } as unknown as PublicThemeHost
}

async function renderFooter(host: PublicThemeHost): Promise<string> {
  const app = createSSRApp({
    provide: {
      [PUBLIC_HOST_KEY as symbol]: host,
    },
    render: () => h(BaseFooterSlot),
  })
  return renderToString(app)
}

describe('BaseFooterSlot（宿主页脚，docs/ui.md §3.5）', () => {
  test('游客模式：左侧显示版权与项目名，不显示面板版本；右侧显示主题名与版本', async () => {
    const html = await renderFooter(
      makeHostStub({
        panelVersion: null,
        themeName: '默认主题',
        themeVersion: '0.1.0',
      }),
    )

    expect(html).toContain('© Pikalot Monitor')
    expect(html).not.toContain('pk-footer__version')
    expect(html).toContain('默认主题')
    expect(html).toContain('0.1.0')
  })

  test('已登录模式：左侧版权后附加面板版本号', async () => {
    const html = await renderFooter(
      makeHostStub({
        panelVersion: 'v1.2.3',
        themeName: '自定义主题',
        themeVersion: '2.0.0',
      }),
    )

    expect(html).toContain('© Pikalot Monitor')
    expect(html).toContain('pk-footer__version')
    expect(html).toContain('v1.2.3')
    expect(html).toContain('自定义主题')
    expect(html).toContain('2.0.0')
  })

  test('主题回退状态：右侧显示内置默认主题名称与版本', async () => {
    const html = await renderFooter(
      makeHostStub({
        themeStatus: 'fallback',
        themeName: '失败主题',
        themeVersion: '9.9.9',
      }),
    )

    expect(html).toContain(defaultThemeManifest.name)
    expect(html).toContain(defaultThemeManifest.version)
    expect(html).not.toContain('失败主题')
  })
})
