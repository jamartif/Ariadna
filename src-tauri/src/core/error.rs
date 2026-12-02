//! `GitError` → `ApiError` (contrato `docs/ipc.md`). Los códigos son estables y la UI
//! nunca interpreta `message`.

use ariadna_ai::AiError;
use ariadna_git::{AmendRefusal, GitError};
use serde::{Deserialize, Serialize};

/// Error que recibe la UI al rechazarse la promesa de un comando.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Motivo **tipado** de un `CANNOT_AMEND`: la UI lo traduce en vez de pintar `message`.
    /// Los demás errores no lo llevan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<AmendRefusal>,
}

pub type ApiResult<T> = Result<T, ApiError>;

/// Todos los códigos del contrato (para tests y documentación).
pub const ALL_CODES: [&str; 61] = [
    "MERGE_CONFLICTS",
    "CONFLICTS_PENDING",
    "CONFLICT_MARKERS_REMAIN",
    "CONFLICT_NOT_TEXT",
    "CONFLICT_NOT_FOUND",
    "NOT_A_REPOSITORY",
    "GIT_NOT_FOUND",
    "COMMAND_FAILED",
    "NOTHING_TO_COMMIT",
    "EMPTY_COMMIT_MESSAGE",
    "DETACHED_HEAD_COMMIT",
    "CANNOT_AMEND",
    "LOCAL_CHANGES_BLOCK_CHECKOUT",
    "DIVERGED_LOCAL_BRANCH",
    "INVALID_REFERENCE",
    "HUNK_NOT_FOUND",
    "PATCH_REJECTED",
    "STASH_NOT_FOUND",
    "NOTHING_TO_STASH",
    "INVALID_TAG_NAME",
    "TAG_EXISTS",
    "TAG_NOT_FOUND",
    "NO_INTEGRATION",
    "BRANCH_IS_CURRENT",
    "BRANCH_NOT_FAST_FORWARD",
    "CONFIRMATION_REQUIRED",
    "PATH_ESCAPES_REPOSITORY",
    "TIMEOUT",
    "CANCELLED",
    "PARSE",
    "LOCKED",
    "DUBIOUS_OWNERSHIP",
    "AUTH",
    "IO",
    "REPO_MISSING",
    "AI_DISABLED",
    "AI_NOT_INSTALLED",
    "AI_NOT_LOGGED_IN",
    "AI_QUOTA",
    "AI_BAD_OUTPUT",
    "AI_CONTEXT_TOO_LARGE",
    "AI_TIMEOUT",
    "AI_CONSENT_REQUIRED",
    "AI_NO_STAGED_CHANGES",
    "AI_SENSITIVE_FILE",
    "AI_CONFLICT_NOT_TEXT",
    "AI_CONFLICT_INVALID_PROPOSAL",
    "AI_CONFLICT_TOO_BIG",
    "AI_REVIEW_TOO_LARGE",
    "AI_REVIEW_PARTIAL",
    "AI_REVIEW_STALE",
    "AI_KEYRING_UNAVAILABLE",
    "AI_API_KEY_MISSING",
    "AI_ENDPOINT_INVALID",
    "AI_HTTP",
    "POLICY",
    "RATE_LIMITED",
    "NOT_FOUND",
    "NETWORK",
    "CONFLICT",
    "INVALID_MODEL",
];

/// Códigos `AI_*` del contrato (los produce [`From<AiError>`] y el servicio de IA).
pub const AI_CODES: [&str; 20] = [
    "AI_DISABLED",
    "AI_NOT_INSTALLED",
    "AI_NOT_LOGGED_IN",
    "AI_QUOTA",
    "AI_BAD_OUTPUT",
    "AI_CONTEXT_TOO_LARGE",
    "AI_TIMEOUT",
    "AI_CONSENT_REQUIRED",
    "AI_NO_STAGED_CHANGES",
    "AI_SENSITIVE_FILE",
    "AI_CONFLICT_NOT_TEXT",
    "AI_CONFLICT_INVALID_PROPOSAL",
    "AI_CONFLICT_TOO_BIG",
    // Revisión de PR con IA (alpha.18): los produce el núcleo, no `AiError` de `ariadna-ai`.
    "AI_REVIEW_TOO_LARGE",
    "AI_REVIEW_PARTIAL",
    "AI_REVIEW_STALE",
    "AI_KEYRING_UNAVAILABLE",
    "AI_API_KEY_MISSING",
    "AI_ENDPOINT_INVALID",
    "AI_HTTP",
];

impl ApiError {
    pub fn new(code: &str, message: impl Into<String>, detail: Option<String>) -> Self {
        Self {
            code: code.to_owned(),
            message: message.into(),
            detail,
            reason: None,
        }
    }

