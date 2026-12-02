//! `CliBackend` contra el CLI falso de verdad (`ariadna-ai-fake-cli`).
//!
//! Estos tests viven en `tests/` y no en el módulo del crate a propósito: la ruta del binario falso
//! solo se conoce con `env!("CARGO_BIN_EXE_ariadna-ai-fake-cli")`, que **siempre** existe en un test
//! de integración y **no** cuando solo se compilan las pruebas de la librería (`cargo test --lib`,
//! que es lo que corre la CI). En el módulo se resolvía desde `current_exe()` y en la CI el binario
//! no se había construido: los cuatro tests fallaban en ubuntu.
#![allow(clippy::unwrap_used)]

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;
use tempfile::TempDir;

use ariadna_ai::commands::build_args;
use ariadna_ai::models::{AiError, ProviderId};
use ariadna_ai::{CliBackend, CliProvider, CliProviderConfig, LlmBackend, LlmRequest};

fn fake_cli() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_ariadna-ai-fake-cli"))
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
        schema: None,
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
