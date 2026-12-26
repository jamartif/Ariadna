import { cleanup, render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { aiReviewReport } from '$lib/api/prReviewTypes';
import { toApiError } from '$lib/api/types';
import { check } from '$lib/api/validate';
import { aiReviewOf } from '$lib/stores/prReview.svelte';
import { resetGlobals } from '../../test/helpers';
import { AZ, prTab } from '../../test/prHelpers';
import PrDetail from './PrDetail.svelte';

beforeEach(resetGlobals);
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

/** Abre el detalle de una PR de Azure DevOps (el único proveedor con «Revisar con IA»). */
async function openAzure(id = 101, opts: Parameters<typeof prTab>[0] = {}) {
  const ctx = await prTab({ url: AZ, ...opts });
  render(PrDetail, { props: { tab: ctx.tab } });
  ctx.pr.select(id);
  await screen.findByRole('heading', { level: 2, name: new RegExp(`#${id}`) });
  await waitFor(() => expect(ctx.pr.detail).not.toBeNull());
  return ctx;
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const reviewOptions = { includeNits: false, minSeverity: 'minor' as const, language: null, selection: null };

describe('Revisar con IA: panel del informe (alpha.18)', () => {
  it('estado vacío con botón, y deshabilitado con motivo si la IA no está configurada', async () => {
    const ctx = await openAzure(101, { scenario: 'ai-disabled' });
    await waitFor(() => expect(ctx.tab.ai.state?.enabled).toBe(false));
    const btn = screen.getByTestId('pr-ai-review-button');
    expect(btn).toBeDisabled();
    expect(btn).toHaveAttribute('title', 'Activa la IA en Ajustes para revisar la pull request.');

    // La pestaña «Revisión IA» existe y su estado vacío también ofrece el botón.
    await userEvent.click(screen.getByRole('tab', { name: 'Revisión IA' }));
    expect(screen.getByTestId('pr-ai-review-empty')).toBeInTheDocument();
    expect(screen.getByTestId('pr-ai-review-start')).toBeDisabled();
    expect(screen.queryByTestId('pr-ai-review-progress')).toBeNull();
  });

  it('mientras corre: fase, contador de ficheros hechos/total y lista con estado', async () => {
    const ctx = await openAzure();
    await waitFor(() => expect(ctx.tab.ai.state?.enabled).toBe(true));
    await userEvent.click(screen.getByTestId('pr-ai-review-button'));
    await userEvent.click(await screen.findByTestId('ai-run-start'));

    const progress = await screen.findByTestId('pr-ai-review-progress', {}, { timeout: 4000 });
    await within(progress).findByText('Revisando los ficheros…', {}, { timeout: 4000 });
    await waitFor(
      () => {
        expect(within(progress).getByTestId('pr-ai-review-counter').textContent ?? '').toMatch(/^([1-9]|1[0-2])\/12$/);
      },
      { timeout: 4000 }
    );
    // La lista de ficheros con su estado (pendiente / revisando / hecho).
    await waitFor(() => expect(screen.getAllByTestId('pr-ai-review-file-state').length).toBeGreaterThan(0));
    expect(within(progress).getByTestId('pr-ai-review-cancel')).toBeEnabled();
  });

  it('cancelar deja «cancelado» y conserva el informe parcial', async () => {
    const ctx = await openAzure();
    await waitFor(() => expect(ctx.tab.ai.state?.enabled).toBe(true));
    await userEvent.click(screen.getByTestId('pr-ai-review-button'));
    await userEvent.click(await screen.findByTestId('ai-run-start'));
    await screen.findByTestId('pr-ai-review-progress', {}, { timeout: 4000 });
    // Espera (contra el store) a que el fichero del hallazgo anclado esté revisado: así hay
    // parcial que conservar, pero sin dejar que la revisión termine.
    const review = aiReviewOf(ctx.tab);
    await waitFor(
      () => {
        expect(review.done).toBeGreaterThanOrEqual(2);
        expect(review.done).toBeLessThan(12);
      },
      { timeout: 4000 }
    );

    await userEvent.click(screen.getByTestId('pr-ai-review-cancel'));
    await screen.findByTestId('pr-ai-review-cancelled', {}, { timeout: 4000 });

    await waitFor(() => expect(review.running).toBe(false));
    expect(review.cancelled).toBe(true);
    expect(review.error).toBeNull();
    // Informe parcial: menos de los 12 ficheros, con el hallazgo del fichero ya revisado.
    expect(review.report?.partial).toBe(true);
    expect(review.report?.files.length).toBeGreaterThan(0);
    expect(review.report?.files.length).toBeLessThan(12);
    expect(review.report?.comments.some((c) => c.id === 'c-anchor')).toBe(true);
    expect(screen.getByTestId('pr-ai-review-walkthrough')).toBeInTheDocument();
    expect(screen.getByText('Posible pánico si el diff llega vacío')).toBeInTheDocument();
    expect(screen.queryByTestId('pr-ai-review-progress')).toBeNull();
  });

  it('informe completo: veredicto, checks separados (Azure DevOps vs IA), walkthrough de 12 ficheros y comentarios', async () => {
    const ctx = await openAzure();
    await waitFor(() => expect(ctx.tab.ai.state?.enabled).toBe(true));
    await userEvent.click(screen.getByTestId('pr-ai-review-button'));
    await userEvent.click(await screen.findByTestId('ai-run-start'));

    await screen.findByTestId('pr-ai-review-walkthrough', {}, { timeout: 8000 });
    // Cabecera con veredicto y backend.
    const header = screen.getByTestId('pr-ai-review-header');
    expect(header).toHaveTextContent('No pasa');
    expect(header).toHaveTextContent('cli:claude');

    // Resumen funcional en la cabecera: bloque propio bajo el título, con texto
    // (no truncado a nada), fuera de cualquier <details> y por delante del
    // walkthrough técnico.
    const sum = screen.getByTestId('pr-ai-review-summary');
    expect(sum).toHaveTextContent('quien revisa puede pedir un informe de la PR');
    expect(screen.getByTestId('pr-ai-review-highlights')).toHaveTextContent('La validación de anclas evita comentarios');
    expect(sum.closest('details')).toBeNull();
    expect((header.compareDocumentPosition(sum) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0).toBe(true);
    const walk = screen.getByTestId('pr-ai-review-walkthrough');
    expect((sum.compareDocumentPosition(walk) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0).toBe(true);

    // Walkthrough: 12 ficheros agrupados por área.
    expect(screen.getAllByTestId('pr-ai-review-file')).toHaveLength(12);
    expect(screen.getAllByTestId('pr-ai-review-group')).toHaveLength(4);
    expect(screen.getByText('Motor de revisión (ariadna-review)')).toBeInTheDocument();

    // Comentarios: uno anclado a línea y otro sin ancla, marcado como general del fichero.
    const comments = screen.getAllByTestId('pr-ai-comment');
    expect(comments).toHaveLength(3);
    const goto = screen.getAllByTestId('pr-ai-comment-goto');
    expect(goto.some((b) => (b.textContent ?? '').includes('Línea 86'))).toBe(true);
    expect(screen.getByText(/Comentario general del fichero/)).toBeInTheDocument();

    // Checks en grupos claramente separados: Azure DevOps (autoritativo) y opinión de la IA.
    const azure = screen.getByTestId('pr-ai-checks-azure');
    expect(azure).toHaveTextContent('Azure DevOps (autoritativo)');
    // Las políticas no se listan una a una (la lista completa vive en la pestaña «Resumen»):
    // solo el resumen compacto y la bloqueante que no está en verde.
    const resumen = within(azure).getByTestId('pr-ai-checks-azure-summary');
    expect(resumen).toHaveTextContent('2 políticas');
    expect(resumen).toHaveTextContent('1 en curso');
    expect(within(azure).getByTestId('pr-ai-checks-azure-blocking')).toHaveTextContent('Revisores mínimos');
    expect(within(azure).queryByText('Build')).toBeNull();
    const aiChecks = screen.getByTestId('pr-ai-checks-ai');
    expect(aiChecks).toHaveTextContent('Opinión de la IA');
    expect(aiChecks).toHaveTextContent('1 hallazgo bloqueante (crítico o importante)');
    expect(within(screen.getByTestId('pr-ai-checks-local')).getByText('Código sin tests')).toBeInTheDocument();

    // «Ver en Resumen» cambia a la pestaña Resumen, que sí lista las políticas completas.
    await userEvent.click(within(azure).getByTestId('pr-ai-checks-view-summary'));
    expect(ctx.pr.view).toBe('overview');
    expect(screen.getByRole('tab', { name: 'Resumen' })).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByText('Comentarios resueltos')).toBeInTheDocument();

    // El informe que produce el mock cumple el contrato de prReviewTypes.ts.
    const errs = check(aiReviewReport, aiReviewOf(ctx.tab).report);
    expect(errs, errs.join('\n')).toEqual([]);
  });

  it('pulsar el botón no lanza la revisión: primero pregunta', async () => {
    const ctx = await openAzure();
    await waitFor(() => expect(ctx.tab.ai.state?.enabled).toBe(true));
    const pull = vi.spyOn(ctx.api, 'aiReviewPullRequest');
    await userEvent.click(screen.getByTestId('pr-ai-review-button'));
    expect(await screen.findByTestId('ai-run-start')).toBeInTheDocument();
    expect(pull).not.toHaveBeenCalled();
  });

  it('cancelar la pregunta vuelve al estado vacío', async () => {
    const ctx = await openAzure();
    await waitFor(() => expect(ctx.tab.ai.state?.enabled).toBe(true));
    await userEvent.click(screen.getByTestId('pr-ai-review-button'));
    await screen.findByTestId('ai-run-start');
    await userEvent.click(screen.getByTestId('ai-run-cancel'));
    await waitFor(() => expect(screen.queryByTestId('ai-run-options')).toBeNull());
    expect(screen.getByTestId('pr-ai-review-empty')).toBeInTheDocument();
    expect(aiReviewOf(ctx.tab).askingFor).toBeNull();
  });

  it('la selección de modelo y esfuerzo llega en las opciones de la revisión', async () => {
    const ctx = await openAzure();
    await waitFor(() => expect(ctx.tab.ai.state?.enabled).toBe(true));
    const st = await ctx.api.aiState('tab-ariadna');
    vi.spyOn(ctx.api, 'aiState').mockResolvedValue({
      ...st,
      choice: 'auto' as const,
      providers: st.providers.map((p) =>
        p.id === 'claude' ? { ...p, enabled: true, availability: 'available' as const, consented: true } : p
      )
    });
    const pull = vi.spyOn(ctx.api, 'aiReviewPullRequest').mockRejectedValue(new Error('parar'));
    await userEvent.click(screen.getByTestId('pr-ai-review-button'));
    await screen.findByTestId('ai-run-start');
    await userEvent.selectOptions(screen.getByTestId('ai-run-model'), 'opus');
    await userEvent.selectOptions(screen.getByTestId('ai-run-effort'), 'high');
    await userEvent.click(screen.getByTestId('ai-run-start'));
    await waitFor(() => expect(pull).toHaveBeenCalledTimes(1));
    expect(pull.mock.calls[0]?.[2]).toMatchObject({
      selection: { provider: 'claude', model: 'opus', effort: 'high' }
    });
  });

  it('con un endpoint HTTP activo aparece su modelo y el proveedor de la selección es null', async () => {
    const ctx = await openAzure();
    await waitFor(() => expect(ctx.tab.ai.state?.enabled).toBe(true));
    const st = await ctx.api.aiState('tab-ariadna');
    await ctx.api.aiUpdateSettings({
      profile: 'empresa',
      review: {
        ...st.review,
        backend: 'anthropic' as const,
        activeEndpoint: 'ep',
        endpoints: [
          {
            id: 'ep',
            label: 'Anthropic',
            backend: 'anthropic' as const,
            baseUrl: 'https://api.anthropic.com/v1',
            model: 'claude-sonnet-4-5',
            requiresApiKey: true,
            jsonMode: 'none' as const,
            maxOutputTokens: 8192
          }
        ]
      }
    });
    const pull = vi.spyOn(ctx.api, 'aiReviewPullRequest').mockRejectedValue(new Error('parar'));
    await userEvent.click(screen.getByTestId('pr-ai-review-button'));
    await screen.findByTestId('ai-run-start');
    const model = screen.getByTestId('ai-run-model');
    expect(model).toHaveValue('claude-sonnet-4-5');
    expect(within(model).queryByRole('option', { name: 'El del CLI (por defecto)' })).toBeNull();
    await userEvent.click(screen.getByTestId('ai-run-start'));
    await waitFor(() => expect(pull).toHaveBeenCalledTimes(1));
    expect(pull.mock.calls[0]?.[2]).toMatchObject({
      selection: { provider: null, model: 'claude-sonnet-4-5', effort: null }
    });
  });
});

describe('Revisar con IA: informe guardado y no cargado', () => {
  it('informe vigente: no pregunta mientras carga y lo muestra al resolverse', async () => {
    const ctx = await openAzure();
    await waitFor(() => expect(ctx.tab.ai.state?.enabled).toBe(true));
    const saved = await ctx.api.aiReviewPullRequest(ctx.tab.id, 101, reviewOptions);
    const review = aiReviewOf(ctx.tab);
    expect(review.loadedFor(101)).toBe(false);

    const get = deferred<typeof saved | null>();
    const getSpy = vi.spyOn(ctx.api, 'aiReviewGet').mockReturnValue(get.promise);
    const pull = vi.spyOn(ctx.api, 'aiReviewPullRequest');

    await userEvent.click(screen.getByTestId('pr-ai-review-button'));
    await waitFor(() => expect(ctx.pr.view).toBe('aiReview'));
    expect(getSpy).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId('ai-run-options')).toBeNull();
    expect(screen.queryByTestId('pr-ai-review-header')).toBeNull();

    get.resolve(saved);
    await screen.findByTestId('pr-ai-review-header');
    expect(screen.queryByTestId('ai-run-options')).toBeNull();
    expect(review.askingFor).toBeNull();
    expect(pull).not.toHaveBeenCalled();
  });

  it('si la carga ya estaba en curso, la espera una sola vez y no pregunta', async () => {
    const ctx = await openAzure();
    await waitFor(() => expect(ctx.tab.ai.state?.enabled).toBe(true));
    const saved = await ctx.api.aiReviewPullRequest(ctx.tab.id, 101, reviewOptions);
    const review = aiReviewOf(ctx.tab);
    const get = deferred<typeof saved | null>();
    const getSpy = vi.spyOn(ctx.api, 'aiReviewGet').mockReturnValue(get.promise);
    const pull = vi.spyOn(ctx.api, 'aiReviewPullRequest');

    const loading = review.load(101);
    expect(review.loading).toBe(true);
    await userEvent.click(screen.getByTestId('pr-ai-review-button'));
    await waitFor(() => expect(ctx.pr.view).toBe('aiReview'));
    expect(getSpy).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId('ai-run-options')).toBeNull();

    get.resolve(saved);
    await loading;
    await screen.findByTestId('pr-ai-review-header');
    expect(getSpy).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId('ai-run-options')).toBeNull();
    expect(review.askingFor).toBeNull();
    expect(pull).not.toHaveBeenCalled();
  });

  it('informe obsoleto: pregunta al resolverse la carga', async () => {
    const ctx = await openAzure();
    await waitFor(() => expect(ctx.tab.ai.state?.enabled).toBe(true));
    const saved = await ctx.api.aiReviewPullRequest(ctx.tab.id, 101, reviewOptions);
    const stale = { ...saved, sourceCommit: 'otro-commit' };
    const get = deferred<typeof saved | null>();
    const getSpy = vi.spyOn(ctx.api, 'aiReviewGet').mockReturnValue(get.promise);
    const pull = vi.spyOn(ctx.api, 'aiReviewPullRequest');

    await userEvent.click(screen.getByTestId('pr-ai-review-button'));
    await waitFor(() => expect(ctx.pr.view).toBe('aiReview'));
    get.resolve(stale);
    expect(await screen.findByTestId('ai-run-options')).toBeInTheDocument();
    expect(aiReviewOf(ctx.tab).askingFor).toBe(101);
    expect(pull).not.toHaveBeenCalled();
    expect(getSpy).toHaveBeenCalledTimes(1);
  });

  it('fallo de carga sin panel: recuerda la PR fallida y no pregunta', async () => {
    const ctx = await prTab({ url: AZ });
    const review = aiReviewOf(ctx.tab);
    ctx.pr.select(101);
    await waitFor(() => expect(ctx.pr.detail).not.toBeNull());
    const getSpy = vi.spyOn(ctx.api, 'aiReviewGet').mockRejectedValue({ code: 'NETWORK', message: 'sin red' });

    await review.openOrAsk(ctx.pr);
    expect(review.askingFor).toBeNull();
    expect(review.error).not.toBeNull();
    expect(review.loadFailedFor).toBe(101);
    expect(getSpy).toHaveBeenCalledTimes(1);
  });

  it('fallo de carga con el panel: no reintenta sola, «Reintentar» repite y luego pregunta', async () => {
    const ctx = await openAzure();
    const getSpy = vi.spyOn(ctx.api, 'aiReviewGet').mockRejectedValue({ code: 'NETWORK', message: 'sin red' });
    await userEvent.click(screen.getByRole('tab', { name: 'Revisión IA' }));
    expect(await screen.findByText('sin red')).toBeInTheDocument();

    await new Promise((r) => setTimeout(r, 50));
    expect(getSpy).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId('ai-run-options')).toBeNull();

    await userEvent.click(screen.getByRole('button', { name: 'Reintentar' }));
    await waitFor(() => expect(getSpy).toHaveBeenCalledTimes(2));
    await new Promise((r) => setTimeout(r, 50));
    expect(getSpy).toHaveBeenCalledTimes(2);
    expect(screen.queryByTestId('ai-run-options')).toBeNull();
    expect(await screen.findByText('sin red')).toBeInTheDocument();

    getSpy.mockResolvedValueOnce(null);
    await userEvent.click(screen.getByRole('button', { name: 'Reintentar' }));
    expect(await screen.findByTestId('ai-run-options')).toBeInTheDocument();
    expect(getSpy).toHaveBeenCalledTimes(3);
  });

  it('al cerrar el aviso de carga no se vuelve a cargar y se ve el estado vacío', async () => {
    const ctx = await openAzure();
    const getSpy = vi.spyOn(ctx.api, 'aiReviewGet').mockRejectedValue({ code: 'NETWORK', message: 'sin red' });
    await userEvent.click(screen.getByRole('tab', { name: 'Revisión IA' }));
    expect(await screen.findByText('sin red')).toBeInTheDocument();

    await userEvent.click(screen.getByRole('button', { name: 'Cerrar aviso' }));
    await new Promise((r) => setTimeout(r, 50));
    expect(screen.queryByText('sin red')).toBeNull();
    expect(getSpy).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId('pr-ai-review-empty')).toBeInTheDocument();
  });

  it('informe parcial vigente: «Reintentar» vuelve a preguntar sin relanzar ni recargar', async () => {
    const ctx = await openAzure();
    const saved = await ctx.api.aiReviewPullRequest(ctx.tab.id, 101, reviewOptions);
    const partial = { ...saved, partial: true };
    const getSpy = vi.spyOn(ctx.api, 'aiReviewGet').mockResolvedValue(partial);
    const pull = vi.spyOn(ctx.api, 'aiReviewPullRequest');

    await userEvent.click(screen.getByRole('tab', { name: 'Revisión IA' }));
    await screen.findByTestId('pr-ai-review-header');
    const review = aiReviewOf(ctx.tab);
    expect(review.stale).toBe(false);
    review.error = toApiError({ code: 'AI_REVIEW_PARTIAL', message: 'La revisión quedó incompleta' });
    expect(await screen.findByText('La revisión quedó incompleta')).toBeInTheDocument();

    await userEvent.click(screen.getByRole('button', { name: 'Reintentar' }));
    expect(await screen.findByTestId('ai-run-options')).toBeInTheDocument();
    expect(review.error).toBeNull();
    expect(screen.getByTestId('pr-ai-review-header')).toBeInTheDocument();
    expect(pull).not.toHaveBeenCalled();
    expect(getSpy).toHaveBeenCalledTimes(1);
  });
});
