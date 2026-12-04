import { inject, type InjectionKey, type Ref, type Component } from 'vue'
import type { NodeView, ListFilter, Summary } from './types'
export interface PublicPageContext {
  mode: Readonly<Ref<'guest' | 'auth'>>
  metaReady: Readonly<Ref<boolean>>
  loadError: Readonly<Ref<boolean>>
  themeStatus: Readonly<Ref<'loading' | 'ready' | 'fallback' | 'error'>>
  siteName: Readonly<Ref<string>>
  hideFooter: Readonly<Ref<boolean>>
  online: Readonly<Ref<number | null>>
  panelVersion: Readonly<Ref<string | null>>
  themeInfo: Readonly<Ref<{name: string; version: string} | null>>
  nodes: Readonly<Ref<NodeView[]>>
  filter: Readonly<Ref<ListFilter>>
  selectedRegion: Readonly<Ref<string>>
  searchQuery: Readonly<Ref<string>>
  filterResetVersion: Readonly<Ref<number>>
  summary: Readonly<Ref<Summary>>
  slots: Readonly<Ref<{NodeCard: Component; Overview: Component; Footer: Component}>>
  setSelectedRegion(region: string): void
  setSearchQuery(query: string): void
  clearHomeFilters(): void
}
export const PUBLIC_PAGE_KEY: InjectionKey<PublicPageContext> = Symbol('pikalot-public-page')
export function usePublicPage(): PublicPageContext {
  const page = inject(PUBLIC_PAGE_KEY)
  if (!page) throw new Error('Missing public page context')
  return page
}
