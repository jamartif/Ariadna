//! Tipos que cruzan el IPC y no existen en `ariadna-git` (spec `docs/ipc.md`).
//! Todo en camelCase. Los modelos de dominio se reenvían tal cual.

use std::sync::Arc;

use ariadna_ai::{
    CommitLanguage, CommitStyle, ProfileKind, ProviderChoice, ProviderId, ReviewSettings,
};
use ariadna_git::{
    AmendRefusal, Branch, ConflictFile, DiffHunk, DiffLine, GitPath, GitStatus, IntegrationState,
    RecentRepository, Remote, SessionEvent, SessionEventKind, SessionState, Snapshot,
};
use ariadna_hosting::{CheckStatus, PolicyCheck, ThreadAnchor};
use serde::{Deserialize, Serialize};

use super::error::ApiError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabInfo {
    pub tab_id: String,
    pub path: String,
    pub name: String,
    pub branch: Option<String>,
    pub detached: bool,
    pub change_count: u32,
    pub conflict_count: u32,
    pub busy: Option<String>,
    pub missing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitInfo {
    pub path: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    pub tabs: Vec<TabInfo>,
    pub active_tab_id: Option<String>,
    pub recents: Vec<RecentRepository>,
    pub git: Option<GitInfo>,
    pub git_problem: Option<String>,
}

/// Resultado de `open_repository`. `warning` es una ampliación del contrato (solo aparece si
/// hay algo que avisar: tope blando de pestañas o worktree de un repo ya abierto).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenResult {
    pub tab: TabInfo,
    pub already_open: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Closed {
    pub closed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Done {
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitResult {
    pub done: bool,
    pub sha: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AmendDraft {
    pub message: String,
    pub can_amend: bool,
    /// Motivo tipado por el que no se puede corregir: la UI lo traduce (`amendReason.<kind>`).
    pub reason: Option<AmendRefusal>,
    /// Aviso no bloqueante (el último commit es un merge): lo redacta el motor.
    pub warning: Option<String>,
}

/// `Snapshot` serializable (el de `ariadna-git` no deriva `Serialize`). Comparte el `Arc`.
#[derive(Debug, Clone)]
pub struct ApiSnapshot(pub Arc<Snapshot>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotWire<'a> {
    revision: u64,
    status: &'a GitStatus,
    branches: &'a [Branch],
    remote_branches: &'a [Branch],
    remotes: &'a [Remote],
    integration: &'a IntegrationState,
    conflicts: &'a [ConflictFile],
}

impl Serialize for ApiSnapshot {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let v = &*self.0;
        SnapshotWire {
            revision: v.revision,
            status: &v.status,
            branches: &v.branches,
            remote_branches: &v.remote_branches,
            remotes: &v.remotes,
            integration: &v.integration,
            conflicts: &v.conflicts,
        }
        .serialize(s)
    }
}

/// Carga del evento `snapshot`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotEvent {
    pub tab_id: String,
    pub snapshot: ApiSnapshot,
}

/// Aviso no intrusivo para la UI (toast). Evento `notice`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeEvent {
    /// Identificador estable (`watcherFallback`).
    pub kind: String,
    pub message: String,
}

/// Evento de sesión en el IPC: `{ sessionId, revision, kind: { type, ... } }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiSessionEvent {
    pub session_id: String,
    pub revision: u64,
    pub kind: ApiSessionEventKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ApiSessionEventKind {
    #[serde(rename_all = "camelCase")]
    StateChanged { state: String },
    #[serde(rename_all = "camelCase")]
    OperationStarted { operation_id: u64, label: String },
    #[serde(rename_all = "camelCase")]
    OperationRetrying {
        operation_id: u64,
        label: String,
        attempt: u32,
        delay_ms: u64,
    },
    #[serde(rename_all = "camelCase")]
    OperationFinished {
        operation_id: u64,
        label: String,
        ok: bool,
        error: Option<ApiError>,
    },
    #[serde(rename_all = "camelCase")]
    SnapshotPublished { revision: u64 },
    #[serde(rename_all = "camelCase")]
    RefreshFailed { error: ApiError },
}

fn state_name(s: SessionState) -> &'static str {
    match s {
        SessionState::Opening => "opening",
        SessionState::Active => "active",
        SessionState::Closing => "closing",
        SessionState::Closed => "closed",
    }
}

