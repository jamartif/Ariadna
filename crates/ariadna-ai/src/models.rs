//! Tipos de dominio de la capa de IA: proveedores, sugerencias, errores y ajustes.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use url::Url;

/// Tope de contexto por defecto (spec §5.1): 100 000 bytes.
pub const DEFAULT_MAX_CONTEXT_BYTES: usize = 100_000;

/// Tope de salida por defecto de una llamada HTTP de revisión.
pub const DEFAULT_HTTP_MAX_OUTPUT_TOKENS: u32 = 8_192;

/// Nivel de esfuerzo de razonamiento. `None` en los backends = el del modelo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningEffort {
    Low,
    Medium,
    High,
}

impl ReasoningEffort {
    pub fn as_str(self) -> &'static str {
        match self {
            ReasoningEffort::Low => "low",
            ReasoningEffort::Medium => "medium",
            ReasoningEffort::High => "high",
        }
    }
}

/// Proveedor concreto de IA.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderId {
    Claude,
    Codex,
    Copilot,
}

impl ProviderId {
    /// Orden de recorrido del modo Auto (RF-IA9): Claude → Codex → Copilot.
    pub const AUTO_ORDER: [ProviderId; 3] =
        [ProviderId::Claude, ProviderId::Codex, ProviderId::Copilot];

    /// Nombre para la interfaz.
    pub fn display_name(self) -> &'static str {
        match self {
            ProviderId::Claude => "Claude Code",
            ProviderId::Codex => "Codex CLI",
            ProviderId::Copilot => "GitHub Copilot CLI",
        }
    }

    /// Nombre del ejecutable (sin extensión).
    pub fn binary_name(self) -> &'static str {
        match self {
            ProviderId::Claude => "claude",
            ProviderId::Codex => "codex",
            ProviderId::Copilot => "copilot",
        }
    }

    /// Qué debe hacer el usuario para iniciar sesión (lo hace siempre el CLI).
    pub fn login_command(self) -> &'static str {
        match self {
            ProviderId::Claude => "claude auth login",
            ProviderId::Codex => "codex login",
            ProviderId::Copilot => "copilot login",
        }
    }

    /// Comando exacto que hay que ejecutar para iniciar sesión (sin explicaciones),
    /// para mostrarlo tal cual en la interfaz.
    pub fn login_invocation(self) -> &'static str {
        match self {
            ProviderId::Claude => "claude auth login",
            ProviderId::Codex => "codex login",
            ProviderId::Copilot => "copilot login",
        }
    }

    /// Versión del CLI con la que se verificaron los flags, el transporte del prompt y el
    /// formato de salida. `None` = proveedor **no verificado** (se publica como experimental).
    pub fn verified_with(self) -> Option<&'static str> {
        match self {
            ProviderId::Claude => Some("claude 2.1.319"),
            ProviderId::Copilot => Some("GitHub Copilot CLI 1.0.112"),
            ProviderId::Codex => Some("codex-cli 0.169.0"),
        }
    }

    /// Fecha (`YYYY-MM-DD`) de la verificación de [`ProviderId::verified_with`].
    pub fn verified_on(self) -> Option<&'static str> {
        match self {
            ProviderId::Claude => Some("2026-11-11"),
            ProviderId::Copilot => Some("2026-11-14"),
            ProviderId::Codex => Some("2026-11-17"),
        }
    }

    /// `true` si el proveedor no tiene flags verificados y se publica como experimental.
    pub fn is_experimental(self) -> bool {
        self.verified_with().is_none()
    }
}

/// Elección del usuario: un proveedor o Auto.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderChoice {
    Claude,
    Codex,
    Copilot,
    Auto,
}

impl ProviderChoice {
    /// El proveedor concreto elegido, o `None` en Auto.
    pub fn provider(self) -> Option<ProviderId> {
        match self {
            ProviderChoice::Claude => Some(ProviderId::Claude),
            ProviderChoice::Codex => Some(ProviderId::Codex),
            ProviderChoice::Copilot => Some(ProviderId::Copilot),
            ProviderChoice::Auto => None,
        }
    }
}

/// Idioma del mensaje de commit. `Auto` imita el de los últimos commits del repo.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommitLanguage {
    #[default]
    Auto,
    Es,
    En,
}

/// Estilo del mensaje de commit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommitStyle {
    #[default]
    Plain,
    /// Conventional Commits (`tipo(ámbito): descripción`).
    Conventional,
}

