<script lang="ts">
  import { onDestroy } from 'svelte';
  import { t } from '$lib/i18n';
  import type { MessageKey } from '$lib/i18n';
  import { toApiError, type AiAccount, type AiChoice, type AiProfileKind, type ApiError, type CliStatus, type HttpEndpoint, type HttpReviewBackend, type JsonMode, type ReviewSettings } from '$lib/api/types';
  import type { RuleProblem, SettingsPanel } from '$lib/stores/settingsPanel.svelte';
  import { profileLabel } from '$lib/stores/ai.svelte';
  import { toasts } from '$lib/stores/toasts.svelte';
  import Icon from '../Icon.svelte';

  let { panel }: { panel: SettingsPanel } = $props();

  const ai = $derived(panel.ai);
  const rule = $derived(panel.effective?.profile.rule ? panel.effective.profile : null);
  const draft = $derived(panel.draft);
  const cliById = $derived(new Map((panel.cli ?? []).map((c) => [c.id, c])));
  const profileName = profileLabel;

  let loginFor = $state<string | null>(null);
  let newPattern = $state('');
  let newProfile = $state<AiProfileKind>('empresa');
  let newProblem = $state<RuleProblem | null>(null);
  /** Proveedores con el campo de modelo escrito a mano abierto («Otro…»). */
  let manualModel = $state<Record<string, boolean>>({});
  /** Texto tecleado por proveedor (borrador hasta Confirmar/Enter). */
  let modelDraft = $state<Record<string, string>>({});
  /** Error de validación básica del nombre tecleado. */
  let modelProblem = $state<Record<string, string | null>>({});

  const REVIEW_PRESETS = [
    { key: 'nan', labelKey: 'settings.ai.review.presetNan', endpoint: { id: 'nan', label: '', backend: 'openAiCompat', baseUrl: 'https://api.nan.builders/v1', model: 'deepseek-v4-flash', requiresApiKey: true, jsonMode: 'schema', maxOutputTokens: 8192 } },
    { key: 'openai', labelKey: 'settings.ai.review.presetOpenai', endpoint: { id: 'openai', label: '', backend: 'openAiCompat', baseUrl: 'https://api.openai.com/v1', model: 'gpt-4.1', requiresApiKey: true, jsonMode: 'schema', maxOutputTokens: 8192 } },
    { key: 'anthropic', labelKey: 'settings.ai.review.presetAnthropic', endpoint: { id: 'anthropic', label: '', backend: 'anthropic', baseUrl: 'https://api.anthropic.com/v1', model: 'claude-sonnet-4-5', requiresApiKey: true, jsonMode: 'none', maxOutputTokens: 8192 } },
    { key: 'ollama', labelKey: 'settings.ai.review.presetOllama', endpoint: { id: 'ollama', label: '', backend: 'openAiCompat', baseUrl: 'http://localhost:11434/v1', model: 'llama3.2', requiresApiKey: false, jsonMode: 'object', maxOutputTokens: 8192 } }
  ] as const satisfies readonly { key: string; labelKey: MessageKey; endpoint: HttpEndpoint }[];

  let reviewDraft = $state<ReviewSettings | null>(null);
  let reviewDirty = $state(false);
  let reviewSynced = $state('');
  let reviewProfile = $state<AiProfileKind | null>(null);
  let selectedEndpoint = $state<string | null>(null);
  let reviewError = $state<ApiError | null>(null);
  let keyDraft = $state('');
  let keySessionOnly = $state(false);
  let keyBusy = $state(false);
  let keyError = $state<ApiError | null>(null);
  let keyringUnavailable = $state(false);
  let testBusy = $state(false);
  let testStatus = $state<{ ok: boolean; models: string[]; message: string } | null>(null);
  let testModels = $state<string[]>([]);
  const selected = $derived(reviewDraft?.endpoints.find((endpoint) => endpoint.id === selectedEndpoint) ?? reviewDraft?.endpoints[0] ?? null);

  /** Misma regla que el núcleo (`is_valid_model_name`): 1–64, sin espacios ni controles. */
  const MODEL_RE = /^[A-Za-z0-9][A-Za-z0-9._:\/-]{0,63}$/;

  /** Límites del contexto de IA, iguales a los del núcleo (`core/ai.rs`). */
  const MIN_CONTEXT_BYTES = 4_000;
  const MAX_CONTEXT_BYTES = 4_000_000;
  const REVIEW_INPUT_MIN = 1_000;
  const REVIEW_INPUT_MAX = 200_000;
  const REVIEW_TOTAL_MAX = 2_000_000;
  const REVIEW_FILES_MAX = 500;
  const REVIEW_CONCURRENCY_MAX = 8;

  /**
   * Guarda el tamaño de contexto. Si el valor no sirve se avisa y se devuelve el campo al valor
   * vigente: nunca se manda al núcleo algo que va a rechazar (y menos en silencio).
   */
  function saveMaxContext(input: HTMLInputElement): void {
    const bytes = Math.trunc(Number(input.value));
    if (!Number.isFinite(bytes) || bytes < MIN_CONTEXT_BYTES || bytes > MAX_CONTEXT_BYTES) {
      toasts.error(
        t('settings.ai.maxContextRange', { min: MIN_CONTEXT_BYTES, max: MAX_CONTEXT_BYTES }),
        null
      );
      input.value = String(ai?.maxContextBytes ?? MIN_CONTEXT_BYTES);
      return;
    }
    if (bytes === ai?.maxContextBytes) return;
    void panel.patchAi({ maxContextBytes: bytes });
  }

  function selectModel(id: string, value: string): void {
    if (value === '__other') {
      manualModel = { ...manualModel, [id]: true };
      modelDraft = { ...modelDraft, [id]: ai?.providers.find((p) => p.id === id)?.model ?? '' };
      return;
    }
    manualModel = { ...manualModel, [id]: false };
    void panel.patchAi({ model: { id, model: value === '' ? null : value } });
  }

  function saveManualModel(id: string): void {
    const text = (modelDraft[id] ?? '').trim();
    if (text === '') {
      modelProblem = { ...modelProblem, [id]: null };
      void panel.patchAi({ model: { id, model: null } });
      return;
    }
    if (!MODEL_RE.test(text)) {
      modelProblem = { ...modelProblem, [id]: t('settings.ai.modelInvalid') };
      return;
    }
    modelProblem = { ...modelProblem, [id]: null };
    void panel.patchAi({ model: { id, model: text } });
    manualModel = { ...manualModel, [id]: false };
  }

  function cliText(c: CliStatus | undefined): string {
    if (!c) return t('settings.ai.checking');
    return c.availability === 'available' ? t('settings.ai.installed') : c.availability === 'failed' ? t('settings.ai.failed') : t('settings.ai.notFound');
  }

  function accountWho(a: AiAccount): string {
    const who = a.email ?? a.organization ?? '—';
    return a.organization && a.email ? `${who} · ${a.organization}` : who;
  }

  async function launch(id: string) {
    const info = await panel.openLogin(id);
    if (info?.launched) toasts.success(t('settings.ai.terminalOpened'));
    else if (!info) toasts.error(t('settings.ai.loginFailed'), panel.logins[id]?.error ?? undefined);
  }

  async function copy(cmd: string) {
    try {
      await navigator.clipboard.writeText(cmd);
      toasts.success(t('settings.ai.copied'));
    } catch {
      toasts.warning(t('settings.ai.copyFailed'));
    }
  }

  function addRule() {
    newProblem = panel.addRule(newPattern, newProfile);
    if (!newProblem) newPattern = '';
  }

  $effect(() => {
    const next = ai?.review ?? null;
    if (!next) return;
    const profile = ai?.profile.kind ?? null;
    const profileChanged = profile !== reviewProfile;
    const signature = JSON.stringify(next);
    if (!profileChanged && (signature === reviewSynced || reviewDirty)) return;
    reviewProfile = profile;
    if (profileChanged) resetKeyDraft();
    reviewDirty = false;
    reviewSynced = signature;
    const copy = cloneReview(next);
    reviewDraft = copy;
    if (!selectedEndpoint || !copy.endpoints.some((endpoint) => endpoint.id === selectedEndpoint)) {
      selectedEndpoint = copy.activeEndpoint ?? copy.endpoints[0]?.id ?? null;
    }
  });

  function cloneReview(value: ReviewSettings): ReviewSettings {
    return JSON.parse(JSON.stringify(value)) as ReviewSettings;
  }

  function markReview(next: ReviewSettings): void {
    reviewDraft = next;
    reviewDirty = true;
    reviewError = null;
  }

  /** Una clave tecleada pertenece a un único perfil y endpoint: nunca se reutiliza al cambiar de destino. */
  function resetKeyDraft(): void {
    keyDraft = '';
    keySessionOnly = false;
    keyError = null;
    keyringUnavailable = false;
    testModels = [];
    testStatus = null;
  }

  onDestroy(resetKeyDraft);

  function setReviewBackend(backend: 'cli' | 'http'): void {
    if (!reviewDraft) return;
    if (backend === 'cli') {
      markReview({ ...reviewDraft, backend: 'cli' });
      return;
    }
    const endpoint = selected ?? reviewDraft.endpoints[0] ?? null;
    markReview({
      ...reviewDraft,
      backend: endpoint?.backend ?? 'openAiCompat',
      activeEndpoint: endpoint?.id ?? reviewDraft.activeEndpoint
    });
  }

  function chooseEndpoint(id: string): void {
    if (!reviewDraft) return;
    const endpoint = reviewDraft.endpoints.find((candidate) => candidate.id === id);
    if (!endpoint) return;
    if (selectedEndpoint !== endpoint.id) resetKeyDraft();
    selectedEndpoint = endpoint.id;
    if (reviewDraft.backend !== 'cli') {
      markReview({ ...reviewDraft, activeEndpoint: endpoint.id, backend: endpoint.backend });
    }
  }

  function uniqueEndpointId(base: string): string {
    const used = new Set((reviewDraft?.endpoints ?? []).map((endpoint) => endpoint.id));
    if (!used.has(base)) return base;
    for (let n = 2; n < 100; n += 1) if (!used.has(`${base}-${n}`)) return `${base}-${n}`;
    return `${base}-${Date.now()}`;
  }

  function addPreset(preset: (typeof REVIEW_PRESETS)[number]): void {
    if (!reviewDraft) return;
    const id = uniqueEndpointId(preset.endpoint.id);
    const endpoint: HttpEndpoint = { ...preset.endpoint, id, label: t(preset.labelKey) };
    const next: ReviewSettings = {
      ...reviewDraft,
      endpoints: [...reviewDraft.endpoints, endpoint],
      activeEndpoint: endpoint.id,
      backend: endpoint.backend
    };
    markReview(next);
    resetKeyDraft();
    selectedEndpoint = endpoint.id;
  }

  function addBlankEndpoint(): void {
    if (!reviewDraft) return;
    const id = uniqueEndpointId('endpoint');
    const endpoint: HttpEndpoint = { id, label: t('settings.ai.review.endpoint'), backend: 'openAiCompat', baseUrl: '', model: '', requiresApiKey: true, jsonMode: 'object', maxOutputTokens: 8192 };
    const next: ReviewSettings = {
      ...reviewDraft,
      endpoints: [...reviewDraft.endpoints, endpoint],
      activeEndpoint: endpoint.id,
      backend: endpoint.backend
    };
    markReview(next);
    resetKeyDraft();
    selectedEndpoint = endpoint.id;
  }

  function updateEndpoint(id: string, patch: Partial<HttpEndpoint>): void {
    if (!reviewDraft) return;
    const endpoints = reviewDraft.endpoints.map((endpoint) => {
      if (endpoint.id !== id) return endpoint;
      const next = { ...endpoint, ...patch };
      if (patch.backend === 'anthropic') next.jsonMode = 'none';
      return next;
    });
    const active = endpoints.find((endpoint) => endpoint.id === reviewDraft?.activeEndpoint);
    markReview({
      ...reviewDraft,
      endpoints,
      ...(active && reviewDraft.backend !== 'cli' ? { backend: active.backend } : {})
    });
    testModels = [];
    testStatus = null;
  }

  function removeEndpoint(id: string): void {
    if (!reviewDraft) return;
    const endpoints = reviewDraft.endpoints.filter((endpoint) => endpoint.id !== id);
    const active = endpoints.find((endpoint) => endpoint.id === reviewDraft?.activeEndpoint) ?? endpoints[0] ?? null;
    const next: ReviewSettings = {
      ...reviewDraft,
      endpoints,
      activeEndpoint: active?.id ?? null,
      backend: active ? (reviewDraft.backend === 'cli' ? reviewDraft.backend : active.backend) : 'cli'
    };
    markReview(next);
    resetKeyDraft();
    selectedEndpoint = active?.id ?? null;
  }

  function updateReviewLimit(field: 'maxInputTokensPerCall' | 'maxTotalInputTokens' | 'maxFiles' | 'concurrency', value: string): void {
    if (!reviewDraft) return;
    const number = value.trim() === '' ? Number.NaN : Math.trunc(Number(value));
    markReview({ ...reviewDraft, [field]: number });
  }

  function endpointUrlProblem(value: string): boolean {
    try {
      const url = new URL(value.trim());
      if (url.username !== '' || url.password !== '' || url.search !== '' || url.hash !== '') return true;
      const loopback = url.hostname === 'localhost' || url.hostname === '127.0.0.1' || url.hostname === '[::1]';
      return url.protocol !== 'https:' && !(url.protocol === 'http:' && loopback);
    } catch {
      return true;
    }
  }

  function reviewProblemText(review: ReviewSettings): string | null {
    const ids = new Set<string>();
    for (const endpoint of review.endpoints) {
      if (!endpoint.id.trim() || endpoint.id.length > 64) return t('settings.ai.review.endpointInvalid');
      if (ids.has(endpoint.id)) return t('settings.ai.review.endpointInvalid');
      ids.add(endpoint.id);
      if (!endpoint.label.trim() || endpoint.label.length > 80) return t('settings.ai.review.endpointInvalid');
      if (!MODEL_RE.test(endpoint.model.trim())) return t('settings.ai.review.modelRequired');
      if (endpointUrlProblem(endpoint.baseUrl)) return t('settings.ai.review.endpointInvalid');
      if (!Number.isInteger(endpoint.maxOutputTokens) || endpoint.maxOutputTokens < 1 || endpoint.maxOutputTokens > 65_536) return t('settings.ai.review.endpointInvalid');
    }
    if (review.backend !== 'cli') {
      const active = review.activeEndpoint ? review.endpoints.find((endpoint) => endpoint.id === review.activeEndpoint) : null;
      if (!active || active.backend !== review.backend) return t('settings.ai.review.endpointInvalid');
    }
    if (!Number.isInteger(review.maxInputTokensPerCall) || review.maxInputTokensPerCall < REVIEW_INPUT_MIN || review.maxInputTokensPerCall > REVIEW_INPUT_MAX) return t('settings.ai.review.endpointInvalid');
    if (!Number.isInteger(review.maxTotalInputTokens) || review.maxTotalInputTokens < review.maxInputTokensPerCall || review.maxTotalInputTokens > REVIEW_TOTAL_MAX) return t('settings.ai.review.endpointInvalid');
    if (!Number.isInteger(review.maxFiles) || review.maxFiles < 1 || review.maxFiles > REVIEW_FILES_MAX) return t('settings.ai.review.endpointInvalid');
    if (!Number.isInteger(review.concurrency) || review.concurrency < 1 || review.concurrency > REVIEW_CONCURRENCY_MAX) return t('settings.ai.review.endpointInvalid');
    return null;
  }

  async function saveReview(): Promise<void> {
    if (!reviewDraft) return;
    const problem = reviewProblemText(reviewDraft);
    if (problem) {
      reviewError = toApiError({ code: 'AI_ENDPOINT_INVALID', message: problem });
      return;
    }
    const snapshot = cloneReview(reviewDraft);
    const ok = await panel.patchAi({ review: snapshot });
    if (!ok) {
      reviewError = panel.lastAiError ?? toApiError({ code: 'AI_ENDPOINT_INVALID', message: t('settings.ai.review.endpointInvalid') });
      return;
    }
    reviewDirty = false;
    reviewSynced = JSON.stringify(snapshot);
    reviewError = null;
    toasts.success(t('settings.ai.review.saved'));
  }

  async function saveKey(): Promise<void> {
    if (!selected || !ai) return;
    if (!ai.review.endpoints.some((endpoint) => endpoint.id === selected.id)) {
      reviewError = toApiError({ code: 'AI_ENDPOINT_INVALID', message: t('settings.ai.review.saveFirst') });
      return;
    }
    const key = keyDraft.trim();
    if (key === '') {
      keyError = toApiError({ code: 'INVALID_REFERENCE', message: t('settings.ai.review.keyRequired') });
      return;
    }
    keyBusy = true;
    keyError = null;
    try {
      const request = { profile: ai.profile.kind, endpointId: selected.id, key };
      if (keySessionOnly) {
        await panel.api.aiSetSessionApiKey(request);
        toasts.success(t('settings.ai.review.sessionKeySaved'));
      } else {
        await panel.api.aiSetApiKey(request);
        toasts.success(t('settings.ai.review.keySaved'));
      }
      resetKeyDraft();
    } catch (e) {
      const error = toApiError(e);
      keyError = error;
      if (error.code === 'AI_KEYRING_UNAVAILABLE') keyringUnavailable = true;
    } finally {
      keyBusy = false;
    }
  }

  async function testConnection(): Promise<void> {
    if (!selected || !ai) return;
    if (!ai.review.endpoints.some((endpoint) => endpoint.id === selected.id)) {
      reviewError = toApiError({ code: 'AI_ENDPOINT_INVALID', message: t('settings.ai.review.saveFirst') });
      return;
    }
    testBusy = true;
    testStatus = null;
    try {
      const result = await panel.api.aiTestEndpoint({ profile: ai.profile.kind, endpointId: selected.id });
      const models = result.models;
      testModels = [...models];
      if (models.length > 0 && selected.model.trim() === '') updateEndpoint(selected.id, { model: models[0] });
      testStatus = { ok: true, models, message: t('settings.ai.review.testOk') };
    } catch (e) {
      const error = toApiError(e);
      testModels = [];
      testStatus = { ok: false, models: [], message: error.message };
      if (error.code === 'AI_KEYRING_UNAVAILABLE') keyringUnavailable = true;
    } finally {
      testBusy = false;
    }
  }