impl From<&SessionEvent> for ApiSessionEvent {
    fn from(e: &SessionEvent) -> Self {
        let kind = match &e.kind {
            SessionEventKind::StateChanged { state } => ApiSessionEventKind::StateChanged {
                state: state_name(*state).to_owned(),
            },
            SessionEventKind::OperationStarted {
                operation_id,
                label,
            } => ApiSessionEventKind::OperationStarted {
                operation_id: operation_id.get(),
                label: label.clone(),
            },
            SessionEventKind::OperationRetrying {
                operation_id,
                label,
                attempt,
                delay,
            } => ApiSessionEventKind::OperationRetrying {
                operation_id: operation_id.get(),
                label: label.clone(),
                attempt: *attempt,
                delay_ms: u64::try_from(delay.as_millis()).unwrap_or(u64::MAX),
            },
            SessionEventKind::OperationFinished {
                operation_id,
                label,
                result,
            } => ApiSessionEventKind::OperationFinished {
                operation_id: operation_id.get(),
                label: label.clone(),
                ok: result.is_ok(),
                error: result.as_ref().err().map(|e| ApiError::from(e.clone())),
            },
            SessionEventKind::SnapshotPublished { revision } => {
                ApiSessionEventKind::SnapshotPublished {
                    revision: *revision,
                }
            }
            SessionEventKind::RefreshFailed { error } => ApiSessionEventKind::RefreshFailed {
                error: ApiError::from(error.clone()),
            },
        };
        Self {
            session_id: e.session_id.clone(),
            revision: e.revision,
            kind,
        }
    }
}

/// Hunk tal y como lo devuelve `diff` y lo reenvía la UI. `DiffHunk` de `ariadna-git` no es
/// `Deserialize` (sus bytes crudos no viajan); el motor localiza el hunk por sus rangos.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HunkArg {
    #[serde(default)]
    pub id: String,
    pub old_start: u32,
    pub old_count: u32,
    pub new_start: u32,
    pub new_count: u32,
    #[serde(default)]
    pub heading: String,
    #[serde(default)]
    pub lines: Vec<DiffLine>,
}

impl From<HunkArg> for DiffHunk {
    fn from(h: HunkArg) -> Self {
        DiffHunk {
            id: h.id,
            old_start: h.old_start,
            old_count: h.old_count,
            new_start: h.new_start,
            new_count: h.new_count,
            heading: h.heading,
            lines: h.lines,
            raw: Vec::new(),
        }
    }
}

/// Evento `clone-progress`: `phase` ya viene en español; `percent` es `None` si git no da porcentaje.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloneProgressEvent {
    pub operation_id: u64,
    pub phase: String,
    pub percent: Option<u8>,
}

/// Evento `ai-review-progress`: progreso de la revisión de una PR con IA (plan §3.9).
///
/// La revisión corre en su propia ranura de cancelación, así que estos eventos conviven
/// con los `session-event` de las generaciones de la misma pestaña. Nunca llevan diff ni
/// prompt: solo rutas, contadores y los comentarios ya validados.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiReviewEvent {
    pub tab_id: String,
    /// Identifica la revisión concreta (uno nuevo por cada `ai_review_pull_request`).
    pub review_id: String,
    #[serde(flatten)]
    pub kind: AiReviewEventKind,
}

/// Qué acaba de ocurrir en la revisión. La unión discrimina por `kind`, como el resto de
/// eventos.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AiReviewEventKind {
    /// Fase del pipeline (plan §3.4): recoger, checks, revisión, síntesis o fin.
    Phase { phase: AiReviewPhase },
    /// Empieza a revisarse un bloque de ficheros (`done` de `total`).
    FileStarted {
        paths: Vec<String>,
        done: u32,
        total: u32,
    },
    /// Un bloque termina revisado (sus comentarios llegan aparte, en `partialComments`).
    FileDone {
        paths: Vec<String>,
        done: u32,
        total: u32,
    },
    /// Un bloque falla (timeout, salida ilegible…): la revisión sigue con el resto.
    FileFailed {
        paths: Vec<String>,
        done: u32,
        total: u32,
    },
    /// Comentarios ya validados y anclados, en cuanto termina cada bloque.
    PartialComments { comments: Vec<AiReviewComment> },
    /// Tokens consumidos hasta el momento (entrada y salida).
    Tokens { input: u64, output: u64 },
    /// Fin de la revisión: `ok` y, si falló (o quedó incompleta), el `ApiError` —
    /// `AI_REVIEW_PARTIAL` es informativo y no aborta.
    Finished { ok: bool, error: Option<ApiError> },
}

