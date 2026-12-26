//! Clientes HTTP de los modelos: Anthropic Messages y OpenAI-compatible.

pub mod anthropic;
pub mod openai_compat;
pub mod sse;

use std::fmt;
use std::sync::Once;
use std::time::Duration;

use reqwest::{Client, Response, StatusCode};
use serde::de::DeserializeOwned;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::models::{AiError, HttpEndpoint, ReasoningEffort};

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
const ERROR_BODY_CAP: usize = 64 * 1024;
static TLS_PROVIDER: Once = Once::new();

#[derive(Debug, Clone)]
pub struct EndpointConfig {
    pub endpoint: HttpEndpoint,
    pub timeout: Duration,
    pub max_response_bytes: usize,
    pub cancel: Option<CancellationToken>,
    pub effort: Option<ReasoningEffort>,
}

impl EndpointConfig {
    pub fn new(endpoint: HttpEndpoint) -> Self {
        Self {
            endpoint,
            timeout: DEFAULT_TIMEOUT,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
            cancel: None,
            effort: None,
        }
    }

    /// La cancelación corta la petición HTTP y cualquier lectura SSE en vuelo.
    pub fn with_cancel(mut self, cancel: CancellationToken) -> Self {
        self.cancel = Some(cancel);
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout.max(Duration::from_millis(1));
        self
    }

    pub fn with_effort(mut self, effort: Option<ReasoningEffort>) -> Self {
        self.effort = effort;
        self
    }
}

pub(crate) struct HttpEndpointClient {
    client: Client,
    config: EndpointConfig,
}

impl fmt::Debug for HttpEndpointClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpEndpointClient")
            .field("endpoint_id", &self.config.endpoint.id)
            .field("backend", &self.config.endpoint.backend)
            .finish()
    }
}

