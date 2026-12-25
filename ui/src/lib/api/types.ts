/**
 * Tipos de la interfaz, espejo de `crates/ariadna-git/src/models.rs` y `session.rs`
 * serializados con serde en camelCase (contrato: docs/ipc.md).
 *
 * Reglas de serde que se respetan aquí:
 *  - `ChangeStatus` viaja como la letra de porcelain (`"M"`, `"."`, `"?"`…).
 *  - Enums con datos son «externally tagged»: `{ "commit": "abc" }`,
 *    `{ "between": { "base", "head" } }`, `{ "fastForward": { "new_head" } }`.
 *    `rename_all` en un enum renombra solo las variantes, por eso los campos de
 *    `MergeResult` conservan snake_case (`new_head`).
 *  - `GitPath` es `string` (UTF-8) o `number[]` (bytes no UTF-8).
 */
import type { LanguagePref } from '$lib/i18n';
import type { AiReviewEvent } from './prReviewTypes';

export type GitPath = string | number[];

export type ChangeStatus = '.' | 'M' | 'A' | 'D' | 'R' | 'C' | 'U' | 'T' | '?' | '!' | '';

export type ConflictKind =
  | 'bothModified'
  | 'bothAdded'
  | 'bothDeleted'
  | 'addedByUs'
  | 'addedByThem'
  | 'deletedByUs'
  | 'deletedByThem'
  | 'unknown';

export interface StatusEntry {
  path: GitPath;
  originalPath: GitPath | null;
  indexStatus: ChangeStatus;
  workTreeStatus: ChangeStatus;
  isConflicted: boolean;
  isUntracked: boolean;
  isIgnored: boolean;
  isSubmodule: boolean;
  conflictKind: ConflictKind | null;
}

export interface GitStatus {
  branchName: string | null;
  headOid: string | null;
  isDetached: boolean;
  isUnborn: boolean;
  upstream: string | null;
  ahead: number;
  behind: number;
  entries: StatusEntry[];
}

export interface Commit {
  sha: string;
  parents: string[];
  subject: string;
  body: string;
  authorName: string;
  authorEmail: string;
  authorDateIso: string;
  refs: string[];
}

export interface Branch {
  name: string;
  oid: string;
  isHead: boolean;
  upstream: string | null;
  ahead: number;
  behind: number;
}

export interface Remote {
  name: string;
  fetchUrl: string;
  pushUrl: string;
}

/** Proveedor de alojamiento reconocido por Rust (`ariadna-hosting`). */
export type RemoteProviderId = 'azureDevOps' | 'github' | 'gitlab' | 'bitbucket' | 'other';

/** Un remoto con proveedor y capacidades de enlace (`list_remotes`). */
export interface RemoteView {
  name: string;
  fetchUrl: string;
  pushUrl: string;
  provider: RemoteProviderId;
  providerLabel: string;
  /** Host normalizado (`dev.azure.com` para toda forma de Azure DevOps); vacío en remotos locales. */
  host: string;
  /** Hay página web del repositorio y su host pasa la política de enlaces. */
  canOpen: boolean;
  canCreatePullRequest: boolean;
  ssh: boolean;
}

/** Página del proveedor que se abre con `open_remote_url`. */
export type WebTarget = 'repo' | 'branch' | 'pull-request';

export type MergeFastForward = 'allow' | 'only' | 'never';

export type MergeResult =
  | 'upToDate'
  | { fastForward: { new_head: string } }
  | { merged: { new_head: string } }
  | { conflicts: { paths: GitPath[] } };

export type IntegrationState = 'none' | 'merging' | 'rebasing' | 'cherryPicking';

/**
 * Ámbito del historial: `current` recorre solo el historial de HEAD; `all` recorre todo el
 * repositorio (ramas locales y remotas y etiquetas) en orden topológico: el grafo completo.
 */
export type LogScope = 'current' | 'all';
/** Ámbito que viaja a Rust: además de los anteriores, `ref:<nombre>` recorre esa referencia sin checkout. */
export type LogScopeRequest = LogScope | `ref:${string}`;

