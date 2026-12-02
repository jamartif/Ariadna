<script lang="ts">
  import type { AiReviewComment, AiReviewSeverity } from '$lib/api/prReviewTypes';
  import { t, type MessageKey } from '$lib/i18n';
  import type { IconName } from '$lib/components/icons';
  import { toasts } from '$lib/stores/toasts.svelte';
  import type { Tone } from '$lib/util/pr';
  import Icon from './Icon.svelte';
  import MarkdownView from './MarkdownView.svelte';
  import PrBadge from './PrBadge.svelte';

  /**
   * Un hallazgo de la IA (§5.2): severidad y categoría, título, ruta con línea (o
   * «comentario general del fichero» si no hay ancla), cuerpo en Markdown renderizado desde
   * el AST (nunca `{@html}`) y sugerencia como bloque de código.
   */
  let {
    comment,
    ongoto,
    draft = false
  }: { comment: AiReviewComment; ongoto?: (path: string, line: number | null) => void; draft?: boolean } = $props();

  const SEV_TONE: Record<AiReviewSeverity, Tone> = { critical: 'danger', major: 'warning', minor: 'info', nit: 'muted' };
  const SEV_ICON: Record<AiReviewSeverity, IconName> = { critical: 'circle-alert', major: 'triangle-alert', minor: 'info', nit: 'minus' };
  const SEV_LABEL: Record<AiReviewSeverity, MessageKey> = {
    critical: 'pr.aiReview.severity.critical',
    major: 'pr.aiReview.severity.major',
    minor: 'pr.aiReview.severity.minor',
    nit: 'pr.aiReview.severity.nit'
  };
  const CAT_LABEL: Record<AiReviewComment['category'], MessageKey> = {
    bug: 'pr.aiReview.cat.bug',
    logic: 'pr.aiReview.cat.logic',
    security: 'pr.aiReview.cat.security',
    performance: 'pr.aiReview.cat.performance',
    tests: 'pr.aiReview.cat.tests',
    style: 'pr.aiReview.cat.style',
    maintainability: 'pr.aiReview.cat.maintainability',
    docs: 'pr.aiReview.cat.docs'
  };

  async function copyPatch(): Promise<void> {
    if (!comment.suggestion) return;
    try {
      await navigator.clipboard.writeText(comment.suggestion.replacement);
      toasts.success(t('pr.aiReview.comment.copied'));
    } catch (e) {
      toasts.error(t('pr.aiReview.comment.copyFailed'), e);
    }
  }
</script>

<article
  class="finding"
  class:draft
  data-testid={draft ? 'pr-ai-inline-draft' : 'pr-ai-comment'}
  data-severity={comment.severity}
  data-draft={draft}
>
  <p class="fhead">
    {#if draft}<PrBadge tone="muted" icon="sparkles" label={t('pr.aiReview.comment.draft')} />{/if}
    <PrBadge tone={SEV_TONE[comment.severity]} icon={SEV_ICON[comment.severity]} label={t(SEV_LABEL[comment.severity])} />
    <PrBadge tone="muted" label={t(CAT_LABEL[comment.category])} />
    <span class="title">{comment.title}</span>
  </p>
  <p class="where">
    {#if comment.anchor}
      <button
        type="button"
        class="btn btn-sm btn-ghost mono"
        data-testid="pr-ai-comment-goto"
        onclick={() => ongoto?.(comment.path, comment.anchor?.line ?? null)}
      >
        <Icon name="file-diff" size={12} />{comment.anchor.path}: {t('pr.thread.line', { line: comment.anchor.line })}
      </button>
    {:else}
      <span class="general"><Icon name="file" size={12} />{comment.path} · {t('pr.aiReview.comment.general')}</span>
    {/if}
  </p>
  <MarkdownView source={comment.body} />
  {#if comment.suggestion}
    <div class="suggestion">
      <div class="shline">
        <p class="sh">{t('pr.aiReview.comment.suggestion')}</p>
        <button type="button" class="btn btn-sm" data-testid="pr-ai-copy-patch" onclick={() => void copyPatch()}>
          <Icon name="copy" size={12} />{t('pr.aiReview.comment.copyPatch')}
        </button>
      </div>
      <pre><code>{comment.suggestion.replacement}</code></pre>
    </div>
  {/if}
</article>

<style>
  .finding {
    display: grid;
    gap: var(--space-2);
    padding: var(--space-3);
    border: 1px solid var(--border);
    border-left: 3px solid var(--border-strong);
    border-radius: var(--radius);
  }
  .finding[data-severity='critical'] {
    border-left-color: var(--danger);
  }
  .finding[data-severity='major'] {
    border-left-color: var(--warning);
  }
  .finding[data-severity='minor'] {
    border-left-color: var(--info);
  }
  .finding.draft {
    border-style: dashed;
    border-left-style: solid;
    background: var(--bg-subtle);
  }
  .fhead {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--space-2);
    margin: 0;
  }
  .title {
    font-weight: 600;
    font-size: var(--text-sm);
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .where {
    margin: 0;
    font-size: var(--text-xs);
  }
  .general {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--text-muted);
    font-family: var(--font-mono);
  }
  .suggestion {
    display: grid;
    gap: var(--space-1);
  }
  .shline {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }
  .sh {
    margin: 0;
    font-size: var(--text-xs);
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--text-muted);
  }
  pre {
    margin: 0;
    padding: var(--space-2);
    background: var(--bg-muted);
    border-radius: var(--radius);
    overflow: auto;
    font-size: var(--text-xs);
  }
</style>
