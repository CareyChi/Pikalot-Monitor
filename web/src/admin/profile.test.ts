import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createSSRApp, h } from 'vue'
import { createMemoryHistory, createRouter } from 'vue-router'
import { renderToString, type SSRContext } from 'vue/server-renderer'
import { createPinia, setActivePinia, type Pinia } from 'pinia'
import { ApiError, useSessionStore } from '../shared'
import { i18n } from '../i18n'
import ProfileEditDialog, { type ProfileEditPayload } from './components/ProfileEditDialog.vue'
import ProfilePage, { type ProfileData } from './pages/ProfilePage.vue'

vi.mock('reka-ui', async (importOriginal) => {
  const actual = await importOriginal<typeof import('reka-ui')>()
  return {
    ...actual,
    DialogPortal: {
      name: 'DialogPortal',
      setup(_props: unknown, { slots }: { slots: { default?: () => unknown } }) {
        return () => slots.default?.()
      },
    },
  }
})

const mockHttp = {
  get: vi.fn(),
  patch: vi.fn(),
}

vi.mock('./http', () => ({
  useAdminHttp: () => mockHttp,
}))

interface ProfilePageSetupState {
  loadProfile: () => Promise<void>
  handleEditSubmit: (payload: ProfileEditPayload) => Promise<void>
  editOpen: boolean
}

interface ProfileEditDialogSetupState {
  form: {
    username: string
    old_password: string
    new_password: string
    reject_password: boolean
  }
  handleSubmit: () => void
  handleOpenChange: (value: boolean) => void
}

function collectRenderedHtml(mainHtml: string, ssrContext: SSRContext): string {
  const teleportHtml = ssrContext.teleports
    ? Object.values(ssrContext.teleports).join('')
    : ''
  return `${mainHtml}${teleportHtml}`
}

let activePinia: Pinia

async function renderProfilePageWithSetup(
  setupAction?: (vm: ProfilePageSetupState) => Promise<void> | void,
): Promise<string> {
  const app = createSSRApp({
    render: () => h(ProfilePage),
  })
  app.use(activePinia)
  app.use(i18n)
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [{ path: '/admin/profile', component: { render: () => null } }],
  })
  await router.push('/admin/profile')
  app.use(router)
  app.mixin({
    async serverPrefetch() {
      const internal = (this as unknown as { $?: { type?: unknown; setupState?: unknown } }).$
      if (internal?.type === ProfilePage && internal.setupState && setupAction) {
        await setupAction(internal.setupState as ProfilePageSetupState)
      }
    },
  })

  const ssrContext: SSRContext = {}
  const html = await renderToString(app, ssrContext)
  return collectRenderedHtml(html, ssrContext)
}

