//! Backend Anthropic Messages API con SSE y salida estructurada por herramienta.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use super::sse::SseParser;
use super::{parse_json, push_path, EndpointConfig, HttpEndpointClient};
use crate::backend::{LlmBackend, LlmRequest};
use crate::models::{AiError, ReviewBackend};
use crate::secrets::SecretStore;

pub struct AnthropicBackend {
    client: HttpEndpointClient,
    secrets: Arc<dyn SecretStore>,
    profile: String,
}

impl std::fmt::Debug for AnthropicBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnthropicBackend")
            .field("endpoint", &self.client.endpoint().id)
            .finish()
    }
}

impl AnthropicBackend {
    pub fn new(
        config: EndpointConfig,
        secrets: Arc<dyn SecretStore>,
        profile: impl Into<String>,
    ) -> Result<Self, AiError> {
        if config.endpoint.backend != ReviewBackend::Anthropic {
            return Err(AiError::InvalidEndpoint(
                "el endpoint no es de tipo Anthropic".into(),
            ));
        }
        Ok(Self {
            client: HttpEndpointClient::new(config)?,
            secrets,
            profile: profile.into(),
        })
    }

    /// Mensaje mínimo sin streaming para el botón «Probar conexión».
    pub async fn ping(&self) -> Result<(), AiError> {
        let endpoint = self.client.endpoint();
        let key = self.secrets.api_key(&self.profile, &endpoint.id)?;
        let base = endpoint.normalized_base_url()?;
        let url = if base.path().trim_end_matches('/').ends_with("/v1") {
            push_path(&base, "/messages")?
        } else {
            push_path(&base, "/v1/messages")?
        };
        let body = json!({
            "model": endpoint.model,
            "max_tokens": 8,
            "stream": false,
            "messages": [{ "role": "user", "content": "Responde solo: OK" }],
        });
        let response = self
            .client
            .checked(self.client.post_anthropic(url, &key, &body), &key)
            .await?;
        let body = self.client.read_capped(response).await?;
        let value: Value = parse_json(&body)?;
        let has_content = value
            .get("content")
            .and_then(Value::as_array)
            .is_some_and(|content| !content.is_empty());
        if has_content {
            Ok(())
        } else {
            Err(AiError::BadOutput(
                "Anthropic respondió sin contenido al probar la conexión".into(),
            ))
        }
    }
}

#[async_trait]
impl LlmBackend for AnthropicBackend {
    async fn complete_raw(&self, req: LlmRequest) -> Result<String, AiError> {
        let endpoint = self.client.endpoint();
        let key = self.secrets.api_key(&self.profile, &endpoint.id)?;
        let base = endpoint.normalized_base_url()?;
        let url = if base.path().trim_end_matches('/').ends_with("/v1") {
            push_path(&base, "/messages")?
        } else {
            push_path(&base, "/v1/messages")?
        };
        let mut body = json!({
            "model": endpoint.model,
            "max_tokens": endpoint.max_output_tokens,
            "stream": true,
            "messages": [{ "role": "user", "content": req.prompt }],
        });
        if let Some(system) = req.system.as_deref().filter(|s| !s.trim().is_empty()) {
            body["system"] = Value::String(system.to_owned());
        }
        if let Some(schema) = req.schema {
            body["tools"] = json!([{
                "name": "report_file_review",
                "description": "Devuelve el informe estructurado solicitado.",
                "input_schema": schema,
            }]);
            body["tool_choice"] = json!({ "type": "tool", "name": "report_file_review" });
        }
        if let Some(effort) = self.client.effort() {
            body["output_config"] = json!({ "effort": effort.as_str() });
        }
        let response = self
            .client
            .checked(self.client.post_anthropic(url, &key, &body), &key)
            .await?;
        let mut response = response;
        let mut parser = SseParser::new();
        let mut text = String::new();
        let mut tool_json = String::new();
        let mut bytes = 0usize;
        while let Some(chunk) = self.client.next_chunk(&mut response).await? {
            bytes = bytes.saturating_add(chunk.len());
            if bytes > self.client.max_response_bytes() {
                return Err(AiError::BadOutput(
                    "la respuesta de Anthropic supera el tope".into(),
                ));
            }
            let chunk = std::str::from_utf8(&chunk)
                .map_err(|_| AiError::BadOutput("SSE de Anthropic no es UTF-8".into()))?;
            for event in parser.push(chunk) {
                consume(&event.event, &event.data, &mut text, &mut tool_json)?;
            }
        }
        if let Some(event) = parser.finish() {
            consume(&event.event, &event.data, &mut text, &mut tool_json)?;
        }
        if !tool_json.is_empty() {
            let value: Value = parse_json(&tool_json)?;
            Ok(serde_json::to_string(&value).map_err(|_| {
                AiError::BadOutput("no se pudo normalizar el JSON de Anthropic".into())
            })?)
        } else if text.trim().is_empty() {
            Err(AiError::BadOutput(
                "Anthropic terminó sin texto ni herramienta".into(),
            ))
        } else {
            Ok(text)
        }
    }
}

fn consume(
    event: &Option<String>,
    data: &str,
    text: &mut String,
    tool_json: &mut String,
) -> Result<(), AiError> {
    let value: Value = parse_json(data)?;
    if event.as_deref() == Some("error")
        || value.get("type").and_then(Value::as_str) == Some("error")
    {
        return Err(AiError::BadOutput(
            value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("Anthropic devolvió un error en el flujo")
                .to_owned(),
        ));
    }
    let delta = value.get("delta").unwrap_or(&Value::Null);
    match delta.get("type").and_then(Value::as_str) {
        Some("text_delta") => {
            if let Some(part) = delta.get("text").and_then(Value::as_str) {
                text.push_str(part);
            }
        }
        Some("input_json_delta") => {
            if let Some(part) = delta.get("partial_json").and_then(Value::as_str) {
                tool_json.push_str(part);
            }
        }
        Some("thinking_delta") | Some("signature_delta") | Some("citations_delta") => {}
        _ => {}
    }
    Ok(())
}
