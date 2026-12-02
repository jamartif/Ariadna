import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { TabState } from './tab.svelte';
import { loadedTab as loadAriadna, mockApi, resetGlobals, waitFor } from '../../test/helpers';
import { HistoryController } from './history.svelte';

beforeEach(resetGlobals);
afterEach(resetGlobals);

/** Pestaña del repo simulado con 1 500 commits (se abre desde recientes). */
async function loadedTab(id: string) {
  if (id !== 'tab-gigante') return loadAriadna(id);
  const api = mockApi();
  const res = await api.openRepository('/home/javie/proyectos/monorepo-gigante');
  const tab = new TabState(api, res.tab);
  await tab.attach();
  await tab.load();
  return { api, tab };
}

describe('HistoryController · rama pinchada', () => {
  it('pinchar A y luego B con una carga en curso: se queda la punta de B', async () => {
    const { tab, api } = await loadedTab('tab-gigante');
    const h = new HistoryController(tab, 500);
    h.setScope('all');
    await waitFor(() => !h.loading && h.commits.length > 0);
    // Dos puntas que aún no están cargadas: para llegar a ellas hay que paginar, y la segunda
    // pulsación llega mientras la primera está paginando.
    const profundo = await api.logPage(tab.id, 500, 5, null, null, 'all');
    const a = profundo[0]!;
    const b = profundo[1]!;
    const primera = h.focusBranch('rama-a', a.sha);
    const segunda = h.focusBranch('rama-b', b.sha);
    await Promise.all([primera, segunda]);
    // Solo la última pulsación manda: ni la selección ni el desplazamiento se quedan en A.
    expect(h.ref).toBe('rama-b');
    expect(h.selected?.sha).toBe(b.sha);
    expect(h.reveal?.sha).toBe(b.sha);
  });

  it('en «Rama actual» pide el historial de esa rama; en el grafo completo selecciona su punta', async () => {
    const { tab, api } = await loadedTab('tab-gigante');
    const h = new HistoryController(tab, 50);
    h.setScope('current');
    await waitFor(() => !h.loading && h.commits.length > 0);
    await h.focusBranch('develop');
    expect(h.ref).toBe('develop');
    expect(api.__logScopes().at(-1)).toBe('ref:develop');
    await h.focusBranch(null);
    expect(api.__logScopes().at(-1)).toBe('current');

    h.setScope('all');
    await waitFor(() => !h.loading);
    const tip = h.commits[3]!;
    await h.focusBranch('feature/x', tip.sha);
    expect(h.selected?.sha).toBe(tip.sha);
    expect(h.reveal?.sha).toBe(tip.sha);
  });
});

