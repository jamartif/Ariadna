import { render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { TabState } from '$lib/stores/tab.svelte';
import { historyOf } from '$lib/stores/history.svelte';
import { loadedTab, mockApi, resetGlobals } from '../../test/helpers';
import HistoryDetail from './HistoryDetail.svelte';
import HistoryPanel from './HistoryPanel.svelte';

beforeEach(resetGlobals);
afterEach(resetGlobals);

async function setup(tabId = 'tab-ariadna') {
  const { tab, api } = await loadedTab(tabId);
  render(HistoryPanel, { props: { tab } });
  render(HistoryDetail, { props: { tab } });
  return { tab, api };
}

describe('Historial', () => {
  it('lista los commits con autor, fecha relativa, hash corto y refs', async () => {
    const { tab } = await setup();
    const list = await screen.findByRole('listbox', { name: 'Lista de commits' });
    await waitFor(() => expect(within(list).getAllByRole('option').length).toBeGreaterThan(3));
    const first = within(list).getAllByRole('option')[0]!;
    const c = historyOf(tab).commits[0]!;
    expect(first).toHaveTextContent(c.subject);
    expect(first).toHaveTextContent(c.authorName);
    expect(first).toHaveTextContent(c.sha.slice(0, 7));
    expect(first).toHaveTextContent('main');
    expect(first.querySelector('time')).not.toBeNull();
  });

  it('con clic derecho se puede crear una etiqueta en ese commit', async () => {
    const { tab } = await setup();
    const list = await screen.findByRole('listbox', { name: 'Lista de commits' });
    await waitFor(() => expect(within(list).getAllByRole('option').length).toBeGreaterThan(2));
    const second = within(list).getAllByRole('option')[1]!;
    const c = historyOf(tab).commits[1]!;

    await userEvent.pointer({ keys: '[MouseRight]', target: second });
    const menu = await screen.findByRole('menu', { name: 'Acciones del commit' });
    // El clic derecho también selecciona el commit sobre el que se actúa.
    expect(historyOf(tab).selected?.sha).toBe(c.sha);

    await userEvent.click(within(menu).getByRole('menuitem', { name: 'Crear etiqueta…' }));
    const dlg = await screen.findByTestId('tag-dialog');
    expect(dlg).toHaveTextContent(c.sha.slice(0, 7));
  });

  it('seleccionar un commit muestra sus archivos y el diff', async () => {
    const { tab } = await setup();
    const list = await screen.findByRole('listbox', { name: 'Lista de commits' });
    await waitFor(() => expect(within(list).getAllByRole('option').length).toBeGreaterThan(2));
    const second = within(list).getAllByRole('option')[1]!;
    await userEvent.click(second);
    const h = historyOf(tab);
    expect(h.selected?.sha).toBe(h.commits[1]?.sha);
    expect(second).toHaveAttribute('aria-selected', 'true');
    const files = await screen.findByRole('listbox', { name: 'Archivos del commit' });
    expect(within(files).getAllByRole('option').length).toBeGreaterThan(0);
    // El diff del archivo seleccionado se pinta (líneas añadidas/borradas accesibles).
    expect(await screen.findByRole('region', { name: /Código de/ })).toBeInTheDocument();
    expect(screen.getByRole('heading', { level: 2, name: h.selected!.subject })).toBeInTheDocument();
  });

  it('las flechas mueven la selección', async () => {
    const { tab } = await setup();
    const list = await screen.findByRole('listbox', { name: 'Lista de commits' });
    await waitFor(() => expect(historyOf(tab).selected).not.toBeNull());
    list.focus();
    await userEvent.keyboard('{ArrowDown}{ArrowDown}');
    const h = historyOf(tab);
    await waitFor(() => expect(h.selected?.sha).toBe(h.commits[2]?.sha));
    await userEvent.keyboard('{ArrowUp}');
    await waitFor(() => expect(h.selected?.sha).toBe(h.commits[1]?.sha));
  });

  it('buscar filtra y avisa cuando no hay resultados', async () => {
    const { tab } = await setup();
    await waitFor(() => expect(historyOf(tab).commits.length).toBeGreaterThan(0));
    await userEvent.type(screen.getByRole('searchbox', { name: 'Buscar en el historial' }), 'zzz-no-existe');
    expect(await screen.findByText('Sin resultados')).toBeInTheDocument();
    expect(screen.getByText(/Ningún commit coincide con «zzz-no-existe»/)).toBeInTheDocument();
  });

  it('con un historial enorme solo se pintan unas pocas filas (virtualizado) y se pagina', async () => {
    const api = mockApi();
    const res = await api.openRepository('/home/javie/proyectos/monorepo-gigante');
    const tab = new TabState(api, res.tab);
    await tab.attach();
    await tab.load();
    render(HistoryPanel, { props: { tab } });
    const list = await screen.findByRole('listbox', { name: 'Lista de commits' });
    await waitFor(() => expect(historyOf(tab).commits.length).toBe(100));
    expect(within(list).getAllByRole('option').length).toBeLessThan(40);
    expect(list.querySelectorAll('svg.graph').length).toBeGreaterThan(0);
    expect(screen.getByText(/100\+? commits cargados/)).toBeInTheDocument();
  });

  it('por defecto pide el grafo completo y se puede acotar a la rama actual', async () => {
    const { tab, api } = await setup();
    const list = await screen.findByRole('listbox', { name: 'Lista de commits' });
    await waitFor(() => expect(within(list).getAllByRole('option').length).toBeGreaterThan(2));

    const scopes = (api as unknown as { __logScopes: () => string[] }).__logScopes();
    expect(scopes.length).toBeGreaterThan(0);
    expect(new Set(scopes)).toEqual(new Set(['all']));
    expect(screen.getByTestId('history-scope-all')).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByTestId('history-scope-current')).toHaveAttribute('aria-pressed', 'false');

    await userEvent.click(screen.getByTestId('history-scope-current'));
    await waitFor(() => {
      const after = (api as unknown as { __logScopes: () => string[] }).__logScopes();
      expect(after.at(-1)).toBe('current');
    });
    expect(screen.getByTestId('history-scope-current')).toHaveAttribute('aria-pressed', 'true');
    expect(historyOf(tab).scope).toBe('current');
  });

  it('un repo sin commits muestra el estado vacío', async () => {
    const { tab, api } = await loadedTab('tab-ariadna');
    api.logPage = async () => [];
    render(HistoryPanel, { props: { tab } });
    expect(await screen.findByText('Todavía no hay commits')).toBeInTheDocument();
  });

  it('el menú del commit genera un informe de cambios en Markdown y lo guarda solo al pedirlo', async () => {
    const { tab, api } = await setup();
    const list = await screen.findByRole('listbox', { name: 'Lista de commits' });
    await waitFor(() => expect(within(list).getAllByRole('option').length).toBeGreaterThan(2));
    const second = within(list).getAllByRole('option')[1]!;
    const c = historyOf(tab).commits[1]!;

    await userEvent.pointer({ keys: '[MouseRight]', target: second });
    const menu = await screen.findByRole('menu', { name: 'Acciones del commit' });
    await userEvent.click(within(menu).getByRole('menuitem', { name: 'Generar informe de cambios (.md)…' }));

    const dlg = await screen.findByTestId('report-dialog');
    // Antes de pulsar «Guardar» no se escribe nada.
    expect((api as unknown as { __reports: () => unknown[] }).__reports()).toHaveLength(0);

    await userEvent.click(await within(dlg).findByTestId('ai-run-start'));
    const body = await within(dlg).findByTestId('report-body');
    expect(body).toHaveTextContent('Qué cambia');
    expect(body).toHaveTextContent('Riesgos y zonas sensibles');
    expect(body).toHaveTextContent('Posibles bugs');
    expect(body).toHaveTextContent('Qué probar');

    await userEvent.click(within(dlg).getByTestId('report-save'));
    await waitFor(() => expect(within(dlg).getByTestId('report-saved')).toBeInTheDocument());
    const saved = (api as unknown as { __reports: () => { path: string; markdown: string }[] }).__reports();
    expect(saved).toHaveLength(1);
    expect(saved[0]!.path).toBe(`informes-cambios/${c.sha.slice(0, 7)}-informe.md`);
    expect(saved[0]!.markdown).toContain('## Qué cambia');
  });
});