/// Fase del pipeline de revisión (plan §3.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AiReviewPhase {
    /// Recoger el contexto de la PR (detalle, diff, checks).
    Collect,
    /// Checks deterministas y veredicto.
    Checks,
    /// Revisión por bloques con el modelo.
    Review,
    /// Síntesis del informe.
    Synthesis,
    /// Revisión terminada.
    Done,
}

/// Comentario de la revisión tal como viaja en `partialComments` y en el informe:
/// proyección IPC del `ReviewComment` del crate `ariadna-review` (plan §3.6). Nunca
/// lleva el diff ni el prompt: solo la ruta, las líneas y el texto propuesto por el
/// modelo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiReviewComment {
    /// Hash estable de `(path, startLine, category, title)`: idempotencia al publicar.
    pub id: String,
    pub path: String,
    /// Lado del diff al que apuntan las líneas.
    pub side: AiReviewSide,
    /// Rango citado; `None` cuando el ancla no cayó en el diff (comentario de fichero).
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
    /// Ancla validada contra el parche real; `None` = comentario general del fichero.
    pub anchor: Option<ThreadAnchor>,
    /// El ancla cae en líneas de contexto (no cambiadas) del hunk.
    pub on_context: bool,
    pub category: AiReviewCategory,
    pub severity: AiReviewSeverity,
    pub title: String,
    pub body: String,
    /// Corrección propuesta para `startLine..=endLine`, si la hay.
    pub suggestion: Option<AiReviewSuggestion>,
    /// 0.0–1.0; por debajo del umbral la UI lo oculta por defecto (plan §3.7).
    pub confidence: f32,
}

/// Lado del diff al que apunta un comentario.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AiReviewSide {
    /// Lado nuevo (la versión que propone la PR).
    New,
    /// Lado viejo (la base).
    Old,
}

/// Categoría del hallazgo (plan §3.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AiReviewCategory {
    Bug,
    Logic,
    Security,
    Performance,
    Tests,
    Style,
    Maintainability,
    Docs,
}

/// Severidad del hallazgo (plan §3.6): `critical`/`major` cuentan como bloqueantes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AiReviewSeverity {
    Critical,
    Major,
    Minor,
    Nit,
}

/// Sugerencia de corrección: el texto que sustituye a las líneas del comentario.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiReviewSuggestion {
    pub replacement: String,
    /// Lenguaje para el resaltado (opcional).
    pub language: Option<String>,
}

/// Selección opcional de proveedor, modelo y esfuerzo para una ejecución concreta.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AiRunSelection {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<ariadna_ai::ReasoningEffort>,
}

/// Opciones de `ai_review_pull_request`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AiReviewOptions {
    /// Incluir los hallazgos de severidad `nit` (§3.7).
    pub include_nits: bool,
    /// Severidad mínima de los hallazgos que se devuelven.
    pub min_severity: AiReviewSeverity,
    /// Idioma de los comentarios; `None` = el de la UI (decisión 5 de §8.4).
    pub language: Option<String>,
    /// Instrucciones del equipo (`.ariadna/review.md` de la rama destino), si las hay.
    pub custom_instructions: Option<String>,
    /// Proveedor, modelo y esfuerzo para esta ejecución; `None` = los ajustes guardados.
    pub selection: Option<AiRunSelection>,
}

impl Default for AiReviewOptions {
    fn default() -> Self {
        Self {
            include_nits: false,
            min_severity: AiReviewSeverity::Minor,
            language: None,
            custom_instructions: None,
            selection: None,
        }
    }
}

