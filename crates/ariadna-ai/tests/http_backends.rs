//! Backends HTTP contra un servidor simulado. Ninguna prueba sale de localhost.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use ariadna_ai::{
    AiError, AnthropicBackend, EndpointConfig, HttpEndpoint, JsonMode, LlmBackend, LlmRequest,
    OpenAiCompatBackend, ReasoningEffort, ReviewBackend, SecretStore, SessionSecrets,
};
use serde_json::json;
use tokio_util::sync::CancellationToken;
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "sk-prueba-no-real";

fn request() -> LlmRequest {
    LlmRequest {
        prompt: "revisa este bloque".into(),
        system: Some("responde JSON".into()),
        max_output_bytes: None,
        schema: Some(json!({
            "type": "object",
            "properties": { "summary": { "type": "string" } },
            "required": ["summary"]
        })),
    }
}

fn endpoint(server: &MockServer, backend: ReviewBackend) -> HttpEndpoint {
    HttpEndpoint {
        id: "wiremock".into(),
        label: "Wiremock".into(),
        backend,
        base_url: server.uri(),
        model: "modelo-de-prueba".into(),
        requires_api_key: true,
        json_mode: JsonMode::Schema,
        max_output_tokens: 512,
    }
}

fn secrets() -> Arc<dyn SecretStore> {
    let store = SessionSecrets::new();
    store.set_api_key("personal", "wiremock", KEY).unwrap();
    Arc::new(store)
}

struct KeyringCaido;

impl SecretStore for KeyringCaido {
    fn set_api_key(&self, _profile: &str, _endpoint_id: &str, _key: &str) -> Result<(), AiError> {
        Err(AiError::KeyringUnavailable {
            detail: "bloqueado".into(),
        })
    }
    fn api_key(
        &self,
        _profile: &str,
        _endpoint_id: &str,
    ) -> Result<zeroize::Zeroizing<String>, AiError> {
        Err(AiError::KeyringUnavailable {
            detail: "bloqueado".into(),
        })
    }
    fn delete_api_key(&self, _profile: &str, _endpoint_id: &str) -> Result<(), AiError> {
        Err(AiError::KeyringUnavailable {
            detail: "bloqueado".into(),
        })
    }
}

#[tokio::test]
async fn anthropic_lee_sse_de_herramienta_y_envia_la_clave_en_su_cabecera() {
    let server = MockServer::start().await;
    let body = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"summary\\\":\\\"ok\\\"}\"}}\n\n",
        "event: message_stop\n",
        "data: {\"type\":\"message_stop\"}\n\n"
    );
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header("x-api-key", KEY))
        .and(header("anthropic-version", "2023-06-01"))
        .and(body_partial_json(json!({
            "model": "modelo-de-prueba",
            "stream": true,
            "max_tokens": 512
        })))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(body),
        )
        .expect(1)
        .mount(&server)
        .await;

    let backend = AnthropicBackend::new(
        EndpointConfig::new(endpoint(&server, ReviewBackend::Anthropic)),
        secrets(),
        "personal",
    )
    .unwrap();
    let answer = backend.complete_raw(request()).await.unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&answer).unwrap()["summary"],
        "ok"
    );
}

#[tokio::test]
async fn anthropic_prueba_la_conexion_con_un_mensaje_minimo() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header("x-api-key", KEY))
        .and(body_partial_json(json!({
            "stream": false,
            "max_tokens": 8
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "content": [{ "type": "text", "text": "OK" }]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let backend = AnthropicBackend::new(
        EndpointConfig::new(endpoint(&server, ReviewBackend::Anthropic)),
        secrets(),
        "personal",
    )
    .unwrap();
    backend.ping().await.unwrap();
}

#[tokio::test]
async fn openai_compatible_une_deltas_y_pide_json_schema() {
    let server = MockServer::start().await;
    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"{\\\"summary\\\":\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"\\\"ok\\\"}\"}}]}\n\n",
        "data: [DONE]\n\n"
    );
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("authorization", format!("Bearer {KEY}").as_str()))
        .and(body_partial_json(json!({
            "model": "modelo-de-prueba",
            "stream": true,
            "response_format": { "type": "json_schema" }
        })))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(body),
        )
        .expect(1)
        .mount(&server)
        .await;

    let backend = OpenAiCompatBackend::new(
        EndpointConfig::new(endpoint(&server, ReviewBackend::OpenAiCompat)),
        secrets(),
        "personal",
    )
    .unwrap();
    let answer = backend.complete_raw(request()).await.unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&answer).unwrap()["summary"],
        "ok"
    );
}

#[tokio::test]
async fn sin_clave_no_llama_al_servidor() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string("data: [DONE]\n\n"))
        .expect(0)
        .mount(&server)
        .await;
    let backend = OpenAiCompatBackend::new(
        EndpointConfig::new(endpoint(&server, ReviewBackend::OpenAiCompat)),
        Arc::new(SessionSecrets::new()),
        "personal",
    )
    .unwrap();
    let error = backend.complete_raw(request()).await.unwrap_err();
    assert!(matches!(error, ariadna_ai::AiError::ApiKeyMissing { .. }));
    assert!(!error.to_string().contains(KEY));
}

#[tokio::test]
async fn un_llavero_no_disponible_conserva_su_error() {
    let server = MockServer::start().await;
    let backend = OpenAiCompatBackend::new(
        EndpointConfig::new(endpoint(&server, ReviewBackend::OpenAiCompat)),
        Arc::new(KeyringCaido),
        "personal",
    )
    .unwrap();
    assert!(matches!(
        backend.complete_raw(request()).await.unwrap_err(),
        AiError::KeyringUnavailable { .. }
    ));
}

