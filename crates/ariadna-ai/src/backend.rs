//! Backend LLM de la revisión de PRs (plan `ai-pr-review-azure-devops.md`, §3.1 y §3.2).
//!
//! Backend por defecto: el CLI configurado (decisión §8.4.1), sin claves nuevas ni
//! dependencias. Este módulo es la frontera que usará `ariadna-review`: texto dentro,
//! texto fuera, sin exponer `AiSuggestion` (la revisión parsea su propio JSON).
//! El prompt viaja **siempre por stdin** (RF-IA1) y el [`Debug`] de [`LlmRequest`]
//! solo muestra tamaños: el contenido no aparece en ningún log.

use std::fmt;

use async_trait::async_trait;

use crate::models::AiError;
use crate::provider::{AiProvider, CallContext, CliProvider, CliProviderConfig};

/// Petición a un backend LLM.
pub struct LlmRequest {
    /// Prompt completo, ya filtrado y redactado por el llamador. Viaja por stdin.
    pub prompt: String,
    /// Instrucciones de sistema. El backend CLI las antepone al prompt (los CLIs no
    /// tienen un flag de system separado); los backends HTTP podrán usar su campo.
    pub system: Option<String>,
    /// Tope de bytes de salida de esta llamada (`None` = el del proveedor).
    pub max_output_bytes: Option<usize>,
}