/// Informe final de una revisión de PR: proyección IPC del `ReviewReport` de
/// `ariadna-review` (plan §3.6). Lo compone Rust, no el modelo. La IA solo propone:
/// nada se publica en el proveedor sin una acción explícita del usuario.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiReviewReport {
    pub id: String,
    pub pr_id: u64,
    /// Commit de origen revisado: si la PR avanza, el informe queda obsoleto (`stale`).
    pub source_commit: String,
    pub iteration_id: Option<u64>,
    /// Epoch Unix en milisegundos.
    pub created_at: u64,
    /// Backend que lo generó: «cli:claude», «anthropic:…», «openai:…».
    pub backend: String,
    /// La revisión se canceló o hubo bloques fallidos: el informe está incompleto.
    pub partial: bool,
    /// Solo `ai_review_get`: el `sourceCommit` guardado no es el actual de la PR.
    /// `ai_review_pull_request` lo devuelve siempre a `false` (acaba de generarse).
    pub stale: bool,
    pub checks: AiReviewCheckVerdict,
    pub synthesis: AiReviewSynthesis,
    /// Incluye los omitidos, con su motivo en `walkthrough`.
    pub files: Vec<AiReviewFileWalkthrough>,
    /// Validados, con id estable y ancla.
    pub comments: Vec<AiReviewComment>,
    pub stats: AiReviewStats,
    /// Rutas sensibles o ignoradas que no se enviaron al modelo.
    pub excluded: Vec<String>,
}

/// Veredicto global: políticas/builds de Azure DevOps (autoritativos) + validaciones
/// propias + hallazgos bloqueantes de la IA (plan §3.8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiReviewCheckVerdict {
    pub status: AiReviewVerdict,
    /// Políticas de Azure DevOps tal como llegan del proveedor.
    pub azure: Vec<PolicyCheck>,
    pub builds: Vec<AiReviewBuild>,
    pub local: Vec<AiReviewLocalCheck>,
    /// Nº de hallazgos `critical` + `major` de la IA.
    pub ai_blocking: u32,
}

/// Veredicto de los checks y estado de una validación propia.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AiReviewVerdict {
    Pass,
    Fail,
    Pending,
    Unknown,
}

/// Build de validación de la PR vinculado a una política (Azure DevOps).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiReviewBuild {
    pub id: u64,
    /// Nombre de la definición («CI», «Sonar»…).
    pub name: String,
    pub status: CheckStatus,
    pub url: Option<String>,
    /// Primera tarea fallida del timeline, si se trajo.
    pub failed_task: Option<String>,
}

/// Validación determinista de Ariadna (tamaño, tests, ficheros sensibles…).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiReviewLocalCheck {
    /// Identificador estable («pr-too-large», «sensitive-file»…).
    pub id: String,
    pub name: String,
    /// `fail` = hallazgo bloqueante (`critical`/`major`); `pending` = aviso.
    pub status: AiReviewVerdict,
    pub detail: Option<String>,
}