    /// La pestaña no existe (cerrada mientras la UI aún la mostraba).
    pub fn unknown_tab(tab_id: &str) -> Self {
        Self::new(
            "REPO_MISSING",
            "Esa pestaña ya no existe.",
            Some(tab_id.to_owned()),
        )
    }

    /// La carpeta de la pestaña ya no existe o dejó de ser un repositorio.
    pub fn repo_missing(path: &str) -> Self {
        Self::new(
            "REPO_MISSING",
            format!("La carpeta {path} ya no existe o no es un repositorio. Localízala o cierra la pestaña."),
            Some(path.to_owned()),
        )
    }

    pub fn io(message: impl Into<String>) -> Self {
        let m = message.into();
        Self::new("IO", format!("Error de entrada/salida: {m}"), Some(m))
    }

    /// `AI_REVIEW_TOO_LARGE`: la pull request supera los topes de la revisión (ficheros o
    /// tokens de entrada) y no se envía nada al proveedor.
    pub fn ai_review_too_large(detail: Option<String>) -> Self {
        Self::new(
            "AI_REVIEW_TOO_LARGE",
            "La pull request es demasiado grande para revisarla con la IA: supera el tope de ficheros o de contexto. Reduce el alcance de la revisión.",
            detail,
        )
    }

    /// `AI_REVIEW_PARTIAL`: **informativo, no aborta**. Algún bloque no se pudo revisar
    /// (timeout, salida ilegible) y el informe quedó incompleto; viaja en el evento
    /// `finished` y en el informe, no como rechazo de la promesa.
    pub fn ai_review_partial(detail: Option<String>) -> Self {
        Self::new(
            "AI_REVIEW_PARTIAL",
            "La revisión quedó incompleta: algún bloque de ficheros no se pudo revisar. El informe señala cuáles faltan.",
            detail,
        )
    }

    /// `AI_REVIEW_STALE`: el informe corresponde a una versión anterior de la pull request
    /// (hay commits nuevos desde el `sourceCommit` revisado).
    pub fn ai_review_stale(detail: Option<String>) -> Self {
        Self::new(
            "AI_REVIEW_STALE",
            "La revisión es de una versión anterior de la pull request: hay commits nuevos y conviene volver a revisarla.",
            detail,
        )
    }
}

fn non_empty(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_owned())
}

impl From<GitError> for ApiError {
    fn from(e: GitError) -> Self {
        let message = e.to_string();
        // El motivo del amend viaja tipado para que la UI lo traduzca; el resto de errores no
        // llevan `reason` y la clave se omite en el JSON.
        let reason = match &e {
            GitError::CannotAmend { reason } => Some(reason.clone()),
            _ => None,
        };
        // `match` exhaustivo a propósito: una variante nueva en `ariadna-git` rompe la
        // compilación aquí y obliga a darle un código.
        let (code, detail) = match &e {
            GitError::NotARepository { path } => ("NOT_A_REPOSITORY", non_empty(path)),
            GitError::GitNotFound(d) => ("GIT_NOT_FOUND", non_empty(d)),
            GitError::CommandFailed {
                command, stderr, ..
            } => (
                "COMMAND_FAILED",
                non_empty(stderr).or_else(|| non_empty(command)),
            ),
            GitError::NothingToCommit => ("NOTHING_TO_COMMIT", None),
            GitError::EmptyCommitMessage => ("EMPTY_COMMIT_MESSAGE", None),
            GitError::DetachedHeadCommit => ("DETACHED_HEAD_COMMIT", None),
            GitError::CannotAmend { reason } => ("CANNOT_AMEND", Some(reason.explanation())),
            GitError::LocalChangesBlockCheckout { detail } => {
                ("LOCAL_CHANGES_BLOCK_CHECKOUT", non_empty(detail))
            }
            GitError::DivergedLocalBranch { remote, .. } => {
                ("DIVERGED_LOCAL_BRANCH", non_empty(remote))
            }
            GitError::InvalidReference(r) => ("INVALID_REFERENCE", non_empty(r)),
            GitError::HunkNotFound { path } => ("HUNK_NOT_FOUND", non_empty(path)),
            GitError::PatchRejected { reason, .. } => ("PATCH_REJECTED", non_empty(reason)),
            GitError::StashNotFound { oid } => ("STASH_NOT_FOUND", non_empty(oid)),
            GitError::NothingToStash => ("NOTHING_TO_STASH", None),
            GitError::InvalidTagName { name, .. } => ("INVALID_TAG_NAME", non_empty(name)),
            GitError::TagExists { name } => ("TAG_EXISTS", non_empty(name)),
            GitError::TagNotFound { name } => ("TAG_NOT_FOUND", non_empty(name)),
            GitError::NoIntegrationInProgress => ("NO_INTEGRATION", None),
            GitError::ConfirmationRequired { action } => {
                ("CONFIRMATION_REQUIRED", non_empty(action))
            }
            GitError::PathEscapesRepository { path } => {
                ("PATH_ESCAPES_REPOSITORY", non_empty(path))
            }
            GitError::BranchIsCurrent { branch } => ("BRANCH_IS_CURRENT", non_empty(branch)),
            GitError::BranchNotFastForward { branch } => {
                ("BRANCH_NOT_FAST_FORWARD", non_empty(branch))
            }
            GitError::Timeout { command } => ("TIMEOUT", non_empty(command)),
            GitError::Cancelled => ("CANCELLED", None),
            GitError::Parse(d) => ("PARSE", non_empty(d)),
            GitError::Locked { lock } => ("LOCKED", non_empty(lock)),
            GitError::DubiousOwnership { path } => ("DUBIOUS_OWNERSHIP", non_empty(path)),
            GitError::MissingRemoteRef { reference, .. } => {
                ("INVALID_REFERENCE", non_empty(reference))
            }
            GitError::SafeDirectoryRejected { path, .. } => ("INVALID_REFERENCE", non_empty(path)),
            GitError::Auth { host, hint } => ("AUTH", non_empty(&format!("{host}: {hint}"))),
            GitError::Io(d) => ("IO", non_empty(d)),
        };
        Self {
            code: code.to_owned(),
            message,
            detail,
            reason,
        }
    }
}