export type DiffScope =
  | 'unstaged'
  | 'staged'
  | { commit: string }
  | { between: { base: string; head: string } };

export type DiffLineKind = 'context' | 'addition' | 'deletion' | 'meta';

export interface DiffLine {
  id: string;
  kind: DiffLineKind;
  text: string;
  oldLineNumber: number | null;
  newLineNumber: number | null;
}

export interface DiffHunk {
  id: string;
  oldStart: number;
  oldCount: number;
  newStart: number;
  newCount: number;
  heading: string;
  lines: DiffLine[];
}

export interface FileDiff {
  path: GitPath;
  oldPath: GitPath | null;
  isBinary: boolean;
  isNewFile: boolean;
  isDeletedFile: boolean;
  hunks: DiffHunk[];
}

export type ConflictChoice = 'ours' | 'base' | 'theirs';

export interface ConflictSide {
  oid: string | null;
  content: string | null;
  isBinary: boolean;
}

export interface ConflictHunk {
  id: number;
  ours: string;
  base: string | null;
  theirs: string;
}

export interface ConflictFile {
  path: GitPath;
  kind: ConflictKind;
  ours: ConflictSide;
  base: ConflictSide;
  theirs: ConflictSide;
  workingTree: string | null;
  hunks: ConflictHunk[];
}

/** Resumen de un archivo en conflicto (`merge_state`); los contenidos vienen en `ConflictFile`. */
export interface ConflictSummary {
  path: GitPath;
  kind: ConflictKind;
  /** Algún lado es binario: solo se puede elegir una versión entera. */
  binary: boolean;
  hunkCount: number;
  /** Lados y archivo de trabajo son UTF-8: se puede editar el texto sin alterar bytes. */
  textSafe: boolean;
  oursPresent: boolean;
  basePresent: boolean;
  theirsPresent: boolean;
}

/** Estado de la integración en curso (merge, cherry-pick o rebase). */
export interface MergeState {
  integration: IntegrationState;
  /** Commit que se integra (`MERGE_HEAD` / `CHERRY_PICK_HEAD`). */
  otherHead: string | null;
  /** Nombre legible de lo que se integra (`feature`, `origin/main`…). */
  sourceLabel: string | null;
  /** Mensaje por defecto del commit de merge (editable). */
  message: string;
  conflicts: ConflictSummary[];
  /** No quedan rutas sin resolver en el índice. */
  canContinue: boolean;
}

export interface MergeStartResult {
  result: MergeResult;
  /** Presente solo si el merge quedó en curso con conflictos. */
  state: MergeState | null;
}

export interface ContinueResult {
  done: boolean;
  sha: string | null;
  integration: IntegrationState;
}

/** Resultado de publicar una rama cualquiera: el remoto lo eligió Rust. */
export interface PushBranchResult {
  remote: string;
}

/**
 * Resultado de rebasar la rama actual sobre otra. `done: false` = el usuario canceló la
 * confirmación nativa. Con `state`, el rebase quedó **en curso** con conflictos.
 */
export interface RebaseOutcome {
  done: boolean;
  result: MergeResult;
  state: MergeState | null;
}

export type HunkSide = 'ours' | 'theirs' | 'base' | 'both';

export interface HunkChoice {
  id: number;
  choice: HunkSide;
}

/** Cómo se resuelve un archivo (`resolve_conflict`). `manual` lleva los bytes del texto final. */
export type ConflictResolution = { side: ConflictChoice } | { hunks: HunkChoice[] } | { manual: number[] };

export interface RecentRepository {
  isFavorite: boolean;
  lastBranch?: string | null;
  /** ISO 8601 (`crate::recents::iso8601`). */
  lastOpened: string;
  name: string;
  path: string;
}

/** `session.rs`: estado consistente del repo en una revisión. */
export interface Snapshot {
  revision: number;
  status: GitStatus;
  branches: Branch[];
  remoteBranches: Branch[];
  remotes: Remote[];
  integration: IntegrationState;
  conflicts: ConflictFile[];
}

// ---- Tipos del IPC (docs/ipc.md) ------------------------------------

