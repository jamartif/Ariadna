import { cleanup, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { readFileSync } from 'node:fs';
import { expectNoSeriousViolations } from '../test/axe';
import { loadedTab, resetGlobals } from '../test/helpers';
import Workspace from './components/Workspace.svelte';
import workspaceSource from './components/Workspace.svelte?raw';
import prDetailSource from './components/PrDetail.svelte?raw';
import prFilesSource from './components/PrFiles.svelte?raw';
import branchRailSource from './components/BranchRail.svelte?raw';
import changesPanelSource from './components/ChangesPanel.svelte?raw';
import diffViewSource from './components/DiffView.svelte?raw';
import conflictEditorSource from './components/ConflictEditor.svelte?raw';

const baseCss = readFileSync('src/lib/styles/base.css', 'utf8');

/**
 * Cobertura automatizable de ventana estrecha (720 px CSS ≈ 200 % de zoom) y de las reglas
 * de colores forzados. jsdom no aplica media queries ni simula el modo de alto contraste del
 * sistema: las reglas se comprueban en el CSS y el reflujo real queda para E2E/manual.
 */
beforeEach(resetGlobals);
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  resetGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, 'clientWidth');
});

describe('accesibilidad: zoom 200 %', () => {
  it('a 720 px CSS el espacio de trabajo apila vistas, contrae el riel y pasa axe', async () => {
    const original = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'clientWidth');
    Object.defineProperty(HTMLElement.prototype, 'clientWidth', {
      configurable: true,
      get: () => 720
    });
    try {
      const { tab } = await loadedTab();
      const { container } = render(Workspace, { props: { tab, onclose: vi.fn(), onlocate: vi.fn() } });
      const shell = container.querySelector('.shell');
      await waitFor(() => expect(shell).toHaveClass('stacked'));
      expect(await screen.findByRole('button', { name: 'Expandir el riel de ramas' })).toBeInTheDocument();
      await expectNoSeriousViolations(document.body, ['aria-allowed-role']);
    } finally {
      if (original) Object.defineProperty(HTMLElement.prototype, 'clientWidth', original);
      else Reflect.deleteProperty(HTMLElement.prototype, 'clientWidth');
    }
  });

  it('las pantallas críticas conservan reglas de ventana baja para zoom alto', () => {
    expect(workspaceSource).toContain('const NARROW = 840');
    expect(workspaceSource).toContain('.shell.stacked');
    expect(prDetailSource).toContain('@media (max-height: 620px)');
    expect(prFilesSource).toContain('@media (max-height: 620px)');
    expect(conflictEditorSource).toContain('zoom 200 %');
  });
});

describe('accesibilidad: colores forzados', () => {
  it('la base define foco, bordes y controles con colores del sistema', () => {
    expect(baseCss).toContain('@media (forced-colors: active)');
    expect(baseCss).toContain('outline: 2px solid Highlight');
    expect(baseCss).toContain('forced-color-adjust: none');
    expect(baseCss).toContain('HighlightText');
    expect(baseCss).toContain('GrayText');
  });

  it.each([
    ['riel de ramas', branchRailSource],
    ['cambios', changesPanelSource],
    ['diff', diffViewSource],
    ['editor de conflictos', conflictEditorSource],
    ['detalle de PR', prDetailSource],
    ['archivos de PR', prFilesSource]
  ])('%s mantiene una regla explícita para forced-colors', (_name, source) => {
    expect(source).toContain('@media (forced-colors: active)');
    expect(source).toMatch(/Highlight|CanvasText|ButtonText|GrayText/);
  });
});
