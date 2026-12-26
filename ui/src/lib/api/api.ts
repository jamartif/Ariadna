import type {
  AiAccounts,
  AiAccountsRequest,
  AiCommitReport,
  AiCommitSuggestion,
  AiConflictSuggestion,
  AiEndpointRequest,
  AiEndpointTest,
  AiGenerateOptions,
  AiLoginInfo,
  AiLoginRequest,
  AiPullRequestOptions,
  AiPullRequestSuggestion,
  AiRunSelection,
  AiSetApiKeyRequest,
  AiSettingsPatch,
  AiState,
  SavedReport,
  AmendDraft,
  ApiEvents,
  AppSettings,
  AppState,
  Branch,
  Commit,
  CommitResult,
  ConflictFile,
  ConflictResolution,
  ContinueResult,
  ContextPreview,
  AuthOptions,
  CliStatus,
  CloneAuthRequest,
  CredentialTest,
  DeviceLoginPoll,
  DeviceLoginStart,
  DiffHunk,
  DiffScope,
  LogScope,
  LogScopeRequest,
  DoneResult,
  FileDiff,
  StashApplyResult,
  StashEntry,
  StashPushOptions,
  GitDetect,
  GitIdentity,
  GitPath,
  MergeFastForward,
  MergeResult,
  MergeStartResult,
  PushBranchResult,
  RebaseOutcome,
  RemoteView,
  WebTarget,
  MergeState,
  OpenResult,
  RecentRepository,
  SettingsView,
  Snapshot
} from './types';

import type { PullRequestApi } from './prApi';
import type { TagApi } from './tagApi';

export type Unlisten = () => void;

/**
 * Interfaz única entre la UI y el backend. La implementan `tauriApi` (invoke/listen)
 * y `mockApi` (en memoria). Un método por comando de `docs/ipc.md`.
 * Todos rechazan con `ApiError`.
 */
export interface Api extends PullRequestApi, TagApi {
  // Aplicación
  appState(): Promise<AppState>;
  pickFolder(): Promise<string | null>;
  openRepository(path: string): Promise<OpenResult>;
  closeTab(tabId: string): Promise<{ closed: boolean }>;
  activateTab(tabId: string): Promise<void>;
  reorderTabs(tabIds: string[]): Promise<void>;
  toggleFavorite(path: string): Promise<RecentRepository[]>;
  forgetRecent(path: string): Promise<RecentRepository[]>;
  cancelOperation(tabId: string, operationId: number): Promise<boolean>;
  /** Abre el navegador del sistema (solo https y hosts de la lista de Rust). */
  openExternalUrl(url: string): Promise<void>;
  /**
   * Clona y abre una pestaña. Emite `clone-progress`; cancelable con `cancelOperation('', id)`.
   * `auth` elige el método (PAT, sesión de `gh`/`glab` u OAuth). Solo el PAT viaja como texto
   * (**un solo uso**): Rust lo pasa a git por `GIT_ASKPASS` temporal y no lo guarda.
   */
  cloneRepository(url: string, destination: string, branch: string | null, auth?: CloneAuthRequest | null): Promise<OpenResult>;
  /**
   * Qué métodos ofrecer para esa URL, con el estado real de `gh`/`glab` comprobado por Rust
   * (`auth status`, sin pedir el token) y si hay `client_id` para OAuth.
   */
  cloneAuthOptions(url: string): Promise<AuthOptions>;
  /** Entrega el secreto a `git credential approve`. El secreto NUNCA vuelve a la UI. */
  storeCredential(url: string, username: string, secret: string): Promise<void>;
  /**
   * `git ls-remote` (no abre el repositorio). Con `auth` comprueba el método elegido; sin él,
   * lo que ya conozca git.
   */
  testCredential(url: string, auth?: CloneAuthRequest | null): Promise<CredentialTest>;
  forgetCredential(url: string, username: string): Promise<void>;

  // OAuth device code (solo con `client_id` configurado en Ajustes; ver docs/oauth-cli.md)
  /** Paso 1: pide el código, devuelve `userCode` y deja el flujo en memoria de Rust. */
  oauthDeviceStart(url: string): Promise<DeviceLoginStart>;
  /** Paso 3: un sondeo. La UI repite cada `interval` segundos hasta `authorized`. */
  oauthDevicePoll(flowId: string): Promise<DeviceLoginPoll>;
  /** Abandona el flujo y olvida su token. */
  oauthDeviceCancel(flowId: string): Promise<void>;

