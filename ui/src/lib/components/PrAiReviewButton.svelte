<script lang="ts">
  import { t } from '$lib/i18n';
  import type { PullRequestsController } from '$lib/stores/pullRequests.svelte';
  import type { PrReviewController } from '$lib/stores/prReview.svelte';
  import Icon from './Icon.svelte';

  /**
   * Botón «Revisar con IA» (§5.1): lanza la revisión, muestra su progreso (ficheros
   * hechos/total) con un «Cancelar» al lado, y enlaza al panel cuando ya hay informe.
   * Deshabilitado con motivo si la IA no está configurada.
   */
  let {
    pr,
    review,
    testid = 'pr-ai-review-button'
  }: { pr: PullRequestsController; review: PrReviewController; testid?: string } = $props();

  const d = $derived(pr.detail);
  const r = $derived(review.report?.prId === d?.id ? review.report : null);
  const aiEnabled = $derived(pr.tab.ai.state?.enabled === true);

  // El estado de la IA se pide la primera vez que aparece el botón (es una llamada sin red).
  $effect(() => {
    if (!pr.tab.ai.state) void pr.tab.ai.loadState();
  });

  const label = $derived.by(() => {
    if (review.running) {
      return review.total > 0 ? t('pr.aiReview.progress', { done: review.done, total: review.total }) : t('pr.aiReview.starting');
    }
    if (r) {
      const blocking = r.comments.filter((c) => c.severity === 'critical' || c.severity === 'major').length;
      return review.stale ? t('pr.aiReview.reviewAgain') : t('pr.aiReview.viewCount', { n: blocking });
    }
    return t('pr.aiReview.start');
  });

  function go() {
    if (!d) return;
    if (!r || review.stale) void review.start(d.id, d.sourceCommit);
    pr.setView('aiReview');
  }
</script>

{#if review.running}
  <span class="ai-running">
    <button type="button" class="btn" data-testid={testid} disabled title={t('pr.aiReview.progressTitle')}>
      <Icon name="loader" size={14} spin />{label}
    </button>
    <button type="button" class="btn" data-testid="pr-ai-review-cancel-bar" onclick={() => void review.cancel()}>
      <Icon name="ban" size={14} />{t('pr.aiReview.cancel')}
    </button>
  </span>
{:else}
  <button
    type="button"
    class="btn"
    data-testid={testid}
    onclick={go}
    disabled={!aiEnabled || !d}
    title={!aiEnabled ? t('pr.aiReview.disabledReason') : undefined}
  >
    <Icon name="sparkles" size={14} />{label}
  </button>
{/if}

<style>
  .ai-running {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
  }
</style>