/// Síntesis de la revisión (la llamada pequeña final del pipeline).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiReviewSynthesis {
    /// Resumen en Markdown: se renderiza desde el AST, nunca con `{@html}`.
    pub summary: String,
    pub risk_level: AiReviewRisk,
    pub intent_matches: AiReviewIntentMatch,
    pub intent_notes: Option<String>,
    pub walkthrough_groups: Vec<AiReviewWalkthroughGroup>,
    pub missing_tests: Vec<AiReviewMissingTest>,
    pub highlights: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AiReviewRisk {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AiReviewIntentMatch {
    Yes,
    Partial,
    No,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiReviewWalkthroughGroup {
    pub title: String,
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiReviewMissingTest {
    pub area: String,
    pub why: String,
}

/// Walkthrough de un fichero del diff; los omitidos llevan el motivo en `walkthrough`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiReviewFileWalkthrough {
    pub path: String,
    pub walkthrough: String,
    pub change_kind: Option<AiReviewChangeKind>,
    pub additions: Option<u32>,
    pub deletions: Option<u32>,
    /// `failed` = el bloque no validó; `truncated` = revisión parcial por tamaño.
    pub status: AiReviewWalkthroughStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AiReviewChangeKind {
    Feature,
    Fix,
    Refactor,
    Test,
    Docs,
    Config,
    Chore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AiReviewWalkthroughStatus {
    Reviewed,
    Failed,
    Truncated,
}

/// Métricas de la revisión.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiReviewStats {
    pub files: u32,
    /// Bloques enviados al modelo.
    pub blocks: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub duration_ms: u64,
    /// Algún fichero quedó truncado por tamaño.
    pub truncated: bool,
}

/// Resultado de `test_credential`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialTest {
    pub ok: bool,
    pub code: Option<String>,
}

/// Eventos de la app hacia la UI. La capa Tauri los traduce a `snapshot`, `tab-updated`,
/// `session-event`, `tabs-changed`, `clone-progress`, `notice` y `ai-review-progress`.
#[derive(Debug, Clone)]
pub enum AppEvent {
    CloneProgress(CloneProgressEvent),
    Snapshot(SnapshotEvent),
    TabUpdated(TabInfo),
    Session(ApiSessionEvent),
    TabsChanged(AppState),
    Notice(NoticeEvent),
    AiReview(AiReviewEvent),
}

/// Destino de los eventos (Tauri en producción, un colector en los tests).
pub trait EventSink: Send + Sync {
    fn emit(&self, event: AppEvent);
}

// --- IA (docs/ipc.md «Comandos de IA») ----------------------------------------------

/// Perfil activo de IA.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProfileInfo {
    pub name: String,
    pub kind: ProfileKind,
    /// `true` si este perfil usa un directorio de configuración propio por proveedor (sesiones
    /// separadas del resto de perfiles) para los CLI que lo permiten.
    #[serde(default)]
    pub isolated: bool,
    /// Patrón de la regla repo → perfil que ha decidido este perfil (`dev.azure.com`); `None`
    /// si es el perfil elegido en Ajustes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

/// Estado de un proveedor para Ajustes y para el botón de IA.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderState {
    pub id: ProviderId,
    pub display_name: String,
    /// `available` | `missing` | `failed`.
    pub availability: String,
    pub version: Option<String>,
    pub hint: Option<String>,
    pub enabled: bool,
    pub consented: bool,
    /// Comando que hay que ejecutar para iniciar sesión (`claude`, `codex login`…).
    pub login_command: String,
    /// `true` si el CLI no permite aislar su login por perfil: Personal y Empresa comparten
    /// sesión y Ariadna solo controla si se permite el proveedor, no con qué cuenta.
    pub shares_login: bool,
    /// `true` si en el perfil de este estado el proveedor usa un directorio de configuración
    /// propio (la sesión de este perfil no es la de los demás).
    pub isolated: bool,
    /// `true` si el mecanismo de aislamiento se ha comprobado con el CLI real (Claude); `false`
    /// = según la documentación, no verificado (Codex).
    pub isolation_verified: bool,
    /// Modelo elegido para este proveedor; `None` = el del CLI.
    pub model: Option<String>,
    /// Modelos que se ofrecen en el desplegable: alias documentados por Claude y Copilot, y en
    /// Codex los `slug` visibles de `codex debug models` (vacío si la consulta falla). Lo que
    /// no esté aquí se escribe a mano.
    pub models: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiState {
    pub enabled: bool,
    pub profile: AiProfileInfo,
    pub choice: ProviderChoice,
    pub providers: Vec<AiProviderState>,
    /// Tope de bytes de contexto del mensaje de commit, la descripción de PR y la resolución
    /// de conflictos. El informe de un commit y la revisión de PR no usan este tope.
    pub max_context_bytes: usize,
    pub review: ReviewSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderEnabledPatch {
    pub id: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BinaryPathPatch {
    pub id: String,
    pub path: Option<String>,
}

/// Cambios de ajustes de IA; todo opcional. Los textos se validan en el núcleo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AiSettingsPatch {
    /// Pestaña para la que se calcula el `AiState` devuelto (aplica su regla repo → perfil).
    pub tab_id: Option<String>,
    pub enabled: Option<bool>,
    pub choice: Option<String>,
    pub profile: Option<String>,
    pub provider_enabled: Option<ProviderEnabledPatch>,
    pub binary_path: Option<BinaryPathPatch>,
    /// Modelo de un proveedor; `model: null` vuelve al del CLI.
    pub model: Option<ModelPatch>,
    /// Aislar (o no) el login del perfil activo por proveedor.
    pub isolated: Option<bool>,
    /// Tope de bytes de contexto del mensaje de commit, la descripción de PR y la resolución
    /// de conflictos. El informe de un commit y la revisión de PR no usan este tope.
    pub max_context_bytes: Option<usize>,
    /// Configuración completa del backend HTTP de revisión. No contiene claves.
    pub review: Option<ReviewSettings>,
}

/// Modelo elegido para un proveedor (`None` = el que use el CLI por defecto).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelPatch {
    pub id: String,
    pub model: Option<String>,
}

/// Resultado de probar un endpoint HTTP. Nunca incluye la clave ni el cuerpo del modelo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiEndpointTest {
    /// Modelos publicados por `/models`; vacío en Anthropic.
    pub models: Vec<String>,
}

/// Informe de cambios de un commit (propuesta de la IA, Markdown).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiCommitReport {
    pub markdown: String,
    pub sha: String,
    pub subject: String,
    /// Nombre del binario del proveedor que respondió (`claude`, `codex`, `copilot`).
    pub provider: String,
    pub command_summary: String,
    pub files_changed: usize,
    pub repo_revision: u64,
}