/// Opciones para pedir un mensaje de commit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommitOptions {
    pub template: Option<String>,
    pub language: CommitLanguage,
    pub style: CommitStyle,
    /// Asuntos de los últimos commits. Solo se envían con `language = Auto`.
    pub recent_subjects: Vec<String>,
}

/// Qué pidió el usuario.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SuggestionKind {
    CommitMessage,
    SummarizeDiff,
    ExplainCommit,
    ConflictResolution,
    /// Título (en `subject`) y descripción (en `body`) de una pull request.
    PullRequest,
}

/// Estado de una propuesta. Cambiarlo NO escribe en el repo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SuggestionStatus {
    Pending,
    Accepted,
    Rejected,
}

/// Estilo del resumen de un diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SummaryStyle {
    Bullets,
    PullRequest,
}

static SEQ: AtomicU64 = AtomicU64::new(1);

/// Milisegundos desde la época Unix (0 si el reloj es anterior).
pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Identificador único de proceso para una propuesta.
pub fn new_suggestion_id() -> String {
    format!(
        "ai-{:x}-{}",
        now_millis(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

/// Propuesta de la IA. Nace en `Pending` y vive en memoria.
///
/// No hay método `apply`: cambiar el estado no toca el repositorio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSuggestion {
    pub id: String,
    pub kind: SuggestionKind,
    pub provider: ProviderId,
    /// Resumen del comando lanzado. **Nunca** incluye el prompt, solo su tamaño.
    pub command_summary: String,
    pub subject: Option<String>,
    pub body: String,
    pub rationale: Option<String>,
    /// Texto de archivo propuesto (conflictos); sigue en memoria hasta que el usuario escriba.
    pub proposed_content: Option<String>,
    /// Milisegundos desde la época Unix.
    pub created_at: u64,
    pub status: SuggestionStatus,
    /// Revisión del repo sobre la que se generó (spec §5).
    pub repo_revision: String,
    /// Nota informativa (p. ej. tokens usados).
    pub transparency_note: Option<String>,
}

impl AiSuggestion {
    /// `true` si el repo ha cambiado desde que se generó la propuesta.
    pub fn is_stale(&self, current_revision: &str) -> bool {
        self.repo_revision != current_revision
    }

    /// Copia con otro estado. No hace E/S.
    pub fn with_status(&self, status: SuggestionStatus) -> Self {
        Self {
            status,
            ..self.clone()
        }
    }

    /// Texto listo para el cuadro de mensaje de commit.
    pub fn commit_message_text(&self) -> String {
        match self.subject.as_deref() {
            Some(s) if !s.is_empty() => {
                if self.body.is_empty() || self.body == s {
                    s.to_string()
                } else {
                    format!("{s}\n\n{}", self.body)
                }
            }
            _ => self.body.clone(),
        }
    }
}

/// Resultado de comprobar un CLI ejecutando `--version` (RF-IA4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    Available { binary: PathBuf, version: String },
    Missing { hint: String },
    Failed { detail: String },
}

impl Availability {
    pub fn is_available(&self) -> bool {
        matches!(self, Availability::Available { .. })
    }

    /// Texto de ayuda para la interfaz (vacío si está disponible).
    pub fn hint(&self) -> &str {
        match self {
            Availability::Available { .. } => "",
            Availability::Missing { hint } => hint,
            Availability::Failed { detail } => detail,
        }
    }
}

/// Estado de la sesión de un proveedor según el propio CLI (RF-IA12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccountState {
    /// El CLI confirma que hay sesión.
    LoggedIn,
    /// El CLI confirma que no hay sesión.
    LoggedOut,
    /// No se sabe: el CLI no está, no expone la cuenta o su salida no es reconocible.
    Unavailable,
}

/// Cuenta activa de un proveedor, **solo** lo que el CLI cuenta por su subcomando de estado.
/// Ariadna no lee `.credentials.json`, llaveros ni variables con tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountInfo {
    pub provider: ProviderId,
    pub state: AccountState,
    pub email: Option<String>,
    pub organization: Option<String>,
    pub plan: Option<String>,
    /// Método de inicio de sesión que declara el CLI (`claude.ai`, `console`…).
    pub auth_method: Option<String>,
    /// Directorio de configuración que declara el CLI que está usando (prueba de aislamiento).
    pub config_dir: Option<String>,
    /// Por qué no hay datos (`state = Unavailable`) o nota para el usuario.
    pub reason: Option<String>,
}

