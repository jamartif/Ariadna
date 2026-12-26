<script lang="ts">
  import { onMount } from 'svelte';
  import type { AiEffort, AiRunSelection, AiState, HttpEndpoint, ProviderState } from '$lib/api/types';
  import { t } from '$lib/i18n';
  import type { TabState } from '$lib/stores/tab.svelte';
  import Icon from './Icon.svelte';

  /**
   * Pregunta modelo y esfuerzo antes de lanzar un informe de commit o una revisión de PR.
   * La elección viaja con esa ejecución y no se guarda en Ajustes.
   */
  let {
    tab,
    kind,
    startLabel,
    onstart,
    oncancel
  }: {
    tab: TabState;
    kind: 'report' | 'review';
    startLabel: string;
    onstart: (selection: AiRunSelection) => void;
    oncancel: () => void;
  } = $props();

  /** Misma regla que el núcleo (`is_valid_model_name`): 1–64, sin espacios ni controles. */
  const MODEL_RE = /^[A-Za-z0-9][A-Za-z0-9._:\/-]{0,63}$/;

  type Destination =
    | { kind: 'cli'; provider: ProviderState }
    | { kind: 'endpoint'; endpoint: HttpEndpoint };

  let ready = $state(false);
  let modelChoice = $state('');
  let modelDraft = $state('');
  let effort = $state<AiEffort | ''>('');

  function destinationOf(state: AiState): Destination | null {
    if (kind === 'review' && state.review.backend !== 'cli') {
      const endpoint = state.review.endpoints.find((candidate) => candidate.id === state.review.activeEndpoint);
      return endpoint ? { kind: 'endpoint', endpoint } : null;
    }
    if (state.choice !== 'auto') {
      const provider = state.providers.find((candidate) => candidate.id === state.choice);
      return provider ? { kind: 'cli', provider } : null;
    }
    const provider =
      state.providers.find((candidate) => candidate.enabled && candidate.availability === 'available' && candidate.consented) ??
      state.providers.find((candidate) => candidate.enabled && candidate.availability === 'available');
    return provider ? { kind: 'cli', provider } : null;
  }

  const dest = $derived<Destination | null>(ready && tab.ai.state ? destinationOf(tab.ai.state) : null);
  const destName = $derived(dest ? (dest.kind === 'cli' ? dest.provider.displayName : dest.endpoint.label || dest.endpoint.id) : '');

  const models = $derived.by(() => {
    if (!dest) return [] as string[];
    if (dest.kind === 'endpoint') return dest.endpoint.model ? [dest.endpoint.model] : [];
    const out = [...dest.provider.models];
    const saved = dest.provider.model?.trim() ?? '';
    if (saved !== '' && !out.includes(saved)) out.push(saved);
    return out;
  });

  const isOther = $derived(modelChoice === '__other');
  const otherError = $derived.by(() => {
    if (!isOther) return null;
    const text = modelDraft.trim();
    return text === '' || !MODEL_RE.test(text) ? t('settings.ai.modelInvalid') : null;
  });

  onMount(() => {
    let alive = true;
    void (async () => {
      try {
        await tab.ai.loadState();
      } catch {
        /* sin estado de IA el núcleo responderá con el error correspondiente */
      }
      if (!alive) return;
      const state = tab.ai.state;
      const target = state ? destinationOf(state) : null;
      if (target?.kind === 'endpoint') {
        modelChoice = target.endpoint.model;
      } else if (target?.kind === 'cli') {
        modelChoice = target.provider.model ?? '';
      }
      ready = true;
    })();
    return () => {
      alive = false;
    };
  });

  function chooseModel(value: string): void {
    if (value === '__other') {
      const current = modelChoice === '__other' ? modelDraft : modelChoice;
      modelDraft = current === '' ? '' : current;
      modelChoice = value;
      return;
    }
    modelChoice = value;
  }

  function start(): void {
    if (!ready || otherError) return;
    const provider = dest ? (dest.kind === 'cli' ? dest.provider.id : null) : null;
    const model = dest
      ? modelChoice === '__other'
        ? modelDraft.trim()
        : modelChoice === ''
          ? null
          : modelChoice
      : null;
    onstart({ provider, model, effort: effort === '' ? null : effort });
  }