/// Informe guardado en el repositorio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedReport {
    /// Ruta absoluta del `.md` escrito.
    pub path: String,
    pub bytes: usize,
}

/// Un fichero en conflicto en una pull request, con sus tres versiones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrConflictFile {
    pub path: String,
    /// Versión del lado destino (la base de la PR).
    pub ours: String,
    /// Versión del lado de la PR.
    pub theirs: String,
    /// Ancestro común (`merge-base`).
    pub base: String,
    /// `true` si alguna de las dos versiones es binaria: la IA no lo intenta.
    pub binary: bool,
    /// `true` si alguna versión se ha recortado para mandarla a la IA. Un fichero recortado **no
    /// se puede resolver con IA**: se aplicaría un texto incompleto encima del fichero real.
    pub truncated: bool,
}

/// Ficheros en conflicto de una PR (solo lectura).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrConflicts {
    pub number: u64,
    pub base: String,
    pub head: String,
    pub base_sha: String,
    pub head_sha: String,
    pub files: Vec<PrConflictFile>,
    /// Había más ficheros en conflicto de los que se devuelven.
    pub truncated: bool,
    /// «repo (rama x)», para los textos.
    pub tab: String,
}

/// Una alternativa de resolución propuesta por la IA.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrConflictOption {
    pub title: String,
    pub content: String,
    pub rationale: Option<String>,
}

/// Alternativas de resolución de un fichero en conflicto (solo propuesta).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiPrConflictOptions {
    pub path: String,
    pub options: Vec<PrConflictOption>,
    pub provider: String,
    pub command_summary: String,
    pub repo_revision: u64,
}

/// Resolución elegida por el usuario para un fichero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrConflictResolution {
    pub path: String,
    pub content: String,
}

/// Resultado de dejar la PR preparada en local.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrConflictApplied {
    pub done: bool,
    pub branch: String,
    pub files: Vec<String>,
    /// `true` = el merge está en curso con los ficheros resueltos y preparados.
    pub merge_ready: bool,
}

/// Opciones de `ai_generate_commit_message`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AiCommitOptions {
    pub template: Option<String>,
    pub language: CommitLanguage,
    pub style: CommitStyle,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiPreviewFile {
    pub path: GitPath,
    pub bytes: usize,
}

/// Por qué un archivo no va al contexto.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AiExcludeReason {
    Sensitive,
    Binary,
    TooLarge,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiExcludedFile {
    pub path: GitPath,
    pub reason: AiExcludeReason,
}

/// Lo que se enviaría al proveedor, sin enviarlo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiContextPreview {
    pub provider: Option<String>,
    pub bytes: usize,
    pub max_bytes: usize,
    pub files: Vec<AiPreviewFile>,
    pub excluded: Vec<AiExcludedFile>,
    pub redactions: usize,
    pub recent_subjects: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiCommitSuggestion {
    pub subject: String,
    pub body: String,
    /// Id del proveedor que respondió (`claude`, `codex`, `copilot`).
    pub provider: String,
    /// Resumen del comando lanzado; nunca incluye el prompt.
    pub command_summary: String,
    pub repo_revision: u64,
}

/// Petición de `ai_accounts`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AiAccountsRequest {
    /// Pestaña cuya regla repo → perfil decide el perfil.
    pub tab_id: Option<String>,
    /// Perfil explícito (`personal` | `empresa`); manda sobre la pestaña.
    pub profile: Option<String>,
}

