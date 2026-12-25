import { cleanup, render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { loadedTab, resetGlobals } from '../../test/helpers';
import CommitReportDialog from './CommitReportDialog.svelte';

beforeEach(resetGlobals);
afterEach(() => {
  cleanup();
  resetGlobals();
  vi.restoreAllMocks();
});

async function setup(opts: Parameters<typeof loadedTab>[1] = {}) {
  const ctx = await loadedTab('tab-ariadna', { confirm: () => true, ...opts });
  const onclose = vi.fn();
  // El commit tiene que existir en el repo del mock: se toma el primero del historial.
  const page = await ctx.api.logPage('tab-ariadna', 0, 1, null, null, 'all');
  const commit = page[0]!;
  const report = vi.spyOn(ctx.api, 'aiCommitReport');
  render(CommitReportDialog, { props: { tab: ctx.tab, commit, onclose } });
  return { ...ctx, commit, report, onclose };
}

describe('CommitReportDialog · modelo y esfuerzo', () => {
  it('al abrir pregunta modelo y esfuerzo sin lanzar el informe', async () => {
    const { report } = await setup();
    expect(await screen.findByTestId('ai-run-options')).toBeInTheDocument();
    expect(await screen.findByTestId('ai-run-start')).toBeInTheDocument();
    expect(report).not.toHaveBeenCalled();
  });

  it('envía el proveedor, el modelo y el esfuerzo elegidos', async () => {
    const { report, commit } = await setup();
    const model = await screen.findByTestId('ai-run-model');
    await userEvent.selectOptions(model, 'opus');
    await userEvent.selectOptions(screen.getByTestId('ai-run-effort'), 'high');
    await userEvent.click(screen.getByTestId('ai-run-start'));
    await waitFor(() =>
      expect(report).toHaveBeenCalledWith('tab-ariadna', commit.sha, {
        provider: 'claude',
        model: 'opus',
        effort: 'high'
      })
    );
    expect(await screen.findByTestId('report-body')).toBeInTheDocument();
  });

  it('un modelo no válido en «Otro…» desactiva el inicio', async () => {
    await setup();
    const model = await screen.findByTestId('ai-run-model');
    await userEvent.selectOptions(model, '__other');
    const name = await screen.findByTestId('ai-run-model-name');
    await userEvent.type(name, 'modelo no válido');
    await waitFor(() => expect(screen.getByTestId('ai-run-start')).toBeDisabled());
    expect(screen.getByRole('alert')).toHaveTextContent('Nombre no válido');
  });

  it('tras un error, «Reintentar» vuelve a preguntar', async () => {
    const { report, onclose } = await setup({ scenario: 'ai-quota' });
    await userEvent.click(await screen.findByTestId('ai-run-start'));
    const dialog = screen.getByTestId('report-dialog');
    await within(dialog).findByRole('alert');
    expect(report).toHaveBeenCalledTimes(1);

    await userEvent.click(within(dialog).getByRole('button', { name: 'Reintentar' }));
    expect(await screen.findByTestId('ai-run-options')).toBeInTheDocument();
    expect(await screen.findByTestId('ai-run-start')).toBeInTheDocument();
    expect(onclose).not.toHaveBeenCalled();
  });
});