</script>

<div class="run" data-testid="ai-run-options">
  {#if !ready}
    <p class="state" role="status" aria-busy="true">
      <Icon name="loader" size={14} spin />{t('ai.run.loading')}
    </p>
  {:else}
    <div class="dest">
      {#if dest}
        <span class="label">{t('ai.run.destination')}</span>
        <span class="name">{destName}</span>
      {:else}
        <span class="label">{t('ai.run.destination')}</span>
        <span class="name muted">{t('ai.run.noDestination')}</span>
      {/if}
    </div>

    {#if dest}
      <label class="fieldwrap">
        <span>{t('settings.ai.model')}</span>
        <select
          class="field"
          data-testid="ai-run-model"
          value={modelChoice}
          onchange={(e) => chooseModel(e.currentTarget.value)}
        >
          {#if dest.kind === 'cli'}
            <option value="">{t('settings.ai.modelDefault')}</option>
          {/if}
          {#each models as m (m)}
            <option value={m}>{m}</option>
          {/each}
          <option value="__other">{t('settings.ai.modelOther')}</option>
        </select>
      </label>
      {#if isOther}
        <label class="fieldwrap">
          <span>{t('settings.ai.modelName')}</span>
          <input
            class="field mono"
            type="text"
            maxlength={64}
            spellcheck="false"
            placeholder={t('settings.ai.modelPlaceholder')}
            data-testid="ai-run-model-name"
            value={modelDraft}
            aria-invalid={otherError ? 'true' : undefined}
            oninput={(e) => (modelDraft = e.currentTarget.value)}
          />
        </label>
      {/if}
      {#if otherError}
        <p class="hint bad" role="alert">{otherError}</p>
      {/if}
    {/if}

    <label class="fieldwrap">
      <span>{t('ai.run.effort')}</span>
      <select
        class="field"
        data-testid="ai-run-effort"
        value={effort}
        onchange={(e) => (effort = e.currentTarget.value as AiEffort | '')}
      >
        <option value="">{t('ai.run.effortDefault')}</option>
        <option value="low">{t('ai.run.effortLow')}</option>
        <option value="medium">{t('ai.run.effortMedium')}</option>
        <option value="high">{t('ai.run.effortHigh')}</option>
      </select>
    </label>
  {/if}

  <div class="actions">
    <button type="button" class="btn" data-testid="ai-run-cancel" onclick={oncancel}>{t('ai.run.cancel')}</button>
    {#if ready}
      <button
        type="button"
        class="btn btn-primary"
        data-testid="ai-run-start"
        disabled={otherError !== null}
        onclick={start}
      >
        <Icon name="sparkles" size={13} />{startLabel}
      </button>
    {/if}
  </div>
</div>

<style>
  .run {
    display: grid;
    gap: var(--space-3);
    padding: var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    background: var(--bg-subtle);
  }
  .state {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    margin: 0;
    font-size: var(--text-sm);
    color: var(--text-muted);
  }
  .dest {
    display: flex;
    align-items: baseline;
    gap: var(--space-2);
    font-size: var(--text-sm);
  }
  .label {
    color: var(--text-muted);
    font-size: var(--text-xs);
  }
  .name {
    font-weight: 600;
  }
  .name.muted {
    color: var(--text-muted);
    font-weight: 400;
  }
  .fieldwrap {
    display: grid;
    gap: var(--space-1);
    font-size: var(--text-xs);
    color: var(--text-muted);
  }
  .field {
    width: 100%;
    min-width: 0;
    font-size: var(--text-sm);
  }
  .hint.bad {
    margin: 0;
    color: var(--danger);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--space-2);
  }
</style>