impl From<AiError> for ApiError {
    fn from(e: AiError) -> Self {
        let message = e.to_string();
        // `match` exhaustivo a propósito, como en `GitError`: una variante nueva obliga a
        // darle código. Ningún `AiError` lleva el prompt ni el diff.
        let (code, detail) = match &e {
            AiError::NotInstalled { provider, .. } => (
                "AI_NOT_INSTALLED",
                Some(provider.login_invocation().to_owned()),
            ),
            AiError::NotLoggedIn { provider, .. } => (
                "AI_NOT_LOGGED_IN",
                Some(provider.login_invocation().to_owned()),
            ),
            AiError::Quota { detail, .. } => ("AI_QUOTA", non_empty(detail)),
            AiError::BadOutput(d) => ("AI_BAD_OUTPUT", non_empty(d)),
            AiError::ContextTooLarge { bytes, max_bytes } => {
                ("AI_CONTEXT_TOO_LARGE", Some(format!("{bytes}/{max_bytes}")))
            }
            AiError::Timeout { provider } => ("AI_TIMEOUT", Some(provider_id(*provider))),
            AiError::Cancelled => ("CANCELLED", None),
            AiError::ConsentRequired { provider } => {
                ("AI_CONSENT_REQUIRED", Some(provider_id(*provider)))
            }
            AiError::ProviderDisabled { provider } => ("AI_DISABLED", Some(provider_id(*provider))),
            AiError::AiDisabled => ("AI_DISABLED", None),
            AiError::NoProviderAvailable { .. } => (
                "AI_NOT_INSTALLED",
                Some(
                    ariadna_ai::ProviderId::AUTO_ORDER
                        .iter()
                        .map(|p| p.login_invocation())
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
            ),
            AiError::ProviderFailed { detail, .. } => ("COMMAND_FAILED", non_empty(detail)),
            AiError::ConflictProposalRejected(d) => ("AI_CONFLICT_INVALID_PROPOSAL", non_empty(d)),
            AiError::SensitiveFile(p) => ("AI_SENSITIVE_FILE", non_empty(p)),
            AiError::RateLimited { retry_after_secs } => {
                ("RATE_LIMITED", Some(retry_after_secs.to_string()))
            }
            AiError::Io(d) => ("IO", non_empty(d)),
            AiError::KeyringUnavailable { detail } => ("AI_KEYRING_UNAVAILABLE", non_empty(detail)),
            AiError::ApiKeyMissing { endpoint } => ("AI_API_KEY_MISSING", non_empty(endpoint)),
            AiError::InvalidEndpoint(detail) => ("AI_ENDPOINT_INVALID", non_empty(detail)),
            AiError::Http { status, detail } => ("AI_HTTP", Some(format!("{status}: {detail}"))),
        };
        Self {
            code: code.to_owned(),
            message,
            detail,
            reason: None,
        }
    }
}

fn provider_id(p: ariadna_ai::ProviderId) -> String {
    p.binary_name().to_owned()
}