impl AccountInfo {
    pub fn unavailable(provider: ProviderId, reason: impl Into<String>) -> Self {
        Self {
            provider,
            state: AccountState::Unavailable,
            email: None,
            organization: None,
            plan: None,
            auth_method: None,
            config_dir: None,
            reason: Some(reason.into()),
        }
    }
}

/// Errores tipados de la capa de IA. Ninguno contiene el prompt.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AiError {
    #[error("{} no está instalado. {hint}", provider.display_name())]
    NotInstalled { provider: ProviderId, hint: String },
    #[error("{} no tiene sesión. Ejecuta `{login_command}` y vuelve a intentarlo.", provider.display_name())]
    NotLoggedIn {
        provider: ProviderId,
        login_command: String,
    },
    #[error("{} ha agotado su cuota o límite de uso. {detail}", provider.display_name())]
    Quota {
        provider: ProviderId,
        detail: String,
    },
    #[error("Respuesta de la IA no utilizable: {0}")]
    BadOutput(String),
    #[error("El contexto ocupa {bytes} bytes y el límite es {max_bytes}. Acorta el cambio o sube el límite en Ajustes. No se ha enviado nada.")]
    ContextTooLarge { bytes: usize, max_bytes: usize },
    #[error("{} tardó demasiado y se canceló la espera.", provider.display_name())]
    Timeout { provider: ProviderId },
    #[error("Petición a la IA cancelada.")]
    Cancelled,
    #[error("Falta el consentimiento para enviar contexto a {}.", provider.display_name())]
    ConsentRequired { provider: ProviderId },
    #[error("{} está desactivado en este perfil.", provider.display_name())]
    ProviderDisabled { provider: ProviderId },
    #[error("La IA está desactivada en los ajustes.")]
    AiDisabled,
    #[error("No hay un proveedor de IA disponible. {}", hints.join(" "))]
    NoProviderAvailable { hints: Vec<String> },
    #[error("{} terminó con error{}. {detail}", provider.display_name(), exit_code.map(|c| format!(" (código {c})")).unwrap_or_default())]
    ProviderFailed {
        provider: ProviderId,
        exit_code: Option<i32>,
        detail: String,
    },
    #[error("Propuesta de conflicto rechazada: {0}")]
    ConflictProposalRejected(String),
    #[error("El fichero {0} es sensible (.env, claves...) y no se envía a la IA.")]
    SensitiveFile(String),
    #[error("Demasiadas peticiones a la IA; espera {retry_after_secs} s.")]
    RateLimited { retry_after_secs: u64 },
    #[error("Error de E/S: {0}")]
    Io(String),
    #[error("No se puede acceder al llavero del sistema: {detail}")]
    KeyringUnavailable { detail: String },
    #[error("Falta la clave de API del endpoint «{endpoint}» en el llavero.")]
    ApiKeyMissing { endpoint: String },
    #[error("Configuración del endpoint de IA no válida: {0}")]
    InvalidEndpoint(String),
    #[error("El endpoint de IA respondió con HTTP {status}: {detail}")]
    Http { status: u16, detail: String },
}

/// Política de tamaño del contexto. Si se supera, **no se llama al CLI**.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiContextPolicy {
    pub max_bytes: usize,
}

impl Default for AiContextPolicy {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_CONTEXT_BYTES)
    }
}

impl AiContextPolicy {
    /// El tope mínimo es 1 byte.
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes: max_bytes.max(1),
        }
    }

    /// Error [`AiError::ContextTooLarge`] si `payload` supera el tope.
    pub fn validate(&self, payload: &str) -> Result<(), AiError> {
        self.validate_len(payload.len())
    }

    /// Igual que [`validate`](Self::validate) pero con el tamaño ya calculado.
    pub fn validate_len(&self, bytes: usize) -> Result<(), AiError> {
        if bytes > self.max_bytes {
            Err(AiError::ContextTooLarge {
                bytes,
                max_bytes: self.max_bytes,
            })
        } else {
            Ok(())
        }
    }
}

/// Una alternativa de resolución de un conflicto (puede haber varias razonables).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictOption {
    /// Título corto para elegir en la interfaz.
    pub title: String,
    /// Contenido completo del archivo resuelto (sin marcadores).
    pub content: String,
    /// Por qué esta opción; puede faltar.
    pub rationale: Option<String>,
}

