import { cleanup, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import type { Snapshot, StatusEntry } from '$lib/api/types';
import { AppStore, HIBERNATE_AFTER_MS } from '$lib/stores/app.svelte';
import { TabState } from '$lib/stores/tab.svelte';
import { isGiant, truncateLine, LONG_LINE } from '$lib/util/diff';
import { buildOffsets, visibleRange } from '$lib/util/virtual';
import { loadedTab, mockApi, resetGlobals } from '../test/helpers';
import { statusEntries, syntheticDiff } from '../test/perfFixtures';
import ChangesPanel from './components/ChangesPanel.svelte';

/**
 * Fixtures sintéticos de NF-2, NF-4, NF-5 y NF-6. Comprueban que el código conserva las
 * garantías estructurales (virtualización, colapso, hibernación). Los tiempos reales de
 * arranque, pintado y scroll siguen necesitando la app empaquetada (`docs/rendimiento.md`).
 */
beforeEach(resetGlobals);
afterEach(() => {
  cleanup();
  resetGlobals();
});

function withEntries(snapshot: Snapshot, entries: StatusEntry[]): Snapshot {
  return {
    ...snapshot,
    revision: snapshot.revision + 1,
    status: { ...snapshot.status, entries }
  };
}

describe('rendimiento con fixtures sintéticos', () => {
  it('NF-2: 50 000 cambios no se pintan todos en la lista de archivos', async () => {
    const { tab } = await loadedTab();
    tab.applySnapshot(withEntries(tab.snapshot as Snapshot, statusEntries(50_000)));
    expect(tab.sections.unstaged).toHaveLength(50_000);

    const t0 = performance.now();
    render(ChangesPanel, { props: { tab } });
    const grid = screen.getByRole('grid');
    const elapsed = performance.now() - t0;
    const painted = screen.getAllByRole('row').length;
    console.info(`PERF NF-2 jsdom: ${elapsed.toFixed(1)} ms, ${painted} filas de 50 000`);

    expect(grid).toHaveAttribute('aria-rowcount', '50001');
    expect(painted).toBeGreaterThan(5);
    expect(painted).toBeLessThan(80);
    // Umbral de humo, no el objetivo de 300 ms de NF-2: ese exige una ventana real.
    expect(elapsed).toBeLessThan(5_000);
  });

  it('NF-4: 100 000 filas conservan una ventana visible constante a cualquier profundidad', () => {
    const offsets = buildOffsets(100_000, () => 28);
    const ranges = [0, 25_000, 50_000, 75_000, 99_900].map((i) =>
      visibleRange(offsets, i * 28, 700, 8)
    );
    for (const range of ranges) {
      expect(range.start).toBeGreaterThanOrEqual(0);
      expect(range.end - range.start).toBeLessThan(60);
    }
    console.info(`PERF NF-4 jsdom: ventanas ${ranges.map((r) => r.end - r.start).join(', ')} filas`);
  });

  it('NF-5: un diff de 200 000 líneas y una línea de 2 MB se colapsan y truncan', () => {
    const diff = syntheticDiff(200_000, 2_000_000);
    const t0 = performance.now();
    expect(isGiant(diff)).toBe(true);
    const line = diff.hunks[0]?.lines[0];
    expect(line).toBeDefined();
    expect(truncateLine(line?.text ?? '', false).text).toHaveLength(LONG_LINE);
    expect(truncateLine(line?.text ?? '', true).text).toHaveLength(2_000_000);
    console.info(`PERF NF-5 jsdom: ${(performance.now() - t0).toFixed(1)} ms`);
  });

  it('NF-6: 20 pestañas ocultas pueden liberar su estado pesado', async () => {
    let now = 1_000_000;
    const api = mockApi();
    const app = new AppStore(api, () => now);
    await app.init();
    for (const tab of [...app.repoTabs]) await app.close(tab.tabId);
    expect(app.repoTabs).toHaveLength(0);
    for (let i = 0; i < 20; i += 1) {
      const res = await api.openRepository(`/home/perf/repo-${i}`);
      app.adopt(res);
    }
    const ids = app.repoTabs.map((t) => t.tabId);
    expect(ids).toHaveLength(20);
    const tabs = ids.map((id) => app.tabState(id) as TabState);
    await waitFor(() => expect(tabs.every((tab) => tab.snapshot !== null)).toBe(true));

    app.activate(ids[0] as string);
    now += HIBERNATE_AFTER_MS + 1;
    const released = app.hibernateIdle();
    expect(released).toHaveLength(19);
    expect(tabs.filter((tab) => tab.snapshot === null)).toHaveLength(19);
    expect(tabs[0]?.snapshot).not.toBeNull();
    app.dispose();
  });
});