export interface TabInfo {
  tabId: string;
  path: string;
  name: string;
  branch: string | null;
  detached: boolean;
  changeCount: number;
  conflictCount: number;
  busy: string | null;
  missing: boolean;
}

export interface GitInfo {
  path: string;
  version: string;
}

export interface AppState {
  tabs: TabInfo[];
  activeTabId: string | null;
  recents: RecentRepository[];
  git: GitInfo | null;
  gitProblem: string | null;
}

export interface OpenResult {
  tab: TabInfo;
  alreadyOpen: boolean;
  /** Aviso no bloqueante (tope blando de pestañas, worktree de un repo ya abierto). */
  warning?: string | null;
}

/** Motivo por el que no se puede corregir el último commit (enum `AmendRefusal` de Rust). */
export type AmendRefusal =
  | { kind: 'no_commits' }
  | { kind: 'detached_head' }
  | { kind: 'integration_in_progress' }
  | { kind: 'already_published'; value: string };

export interface AmendDraft {
  message: string;
  canAmend: boolean;
  /** Motivo tipado por el que no se puede corregir; `null` si se puede. La UI lo traduce. */
  reason: AmendRefusal | null;
  /** Aviso no bloqueante (el último commit es un merge). */
  warning: string | null;
}

export interface CommitResult {
  done: boolean;
  sha: string | null;
}

export interface DoneResult {
  done: boolean;
}

// ---- Stash (ipc.md «Stash») --------------------------------------------------------

/** Entrada de la lista de stashes. Se identifica por `oid`, nunca por `index` (cambia al guardar o borrar). */
export interface StashEntry {
  /** Posición actual (`stash@{index}`); solo informativa. */
  index: number;
  oid: string;
  message: string;
  /** Rama en la que se guardó; `null` en HEAD separado. */
  branch: string | null;
  /** `true` si el mensaje lo generó git (`WIP on …`) y no el usuario. */
  autoMessage: boolean;
  createdAtIso: string;
}

export interface StashPushOptions {
  message?: string | null;
  includeUntracked?: boolean;
  /** Solo lo preparado (`git stash push --staged`). Excluye `includeUntracked`. */
  stagedOnly?: boolean;
}

export interface StashApplyResult {
  /** Archivos que han quedado en conflicto (el repo conserva el estado de conflicto). */
  conflicts: GitPath[];
  /** `true` si el stash se ha borrado (solo `stashPop` sin conflictos). */
  dropped: boolean;
}

// ---- Credenciales y clonado (ipc.md, `clone_repository`, `*_credential`) ---------

/** Método de autenticación del clonado que elige el usuario en el diálogo. */
export type AuthMethodId = 'pat' | 'gh' | 'glab' | 'oauth';

/**
 * Lo que viaja a `clone_repository` / `test_credential`.
 *
 * `secret` solo existe para el PAT: llega desde la interfaz una sola vez y se borra al usarlo.
 * Con `gh`/`glab` el token lo pide Rust al CLI y **no** cruza el IPC; con `oauth` solo viaja el
 * `flowId` opaco de un flujo ya autorizado (el token vive en memoria de Rust).
 */
export interface CloneAuthRequest {
  method: AuthMethodId;
  /** Solo PAT. */
  username?: string | null;
  /** Solo PAT. Nunca se guarda ni se registra. */
  secret?: string | null;
  /** Solo OAuth: flujo autorizado por el que se pide el token. */
  flowId?: string | null;
}

/** Estado real de un CLI de alojamiento, comprobado por Rust **sin** pedir el token. */
export interface CliAuthStatus {
  id: 'gh' | 'glab';
  /** `GitHub CLI` / `GitLab CLI`. */
  label: string;
  installed: boolean;
  loggedIn: boolean;
  version: string | null;
  /** Motivo en español si no sirve (incluye el comando a ejecutar). */
  detail: string | null;
  /** `gh auth login` / `glab auth login`. */
  loginCommand: string;
  /** Usuario que se envía al remoto con ese token. */
  username: string;
}