impl fmt::Debug for LlmRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Redactado: solo tamaños, nunca el contenido del prompt ni del system.
        f.debug_struct("LlmRequest")
            .field("prompt_bytes", &self.prompt.len())
            .field("system_bytes", &self.system.as_deref().map_or(0, str::len))
            .field("max_output_bytes", &self.max_output_bytes)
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
        match max_output_bytes {
            Some(n) => {
                let cfg = CliProviderConfig {
                    max_output_bytes: n.max(1),
                    ..self.provider.config().clone()
                };
                CliProvider::new(cfg)
            }
            None => self.provider.clone(),
        }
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
    //! Con el CLI falso (`ariadna-ai-fake-cli`), igual que `tests/cli.rs`, pero dentro
    //! del módulo para probar [`LlmBackend`] sin salir del crate.
    #![allow(clippy::unwrap_used)]

    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::time::Duration;

    use serde_json::Value;
    use tempfile::TempDir;

    use super::{CliBackend, LlmBackend, LlmRequest};
    use crate::commands::build_args;
    use crate::models::{AiError, ProviderId};
    use crate::provider::{CliProvider, CliProviderConfig};

    /// Ruta del CLI falso. `CARGO_BIN_EXE_…` solo se define para los tests de
    /// integración, así que aquí se resuelve desde el ejecutable del test: ambos viven
    /// en `<target>/debug` (el binario lo construye `cargo test -p ariadna-ai` porque
    /// lo usan los tests de `tests/cli.rs`).
    fn fake_cli() -> PathBuf {
        let exe = std::env::current_exe().expect("ruta del ejecutable del test");
        let debug_dir = exe
            .parent()
            .and_then(|p| p.parent())
            .expect("carpeta debug del target");
        debug_dir.join(format!(
            "ariadna-ai-fake-cli{}",
            std::env::consts::EXE_SUFFIX
        ))
    }

    struct Fx {
        _tmp: TempDir,
        dump: PathBuf,
    }

    fn backend(id: ProviderId, behavior: &str, reply: Option<&str>) -> (CliBackend, Fx) {
        let tmp = tempfile::tempdir().unwrap();
        let dump = tmp.path().join("dump.jsonl");
        let mut cfg = CliProviderConfig::new(id, tmp.path().join("ai-sandbox"));
        cfg.configured_binary = Some(fake_cli());
        let mut extra: Vec<(OsString, OsString)> = vec![
            ("FAKE_MODE".into(), id.binary_name().into()),
            ("FAKE_BEHAVIOR".into(), behavior.into()),
            ("FAKE_DUMP".into(), dump.clone().into_os_string()),
        ];
        if let Some(r) = reply {
            extra.push(("FAKE_REPLY".into(), r.into()));
        }
        cfg.extra_env = extra;
        cfg.timeout = Duration::from_secs(20);
        (
            CliBackend::new(CliProvider::new(cfg)),
            Fx { _tmp: tmp, dump },
        )
    }

    fn dumps(fx: &Fx) -> Vec<Value> {
        std::fs::read_to_string(&fx.dump)
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn req(prompt: &str, system: Option<&str>) -> LlmRequest {
        LlmRequest {
            prompt: prompt.into(),
            system: system.map(String::from),
            max_output_bytes: None,
        }
    }

    #[tokio::test]
    async fn una_llamada_devuelve_el_texto() {
        for id in ProviderId::AUTO_ORDER {
            let (b, _fx) = backend(id, "ok", Some("respuesta-unica-de-revision"));
            let out = b
                .complete_raw(req("revisa este bloque", Some("eres un revisor")))
                .await
                .unwrap();
            assert_eq!(out, "respuesta-unica-de-revision", "{id:?}");
        }
    }

    #[tokio::test]
    async fn el_fallo_del_cli_se_propaga_como_ai_error() {
        for id in ProviderId::AUTO_ORDER {
            let (b, _fx) = backend(id, "exit:7", None);
            let err = b.complete_raw(req("prompt", None)).await.unwrap_err();
            assert!(
                matches!(
                    err,
                    AiError::ProviderFailed {
                        exit_code: Some(7),
                        ..
                    }
                ),
                "{id:?}: {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn el_prompt_no_acaba_en_argv() {
        for id in ProviderId::AUTO_ORDER {
            let (b, fx) = backend(id, "ok", None);
            b.complete_raw(req("PROMPT-SECRETO-UNICO", Some("SYSTEM-UNICO")))
                .await
                .unwrap();
            let call = dumps(&fx).last().unwrap().clone();
            let argv: Vec<String> = call["argv"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            // Mismos argumentos que el resto de llamadas: nada del prompt ni del system.
            let expected: Vec<String> = build_args(id)
                .into_iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            assert_eq!(argv, expected, "{id:?}");
            let argv_raw = call["argv"].to_string();
            assert!(
                !argv_raw.contains("PROMPT-SECRETO-UNICO") && !argv_raw.contains("SYSTEM-UNICO"),
                "{id:?}: el prompt o el system acabaron en argv"
            );
            // Y por stdin sí viajan, en el mismo orden (system delante).
            let stdin = call["stdin"].as_str().unwrap();
            assert!(stdin.contains("SYSTEM-UNICO"), "{id:?}: falta el system");
            assert!(
                stdin.contains("PROMPT-SECRETO-UNICO"),
                "{id:?}: falta el prompt"
            );
            assert!(
                stdin.find("SYSTEM-UNICO").unwrap() < stdin.find("PROMPT-SECRETO-UNICO").unwrap(),
                "{id:?}: el system debe ir delante del prompt"
            );
        }
    }

    #[tokio::test]
    async fn el_tope_de_salida_de_la_peticion_se_aplica() {
        let (b, _fx) = backend(ProviderId::Claude, "ok", Some(&"x".repeat(2_000)));
        // Sin tope propio pasa (el del proveedor es de 1 MiB)...
        b.complete_raw(req("prompt", None)).await.unwrap();
        // ...y con un tope menor que la salida, la llamada falla sin soltar el texto.
        let mut r = req("prompt", None);
        r.max_output_bytes = Some(64);
        let err = b.complete_raw(r).await.unwrap_err();
        assert!(matches!(err, AiError::BadOutput(_)), "{err:?}");
    }

    #[test]
    fn el_debug_de_llm_request_no_revela_el_prompt() {
        let r = req("PROMPT-SECRETO-UNICO", Some("SYSTEM-UNICO"));
        let debug = format!("{r:?}");
        assert!(debug.contains("prompt_bytes"), "{debug}");
        assert!(!debug.contains("PROMPT-SECRETO-UNICO"), "{debug}");
        assert!(!debug.contains("SYSTEM-UNICO"), "{debug}");
    }
}
