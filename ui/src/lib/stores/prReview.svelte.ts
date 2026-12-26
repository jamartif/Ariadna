import type { AiReviewComment, AiReviewEvent, AiReviewOptions, AiReviewPhase, AiReviewReport } from '$lib/api/prReviewTypes';
import { toApiError, type AiRunSelection, type ApiError } from '$lib/api/types';
import type { PullRequestsController } from './pullRequests.svelte';
import type { TabState } from './tab.svelte';

/** Estado de un fichero durante la revisión (§5.2: pendiente / revisando / hecho / fallo). */
export type AiReviewFileState = 'pending' | 'reviewing' | 'done' | 'failed';

/**
 * «Revisar con IA» de UNA pestaña (alpha.18). El informe lo compone Rust y llega por
 * `ai_review_pull_request`; aquí solo hay una vista del progreso (evento
 * `ai-review-progress`), el último informe, el error y la cancelación. La IA solo propone:
 * desde aquí no se publica nada en el proveedor.
 *
 * Una revisión por pestaña: `start` ignora llamadas si ya hay una en curso. El informe queda
 * marcado como obsoleto cuando la PR avanza a otro `sourceCommit` (igual que
 * `AiSuggestion::is_stale`).
 */
export class PrReviewController {
  // ---- Informe ----
  report = $state.raw<AiReviewReport | null>(null);
  loading = $state(false);
  loaded = $state(false);
  /** PR cuyo último informe ya se intentó cargar (incluido «no hay informe»). */
  loadedPrId = $state<number | null>(null);
  error = $state.raw<ApiError | null>(null);
  /** PR cuyo informe no se pudo cargar (para no reintentar sola la carga). */
  loadFailedFor = $state<number | null>(null);
  /** PR que espera la confirmación de modelo y esfuerzo. */
  askingFor = $state<number | null>(null);

  // ---- Progreso (mientras corre) ----
  running = $state(false);
  phase = $state<AiReviewPhase | null>(null);
  done = $state(0);
  total = $state(0);
  files = $state.raw<Record<string, AiReviewFileState>>({});
  partialComments = $state.raw<AiReviewComment[]>([]);
  tokens = $state.raw<{ input: number; output: number }>({ input: 0, output: 0 });
  /** `true` desde que se pide cancelar: la UI muestra «cancelado» y conserva lo parcial. */
  cancelled = $state(false);

  /** Commit de origen actual de la PR abierta (lo informa el panel con `track`). */
  private sourceCommit = $state<string | null>(null);

  private unlisten: (() => void) | null = null;
  private disposed = false;
  private run = 0;
  /** Promesa de la carga en curso (`load`), para que `openOrAsk` pueda esperarla. */
  private pending: Promise<void> | null = null;

  constructor(readonly tab: TabState) {
    void this.subscribe();
    tab.onHibernate(() => this.release());
  }

  get api() {
    return this.tab.api;
  }

  private async subscribe(): Promise<void> {
    try {
      this.unlisten = await this.tab.api.listen('ai-review-progress', (ev) => this.onEvent(ev));
    } catch {
      /* sin eventos (p. ej. backend de pruebas) la revisión funciona, solo sin progreso */
    }
  }

  /** La PR avanzó desde la revisión: el informe ya no describe el código actual. */
  get stale(): boolean {
    return this.report !== null && this.sourceCommit !== null && this.report.sourceCommit !== this.sourceCommit;
  }

  /** Hallazgos `critical` + `major`: el contador del botón «Ver revisión (n)». */
  get blockingFindings(): number {
    return this.report ? this.report.comments.filter((c) => c.severity === 'critical' || c.severity === 'major').length : 0;
  }

  /** El panel informa del commit de origen de la PR abierta (cambia al recargar el detalle). */
  track(sourceCommit: string | null): void {
    this.sourceCommit = sourceCommit;
  }

  loadedFor(prId: number): boolean {
    return this.loadedPrId === prId;
  }

  /** Muestra la pregunta de modelo y esfuerzo para la PR (salvo mientras ya corre una revisión). */
  ask(prId: number): void {
    if (this.running) return;
    this.error = null;
    this.askingFor = prId;
  }

  cancelAsk(): void {
    this.askingFor = null;
  }

  private onEvent(ev: AiReviewEvent): void {
    if (this.disposed || ev.tabId !== this.tab.id || !this.running) return;
    switch (ev.kind) {
      case 'phase':
        this.phase = ev.phase;
        break;
      case 'fileStarted':
      case 'fileDone':
      case 'fileFailed': {
        const next = { ...this.files };
        for (const p of ev.paths) next[p] = ev.kind === 'fileStarted' ? 'reviewing' : ev.kind === 'fileDone' ? 'done' : 'failed';
        this.files = next;
        this.done = ev.done;
        this.total = ev.total;
        break;
      }
      case 'partialComments': {
        const seen = new Set(this.partialComments.map((c) => c.id));
        this.partialComments = [...this.partialComments, ...ev.comments.filter((c) => !seen.has(c.id))];
        break;
      }
      case 'tokens':
        this.tokens = { input: ev.input, output: ev.output };
        break;
      case 'finished':
        this.running = false;
        this.phase = null;
        // Al cancelar llega `ok: false` sin error: no es un fallo, el informe parcial llega
        // con la resolución del comando.
        if (!ev.ok && ev.error && !this.cancelled) this.error = toApiError(ev.error);
        break;
    }
  }