/** Disponibilidad del flujo OAuth device code (requiere un `client_id` propio). */
export interface OAuthAvailability {
  provider: 'github' | 'gitlab';
  available: boolean;
  reason: string | null;
  scopes: string[];
}

/** Respuesta de `clone_auth_options`: qué métodos ofrecer para esa URL. */
export interface AuthOptions {
  provider: RemoteProviderId;
  /** Las credenciales solo aplican a HTTPS. */
  https: boolean;
  cli: CliAuthStatus[];
  oauth: OAuthAvailability | null;
}

/** Datos del paso 1 del flujo device code. */
export interface DeviceLoginStart {
  /** Identificador opaco del flujo (nunca el `device_code`). */
  flowId: string;
  /** Código corto que el usuario teclea en la web. */
  userCode: string;
  verificationUri: string;
  expiresIn: number;
  interval: number;
  provider: 'github' | 'gitlab';
}

export type DeviceLoginState = 'pending' | 'slowDown' | 'authorized' | 'expired' | 'denied';

/** Resultado de un sondeo del flujo device code. */
export interface DeviceLoginPoll {
  state: DeviceLoginState;
  /** Intervalo para el siguiente sondeo (cambia con `slowDown`). */
  interval: number | null;
}

export interface CredentialTest {
  ok: boolean;
  code: string | null;
}

/** Evento `clone-progress`. `percent` es `null` si git no informa de porcentaje. */
export interface CloneProgress {
  operationId: number;
  phase: string;
  percent: number | null;
}

// ---- IA (ipc.md, «Comandos de IA») ----------------------------------------------------

export type AiProviderId = 'claude' | 'codex' | 'copilot';
export type AiChoice = 'auto' | AiProviderId;
export type AiProfileKind = 'personal' | 'empresa';
export type AiAvailability = 'available' | 'missing' | 'failed';
export type AiLanguage = 'auto' | 'es' | 'en';
export type AiStyle = 'plain' | 'conventional';
/** Esfuerzo de razonamiento opcional para una ejecución concreta. */
export type AiEffort = 'low' | 'medium' | 'high';
/** Modelo y esfuerzo elegidos para una ejecución; no se guardan en Ajustes. */
export interface AiRunSelection {
  provider: string | null;
  model: string | null;
  effort: AiEffort | null;
}
/** Backend que genera los bloques de una revisión de PR. */
export type ReviewBackend = 'cli' | 'anthropic' | 'openAiCompat';
/** Backend HTTP concreto de un endpoint (CLI no es un endpoint HTTP). */
export type HttpReviewBackend = Exclude<ReviewBackend, 'cli'>;
/** Salida estructurada que admite un endpoint compatible con OpenAI. */
export type JsonMode = 'schema' | 'object' | 'none';

/** Endpoint HTTP configurable para la revisión. La clave nunca forma parte de este tipo. */
export interface HttpEndpoint {
  id: string;
  label: string;
  backend: HttpReviewBackend;
  baseUrl: string;
  model: string;
  /** Los endpoints locales (Ollama/LM Studio) no siempre piden autenticación. */
  requiresApiKey: boolean;
  jsonMode: JsonMode;
  maxOutputTokens: number;
}

/** Ajustes de revisión que viajan en `AiState.review`, sin secretos. */
export interface ReviewSettings {
  backend: ReviewBackend;
  endpoints: HttpEndpoint[];
  activeEndpoint: string | null;
  maxInputTokensPerCall: number;
  maxTotalInputTokens: number;
  maxFiles: number;
  concurrency: number;
}

/** Identifica un endpoint para operaciones de clave y prueba de conexión. */
export interface AiEndpointRequest {
  profile: AiProfileKind;
  endpointId: string;
}

/** La clave viaja una sola vez hacia Rust; la UI la borra del campo al guardar. */
export interface AiSetApiKeyRequest extends AiEndpointRequest {
  key: string;
}

/** Resultado de `ai_test_endpoint`; en Anthropic no hay `/models` y viene vacío. */
export interface AiEndpointTest {
  models: string[];
}

