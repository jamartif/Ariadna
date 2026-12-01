<script lang="ts">
  import type { AiReviewBuild, AiReviewCheckVerdict, AiReviewLocalCheck } from '$lib/api/prReviewTypes';
  import { t, tn, type MessageKey } from '$lib/i18n';
  import type { IconName } from '$lib/components/icons';
  import { CHECK_ICON, CHECK_LABEL, CHECK_TONE, type Tone } from '$lib/util/pr';
  import PrBadge from './PrBadge.svelte';

  /**
   * Veredicto de checks (§5.2) en tres grupos claramente separados: Azure DevOps
   * (autoritativo: políticas y builds), validaciones de Ariadna y opinión de la IA.
   * La parte de la IA nunca se presenta como estado del servidor.
   */
  let { checks }: { checks: AiReviewCheckVerdict } = $props();

  const LOCAL_TONE: Record<AiReviewLocalCheck['status'], Tone> = { pass: 'success', fail: 'danger', pending: 'warning', unknown: 'muted' };
  const LOCAL_ICON: Record<AiReviewLocalCheck['status'], IconName> = { pass: 'circle-check', fail: 'circle-alert', pending: 'clock', unknown: 'minus' };
  const LOCAL_LABEL: Record<AiReviewLocalCheck['status'], MessageKey> = {
    pass: 'pr.check.passing',
    fail: 'pr.check.failing',
    pending: 'pr.check.pending',
    unknown: 'pr.aiReview.checks.unknown'
  };

  const VERDICT_TONE: Record<AiReviewCheckVerdict['status'], Tone> = { pass: 'success', fail: 'danger', pending: 'warning', unknown: 'muted' };
  const VERDICT_ICON: Record<AiReviewCheckVerdict['status'], IconName> = { pass: 'circle-check', fail: 'circle-alert', pending: 'clock', unknown: 'minus' };
  const VERDICT_LABEL: Record<AiReviewCheckVerdict['status'], MessageKey> = {
    pass: 'pr.aiReview.verdict.pass',
    fail: 'pr.aiReview.verdict.fail',
    pending: 'pr.aiReview.verdict.pending',
    unknown: 'pr.aiReview.verdict.unknown'
  };

  const buildIcon = (b: AiReviewBuild): IconName => CHECK_ICON[b.status];
  const buildTone = (b: AiReviewBuild): Tone => CHECK_TONE[b.status];
</script>

<section class="blk" aria-labelledby="pr-ai-h-checks">
  <h3 id="pr-ai-h-checks">{t('pr.aiReview.checks')}</h3>
  <p class="vline">
    <PrBadge tone={VERDICT_TONE[checks.status]} icon={VERDICT_ICON[checks.status]} label={t(VERDICT_LABEL[checks.status])} />
  </p>

  <div class="group" data-testid="pr-ai-checks-azure">
    <p class="gtitle">{t('pr.aiReview.checks.azure')}</p>
    <p class="hint">{t('pr.aiReview.checks.azureHint')}</p>
    <ul>
      {#each checks.azure as p, i (i)}
        <li>
          <PrBadge tone={CHECK_TONE[p.status]} icon={CHECK_ICON[p.status]} label={t(CHECK_LABEL[p.status])} />
          <span class="name">{p.name}</span>
          {#if p.blocking === true}<span class="tag">{t('pr.check.blocking')}</span>{/if}
        </li>
      {/each}
      {#each checks.builds as b (b.id)}
        <li>
          <PrBadge tone={buildTone(b)} icon={buildIcon(b)} label={t(CHECK_LABEL[b.status])} />
          <span class="name">{b.name}</span>
          {#if b.failedTask}<span class="muted mono">{b.failedTask}</span>{/if}
        </li>
      {/each}
      {#if checks.azure.length === 0 && checks.builds.length === 0}
        <li class="muted">{t('pr.aiReview.checks.none')}</li>
      {/if}
    </ul>
  </div>

  <div class="group" data-testid="pr-ai-checks-local">
    <p class="gtitle">{t('pr.aiReview.checks.local')}</p>
    <ul>
      {#each checks.local as c (c.id)}
        <li>
          <PrBadge tone={LOCAL_TONE[c.status]} icon={LOCAL_ICON[c.status]} label={t(LOCAL_LABEL[c.status])} />
          <span class="name">{c.name}</span>
          {#if c.detail}<span class="muted">{c.detail}</span>{/if}
        </li>
      {/each}
      {#if checks.local.length === 0}
        <li class="muted">{t('pr.aiReview.checks.none')}</li>
      {/if}
    </ul>
  </div>

  <div class="group" data-testid="pr-ai-checks-ai">
    <p class="gtitle">{t('pr.aiReview.checks.ai')}</p>
    <p class="hint">{t('pr.aiReview.checks.aiHint')}</p>
    <p class="line">
      <PrBadge tone={checks.aiBlocking > 0 ? 'danger' : 'success'} icon={checks.aiBlocking > 0 ? 'circle-alert' : 'circle-check'} label={tn('pr.aiReview.checks.aiBlocking', checks.aiBlocking)} />
    </p>
  </div>
</section>

<style>
  .blk {
    display: grid;
    gap: var(--space-2);
  }
  h3 {
    margin: 0;
    font-size: var(--text-xs);
    font-weight: 700;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: var(--text-muted);
  }
  .vline {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    margin: 0;
  }
  .group {
    display: grid;
    gap: 4px;
    padding: var(--space-2);
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }
  .gtitle {
    margin: 0;
    font-size: var(--text-sm);
    font-weight: 650;
  }
  .hint {
    margin: 0;
    font-size: var(--text-xs);
    color: var(--text-muted);
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
    display: grid;
    gap: 4px;
  }
  li {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--space-2);
    font-size: var(--text-sm);
  }
  .name {
    font-weight: 600;
  }
  .tag {
    padding: 0 6px;
    border: 1px solid var(--border-strong);
    border-radius: var(--pill);
    font-size: var(--text-2xs);
    color: var(--text-muted);
  }
  .muted {
    color: var(--text-muted);
    font-size: var(--text-sm);
    margin: 0;
  }
  .line {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 0;
  }
</style>