/// Ajustes globales de IA (persistidos como JSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AiSettings {
    /// Interruptor global (D10): apagada hasta que el usuario consienta.
    pub enabled: bool,
    pub provider: ProviderChoice,
    pub max_context_bytes: usize,
    /// Ruta configurable del binario de cada CLI; `None` = buscarlo.
    pub claude_binary: Option<PathBuf>,
    pub codex_binary: Option<PathBuf>,
    pub copilot_binary: Option<PathBuf>,
    /// Modelo elegido por proveedor; `None` = el que use el CLI por defecto.
    ///
    /// Se elige de la lista de modelos conocidos (alias de Claude y Copilot; los visibles de
    /// `codex debug models` en Codex) o se escribe a mano (se valida con
    /// [`is_valid_model_name`]).
    pub claude_model: Option<String>,
    pub codex_model: Option<String>,
    pub copilot_model: Option<String>,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            provider: ProviderChoice::Auto,
            max_context_bytes: DEFAULT_MAX_CONTEXT_BYTES,
            claude_binary: None,
            codex_binary: None,
            copilot_binary: None,
            claude_model: None,
            codex_model: None,
            copilot_model: None,
        }
    }
}

/// Backend elegido para generar los bloques de una revisión.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReviewBackend {
    #[default]
    Cli,
    Anthropic,
    OpenAiCompat,
}

impl ReviewBackend {
    pub fn display_name(self) -> &'static str {
        match self {
            ReviewBackend::Cli => "CLI",
            ReviewBackend::Anthropic => "Anthropic",
            ReviewBackend::OpenAiCompat => "OpenAI-compatible",
        }
    }
}

/// Qué formato de salida estructurada admite un endpoint compatible con OpenAI.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum JsonMode {
    Schema,
    #[default]
    Object,
    None,
}

/// Un endpoint HTTP que el usuario puede seleccionar para la revisión.
///
/// `base_url` se valida antes de construir el cliente de red: HTTPS, o HTTP solo para
/// loopback. La clave no forma parte de este tipo: vive en `secrets.rs` y en el llavero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpEndpoint {
    pub id: String,
    pub label: String,
    pub backend: ReviewBackend,
    pub base_url: String,
    pub model: String,
    /// Endpoints locales (Ollama/LM Studio) pueden no pedir autenticación.
    #[serde(default = "default_requires_api_key")]
    pub requires_api_key: bool,
    #[serde(default)]
    pub json_mode: JsonMode,
    #[serde(default = "default_http_max_output_tokens")]
    pub max_output_tokens: u32,
}

fn default_http_max_output_tokens() -> u32 {
    DEFAULT_HTTP_MAX_OUTPUT_TOKENS
}

fn default_requires_api_key() -> bool {
    true
}

impl HttpEndpoint {
    /// Valida los campos que pueden llegar de un JSON editado a mano. Nunca devuelve la
    /// clave: este tipo no la contiene.
    pub fn validate(&self) -> Result<(), AiError> {
        if self.id.trim().is_empty() || self.id.len() > 64 {
            return Err(AiError::InvalidEndpoint(
                "el identificador del endpoint debe tener entre 1 y 64 caracteres".into(),
            ));
        }
        if self.label.trim().is_empty() || self.label.len() > 80 {
            return Err(AiError::InvalidEndpoint(
                "la etiqueta del endpoint debe tener entre 1 y 80 caracteres".into(),
            ));
        }
        if !matches!(
            self.backend,
            ReviewBackend::Anthropic | ReviewBackend::OpenAiCompat
        ) {
            return Err(AiError::InvalidEndpoint(
                "un endpoint HTTP debe ser Anthropic u OpenAI-compatible".into(),
            ));
        }
        if !is_valid_model_name(&self.model) {
            return Err(AiError::InvalidEndpoint(
                "el modelo contiene caracteres no permitidos".into(),
            ));
        }
        if !(1..=DEFAULT_HTTP_MAX_OUTPUT_TOKENS * 8).contains(&self.max_output_tokens) {
            return Err(AiError::InvalidEndpoint(
                "el máximo de tokens de salida está fuera de rango".into(),
            ));
        }
        let url = Url::parse(self.base_url.trim()).map_err(|_| {
            AiError::InvalidEndpoint("la dirección base del endpoint no es una URL válida".into())
        })?;
        if !url.username().is_empty() || url.password().is_some() {
            return Err(AiError::InvalidEndpoint(
                "la dirección no puede incluir usuario ni contraseña".into(),
            ));
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err(AiError::InvalidEndpoint(
                "la dirección base no puede incluir consulta ni fragmento".into(),
            ));
        }
        let loopback = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        match url.scheme() {
            "https" => Ok(()),
            "http" if loopback => Ok(()),
            "http" => Err(AiError::InvalidEndpoint(
                "HTTP solo se permite para localhost; un endpoint remoto debe usar HTTPS".into(),
            )),
            _ => Err(AiError::InvalidEndpoint(
                "el endpoint debe usar HTTPS".into(),
            )),
        }
    }

