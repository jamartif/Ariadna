import { render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AiCommitSuggestion } from '$lib/api/types';
import type { MockApi } from '$lib/api/mockApi';
import { installShortcuts, runShortcut } from '$lib/shortcuts/registry';
import { loadedTab, resetGlobals } from '../../test/helpers';
import CommitBar from './CommitBar.svelte';

let off: () => void;
beforeEach(() => {
  resetGlobals();
  off = installShortcuts(window, false);
});
afterEach(() => {
  off();
  resetGlobals();
});

const subject = () => screen.getByRole('textbox', { name: 'Asunto' }) as HTMLInputElement;
const body = () => screen.getByRole('textbox', { name: 'Descripción' }) as HTMLTextAreaElement;
const aiButton = () => screen.getByRole('button', { name: /Generar con IA/ });

/** Hace que Empresa devuelva Codex sin catálogo de modelos. */
function clearEmpresaCodexModels(api: MockApi) {
  const original = api.aiUpdateSettings.bind(api);
  return vi.spyOn(api, 'aiUpdateSettings').mockImplementation(async (patch) => {
    const state = await original(patch);
    return state.profile.kind === 'empresa'
      ? { ...state, providers: state.providers.map((p) => (p.id === 'codex' ? { ...p, models: [] } : p)) }
      : state;
  });
}

/** Pestaña con la barra montada y el estado de IA ya cargado. */
async function setup(scenario?: string) {
  const { tab, api } = await loadedTab('tab-ariadna', scenario ? { scenario } : {});
  render(CommitBar, { props: { tab } });
  await waitFor(() => expect(tab.ai.state).not.toBeNull());
  return { tab, api };
}