#[tokio::test]
async fn un_401_redacta_la_clave_que_el_servidor_repitiese() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401).set_body_string(format!("invalid {KEY}")))
        .mount(&server)
        .await;
    let backend = OpenAiCompatBackend::new(
        EndpointConfig::new(endpoint(&server, ReviewBackend::OpenAiCompat)),
        secrets(),
        "personal",
    )
    .unwrap();
    let error = backend.complete_raw(request()).await.unwrap_err();
    assert!(matches!(
        error,
        ariadna_ai::AiError::Http { status: 401, .. }
    ));
    assert!(!error.to_string().contains(KEY));
}

#[tokio::test]
async fn un_endpoint_local_puede_listar_modelos_sin_clave() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{"id": "llama-local"}, {"id": "qwen-local"}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let mut endpoint = endpoint(&server, ReviewBackend::OpenAiCompat);
    endpoint.requires_api_key = false;
    let backend = OpenAiCompatBackend::new(
        EndpointConfig::new(endpoint),
        Arc::new(SessionSecrets::new()),
        "personal",
    )
    .unwrap();
    assert_eq!(
        backend.models().await.unwrap(),
        vec!["llama-local".to_owned(), "qwen-local".to_owned()]
    );
}

#[tokio::test]
async fn cancelar_corta_la_peticion_http_en_vuelo() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string("data: {\"choices\":[{\"delta\":{\"content\":\"tarde\"}}]}\n\n")
                .set_delay(std::time::Duration::from_secs(2)),
        )
        .mount(&server)
        .await;
    let cancel = CancellationToken::new();
    let config = EndpointConfig::new(endpoint(&server, ReviewBackend::OpenAiCompat))
        .with_cancel(cancel.clone());
    let backend = OpenAiCompatBackend::new(config, secrets(), "personal").unwrap();
    let tarea = tokio::spawn(async move { backend.complete_raw(request()).await });
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    cancel.cancel();
    let error = tarea.await.unwrap().unwrap_err();
    assert!(matches!(error, ariadna_ai::AiError::Cancelled));
}

#[tokio::test]
async fn el_esfuerzo_alto_se_envia_en_anthropic_y_openai_compatible() {
    let anthropic_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(concat!(
                    "event: content_block_delta\n",
                    "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"ok\"}}\n\n",
                    "event: message_stop\n",
                    "data: {\"type\":\"message_stop\"}\n\n"
                )),
        )
        .expect(1)
        .mount(&anthropic_server)
        .await;
    let anthropic = AnthropicBackend::new(
        EndpointConfig::new(endpoint(&anthropic_server, ReviewBackend::Anthropic))
            .with_effort(Some(ReasoningEffort::High)),
        secrets(),
        "personal",
    )
    .unwrap();
    anthropic.complete_raw(request()).await.unwrap();
    let requests = anthropic_server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(body["output_config"]["effort"], "high");

    let openai_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(concat!(
                    "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n",
                    "data: [DONE]\n\n"
                )),
        )
        .expect(1)
        .mount(&openai_server)
        .await;
    let openai = OpenAiCompatBackend::new(
        EndpointConfig::new(endpoint(&openai_server, ReviewBackend::OpenAiCompat))
            .with_effort(Some(ReasoningEffort::High)),
        secrets(),
        "personal",
    )
    .unwrap();
    openai.complete_raw(request()).await.unwrap();
    let requests = openai_server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(body["reasoning_effort"], "high");
}

#[tokio::test]
async fn sin_esfuerzo_no_se_envia_ninguna_clave_de_esfuerzo() {
    let anthropic_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(concat!(
                    "event: content_block_delta\n",
                    "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"ok\"}}\n\n",
                    "event: message_stop\n",
                    "data: {\"type\":\"message_stop\"}\n\n"
                )),
        )
        .expect(1)
        .mount(&anthropic_server)
        .await;
    let anthropic = AnthropicBackend::new(
        EndpointConfig::new(endpoint(&anthropic_server, ReviewBackend::Anthropic)),
        secrets(),
        "personal",
    )
    .unwrap();
    anthropic.complete_raw(request()).await.unwrap();
    let requests = anthropic_server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert!(body.get("output_config").is_none());

    let openai_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(concat!(
                    "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n",
                    "data: [DONE]\n\n"
                )),
        )
        .expect(1)
        .mount(&openai_server)
        .await;
    let openai = OpenAiCompatBackend::new(
        EndpointConfig::new(endpoint(&openai_server, ReviewBackend::OpenAiCompat)),
        secrets(),
        "personal",
    )
    .unwrap();
    openai.complete_raw(request()).await.unwrap();
    let requests = openai_server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert!(body.get("reasoning_effort").is_none());
}

#[tokio::test]
async fn si_el_servidor_rechaza_json_schema_cae_a_json_object() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_partial_json(json!({
            "response_format": { "type": "json_schema" }
        })))
        .respond_with(ResponseTemplate::new(400).set_body_string("json_schema no soportado"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_partial_json(json!({
            "response_format": { "type": "json_object" }
        })))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(concat!(
                    "data: {\"choices\":[{\"delta\":{\"content\":\"{\\\"summary\\\":\\\"ok\\\"}\"}}]}\n\n",
                    "data: [DONE]\n\n"
                )),
        )
        .expect(1)
        .mount(&server)
        .await;

    let backend = OpenAiCompatBackend::new(
        EndpointConfig::new(endpoint(&server, ReviewBackend::OpenAiCompat)),
        secrets(),
        "personal",
    )
    .unwrap();
    let answer = backend.complete_raw(request()).await.unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&answer).unwrap()["summary"],
        "ok"
    );
}