    /// URL base sin la barra final, ya validada.
    pub fn normalized_base_url(&self) -> Result<Url, AiError> {
        self.validate()?;
        let mut url = Url::parse(self.base_url.trim()).map_err(|_| {
            AiError::InvalidEndpoint("la dirección base del endpoint no es válida".into())
        })?;
        if url.path() != "/" {
            let path = url.path().trim_end_matches('/').to_owned();
            url.set_path(&path);
        }
        Ok(url)
    }
}

/// Ajustes de la revisión HTTP. Se guardan junto a `AiSettings`, sin claves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ReviewSettings {
    pub backend: ReviewBackend,
    pub endpoints: Vec<HttpEndpoint>,
    pub active_endpoint: Option<String>,
    pub max_files: u32,
    pub concurrency: u8,
}

impl Default for ReviewSettings {
    fn default() -> Self {
        Self {
            backend: ReviewBackend::Cli,
            endpoints: Vec::new(),
            active_endpoint: None,
            max_files: 150,
            concurrency: 3,
        }
    }
}

impl ReviewSettings {
    /// Valida lo que llega por IPC antes de guardarlo. No acepta endpoints HTTP remotos ni
    /// referencias a un endpoint que no exista.
    pub fn validate(&self) -> Result<(), AiError> {
        let mut ids = std::collections::BTreeSet::new();
        for endpoint in &self.endpoints {
            endpoint.validate()?;
            if !ids.insert(endpoint.id.trim()) {
                return Err(AiError::InvalidEndpoint(format!(
                    "el identificador «{}» está repetido",
                    endpoint.id
                )));
            }
        }
        if self.backend != ReviewBackend::Cli {
            let id = self.active_endpoint.as_deref().ok_or_else(|| {
                AiError::InvalidEndpoint("falta elegir el endpoint HTTP activo".into())
            })?;
            let endpoint = self
                .endpoints
                .iter()
                .find(|endpoint| endpoint.id == id)
                .ok_or_else(|| {
                    AiError::InvalidEndpoint(format!("el endpoint activo «{id}» no existe"))
                })?;
            if endpoint.backend != self.backend {
                return Err(AiError::InvalidEndpoint(
                    "el backend activo no coincide con el endpoint".into(),
                ));
            }
        }
        Ok(())
    }

    /// Normaliza lo leído del disco y descarta endpoints inválidos o duplicados.
    pub fn sanitize(&mut self) {
        let mut seen = std::collections::BTreeSet::new();
        self.endpoints.retain_mut(|endpoint| {
            endpoint.id = endpoint.id.trim().to_owned();
            endpoint.label = endpoint.label.trim().to_owned();
            endpoint.base_url = endpoint.base_url.trim().trim_end_matches('/').to_owned();
            endpoint.model = endpoint.model.trim().to_owned();
            endpoint.validate().is_ok() && seen.insert(endpoint.id.clone())
        });
        self.max_files = self.max_files.clamp(1, 500);
        self.concurrency = self.concurrency.clamp(1, 8);
        if self
            .active_endpoint
            .as_deref()
            .is_some_and(|id| !self.endpoints.iter().any(|endpoint| endpoint.id == id))
            || self.endpoints.is_empty() && self.backend != ReviewBackend::Cli
        {
            self.active_endpoint = None;
            self.backend = ReviewBackend::Cli;
        }
    }
}

/// Modelos que se ofrecen en el desplegable de cada proveedor.
///
/// Las listas de Claude y Copilot son alias documentados por el propio CLI. Los modelos de
/// Codex salen de `codex debug models` en tiempo de ejecución y no tienen lista de respaldo
/// aquí: si la consulta falla, el desplegable ofrece el valor por defecto y «Otro…». El
/// usuario puede escribir cualquier otro nombre a mano.
pub fn suggested_models(provider: ProviderId) -> &'static [&'static str] {
    match provider {
        // `claude --help`: «Use an alias for the latest model (e.g. 'fable', 'opus', 'sonnet')».
        ProviderId::Claude => &["sonnet", "opus", "haiku", "fable"],
        // `copilot --help`: `--model <model>` admite `auto`.
        ProviderId::Copilot => &["auto"],
        // Codex obtiene sus modelos de `codex debug models`; no hay lista de respaldo.
        ProviderId::Codex => &[],
    }
}