/// Cuenta activa de cada proveedor para un perfil (RF-IA12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiAccounts {
    pub profile: AiProfileInfo,
    pub accounts: Vec<ariadna_ai::AccountInfo>,
}

/// Petición de `ai_login`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiLoginRequest {
    pub tab_id: Option<String>,
    pub profile: Option<String>,
    pub provider: String,
    /// `true` = abrir una terminal; `false` = solo devolver el comando.
    #[serde(default)]
    pub launch: bool,
}

/// Cómo iniciar sesión en un proveedor con el entorno del perfil.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiLoginInfo {
    pub provider: ProviderId,
    pub profile: ProfileKind,
    /// Línea que el usuario puede pegar en su terminal; `None` si no se puede construir de
    /// forma segura (p. ej. una ruta con `%` en `cmd.exe`).
    pub command: Option<String>,
    /// Intérprete del comando: `posix` | `cmd`.
    pub shell: String,
    /// Directorio de configuración aislado que usa el login (ausente si comparte sesión).
    pub config_dir: Option<String>,
    pub isolated: bool,
    pub shares_login: bool,
    /// `true` si se ha abierto una terminal.
    pub launched: bool,
    /// `true` si el comando de login se ha comprobado con el CLI real.
    pub verified: bool,
    /// Aviso o motivo por el que no se abrió la terminal.
    pub note: Option<String>,
}

/// Opciones de `ai_generate_pull_request`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AiPullRequestOptions {
    /// Rama base. Vacío = `origin/HEAD`, `origin/main`, `origin/master`, `main`, `master`.
    pub base: Option<String>,
    /// Plantilla de descripción (texto) si el repo la tiene.
    pub template: Option<String>,
    pub language: CommitLanguage,
}

/// Resolución propuesta para un archivo en conflicto (`ai_resolve_conflict`).
///
/// Lleva el **texto completo** propuesto y su justificación: la UI lo muestra y el usuario
/// decide. Nada se escribe en el archivo hasta que se marque como resuelto (`resolve_conflict`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiConflictSuggestion {
    pub path: GitPath,
    /// Contenido completo del archivo propuesto, sin marcadores de conflicto.
    pub content: String,
    /// Por qué se resolvió así (párrafo corto del proveedor), si lo dio.
    pub rationale: Option<String>,
    pub provider: String,
    pub command_summary: String,
    pub repo_revision: u64,
}

/// Título y descripción propuestos para una pull request. No se crea nada en el remoto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiPullRequestSuggestion {
    pub title: String,
    pub body: String,
    pub provider: String,
    pub command_summary: String,
    pub repo_revision: u64,
    pub base: String,
    pub head: String,
    /// Commits de la rama desde el ancestro común (aunque solo se envíen los últimos 50).
    pub commit_count: usize,
}

#[cfg(test)]
mod ai_review_tests {
    //! La forma JSON del evento `ai-review-progress` es contrato (`docs/ipc.md`): unión
    //! discriminada por `kind` con `tabId`/`reviewId` comunes, todo en camelCase.
    use super::*;
    use serde_json::json;

    fn event(kind: AiReviewEventKind) -> AiReviewEvent {
        AiReviewEvent {
            tab_id: "tab-1".to_owned(),
            review_id: "r-7".to_owned(),
            kind,
        }
    }

    #[test]
    fn fase_y_bloques_serializan_camelcase() {
        let v = serde_json::to_value(event(AiReviewEventKind::Phase {
            phase: AiReviewPhase::Collect,
        }))
        .expect("serializable");
        assert_eq!(
            v,
            json!({ "tabId": "tab-1", "reviewId": "r-7", "kind": "phase", "phase": "collect" })
        );

        let v = serde_json::to_value(event(AiReviewEventKind::FileStarted {
            paths: vec!["src/a.rs".to_owned(), "src/b.rs".to_owned()],
            done: 2,
            total: 12,
        }))
        .expect("serializable");
        assert_eq!(
            v,
            json!({
                "tabId": "tab-1", "reviewId": "r-7", "kind": "fileStarted",
                "paths": ["src/a.rs", "src/b.rs"], "done": 2, "total": 12
            })
        );

        let v = serde_json::to_value(event(AiReviewEventKind::FileFailed {
            paths: vec!["src/c.rs".to_owned()],
            done: 3,
            total: 12,
        }))
        .expect("serializable");
        assert_eq!(v["kind"], "fileFailed", "{v}");
        assert_eq!(v["done"], 3, "{v}");
    }

