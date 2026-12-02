import type { Api } from '$lib/api/api';
import {
  ApiError,
  toApiError,
  type DiffHunk,
  type GitPath,
  type Snapshot,
  type SessionEvent,
  type StatusEntry,
  type TabInfo
} from '$lib/api/types';
import { t } from '$lib/i18n';
import { amendRefusalText } from '$lib/util/amendReason';
import { bulkStageable, groupEntries, SECTION_ORDER, type SectionId } from '$lib/util/changes';
import { pathKey, pathText } from '$lib/util/gitpath';
import { AiController } from './ai.svelte';
import { toasts } from './toasts.svelte';

export interface Selection {
  section: SectionId;
  key: string;
  path: GitPath;
}

export type Panel = 'changes' | 'history' | 'branches' | 'stashes' | 'conflicts' | 'pullRequests';

const DRAFT_PREFIX = 'ariadna.draft:';

/**
 * Ventana en la que no se repite la petición de estado al cambiar de pestaña: volver enseguida a la
 * pestaña que acabas de dejar no debe duplicar llamadas.
 */
const REPO_REFRESH_COALESCE_MS = 1500;

/** Une resumen y descripción: sin línea en blanco sobrante si no hay descripción. */
export function joinMessage(summary: string, description: string): string {
  const s = summary.trim();
  const d = description.trim();
  return d === '' ? s : `${s}\n\n${d}`;
}

/** Separa un mensaje completo en resumen (1.ª línea) y descripción (el resto, sin blancos iniciales). */
export function splitMessage(message: string): { summary: string; description: string } {
  const i = message.indexOf('\n');
  if (i < 0) return { summary: message, description: '' };
  return { summary: message.slice(0, i), description: message.slice(i + 1).replace(/^\s*\n/, '').trimEnd() };
}

function loadDraft(path: string): { summary: string; description: string } {
  try {
    const raw = localStorage.getItem(DRAFT_PREFIX + path);
    if (!raw) return { summary: '', description: '' };
    try {
      const o = JSON.parse(raw) as { summary?: unknown; description?: unknown };
      if (o && typeof o === 'object' && typeof o.summary === 'string') {
        return { summary: o.summary, description: typeof o.description === 'string' ? o.description : '' };
      }
    } catch {
      /* borrador antiguo: texto plano */
    }
    return splitMessage(raw);
  } catch {
    return { summary: '', description: '' };
  }
}

/**
 * Estado de UNA pestaña de repositorio. La verdad vive en Rust: esto es una vista
 * del último `Snapshot` con revisión mayor. Un snapshot con revisión menor o igual
 * que la vigente se descarta (ipc.md, «Revisión»).
 */
export class TabState {
  info = $state.raw<TabInfo>() as TabInfo;
  snapshot = $state.raw<Snapshot | null>(null);
  loading = $state(true);
  sessionError = $state.raw<ApiError | null>(null);
  panel = $state<Panel>('changes');
  selected = $state.raw<Selection | null>(null);
  showIgnored = $state(false);
  private ignoredSeq = 0;
  /**
   * El interruptor de ignorados se quedó sin aplicar (todos los reintentos vinieron `null`): el
   * próximo refresco normal vuelve a pedir los ignorados para que no quede «activado» sin efecto.
   */
  private ignoredDirty = false;
  filter = $state('');
  /** Claves `sección:ruta` con una operación en curso hasta el próximo snapshot. */
  pending = $state.raw<ReadonlySet<string>>(new Set());
  operations = $state.raw<{ id: number; label: string }[]>([]);
  /** Primera línea del commit («Resumen») y cuerpo («Descripción»): dos campos separados. */
  summary = $state('');
  description = $state('');
  amend = $state(false);
  /** Lo que había antes de activar «amend», para restaurarlo al desactivar. */
  private savedFields = { summary: '', description: '' };
  /** Turno de la activación de amend en curso: descarta lecturas que llegan tarde. */
  private amendEpoch = 0;
  committing = $state(false);
  /** Generación de mensajes con IA (solo propone; nunca crea el commit). */
  readonly ai: AiController;

  /** Descartados (para tests y depuración). */
  discardedSnapshots = 0;
  /** Pestaña oculta que liberó su snapshot y su historial; se rehidrata al activarse. */
  hibernated = $state(false);
  private hibernateHooks = new Set<() => void>();