describe('HistoryController', () => {
  it('carga la primera página, selecciona el primer commit y trae sus archivos', async () => {
    const { tab } = await loadedTab('tab-gigante');
    const h = new HistoryController(tab, 50);
    await h.reload();
    expect(h.commits).toHaveLength(50);
    expect(h.hasMore).toBe(true);
    expect(h.rows).toHaveLength(50);
    expect(h.selected?.sha).toBe(h.commits[0]?.sha);
    expect(h.files.length).toBeGreaterThan(0);
    expect(h.file).toBe(h.files[0]);
  });

  it('pagina sin duplicados ni huecos y el grafo crece con ella', async () => {
    const { tab } = await loadedTab('tab-gigante');
    const h = new HistoryController(tab, 100);
    await h.reload();
    await h.loadMore();
    await h.loadMore();
    expect(h.commits).toHaveLength(300);
    expect(new Set(h.commits.map((c) => c.sha)).size).toBe(300);
    expect(h.rows).toHaveLength(300);
    expect(h.graphWidth).toBeGreaterThan(1);
  });

  it('llega al final: hasMore pasa a falso y no pide más', async () => {
    const { tab, api } = await loadedTab('tab-ariadna');
    const h = new HistoryController(tab, 100);
    await h.reload();
    expect(h.hasMore).toBe(false);
    const calls: number[] = [];
    const orig = api.logPage.bind(api);
    api.logPage = async (...a) => (calls.push(a[1]), orig(...a));
    await h.loadMore();
    expect(calls).toEqual([]);
  });

  it('buscar filtra en todo el historial, quita el grafo y limpia al vaciar la búsqueda', async () => {
    const { tab } = await loadedTab('tab-gigante');
    const h = new HistoryController(tab, 40);
    await h.reload();
    h.query = 'tarea-7';
    await h.reload();
    expect(h.commits.length).toBeGreaterThan(0);
    expect(h.commits.every((c) => c.subject.includes('tarea-7'))).toBe(true);
    expect(h.rows).toHaveLength(0);
    h.query = '';
    await h.reload();
    expect(h.rows).toHaveLength(40);
  });

  it('una respuesta vieja no pisa a la nueva', async () => {
    const { tab, api } = await loadedTab('tab-gigante');
    const h = new HistoryController(tab, 20);
    const orig = api.logPage.bind(api);
    let first = true;
    api.logPage = async (...a) => {
      const slow = first;
      first = false;
      const res = await orig(...a);
      if (slow) await new Promise((r) => setTimeout(r, 30));
      return res;
    };
    h.query = 'tarea-1';
    const a = h.reload();
    h.query = 'tarea-2';
    const b = h.reload();
    await Promise.all([a, b]);
    expect(h.commits.every((c) => c.subject.includes('tarea-2'))).toBe(true);
  });

  it('mover la selección con el teclado y cambiar de archivo', async () => {
    const { tab } = await loadedTab('tab-gigante');
    const h = new HistoryController(tab, 30);
    await h.reload();
    await h.move(1);
    expect(h.selected?.sha).toBe(h.commits[1]?.sha);
    await h.move(-5);
    expect(h.selected?.sha).toBe(h.commits[0]?.sha);
    await waitFor(() => expect(h.files.length).toBeGreaterThan(0));
    h.selectFile(h.files.length - 1);
    expect(h.fileIndex).toBe(h.files.length - 1);
    h.selectFile(99);
    expect(h.fileIndex).toBe(h.files.length - 1);
  });

  it('un error de la API queda en `error` sin romper la lista', async () => {
    const { tab, api } = await loadedTab('tab-ariadna');
    const h = new HistoryController(tab, 20);
    api.logPage = async () => {
      throw { code: 'COMMAND_FAILED', message: 'git falló' };
    };
    await h.reload();
    expect(h.error?.message).toBe('git falló');
    expect(h.loading).toBe(false);
  });
});

describe('HistoryController · carga en curso', () => {
  it('un `loadMore` que no arranca carga nueva no pisa el `inflight` en curso', async () => {
    const { tab, api } = await loadedTab('tab-gigante');
    const h = new HistoryController(tab, 100);
    await h.reload();
    // Paginación lenta: deja la primera en vuelo el tiempo justo para que la segunda intente pisarla.
    const orig = api.logPage.bind(api);
    api.logPage = async (...a) => {
      const res = await orig(...a);
      await new Promise((r) => setTimeout(r, 30));
      return res;
    };
    // Se espía el privado `inflight` para comprobar qué promesa queda registrada.
    const ref = h as unknown as { inflight: Promise<void> | null };
    const primera = h.loadMore();
    const enVuelo = ref.inflight;
    expect(enVuelo).toBeInstanceOf(Promise);
    const segunda = h.loadMore(); // `loadingMore` ya está en true: el guard la descarta.
    expect(ref.inflight).toBe(enVuelo); // no ha pisado la promesa de la carga de verdad
    await Promise.all([primera, segunda]);
    expect(ref.inflight).toBeNull(); // se limpia cuando acaba la carga real
    expect(h.commits).toHaveLength(200); // la segunda llamada no paginó dos veces
  });

  it('focusBranch abandona al pasar el tope aunque la carga en curso no termine nunca', async () => {
    const { tab } = await loadedTab('tab-gigante');
    const h = new HistoryController(tab, 50);
    await h.reload();
    vi.useFakeTimers();
    try {
      // Carga colgada: una promesa que nunca se resuelve (vía cast porque `inflight` es privado).
      // Sin la carrera contra `deadline`, `waitIdle` se quedaría esperándola para siempre.
      (h as unknown as { inflight: Promise<void> | null }).inflight = new Promise(() => {});
      const enfocado = h.focusBranch('rama-colgada', 'sha-que-no-existe');
      // Se avanza el reloj más allá de FOCUS_WAIT_MS: `waitIdle` debe cortar por `deadline`.
      await vi.advanceTimersByTimeAsync(11_000);
      await enfocado; // resuelve: no se cuelga esperando a la promesa rota
      expect(h.reveal).toBeNull();
      expect(h.selected?.sha).toBe(h.commits[0]?.sha);
    } finally {
      vi.useRealTimers();
    }
  });
});
