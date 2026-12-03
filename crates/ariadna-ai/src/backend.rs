//! Backend LLM de la revisión de PRs (plan `ai-pr-review-azure-devops.md`, §3.1 y §3.2).
//!
//! Backend por defecto: el CLI configurado (decisión §8.4.1), sin claves nuevas ni
//! dependencias. Este módulo es la frontera que usará `ariadna-review`: texto dentro,
//! texto fuera, sin exponer `AiSuggestion` (la revisión parsea su propio JSON).
//! El prompt viaja **siempre por stdin** (RF-IA1) y el [`Debug`] de [`LlmRequest`]
//! solo muestra tamaños: el contenido no aparece en ningún log.

use std::fmt;
use std::time::Duration;

use async_trait::async_trait;

use crate::models::AiError;
use crate::provider::{AiProvider, CallContext, CliProvider};

/// Timeout de cada llamada de revisión. Es mayor que [`crate::provider::DEFAULT_TIMEOUT`]
/// para el CLI (120 s), que se mantiene para commit, resumen y conflictos.
pub const REVIEW_TIMEOUT: Duration = Duration::from_secs(180);

/// Petición a un backend LLM.
pub struct LlmRequest {
    /// Prompt completo, ya filtrado y redactado por el llamador. Viaja por stdin.
    pub prompt: String,
    /// Instrucciones de sistema. El backend CLI las antepone al prompt (los CLIs no
    /// tienen un flag de system separado); los backends HTTP podrán usar su campo.
    pub system: Option<String>,
    /// Tope de bytes de salida de esta llamada (`None` = el del proveedor).
    pub max_output_bytes: Option<usize>,
    /// JSON Schema de la respuesta estructurada. Los backends HTTP lo envían cuando el
    /// endpoint declara soporte; el CLI lo ignora porque ya recibe la instrucción en el prompt.
    pub schema: Option<serde_json::Value>,
}

impl fmt::Debug for LlmRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Redactado: solo tamaños, nunca el contenido del prompt ni del system.
        f.debug_struct("LlmRequest")
            .field("prompt_bytes", &self.prompt.len())
            .field("system_bytes", &self.system.as_deref().map_or(0, str::len))
            .field("max_output_bytes", &self.max_output_bytes)
            .field(
                "schema_bytes",
                &self.schema.as_ref().map_or(0, |schema| {
                    serde_json::to_vec(schema).map_or(0, |bytes| bytes.len())
                }),
            )
            .finish()
    }
}

/// Un backend LLM: recibe un prompt y devuelve el texto de la respuesta.
#[async_trait]
pub trait LlmBackend: Send + Sync {
    async fn complete_raw(&self, req: LlmRequest) -> Result<String, AiError>;
}

/// Separador entre el system y el prompt del usuario cuando van juntos por stdin.
const SYSTEM_SEPARATOR: &str = "\n\n---\n\n";

/// Backend sobre el CLI configurado (Claude/Codex/Copilot), el de por defecto (§8.4.1).
///
/// Envuelve un [`CliProvider`] y reutiliza todo lo suyo: `build_args`, sesión del CLI,
/// sandbox vacío por llamada, prompt por stdin y [`CallContext`] (perfil y cancelación
/// incluidos, §3.9: cancelar el token del contexto aborta el proceso en vuelo).
#[derive(Debug, Clone)]
pub struct CliBackend {
    provider: CliProvider,
    ctx: CallContext,
}

impl CliBackend {
    /// Crea el backend con un contexto de llamada propio (sin cancelación externa).
    pub fn new(provider: CliProvider) -> Self {
        Self {
            provider,
            ctx: CallContext::new(""),
        }
    }

    /// Crea el backend con el contexto de una revisión concreta: token de cancelación,
    /// directorio de configuración del perfil y tope de contexto.
    pub fn with_context(provider: CliProvider, ctx: CallContext) -> Self {
        Self { provider, ctx }
    }

    pub fn provider(&self) -> &CliProvider {
        &self.provider
    }

    pub fn context(&self) -> &CallContext {
        &self.ctx
    }

    /// Configuración del proveedor con el tope de salida de esta petición, sin mutar la
    /// base (el backend se puede compartir entre bloques de la misma revisión).
    fn provider_for(&self, max_output_bytes: Option<usize>) -> CliProvider {
        let mut cfg = self.provider.config().clone();
        if let Some(n) = max_output_bytes {
            cfg.max_output_bytes = n.max(1);
        }
        cfg.timeout = REVIEW_TIMEOUT;
        CliProvider::new(cfg)
    }
}

#[async_trait]
impl LlmBackend for CliBackend {
    async fn complete_raw(&self, req: LlmRequest) -> Result<String, AiError> {
        let prompt = match req.system.as_deref() {
            Some(s) if !s.trim().is_empty() => format!("{s}{SYSTEM_SEPARATOR}{}", req.prompt),
            _ => req.prompt,
        };
        let provider = self.provider_for(req.max_output_bytes);
        provider.complete_raw(&self.ctx, &prompt).await
    }
}

#[cfg(test)]
mod tests {
    //! Lo que se puede probar **sin** el CLI falso: `Debug` no filtra el prompt. Los tests que
    //! ejecutan `ariadna-ai-fake-cli` viven en `tests/backend.rs`, donde
    //! `env!("CARGO_BIN_EXE_ariadna-ai-fake-cli")` siempre existe (con `cargo test --lib`, que es
    //! lo que corre la CI, el binario no se construye).
    #![allow(clippy::unwrap_used)]

    use super::{LlmRequest, REVIEW_TIMEOUT};
    use crate::models::ProviderId;
    use crate::provider::{CliProvider, CliProviderConfig};
    use crate::CliBackend;

    fn req(prompt: &str, system: Option<&str>) -> LlmRequest {
        LlmRequest {
            prompt: prompt.into(),
            system: system.map(String::from),
            max_output_bytes: None,
            schema: None,
        }
    }

    #[test]
    fn el_debug_de_llm_request_no_revela_el_prompt() {
        let r = req("PROMPT-SECRETO-UNICO", Some("SYSTEM-UNICO"));
        let debug = format!("{r:?}");
        assert!(debug.contains("prompt_bytes"), "{debug}");
        assert!(!debug.contains("PROMPT-SECRETO-UNICO"), "{debug}");
        assert!(!debug.contains("SYSTEM-UNICO"), "{debug}");
    }

    #[test]
    fn las_revisiones_usan_un_timeout_de_180_s() {
        let mut cfg = CliProviderConfig::new(ProviderId::Codex, "/tmp/ariadna-test");
        cfg.timeout = std::time::Duration::from_secs(1);
        let backend = CliBackend::new(CliProvider::new(cfg));
        assert_eq!(backend.provider_for(None).config().timeout, REVIEW_TIMEOUT);
        assert_eq!(REVIEW_TIMEOUT, std::time::Duration::from_secs(180));
    }
}
