<script lang="ts">
  import type { AiReviewFileWalkthrough, AiReviewPhase } from '$lib/api/prReviewTypes';
  import { t, tn, type MessageKey } from '$lib/i18n';
  import type { PullRequestsController } from '$lib/stores/pullRequests.svelte';
  import type { AiReviewFileState, PrReviewController } from '$lib/stores/prReview.svelte';
  import type { IconName } from '$lib/components/icons';
  import { relativeTime } from '$lib/util/time';
  import type { Tone } from '$lib/util/pr';
  import AiRunOptions from './AiRunOptions.svelte';
  import EmptyState from './EmptyState.svelte';
  import Icon from './Icon.svelte';
  import MarkdownView from './MarkdownView.svelte';
  import PrAiChecks from './PrAiChecks.svelte';
  import PrAiComment from './PrAiComment.svelte';
  import PrAiReviewButton from './PrAiReviewButton.svelte';
  import PrBadge from './PrBadge.svelte';
  import PrError from './PrError.svelte';

  /**
   * Pestaña «Revisión IA» (§5.2): mientras corre, fase y progreso por fichero con los
   * hallazgos apareciendo en vivo; al terminar, veredicto, checks (Azure DevOps vs opinión de
   * la IA, separados), resumen, recorrido agrupado y hallazgos. Sin `{@html}` en ningún punto.
   */
  let { pr, review }: { pr: PullRequestsController; review: PrReviewController } = $props();

  const d = $derived(pr.detail);
  const r = $derived(review.report?.prId === d?.id ? review.report : null);

  // El informe queda obsoleto si la PR avanzó a otro commit de origen.
  $effect(() => {
    review.track(d?.sourceCommit ?? null);
  });

  // Informe guardado de una sesión anterior: se pide una vez, sin volver a pagar la revisión.
  $effect(() => {
    const id = d?.id;
    if (id !== undefined && id !== null && !review.loadedFor(id) && review.loadFailedFor !== id && !review.running && !review.loading) void review.load(id);
  });

  const PHASE_LABEL: Record<AiReviewPhase, MessageKey> = {
    collect: 'pr.aiReview.phase.collect',
    checks: 'pr.aiReview.phase.checks',
    review: 'pr.aiReview.phase.review',
    synthesis: 'pr.aiReview.phase.synthesis',
    done: 'pr.aiReview.phase.done'
  };

  const FILE_STATE_LABEL: Record<AiReviewFileState, MessageKey> = {
    pending: 'pr.aiReview.file.pending',
    reviewing: 'pr.aiReview.file.reviewing',
    done: 'pr.aiReview.file.done',
    failed: 'pr.aiReview.file.failed'
  };
  const FILE_STATE_ICON: Record<AiReviewFileState, IconName> = {
    pending: 'clock',
    reviewing: 'loader',
    done: 'circle-check',
    failed: 'circle-alert'
  };

  const RISK_TONE: Record<'low' | 'medium' | 'high', Tone> = { low: 'success', medium: 'warning', high: 'danger' };
  const RISK_LABEL: Record<'low' | 'medium' | 'high', MessageKey> = {
    low: 'pr.aiReview.risk.low',
    medium: 'pr.aiReview.risk.medium',
    high: 'pr.aiReview.risk.high'
  };
  const INTENT_LABEL: Record<'yes' | 'partial' | 'no' | 'unknown', MessageKey> = {
    yes: 'pr.aiReview.intent.yes',
    partial: 'pr.aiReview.intent.partial',
    no: 'pr.aiReview.intent.no',
    unknown: 'pr.aiReview.intent.unknown'
  };

  /** Walkthrough agrupado (`walkthroughGroups`); lo que no esté en ningún grupo, a «Otros». */
  const groups = $derived.by(() => {
    const rep = r;
    if (!rep) return [] as [string, AiReviewFileWalkthrough[]][];
    const out: [string, AiReviewFileWalkthrough[]][] = [];
    const grouped = new Set<string>();
    for (const g of rep.synthesis.walkthroughGroups) {
      const files = g.paths
        .map((p) => rep.files.find((f) => f.path === p))
        .filter((f): f is AiReviewFileWalkthrough => !!f);
      if (files.length === 0) continue;
      out.push([g.title, files]);
      for (const f of files) grouped.add(f.path);
    }
    const rest = rep.files.filter((f) => !grouped.has(f.path));
    if (rest.length > 0) out.push([t('pr.aiReview.walkthrough.rest'), rest]);
    return out;
  });

  function goto(path: string, line: number | null): void {
    pr.focus = { path, threadId: line !== null ? `ai-${line}` : 'ai' };
    pr.setView('files');
  }