</script>

{#if draft}
  <div class="sx">
    {#if !ai}
      <div class="loading" aria-busy="true"><span class="skeleton" style:width="100%" style:height="44px"></span></div>
    {:else}
      <label class="check">
        <input type="checkbox" checked={ai.enabled} disabled={panel.aiBusy} onchange={(e) => void panel.patchAi({ enabled: e.currentTarget.checked })} aria-describedby="set-ai-hint" />
        <span>
          <span class="main">{t('settings.ai.enable')}</span>
          <span class="hint" id="set-ai-hint">{t('settings.ai.enableHint')}</span>
        </span>
      </label>

      <fieldset class="group" disabled={!ai.enabled}>
        <legend>{t('settings.ai.profile')}</legend>
        <div class="seg" role="radiogroup" aria-label={t('settings.ai.profile')}>
          {#each ['personal', 'empresa'] as const as kind (kind)}
            <label class="opt" class:on={ai.profile.kind === kind}>
              <input type="radio" name="set-ai-profile" value={kind} checked={ai.profile.kind === kind} onchange={() => void panel.patchAi({ profile: kind })} />
              <span>{profileName(kind)}</span>
            </label>
          {/each}
        </div>
        <p class="hint">{t('settings.ai.profileHint')}</p>
        <label class="check iso">
          <input type="checkbox" checked={ai.profile.isolated} disabled={panel.aiBusy} onchange={(e) => void panel.patchAi({ isolated: e.currentTarget.checked })} aria-describedby="set-ai-iso-hint" />
          <span>
            <span class="main">{t('settings.ai.isolate')}</span>
            <span class="hint" id="set-ai-iso-hint">{t('settings.ai.isolateHint')}</span>
          </span>
        </label>
        {#if rule}
          <p class="status ok" role="status"><Icon name="info" size={14} /><span>{t('settings.ai.activeRule', { pattern: rule.rule ?? '', profile: rule.name })}</span></p>
        {:else if !panel.tabId}
          <p class="hint">{t('settings.ai.noRepo')}</p>
        {/if}
      </fieldset>

      <fieldset class="group" disabled={!ai.enabled}>
        <legend>{t('settings.ai.maxContext')}</legend>
        <label class="fieldwrap">
          <span class="sronly">{t('settings.ai.maxContext')}</span>
          <!-- Se guarda al salir del campo o con Enter; un valor fuera de rango se rechaza con aviso. -->
          <input
            class="field mono"
            type="number"
            min={MIN_CONTEXT_BYTES}
            max={MAX_CONTEXT_BYTES}
            step={1000}
            value={ai.maxContextBytes}
            aria-describedby="set-ai-ctx-hint"
            data-testid="settings-ai-max-context"
            onchange={(e) => saveMaxContext(e.currentTarget)}
            onkeydown={(e) => {
              if (e.key === 'Enter') saveMaxContext(e.currentTarget);
            }}
          />
        </label>
        <p class="hint" id="set-ai-ctx-hint">{t('settings.ai.maxContextHint')}</p>
      </fieldset>

      <fieldset class="group" disabled={!ai.enabled}>
        <legend>{t('settings.ai.provider')}</legend>
        <div class="providers" role="radiogroup" aria-label={t('settings.ai.provider')}>
          <label class="prov" class:on={ai.choice === 'auto'}>
            <input type="radio" name="set-ai-provider" value="auto" checked={ai.choice === 'auto'} onchange={() => void panel.patchAi({ choice: 'auto' })} aria-labelledby="set-p-auto" aria-describedby="set-p-auto-h" />
            <span class="pname" id="set-p-auto">{t('settings.ai.providerAuto')}</span>
            <span class="pmeta" id="set-p-auto-h">{t('settings.ai.providerAutoHint')}</span>
          </label>
          {#if ai.profile.kind === 'empresa' && ai.providers.some((x) => x.sharesLogin)}
            <p class="hint warnp" role="note" data-testid="company-shared-warning">
              <Icon name="triangle-alert" size={12} />{t('settings.ai.companySharedWarning')}
            </p>
          {/if}
          {#each ai.providers as p (p.id)}
            {@const c = cliById.get(p.id)}
            {@const acc = panel.accountOf(p.id)}
            {@const login = panel.logins[p.id]}
            {@const loginErr = login?.error ?? null}
            {@const loginCmd = login?.info?.command ?? p.loginCommand}
            <div class="provwrap" class:off={!p.enabled}>
              <label class="prov" class:on={ai.choice === p.id}>
                <input type="radio" name="set-ai-provider" value={p.id} checked={ai.choice === p.id} onchange={() => void panel.patchAi({ choice: p.id as AiChoice })} aria-labelledby="set-p-{p.id}" aria-describedby="set-p-{p.id}-m" />
                <span class="pname" id="set-p-{p.id}">{p.displayName}</span>
                <span class="pmeta" id="set-p-{p.id}-m">
                  <span class="state" data-state={c?.availability ?? 'pending'}>{cliText(c)}</span>
                  {#if c?.version}· {t('settings.ai.version', { version: c.version })}{/if}
                  · {!p.enabled ? t('settings.ai.disabledByProfile', { profile: profileName(ai.profile.kind) }) : p.consented ? t('settings.ai.consented') : t('settings.ai.notConsented')}
                  {#if c?.path}<span class="path mono">{t('settings.ai.path', { path: c.path })}</span>{/if}
                  {#if c && !c.installed && c.hint}<span class="path">{c.hint}</span>{/if}
                </span>
              </label>
              <div class="sess" data-testid="session-{p.id}">
                {#if p.sharesLogin}
                  <span class="badge warn"><Icon name="triangle-alert" size={12} />{t('settings.ai.sharedBadge')}</span>
                {:else if p.isolated}
                  <span class="badge">{t('settings.ai.isolatedBadge')}</span>
                {:else}
                  <span class="badge">{t('settings.ai.normalSession')}</span>
                {/if}
                {#if acc}
                  {#if acc.state === 'loggedIn'}
                    <span class="acct">{t('settings.ai.accountIn', { who: accountWho(acc) })}</span>
                  {:else if acc.state === 'loggedOut'}
                    <span class="acct">{t('settings.ai.accountOut')}</span>
                  {:else}
                    <span class="acct muted" title={acc.reason ?? undefined}>{t('settings.ai.accountNA')}</span>
                  {/if}
                {:else if panel.accountsLoading}
                  <span class="acct muted">{t('settings.ai.accountLoading')}</span>
                {/if}
              </div>
              {#if p.sharesLogin}
                <p class="hint warnp" role="note">{t('settings.ai.sharedWarn', { name: p.displayName })}</p>
              {:else if p.isolated && !p.isolationVerified}
                <p class="hint">{t('settings.ai.unverified')}</p>
              {/if}
              <div class="prow">
                <label class="mini">
                  <input type="checkbox" checked={p.enabled} disabled={panel.aiBusy} onchange={(e) => void panel.patchAi({ providerEnabled: { id: p.id, enabled: e.currentTarget.checked } })} />
                  <span>{t('settings.ai.usable')}</span>
                </label>
                <button
                  type="button"
                  class="btn btn-sm"
                  aria-expanded={loginFor === p.id}
                  aria-controls="set-login-{p.id}"
                  onclick={() => {
                    loginFor = loginFor === p.id ? null : p.id;
                    if (loginFor === p.id) void panel.prepareLogin(p.id);
                  }}
                >
                  <Icon name="terminal" size={13} />{loginFor === p.id ? t('settings.ai.hideLogin') : t('settings.ai.login')}
                </button>
              </div>
              <div class="modelrow" data-testid="model-{p.id}">
                <label class="mini">
                  <span>{t('settings.ai.model')}</span>
                  <select
                    class="field modelsel"
                    aria-label={t('settings.ai.modelFor', { name: p.displayName })}
                    disabled={panel.aiBusy || !p.enabled}
                    value={manualModel[p.id] ? '__other' : (p.model ?? '')}
                    onchange={(e) => selectModel(p.id, e.currentTarget.value)}
                  >
                    <option value="">{t('settings.ai.modelDefault')}</option>
                    {#each p.models as m (m)}
                      <option value={m}>{m}</option>
                    {/each}
                    {#if p.model != null && !p.models.includes(p.model)}
                      <option value={p.model}>{p.model}</option>
                    {/if}
                    <option value="__other">{t('settings.ai.modelOther')}</option>
                  </select>
                </label>
                {#if manualModel[p.id]}
                  <label class="mini">
                    <span>{t('settings.ai.modelName')}</span>
                    <input
                      class="field"
                      type="text"
                      maxlength={64}
                      placeholder={t('settings.ai.modelPlaceholder')}
                      value={modelDraft[p.id] ?? p.model ?? ''}
                      disabled={panel.aiBusy || !p.enabled}
                      aria-invalid={modelProblem[p.id] ? 'true' : undefined}
                      oninput={(e) => (modelDraft = { ...modelDraft, [p.id]: e.currentTarget.value })}
                      onchange={() => saveManualModel(p.id)}
                      onkeydown={(e) => {
                        if (e.key === 'Enter') {
                          e.preventDefault();
                          saveManualModel(p.id);
                        }
                      }}
                    />
                  </label>
                {/if}
                {#if modelProblem[p.id]}
                  <p class="hint bad" role="alert">{modelProblem[p.id]}</p>
                {:else}
                  <p class="hint">{t('settings.ai.modelHint', { name: p.displayName })}</p>
                {/if}
              </div>
              {#if loginFor === p.id}
                <div class="login" id="set-login-{p.id}" role="group" aria-label={t('settings.ai.loginTitle', { name: p.displayName })}>
                  <p>{t('settings.ai.loginBody')}</p>
                  {#if loginErr}<p class="hint bad" role="alert">{loginErr.message}</p>{/if}
                  <div class="cmdrow">
                    <code class="cmd mono">{loginCmd}</code>
                    <button type="button" class="btn btn-sm" onclick={() => void copy(loginCmd)} aria-label={`${t('settings.ai.copy')}: ${loginCmd}`}>
                      <Icon name="copy" size={13} />{t('settings.ai.copy')}
                    </button>
                    <button type="button" class="btn btn-sm btn-primary" disabled={!!loginErr} onclick={() => void launch(p.id)}>
                      <Icon name="terminal" size={13} />{t('settings.ai.openTerminal')}
                    </button>
                  </div>
                  {#if login && login.info?.command === null}<p class="hint warnp">{t('settings.ai.loginUnsafe')}</p>{/if}
                  {#if login?.info && !login.info.verified}<p class="hint">{t('settings.ai.loginUnverified')}</p>{/if}
                  {#if login?.info?.note}<p class="hint" role="status">{login.info.note}</p>{/if}
                </div>
              {/if}
            </div>
          {/each}
        </div>
        <div class="row">
          <button type="button" class="btn btn-sm btn-ghost" onclick={() => void panel.loadCli()} disabled={panel.cliLoading}>
            <Icon name="refresh-cw" size={13} spin={panel.cliLoading} />{panel.cliLoading ? t('settings.ai.checking') : t('settings.ai.refresh')}
          </button>
          <button type="button" class="btn btn-sm btn-ghost" onclick={() => void panel.loadAccounts()} disabled={panel.accountsLoading}>
            <Icon name="refresh-cw" size={13} spin={panel.accountsLoading} />{t('settings.ai.accountRefresh')}
          </button>
        </div>
      </fieldset>

      <fieldset class="group review" data-testid="settings-ai-review" disabled={!ai.enabled}>
        <legend>{t('settings.ai.review.title')}</legend>
        <p class="hint">{t('settings.ai.review.hint')}</p>
        <p class="hint warnp" role="note"><Icon name="info" size={12} />{t('settings.ai.review.consent')}</p>
        {#if !reviewDraft}
          <p class="hint">{t('settings.ai.checking')}</p>
        {:else}
          <div class="seg" role="radiogroup" aria-label={t('settings.ai.review.backend')}>
            <label class="opt" class:on={reviewDraft.backend === 'cli'}>
              <input type="radio" name="set-ai-review-backend" value="cli" checked={reviewDraft.backend === 'cli'} onchange={() => setReviewBackend('cli')} />
              <span>{t('settings.ai.review.cli')}</span>
            </label>
            <label class="opt" class:on={reviewDraft.backend !== 'cli'}>
              <input type="radio" name="set-ai-review-backend" value="http" checked={reviewDraft.backend !== 'cli'} onchange={() => setReviewBackend('http')} />
              <span>{t('settings.ai.review.http')}</span>
            </label>
          </div>

          <div class="presets" role="group" aria-label={t('settings.ai.review.presets')}>
            <span class="presetslabel">{t('settings.ai.review.presets')}</span>
            {#each REVIEW_PRESETS as preset (preset.key)}
              <button type="button" class="btn btn-sm" data-testid={`settings-ai-review-preset-${preset.key}`} onclick={() => addPreset(preset)}>
                <Icon name="plus" size={12} />{t(preset.labelKey)}
              </button>
            {/each}
            <button type="button" class="btn btn-sm" data-testid="settings-ai-review-add-endpoint" onclick={addBlankEndpoint}>
              <Icon name="plus" size={12} />{t('settings.ai.review.addEndpoint')}
            </button>
          </div>

          {#if reviewDraft.endpoints.length === 0}
            <p class="hint">{t('settings.ai.review.noEndpoints')}</p>
          {:else}
            <label class="mini endpoint-picker">
              <span>{t('settings.ai.review.endpoint')}</span>
              <select class="field" aria-label={t('settings.ai.review.endpoint')} value={selected?.id ?? ''} onchange={(e) => chooseEndpoint(e.currentTarget.value)}>
                {#each reviewDraft.endpoints as endpoint (endpoint.id)}
                  <option value={endpoint.id}>{endpoint.label}</option>
                {/each}
              </select>
            </label>
            {#if selected}
              <div class="endpoint" data-testid="settings-ai-review-endpoint">
                <div class="endpoint-head">
                  <label class="mini grow">
                    <span>{t('settings.ai.review.label')}</span>
                    <input class="field" value={selected.label} maxlength={80} oninput={(e) => updateEndpoint(selected.id, { label: e.currentTarget.value })} />
                  </label>
                  <button type="button" class="btn btn-ghost btn-icon" aria-label={t('settings.ai.review.removeEndpoint', { name: selected.label })} title={t('settings.ai.review.removeEndpoint', { name: selected.label })} onclick={() => removeEndpoint(selected.id)}>
                    <Icon name="trash" size={14} />
                  </button>
                </div>
                <div class="grid2">
                  <label class="mini">
                    <span>{t('settings.ai.review.baseUrl')}</span>
                    <input class="field mono" type="url" value={selected.baseUrl} spellcheck="false" oninput={(e) => updateEndpoint(selected.id, { baseUrl: e.currentTarget.value })} />
                  </label>
                  <label class="mini">
                    <span>{t('settings.ai.review.model')}</span>
                    <input
                      class="field mono"
                      data-testid="settings-ai-review-model"
                      value={selected.model}
                      list={testModels.length > 0 ? `review-models-${selected.id}` : undefined}
                      placeholder={t('settings.ai.modelPlaceholder')}
                      spellcheck="false"
                      oninput={(e) => updateEndpoint(selected.id, { model: e.currentTarget.value })}
                    />
                    {#if testModels.length > 0}
                      <datalist id={`review-models-${selected.id}`}>
                        {#each testModels as model (model)}<option value={model}></option>{/each}
                      </datalist>
                    {/if}
                  </label>
                </div>
                <div class="grid2">
                  <label class="mini">
                    <span>{t('settings.ai.review.backend')}</span>
                    <select class="field" value={selected.backend} onchange={(e) => updateEndpoint(selected.id, { backend: e.currentTarget.value as HttpReviewBackend })}>
                      <option value="openAiCompat">OpenAI-compatible</option>
                      <option value="anthropic">Anthropic</option>
                    </select>
                  </label>
                  <label class="mini">
                    <span>{t('settings.ai.review.jsonMode')}</span>
                    <select class="field" disabled={selected.backend === 'anthropic'} value={selected.jsonMode} onchange={(e) => updateEndpoint(selected.id, { jsonMode: e.currentTarget.value as JsonMode })}>
                      <option value="schema">{t('settings.ai.review.jsonSchema')}</option>
                      <option value="object">{t('settings.ai.review.jsonObject')}</option>
                      <option value="none">{t('settings.ai.review.jsonNone')}</option>
                    </select>
                  </label>
                </div>
                <label class="check">
                  <input type="checkbox" checked={selected.requiresApiKey} onchange={(e) => updateEndpoint(selected.id, { requiresApiKey: e.currentTarget.checked })} />
                  <span>{t('settings.ai.review.requiresKey')}</span>
                </label>
                {#if !selected.requiresApiKey}
                  <p class="hint">{t('settings.ai.review.noKeyNeeded')}</p>
                {:else}
                  <div class="keyblock">
                    <h4>{t('settings.ai.review.keyTitle')}</h4>
                    <p class="hint">{t('settings.ai.review.keyHint')}</p>
                    <label class="mini">
                      <span>{t('settings.ai.review.key')}</span>
                      <input id={`review-key-${selected.id}`} class="field mono" type="password" data-testid="settings-ai-review-key" autocomplete="new-password" spellcheck="false" bind:value={keyDraft} />
                    </label>
                    <label class="check">
                      <input type="checkbox" bind:checked={keySessionOnly} onchange={() => (keyError = null)} />
                      <span>
                        <span class="main">{t('settings.ai.review.sessionOnly')}</span>
                        <span class="hint">{t('settings.ai.review.sessionHint')}</span>
                      </span>
                    </label>
                    {#if keyringUnavailable}
                      <p class="hint warnp" role="alert"><Icon name="triangle-alert" size={12} />{t('settings.ai.review.keyringUnavailable')} {t('settings.ai.review.keyringUnavailableHint')}</p>
                    {/if}
                    {#if keyError && keyError.code !== 'AI_KEYRING_UNAVAILABLE'}
                      <p class="hint bad" role="alert">{keyError.message}</p>
                    {/if}
                  </div>
                {/if}
                <div class="row review-actions">
                  <button type="button" class="btn" data-testid="settings-ai-review-save-key" disabled={keyBusy || panel.aiBusy} onclick={() => void saveKey()}>
                    <Icon name="shield-check" size={13} />{t('settings.ai.review.saveKey')}
                  </button>
                  <button type="button" class="btn btn-sm" data-testid="settings-ai-review-test" disabled={testBusy || panel.aiBusy} onclick={() => void testConnection()}>
                    <Icon name="refresh-cw" size={13} spin={testBusy} />{testBusy ? t('settings.ai.review.testing') : t('settings.ai.review.test')}
                  </button>
                </div>
                {#if testStatus}
                  <p class:ok={testStatus.ok} class:bad={!testStatus.ok} class="hint" role={testStatus.ok ? 'status' : 'alert'}>
                    {testStatus.ok ? testStatus.message : `${t('settings.ai.review.endpointInvalid')} ${testStatus.message}`}
                  </p>
                  {#if testStatus.ok && testStatus.models.length > 0}
                    <p class="hint">{t('settings.ai.review.modelsFound', { n: testStatus.models.length })}</p>
                  {/if}
                {/if}
                <p class="hint">{t('settings.ai.review.modelHint')}</p>
              </div>
            {/if}
          {/if}

          <div class="grid2 limits">
            <label class="mini">
              <span>{t('settings.ai.review.maxInput')}</span>
              <input class="field" type="number" min={REVIEW_INPUT_MIN} max={REVIEW_INPUT_MAX} value={reviewDraft.maxInputTokensPerCall} onchange={(e) => updateReviewLimit('maxInputTokensPerCall', e.currentTarget.value)} />
            </label>
            <label class="mini">
              <span>{t('settings.ai.review.maxTotal')}</span>
              <input class="field" type="number" min={REVIEW_INPUT_MIN} max={REVIEW_TOTAL_MAX} value={reviewDraft.maxTotalInputTokens} onchange={(e) => updateReviewLimit('maxTotalInputTokens', e.currentTarget.value)} />
            </label>
            <label class="mini">
              <span>{t('settings.ai.review.maxFiles')}</span>
              <input class="field" type="number" min={1} max={REVIEW_FILES_MAX} value={reviewDraft.maxFiles} onchange={(e) => updateReviewLimit('maxFiles', e.currentTarget.value)} />
            </label>
            <label class="mini">
              <span>{t('settings.ai.review.concurrency')}</span>
              <input class="field" type="number" min={1} max={REVIEW_CONCURRENCY_MAX} value={reviewDraft.concurrency} onchange={(e) => updateReviewLimit('concurrency', e.currentTarget.value)} />
            </label>
          </div>
          <p class="hint">{t('settings.ai.review.limitsHint')}</p>
          {#if reviewError}
            <p class="hint bad" role="alert">{reviewError.message}</p>
          {/if}
          <div class="row">
            <button type="button" class="btn btn-primary" data-testid="settings-ai-review-save" disabled={panel.aiBusy} onclick={() => void saveReview()}>
              <Icon name="check" size={13} />{t('settings.ai.review.saveConfig')}
            </button>
          </div>
        {/if}
      </fieldset>
    {/if}

    <div class="group">
      <h3 id="set-rules-h">{t('settings.ai.rules')}</h3>
      <p class="hint">{t('settings.ai.rulesHint')}</p>
      {#if draft.profileRules.length === 0}
        <p class="hint">{t('settings.ai.rulesEmpty')}</p>
      {:else}
        <ul class="rules" aria-labelledby="set-rules-h">
          {#each draft.profileRules as r, i (r.pattern)}
            <li>
              <span class="pat mono">{r.pattern}</span>
              <select class="field" aria-label={`${t('settings.ai.ruleProfile')}: ${r.pattern}`} value={r.profile} onchange={(e) => panel.setRuleProfile(i, e.currentTarget.value as AiProfileKind)}>
                <option value="personal">{t('ai.dialog.profile.personal')}</option>
                <option value="empresa">{t('ai.dialog.profile.empresa')}</option>
              </select>
              <button type="button" class="btn btn-ghost btn-icon" onclick={() => panel.removeRule(i)} aria-label={t('settings.ai.ruleRemove', { pattern: r.pattern })} title={t('settings.ai.ruleRemove', { pattern: r.pattern })}>
                <Icon name="trash" size={14} />
              </button>
            </li>
          {/each}
        </ul>
      {/if}
      <form
        class="add"
        onsubmit={(e) => {
          e.preventDefault();
          addRule();
        }}
      >
        <label class="sr-only" for="set-rule-new">{t('settings.ai.ruleNew')}</label>
        <input
          id="set-rule-new"
          class="field mono newpat"
          type="text"
          spellcheck="false"
          autocomplete="off"
          placeholder={t('settings.ai.ruleNewPlaceholder')}
          bind:value={newPattern}
          oninput={() => (newProblem = null)}
          aria-invalid={newProblem !== null}
          aria-describedby="set-rule-err"
        />
        <label class="sr-only" for="set-rule-profile">{t('settings.ai.ruleProfile')}</label>
        <select id="set-rule-profile" class="field prof" bind:value={newProfile}>
          <option value="personal">{t('ai.dialog.profile.personal')}</option>
          <option value="empresa">{t('ai.dialog.profile.empresa')}</option>
        </select>
        <button type="submit" class="btn"><Icon name="plus" size={14} />{t('settings.ai.ruleAdd')}</button>
      </form>
      <p class="hint bad" id="set-rule-err" style:color={newProblem ? 'var(--danger)' : undefined} role={newProblem ? 'alert' : undefined}>
        {newProblem ? t(`settings.ai.ruleProblem.${newProblem}` as MessageKey) : ''}
      </p>
    </div>
  </div>
{/if}

<style>
  .providers {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .provwrap {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .prov {
    position: relative;
    display: grid;
    grid-template-columns: 7em 1fr;
    align-items: baseline;
    gap: var(--space-3);
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    cursor: pointer;
  }
  .prov:hover {
    border-color: var(--border-hover);
  }
  .prov.on {
    border-color: var(--accent);
    background: var(--accent-soft);
  }
  .prov input {
    position: absolute;
    inset: 0;
    opacity: 0;
    margin: 0;
    cursor: pointer;
  }
  .prov:has(input:focus-visible) {
    outline: 2px solid var(--focus-ring);
    outline-offset: 2px;
  }
  .provwrap.off .pname {
    color: var(--text-subtle);
  }
  .pname {
    font-weight: 600;
    font-size: var(--text-sm);
  }
  .pmeta {
    display: flex;
    flex-wrap: wrap;
    gap: 0 var(--space-1);
    font-size: var(--text-xs);
    color: var(--text-muted);
  }
  .path {
    flex-basis: 100%;
    color: var(--text-muted);
    word-break: break-all;
  }
  .state[data-state='available'] {
    color: var(--success);
  }
  .state[data-state='failed'] {
    color: var(--warning);
  }
  .prow {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    padding: 0 var(--space-1);
  }
  .mini {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
    font-size: var(--text-xs);
    color: var(--text-muted);
    cursor: pointer;
  }
  .mini input[type='checkbox'] {
    accent-color: var(--accent);
    width: 15px;
    height: 15px;
  }
  .mini input[type='checkbox']:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 2px;
  }
  .modelrow {
    display: grid;
    gap: var(--space-2);
    padding: 0 var(--space-1) var(--space-2);
    grid-template-columns: minmax(0, 1fr);
  }
  .modelrow .mini {
    display: grid;
    gap: var(--space-1);
    cursor: default;
    width: 100%;
  }
  .modelrow .mini > span {
    font-size: var(--text-xs);
    color: var(--text-muted);
  }
  /* Los campos de esta fila son los de siempre: ancho completo y alto de control. */
  .modelrow .field,
  .modelrow .modelsel {
    width: 100%;
    min-width: 0;
    height: var(--control-h);
    min-height: var(--control-h);
    padding: 0 var(--space-3);
    font-size: var(--text-sm);
    cursor: text;
  }
  .modelrow .modelsel {
    cursor: pointer;
  }
  .modelrow .field:disabled,
  .modelrow .modelsel:disabled {
    cursor: not-allowed;
    opacity: 0.55;
  }
  .modelrow .hint {
    margin: 0;
  }
  .login {
    padding: var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    background: var(--bg-subtle);
    font-size: var(--text-sm);
  }
  .login p {
    margin-bottom: var(--space-2);
    color: var(--text-muted);
  }
  .cmdrow {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }
  .cmd {
    flex: 1;
    min-width: 0;
    padding: 6px var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    user-select: all;
  }
  .rules {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .rules li {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }
  .pat {
    flex: 1;
    min-width: 0;
    font-size: var(--text-sm);
  }
  .rules :global(.field),
  .prof {
    width: 130px;
    flex: none;
  }
  .add {
    display: flex;
    gap: var(--space-2);
    align-items: center;
  }
  .newpat {
    flex: 1;
    min-width: 0;
    width: auto;
  }
  .hint.bad {
    min-height: 1.2em;
    color: var(--danger);
  }
  .iso {
    margin-top: var(--space-2);
  }
  .sess {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
    padding-left: 2px;
    font-size: var(--text-xs);
  }
  .badge {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 1px 8px;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: var(--bg-subtle);
    color: var(--text-muted);
  }
  .badge.warn {
    border-color: color-mix(in srgb, var(--warning) 50%, transparent);
    color: var(--warning);
  }
  .acct {
    color: var(--text);
  }
  .acct.muted {
    color: var(--text-subtle);
  }
  .warnp {
    color: var(--warning);
  }
  .presets {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
    margin-top: var(--space-3);
  }
  .presetslabel {
    color: var(--text-muted);
    font-size: var(--text-xs);
  }
  .endpoint-picker {
    margin-top: var(--space-3);
  }
  .endpoint {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    margin-top: var(--space-3);
    padding: var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    background: var(--bg-subtle);
  }
  .endpoint-head {
    display: flex;
    align-items: end;
    gap: var(--space-2);
  }
  .grid2 {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--space-3);
  }
  .grid2 > .mini,
  .grid2 .field {
    min-width: 0;
    width: 100%;
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
  .keyblock {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    padding-top: var(--space-2);
    border-top: 1px solid var(--border);
  }
  .keyblock h4 {
    margin: 0;
    font-size: var(--text-sm);
  }
  .review-actions {
    margin-top: var(--space-1);
  }
  .limits {
    margin-top: var(--space-4, 16px);
    padding-top: var(--space-3);
    border-top: 1px solid var(--border);
  }
  .hint.ok {
    color: var(--success, var(--accent));
  }
  @media (max-width: 620px) {
    .grid2 {
      grid-template-columns: 1fr;
    }
  }
</style>