describe('ProfilePage & ProfileEditDialog', () => {
  beforeEach(() => {
    activePinia = createPinia()
    setActivePinia(activePinia)
    i18n.global.locale.value = 'zh-CN'
    mockHttp.get.mockReset()
    mockHttp.patch.mockReset()
  })

  it('renders loading state on initial mount, then renders profile data or load error', async () => {
    const initialHtml = await renderProfilePageWithSetup()
    expect(initialHtml).toContain('profile-page__state')

    const profileFixture: ProfileData = {
      id: 1,
      username: 'alice',
      role: 'admin',
      ip: '192.0.2.10',
      server_count: 3,
      reject_password: false,
      oauth_bindings: ['github'],
    }
    mockHttp.get.mockResolvedValueOnce(profileFixture)

    const loadedHtml = await renderProfilePageWithSetup(async (vm) => {
      await vm.loadProfile()
    })
    expect(loadedHtml).toContain('alice')
    expect(loadedHtml).toContain('192.0.2.10')
    expect(loadedHtml).toContain('github')

    mockHttp.get.mockRejectedValueOnce(
      new ApiError({
        status: 500,
        code: 'INTERNAL_ERROR',
        message: 'Failed to load profile',
      }),
    )

    const errorHtml = await renderProfilePageWithSetup(async (vm) => {
      await vm.loadProfile()
    })
    expect(errorHtml).toContain('Failed to load profile')
    expect(errorHtml).toContain('重试')
  })

  it('submits only modified fields and omits empty new_password in ProfileEditDialog', async () => {
    const submittedPayloads: ProfileEditPayload[] = []
    let dialogVm: ProfileEditDialogSetupState | null = null

    const app = createSSRApp({
      render: () =>
        h(ProfileEditDialog, {
          open: true,
          initialUsername: 'alice',
          initialRejectPassword: false,
          submitting: false,
          errorMessage: '',
          fieldErrors: {},
          onSubmit: (payload: ProfileEditPayload) => {
            submittedPayloads.push(payload)
          },
        }),
    })
    app.use(i18n)
    app.mixin({
      created() {
        const internal = (this as unknown as { $?: { type?: unknown; setupState?: unknown } }).$
        if (internal?.type === ProfileEditDialog && internal.setupState) {
          dialogVm = internal.setupState as ProfileEditDialogSetupState
        }
      },
    })

    await renderToString(app)
    expect(dialogVm).not.toBeNull()

    // 未修改用户名、新密码为空时，不发送 username 与 new_password
    dialogVm!.form.old_password = 'old-secret'
    dialogVm!.form.new_password = ''
    dialogVm!.form.reject_password = true
    dialogVm!.handleSubmit()

    expect(submittedPayloads[0]).toEqual({
      old_password: 'old-secret',
      reject_password: true,
    })
    expect('username' in submittedPayloads[0]).toBe(false)
    expect('new_password' in submittedPayloads[0]).toBe(false)

    // 修改用户名并填写新密码时，包含对应字段
    dialogVm!.form.username = 'bob'
    dialogVm!.form.new_password = 'new-secret-password'
    dialogVm!.handleSubmit()

    expect(submittedPayloads[1]).toEqual({
      username: 'bob',
      old_password: 'old-secret',
      new_password: 'new-secret-password',
      reject_password: true,
    })
  })

  it('clears session and triggers admin unauthorized redirect after ProfilePage save succeeds', async () => {
    const onAdminUnauthorized = vi.fn()
    const session = useSessionStore()
    session.configure({ onAdminUnauthorized })

    mockHttp.get.mockResolvedValueOnce({
      id: 1,
      username: 'alice',
      role: 'admin',
      ip: '192.0.2.10',
      server_count: 1,
      reject_password: false,
      oauth_bindings: [],
    })
    mockHttp.patch.mockResolvedValueOnce(undefined)

    const payload: ProfileEditPayload = {
      old_password: 'old-secret',
      reject_password: false,
    }

    await renderProfilePageWithSetup(async (vm) => {
      await vm.loadProfile()
      await vm.handleEditSubmit(payload)
    })

    expect(mockHttp.patch).toHaveBeenCalledWith('/api/v1/profile', payload)
    expect(session.isAuthenticated).toBe(false)
    expect(onAdminUnauthorized).toHaveBeenCalledTimes(1)
  })

  it('displays VALIDATION_FAILED field errors in ProfileEditDialog through ProfilePage', async () => {
    mockHttp.get.mockResolvedValueOnce({
      id: 1,
      username: 'alice',
      role: 'admin',
      ip: '192.0.2.10',
      server_count: 1,
      reject_password: false,
      oauth_bindings: [],
    })
    mockHttp.patch.mockRejectedValueOnce(
      new ApiError({
        status: 422,
        code: 'VALIDATION_FAILED',
        message: 'Validation failed',
        fields: {
          old_password: 'invalid',
          new_password: 'too_short',
        },
      }),
    )

    const html = await renderProfilePageWithSetup(async (vm) => {
      await vm.loadProfile()
      vm.editOpen = true
      await vm.handleEditSubmit({
        old_password: 'wrong',
        new_password: '123',
        reject_password: false,
      })
    })

    expect(html).toContain('请检查输入内容')
    expect(html).toContain('invalid')
    expect(html).toContain('too_short')
  })

  it('disables buttons and inputs and blocks closing when ProfileEditDialog is submitting', async () => {
    const onUpdateOpen = vi.fn()
    let dialogVm: ProfileEditDialogSetupState | null = null

    const app = createSSRApp({
      render: () =>
        h(ProfileEditDialog, {
          open: true,
          initialUsername: 'alice',
          initialRejectPassword: false,
          submitting: true,
          errorMessage: '',
          fieldErrors: {},
          'onUpdate:open': onUpdateOpen,
        }),
    })
    app.use(i18n)
    app.mixin({
      created() {
        const internal = (this as unknown as { $?: { type?: unknown; setupState?: unknown } }).$
        if (internal?.type === ProfileEditDialog && internal.setupState) {
          dialogVm = internal.setupState as ProfileEditDialogSetupState
        }
      },
    })

    const ssrContext: SSRContext = {}
    const mainHtml = await renderToString(app, ssrContext)
    const html = collectRenderedHtml(mainHtml, ssrContext)
    expect(html).toContain('disabled')
    expect(html).toContain('关闭')
    expect(html).toContain('提交中...')

    dialogVm!.handleOpenChange(false)
    expect(onUpdateOpen).not.toHaveBeenCalled()
  })
})