impl HttpEndpointClient {
    pub fn new(config: EndpointConfig) -> Result<Self, AiError> {
        TLS_PROVIDER.call_once(|| {
            let _ = rustls::crypto::ring::default_provider().install_default();
        });
        let base = config.endpoint.normalized_base_url()?;
        let request_origin = origin(&base)?;
        let expected = request_origin.clone();
        let redirect = reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= 3 {
                return attempt.error("demasiadas redirecciones");
            }
            match origin(attempt.url()) {
                Ok(candidate) if candidate == expected => attempt.follow(),
                _ => attempt.stop(),
            }
        });
        let client = Client::builder()
            .timeout(config.timeout)
            .connect_timeout(Duration::from_secs(10))
            .redirect(redirect)
            .user_agent(concat!("Ariadna/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| AiError::InvalidEndpoint("no se pudo preparar el cliente HTTP".into()))?;
        Ok(Self { client, config })
    }

    pub fn endpoint(&self) -> &HttpEndpoint {
        &self.config.endpoint
    }

    pub fn max_response_bytes(&self) -> usize {
        self.config.max_response_bytes
    }

    pub fn effort(&self) -> Option<ReasoningEffort> {
        self.config.effort
    }

    pub fn post_json(
        &self,
        url: Url,
        api_key: Option<&str>,
        body: &serde_json::Value,
    ) -> reqwest::RequestBuilder {
        let request = self
            .client
            .post(url)
            .header("content-type", "application/json");
        let request = match api_key {
            Some(api_key) => request.header("authorization", bearer(api_key)),
            None => request,
        };
        request.json(body)
    }

    pub fn post_anthropic(
        &self,
        url: Url,
        api_key: &str,
        body: &serde_json::Value,
    ) -> reqwest::RequestBuilder {
        self.client
            .post(url)
            .header("x-api-key", api_key)
            .header("anthropic-version", "2023-06-01")
            .header("content-type", "application/json")
            .json(body)
    }

    pub fn get(&self, url: Url, api_key: Option<&str>) -> reqwest::RequestBuilder {
        let request = self.client.get(url);
        match api_key {
            Some(api_key) => request.header("authorization", bearer(api_key)),
            None => request,
        }
    }

    pub async fn checked(
        &self,
        request: reqwest::RequestBuilder,
        api_key: &str,
    ) -> Result<Response, AiError> {
        let sent = match self.config.cancel.as_ref() {
            Some(cancel) => tokio::select! {
                response = request.send() => response,
                _ = cancel.cancelled() => return Err(AiError::Cancelled),
            },
            None => request.send().await,
        };
        let response = sent.map_err(|error| {
            if error.is_timeout() {
                AiError::Http {
                    status: 0,
                    detail: "la petición agotó el tiempo de espera".into(),
                }
            } else {
                AiError::Http {
                    status: 0,
                    detail: "no se pudo conectar con el endpoint".into(),
                }
            }
        })?;
        if response.status().is_success() {
            return Ok(response);
        }
        let status = response.status();
        let mut response = response;
        let body = self.read_error_body(&mut response).await;
        Err(AiError::Http {
            status: status.as_u16(),
            detail: classify_http_error(
                status,
                &body,
                self.config.endpoint.backend.display_name(),
                api_key,
            ),
        })
    }

    pub async fn read_capped(&self, mut response: Response) -> Result<String, AiError> {
        let mut bytes = Vec::new();
        while let Some(chunk) = self.next_chunk(&mut response).await? {
            if bytes.len().saturating_add(chunk.len()) > self.config.max_response_bytes {
                return Err(AiError::BadOutput(
                    "la respuesta del endpoint supera el tope".into(),
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        String::from_utf8(bytes)
            .map_err(|_| AiError::BadOutput("la respuesta del endpoint no es UTF-8".into()))
    }

    async fn read_error_body(&self, response: &mut Response) -> String {
        let mut bytes = Vec::new();
        while bytes.len() < ERROR_BODY_CAP {
            match self.next_chunk(response).await {
                Ok(Some(chunk)) => bytes.extend_from_slice(&chunk),
                Ok(None) | Err(_) => break,
            }
        }
        bytes.truncate(ERROR_BODY_CAP);
        String::from_utf8_lossy(&bytes).into_owned()
    }

    pub async fn next_chunk(&self, response: &mut Response) -> Result<Option<Vec<u8>>, AiError> {
        let result = match self.config.cancel.as_ref() {
            Some(cancel) => tokio::select! {
                chunk = response.chunk() => chunk,
                _ = cancel.cancelled() => return Err(AiError::Cancelled),
            },
            None => response.chunk().await,
        };
        result
            .map(|chunk| chunk.map(|bytes| bytes.to_vec()))
            .map_err(|_| AiError::Http {
                status: 0,
                detail: "se interrumpió la respuesta del endpoint".into(),
            })
    }
}

fn origin(url: &Url) -> Result<(String, String, u16), AiError> {
    let host = url
        .host_str()
        .ok_or_else(|| AiError::InvalidEndpoint("la URL no tiene host".into()))?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| AiError::InvalidEndpoint("la URL no tiene puerto".into()))?;
    Ok((url.scheme().to_owned(), host.to_ascii_lowercase(), port))
}

fn bearer(key: &str) -> String {
    format!("Bearer {key}")
}

fn classify_http_error(status: StatusCode, body: &str, backend: &str, api_key: &str) -> String {
    let body = if api_key.is_empty() {
        body.to_owned()
    } else {
        body.replace(api_key, "[REDACTED]")
    };
    let body = body.chars().take(ERROR_BODY_CAP).collect::<String>();
    let summary = body
        .split_whitespace()
        .take(40)
        .collect::<Vec<_>>()
        .join(" ");
    match status.as_u16() {
        401 | 403 => format!("el endpoint rechazó la clave de API de {backend}"),
        404 => "el endpoint o el modelo no existe".into(),
        429 => "el endpoint ha limitado las peticiones".into(),
        _ if summary.is_empty() => format!("respuesta de {backend}"),
        _ => format!("{backend}: {summary}"),
    }
}

pub(crate) fn parse_json<T: DeserializeOwned>(text: &str) -> Result<T, AiError> {
    serde_json::from_str(text)
        .map_err(|_| AiError::BadOutput("la respuesta del endpoint no es JSON válido".into()))
}

pub(crate) fn push_path(base: &Url, path: &str) -> Result<Url, AiError> {
    let mut url = base.clone();
    let current = url.path().trim_end_matches('/');
    url.set_path(&format!("{current}{path}"));
    Ok(url)
}