  // Pestaña
  getSnapshot(tabId: string): Promise<Snapshot>;
  /** `includeIgnored`: pide (o deja de pedir) los archivos ignorados en los snapshots; omitido = sin cambios. */
  refresh(tabId: string, includeIgnored?: boolean): Promise<Snapshot | null>;
  stage(tabId: string, paths: GitPath[]): Promise<void>;
  unstage(tabId: string, paths: GitPath[]): Promise<void>;
  stageHunk(tabId: string, path: GitPath, hunk: DiffHunk): Promise<void>;
  unstageHunk(tabId: string, path: GitPath, hunk: DiffHunk): Promise<void>;
  /** Prepara solo las líneas `lines` (índices en `hunk.lines`; las demás quedan como están). */
  stageLines(tabId: string, path: GitPath, hunk: DiffHunk, lines: number[]): Promise<void>;
  /** Quita de preparados solo las líneas `lines` del hunk preparado. */
  unstageLines(tabId: string, path: GitPath, hunk: DiffHunk, lines: number[]): Promise<void>;
  // Stash. Se identifica por `oid`; borrar pide confirmación nativa a Rust.
  stashList(tabId: string): Promise<StashEntry[]>;
  stashPush(tabId: string, options: StashPushOptions): Promise<StashEntry>;
  stashApply(tabId: string, oid: string): Promise<StashApplyResult>;
  /** Aplica y borra; con conflictos el stash se conserva y el repo queda con los conflictos. */
  stashPop(tabId: string, oid: string): Promise<StashApplyResult>;
  stashDrop(tabId: string, oid: string): Promise<DoneResult>;
  stashDiff(tabId: string, oid: string): Promise<FileDiff[]>;
  discard(tabId: string, paths: GitPath[]): Promise<DoneResult>;
  commit(tabId: string, message: string, allowDetached: boolean): Promise<CommitResult>;
  amend(tabId: string, message: string): Promise<string>;
  amendDraft(tabId: string): Promise<AmendDraft>;
  diff(tabId: string, scope: DiffScope, paths: GitPath[]): Promise<FileDiff[]>;
  log(tabId: string, limit: number, query: string | null): Promise<Commit[]>;
  /**
   * Página del historial: `limit` commits tras saltar `skip` (con `query`, busca en todo el historial).
   * Con `cursor` (la frontera del historial ya cargado, ver `Frontier`) Rust continúa el recorrido
   * desde ahí sin `--skip`: mismo orden, coste constante en repos grandes. El cursor se ignora con
   * `query`. Una página puede traer commits ya cargados (fechas iguales); el cliente los descarta.
   */
  logPage(
    tabId: string,
    skip: number,
    limit: number,
    query: string | null,
    cursor?: string[] | null,
    scope?: LogScopeRequest
  ): Promise<Commit[]>;
  createBranch(tabId: string, name: string, startPoint: string | null): Promise<void>;
  renameBranch(tabId: string, oldName: string, newName: string): Promise<void>;
  checkout(tabId: string, reference: string): Promise<DoneResult>;
  /** Confirmación nativa desde Rust: `{ done: false }` si el usuario cancela. */
  deleteBranch(tabId: string, name: string, force: boolean): Promise<DoneResult>;
  merge(tabId: string, branch: string, fastForward: MergeFastForward): Promise<MergeResult>;
  /** Fusiona solo si no hay conflictos; si los hay aborta y rechaza con `MERGE_CONFLICTS`. */
  mergeClean(tabId: string, branch: string, fastForward: MergeFastForward): Promise<MergeResult>;
  continueIntegration(tabId: string): Promise<void>;
  abortIntegration(tabId: string): Promise<DoneResult>;
  getConflicts(tabId: string): Promise<ConflictFile[]>;
  writeConflictResolution(tabId: string, path: GitPath, contents: number[]): Promise<DoneResult>;
  markResolved(tabId: string, path: GitPath): Promise<void>;
  /** Empieza un merge y, si hay conflictos, **lo deja en curso** para resolverlos. */
  mergeStart(tabId: string, branch: string, fastForward: MergeFastForward): Promise<MergeStartResult>;
  /** Estado de la integración en curso (mensaje por defecto, commit que se integra, conflictos). */
  mergeState(tabId: string): Promise<MergeState>;
  /** Escribe (o borra) el archivo y hace `git add`, tras confirmación nativa. `{ done: false }` si se cancela. */
  resolveConflict(tabId: string, path: GitPath, resolution: ConflictResolution): Promise<DoneResult>;
  /** Termina el merge (con mensaje opcional) o continúa rebase/cherry-pick. */
  mergeContinue(tabId: string, message: string | null): Promise<ContinueResult>;
  /** Aborta el merge en curso (confirmación nativa). */
  mergeAbort(tabId: string): Promise<DoneResult>;
  fetch(tabId: string, remote: string): Promise<void>;
  /** Actualiza una rama local que no está activa desde su remoto (solo avance rápido). */
  fetchBranch(tabId: string, remote: string, branch: string): Promise<void>;
  /** `rebase` omitido (o `null`) = usa el ajuste «pull con rebase» de Ajustes → Git. */
  pull(tabId: string, remote: string, refspec: string | null, rebase?: boolean | null): Promise<MergeResult>;
  push(tabId: string, remote: string, refspec: string | null, setUpstream: boolean): Promise<void>;
  /**
   * Publica una rama **cualquiera** (no solo la actual). El remoto lo resuelve Rust (el de su
   * upstream, `origin` o el primero). Con `setUpstream` fija el seguimiento si no lo tenía.
   */
  pushBranch(tabId: string, branch: string, setUpstream: boolean): Promise<PushBranchResult>;
  /**
   * Rebasa la rama actual sobre `branch` (reescribe historia: **confirmación nativa**). Con
   * conflictos el rebase queda en curso y se resuelve en el estudio de conflictos.
   */
  rebaseOnto(tabId: string, branch: string): Promise<RebaseOutcome>;
  /** Borra una rama en el remoto (**confirmación nativa**). No toca la copia local. */
  deleteRemoteBranch(tabId: string, remote: string, branch: string): Promise<DoneResult>;
  /** `git diff base...head` en `FileDiff[]`: lo que `head` aporta desde que se separó de `base`. */
  branchDiffAgainst(tabId: string, base: string, head: string): Promise<FileDiff[]>;

