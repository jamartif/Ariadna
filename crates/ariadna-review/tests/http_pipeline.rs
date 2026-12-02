//! `ReviewReport` producido con un backend HTTP simulado, comparado con el mismo contrato
//! servido por un backend LLM falso en memoria. Ninguna prueba llama a un proveedor real.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use ariadna_ai::{
    EndpointConfig, HttpEndpoint, JsonMode, LlmBackend, LlmRequest, OpenAiCompatBackend,
    ReviewBackend, SecretStore, SessionSecrets,
};
use ariadna_hosting::{FilePatch, FileStatus, PrFileChange};
use ariadna_review::{
    run, Phase, ReviewComment, ReviewContext, ReviewOptions, ReviewProgress, ReviewReport,
    WalkthroughStatus,
};
use async_trait::async_trait;
use tokio_util::sync::CancellationToken;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

struct SinEventos;

impl ReviewProgress for SinEventos {
    fn phase(&self, _phase: Phase) {}
    fn files_activity(&self, _paths: &[String], _done: usize, _total: usize, _failed: bool) {}
    fn partial_comments(&self, _comments: &[ReviewComment]) {}
    fn tokens(&self, _input: u32, _output: u32) {}
}

struct BackendFijo(String);

#[async_trait]
impl LlmBackend for BackendFijo {
    async fn complete_raw(&self, _req: LlmRequest) -> Result<String, ariadna_ai::AiError> {
        Ok(self.0.clone())
    }
}

fn contexto() -> ReviewContext {
    ReviewContext {
        pr_id: 42,
        source_commit: "abc123".into(),
        iteration_id: Some(3),
        title: "Añade el módulo X".into(),
        description: "Descripción suficientemente larga para una pull request de prueba.".into(),
        work_items: vec![],
        files: vec![FilePatch {
            change: PrFileChange {
                path: "src/lib.rs".into(),
                old_path: None,
                status: FileStatus::Modified,
                additions: Some(1),
                deletions: Some(1),
                binary: false,
            },
            patch: Some("--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-vieja\n+nueva\n".into()),
            omitted: None,
        }],
        policies: vec![],
        builds: vec![],
        statuses: vec![],
        builds_unknown_reason: None,
        statuses_unknown_reason: None,
        merge_conflicts: false,
        locale: "es".into(),
        custom_instructions: None,
        backend_label: "http:prueba".into(),
        options: ReviewOptions::default(),
    }
}

fn respuesta() -> String {
    respuesta_para("src/lib.rs")
}

fn respuesta_para(path: &str) -> String {
    serde_json::json!({
        "schemaVersion": 1,
        "files": [{
            "path": path,
            "walkthrough": "Cambia la implementación.",
            "changeKind": "fix",
            "comments": [{
                "side": "new",
                "startLine": 1,
                "endLine": 1,
                "category": "bug",
                "severity": "major",
                "title": "Problema estable",
                "body": "Detalle del problema.",
                "confidence": 0.9
            }]
        }]
    })
    .to_string()
}

fn contexto_dos_bloques() -> ReviewContext {
    let mut ctx = contexto();
    ctx.files = (0..2)
        .map(|i| FilePatch {
            change: PrFileChange {
                path: format!("src/f{i:02}.rs"),
                old_path: None,
                status: FileStatus::Modified,
                additions: Some(1),
                deletions: Some(1),
                binary: false,
            },
            patch: Some(format!(
                "--- a/src/f{i:02}.rs\n+++ b/src/f{i:02}.rs\n@@ -1 +1 @@\n-vieja\n+{}\n",
                "x".repeat(2_000)
            )),
            omitted: None,
        })
        .collect();
    ctx.options.max_input_tokens_per_call = 2_000;
    ctx
}

fn normalizar(mut report: ReviewReport) -> ReviewReport {
    report.id.clear();
    report.created_at = 0;
    report.stats.duration_ms = 0;
    report
}

#[tokio::test]
async fn el_informe_http_equivale_al_backend_falso() {
    let server = MockServer::start().await;
    let contenido = respuesta();
    let evento = serde_json::json!({
        "choices": [{ "delta": { "content": contenido } }]
    });
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(format!("data: {evento}\n\ndata: [DONE]\n\n")),
        )
        .mount(&server)
        .await;

    let secretos: Arc<dyn SecretStore> = Arc::new(SessionSecrets::new());
    let endpoint = HttpEndpoint {
        id: "test".into(),
        label: "Test".into(),
        backend: ReviewBackend::OpenAiCompat,
        base_url: server.uri(),
        model: "modelo".into(),
        requires_api_key: false,
        json_mode: JsonMode::Schema,
        max_output_tokens: 512,
    };
    let http =
        OpenAiCompatBackend::new(EndpointConfig::new(endpoint), secretos, "personal").unwrap();
    let fijo = BackendFijo(respuesta());
    let cancel = CancellationToken::new();
    let a = run(contexto(), &fijo, &SinEventos, &cancel).await.unwrap();
    let b = run(contexto(), &http, &SinEventos, &cancel).await.unwrap();

    assert_eq!(normalizar(a), normalizar(b));
}

#[tokio::test]
async fn dos_respuestas_invalidas_dejan_el_bloque_failed() {
    let server = MockServer::start().await;
    let evento = serde_json::json!({
        "choices": [{ "delta": { "content": "esto no es JSON" } }]
    });
    let valido = serde_json::json!({
        "choices": [{ "delta": { "content": respuesta_para("src/f01.rs") } }]
    });
    let sintesis = serde_json::json!({
        "choices": [{ "delta": { "content": serde_json::json!({
            "schemaVersion": 1,
            "summary": "La revisión conserva el informe parcial cuando un bloque no se puede validar.",
            "riskLevel": "low",
            "intentMatches": "yes",
            "intentNotes": "El cambio es coherente.",
            "walkthroughGroups": [],
            "missingTests": [],
            "highlights": []
        }).to_string() } }]
    });
    let llamadas = AtomicUsize::new(0);
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(move |request: &wiremock::Request| {
            let n = llamadas.fetch_add(1, Ordering::SeqCst);
            let prompt = String::from_utf8_lossy(&request.body);
            let cuerpo = if prompt.contains("AriadnaReviewSynthesis") {
                &sintesis
            } else if n < 2 {
                &evento
            } else {
                &valido
            };
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(format!("data: {cuerpo}\n\ndata: [DONE]\n\n"))
        })
        .expect(4)
        .mount(&server)
        .await;
    let endpoint = HttpEndpoint {
        id: "test".into(),
        label: "Test".into(),
        backend: ReviewBackend::OpenAiCompat,
        base_url: server.uri(),
        model: "modelo".into(),
        requires_api_key: false,
        json_mode: JsonMode::Object,
        max_output_tokens: 512,
    };
    let backend = OpenAiCompatBackend::new(
        EndpointConfig::new(endpoint),
        Arc::new(SessionSecrets::new()),
        "personal",
    )
    .unwrap();
    let report = run(
        contexto_dos_bloques(),
        &backend,
        &SinEventos,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(report.partial);
    assert_eq!(
        report
            .files
            .iter()
            .filter(|f| f.status == WalkthroughStatus::Failed)
            .count(),
        1
    );
}
