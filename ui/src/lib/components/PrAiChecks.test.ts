import { cleanup, render, screen, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AiReviewCheckVerdict } from '$lib/api/prReviewTypes';
import { resetGlobals } from '../../test/helpers';
import PrAiChecks from './PrAiChecks.svelte';

beforeEach(resetGlobals);
afterEach(cleanup);

/** Informe con 3 políticas: una bloqueante en rojo, una en verde y una en curso. */
const INFORME: AiReviewCheckVerdict = {
  status: 'fail',
  azure: [
    { name: 'Mínimo de revisores', status: 'passing', blocking: true, url: null },
    { name: 'Build de validación', status: 'failing', blocking: true, url: null },
    { name: 'Comentarios resueltos', status: 'pending', blocking: false, url: null }
  ],
  builds: [],
  local: [],
  aiBlocking: 0
};

describe('PrAiChecks: resumen compacto de políticas de Azure DevOps', () => {
  it('no repite la lista de políticas: muestra el conteo, nombra la bloqueante y enlaza a «Ver en Resumen»', async () => {
    const onview = vi.fn();
    render(PrAiChecks, { props: { checks: INFORME, onview } });
    const azure = screen.getByTestId('pr-ai-checks-azure');

    // (a) Ninguna política se lista una a una: la verde y la no bloqueante ni aparecen,
    //     y la bloqueante en rojo aparece una sola vez (en la línea de bloqueantes).
    expect(within(azure).queryByText('Mínimo de revisores')).toBeNull();
    expect(within(azure).queryByText('Comentarios resueltos')).toBeNull();
    expect(within(azure).getAllByText(/Build de validación/)).toHaveLength(1);

    // (b) El resumen con los números correctos y el nombre de la bloqueante.
    const resumen = within(azure).getByTestId('pr-ai-checks-azure-summary');
    expect(resumen).toHaveTextContent('3 políticas');
    expect(resumen).toHaveTextContent('1 en rojo');
    expect(resumen).toHaveTextContent('1 en curso');
    expect(within(azure).getByTestId('pr-ai-checks-azure-blocking')).toHaveTextContent('Build de validación');

    // (c) «Ver en Resumen» dispara el callback que cambia de pestaña.
    await userEvent.click(within(azure).getByTestId('pr-ai-checks-view-summary'));
    expect(onview).toHaveBeenCalledTimes(1);
  });

  it('con todas las políticas en verde, el resumen lo dice y no hay línea de bloqueantes', () => {
    render(PrAiChecks, {
      props: {
        checks: { ...INFORME, azure: [{ name: 'Build', status: 'passing', blocking: true, url: null }] },
        onview: vi.fn()
      }
    });
    const azure = screen.getByTestId('pr-ai-checks-azure');
    expect(within(azure).getByTestId('pr-ai-checks-azure-summary')).toHaveTextContent('1 política · todas en verde');
    expect(within(azure).queryByTestId('pr-ai-checks-azure-blocking')).toBeNull();
  });
});