  // Remotos (ipc.md «Remotos»). Añadir, renombrar y quitar abren confirmación nativa en Rust.
  listRemotes(tabId: string): Promise<RemoteView[]>;
  addRemote(tabId: string, name: string, url: string): Promise<DoneResult>;
  renameRemote(tabId: string, oldName: string, newName: string): Promise<DoneResult>;
  removeRemote(tabId: string, name: string): Promise<DoneResult>;
  /**
   * Abre en el navegador la página del repo, de una rama o de «nueva pull request». La URL la
   * construye y valida Rust (https y host del remoto); la UI solo manda remoto y rama.
   */
  openRemoteUrl(tabId: string, remote: string, kind: WebTarget, branch: string | null): Promise<void>;

  // Ajustes (`settings.json`; la ruta de git y el pull con rebase los usa el motor)
  getSettings(): Promise<SettingsView>;
  /** Valida y guarda. Rechaza con `PARSE` (campo en `detail`) o `GIT_NOT_FOUND` (ruta de git no válida). */
  saveSettings(settings: AppSettings): Promise<SettingsView>;
  /** Prueba una ruta de git (o busca sola si es `null`) y da su versión. No guarda nada. */
  detectGit(path: string | null): Promise<GitDetect>;
  /** `user.name` / `user.email` de la configuración de git (solo lectura). */
  gitIdentity(): Promise<GitIdentity>;
  /** Estado de cada CLI de IA (ejecuta `--version`). */
  getCliStatus(): Promise<CliStatus[]>;

  // IA (solo propone; lee Rust el diff preparado, la UI no envía ningún diff)
  aiState(tabId: string): Promise<AiState>;
  aiUpdateSettings(patch: AiSettingsPatch): Promise<AiState>;
  /** Guarda la clave en el llavero. Rust no la devuelve ni la incluye en ajustes o eventos. */
  aiSetApiKey(request: AiSetApiKeyRequest): Promise<boolean>;
  /** Guarda la clave solo en memoria para esta ejecución; nunca toca disco. */
  aiSetSessionApiKey(request: AiSetApiKeyRequest): Promise<boolean>;
  /**
   * Prueba el endpoint con la clave del perfil y devuelve `{ models }` (`[]` cuando el
   * backend no expone `/models`). Un fallo rechaza con `ApiError`.
   */
  aiTestEndpoint(request: AiEndpointRequest): Promise<AiEndpointTest>;
  /** Borra la clave del llavero y la de sesión del endpoint. */
  aiDeleteApiKey(request: AiEndpointRequest): Promise<boolean>;
  aiPreviewContext(tabId: string): Promise<ContextPreview>;
  aiGenerateCommitMessage(tabId: string, options: AiGenerateOptions): Promise<AiCommitSuggestion>;
  aiCancel(tabId: string): Promise<boolean>;
  /** Cuenta activa de cada proveedor según su CLI, con el entorno del perfil (RF-IA12). */
  aiAccounts(request?: AiAccountsRequest): Promise<AiAccounts>;
  /** Inicio de sesión oficial del CLI en el entorno aislado del perfil (abre terminal o devuelve el comando). */
  aiLogin(request: AiLoginRequest): Promise<AiLoginInfo>;
  /** Título y descripción de PR a partir de la rama, sus commits y el diff contra la base. Solo propone. */
  aiGeneratePullRequest(tabId: string, options?: AiPullRequestOptions): Promise<AiPullRequestSuggestion>;
  /**
   * Resolución propuesta para un archivo EN CONFLICTO: el archivo completo, sin marcadores, a
   * partir de las tres versiones. Solo propone: no escribe el archivo ni lo marca como resuelto.
   */
  aiResolveConflict(tabId: string, path: GitPath): Promise<AiConflictSuggestion>;
  /**
   * Informe de cambios en Markdown de un commit concreto: qué cambia a nivel funcional,
   * riesgos, posibles bugs y qué probar. Solo propone: no escribe ningún archivo.
   */
  aiCommitReport(tabId: string, sha: string, selection: AiRunSelection | null): Promise<AiCommitReport>;
  /** Guarda el informe en `<repo>/informes-cambios/<file_name>` tras confirmarlo el usuario. */
  saveCommitReport(tabId: string, fileName: string, markdown: string): Promise<SavedReport>;

  // Eventos Rust → UI
  listen<K extends keyof ApiEvents>(event: K, handler: (payload: ApiEvents[K]) => void): Promise<Unlisten>;
}

export type { Branch };