</script>

<div class="scroll">
  {#if review.askingFor === d?.id && !review.running}
    <AiRunOptions
      tab={pr.tab}
      kind="review"
      startLabel={t('pr.aiReview.start')}
      onstart={(selection) => d && void review.start(d.id, d.sourceCommit, selection)}
      oncancel={() => review.cancelAsk()}
    />
  {/if}

  {#if review.running}
    <section class="blk" data-testid="pr-ai-review-progress" aria-live="polite" aria-busy="true">
      <h3>{t('pr.aiReview.starting')}</h3>
      <p class="line">
        <Icon name="loader" size={14} spin />
        {t(review.phase ? PHASE_LABEL[review.phase] : 'pr.aiReview.starting')}
        {#if review.total > 0}
          <span class="mono counter" data-testid="pr-ai-review-counter">{review.done}/{review.total}</span>
        {/if}
      </p>
      {#if review.total > 0}
        <progress class="bar" max={review.total} value={review.done}></progress>
      {/if}
      {#if Object.keys(review.files).length > 0}
        <ul class="files" data-testid="pr-ai-review-files">
          {#each Object.entries(review.files) as [path, st] (path)}
            <li data-state={st}>
              <Icon name={FILE_STATE_ICON[st]} size={13} spin={st === 'reviewing'} />
              <span class="mono path">{path}</span>
              <span class="st" data-testid="pr-ai-review-file-state">{t(FILE_STATE_LABEL[st])}</span>
            </li>
          {/each}
        </ul>
      {/if}
      {#if review.partialComments.length > 0}
        <p class="muted">{tn('pr.aiReview.partialFindings', review.partialComments.length)}</p>
      {/if}
      <p class="line">
        <button type="button" class="btn btn-sm" data-testid="pr-ai-review-cancel" onclick={() => void review.cancel()} disabled={review.cancelled}>
          <Icon name="ban" size={13} />{review.cancelled ? t('pr.aiReview.cancelling') : t('pr.aiReview.cancel')}
        </button>
      </p>
    </section>
  {:else if review.error}
    <PrError
      error={review.error}
      onretry={() => {
        if (!d) return;
        if (review.loadedFor(d.id)) {
          review.ask(d.id);
        } else {
          review.dismissError();
          void review.openOrAsk(pr);
        }
      }}
      ondismiss={() => review.dismissError()}
    />
  {/if}

  {#if review.cancelled && r}
    <p class="notice" data-testid="pr-ai-review-cancelled">
      <Icon name="triangle-alert" size={14} />
      {t('pr.aiReview.cancelled')} <span class="muted">{t('pr.aiReview.cancelledBody')}</span>
    </p>
  {/if}

  {#if r}
    <header class="blk" data-testid="pr-ai-review-header">
      <p class="line">
        <PrBadge tone={r.checks.status === 'fail' ? 'danger' : r.checks.status === 'pass' ? 'success' : r.checks.status === 'pending' ? 'warning' : 'muted'} icon={r.checks.status === 'fail' ? 'circle-alert' : r.checks.status === 'pass' ? 'circle-check' : 'clock'} label={t(r.checks.status === 'fail' ? 'pr.aiReview.verdict.fail' : r.checks.status === 'pass' ? 'pr.aiReview.verdict.pass' : r.checks.status === 'pending' ? 'pr.aiReview.verdict.pending' : 'pr.aiReview.verdict.unknown')} />
        <span class="mono muted">{r.backend}</span>
        <span class="mono muted" title={r.sourceCommit}>{t('pr.aiReview.commit', { sha: r.sourceCommit.slice(0, 8) })}</span>
        <span class="muted">{relativeTime(new Date(r.createdAt).toISOString())}</span>
      </p>
      <p class="muted">
        {t('pr.aiReview.stats', {
          files: r.stats.files,
          tokens: r.stats.inputTokens + r.stats.outputTokens,
          seconds: Math.max(1, Math.round(r.stats.durationMs / 1000))
        })}
      </p>
      <p class="line">
        {#if r.partial}<PrBadge tone="warning" icon="triangle-alert" label={t('pr.aiReview.partial')} />{/if}
        {#if review.stale}<PrBadge tone="warning" icon="history" label={t('pr.aiReview.stale')} />{/if}
      </p>
    </header>

    <!-- Resumen funcional en la cabecera: bloque propio bajo el título, bien visible y
         por delante de los checks y del walkthrough técnico (que va después). -->
    <section class="blk" aria-labelledby="pr-ai-h-sum">
      <h3 id="pr-ai-h-sum">{t('pr.aiReview.summary')}</h3>
      <div class="sum" data-testid="pr-ai-review-summary">
        <MarkdownView source={r.synthesis.summary} />
      </div>
      <p class="line">
        <PrBadge tone={RISK_TONE[r.synthesis.riskLevel]} label={t(RISK_LABEL[r.synthesis.riskLevel])} />
        <span class="muted">{t(INTENT_LABEL[r.synthesis.intentMatches])}</span>
      </p>
      {#if r.synthesis.intentNotes}<p class="muted">{r.synthesis.intentNotes}</p>{/if}
      {#if r.synthesis.missingTests.length > 0}
        <div class="sub">
          <p class="sh">{t('pr.aiReview.missingTests')}</p>
          <ul>
            {#each r.synthesis.missingTests as m, i (i)}
              <li><span class="name">{m.area}</span> <span class="muted">{m.why}</span></li>
            {/each}
          </ul>
        </div>
      {/if}
      {#if r.synthesis.highlights.length > 0}
        <div class="sub" data-testid="pr-ai-review-highlights">
          <p class="sh">{t('pr.aiReview.highlights')}</p>
          <ul>
            {#each r.synthesis.highlights as h, i (i)}
              <li>{h}</li>
            {/each}
          </ul>
        </div>
      {/if}
    </section>

    <PrAiChecks checks={r.checks} onview={() => pr.setView('overview')} />

    <section class="blk" data-testid="pr-ai-review-walkthrough" aria-labelledby="pr-ai-h-walk">
      <h3 id="pr-ai-h-walk">{t('pr.aiReview.walkthrough')} <span class="chip">{r.files.length}</span></h3>
      {#each groups as [title, files] (title)}
        <div class="wgroup" data-testid="pr-ai-review-group">
          <p class="gtitle">{title}</p>
          <ul>
            {#each files as f (f.path)}
              <li data-testid="pr-ai-review-file">
                <span class="mono path">{f.path}</span>
                {#if f.additions !== null}<span class="add">+{f.additions}</span><span class="del">−{f.deletions ?? 0}</span>{/if}
                <span class="muted walk">{f.walkthrough}</span>
              </li>
            {/each}
          </ul>
        </div>
      {/each}
      {#if r.excluded.length > 0}
        <p class="muted">{t('pr.aiReview.excluded')}: <span class="mono">{r.excluded.join(', ')}</span></p>
      {/if}
    </section>

    <section class="blk" aria-labelledby="pr-ai-h-find">
      <h3 id="pr-ai-h-find">{t('pr.aiReview.comments')} <span class="chip">{r.comments.length}</span></h3>
      {#if r.comments.length === 0}
        <p class="muted">{t('pr.aiReview.comments.none')}</p>
      {:else}
        <div class="findings">
          {#each r.comments as c (c.id)}
            <PrAiComment comment={c} ongoto={goto} />
          {/each}
        </div>
      {/if}
    </section>

    {#if review.stale}
      <p class="line">
        <button type="button" class="btn btn-sm" onclick={() => d && review.ask(d.id)}>
          <Icon name="sparkles" size={13} />{t('pr.aiReview.reviewAgain')}
        </button>
      </p>
    {/if}
  {:else if !review.running && !review.error && !review.loading && review.askingFor !== d?.id}
    <div data-testid="pr-ai-review-empty">
      <EmptyState icon="sparkles" title={t('pr.aiReview.empty.title')} body={t('pr.aiReview.empty.body')}>
        <PrAiReviewButton {pr} {review} testid="pr-ai-review-start" />
      </EmptyState>
    </div>
  {/if}
</div>

<style>
  .scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    padding: var(--space-3) var(--space-4) var(--space-5);
  }
  .blk {
    display: grid;
    gap: var(--space-2);
  }
  h3 {
    margin: 0;
    display: flex;
    align-items: center;
    gap: var(--space-2);
    font-size: var(--text-xs);
    font-weight: 700;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: var(--text-muted);
  }
  .line {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--space-2);
    margin: 0;
    font-size: var(--text-sm);
  }
  .muted {
    color: var(--text-muted);
    font-size: var(--text-sm);
    margin: 0;
  }
  .mono {
    font-family: var(--font-mono);
  }
  /* Resumen de la cabecera: texto principal (MarkdownView pinta text-md), sin
     truncar ni ocultar; `min-width: 0` evita que desborde la columna del panel. */
  .sum {
    min-width: 0;
  }
  .counter {
    font-weight: 650;
  }
  .bar {
    width: 100%;
  }
  .files {
    margin: 0;
    padding: 0;
    list-style: none;
    display: grid;
    gap: 4px;
  }
  .files li {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    font-size: var(--text-xs);
  }
  .files li[data-state='done'] :global(svg) {
    color: var(--success);
  }
  .files li[data-state='failed'] :global(svg) {
    color: var(--danger);
  }
  .files .path {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .files .st {
    margin-left: auto;
    color: var(--text-muted);
    flex: none;
  }
  .notice {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    margin: 0;
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--warning);
    border-radius: var(--radius);
    font-size: var(--text-sm);
    font-weight: 600;
  }
  .sub {
    display: grid;
    gap: var(--space-1);
  }
  .sh {
    margin: 0;
    font-size: var(--text-xs);
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--text-muted);
  }
  .sub ul {
    margin: 0;
    padding: 0;
    list-style: none;
    display: grid;
    gap: 4px;
  }
  .sub li {
    font-size: var(--text-sm);
  }
  .name {
    font-weight: 600;
  }
  .wgroup {
    display: grid;
    gap: var(--space-1);
  }
  .gtitle {
    margin: 0;
    font-size: var(--text-sm);
    font-weight: 650;
  }
  .wgroup ul {
    margin: 0;
    padding: 0;
    list-style: none;
    display: grid;
    gap: 4px;
  }
  .wgroup li {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: var(--space-2);
    font-size: var(--text-sm);
  }
  .wgroup .path {
    font-weight: 550;
  }
  .wgroup .walk {
    flex-basis: 100%;
    white-space: pre-line;
  }
  .add {
    color: var(--success);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    flex: none;
  }
  .del {
    color: var(--danger);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    flex: none;
  }
  .findings {
    display: grid;
    gap: var(--space-2);
  }
  .chip {
    padding: 0 6px;
    border: 1px solid var(--border-strong);
    border-radius: var(--pill);
    font-size: var(--text-2xs);
    color: var(--text-muted);
  }
</style>
