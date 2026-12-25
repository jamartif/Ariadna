import { cleanup, render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { aiReviewReport } from '$lib/api/prReviewTypes';
import { check } from '$lib/api/validate';
import { aiReviewOf } from '$lib/stores/prReview.svelte';
import { resetGlobals } from '../../test/helpers';
import { AZ, prTab } from '../../test/prHelpers';
import PrDetail from './PrDetail.svelte';

beforeEach(resetGlobals);
afterEach(cleanup);

/** Abre el detalle de una PR de Azure DevOps (el único proveedor con «Revisar con IA»). */
async function openAzure(id = 101, opts: Parameters<typeof prTab>[0] = {}) {
  const ctx = await prTab({ url: AZ, ...opts });
  render(PrDetail, { props: { tab: ctx.tab } });
  ctx.pr.select(id);
  await screen.findByRole('heading', { level: 2, name: new RegExp(`#${id}`) });
  await waitFor(() => expect(ctx.pr.detail).not.toBeNull());
  return ctx;
}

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
});