/// Validación básica del nombre de un modelo: 1–64 caracteres, sin espacios ni controles y **sin
/// empezar por `-`**. Un nombre como `--dangerously-skip-permissions` se colaría como opción del
/// CLI (inyección de flags), así que se rechaza.
pub fn is_valid_model_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty()
        && n.len() <= 64
        && !n.starts_with('-')
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/'))
}

impl AiSettings {
    /// Ruta configurada para un proveedor.
    pub fn binary_for(&self, p: ProviderId) -> Option<&Path> {
        match p {
            ProviderId::Claude => self.claude_binary.as_deref(),
            ProviderId::Codex => self.codex_binary.as_deref(),
            ProviderId::Copilot => self.copilot_binary.as_deref(),
        }
    }

    /// Modelo configurado para un proveedor (`None` = el del CLI).
    pub fn model_for(&self, p: ProviderId) -> Option<&str> {
        match p {
            ProviderId::Claude => self.claude_model.as_deref(),
            ProviderId::Codex => self.codex_model.as_deref(),
            ProviderId::Copilot => self.copilot_model.as_deref(),
        }
    }

    /// Guarda (o borra, con `None`) el modelo de un proveedor.
    pub fn set_model(&mut self, p: ProviderId, model: Option<String>) {
        let slot = match p {
            ProviderId::Claude => &mut self.claude_model,
            ProviderId::Codex => &mut self.codex_model,
            ProviderId::Copilot => &mut self.copilot_model,
        };
        // Se guarda recortado: `" sonnet"` no es el alias que espera el CLI.
        *slot = model.map(|m| m.trim().to_owned()).filter(|m| !m.is_empty());
    }

    /// Descarta los modelos que no pasan la validación (fichero editado a mano, valor antiguo):
    /// un nombre inválido no debe llegar nunca a la línea de argumentos del CLI.
    pub fn sanitize(&mut self) {
        for slot in [
            &mut self.claude_model,
            &mut self.codex_model,
            &mut self.copilot_model,
        ] {
            let keep = slot
                .as_deref()
                .map(str::trim)
                .filter(|m| is_valid_model_name(m))
                .map(str::to_owned);
            *slot = keep;
        }
    }

