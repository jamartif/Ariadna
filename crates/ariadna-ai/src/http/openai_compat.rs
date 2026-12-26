//! Backend OpenAI-compatible (NaN, OpenAI, servidores locales) con SSE.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use super::sse::SseParser;
use super::{parse_json, push_path, EndpointConfig, HttpEndpointClient};
use crate::backend::{LlmBackend, LlmRequest};
use crate::models::{AiError, JsonMode, ReviewBackend};
use crate::secrets::SecretStore;

pub struct OpenAiCompatBackend {
    client: HttpEndpointClient,
    secrets: Arc<dyn SecretStore>,
    profile: String,
}

impl std::fmt::Debug for OpenAiCompatBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiCompatBackend")
            .field("endpoint", &self.client.endpoint().id)
            .finish()
    }
}

impl OpenAiCompatBackend {
    pub fn new(
        config: EndpointConfig,
        secrets: Arc<dyn SecretStore>,
        profile: impl Into<String>,
    ) -> Result<Self, AiError> {
        if config.endpoint.backend != ReviewBackend::OpenAiCompat {
            return Err(AiError::InvalidEndpoint(
                "el endpoint no es OpenAI-compatible".into(),
            ));
        }
        Ok(Self {
            client: HttpEndpointClient::new(config)?,
            secrets,
            profile: profile.into(),
        })
    }

    fn api_key(&self) -> Result<Option<zeroize::Zeroizing<String>>, AiError> {
        let endpoint = self.client.endpoint();
        match self.secrets.api_key(&self.profile, &endpoint.id) {
            Ok(key) => Ok(Some(key)),
            Err(AiError::ApiKeyMissing { .. }) if !endpoint.requires_api_key => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Modelos publicados por el endpoint (`GET /models`). También sirve como «Probar conexión».
    pub async fn models(&self) -> Result<Vec<String>, AiError> {
        let endpoint = self.client.endpoint();
        let key = self.api_key()?;
        let base = endpoint.normalized_base_url()?;
        let url = if base.path().trim_end_matches('/').ends_with("/v1") {
            push_path(&base, "/models")?
        } else {
            push_path(&base, "/v1/models")?
        };
        let request = self.client.get(url, key.as_ref().map(|key| key.as_str()));
        let response = self
            .client
            .checked(request, key.as_ref().map_or("", |key| key.as_str()))
            .await?;
        let body = self.client.read_capped(response).await?;
        #[derive(serde::Deserialize)]
        struct Models {
            data: Vec<Model>,
        }
        #[derive(serde::Deserialize)]
        struct Model {
            id: String,
        }
        let models: Models = parse_json(&body)?;
        Ok(models.data.into_iter().map(|model| model.id).collect())
    }
}

#[async_trait]
impl LlmBackend for OpenAiCompatBackend {
    async fn complete_raw(&self, req: LlmRequest) -> Result<String, AiError> {
        let endpoint = self.client.endpoint();
        let key = self.api_key()?;
        let modes = match (endpoint.json_mode, req.schema.is_some()) {
            (JsonMode::Schema, true) => vec![JsonMode::Schema, JsonMode::Object, JsonMode::None],
            (JsonMode::Schema, false) | (JsonMode::Object, _) => {
                vec![JsonMode::Object, JsonMode::None]
            }
            (JsonMode::None, _) => vec![JsonMode::None],
        };
        let mut last_rejection = None;
        for mode in modes {
            match self
                .request_with_mode(&req, key.as_ref().map(|key| key.as_str()), mode)
                .await
            {
                Ok(text) => return Ok(text),
                Err(error @ AiError::Http { status, .. })
                    if mode != JsonMode::None && matches!(status, 400 | 404 | 422) =>
                {
                    // Hay servidores compatibles que no aceptan `json_schema` o `json_object`.
                    // La escalera termina en texto plano; el pipeline sigue validando cada JSON.
                    last_rejection = Some(error);
                }
                Err(error) => return Err(error),
            }
        }
        Err(last_rejection.unwrap_or_else(|| {
            AiError::BadOutput("el endpoint no aceptó ningún modo de salida".into())
        }))
    }
}

impl OpenAiCompatBackend {
    async fn request_with_mode(
        &self,
        req: &LlmRequest,
        key: Option<&str>,
        mode: JsonMode,
    ) -> Result<String, AiError> {
        let endpoint = self.client.endpoint();
        let base = endpoint.normalized_base_url()?;
        let url = if base
            .path()
            .trim_end_matches('/')
            .ends_with("/chat/completions")
        {
            base.clone()
        } else if base.path().trim_end_matches('/').ends_with("/v1") {
            push_path(&base, "/chat/completions")?
        } else {
            push_path(&base, "/v1/chat/completions")?
        };
        let mut messages = Vec::new();
        if let Some(system) = req.system.as_deref().filter(|s| !s.trim().is_empty()) {
            messages.push(json!({ "role": "system", "content": system }));
        }
        messages.push(json!({ "role": "user", "content": req.prompt }));
        let mut body = json!({
            "model": endpoint.model,
            "messages": messages,
            "stream": true,
            "max_tokens": endpoint.max_output_tokens,
        });
        if let JsonMode::Schema = mode {
            if let Some(schema) = req.schema.as_ref() {
                body["response_format"] = json!({
                    "type": "json_schema",
                    "json_schema": {
                        "name": "review_report",
                        "strict": true,
                        "schema": schema,
                    }
                });
            }
        } else if let JsonMode::Object = mode {
            body["response_format"] = json!({ "type": "json_object" });
        }
        if let Some(effort) = self.client.effort() {
            body["reasoning_effort"] = json!(effort.as_str());
        }
        let mut response = self
            .client
            .checked(self.client.post_json(url, key, &body), key.unwrap_or(""))
            .await?;
        let mut parser = SseParser::new();
        let mut text = String::new();
        let mut bytes = 0usize;
        while let Some(chunk) = self.client.next_chunk(&mut response).await? {
            bytes = bytes.saturating_add(chunk.len());
            if bytes > self.client.max_response_bytes() {
                return Err(AiError::BadOutput(
                    "la respuesta del endpoint supera el tope".into(),
                ));
            }
            let chunk = std::str::from_utf8(&chunk)
                .map_err(|_| AiError::BadOutput("SSE del endpoint no es UTF-8".into()))?;
            for event in parser.push(chunk) {
                consume(&event.data, &mut text)?;
            }
        }
        if let Some(event) = parser.finish() {
            consume(&event.data, &mut text)?;
        }
        if text.trim().is_empty() {
            return Err(AiError::BadOutput(
                "el endpoint terminó sin contenido utilizable".into(),
            ));
        }
        Ok(text)
    }
}

fn consume(data: &str, text: &mut String) -> Result<(), AiError> {
    if data.trim() == "[DONE]" {
        return Ok(());
    }
    let value: Value = parse_json(data)?;
    if let Some(message) = value.pointer("/error/message").and_then(Value::as_str) {
        return Err(AiError::BadOutput(message.to_owned()));
    }
    if let Some(content) = value
        .pointer("/choices/0/delta/content")
        .and_then(Value::as_str)
    {
        text.push_str(content);
    }
    if let Some(content) = value
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
    {
        text.push_str(content);
    }
    Ok(())
}
