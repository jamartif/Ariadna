import { cleanup, render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { createMockApi } from '$lib/api/mockApi';
import { setLocale } from '$lib/i18n';
import { SettingsPanel, settingsUi } from '$lib/stores/settingsPanel.svelte';
import AiSection from './AiSection.svelte';
import SettingsDialog from '../SettingsDialog.svelte';

beforeEach(() => setLocale('es'));
afterEach(() => {
  cleanup();
  settingsUi.close();
});

async function setup(scenario?: string) {
  const api = createMockApi({ latency: 0, ...(scenario ? { scenario } : {}) });
  const panel = new SettingsPanel(api, 'tab-ariadna');
  await panel.load();
  await waitFor(() => expect(panel.ai).not.toBeNull());
  render(AiSection, { props: { panel } });
  const review = await screen.findByRole('group', { name: 'Revisión de PR' });
  return { api, panel, review };
}

describe('Ajustes: revisión de PR por HTTP', () => {
  it('muestra solo los límites de ficheros y concurrencia', async () => {
    const { review } = await setup();
    expect(within(review).queryByText('Tokens de entrada por llamada')).toBeNull();
    expect(within(review).queryByText('Tokens de entrada totales')).toBeNull();
    expect(within(review).getByText('Ficheros por revisión')).toBeInTheDocument();
    expect(within(review).getByText('Peticiones simultáneas')).toBeInTheDocument();
  });

  it('parte del backend CLI y explica el consentimiento antes de enviar el diff', async () => {
    const { review } = await setup();
    expect(within(review).getByRole('radio', { name: 'CLI' })).toBeChecked();
    expect(within(review).getByRole('radio', { name: 'HTTP' })).not.toBeChecked();
    expect(within(review).getByText(/pedirá permiso para enviar el diff/)).toBeInTheDocument();
    expect(within(review).getByRole('button', { name: /NaN \(api\.nan\.builders\/v1\)/ })).toBeInTheDocument();
  });

  it('añade el preajuste NaN y ofrece guardar la clave solo en sesión si falla el llavero', async () => {
    const user = userEvent.setup();
    const { api, review } = await setup('ai-no-keyring');
    await user.click(within(review).getByTestId('settings-ai-review-preset-nan'));
    await user.click(within(review).getByTestId('settings-ai-review-save'));
    await waitFor(async () => expect((await api.aiUpdateSettings({})).review.endpoints.map((endpoint) => endpoint.id)).toContain('nan'));

    const url = await within(review).findByLabelText('Dirección base');
    expect(url).toHaveValue('https://api.nan.builders/v1');
    const key = await within(review).findByTestId('settings-ai-review-key');
    await user.type(key, 'clave-secreta');
    await user.click(within(review).getByTestId('settings-ai-review-save-key'));

    expect(await within(review).findByRole('alert')).toHaveTextContent('llavero del sistema no está disponible');
    expect(key).toHaveValue('clave-secreta');
    const session = within(review).getByRole('checkbox', { name: /Solo esta sesión/ });
    await user.click(session);
    await waitFor(() => expect(within(review).getByTestId('settings-ai-review-save-key')).not.toBeDisabled());
    await user.click(within(review).getByTestId('settings-ai-review-save-key'));

    await waitFor(() => expect(within(review).getByTestId('settings-ai-review-key')).toHaveValue(''));
    expect(api.__aiKeyWrites().at(-1)).toEqual({ profile: 'personal', endpointId: 'nan', sessionOnly: true });
    expect(within(review).getByRole('checkbox', { name: /Solo esta sesión/ })).not.toBeChecked();
    expect(within(review).queryByText('clave-secreta')).toBeNull();
  });

  it('prueba Ollama, carga modelos y guarda la configuración de revisión', async () => {
    const user = userEvent.setup();
    const { api, review } = await setup();
    await user.click(within(review).getByTestId('settings-ai-review-preset-ollama'));
    expect(await within(review).findByLabelText('Dirección base')).toHaveValue('http://localhost:11434/v1');
    await user.click(within(review).getByTestId('settings-ai-review-save'));
    await waitFor(async () => expect((await api.aiUpdateSettings({})).review.endpoints.map((endpoint) => endpoint.id)).toContain('ollama'));

    await user.click(within(review).getByTestId('settings-ai-review-test'));
    expect(within(review).getByText('Conexión correcta.')).toBeInTheDocument();
    expect(within(review).getByText(/Modelos encontrados: 2/)).toBeInTheDocument();

    await user.click(within(review).getByTestId('settings-ai-review-save'));
    await waitFor(async () => {
      const state = await api.aiUpdateSettings({});
      expect(state.review.backend).toBe('openAiCompat');
      expect(state.review.activeEndpoint).toBe('ollama');
      expect(state.review.endpoints.find((endpoint) => endpoint.id === 'ollama')?.model).toBe('llama3.2');
    });
  });

  it('mantiene los endpoints separados por perfil', async () => {
    const user = userEvent.setup();
    const { api, review } = await setup();
    await user.click(within(review).getByTestId('settings-ai-review-preset-ollama'));
    await user.click(within(review).getByTestId('settings-ai-review-save'));
    await waitFor(async () => expect((await api.aiUpdateSettings({ profile: 'personal' })).review.endpoints).toHaveLength(1));

    await user.click(screen.getByLabelText('Empresa', { selector: 'input[type=radio]' }));
    await waitFor(() => expect(within(review).getByRole('radio', { name: 'CLI' })).toBeChecked());
    expect((await api.aiUpdateSettings({ profile: 'empresa' })).review.endpoints).toHaveLength(0);

    await user.click(screen.getByLabelText('Personal', { selector: 'input[type=radio]' }));
    await waitFor(() => expect(within(review).getByRole('radio', { name: 'HTTP' })).toBeChecked());
  });

  it('limpia la clave y el modo sesión al cambiar de endpoint', async () => {
    const user = userEvent.setup();
    const { api, review } = await setup();
    await user.click(within(review).getByTestId('settings-ai-review-preset-nan'));
    await user.click(within(review).getByTestId('settings-ai-review-save'));
    await waitFor(async () => expect((await api.aiUpdateSettings({})).review.endpoints).toHaveLength(1));
    await user.click(within(review).getByTestId('settings-ai-review-preset-openai'));
    await user.click(within(review).getByTestId('settings-ai-review-save'));
    await waitFor(async () => expect((await api.aiUpdateSettings({})).review.endpoints).toHaveLength(2));

    await user.type(within(review).getByTestId('settings-ai-review-key'), 'clave-para-openai');
    await user.click(within(review).getByRole('checkbox', { name: /Solo esta sesión/ }));
    await user.selectOptions(within(review).getByLabelText('Endpoint'), 'nan');

    await waitFor(() => expect(within(review).getByTestId('settings-ai-review-key')).toHaveValue(''));
    expect(within(review).getByRole('checkbox', { name: /Solo esta sesión/ })).not.toBeChecked();
  });

  it('limpia la clave al cambiar de perfil y al cerrar y reabrir la sección', async () => {
    const user = userEvent.setup();
    const { api, review } = await setup();
    await user.click(within(review).getByTestId('settings-ai-review-preset-nan'));
    await user.click(within(review).getByTestId('settings-ai-review-save'));
    await waitFor(async () => expect((await api.aiUpdateSettings({ profile: 'personal' })).review.endpoints).toHaveLength(1));
    await user.type(within(review).getByTestId('settings-ai-review-key'), 'clave-personal');
    await user.click(within(review).getByRole('checkbox', { name: /Solo esta sesión/ }));

    await user.click(screen.getByLabelText('Empresa', { selector: 'input[type=radio]' }));
    await waitFor(() => expect(within(review).getByRole('radio', { name: 'CLI' })).toBeChecked());
    await user.click(screen.getByLabelText('Personal', { selector: 'input[type=radio]' }));
    await waitFor(() => expect(within(review).getByTestId('settings-ai-review-key')).toHaveValue(''));
    expect(within(review).getByRole('checkbox', { name: /Solo esta sesión/ })).not.toBeChecked();

    cleanup();
    settingsUi.section = 'ai';
    render(SettingsDialog, { props: { api: createMockApi({ latency: 0 }), tabId: 'tab-ariadna', onclose: () => undefined } });
    const reopened = await screen.findByRole('group', { name: 'Revisión de PR' });
    await user.click(within(reopened).getByTestId('settings-ai-review-preset-nan'));
    expect(await within(reopened).findByTestId('settings-ai-review-key')).toHaveValue('');
    expect(within(reopened).getByRole('checkbox', { name: /Solo esta sesión/ })).not.toBeChecked();
  });
});
