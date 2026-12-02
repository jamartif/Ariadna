import { waitFor } from '@testing-library/svelte';
import { createMockApi, type MockOptions } from '$lib/api/mockApi';
import { setLocale } from '$lib/i18n';
import { AppStore } from '$lib/stores/app.svelte';
import { resetMenuEcho } from '$lib/shortcuts/registry';
import { TabState } from '$lib/stores/tab.svelte';
import { settings } from '$lib/stores/settings.svelte';
import { toasts } from '$lib/stores/toasts.svelte';

export function mockApi(opts: MockOptions = {}) {
  return createMockApi({ latency: 0, confirm: () => true, ...opts });
}

/** Crea y carga el estado de una pestaña del repo simulado (`ariadna` por defecto). */
export async function loadedTab(tabId = 'tab-ariadna', opts: MockOptions = {}) {
  const api = mockApi(opts);
  const state = await api.appState();
  const info = state.tabs.find((t) => t.tabId === tabId);
  if (!info) throw new Error(`pestaña ${tabId} no existe en el mock`);
  const tab = new TabState(api, info);
  await tab.attach();
  await tab.load();
  return { api, tab };
}

export async function readyApp(opts: MockOptions = {}) {
  const api = mockApi(opts);
  const app = new AppStore(api);
  await app.init();
  return { api, app };
}

export function resetGlobals() {
  toasts.clear();
  // La ventana antieco del menú nativo es estado de módulo: sin esto, un Ctrl+T de una prueba
  // descarta el `tab.new` de la siguiente como si fuera su eco.
  resetMenuEcho();
  localStorage.clear();
  settings.theme = 'system';
  settings.density = 'comfortable';
  settings.language = 'es';
  // La vista del diff y la de la lista de cambios también son estado de módulo.
  settings.diffLayout = 'unified';
  settings.changesView = 'list';
  // El idioma es estado de módulo: se devuelve a español para que un test no contamine al resto.
  setLocale('es');
  document.documentElement.lang = 'es';
  document.documentElement.removeAttribute('data-theme');
  document.documentElement.removeAttribute('data-density');
}

export { waitFor };