describe('CommitBar · generar con IA', () => {
  it('vacío: sin nada preparado el botón queda inactivo, explica por qué y no llama a la IA', async () => {
    const { tab, api } = await setup();
    const spy = vi.spyOn(api, 'aiGenerateCommitMessage');
    await tab.unstage(tab.sections.staged);
    await waitFor(() => expect(tab.stagedCount).toBe(0));

    await waitFor(() => expect(aiButton()).toHaveAttribute('aria-disabled', 'true'));
    expect(aiButton()).toHaveAttribute('title', 'Prepara cambios para que la IA pueda describirlos.');
    expect(aiButton()).toHaveAccessibleDescription('Prepara cambios para que la IA pueda describirlos.');
    await userEvent.click(aiButton());
    expect(spy).not.toHaveBeenCalled();
    expect(subject()).toHaveValue('');
  });

  it('con cambios preparados el botón muestra el atajo y está activo', async () => {
    await setup();
    expect(aiButton()).not.toHaveAttribute('aria-disabled');
    expect(aiButton().getAttribute('title')).toMatch(/Ctrl\+Shift\+G|Ctrl\+Mayús\+G|Ctrl\+⇧\+G|⌘/);
  });

  it('cargando: spinner, botón Cancelar y campos bloqueados hasta que responde', async () => {
    const { tab, api } = await setup();
    let release!: (s: AiCommitSuggestion) => void;
    vi.spyOn(api, 'aiGenerateCommitMessage').mockImplementation(() => new Promise((r) => (release = r)));

    await userEvent.click(aiButton());
    expect(await screen.findByText('Generando…')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Cancelar/ })).toBeInTheDocument();
    expect(subject()).toHaveAttribute('readonly');
    expect(body()).toHaveAttribute('readonly');
    expect(screen.getByRole('button', { name: /Crear commit/ })).toBeDisabled();
    expect(screen.queryByRole('button', { name: /Generar con IA/ })).not.toBeInTheDocument();

    release({ subject: 'Añade X', body: 'Detalle', provider: 'claude', commandSummary: 'claude -p', repoRevision: tab.revision });
    await waitFor(() => expect(subject()).toHaveValue('Añade X'));
    expect(screen.queryByText('Generando…')).not.toBeInTheDocument();
    expect(subject()).not.toHaveAttribute('readonly');
  });

  it('éxito: rellena asunto y descripción, dice qué proveedor y NO crea el commit', async () => {
    const { tab, api } = await setup();
    const commit = vi.spyOn(api, 'commit');
    const amend = vi.spyOn(api, 'amend');

    await userEvent.click(aiButton());
    await waitFor(() => expect(subject().value).not.toBe(''));
    expect(subject().value.length).toBeLessThanOrEqual(72);
    expect(body().value).not.toBe('');
    expect(tab.message).toBe(`${tab.summary}\n\n${tab.description}`);
    expect(screen.getByText(/Propuesto por Claude/)).toBeInTheDocument();
    expect(commit).not.toHaveBeenCalled();
    expect(amend).not.toHaveBeenCalled();
    // El usuario sigue decidiendo: el botón de commit se habilita pero no se pulsa solo.
    expect(screen.getByRole('button', { name: /Crear commit/ })).toBeEnabled();
  });

  it('la IA no envía el diff desde la interfaz: solo tabId y opciones', async () => {
    const { tab, api } = await setup();
    const spy = vi.spyOn(api, 'aiGenerateCommitMessage');
    await userEvent.click(aiButton());
    await waitFor(() => expect(spy).toHaveBeenCalledTimes(1));
    expect(spy).toHaveBeenCalledWith(tab.id, { template: null, language: 'auto', style: 'plain' });
  });

  it('error del proveedor: aviso con el mensaje, reintentar, y no toca lo escrito', async () => {
    const { api } = await setup('ai-quota');
    await userEvent.type(subject(), 'Mi texto');
    await userEvent.click(aiButton());

    const alert = await screen.findByRole('alert');
    expect(within(alert).getByText('No se pudo generar el mensaje')).toBeInTheDocument();
    expect(within(alert).getByText(/límite de uso/)).toBeInTheDocument();
    expect(subject()).toHaveValue('Mi texto');
    expect(within(alert).getByRole('button', { name: 'Reintentar' })).toBeInTheDocument();

    // Reintentar vuelve a llamar.
    const spy = vi.spyOn(api, 'aiGenerateCommitMessage');
    await userEvent.click(within(alert).getByRole('button', { name: 'Reintentar' }));
    await waitFor(() => expect(spy).toHaveBeenCalledTimes(1));
    // Descartar el aviso.
    await userEvent.click((await screen.findByRole('alert')).querySelector('button[aria-label="Descartar aviso"]') as HTMLElement);
    await waitFor(() => expect(screen.queryByRole('alert')).not.toBeInTheDocument());
  });

  it('sin sesión: indica el comando que hay que ejecutar y ofrece abrir los ajustes', async () => {
    await setup('ai-not-logged');
    await userEvent.click(aiButton());
    const alert = await screen.findByRole('alert');
    expect(within(alert).getByText(/Ejecuta en una terminal: claude/)).toBeInTheDocument();
    await userEvent.click(within(alert).getByRole('button', { name: 'Ajustes de IA' }));
    expect(await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ })).toBeInTheDocument();
  });

  it('sin consentimiento: el error remite a los ajustes y no se rellena nada', async () => {
    await setup('ai-consent-denied');
    await userEvent.click(aiButton());
    const alert = await screen.findByRole('alert');
    expect(within(alert).getByRole('button', { name: 'Ajustes de IA' })).toBeInTheDocument();
    expect(subject()).toHaveValue('');
  });

  it('deshacer: restaura el texto que había antes de rellenar', async () => {
    const { tab } = await setup();
    await userEvent.type(subject(), 'Texto mío');
    await userEvent.type(body(), 'Mi descripción');

    await userEvent.click(aiButton());
    await waitFor(() => expect(subject().value).not.toBe('Texto mío'));
    await userEvent.click(screen.getByRole('button', { name: 'Deshacer' }));

    expect(subject()).toHaveValue('Texto mío');
    expect(body()).toHaveValue('Mi descripción');
    expect(screen.queryByRole('button', { name: 'Deshacer' })).not.toBeInTheDocument();
    expect(tab.ai.notice).toBeNull();
  });

  it('cancelar: vuelve el botón, llama a ai_cancel y no rellena nada', async () => {
    const { api } = await setup('ai-slow');
    const cancel = vi.spyOn(api, 'aiCancel');
    await userEvent.type(subject(), 'Intacto');

    await userEvent.click(aiButton());
    await userEvent.click(await screen.findByRole('button', { name: /Cancelar/ }));

    await waitFor(() => expect(aiButton()).toBeInTheDocument());
    expect(cancel).toHaveBeenCalledTimes(1);
    expect(subject()).toHaveValue('Intacto');
    expect(subject()).not.toHaveAttribute('readonly');
    // Cancelar no es un error: no hay aviso rojo.
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('Escape también cancela la generación', async () => {
    const { api } = await setup('ai-slow');
    const cancel = vi.spyOn(api, 'aiCancel');
    await userEvent.click(aiButton());
    await screen.findByRole('button', { name: /Cancelar/ });
    await userEvent.keyboard('{Escape}');
    await waitFor(() => expect(cancel).toHaveBeenCalled());
    await waitFor(() => expect(aiButton()).toBeInTheDocument());
  });

  it('el atajo Ctrl+Mayús+G y la paleta lanzan la generación', async () => {
    const { api } = await setup();
    const spy = vi.spyOn(api, 'aiGenerateCommitMessage');
    await userEvent.keyboard('{Control>}{Shift>}g{/Shift}{/Control}');
    await waitFor(() => expect(spy).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(subject().value).not.toBe(''));

    expect(runShortcut('ai.generate')).toBe(true);
    await waitFor(() => expect(spy).toHaveBeenCalledTimes(2));
  });

  it('IA desactivada: avisa, abre el diálogo de consentimiento y al activarla genera', async () => {
    const { tab, api } = await setup('ai-disabled');
    expect(screen.getByText('La IA está desactivada')).toBeInTheDocument();
    const spy = vi.spyOn(api, 'aiGenerateCommitMessage');

    await userEvent.click(aiButton());
    expect(spy).not.toHaveBeenCalled();
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });
    // Explica qué se envía y a quién.
    expect(within(dialog).getByText(/diff de los archivos preparados/)).toBeInTheDocument();
    expect(within(dialog).getByText(/Nunca se envían \.env/)).toBeInTheDocument();
    expect(within(dialog).getByText(/solo propone/)).toBeInTheDocument();

    await userEvent.click(within(dialog).getByRole('radio', { name: /Empresa/ }));
    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    await userEvent.click(within(dialog).getByRole('button', { name: 'Activar IA' }));

    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(tab.ai.state?.enabled).toBe(true);
    expect(tab.ai.state?.profile.kind).toBe('empresa');
    expect(tab.ai.state?.choice).toBe('codex');
    expect(screen.queryByText('La IA está desactivada')).not.toBeInTheDocument();
  });

  it('en Automático no hay desplegable de modelo; al elegir Codex aparece con sus modelos y sin campo de texto', async () => {
    await setup('ai-disabled');
    await userEvent.click(aiButton());
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    expect(within(dialog).queryByRole('combobox')).not.toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));

    const select = within(dialog).getByRole('combobox', { name: 'Modelo de Codex' }) as HTMLSelectElement;
    expect(select).toHaveValue('');
    expect(Array.from(select.options).map((o) => o.value)).toEqual(['', 'gpt-5.5', 'gpt-5.4', 'gpt-5.4-mini', '__other']);
    expect(within(dialog).queryByRole('textbox')).not.toBeInTheDocument();
  });

  it('elegir Codex y un modelo y activar la IA lo guarda en una sola llamada', async () => {
    const { tab, api } = await setup('ai-disabled');
    const spy = vi.spyOn(api, 'aiUpdateSettings');
    await userEvent.click(aiButton());
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    await userEvent.selectOptions(within(dialog).getByRole('combobox', { name: 'Modelo de Codex' }), 'gpt-5.5');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Activar IA' }));

    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(tab.ai.state?.choice).toBe('codex');
    expect(tab.ai.state?.providers.find((p) => p.id === 'codex')?.model).toBe('gpt-5.5');
    expect(spy).toHaveBeenCalledTimes(1);
  });

  it('elegir un modelo y cancelar no guarda nada', async () => {
    const { tab, api } = await setup('ai-disabled');
    const spy = vi.spyOn(api, 'aiUpdateSettings');
    await userEvent.click(aiButton());
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    await userEvent.selectOptions(within(dialog).getByRole('combobox', { name: 'Modelo de Codex' }), 'gpt-5.5');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Cancelar' }));

    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(spy).not.toHaveBeenCalled();
    expect(tab.ai.state?.providers.find((p) => p.id === 'codex')?.model).toBeNull();
  });

  it('un modelo guardado fuera de la lista aparece en el desplegable y se puede volver al del CLI', async () => {
    const { tab, api } = await setup('ai-disabled');
    await api.aiUpdateSettings({ model: { id: 'codex', model: 'o3' } });
    await tab.ai.loadState();
    await userEvent.click(aiButton());
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    const select = within(dialog).getByRole('combobox', { name: 'Modelo de Codex' }) as HTMLSelectElement;
    expect(select).toHaveValue('o3');
    expect(Array.from(select.options).map((o) => o.value)).toContain('o3');

    await userEvent.selectOptions(select, '');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Activar IA' }));

    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(tab.ai.state?.providers.find((p) => p.id === 'codex')?.model).toBeNull();
  });

  it('si no se toca el modelo, el parche no incluye la clave model', async () => {
    const { api } = await setup('ai-disabled');
    const spy = vi.spyOn(api, 'aiUpdateSettings');
    await userEvent.click(aiButton());
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    await userEvent.click(within(dialog).getByRole('button', { name: 'Activar IA' }));

    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(spy).toHaveBeenCalledTimes(1);
    expect(spy.mock.calls[0]?.[0] ?? {}).not.toHaveProperty('model');
  });

  it('con Codex sin modelos conocidos el desplegable ofrece solo el del CLI y «Otro…»', async () => {
    const { tab, api } = await setup('ai-disabled');
    const original = api.aiState.bind(api);
    vi.spyOn(api, 'aiState').mockImplementation(async (tabId) => {
      const state = await original(tabId);
      return { ...state, providers: state.providers.map((p) => (p.id === 'codex' ? { ...p, models: [] } : p)) };
    });
    await tab.ai.loadState();
    await userEvent.click(aiButton());
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    const select = within(dialog).getByRole('combobox', { name: 'Modelo de Codex' }) as HTMLSelectElement;
    expect(Array.from(select.options).map((o) => o.value)).toEqual(['', '__other']);
  });

  it('«Otro…» guarda el modelo recortado con una sola llamada y cierra el diálogo', async () => {
    const { tab, api } = await setup('ai-disabled');
    const spy = vi.spyOn(api, 'aiUpdateSettings');
    await userEvent.click(aiButton());
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    await userEvent.selectOptions(within(dialog).getByRole('combobox', { name: 'Modelo de Codex' }), '__other');
    const input = within(dialog).getByLabelText('Nombre del modelo');
    await userEvent.type(input, ' o3 ');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Activar IA' }));

    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(spy).toHaveBeenCalledTimes(1);
    expect(spy.mock.calls[0]?.[0]).toMatchObject({
      enabled: true,
      profile: 'personal',
      choice: 'codex',
      model: { id: 'codex', model: 'o3' }
    });
    expect(tab.ai.state?.providers.find((p) => p.id === 'codex')?.model).toBe('o3');
  });

  it('un modelo escrito con caracteres no válidos no deja activar, avisa y se corrige al editar', async () => {
    const { tab, api } = await setup('ai-disabled');
    const spy = vi.spyOn(api, 'aiUpdateSettings');
    await userEvent.click(aiButton());
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    await userEvent.selectOptions(within(dialog).getByRole('combobox', { name: 'Modelo de Codex' }), '__other');
    const input = within(dialog).getByLabelText('Nombre del modelo');
    await userEvent.type(input, 'dos palabras');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Activar IA' }));

    expect(within(dialog).getByRole('alert')).toHaveTextContent('Nombre no válido');
    expect(input).toHaveAttribute('aria-invalid', 'true');
    expect(spy).not.toHaveBeenCalled();
    expect(screen.getByRole('dialog', { name: /IA para el mensaje de commit/ })).toBeInTheDocument();

    await userEvent.clear(input);
    await userEvent.type(input, 'o3');
    expect(within(dialog).queryByRole('alert')).not.toBeInTheDocument();
    expect(input).not.toHaveAttribute('aria-invalid');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Activar IA' }));

    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(spy).toHaveBeenCalledTimes(1);
    expect(tab.ai.state?.providers.find((p) => p.id === 'codex')?.model).toBe('o3');
  });

  it('con un modelo guardado, «Otro…» lo muestra y vaciarlo guarda null', async () => {
    const { tab, api } = await setup('ai-disabled');
    await api.aiUpdateSettings({ model: { id: 'codex', model: 'o3' } });
    await tab.ai.loadState();
    const spy = vi.spyOn(api, 'aiUpdateSettings');
    await userEvent.click(aiButton());
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    await userEvent.selectOptions(within(dialog).getByRole('combobox', { name: 'Modelo de Codex' }), '__other');
    const input = within(dialog).getByLabelText('Nombre del modelo');
    expect(input).toHaveValue('o3');
    await userEvent.clear(input);
    await userEvent.click(within(dialog).getByRole('button', { name: 'Activar IA' }));

    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(spy).toHaveBeenCalledTimes(1);
    expect(spy.mock.calls[0]?.[0]).toMatchObject({ model: { id: 'codex', model: null } });
    expect(tab.ai.state?.providers.find((p) => p.id === 'codex')?.model).toBeNull();
  });

  it('elegir «Otro…» y luego un modelo de la lista oculta el campo y guarda el de la lista', async () => {
    const { tab, api } = await setup('ai-disabled');
    const spy = vi.spyOn(api, 'aiUpdateSettings');
    await userEvent.click(aiButton());
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    const select = within(dialog).getByRole('combobox', { name: 'Modelo de Codex' }) as HTMLSelectElement;
    await userEvent.selectOptions(select, '__other');
    expect(within(dialog).getByLabelText('Nombre del modelo')).toBeInTheDocument();
    await userEvent.selectOptions(select, 'gpt-5.5');
    expect(within(dialog).queryByLabelText('Nombre del modelo')).not.toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole('button', { name: 'Activar IA' }));

    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(spy).toHaveBeenCalledTimes(1);
    expect(spy.mock.calls[0]?.[0]).toMatchObject({ model: { id: 'codex', model: 'gpt-5.5' } });
    expect(tab.ai.state?.providers.find((p) => p.id === 'codex')?.model).toBe('gpt-5.5');
  });

  it('escribir un modelo con «Otro…» y cancelar no guarda nada', async () => {
    const { tab, api } = await setup('ai-disabled');
    const spy = vi.spyOn(api, 'aiUpdateSettings');
    await userEvent.click(aiButton());
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    await userEvent.selectOptions(within(dialog).getByRole('combobox', { name: 'Modelo de Codex' }), '__other');
    await userEvent.type(within(dialog).getByLabelText('Nombre del modelo'), 'o3');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Cancelar' }));

    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(spy).not.toHaveBeenCalled();
    expect(tab.ai.state?.providers.find((p) => p.id === 'codex')?.model).toBeNull();
  });

  it('con nombre de modelo no válido, «Desactivar IA» desactiva sin incluir model', async () => {
    const { tab, api } = await setup('ai-not-logged');
    const spy = vi.spyOn(api, 'aiUpdateSettings');
    await userEvent.click(aiButton());
    await userEvent.click(await screen.findByRole('button', { name: 'Ajustes de IA' }));
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    await userEvent.selectOptions(within(dialog).getByRole('combobox', { name: 'Modelo de Codex' }), '__other');
    await userEvent.type(within(dialog).getByLabelText('Nombre del modelo'), 'dos palabras');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Desactivar IA' }));

    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(spy).toHaveBeenCalledTimes(1);
    expect(spy.mock.calls[0]?.[0] ?? {}).not.toHaveProperty('model');
    expect(tab.ai.state?.enabled).toBe(false);
  });

  it('el diálogo lista los cuatro modos y se cierra con Escape', async () => {
    await setup('ai-not-logged');
    await userEvent.click(aiButton());
    await userEvent.click(await screen.findByRole('button', { name: 'Ajustes de IA' }));
    const dialog = await screen.findByRole('dialog');
    for (const name of [/Automático/, /Claude/, /Codex/, /Copilot/]) {
      expect(within(dialog).getByRole('radio', { name })).toBeInTheDocument();
    }
    expect(within(dialog).getByRole('button', { name: 'Desactivar IA' })).toBeInTheDocument();
    await userEvent.keyboard('{Escape}');
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });

  it('desactivar la IA desde el diálogo muestra el aviso de IA desactivada', async () => {
    const { tab } = await setup('ai-not-logged');
    await userEvent.click(aiButton());
    await userEvent.click(await screen.findByRole('button', { name: 'Ajustes de IA' }));
    const dialog = await screen.findByRole('dialog');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Desactivar IA' }));
    await waitFor(() => expect(tab.ai.state?.enabled).toBe(false));
    expect(await screen.findByText('La IA está desactivada')).toBeInTheDocument();
  });

  it('al cambiar a Empresa se descarta un modelo que ya no está en la lista y se vuelve al guardado', async () => {
    const { tab, api } = await setup('ai-disabled');
    await api.aiUpdateSettings({ model: { id: 'codex', model: 'o3' } });
    await tab.ai.loadState();
    const spy = clearEmpresaCodexModels(api);
    await userEvent.click(aiButton());
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    const select = within(dialog).getByRole('combobox', { name: 'Modelo de Codex' }) as HTMLSelectElement;
    await userEvent.selectOptions(select, 'gpt-5.5');
    const empresa = within(dialog).getByRole('radio', { name: /Empresa/ }) as HTMLInputElement;
    await userEvent.click(empresa);
    await waitFor(() => expect(tab.ai.state?.profile.kind).toBe('empresa'));
    await waitFor(() => expect(empresa).toBeEnabled());

    expect(select).toHaveValue('o3');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Activar IA' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(spy.mock.calls.at(-1)?.[0] ?? {}).not.toHaveProperty('model');
    expect(tab.ai.state?.providers.find((p) => p.id === 'codex')?.model).toBe('o3');
  });

  it('sin modelo guardado, al cambiar a Empresa el desplegable queda en el del CLI', async () => {
    const { tab, api } = await setup('ai-disabled');
    const spy = clearEmpresaCodexModels(api);
    await userEvent.click(aiButton());
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    const select = within(dialog).getByRole('combobox', { name: 'Modelo de Codex' }) as HTMLSelectElement;
    await userEvent.selectOptions(select, 'gpt-5.5');
    const empresa = within(dialog).getByRole('radio', { name: /Empresa/ }) as HTMLInputElement;
    await userEvent.click(empresa);
    await waitFor(() => expect(tab.ai.state?.profile.kind).toBe('empresa'));
    await waitFor(() => expect(empresa).toBeEnabled());

    expect(select).toHaveValue('');
    expect(select.selectedIndex).toBe(0);
    await userEvent.click(within(dialog).getByRole('button', { name: 'Activar IA' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(spy.mock.calls.at(-1)?.[0] ?? {}).not.toHaveProperty('model');
    expect(tab.ai.state?.providers.find((p) => p.id === 'codex')?.model).toBeNull();
  });

  it('si el modelo sigue en la lista del perfil nuevo, se conserva y se guarda', async () => {
    const { tab, api } = await setup('ai-disabled');
    const spy = vi.spyOn(api, 'aiUpdateSettings');
    await userEvent.click(aiButton());
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    const select = within(dialog).getByRole('combobox', { name: 'Modelo de Codex' }) as HTMLSelectElement;
    await userEvent.selectOptions(select, 'gpt-5.5');
    const empresa = within(dialog).getByRole('radio', { name: /Empresa/ }) as HTMLInputElement;
    await userEvent.click(empresa);
    await waitFor(() => expect(tab.ai.state?.profile.kind).toBe('empresa'));
    await waitFor(() => expect(empresa).toBeEnabled());

    expect(select).toHaveValue('gpt-5.5');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Activar IA' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(spy.mock.calls.at(-1)?.[0]).toMatchObject({ model: { id: 'codex', model: 'gpt-5.5' } });
    expect(tab.ai.state?.providers.find((p) => p.id === 'codex')?.model).toBe('gpt-5.5');
  });

  it('con la lista vacía en Empresa, «Otro…» conserva el campo y guarda lo escrito', async () => {
    const { tab, api } = await setup('ai-disabled');
    const spy = clearEmpresaCodexModels(api);
    await userEvent.click(aiButton());
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    await userEvent.selectOptions(within(dialog).getByRole('combobox', { name: 'Modelo de Codex' }), '__other');
    await userEvent.type(within(dialog).getByLabelText('Nombre del modelo'), 'o3');
    const empresa = within(dialog).getByRole('radio', { name: /Empresa/ }) as HTMLInputElement;
    await userEvent.click(empresa);
    await waitFor(() => expect(tab.ai.state?.profile.kind).toBe('empresa'));
    await waitFor(() => expect(empresa).toBeEnabled());

    expect(within(dialog).getByLabelText('Nombre del modelo')).toHaveValue('o3');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Activar IA' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(spy.mock.calls.at(-1)?.[0]).toMatchObject({ model: { id: 'codex', model: 'o3' } });
    expect(tab.ai.state?.providers.find((p) => p.id === 'codex')?.model).toBe('o3');
  });

  it('un cambio de perfil pendiente bloquea los radios y no lanza otro hasta terminar', async () => {
    const { tab, api } = await setup('ai-disabled');
    const original = api.aiUpdateSettings.bind(api);
    let release!: () => void;
    const gate = new Promise<void>((resolve) => (release = resolve));
    const spy = vi.spyOn(api, 'aiUpdateSettings').mockImplementation(async (patch) => {
      if (patch.profile === 'empresa') await gate;
      const state = await original(patch);
      return state.profile.kind === 'empresa'
        ? { ...state, providers: state.providers.map((p) => (p.id === 'codex' ? { ...p, models: [] } : p)) }
        : state;
    });
    await userEvent.click(aiButton());
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    const select = within(dialog).getByRole('combobox', { name: 'Modelo de Codex' }) as HTMLSelectElement;
    await userEvent.selectOptions(select, 'gpt-5.5');
    const empresa = within(dialog).getByRole('radio', { name: /Empresa/ }) as HTMLInputElement;
    const personal = within(dialog).getByRole('radio', { name: /Personal/ }) as HTMLInputElement;
    await userEvent.click(empresa);

    expect(empresa).toBeDisabled();
    expect(personal).toBeDisabled();
    expect(dialog).toHaveFocus();
    expect(empresa).toBeChecked();
    expect(spy).toHaveBeenCalledTimes(1);

    await userEvent.click(personal);
    expect(empresa).toBeChecked();
    expect(spy).toHaveBeenCalledTimes(1);

    release();
    await waitFor(() => expect(tab.ai.state?.profile.kind).toBe('empresa'));
    await waitFor(() => expect(empresa).toBeEnabled());
    await waitFor(() => expect(personal).toBeEnabled());
    expect(empresa).toBeChecked();
    await waitFor(() => expect(empresa).toHaveFocus());
    expect(Array.from(select.options).map((o) => o.value)).toEqual(['', '__other']);

    await userEvent.click(personal);
    await waitFor(() => expect(spy).toHaveBeenCalledTimes(2));
    expect(spy.mock.calls[1]?.[0]).toMatchObject({ profile: 'personal' });
    await waitFor(() => expect(tab.ai.state?.profile.kind).toBe('personal'));
    await waitFor(() => expect(personal).toBeEnabled());
    expect(personal).toBeChecked();
    expect(Array.from(select.options).map((o) => o.value)).toContain('gpt-5.5');
  });

  it('si el cambio de perfil falla, se restaura el perfil en uso y se conserva el modelo elegido', async () => {
    const { tab, api } = await setup('ai-disabled');
    const original = api.aiUpdateSettings.bind(api);
    vi.spyOn(api, 'aiUpdateSettings').mockImplementation(async (patch) => {
      if (patch.profile === 'empresa') throw new Error('No se pudo cambiar el perfil.');
      return original(patch);
    });
    await userEvent.click(aiButton());
    const dialog = await screen.findByRole('dialog', { name: /IA para el mensaje de commit/ });

    await userEvent.click(within(dialog).getByRole('radio', { name: /Codex/ }));
    const select = within(dialog).getByRole('combobox', { name: 'Modelo de Codex' }) as HTMLSelectElement;
    await userEvent.selectOptions(select, 'gpt-5.5');
    const empresa = within(dialog).getByRole('radio', { name: /Empresa/ }) as HTMLInputElement;
    const personal = within(dialog).getByRole('radio', { name: /Personal/ }) as HTMLInputElement;
    await userEvent.click(empresa);
    await waitFor(() => expect(personal).toBeEnabled());
    await waitFor(() => expect(empresa).toBeEnabled());

    expect(personal).toBeChecked();
    expect(empresa).not.toBeChecked();
    expect(tab.ai.state?.profile.kind).toBe('personal');
    expect(select).toHaveValue('gpt-5.5');
  });

  it('la propuesta se marca como obsoleta si el repositorio cambió mientras la IA pensaba', async () => {
    const { tab, api } = await setup();
    vi.spyOn(api, 'aiGenerateCommitMessage').mockImplementation(async (id) => ({
      subject: 'Añade X',
      body: '',
      provider: 'claude',
      commandSummary: 'claude -p',
      repoRevision: tab.revision - 1 // Rust leyó una revisión anterior
    }));
    await userEvent.click(aiButton());
    expect(await screen.findByText(/puede estar obsoleta/)).toBeInTheDocument();
  });

  it('crear el commit limpia el aviso de la IA', async () => {
    const { tab } = await setup();
    await userEvent.click(aiButton());
    await screen.findByText(/Propuesto por Claude/);
    await userEvent.click(screen.getByRole('button', { name: /Crear commit/ }));
    await waitFor(() => expect(tab.message).toBe(''));
    expect(screen.queryByText(/Propuesto por Claude/)).not.toBeInTheDocument();
  });
});