export interface ProviderState {
  id: AiProviderId | string;
  displayName: string;
  availability: AiAvailability;
  version: string | null;
  hint: string | null;
  enabled: boolean;
  consented: boolean;
  loginCommand: string;
  /** El CLI no permite aislar su login: Personal y Empresa comparten sesión (Copilot). */
  sharesLogin: boolean;
  /** En el perfil de este estado el proveedor usa un directorio de configuración propio. */
  isolated: boolean;
  /** `true` = mecanismo de aislamiento comprobado con el CLI real; `false` = según su documentación. */
  isolationVerified: boolean;
  /** Modelo elegido en Ajustes para este proveedor (`null` = el que use el CLI). */
  model: string | null;
  /** Alias que se ofrecen en el desplegable; ninguno de los CLI publica la lista completa. */
  models: string[];
}

export interface AiState {
  enabled: boolean;
  /** `rule`: patrón de la regla repo → perfil que decidió el perfil (ausente si es el elegido en Ajustes). */
  profile: { name: string; kind: AiProfileKind; isolated: boolean; rule?: string };
  choice: AiChoice;
  providers: ProviderState[];
  /** Tope de bytes de contexto que se envía a la IA (informe de cambios incluido). */
  maxContextBytes: number;
  /** Ajustes del backend HTTP de la revisión. */
  review: ReviewSettings;
}

export interface AiSettingsPatch {
  /** Pestaña para la que se calcula el estado devuelto (aplica su regla repo → perfil). */
  tabId?: string;
  enabled?: boolean;
  choice?: string;
  profile?: AiProfileKind;
  providerEnabled?: { id: string; enabled: boolean };
  binaryPath?: { id: string; path: string | null };
  /** Modelo de un proveedor (`model: null` = volver al del CLI). */
  model?: { id: string; model: string | null };
  /** Aislar (o no) la sesión del perfil activo por proveedor. */
  isolated?: boolean;
  /** Tope de bytes de contexto que se manda a la IA (4 000 – 4 000 000). */
  maxContextBytes?: number;
  /** Configuración completa del backend HTTP de revisión. No contiene claves. */
  review?: ReviewSettings;
}

export type ExcludedReason = 'sensitive' | 'binary' | 'too-large';

export interface ContextPreview {
  provider: string | null;
  bytes: number;
  maxBytes: number;
  files: { path: GitPath; bytes: number }[];
  excluded: { path: GitPath; reason: ExcludedReason }[];
  redactions: number;
  recentSubjects: number;
}

export interface AiGenerateOptions {
  template: string | null;
  language: AiLanguage;
  style: AiStyle;
}

export interface AiCommitSuggestion {
  subject: string;
  body: string;
  provider: string;
  commandSummary: string;
  repoRevision: number;
}

/**
 * Informe de cambios de un commit (`ai_commit_report`): Markdown con qué cambia a nivel
 * funcional, riesgos, posibles bugs y qué probar. Solo es una propuesta: no escribe nada.
 */
export interface AiCommitReport {
  markdown: string;
  sha: string;
  subject: string;
  provider: string;
  commandSummary: string;
  filesChanged: number;
  /** El diff se recortó al tope de contexto de IA. */
  truncated: boolean;
  repoRevision: number;
}

/** Informe guardado en el repositorio (`<repo>/informes-cambios/<nombre>.md`). */
export interface SavedReport {
  path: string;
  bytes: number;
}

/**
 * Propuesta de resolución de un conflicto (`ai_resolve_conflict`): el archivo COMPLETO ya
 * resuelto, sin marcadores, y la justificación. No se escribe nada hasta «Usar» + «Marcar como
 * resuelto».
 */
export interface AiConflictSuggestion {
  path: GitPath;
  /** Contenido completo propuesto (sin marcadores de conflicto). */
  content: string;
  rationale: string | null;
  provider: string;
  commandSummary: string;
  repoRevision: number;
}

/** Cuenta activa de un proveedor según su propio CLI (RF-IA12); nunca de archivos de credenciales. */
export type AiAccountState = 'loggedIn' | 'loggedOut' | 'unavailable';

