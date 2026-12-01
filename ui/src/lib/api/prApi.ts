import type {
  AiPrConflictOptions,
  NewPullRequest,
  PrAction,
  PrCheckout,
  PrCommentInput,
  PrCompleteOptions,
  PrConflictApplied,
  PrConflictResolution,
  PrConflicts,
  PrDiff,
  PrFilter,
  PrReviewThread,
  PrSupport,
  PrVote,
  PullRequestDetail,
  PullRequestPage
} from './prTypes';
import type { AiReviewOptions, AiReviewReport } from './prReviewTypes';

/**
 * Comandos de pull request (`docs/ipc.md`, «Pull requests»). Todos rechazan con `ApiError`
 * (`AUTH` con el permiso que falta en `detail`, `NOT_FOUND`, `POLICY`, `CONFLICT`,
 * `RATE_LIMITED`, `NETWORK`…). El token NO pasa por la UI: Rust lo obtiene con
 * `git credential fill` en cada llamada y lo borra.
 */
export interface PullRequestApi {
  /** PR-01: ¿admite la pestaña PR dentro de la app? Sin red. */
  pullRequestSupport(tabId: string): Promise<PrSupport>;
  /** PR-02. Páginas desde 1. */
  listPullRequests(tabId: string, filter: PrFilter, page: number): Promise<PullRequestPage>;
  /** PR-03. */
  getPullRequest(tabId: string, id: number): Promise<PullRequestDetail>;
  /**
   * PR-09: baja la rama de la PR y se cambia a ella (también desde un fork). Confirmación nativa
   * si la rama local ya existe con otro commit o si hay cambios sin confirmar; `done: false` si
   * se cancela.
   */
  checkoutPullRequest(tabId: string, id: number): Promise<PrCheckout>;
  /** PR-04. */
  createPullRequest(tabId: string, draft: NewPullRequest): Promise<PullRequestDetail>;
  /** PR-04: plantilla de descripción del repo, o `null`. */
  pullRequestTemplate(tabId: string): Promise<string | null>;
  /** PR-06: archivos cambiados y su diff (mismo `FileDiff` que el visor). */
  pullRequestDiff(tabId: string, id: number): Promise<PrDiff>;
  pullRequestThreads(tabId: string, id: number): Promise<PrReviewThread[]>;
  addPullRequestComment(tabId: string, id: number, input: PrCommentInput): Promise<PrReviewThread>;
  resolvePullRequestThread(tabId: string, id: number, threadId: string, resolved: boolean): Promise<PrReviewThread>;
  /** PR-07. El voto de rechazo (`reject`, `waitForAuthor`) abre confirmación nativa en Rust; `done: false` si se cancela. */
  votePullRequest(tabId: string, id: number, vote: PrVote, comment?: string | null): Promise<PrAction>;
  /** PR-08. Confirmación nativa; las políticas del proveedor mandan (`POLICY` si no se cumplen). */
  completePullRequest(tabId: string, id: number, options: PrCompleteOptions): Promise<PrAction>;
  /** PR-08. Abandona (Azure DevOps) o cierra (GitHub), con confirmación nativa. */
  abandonPullRequest(tabId: string, id: number): Promise<PrAction>;
    reopenPullRequest(tabId: string, id: number): Promise<PrAction>;
    /**
     * Ficheros en conflicto de la PR con sus tres versiones. Solo lectura: `git fetch` + `git
     * merge-tree`, sin tocar el árbol de trabajo.
     */
    prConflicts(tabId: string, id: number): Promise<PrConflicts>;
    /** Alternativas de resolución de un fichero en conflicto (la IA solo propone). */
    aiPrConflictOptions(tabId: string, id: number, path: string): Promise<AiPrConflictOptions>;
    /**
     * Deja la PR preparada en local (checkout de la rama, merge de la base y ficheros resueltos
     * escritos y preparados) tras la confirmación nativa. No hace commit ni push.
     */
    prApplyConflicts(
      tabId: string,
      id: number,
      resolutions: PrConflictResolution[]
    ): Promise<PrConflictApplied>;
    /**
     * «Revisar con IA» (alpha.18, solo Azure DevOps): lanza la revisión con el backend
     * configurado y resuelve con el informe final (`partial: true` si se cancela a mitad).
     * El progreso llega por el evento `ai-review-progress`. Rechaza con `AI_DISABLED`,
     * `AI_CONSENT_REQUIRED`, `AI_REVIEW_TOO_LARGE`…
     */
    aiReviewPullRequest(tabId: string, id: number, options: AiReviewOptions): Promise<AiReviewReport>;
    /** Cancela la revisión en curso de la pestaña; el informe parcial se conserva. */
    aiReviewCancel(tabId: string): Promise<void>;
    /** Último informe guardado de la PR en esa pestaña, o `null` si no hay ninguno. */
    aiReviewGet(tabId: string, id: number): Promise<AiReviewReport | null>;
  }