  private selectedIndex = 0;
  private pendingTimer: ReturnType<typeof setTimeout> | null = null;
  private unlisten: (() => void)[] = [];
  private disposed = false;
  /** Oyentes de «este repo cambió» (los registran el historial y las PRs al crearse). */
  private repoWatchers = new Set<() => void>();
  /** Última vez que se pidió el estado del repo, para no repetirlo al cambiar de pestaña. */
  private lastRepoRefresh = 0;

  readonly sections = $derived(groupEntries(this.snapshot?.status.entries ?? []));
  readonly revision = $derived(this.snapshot?.revision ?? 0);

  constructor(
    readonly api: Api,
    info: TabInfo
  ) {
    this.info = info;
    const d = loadDraft(info.path);
    this.summary = d.summary;
    this.description = d.description;
    this.ai = new AiController(this);
  }

  /** Mensaje completo que se envía a `commit`: `resumen + "\n\n" + descripción`. */
  get message(): string {
    return joinMessage(this.summary, this.description);
  }

  get id(): string {
    return this.info.tabId;
  }

  get stagedCount(): number {
    return this.sections.staged.length;
  }

  // ---- Ciclo de vida ------------------------------------------------------------

  async attach(): Promise<void> {
    const offs = await Promise.all([
      this.api.listen('snapshot', (p) => {
        if (p.tabId === this.id) this.applySnapshot(p.snapshot);
      }),
      this.api.listen('tab-updated', (p) => {
        if (p.tabId === this.id) this.updateInfo(p);
      }),
      this.api.listen('session-event', (ev) => {
        if (ev.sessionId === this.id) this.onSessionEvent(ev);
      })
    ]);
    if (this.disposed) offs.forEach((f) => f());
    else this.unlisten = offs;
  }

  dispose(): void {
    this.disposed = true;
    this.unlisten.forEach((f) => f());
    this.unlisten = [];
    if (this.pendingTimer) clearTimeout(this.pendingTimer);
    this.ai.dispose();
  }

  async load(): Promise<void> {
    this.loading = true;
    this.sessionError = null;
    try {
      const snap = await this.api.getSnapshot(this.id);
      this.applySnapshot(snap);
    } catch (e) {
      this.sessionError = toApiError(e);
    } finally {
      this.loading = false;
    }
  }

  updateInfo(info: TabInfo): void {
    // Si la pestaña pasa a apuntar a otra carpeta es otro repositorio: cualquier lectura de amend
    // en vuelo es de la carpeta anterior.
    if (info.path !== this.info.path) this.invalidateAmend();
    this.info = info;
    if (info.missing && !this.sessionError) {
      this.sessionError = new ApiError({ code: 'REPO_MISSING', message: t('banner.missing', { path: info.path }) });
    }
  }

  private onSessionEvent(ev: SessionEvent): void {
    const k = ev.kind;
    switch (k.type) {
      case 'operationStarted':
        this.operations = [...this.operations, { id: k.operationId, label: k.label }];
        toasts.announce(k.label);
        break;
      case 'operationFinished':
        this.operations = this.operations.filter((o) => o.id !== k.operationId);
        break;
      case 'refreshFailed':
        this.sessionError = toApiError(k.error);
        break;
      default:
        break;
    }
  }

  // ---- Hibernación -----------------------------------------------------------------------

  /** Registra algo que liberar al hibernar (historial, diffs cargados…). Devuelve el des-registro. */
  onHibernate(fn: () => void): () => void {
    this.hibernateHooks.add(fn);
    return () => this.hibernateHooks.delete(fn);
  }

  /** ¿Se puede soltar sin perder trabajo? No si hay operaciones, commit en marcha o integración. */
  get canHibernate(): boolean {
    if (this.hibernated || this.disposed) return false;
    if (this.loading || this.committing || this.operations.length > 0 || this.pending.size > 0) return false;
    if (this.ai.status === 'generating') return false;
    if (this.info.busy || this.info.missing || this.info.conflictCount > 0) return false;
    if ((this.snapshot?.integration ?? 'none') !== 'none') return false;
    return true;
  }

  /**
   * Libera lo pesado (snapshot e historial cargado). Se conservan el borrador del commit, el
   * panel elegido y los contadores de `info`. Devuelve `false` si no procede.
   */
  hibernate(): boolean {
    if (!this.canHibernate) return false;
    this.hibernated = true;
    for (const fn of this.hibernateHooks) fn();
    this.snapshot = null;
    this.selected = null;
    this.selectedIndex = 0;
    this.clearPending();
    return true;
  }