export interface AiAccount {
  provider: AiProviderId | string;
  state: AiAccountState;
  email: string | null;
  organization: string | null;
  plan: string | null;
  authMethod: string | null;
  /** Directorio de configuración que el CLI declara usar (prueba de que el aislamiento llegó). */
  configDir: string | null;
  /** Por qué no hay datos (`unavailable`). */
  reason: string | null;
}

export interface AiAccountsRequest {
  tabId?: string;
  profile?: AiProfileKind;
}

export interface AiAccounts {
  profile: { name: string; kind: AiProfileKind; isolated: boolean; rule?: string };
  accounts: AiAccount[];
}

export interface AiLoginRequest {
  tabId?: string;
  profile?: AiProfileKind;
  provider: string;
  /** `true` = abrir una terminal; `false` = solo devolver el comando. */
  launch?: boolean;
}

export interface AiLoginInfo {
  provider: AiProviderId | string;
  profile: AiProfileKind;
  /** Línea para pegar en la terminal; `null` si no se puede construir con seguridad. */
  command: string | null;
  shell: 'posix' | 'cmd';
  configDir: string | null;
  isolated: boolean;
  sharesLogin: boolean;
  launched: boolean;
  /** El comando de login se ha comprobado con el CLI real. */
  verified: boolean;
  note: string | null;
}

export interface AiPullRequestOptions {
  /** Rama base; vacío/omitido = detectar (`origin/HEAD`, `origin/main`, `main`…). */
  base?: string | null;
  template?: string | null;
  language?: AiLanguage;
}

export interface AiPullRequestSuggestion {
  title: string;
  body: string;
  provider: string;
  commandSummary: string;
  repoRevision: number;
  base: string;
  head: string;
  commitCount: number;
}

// ---- Ajustes (ipc.md, «Ajustes») ------------------------------------------------------

export type ThemePref = 'system' | 'light' | 'dark';

export interface ProfileRule {
  /** `host` o `host/propietario[/proyecto[/repo]]` en minúsculas (`dev.azure.com`). */
  pattern: string;
  profile: AiProfileKind;
}

/** Contenido de `settings.json`. Ariadna no guarda tokens ni contraseñas. */
export interface AppSettings {
  version: number;
  /** Idioma de la interfaz: `system` sigue al del sistema operativo. */
  language: LanguagePref;
  theme: ThemePref;
  diffFontSize: number;
  /** Ruta del ejecutable de git; `null` = detección automática. */
  gitPath: string | null;
  pullRebase: boolean;
  profileRules: ProfileRule[];
  /** `client_id` de la OAuth App del usuario en GitHub (flujo device code). No es un secreto. */
  oauthGitHubClientId?: string | null;
  /** `client_id` de la OAuth App del usuario en GitLab. */
  oauthGitLabClientId?: string | null;
  /** Alias corto por repositorio (`ruta absoluta → alias`). Sin alias se recorta el nombre. */
  repoAliases: Record<string, string>;
}

export type SettingsLoadStatus = 'ok' | 'missing' | 'migrated' | 'resetCorrupt';

export interface SettingsView {
  settings: AppSettings;
  load: { status: SettingsLoadStatus; warning: string | null };
  about: { version: string; license: string; repository: string; issues: string };
  git: GitInfo | null;
  gitProblem: string | null;
}

export interface GitDetect {
  ok: boolean;
  source: 'configured' | 'auto';
  path: string | null;
  version: string | null;
  problem: string | null;
}

export interface GitIdentity {
  name: string | null;
  email: string | null;
}

export interface CliStatus {
  id: AiProviderId | string;
  displayName: string;
  installed: boolean;
  availability: AiAvailability;
  version: string | null;
  path: string | null;
  hint: string | null;
  /** Comando oficial para iniciar sesión; lo ejecuta el usuario. */
  loginCommand: string;
}

/** Límites de `diffFontSize` (px); los mismos que valida Rust. */
export const DIFF_FONT_MIN = 10;
export const DIFF_FONT_MAX = 24;

// ---- Errores -----------------------------------------------------------------

