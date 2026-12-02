import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { loadedTab, resetGlobals } from '../../test/helpers';
import type { Snapshot } from '$lib/api/types';

beforeEach(resetGlobals);
afterEach(resetGlobals);

type Refresh = (tabId: string, includeIgnored?: boolean) => Promise<Snapshot | null>;

/** Sustituye `refresh` por uno controlado a mano (el mock siempre devuelve un snapshot). */
function controlarRefresh(tab: { api: { refresh: Refresh } }) {
  const llamadas: { resolve: (s: Snapshot | null) => void; includeIgnored?: boolean }[] = [];
  const original = tab.api.refresh.bind(tab.api);
  const espia = vi.fn((tabId: string, includeIgnored?: boolean) => {
    return new Promise<Snapshot | null>((resolve) => {
      llamadas.push({ resolve, includeIgnored });
    });
  });
  tab.api.refresh = espia as unknown as Refresh;
  return { espia, llamadas, original };
}

describe('TabState · interruptor «Ignorados»', () => {
  it('dos pulsaciones seguidas: solo se aplica la última, aunque las respuestas lleguen al revés', async () => {
    const { tab } = await loadedTab();
    const { llamadas } = controlarRefresh(tab as unknown as { api: { refresh: Refresh } });
    const snap = await tab.api.getSnapshot(tab.id);

    const primero = tab.setShowIgnored(true);
    const segundo = tab.setShowIgnored(false);
    expect(llamadas).toHaveLength(2);

    // Las respuestas llegan en orden inverso: primero la de la pulsación vieja (y además con un
    // número de revisión MÁS ALTO, para que aplicarla se note en el resultado).
    const viejo = { ...snap, revision: 9002 } as Snapshot;
    const nuevo = { ...snap, revision: 9001 } as Snapshot;
    llamadas[0]!.resolve(viejo);
    await Promise.resolve();
    llamadas[1]!.resolve(nuevo);
    await Promise.all([primero, segundo]);

    // Vale la última pulsación, y el snapshot aplicado es el suyo (no el de la anterior).
    expect(tab.showIgnored).toBe(false);
    expect(tab.snapshot?.revision).toBe(9001);
  });

  it('un `null` transitorio se reintenta y acaba aplicándose', async () => {
    const { tab } = await loadedTab();
    const { llamadas } = controlarRefresh(tab as unknown as { api: { refresh: Refresh } });
    const snap = await tab.api.getSnapshot(tab.id);

    const p = tab.setShowIgnored(true);
    llamadas[0]!.resolve(null);
    await new Promise((r) => setTimeout(r, 300)); // primer reintento (250 ms)
    expect(llamadas).toHaveLength(2);
    llamadas[1]!.resolve({ ...snap, revision: 9100 } as Snapshot);
    await p;

    expect(tab.showIgnored).toBe(true);
    expect(tab.snapshot?.revision).toBe(9100);
  });

  it('si todos los intentos vienen `null`, el siguiente refresco vuelve a pedir los ignorados', async () => {
    const { tab } = await loadedTab();
    const { llamadas } = controlarRefresh(tab as unknown as { api: { refresh: Refresh } });

    const p = tab.setShowIgnored(true);
    expect(llamadas).toHaveLength(1);
    llamadas[0]!.resolve(null);
    await new Promise((r) => setTimeout(r, 300));
    expect(llamadas).toHaveLength(2);
    llamadas[1]!.resolve(null);
    await new Promise((r) => setTimeout(r, 600));
    expect(llamadas).toHaveLength(3);
    llamadas[2]!.resolve(null);
    await p;

    // El interruptor queda como lo pidió el usuario; la omisión se compensa en el refresco normal.
    expect(tab.showIgnored).toBe(true);
    const siguiente = vi.fn(async (_tabId: string, _includeIgnored?: boolean) => null);
    (tab.api as unknown as { refresh: unknown }).refresh = siguiente;
    await tab.refresh();
    expect(siguiente.mock.calls[0]?.[1]).toBe(true);
  });

  it('apagar ignorados con null (reintentos agotados) → el siguiente refresco normal lo aplica', async () => {
    const { tab } = await loadedTab();
    const { llamadas } = controlarRefresh(tab as unknown as { api: { refresh: Refresh } });
    const snap = await tab.api.getSnapshot(tab.id);

    // Encender con los tres intentos en `null`: queda activado pero sin aplicar.
    const encender = tab.setShowIgnored(true);
    llamadas[0]!.resolve(null);
    await new Promise((r) => setTimeout(r, 300));
    llamadas[1]!.resolve(null);
    await new Promise((r) => setTimeout(r, 600));
    llamadas[2]!.resolve(null);
    await encender;
    expect(tab.showIgnored).toBe(true);

    // Apagar con los tres intentos en `null` otra vez: queda apagado pero sin aplicar.
    const apagar = tab.setShowIgnored(false);
    expect(llamadas).toHaveLength(4);
    llamadas[3]!.resolve(null);
    await new Promise((r) => setTimeout(r, 300));
    llamadas[4]!.resolve(null);
    await new Promise((r) => setTimeout(r, 600));
    llamadas[5]!.resolve(null);
    await apagar;
    expect(tab.showIgnored).toBe(false);

    // El refresco normal debe reenviar el valor ACTUAL (`false`), no `true`.
    const siguiente = vi.fn(async (_tabId: string, _includeIgnored?: boolean) => ({
      ...snap,
      revision: 9200
    }) as Snapshot);
    (tab.api as unknown as { refresh: unknown }).refresh = siguiente;
    await tab.refresh();
    expect(siguiente.mock.calls[0]).toEqual(['tab-ariadna', false]);
    // El snapshot se aplicó de verdad (revisión nueva) y el interruptor sigue apagado.
    expect(tab.snapshot?.revision).toBe(9200);
    expect(tab.showIgnored).toBe(false);

    // Con la marca ya limpia, el siguiente refresco vuelve a ir con UN solo argumento.
    await tab.refresh();
    expect(siguiente.mock.calls[1]).toHaveLength(1);
    expect(siguiente.mock.calls[1]?.[0]).toBe('tab-ariadna');
  });

  it('encender ignorados con null (reintentos agotados) → el siguiente refresco normal reenvía `true` y al aplicarse limpia la marca', async () => {
    const { tab } = await loadedTab();
    const { llamadas } = controlarRefresh(tab as unknown as { api: { refresh: Refresh } });
    const snap = await tab.api.getSnapshot(tab.id);

    const p = tab.setShowIgnored(true);
    llamadas[0]!.resolve(null);
    await new Promise((r) => setTimeout(r, 300));
    llamadas[1]!.resolve(null);
    await new Promise((r) => setTimeout(r, 600));
    llamadas[2]!.resolve(null);
    await p;
    expect(tab.showIgnored).toBe(true);

    const siguiente = vi.fn(async (_tabId: string, _includeIgnored?: boolean) => ({
      ...snap,
      revision: 9300
    }) as Snapshot);
    (tab.api as unknown as { refresh: unknown }).refresh = siguiente;
    await tab.refresh();
    // Reenvía `true` (el valor actual) y el snapshot se aplica.
    expect(siguiente.mock.calls[0]).toEqual(['tab-ariadna', true]);
    expect(tab.snapshot?.revision).toBe(9300);
    expect(tab.showIgnored).toBe(true);

    // Aplicado el snapshot, la marca se limpia: el siguiente refresco va sin segundo argumento.
    await tab.refresh();
    expect(siguiente.mock.calls[1]).toHaveLength(1);
    expect(siguiente.mock.calls[1]?.[0]).toBe('tab-ariadna');
  });
});