  /** Al activarse: vuelve a pedir el estado a Rust (que además refresca al activar). */
  wake(): void {
    if (!this.hibernated) return;
    this.hibernated = false;
    void this.load();
  }

  /** Aplica un snapshot. Devuelve `false` si se descartó por tener revisión antigua. */
  applySnapshot(s: Snapshot): boolean {
    // Hibernada: no se guarda nada; al despertar `load()` trae el estado vigente.
    if (this.hibernated) return false;
    const current = this.snapshot;
    if (current && s.revision <= current.revision) {
      this.discardedSnapshots++;
      return false;
    }
    this.snapshot = s;
    this.sessionError = null;
    this.loading = false;
    this.clearPending();
    this.reconcileSelection();
    return true;
  }

  // ---- Selección ---------------------------------------------------------------------

  select(section: SectionId, entry: StatusEntry): void {
    const list = this.sections[section];
    this.selectedIndex = Math.max(0, list.indexOf(entry));
    this.selected = { section, key: pathKey(entry.path), path: entry.path };
  }

  isSelected(section: SectionId, entry: StatusEntry): boolean {
    return this.selected?.section === section && this.selected.key === pathKey(entry.path);
  }

  private visibleSections(): SectionId[] {
    return SECTION_ORDER.filter((s) => s !== 'ignored' || this.showIgnored);
  }

  private reconcileSelection(): void {
    const sel = this.selected;
    const secs = this.sections;
    const has = (s: SectionId, key: string) => secs[s].some((e) => pathKey(e.path) === key);
    if (sel) {
      if (has(sel.section, sel.key)) return;
      // El archivo cambió de sección (p. ej. se preparó): se sigue su ruta.
      const moved = this.visibleSections().find((s) => s !== 'conflicts' && has(s, sel.key));
      if (moved) {
        const entry = secs[moved].find((e) => pathKey(e.path) === sel.key) as StatusEntry;
        this.select(moved, entry);
        return;
      }
      // Desapareció: el vecino en la misma sección.
      const list = secs[sel.section];
      const neighbor = list[Math.min(this.selectedIndex, list.length - 1)];
      if (neighbor) {
        this.select(sel.section, neighbor);
        return;
      }
    }
    const first = this.visibleSections()
      .filter((s) => s !== 'conflicts')
      .map((s) => ({ s, e: secs[s][0] }))
      .find((x) => x.e);
    this.selected = null;
    if (first?.e) this.select(first.s, first.e);
  }

  // ---- Operaciones -------------------------------------------------------------------

  private markPending(keys: string[]): void {
    this.pending = new Set([...this.pending, ...keys]);
  }

  private clearPending(): void {
    if (this.pending.size) this.pending = new Set();
    if (this.pendingTimer) clearTimeout(this.pendingTimer);
    this.pendingTimer = null;
  }

  private armPendingFallback(): void {
    if (this.pendingTimer) clearTimeout(this.pendingTimer);
    this.pendingTimer = setTimeout(() => this.clearPending(), 2500);
  }

  /** Ejecuta una mutación mostrando el error como toast; refresca si el hunk ya no existe. */
  private async run<T>(title: string, keys: string[], fn: () => Promise<T>): Promise<T | undefined> {
    this.markPending(keys);
    try {
      const out = await fn();
      this.armPendingFallback();
      return out;
    } catch (e) {
      this.clearPending();
      const err = toApiError(e);
      toasts.error(title, err);
      if (err.code === 'HUNK_NOT_FOUND' || err.code === 'PATCH_REJECTED') void this.refresh();
      return undefined;
    }
  }

  async stage(section: SectionId, entries: StatusEntry[]): Promise<void> {
    if (entries.length === 0) return;
    await this.run(
      t('op.stageFailed'),
      entries.map((e) => `${section}:${pathKey(e.path)}`),
      () => this.api.stage(this.id, entries.map((e) => e.path))
    );
  }

  async unstage(entries: StatusEntry[]): Promise<void> {
    if (entries.length === 0) return;
    await this.run(
      t('op.unstageFailed'),
      entries.map((e) => `staged:${pathKey(e.path)}`),
      () => this.api.unstage(this.id, entries.map((e) => e.path))
    );
  }

  async stageAll(): Promise<void> {
    const s = this.sections;
    await this.stage('unstaged', bulkStageable(s.unstaged));
  }

  async unstageAll(): Promise<void> {
    await this.unstage(this.sections.staged);
  }