export const API_ERROR_CODES = [
  'NOT_A_REPOSITORY',
  'GIT_NOT_FOUND',
  'COMMAND_FAILED',
  'NOTHING_TO_COMMIT',
  'EMPTY_COMMIT_MESSAGE',
  'DETACHED_HEAD_COMMIT',
  'CANNOT_AMEND',
  'LOCAL_CHANGES_BLOCK_CHECKOUT',
  'DIVERGED_LOCAL_BRANCH',
  'INVALID_REFERENCE',
  'HUNK_NOT_FOUND',
  'PATCH_REJECTED',
  'STASH_NOT_FOUND',
  'NOTHING_TO_STASH',
  'INVALID_TAG_NAME',
  'TAG_EXISTS',
  'TAG_NOT_FOUND',
  'NO_INTEGRATION',
  'BRANCH_IS_CURRENT',
  'BRANCH_NOT_FAST_FORWARD',
  'CONFIRMATION_REQUIRED',
  'PATH_ESCAPES_REPOSITORY',
  'TIMEOUT',
  'CANCELLED',
  'PARSE',
  'LOCKED',
  'DUBIOUS_OWNERSHIP',
  'AUTH',
  'MERGE_CONFLICTS',
  'CONFLICTS_PENDING',
  'CONFLICT_MARKERS_REMAIN',
  'CONFLICT_NOT_TEXT',
  'CONFLICT_NOT_FOUND',
  'IO',
  'REPO_MISSING',
  'AI_DISABLED',
  'AI_NOT_INSTALLED',
  'AI_NOT_LOGGED_IN',
  'AI_QUOTA',
  'AI_BAD_OUTPUT',
  'AI_CONTEXT_TOO_LARGE',
  'AI_TIMEOUT',
  'AI_CONSENT_REQUIRED',
  'AI_NO_STAGED_CHANGES',
  'AI_SENSITIVE_FILE',
  'AI_CONFLICT_NOT_TEXT',
  'AI_CONFLICT_INVALID_PROPOSAL',
  'AI_CONFLICT_TOO_BIG',
  'AI_NO_BRANCH_CHANGES',
  'AI_BASE_NOT_FOUND',
  'NOT_FOUND',
  'POLICY',
  'RATE_LIMITED',
  'NETWORK',
  'CONFLICT',
  'INVALID_MODEL',
  'AI_KEYRING_UNAVAILABLE',
  'AI_API_KEY_MISSING',
  'AI_ENDPOINT_INVALID',
  'AI_HTTP'
] as const;

/**
 * Códigos que el contrato IPC añade en esta oleada y que `src-tauri` todavía puede no
 * haber volcado a `fixtures/api-error-codes.json`. El test de contrato los tolera
 * ausentes en el fixture, pero no al revés.
 */
export const CODES_ADDED_IN_WAVE_2: readonly ApiErrorCode[] = [
  'AI_NO_BRANCH_CHANGES',
  'AI_BASE_NOT_FOUND',
  'INVALID_MODEL',
  'MERGE_CONFLICTS',
  'CONFLICTS_PENDING',
  'CONFLICT_MARKERS_REMAIN',
  'CONFLICT_NOT_TEXT',
  'CONFLICT_NOT_FOUND',
  'AI_DISABLED',
  'AI_NOT_INSTALLED',
  'AI_NOT_LOGGED_IN',
  'AI_QUOTA',
  'AI_BAD_OUTPUT',
  'AI_CONTEXT_TOO_LARGE',
  'AI_TIMEOUT',
  'AI_CONSENT_REQUIRED',
  'AI_NO_STAGED_CHANGES',
  'AI_SENSITIVE_FILE',
  'AI_CONFLICT_NOT_TEXT',
  'AI_CONFLICT_INVALID_PROPOSAL',
  'AI_CONFLICT_TOO_BIG',
  'NOT_FOUND',
  'POLICY',
  'RATE_LIMITED',
  'NETWORK',
  'CONFLICT',
  'AI_KEYRING_UNAVAILABLE',
  'AI_API_KEY_MISSING',
  'AI_ENDPOINT_INVALID',
  'AI_HTTP'
];

export type ApiErrorCode = (typeof API_ERROR_CODES)[number];