    #[test]
    fn los_comentarios_parciales_llevan_sus_campos_del_plan() {
        let comment = AiReviewComment {
            id: "0123456789abcdef".to_owned(),
            path: "src/a.rs".to_owned(),
            side: AiReviewSide::New,
            start_line: Some(10),
            end_line: Some(12),
            anchor: Some(ThreadAnchor {
                path: "src/a.rs".to_owned(),
                line: 12,
                side: ariadna_hosting::DiffSide::New,
            }),
            on_context: false,
            category: AiReviewCategory::Bug,
            severity: AiReviewSeverity::Major,
            title: "Posible `unwrap()` sobre `None`".to_owned(),
            body: "Si `a` es `None`, el proceso termina.".to_owned(),
            suggestion: Some(AiReviewSuggestion {
                replacement: "let b = a.ok_or(Error::Missing)?;".to_owned(),
                language: Some("rust".to_owned()),
            }),
            confidence: 0.75,
        };
        let v = serde_json::to_value(event(AiReviewEventKind::PartialComments {
            comments: vec![comment],
        }))
        .expect("serializable");
        assert_eq!(v["kind"], "partialComments", "{v}");
        let c = &v["comments"][0];
        assert_eq!(c["id"], "0123456789abcdef");
        assert_eq!(c["path"], "src/a.rs");
        assert_eq!(c["side"], "new");
        assert_eq!(c["startLine"], 10);
        assert_eq!(c["endLine"], 12);
        assert_eq!(c["anchor"]["line"], 12);
        assert_eq!(c["anchor"]["side"], "new");
        assert_eq!(c["onContext"], false);
        assert_eq!(c["category"], "bug");
        assert_eq!(c["severity"], "major");
        assert_eq!(
            c["suggestion"]["replacement"],
            "let b = a.ok_or(Error::Missing)?;"
        );
        assert_eq!(c["confidence"], 0.75);

        // Comentario de fichero (línea fuera del diff): sin ancla y sin líneas.
        let general = AiReviewComment {
            id: "fedcba9876543210".to_owned(),
            path: "docs/ipc.md".to_owned(),
            side: AiReviewSide::New,
            start_line: None,
            end_line: None,
            anchor: None,
            on_context: false,
            category: AiReviewCategory::Docs,
            severity: AiReviewSeverity::Minor,
            title: "Falta documentar el evento".to_owned(),
            body: "La tabla de eventos no lo menciona.".to_owned(),
            suggestion: None,
            confidence: 0.9,
        };
        let v = serde_json::to_value(event(AiReviewEventKind::PartialComments {
            comments: vec![general],
        }))
        .expect("serializable");
        let c = &v["comments"][0];
        assert!(c["startLine"].is_null() && c["endLine"].is_null(), "{c}");
        assert!(c["anchor"].is_null(), "{c}");
    }

    #[test]
    fn tokens_y_fin_serializan_y_el_fin_lleva_el_error() {
        let v = serde_json::to_value(event(AiReviewEventKind::Tokens {
            input: 1200,
            output: 300,
        }))
        .expect("serializable");
        assert_eq!(
            v,
            json!({ "tabId": "tab-1", "reviewId": "r-7", "kind": "tokens", "input": 1200, "output": 300 })
        );

        let v = serde_json::to_value(event(AiReviewEventKind::Finished {
            ok: false,
            error: Some(ApiError::ai_review_partial(Some("2 bloques".to_owned()))),
        }))
        .expect("serializable");
        assert_eq!(v["kind"], "finished", "{v}");
        assert_eq!(v["ok"], false);
        assert_eq!(v["error"]["code"], "AI_REVIEW_PARTIAL");

        // Sin error va como `null`, como `OperationFinished` de `session-event`.
        let v = serde_json::to_value(event(AiReviewEventKind::Finished {
            ok: true,
            error: None,
        }))
        .expect("serializable");
        assert!(v["error"].is_null(), "{v}");
    }
}