  async discard(section: SectionId, entries: StatusEntry[]): Promise<boolean> {
    if (entries.length === 0) return false;
    const res = await this.run(
      t('op.discardFailed'),
      entries.map((e) => `${section}:${pathKey(e.path)}`),
      () => this.api.discard(this.id, entries.map((e) => e.path))
    );
    if (!res || !res.done) {
      this.clearPending();
      return false;
    }
    toasts.announce(t('op.discarded', { n: entries.length }));
    return true;
  }

  async stageHunk(path: GitPath, hunk: DiffHunk): Promise<void> {
    await this.run(t('op.stageHunkFailed'), [], () => this.api.stageHunk(this.id, path, hunk));
  }

  async unstageHunk(path: GitPath, hunk: DiffHunk): Promise<void> {
    await this.run(t('op.unstageHunkFailed'), [], () => this.api.unstageHunk(this.id, path, hunk));
  }

  /** Prepara solo las líneas `lines` (índices en `hunk.lines`). `true` si Rust lo aplicó. */
  async stageLines(path: GitPath, hunk: DiffHunk, lines: number[]): Promise<boolean> {
    const done = await this.run(t('op.stageLinesFailed'), [], async () => {
      await this.api.stageLines(this.id, path, hunk, lines);
      return true;
    });
    return done === true;
  }

  /** Quita de preparados solo las líneas `lines` del hunk preparado. */
  async unstageLines(path: GitPath, hunk: DiffHunk, lines: number[]): Promise<boolean> {
    const done = await this.run(t('op.unstageLinesFailed'), [], async () => {
      await this.api.unstageLines(this.id, path, hunk, lines);
      return true;
    });
    return done === true;
  }

  /** Muestra u oculta los ignorados; al mostrarlos hay que pedírselos a Rust, que no los lista si nadie los mira. */
  async setShowIgnored(on: boolean): Promise<void> {
    const before = this.showIgnored;
    this.showIgnored = on;
    // Pulsaciones seguidas: solo vale la respuesta de la última (pueden llegar desordenadas).
    const seq = ++this.ignoredSeq;
    try {
      // `null` = refresco omitido (había otro en curso o una mutación): es transitorio, así que se
      // reintenta hasta tres veces con espera creciente. Antes se reintentaba una sola vez y, si esa
      // también venía `null`, el interruptor se quedaba «activado» sin aplicar nada.
      let s = null;
      for (let intento = 0; intento < 3 && !s; intento++) {
        if (intento > 0) {
          await new Promise((r) => setTimeout(r, 250 * 2 ** (intento - 1)));
          if (seq !== this.ignoredSeq) return;
        }
        s = await this.api.refresh(this.id, on);
      }
      if (seq !== this.ignoredSeq) return;
      if (s) {
        this.applySnapshot(s);
        this.ignoredDirty = false;
      } else {
        // Sigue sin aplicarse: el próximo refresco normal vuelve a pedir los ignorados.
        this.ignoredDirty = true;
      }
    } catch (e) {
      // Un error de una pulsación anterior no debe pintarse como si fuera el de la última.
      if (seq === this.ignoredSeq) {
        this.showIgnored = before;
        this.sessionError = toApiError(e);
      }
    }
  }

  async refresh(): Promise<void> {
    try {
      // Si el interruptor de ignorados quedó sin aplicar, el refresco normal reenvía el valor
      // ACTUAL de `showIgnored` (que puede ser `false`: quizá lo que falló fue APAGARLO, y pedir
      // solo `true` dejaría los ignorados pintados para siempre). Sin esa marca la llamada se
      // hace igual que siempre (un segundo argumento `undefined` rompería los espías que
      // comprueban `refresh(tabId)`).
      const s = this.ignoredDirty
        ? await this.api.refresh(this.id, this.showIgnored)
        : await this.api.refresh(this.id);
      // Solo se limpia la marca si el snapshot se aplicó de verdad: un `null` (omisión) o un
      // descarte por revisión la dejan puesta para que el próximo refresco vuelva a intentarlo.
      if (s && this.applySnapshot(s)) this.ignoredDirty = false;
    } catch (e) {
      this.sessionError = toApiError(e);
    }
  }

  /**
   * Se suscribe a «este repo cambió» (merge de una PR, checkout, fetch…). Devuelve la baja.
   * Lo usan el historial y las PRs para recargar lo suyo sin que el usuario fuerce nada.
   */
  onRepoChanged(fn: () => void): () => void {
    this.repoWatchers.add(fn);
    return () => {
      this.repoWatchers.delete(fn);
    };
  }