/** Forma serializada del error (lo que Rust rechaza en la promesa). */
export interface ApiErrorShape {
  code: ApiErrorCode | 'UNKNOWN';
  message: string;
  detail?: string | null;
  /** Motivo tipado de `CANNOT_AMEND`; los demás errores no lo llevan. */
  reason?: AmendRefusal | null;
}

export class ApiError extends Error implements ApiErrorShape {
  readonly code: ApiErrorCode | 'UNKNOWN';
  readonly detail: string | null;
  readonly reason: AmendRefusal | null;

  constructor(shape: ApiErrorShape) {
    super(shape.message);
    this.name = 'ApiError';
    this.code = shape.code;
    this.detail = shape.detail ?? null;
    this.reason = shape.reason ?? null;
  }
}

/** Guarda del motivo tipado del amend: `{"kind":…}` con `value` solo en `already_published`. */
function isAmendRefusal(v: unknown): v is AmendRefusal {
  if (typeof v !== 'object' || v === null) return false;
  const o = v as Record<string, unknown>;
  switch (o.kind) {
    case 'no_commits':
    case 'detached_head':
    case 'integration_in_progress':
      return true;
    case 'already_published':
      return typeof o.value === 'string';
    default:
      return false;
  }
}

function isCode(v: unknown): v is ApiErrorCode {
  return typeof v === 'string' && (API_ERROR_CODES as readonly string[]).includes(v);
}

/**
 * Convierte lo que rechaza `invoke` (objeto `ApiError`, cadena o `Error`) en
 * un `ApiError`. La UI nunca interpreta `message`: solo lo muestra.
 */
export function toApiError(e: unknown): ApiError {
  if (e instanceof ApiError) return e;
  if (typeof e === 'object' && e !== null) {
    const o = e as Record<string, unknown>;
    if (typeof o.message === 'string' && typeof o.code === 'string') {
      return new ApiError({
        code: isCode(o.code) ? o.code : 'UNKNOWN',
        message: o.message,
        detail: typeof o.detail === 'string' ? o.detail : null,
        reason: isAmendRefusal(o.reason) ? o.reason : null
      });
    }
    if (typeof o.message === 'string') {
      return new ApiError({ code: 'UNKNOWN', message: o.message });
    }
  }
  if (typeof e === 'string') return new ApiError({ code: 'UNKNOWN', message: e });
  return new ApiError({ code: 'UNKNOWN', message: String(e) });
}

// ---- Eventos ------------------------------------------------------------------

export type SessionLifecycle = 'opening' | 'active' | 'closing' | 'closed';

/**
 * `SessionEvent` serializado por `src-tauri` (fixtures/session-event.json): etiquetado
 * interno con `type`, `operationId` numérico (u64) y `ok`/`error` al terminar.
 */
export type SessionEventKind =
  | { type: 'stateChanged'; state: SessionLifecycle }
  | { type: 'operationStarted'; operationId: number; label: string }
  | { type: 'operationRetrying'; operationId: number; label: string; attempt: number; delayMs: number }
  | { type: 'operationFinished'; operationId: number; label: string; ok: boolean; error: ApiErrorShape | null }
  | { type: 'snapshotPublished'; revision: number }
  | { type: 'refreshFailed'; error: ApiErrorShape };

export interface SessionEvent {
  sessionId: string;
  revision: number;
  kind: SessionEventKind;
}

/** Evento `notice`: aviso no intrusivo de Rust (p. ej. `watcherFallback`). */
export interface Notice {
  kind: string;
  message: string;
}

export interface ApiEvents {
  snapshot: { tabId: string; snapshot: Snapshot };
  'tab-updated': TabInfo;
  'session-event': SessionEvent;
  'tabs-changed': AppState;
  'clone-progress': CloneProgress;
  notice: Notice;
  /** Elemento del menú nativo pulsado: `id` es un id del registro de atajos. */
  'menu-action': MenuAction;
  /** Progreso de «Revisar con IA» (§3.9 del plan): una revisión por pestaña. */
  'ai-review-progress': AiReviewEvent;
}

export interface MenuAction {
  id: string;
}