  /** Lanza la revisión de la PR. El informe llega al resolverse la promesa; el progreso, por evento. */
  async start(prId: number, sourceCommit: string | null, selection: AiRunSelection | null): Promise<void> {
    if (this.running || this.disposed) return;
    const mine = ++this.run;
    this.askingFor = null;
    this.sourceCommit = sourceCommit;
    this.running = true;
    this.cancelled = false;
    this.phase = null;
    this.done = 0;
    this.total = 0;
    this.files = {};
    this.partialComments = [];
    this.tokens = { input: 0, output: 0 };
    this.error = null;
    const options: AiReviewOptions = {
      includeNits: false,
      minSeverity: 'minor',
      // Decisión 5 del plan (§8.4): los comentarios, en el idioma de la UI.
      language: this.tab.ai.options.language === 'auto' ? null : this.tab.ai.options.language,
      selection
    };
    try {
      const report = await this.api.aiReviewPullRequest(this.tab.id, prId, options);
      if (mine !== this.run || this.disposed) return;
      this.report = report;
      this.loaded = true;
      this.loadedPrId = prId;
    } catch (e) {
      if (mine !== this.run || this.disposed) return;
      this.error = toApiError(e);
    } finally {
      if (mine === this.run) {
        this.running = false;
        this.phase = null;
      }
    }
  }

  /** Cancela la revisión en curso: el informe parcial (`partial: true`) se conserva. */
  async cancel(): Promise<void> {
    if (!this.running || this.cancelled) return;
    this.cancelled = true;
    try {
      await this.api.aiReviewCancel(this.tab.id);
    } catch {
      /* si el comando falla, la revisión terminará igual y su error se verá al acabar */
    }
  }

  /** Trae el último informe guardado de la PR (para reabrirlo sin volver a pagar). */
  async load(prId: number): Promise<void> {
    if (this.disposed) return;
    if (this.loading) return this.pending ?? undefined;
    if (this.loadedPrId === prId) return;
    if (this.loadFailedFor !== null) {
      // El error anterior era de la carga: una petición nueva lo sustituye.
      this.loadFailedFor = null;
      this.error = null;
    }
    this.loading = true;
    let resolveDone!: () => void;
    const request = new Promise<void>((resolve) => {
      resolveDone = resolve;
    });
    this.pending = request;
    void (async () => {
      try {
        const r = await this.api.aiReviewGet(this.tab.id, prId);
        if (this.disposed) return;
        this.report = r?.prId === prId ? r : null;
        this.loaded = true;
        this.loadedPrId = prId;
      } catch (e) {
        if (!this.disposed) {
          this.loadFailedFor = prId;
          this.error = toApiError(e);
        }
      } finally {
        if (this.pending === request) this.pending = null;
        if (!this.disposed) this.loading = false;
        resolveDone();
      }
    })();
    return request;
  }

  /**
   * Entra en la vista de revisión: espera a que termine cualquier carga en curso, carga el
   * informe guardado si hace falta y solo pregunta si no hay informe o está obsoleto.
   */
  async openOrAsk(pr: PullRequestsController): Promise<void> {
    const prId = pr.detail?.id;
    if (prId === undefined || prId === null || this.running || this.disposed) return;
    if (!this.loadedFor(prId)) {
      if (this.loading) {
        await this.pending;
        if (this.loadFailedFor === prId) return;
      }
      if (!this.loadedFor(prId)) {
        await this.load(prId);
        if (!this.loadedFor(prId)) return;
      }
    }
    const detail = pr.detail;
    if (this.disposed || !detail || detail.id !== prId) return;
    this.track(detail.sourceCommit);
    if (this.report?.prId !== prId || this.stale) this.ask(prId);
  }

  dismissError(): void {
    this.error = null;
  }

  release(): void {
    this.run++;
    this.running = false;
    this.report = null;
    this.loaded = false;
    this.loadedPrId = null;
    this.partialComments = [];
    this.askingFor = null;
    if (this.loadFailedFor !== null) {
      this.loadFailedFor = null;
      this.error = null;
    }
  }

  dispose(): void {
    this.disposed = true;
    this.run++;
    this.unlisten?.();
    this.unlisten = null;
  }
}

const registry = new WeakMap<TabState, PrReviewController>();

export function aiReviewOf(tab: TabState): PrReviewController {
  let c = registry.get(tab);
  if (!c) {
    c = new PrReviewController(tab);
    registry.set(tab, c);
  }
  return c;
}