  /**
   * Refresca el estado del repo (ramas, cambios pendientes y los contadores de la cabecera) y avisa
   * a los que dependen de él. Con `force = false` no repite la petición si acaba de refrescarse:
   * cambiar de pestaña y volver enseguida no duplica llamadas.
   */
  async refreshRepo(force = false): Promise<void> {
    const now = Date.now();
    if (!force && now - this.lastRepoRefresh < REPO_REFRESH_COALESCE_MS) return;
    this.lastRepoRefresh = now;
    await this.refresh();
    if (this.disposed) return;
    for (const fn of [...this.repoWatchers]) {
      try {
        fn();
      } catch (e) {
        // Un oyente roto no puede tumbar el refresco del resto.
        console.error('repo watcher', e);
      }
    }
  }

  // ---- Commit ------------------------------------------------------------------------

  private persistDraft(): void {
    try {
      if (this.summary === '' && this.description === '') localStorage.removeItem(DRAFT_PREFIX + this.info.path);
      else localStorage.setItem(DRAFT_PREFIX + this.info.path, JSON.stringify({ summary: this.summary, description: this.description }));
    } catch {
      /* ignorar */
    }
  }

  setSummary(v: string): void {
    this.summary = v;
    this.persistDraft();
  }

  setDescription(v: string): void {
    this.description = v;
    this.persistDraft();
  }

  setFields(summary: string, description: string): void {
    this.summary = summary;
    this.description = description;
    this.persistDraft();
  }

  /** Atajo para tests y para «amend»: reparte un mensaje completo en los dos campos. */
  setMessage(m: string): void {
    const { summary, description } = splitMessage(m);
    this.setFields(summary, description);
  }

  /** Activa/desactiva «corregir último commit»: rellena los campos con `amend_draft`. */
  async setAmend(on: boolean): Promise<void> {
    // Turno de esta activación. Cada activación y cada desactivación lo invalidan: la lectura
    // asíncrona del último commit puede llegar después de que el usuario desmarque la casilla o
    // cambie de repositorio, y entonces no debe rellenar nada (el siguiente commit normal saldría
    // con el mensaje del anterior).
    const epoch = ++this.amendEpoch;
    if (!on) {
      this.amend = false;
      this.setFields(this.savedFields.summary, this.savedFields.description);
      return;
    }
    // Se guarda lo que hay AHORA, no lo que haya cuando resuelva la lectura: desactivar mientras
    // tanto tiene que devolver el borrador del usuario.
    this.savedFields = { summary: this.summary, description: this.description };
    try {
      const draft = await this.api.amendDraft(this.id);
      if (epoch !== this.amendEpoch) return;
      if (!draft.canAmend) {
        this.amend = false;
        toasts.warning(t('commit.cannotAmend'), amendRefusalText(draft.reason) ?? undefined);
        return;
      }
      this.amend = true;
      this.setMessage(draft.message);
    } catch (e) {
      if (epoch !== this.amendEpoch) return;
      this.amend = false;
      // El motivo viaja tipado: se traduce aquí en vez de pintar el texto del motor.
      const typed = e instanceof ApiError ? amendRefusalText(e.reason) : null;
      toasts.error(t('commit.cannotAmend'), typed ?? e);
    }
  }

  /** El repositorio de la pestaña es otro (o la pestaña se cierra): el amend pendiente ya no vale. */
  private invalidateAmend(): void {
    this.amendEpoch += 1;
    this.amend = false;
    this.savedFields = { summary: '', description: '' };
  }

  /** Crea el commit (o lo corrige). Devuelve `true` si se hizo. */
  async submit(): Promise<boolean> {
    if (this.committing) return false;
    const message = this.message;
    if (message.trim() === '') return false;
    this.committing = true;
    try {
      if (this.amend) {
        const sha = await this.api.amend(this.id, message);
        toasts.success(t('commit.amended'), sha.slice(0, 7));
        toasts.announce(t('commit.amended'));
      } else {
        const res = await this.api.commit(this.id, message, false);
        if (!res.done) return false;
        toasts.success(t('commit.created'), (res.sha ?? '').slice(0, 7));
        toasts.announce(t('commit.created'));
      }
      this.amend = false;
      this.savedFields = { summary: '', description: '' };
      this.setFields('', '');
      this.ai.reset();
      return true;
    } catch (e) {
      toasts.error(t('commit.failed'), e);
      return false;
    } finally {
      this.committing = false;
    }
  }

  displayPath(p: GitPath): string {
    return pathText(p);
  }
}