    /// Carga los ajustes; si el fichero no existe devuelve los valores por defecto.
    pub fn load(path: &Path) -> Result<Self, AiError> {
        match std::fs::read_to_string(path) {
            // Un fichero editado a mano no puede meter opciones en la línea de argumentos.
            Ok(text) => {
                let mut s: Self =
                    serde_json::from_str(&text).map_err(|e| AiError::Io(e.to_string()))?;
                s.sanitize();
                Ok(s)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(AiError::Io(e.to_string())),
        }
    }

    /// Guarda los ajustes creando los directorios que falten.
    pub fn save(&self, path: &Path) -> Result<(), AiError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| AiError::Io(e.to_string()))?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| AiError::Io(e.to_string()))?;
        std::fs::write(path, json).map_err(|e| AiError::Io(e.to_string()))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn el_modelo_se_valida_y_se_guarda_por_proveedor() {
        assert!(is_valid_model_name("sonnet"));
        assert!(is_valid_model_name("gpt-5-codex"));
        assert!(is_valid_model_name("claude-sonnet-4:2025/01"));
        assert!(!is_valid_model_name(""));
        assert!(!is_valid_model_name("sonnet 4"));
        assert!(!is_valid_model_name(&"x".repeat(65)));
        assert!(!is_valid_model_name("sonnet;rm"));

        let mut s = AiSettings::default();
        assert!(s.model_for(ProviderId::Claude).is_none());
        s.set_model(ProviderId::Claude, Some(" sonnet ".into()));
        assert_eq!(
            s.model_for(ProviderId::Claude),
            Some("sonnet"),
            "se guarda recortado"
        );
        s.set_model(ProviderId::Claude, Some("   ".into()));
        assert!(
            s.model_for(ProviderId::Claude).is_none(),
            "solo espacios = sin modelo"
        );
        s.set_model(ProviderId::Codex, Some("o3".into()));
        assert_eq!(s.model_for(ProviderId::Codex), Some("o3"));
        assert!(s.model_for(ProviderId::Claude).is_none());
    }

    #[test]
    fn cada_cli_ofrece_modelos_validos() {
        assert!(suggested_models(ProviderId::Claude).contains(&"sonnet"));
        assert!(suggested_models(ProviderId::Copilot).contains(&"auto"));
        for p in [ProviderId::Claude, ProviderId::Copilot] {
            let models = suggested_models(p);
            assert!(!models.is_empty(), "{p:?} debe ofrecer al menos un modelo");
            for m in models {
                assert!(
                    is_valid_model_name(m),
                    "el modelo {m} de {p:?} no pasa la validación"
                );
            }
        }
        assert!(
            suggested_models(ProviderId::Codex).is_empty(),
            "Codex no tiene lista fija: sus modelos salen de `codex debug models`"
        );
    }

    #[test]
    fn un_endpoint_remoto_solo_admite_https() {
        let mut endpoint = HttpEndpoint {
            id: "nan".into(),
            label: "NaN".into(),
            backend: ReviewBackend::OpenAiCompat,
            base_url: "http://api.nan.builders/v1".into(),
            model: "modelo".into(),
            requires_api_key: true,
            json_mode: JsonMode::Object,
            max_output_tokens: 512,
        };
        assert!(matches!(
            endpoint.validate(),
            Err(AiError::InvalidEndpoint(_))
        ));
        endpoint.base_url = "https://api.nan.builders/v1".into();
        assert!(endpoint.validate().is_ok());
        endpoint.base_url = "http://localhost:11434/v1".into();
        assert!(endpoint.validate().is_ok());
        endpoint.base_url = "http://127.0.0.1:8080/v1".into();
        assert!(endpoint.validate().is_ok());
        endpoint.base_url = "https://user:pass@example.com/v1".into();
        assert!(endpoint.validate().is_err());
        endpoint.base_url = "https://example.com/v1?token=x".into();
        assert!(endpoint.validate().is_err());
    }

    #[test]
    fn los_ajustes_antiguos_siguen_cargando_y_el_endpoint_se_normaliza() {
        let old = r#"{"enabled":true,"provider":"auto","maxContextBytes":100000}"#;
        let settings: AiSettings = serde_json::from_str(old).unwrap();
        assert!(settings.enabled);
        let mut profile = crate::orchestrator::Profile::new(
            "Personal",
            crate::orchestrator::ProfileKind::Personal,
        );
        assert_eq!(profile.review, ReviewSettings::default());
        profile.review.endpoints.push(HttpEndpoint {
            id: "nan".into(),
            label: "NaN".into(),
            backend: ReviewBackend::OpenAiCompat,
            base_url: "https://api.nan.builders/v1/".into(),
            model: "modelo".into(),
            requires_api_key: true,
            json_mode: JsonMode::Object,
            max_output_tokens: 512,
        });
        profile.review.active_endpoint = Some("nan".into());
        profile.review.backend = ReviewBackend::OpenAiCompat;
        profile.review.sanitize();
        assert_eq!(
            profile.review.endpoints[0].base_url,
            "https://api.nan.builders/v1"
        );
        assert_eq!(profile.review.active_endpoint.as_deref(), Some("nan"));
    }

    #[test]
    fn los_review_settings_antiguos_con_topes_siguen_cargando() {
        let old = r#"{
            "maxInputTokensPerCall": 14000,
            "maxTotalInputTokens": 400000,
            "maxFiles": 75,
            "concurrency": 4
        }"#;
        let review: ReviewSettings = serde_json::from_str(old).unwrap();
        assert_eq!(review.max_files, 75);
        assert_eq!(review.concurrency, 4);
    }

    #[test]
    fn los_endpoints_no_se_comparten_entre_perfiles() {
        let mut personal = crate::orchestrator::Profile::new(
            "Personal",
            crate::orchestrator::ProfileKind::Personal,
        );
        let empresa =
            crate::orchestrator::Profile::new("Empresa", crate::orchestrator::ProfileKind::Empresa);
        personal.review = ReviewSettings {
            backend: ReviewBackend::OpenAiCompat,
            ..ReviewSettings::default()
        };
        assert_eq!(personal.review.backend, ReviewBackend::OpenAiCompat);
        assert_eq!(empresa.review.backend, ReviewBackend::Cli);
    }

    fn sample() -> AiSuggestion {
        AiSuggestion {
            id: new_suggestion_id(),
            kind: SuggestionKind::CommitMessage,
            provider: ProviderId::Claude,
            command_summary: "claude -p".into(),
            subject: Some("feat: x".into()),
            body: "cuerpo".into(),
            rationale: None,
            proposed_content: None,
            created_at: now_millis(),
            status: SuggestionStatus::Pending,
            repo_revision: "rev1".into(),
            transparency_note: None,
        }
    }

    #[test]
    fn obsoleta_si_cambia_la_revision() {
        let s = sample();
        assert!(!s.is_stale("rev1"));
        assert!(s.is_stale("rev2"));
    }

    #[test]
    fn with_status_no_toca_el_resto() {
        let s = sample();
        let a = s.with_status(SuggestionStatus::Accepted);
        assert_eq!(a.status, SuggestionStatus::Accepted);
        assert_eq!(a.id, s.id);
        assert_eq!(s.status, SuggestionStatus::Pending);
    }

    #[test]
    fn texto_de_commit() {
        let mut s = sample();
        assert_eq!(s.commit_message_text(), "feat: x\n\ncuerpo");
        s.body.clear();
        assert_eq!(s.commit_message_text(), "feat: x");
        s.subject = None;
        s.body = "solo".into();
        assert_eq!(s.commit_message_text(), "solo");
    }

    #[test]
    fn ids_distintos() {
        assert_ne!(new_suggestion_id(), new_suggestion_id());
    }

    #[test]
    fn politica_de_contexto() {
        let p = AiContextPolicy::new(8);
        assert!(p.validate("12345678").is_ok());
        assert_eq!(
            p.validate("123456789"),
            Err(AiError::ContextTooLarge {
                bytes: 9,
                max_bytes: 8
            })
        );
        assert_eq!(AiContextPolicy::default().max_bytes, 100_000);
        assert_eq!(AiContextPolicy::new(0).max_bytes, 1);
    }

    #[test]
    fn login_command_por_proveedor() {
        assert_eq!(ProviderId::Claude.login_command(), "claude auth login");
        assert_eq!(ProviderId::Codex.login_command(), "codex login");
        assert_eq!(ProviderId::Copilot.login_command(), "copilot login");
        assert_eq!(ProviderId::Claude.login_invocation(), "claude auth login");
        assert_eq!(ProviderId::Codex.login_invocation(), "codex login");
        assert_eq!(ProviderId::Copilot.login_invocation(), "copilot login");
        assert!(!ProviderId::Codex.is_experimental());
        assert!(!ProviderId::Claude.is_experimental());
        // Copilot dejó de ser experimental el 2026-11-14 (GitHub Copilot CLI 1.0.112).
        assert!(!ProviderId::Copilot.is_experimental());
        assert_eq!(
            ProviderId::Copilot.verified_with(),
            Some("GitHub Copilot CLI 1.0.112")
        );
        assert_eq!(ProviderId::Copilot.verified_on(), Some("2026-11-14"));
        // Codex dejó de ser experimental el 2026-11-17 (codex-cli 0.169.0).
        assert_eq!(ProviderId::Codex.verified_with(), Some("codex-cli 0.169.0"));
        assert_eq!(ProviderId::Codex.verified_on(), Some("2026-11-17"));
        assert!(ProviderId::Claude.verified_with().is_some());
        for p in ProviderId::AUTO_ORDER {
            assert_eq!(p.is_experimental(), p.verified_with().is_none());
        }
    }

    #[test]
    fn eleccion_de_proveedor() {
        assert_eq!(ProviderChoice::Auto.provider(), None);
        assert_eq!(ProviderChoice::Codex.provider(), Some(ProviderId::Codex));
    }

    #[test]
    fn errores_se_muestran_sin_prompt() {
        let e = AiError::NotLoggedIn {
            provider: ProviderId::Codex,
            login_command: "codex login".into(),
        };
        assert!(e.to_string().contains("codex login"));
    }

    #[test]
    fn ajustes_ida_y_vuelta_y_defecto() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("ai.json");
        assert_eq!(AiSettings::load(&path).unwrap(), AiSettings::default());
        let s = AiSettings {
            provider: ProviderChoice::Codex,
            max_context_bytes: 2048,
            ..AiSettings::default()
        };
        s.save(&path).unwrap();
        assert_eq!(AiSettings::load(&path).unwrap(), s);
    }
}
