//! Azure DevOps (`dev.azure.com`, `{org}.visualstudio.com` y SSH → HTTPS).
//!
//! **NO VERIFICADO con servidor real**: los endpoints, cuerpos y formas de respuesta salen de la
//! documentación de Azure DevOps Services REST 7.1 (`docs/pull-requests.md`). Las pruebas
//! usan un servidor simulado con JSON de ejemplo reconstruido de esa documentación.

use std::sync::Arc;

use async_trait::async_trait;
use reqwest::Method;
use serde::Deserialize;
use serde_json::{json, Value};
use similar::{ChangeTag, TextDiff};
use url::Url;

use crate::auth::{CredentialSource, Scrubber};
use crate::error::{HostingError, HostingResult};
use crate::http::{error_message, retry_after, Http, Op, Reply};
use crate::model::*;
use crate::provider::{
    build_url, check_branch, first_line, safe_path, short_branch, ProviderSettings,
    PullRequestProvider,
};
use crate::remote::{Provider, RemoteInfo};

const API: &str = "7.1";
const API_PREVIEW: &str = "7.1-preview.1";
/// Archivos que se comparan como máximo en `diff` (valor por defecto histórico) y tamaño
/// máximo de cada uno.
const MAX_DIFF_FILES: usize = 100;
const MAX_FILE_BYTES: usize = 1024 * 1024;
/// Máximo de ids por llamada a `_apis/wit/workitems` (límite documentado de la API REST).
const MAX_WORK_ITEM_IDS: usize = 200;
/// Campos que se piden de cada work item (la descripción y los criterios llegan en HTML y se
/// convierten a texto plano en [`html_to_text`]).
const WORK_ITEM_FIELDS: &str = "System.Title,System.WorkItemType,System.State,System.Description,Microsoft.VSTS.Common.AcceptanceCriteria";

/// Topes del cálculo de diff de una PR. El valor por defecto mantiene el comportamiento
/// histórico ([`MAX_DIFF_FILES`]); la revisión con IA pide topes propios (plan
/// `ai-pr-review-azure-devops`, F1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffLimits {
    /// Número máximo de archivos que se comparan; el resto entra en el resultado como
    /// `omitted`. `0` omite todos.
    pub max_files: usize,
}

impl Default for DiffLimits {
    fn default() -> Self {
        Self {
            max_files: MAX_DIFF_FILES,
        }
    }
}

pub struct AzureDevOps {
    http: Http,
    creds: Arc<dyn CredentialSource>,
    /// Página web del repo (para pedir la credencial).
    cred_url: String,
    /// `https://dev.azure.com/{org}`.
    base: Url,
    project: String,
    repo: String,
    web_repo: String,
}

// --- JSON de la API (solo lo que se usa; todo opcional) --------------------------------------

#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
struct AzIdentity {
    id: Option<String>,
    display_name: Option<String>,
    unique_name: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzReviewer {
    id: Option<String>,
    display_name: Option<String>,
    unique_name: Option<String>,
    vote: Option<i32>,
    is_required: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzProject {
    id: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzRepo {
    project: Option<AzProject>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzCommitRef {
    commit_id: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzPr {
    pull_request_id: u64,
    title: Option<String>,
    description: Option<String>,
    status: Option<String>,
    is_draft: Option<bool>,
    created_by: Option<AzIdentity>,
    creation_date: Option<String>,
    closed_date: Option<String>,
    source_ref_name: Option<String>,
    target_ref_name: Option<String>,
    reviewers: Vec<AzReviewer>,
    merge_status: Option<String>,
    repository: Option<AzRepo>,
    last_merge_source_commit: Option<AzCommitRef>,
    last_merge_target_commit: Option<AzCommitRef>,
    auto_complete_set_by: Option<AzIdentity>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzList<T> {
    value: Vec<T>,
    continuation_token: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzConnection {
    authenticated_user: Option<AzConnUser>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzConnUser {
    id: Option<String>,
    provider_display_name: Option<String>,
    custom_display_name: Option<String>,
    properties: Option<Value>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzIteration {
    id: u64,
    source_ref_commit: Option<AzCommitRef>,
    common_ref_commit: Option<AzCommitRef>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzChanges {
    change_entries: Vec<AzChange>,
    next_skip: u32,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzChange {
    change_type: Option<String>,
    item: Option<AzItem>,
    original_path: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzItem {
    path: Option<String>,
    is_folder: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzCommit {
    commit_id: Option<String>,
    comment: Option<String>,
    author: Option<AzCommitAuthor>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AzCommitAuthor {
    name: Option<String>,
    date: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzPolicyEval {
    status: Option<String>,
    configuration: Option<AzPolicyConfig>,
    /// Contexto de la evaluación: trae el `buildId` en las políticas de build.
    context: Option<AzPolicyContext>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzPolicyContext {
    build_id: Option<u64>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzPolicyConfig {
    is_blocking: Option<bool>,
    #[serde(rename = "type")]
    kind: Option<AzPolicyType>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzPolicyType {
    /// Identificador del tipo de política (GUID en Azure DevOps Services).
    id: Option<String>,
    display_name: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzBuild {
    id: u64,
    status: Option<String>,
    result: Option<String>,
    definition: Option<AzBuildDefinition>,
    #[serde(rename = "_links")]
    links: Option<AzLinks>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzBuildDefinition {
    id: Option<u64>,
    name: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AzLinks {
    web: Option<AzLink>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AzLink {
    href: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzTimeline {
    records: Vec<AzTimelineRecord>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzTimelineRecord {
    name: Option<String>,
    result: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzPrStatus {
    state: Option<String>,
    context: Option<AzStatusContext>,
    target_url: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzStatusContext {
    name: Option<String>,
    genre: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzWorkItem {
    id: Option<Value>,
    url: Option<String>,
}

/// Entrada de `_apis/wit/workitems?ids=…&fields=…` (los nombres de los campos llevan puntos,
/// así que se leen de un `Value`).
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzWorkItemDetail {
    id: Option<u64>,
    fields: Option<Value>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzThread {
    id: u64,
    status: Option<String>,
    thread_context: Option<AzThreadContext>,
    comments: Vec<AzComment>,
    is_deleted: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzThreadContext {
    file_path: Option<String>,
    right_file_start: Option<AzPos>,
    left_file_start: Option<AzPos>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzPos {
    line: u32,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AzComment {
    id: u64,
    author: Option<AzIdentity>,
    content: Option<String>,
    published_date: Option<String>,
    comment_type: Option<String>,
    is_deleted: Option<bool>,
}

// --- conversión ------------------------------------------------------------------------------

fn user(i: &AzIdentity) -> PrUser {
    let login = i.unique_name.clone().unwrap_or_default();
    PrUser {
        id: i.id.clone().unwrap_or_default(),
        display_name: i
            .display_name
            .clone()
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| login.clone()),
        login,
    }
}

fn vote_from(n: i32) -> Vote {
    match n {
        10.. => Vote::Approve,
        5..=9 => Vote::ApproveWithSuggestions,
        -9..=-5 => Vote::WaitForAuthor,
        i32::MIN..=-10 => Vote::Reject,
        _ => Vote::NoVote,
    }
}

fn vote_value(v: Vote) -> HostingResult<i32> {
    Ok(match v {
        Vote::Approve => 10,
        Vote::ApproveWithSuggestions => 5,
        Vote::NoVote => 0,
        Vote::WaitForAuthor => -5,
        Vote::Reject => -10,
        Vote::Comment => {
            return Err(HostingError::invalid(
                "Azure DevOps no tiene un voto «solo comentar»: deja un comentario en la PR.",
            ))
        }
    })
}

fn strategy_name(s: MergeStrategy) -> &'static str {
    match s {
        MergeStrategy::Merge => "noFastForward",
        MergeStrategy::Squash => "squash",
        MergeStrategy::Rebase => "rebase",
        MergeStrategy::RebaseMerge => "rebaseMerge",
    }
}

fn summary(pr: &AzPr, web_repo: &str) -> PullRequestSummary {
    let state = match pr.status.as_deref() {
        Some("completed") => PrState::Completed,
        Some("abandoned") => PrState::Abandoned,
        _ => PrState::Active,
    };
    let merge_status = match pr.merge_status.as_deref() {
        Some("succeeded") => MergeStatus::Clean,
        Some("conflicts") => MergeStatus::Conflicts,
        _ => MergeStatus::Unknown,
    };
    PullRequestSummary {
        id: pr.pull_request_id,
        title: pr.title.clone().unwrap_or_default(),
        author: pr.created_by.as_ref().map(user).unwrap_or_else(|| PrUser {
            id: String::new(),
            display_name: String::new(),
            login: String::new(),
        }),
        source_branch: short_branch(pr.source_ref_name.as_deref().unwrap_or("")),
        target_branch: short_branch(pr.target_ref_name.as_deref().unwrap_or("")),
        state,
        is_draft: pr.is_draft.unwrap_or(false),
        created_at: pr.creation_date.clone().unwrap_or_default(),
        updated_at: pr.closed_date.clone(),
        reviewers: pr
            .reviewers
            .iter()
            .map(|r| Reviewer {
                user: user(&AzIdentity {
                    id: r.id.clone(),
                    display_name: r.display_name.clone(),
                    unique_name: r.unique_name.clone(),
                }),
                vote: vote_from(r.vote.unwrap_or(0)),
                required: r.is_required.unwrap_or(false),
            })
            .collect(),
        checks: None,
        merge_status,
        web_url: format!("{web_repo}/pullrequest/{}", pr.pull_request_id),
    }
}

fn file_status(change_type: &str) -> FileStatus {
    let t = change_type.to_ascii_lowercase();
    if t.contains("rename") {
        FileStatus::Renamed
    } else if t.contains("add") {
        FileStatus::Added
    } else if t.contains("delete") {
        FileStatus::Deleted
    } else if t.contains("edit") {
        FileStatus::Modified
    } else {
        FileStatus::Other
    }
}

fn change_of(c: &AzChange) -> Option<PrFileChange> {
    let item = c.item.as_ref()?;
    if item.is_folder.unwrap_or(false) {
        return None;
    }
    let path = safe_path(item.path.as_deref()?)?;
    let status = file_status(c.change_type.as_deref().unwrap_or(""));
    let old_path = c
        .original_path
        .as_deref()
        .and_then(safe_path)
        .filter(|o| *o != path);
    Some(PrFileChange {
        path,
        old_path,
        status,
        additions: None,
        deletions: None,
        binary: false,
    })
}

fn thread_of(t: &AzThread) -> Option<ReviewThread> {
    if t.is_deleted.unwrap_or(false) {
        return None;
    }
    let comments: Vec<ThreadComment> = t
        .comments
        .iter()
        .filter(|c| {
            !c.is_deleted.unwrap_or(false)
                && !c
                    .comment_type
                    .as_deref()
                    .is_some_and(|k| k.eq_ignore_ascii_case("system"))
        })
        .map(|c| ThreadComment {
            id: c.id.to_string(),
            author: c.author.as_ref().map(user).unwrap_or_else(|| PrUser {
                id: String::new(),
                display_name: String::new(),
                login: String::new(),
            }),
            body: c.content.clone().unwrap_or_default(),
            created_at: c.published_date.clone(),
        })
        .collect();
    if comments.is_empty() {
        return None;
    }
    let status = match t.status.as_deref() {
        Some("fixed") => ThreadStatus::Resolved,
        Some("closed" | "wontFix" | "byDesign") => ThreadStatus::Closed,
        _ => ThreadStatus::Active,
    };
    let anchor = t.thread_context.as_ref().and_then(|c| {
        let path = safe_path(c.file_path.as_deref()?)?;
        let (line, side) = match (&c.right_file_start, &c.left_file_start) {
            (Some(p), _) if p.line > 0 => (p.line, DiffSide::New),
            (_, Some(p)) if p.line > 0 => (p.line, DiffSide::Old),
            _ => return None,
        };
        Some(ThreadAnchor { path, line, side })
    });
    Some(ReviewThread {
        id: t.id.to_string(),
        status,
        anchor,
        outdated: false,
        comments,
        can_resolve: true,
    })
}

// --- HTML → texto plano (work items) ----------------------------------------------------------

/// Etiquetas que delimitan bloque: al quitarlas dejan un salto de línea.
const HTML_BLOCK_TAGS: [&str; 17] = [
    "p",
    "div",
    "li",
    "ul",
    "ol",
    "tr",
    "table",
    "blockquote",
    "pre",
    "br",
    "hr",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
];

/// Convierte el HTML con el que Azure DevOps devuelve los campos de texto de los work items
/// (`System.Description`, `Microsoft.VSTS.Common.AcceptanceCriteria`) a texto plano, sin
/// dependencias: quita las etiquetas (el cierre de los bloques habituales y `<br>` dejan salto
/// de línea) y decodifica las entidades básicas y numéricas. El resultado nunca se renderiza
/// como HTML.
///
/// **NO VERIFICADO** con HTML real del servidor (ver `docs/pull-requests.md`).
fn html_to_text(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        text.push_str(&rest[..open]);
        match rest[open..].find('>') {
            Some(close_rel) => {
                let tag = &rest[open + 1..open + close_rel];
                rest = &rest[open + close_rel + 1..];
                if breaks_line(tag) {
                    text.push('\n');
                }
            }
            // Etiqueta sin cerrar: se descarta lo que queda (no hay texto legible después).
            None => rest = "",
        }
    }
    text.push_str(rest);
    tidy(&decode_entities(&text))
}

/// ¿La etiqueta deja un salto de línea? Solo el **cierre** de un bloque (`</p>`, `</div>`…)
/// corta; las aperturas no (evita dobles saltos), salvo `<br>` y sus variantes.
fn breaks_line(tag: &str) -> bool {
    let trimmed = tag.trim();
    if let Some(name) = trimmed.strip_prefix('/') {
        return HTML_BLOCK_TAGS.contains(&name);
    }
    // `<br>`, `<br/>`, `<br />`, `<BR>`… cortan; el resto de aperturas no.
    trimmed
        .split_whitespace()
        .next()
        .map(|name| name.trim_end_matches('/').to_ascii_lowercase())
        .is_some_and(|name| name == "br")
}

/// Decodifica `&amp; &lt; &gt; &quot; &apos; &nbsp;` y las numéricas (`&#65;`, `&#x41;`). Las
/// entidades desconocidas se dejan tal cual.
fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            // Entidad corta y cerrada: como mucho 12 caracteres hasta el «;».
            if let Some(end) = s[i..].find(';').filter(|r| *r <= 12) {
                let entity = &s[i + 1..i + end];
                let replacement = match entity {
                    "amp" => Some("&".to_owned()),
                    "lt" => Some("<".to_owned()),
                    "gt" => Some(">".to_owned()),
                    "quot" => Some("\"".to_owned()),
                    "apos" => Some("'".to_owned()),
                    "nbsp" => Some(" ".to_owned()),
                    _ => parse_numeric_entity(entity),
                };
                if let Some(r) = replacement {
                    out.push_str(&r);
                    i += end + 1;
                    continue;
                }
            }
        }
        let c = s[i..].chars().next().unwrap_or('&');
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// `&#65;` y `&#x41;` → carácter. Los códigos que no dan un carácter imprimible devuelven
/// `None` y la entidad se queda tal cual.
fn parse_numeric_entity(entity: &str) -> Option<String> {
    let number = entity.strip_prefix('#')?;
    let code = match number
        .strip_prefix('x')
        .or_else(|| number.strip_prefix('X'))
    {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => number.parse::<u32>().ok(),
    }?;
    char::from_u32(code)
        .filter(|c| !c.is_control())
        .map(|c| c.to_string())
}

/// Recorta cada línea y colapsa las líneas vacías consecutivas a una sola.
fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut blanks = 0;
    for line in s.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            blanks += 1;
        } else {
            blanks = 0;
        }
        if blanks <= 1 {
            out.push_str(trimmed);
            out.push('\n');
        }
    }
    out.trim().to_owned()
}

/// [`WorkItemRef`] con solo lo que da el listado de la PR (ids).
fn work_item_ref(id: u64, url: Option<String>) -> WorkItemRef {
    WorkItemRef {
        id,
        url,
        title: None,
        state: None,
        work_item_type: None,
        description: None,
        acceptance_criteria: None,
    }
}

/// [`WorkItemRef`] desde `_apis/wit/workitems` con campos. La descripción y los criterios de
/// aceptación llegan en HTML y se convierten a texto plano.
fn work_item_of(w: AzWorkItemDetail) -> Option<WorkItemRef> {
    let id = w.id?;
    let fields = w.fields.unwrap_or_default();
    let field = |name: &str| fields.get(name).and_then(Value::as_str).map(str::to_owned);
    Some(WorkItemRef {
        id,
        url: None,
        title: field("System.Title"),
        state: field("System.State"),
        work_item_type: field("System.WorkItemType"),
        description: field("System.Description")
            .map(|html| html_to_text(&html))
            .filter(|t| !t.is_empty()),
        acceptance_criteria: field("Microsoft.VSTS.Common.AcceptanceCriteria")
            .map(|html| html_to_text(&html))
            .filter(|t| !t.is_empty()),
    })
}

/// `status`/`result` de un build de Azure DevOps → estado común. `partiallySucceeded` cuenta
/// como fallo: alguna tarea de validación no pasó. Un build cancelado queda como `Broken`.
fn build_status(status: Option<&str>, result: Option<&str>) -> CheckStatus {
    match (status, result) {
        (Some("completed"), Some("succeeded")) => CheckStatus::Passing,
        (Some("completed"), Some("partiallySucceeded" | "failed")) => CheckStatus::Failing,
        (Some("completed"), Some("canceled")) => CheckStatus::Broken,
        (Some("completed"), None) => CheckStatus::Broken,
        (Some("inProgress" | "notStarted" | "postponed"), _) => CheckStatus::Pending,
        _ => CheckStatus::Pending,
    }
}

/// Estado externo de la PR → [`PolicyCheck`]. La API de statuses no dice si bloquea, así que
/// `blocking` queda en `None`; el nombre incluye el contexto (`Sonar / quality-gate`).
fn status_of(s: AzPrStatus) -> PolicyCheck {
    let context = s.context.unwrap_or_default();
    let name = match (context.genre, context.name) {
        (Some(g), Some(n)) if !g.trim().is_empty() && !n.trim().is_empty() => format!("{g} / {n}"),
        (_, Some(n)) if !n.trim().is_empty() => n,
        (Some(g), _) if !g.trim().is_empty() => g,
        _ => "Estado".to_owned(),
    };
    let status = match s.state.as_deref() {
        Some("succeeded") => CheckStatus::Passing,
        Some("failed" | "error") => CheckStatus::Failing,
        Some("pending") => CheckStatus::Pending,
        Some("notApplicable") => CheckStatus::NotApplicable,
        _ => CheckStatus::Broken,
    };
    PolicyCheck {
        name,
        status,
        blocking: None,
        url: s.target_url,
        kind: Some("Status".into()),
        build_id: None,
    }
}

/// Motivo legible de que una consulta accesoria no se haya podido leer. Solo se usa para
/// degradar 401/403 (scope ausente), 404 y respuestas mal formadas; un fallo de red sigue
/// abortando.
fn checks_unknown_reason(what: &str, e: &HostingError) -> String {
    match e {
        HostingError::Auth {
            missing_permission: Some(p),
            ..
        } => format!("No se pudieron leer {what}: el PAT no tiene el permiso {p}."),
        HostingError::Auth { .. } => {
            format!("No se pudieron leer {what}: el PAT no tiene el permiso necesario.")
        }
        HostingError::NotFound { .. } => {
            format!("No se pudieron leer {what}: el recurso no está disponible.")
        }
        HostingError::Policy { .. } => {
            format!("No se pudieron leer {what}: Azure DevOps denegó la consulta.")
        }
        HostingError::BadResponse { .. } => {
            format!("No se pudieron leer {what}: la respuesta no tiene el formato esperado.")
        }
        other => other.to_string(),
    }
}

fn permission_from(message: &str) -> Option<String> {
    // «TF401027: You need the GenericContribute permission to perform this operation.»
    let start = message.find("You need the ")? + "You need the ".len();
    let rest = message.get(start..)?;
    let end = rest.find(" permission")?;
    let p = rest.get(..end)?.trim();
    (!p.is_empty() && p.len() <= 80).then(|| p.to_owned())
}

fn classify(reply: &Reply, scrub: &Scrubber) -> HostingError {
    let msg = error_message(&reply.body).map(|m| scrub.scrub(&m));
    let type_key: String = serde_json::from_slice::<Value>(&reply.body)
        .ok()
        .and_then(|v| v.get("typeKey").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default();
    let lowered = msg.as_deref().unwrap_or("").to_lowercase();
    let policyish = type_key.contains("Policy")
        || lowered.contains("policy")
        || lowered.contains("política")
        || type_key.contains("CompletionFailed");
    let status = reply.status.as_u16();
    match status {
        // Azure DevOps responde 203 o redirige a la página de inicio de sesión con un token
        // inválido, caducado o sin acceso a la organización.
        203 | 301 | 302 | 303 | 307 | 308 | 401 => HostingError::auth(
            "Azure DevOps rechazó el token (caducado, revocado o sin acceso a la organización).",
            None,
        ),
        403 => {
            let permission = msg.as_deref().and_then(permission_from);
            if type_key.contains("Policy") {
                return HostingError::Policy {
                    message: msg.unwrap_or_else(|| "Una política de la rama lo impide.".into()),
                };
            }
            HostingError::auth(
                msg.unwrap_or_else(|| {
                    "Azure DevOps denegó el acceso: el token no tiene el permiso necesario.".into()
                }),
                permission,
            )
        }
        404 => HostingError::NotFound {
            message: msg.unwrap_or_else(|| {
                "Azure DevOps no encuentra ese recurso (¿repositorio, proyecto o PR inexistente, o sin acceso?).".into()
            }),
        },
        409 => HostingError::Conflict {
            message: msg.unwrap_or_else(|| "La PR cambió o ya existe una igual.".into()),
        },
        429 => HostingError::RateLimited {
            message: "Azure DevOps limita las peticiones: espera un momento.".into(),
            retry_after_secs: retry_after(&reply.headers),
        },
        400 | 412 | 422 if policyish => HostingError::Policy {
            message: msg.unwrap_or_else(|| "Una política del proveedor lo impide.".into()),
        },
        400 | 412 | 422 => HostingError::Invalid {
            message: msg.unwrap_or_else(|| "Azure DevOps rechazó la petición.".into()),
        },
        500..=599 => HostingError::network(format!(
            "Azure DevOps no está disponible ahora (HTTP {status})."
        )),
        _ => HostingError::bad(format!("Respuesta inesperada de Azure DevOps (HTTP {status}).")),
    }
}

/// Las partes accesorias del detalle (políticas, work items) no deben tumbarlo si el token no
/// llega a ellas.
fn soft<T: Default>(r: HostingResult<T>) -> HostingResult<T> {
    match r {
        Err(
            HostingError::NotFound { .. }
            | HostingError::Auth { .. }
            | HostingError::Policy { .. }
            | HostingError::BadResponse { .. },
        ) => Ok(T::default()),
        other => other,
    }
}

fn is_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8000).any(|b| *b == 0)
}

impl AzureDevOps {
    pub fn new(
        info: &RemoteInfo,
        creds: Arc<dyn CredentialSource>,
        settings: ProviderSettings,
    ) -> HostingResult<Self> {
        if info.owner.is_empty() || info.repo.is_empty() {
            return Err(HostingError::invalid(
                "Falta la organización o el repositorio de Azure DevOps en el remoto.",
            ));
        }
        let web_repo = info
            .web_url
            .clone()
            .ok_or_else(|| HostingError::invalid("El remoto no tiene página web conocida."))?;
        let base = match settings.api_base {
            Some(b) => b,
            None => Url::parse(&format!("https://dev.azure.com/{}", info.owner)).map_err(|_| {
                HostingError::invalid("La organización de Azure DevOps no es válida.")
            })?,
        };
        let project = info.project.clone().unwrap_or_else(|| info.repo.clone());
        Ok(Self {
            http: Http::new(&base, settings.http)?,
            creds,
            cred_url: web_repo.clone(),
            base,
            project,
            repo: info.repo.clone(),
            web_repo,
        })
    }

    async fn op(&self) -> HostingResult<Op> {
        Ok(Op::new(self.creds.credentials(&self.cred_url).await?))
    }

    /// `…/{project}/_apis/git/repositories/{repo}/{tail}` con `api-version`.
    fn git_url(&self, tail: &[&str], query: &[(&str, &str)]) -> HostingResult<Url> {
        let mut segs = vec![
            self.project.as_str(),
            "_apis",
            "git",
            "repositories",
            self.repo.as_str(),
        ];
        segs.extend_from_slice(tail);
        let mut q: Vec<(&str, &str)> = query.to_vec();
        q.push(("api-version", API));
        build_url(&self.base, &segs, &q)
    }

    fn pr_url(&self, id: u64, tail: &[&str], query: &[(&str, &str)]) -> HostingResult<Url> {
        let id = id.to_string();
        let mut segs = vec!["pullrequests", id.as_str()];
        segs.extend_from_slice(tail);
        self.git_url(&segs, query)
    }

    async fn call(
        &self,
        op: &Op,
        method: Method,
        url: Url,
        body: Option<&Value>,
    ) -> HostingResult<Reply> {
        self.http.send(op, method, url, body, &[], &classify).await
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, op: &Op, url: Url) -> HostingResult<T> {
        let reply = self.call(op, Method::GET, url, None).await?;
        reply.json()
    }

    async fn me(&self, op: &Op) -> HostingResult<PrUser> {
        let url = build_url(
            &self.base,
            &["_apis", "connectionData"],
            &[("api-version", API_PREVIEW)],
        )?;
        let c: AzConnection = self.get(op, url).await?;
        let u = c
            .authenticated_user
            .ok_or_else(|| HostingError::bad("Azure DevOps no devolvió el usuario autenticado."))?;
        let account = u
            .properties
            .as_ref()
            .and_then(|p| p.get("Account"))
            .and_then(|a| a.get("$value"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        Ok(PrUser {
            id: u.id.unwrap_or_default(),
            display_name: u
                .custom_display_name
                .or(u.provider_display_name)
                .unwrap_or_else(|| account.clone()),
            login: account,
        })
    }

    async fn pr(&self, op: &Op, id: u64) -> HostingResult<AzPr> {
        self.get(op, self.pr_url(id, &[], &[])?).await
    }

    async fn iterations(&self, op: &Op, id: u64) -> HostingResult<Vec<AzIteration>> {
        let l: AzList<AzIteration> = self.get(op, self.pr_url(id, &["iterations"], &[])?).await?;
        Ok(l.value)
    }

    /// Cambios de la última iteración (con paginación `$top`/`$skip`).
    async fn changes(&self, op: &Op, id: u64, iteration: u64) -> HostingResult<Vec<AzChange>> {
        let iter = iteration.to_string();
        let mut out = Vec::new();
        let mut skip = 0u32;
        for _ in 0..self.http.config().max_pages {
            let skip_s = skip.to_string();
            let url = self.pr_url(
                id,
                &["iterations", &iter, "changes"],
                &[("$top", "100"), ("$skip", &skip_s)],
            )?;
            let page: AzChanges = self.get(op, url).await?;
            out.extend(page.change_entries);
            if page.next_skip == 0 || page.next_skip <= skip {
                break;
            }
            skip = page.next_skip;
        }
        Ok(out)
    }

    async fn item_text(&self, op: &Op, path: &str, commit: &str) -> HostingResult<Option<Vec<u8>>> {
        let p = format!("/{path}");
        let url = self.git_url(
            &["items"],
            &[
                ("path", &p),
                ("versionDescriptor.version", commit),
                ("versionDescriptor.versionType", "commit"),
                ("$format", "text"),
            ],
        )?;
        let reply = self
            .http
            .send(
                op,
                Method::GET,
                url,
                None,
                &[("Accept", "text/plain")],
                &classify,
            )
            .await;
        match reply {
            Ok(r) => Ok(Some(r.body)),
            Err(HostingError::NotFound { .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn build_detail(&self, op: &Op, pr: AzPr) -> HostingResult<PullRequestDetail> {
        let id = pr.pull_request_id;
        let project_id = pr
            .repository
            .as_ref()
            .and_then(|r| r.project.as_ref())
            .and_then(|p| p.id.clone());
        let policies = match project_id {
            Some(pid) => soft(self.policies(op, &pid, id).await)?,
            None => Vec::new(),
        };
        let work_items = soft(self.work_items(op, id).await)?;
        let commits = soft(self.commits(op, id).await)?;
        let files = soft(self.files(op, id).await)?;
        let mut s = summary(&pr, &self.web_repo);
        s.checks = Some(ChecksSummary::of(&policies));
        Ok(PullRequestDetail {
            summary: s,
            description: pr.description.clone().unwrap_or_default(),
            policies,
            work_items,
            commits,
            files,
            source_commit: pr.last_merge_source_commit.and_then(|c| c.commit_id),
            target_commit: pr.last_merge_target_commit.and_then(|c| c.commit_id),
            checkout_ref: pr.source_ref_name.clone().unwrap_or_default(),
            is_fork: false,
            auto_complete: pr.auto_complete_set_by.is_some(),
            merge_detail: pr.merge_status.clone(),
        })
    }

    async fn policies(
        &self,
        op: &Op,
        project_id: &str,
        id: u64,
    ) -> HostingResult<Vec<PolicyCheck>> {
        let artifact = format!("vstfs:///CodeReview/CodeReviewId/{project_id}/{id}");
        let url = build_url(
            &self.base,
            &[&self.project, "_apis", "policy", "evaluations"],
            &[("artifactId", &artifact), ("api-version", API_PREVIEW)],
        )?;
        let l: AzList<AzPolicyEval> = self.get(op, url).await?;
        Ok(l.value
            .into_iter()
            .map(|e| {
                let cfg = e.configuration.unwrap_or_default();
                let kind = cfg.kind.as_ref().and_then(|t| {
                    // El `displayName` es el nombre legible del tipo («Build», «Minimum
                    // number of reviewers»…); el `id` es un GUID y queda como último recurso.
                    t.display_name
                        .as_deref()
                        .filter(|n| !n.is_empty())
                        .or(t.id.as_deref())
                        .filter(|n| !n.is_empty())
                        .map(str::to_owned)
                });
                PolicyCheck {
                    name: cfg
                        .kind
                        .and_then(|k| k.display_name)
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| "Política".into()),
                    status: match e.status.as_deref() {
                        Some("approved") => CheckStatus::Passing,
                        Some("rejected") => CheckStatus::Failing,
                        Some("running" | "queued") => CheckStatus::Pending,
                        Some("broken") => CheckStatus::Broken,
                        _ => CheckStatus::NotApplicable,
                    },
                    blocking: cfg.is_blocking,
                    url: None,
                    kind,
                    build_id: e.context.and_then(|c| c.build_id),
                }
            })
            .collect())
    }

    async fn work_items(&self, op: &Op, id: u64) -> HostingResult<Vec<WorkItemRef>> {
        let l: AzList<AzWorkItem> = self.get(op, self.pr_url(id, &["workitems"], &[])?).await?;
        Ok(l.value
            .into_iter()
            .filter_map(|w| {
                let id = match w.id? {
                    Value::String(s) => s.parse().ok()?,
                    Value::Number(n) => n.as_u64()?,
                    _ => return None,
                };
                Some(work_item_ref(id, w.url))
            })
            .collect())
    }

    /// Detalle de work items para el contexto de la revisión con IA: título, tipo, estado,
    /// descripción y criterios de aceptación (estos dos últimos llegan en HTML y se convierten
    /// a texto plano con [`html_to_text`]). Pide como máximo [`MAX_WORK_ITEM_IDS`] ids por
    /// llamada. **NO VERIFICADO** con servidor real.
    ///
    /// Si el token no llega al scope de Work Items (401/403) o el recurso no existe (404), se
    /// degrada igual que [`Self::policies`]: se devuelve lo que se haya podido leer y no se
    /// aborta la operación que la llama.
    pub async fn work_item_details(&self, ids: &[u64]) -> HostingResult<Vec<WorkItemRef>> {
        let mut out = Vec::new();
        if ids.is_empty() {
            return Ok(out);
        }
        let op = self.op().await?;
        for chunk in ids.chunks(MAX_WORK_ITEM_IDS) {
            let ids_query = chunk
                .iter()
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join(",");
            let url = build_url(
                &self.base,
                &["_apis", "wit", "workitems"],
                &[
                    ("ids", ids_query.as_str()),
                    ("fields", WORK_ITEM_FIELDS),
                    ("api-version", API),
                ],
            )?;
            // Degradación como `policies`: sin scope, lista vacía (o parcial si falla un trozo).
            let page: AzList<AzWorkItemDetail> = soft(self.get(&op, url).await)?;
            out.extend(page.value.into_iter().filter_map(work_item_of));
        }
        Ok(out)
    }

    async fn commits(&self, op: &Op, id: u64) -> HostingResult<Vec<PrCommit>> {
        let mut out = Vec::new();
        let mut continuation: Option<String> = None;
        for _ in 0..self.http.config().max_pages {
            let mut query = vec![("$top", "100")];
            if let Some(token) = continuation.as_deref() {
                query.push(("continuationToken", token));
            }
            let reply = self
                .call(
                    op,
                    Method::GET,
                    self.pr_url(id, &["commits"], &query)?,
                    None,
                )
                .await?;
            let page: AzList<AzCommit> = reply.json()?;
            let body_token = page.continuation_token.clone();
            out.extend(page.value.into_iter().filter_map(|c| {
                let a = c.author.unwrap_or_default();
                Some(PrCommit {
                    sha: c.commit_id?,
                    subject: first_line(c.comment.as_deref().unwrap_or("")),
                    author: a.name.unwrap_or_default(),
                    date: a.date,
                })
            }));
            let next = body_token
                .or_else(|| reply.header("x-ms-continuationtoken").map(str::to_owned))
                .filter(|t| !t.trim().is_empty());
            if next.is_none() || next == continuation {
                break;
            }
            continuation = next;
        }
        Ok(out)
    }

    /// Builds de validación de la PR (`refs/pull/{id}/merge`), quedándose con el último de
    /// cada definición tal como llegan (la consulta pide `queueTimeDescending`). Si un build
    /// falló, pide su timeline para rellenar `failed_task`. **NO VERIFICADO** con servidor
    /// real; endpoints tomados de la documentación REST 7.1.
    pub async fn builds_for_pr(&self, id: u64) -> HostingResult<Vec<BuildInfo>> {
        let op = self.op().await?;
        self.builds_for_pr_op(&op, id).await
    }

    async fn builds_for_pr_op(&self, op: &Op, id: u64) -> HostingResult<Vec<BuildInfo>> {
        let branch = format!("refs/pull/{id}/merge");
        let url = build_url(
            &self.base,
            &[&self.project, "_apis", "build", "builds"],
            &[
                ("branchName", &branch),
                ("reasonFilter", "pullRequest"),
                ("queryOrder", "queueTimeDescending"),
                ("$top", "20"),
                ("api-version", API),
            ],
        )?;
        let page: AzList<AzBuild> = self.get(op, url).await?;
        let mut vistos = std::collections::HashSet::new();
        let mut out = Vec::new();
        for build in page.value {
            let definition_id = build.definition.as_ref().and_then(|d| d.id);
            if definition_id.is_some_and(|d| !vistos.insert(d)) {
                continue;
            }
            let status = build_status(build.status.as_deref(), build.result.as_deref());
            let failed_task = if status == CheckStatus::Failing {
                self.build_timeline_op(op, build.id).await.ok().flatten()
            } else {
                None
            };
            let definition_name = build
                .definition
                .and_then(|d| d.name)
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| "Build".into());
            out.push(BuildInfo {
                id: build.id,
                definition_name,
                status,
                url: build
                    .links
                    .and_then(|l| l.web)
                    .and_then(|w| w.href)
                    .filter(|u| u.starts_with("https://")),
                failed_task,
            });
        }
        Ok(out)
    }

    /// Nombre de la primera tarea fallida del timeline de un build. `None` si no hay ninguna o
    /// si el timeline no está disponible; la revisión no se aborta por ello.
    pub async fn build_timeline(&self, build_id: u64) -> HostingResult<Option<String>> {
        let op = self.op().await?;
        self.build_timeline_op(&op, build_id).await
    }

    async fn build_timeline_op(&self, op: &Op, build_id: u64) -> HostingResult<Option<String>> {
        let id = build_id.to_string();
        let url = build_url(
            &self.base,
            &[&self.project, "_apis", "build", "builds", &id, "timeline"],
            &[("api-version", API)],
        )?;
        let timeline: AzTimeline = self.get(op, url).await?;
        Ok(timeline
            .records
            .into_iter()
            .find(|r| r.result.as_deref() == Some("failed"))
            .and_then(|r| r.name)
            .filter(|n| !n.trim().is_empty()))
    }

    /// Estados publicados en la PR (`pullrequests/{id}/statuses`). Se degradan como las
    /// políticas: sin permiso o sin recurso se devuelven vacíos, sin abortar la revisión.
    pub async fn pr_statuses(&self, id: u64) -> HostingResult<Vec<PolicyCheck>> {
        let op = self.op().await?;
        soft(self.pr_statuses_op(&op, id).await)
    }

    async fn pr_statuses_op(&self, op: &Op, id: u64) -> HostingResult<Vec<PolicyCheck>> {
        let page: AzList<AzPrStatus> = self.get(op, self.pr_url(id, &["statuses"], &[])?).await?;
        Ok(page.value.into_iter().map(status_of).collect())
    }

    async fn files(&self, op: &Op, id: u64) -> HostingResult<Vec<PrFileChange>> {
        let its = self.iterations(op, id).await?;
        let Some(last) = its.iter().max_by_key(|i| i.id) else {
            return Ok(Vec::new());
        };
        let changes = self.changes(op, id, last.id).await?;
        Ok(changes.iter().filter_map(change_of).collect())
    }

    fn check_text(what: &str, value: &str, max: usize) -> HostingResult<()> {
        if value.trim().is_empty() || value.chars().count() > max {
            return Err(HostingError::invalid(format!(
                "{what} no puede estar vacío ni superar {max} caracteres."
            )));
        }
        Ok(())
    }

    async fn patch_status(&self, id: u64, status: &str) -> HostingResult<PullRequestDetail> {
        let op = self.op().await?;
        let pr: AzPr = {
            let reply = self
                .call(
                    &op,
                    Method::PATCH,
                    self.pr_url(id, &[], &[])?,
                    Some(&json!({ "status": status })),
                )
                .await?;
            reply.json()?
        };
        self.build_detail(&op, pr).await
    }

    fn thread_from(reply: &Reply) -> HostingResult<ReviewThread> {
        let t: AzThread = reply.json()?;
        thread_of(&t).ok_or_else(|| HostingError::bad("Azure DevOps devolvió un hilo vacío."))
    }

    /// Diff de la última iteración con topes propios (la revisión con IA pide más archivos que
    /// el límite histórico de [`DiffLimits::default`]). Los archivos por encima del tope
    /// entran en el resultado como `omitted`, sin pedirse al servidor.
    pub async fn diff_with_limits(
        &self,
        id: u64,
        limits: DiffLimits,
    ) -> HostingResult<Vec<FilePatch>> {
        let op = self.op().await?;
        self.diff_inner(&op, id, limits).await
    }

    async fn diff_inner(
        &self,
        op: &Op,
        id: u64,
        limits: DiffLimits,
    ) -> HostingResult<Vec<FilePatch>> {
        let its = self.iterations(op, id).await?;
        let Some(last) = its.iter().max_by_key(|i| i.id) else {
            return Ok(Vec::new());
        };
        let head = last
            .source_ref_commit
            .as_ref()
            .and_then(|c| c.commit_id.clone())
            .ok_or_else(|| HostingError::bad("Azure DevOps no devolvió la cabeza de la PR."))?;
        let base = last
            .common_ref_commit
            .as_ref()
            .and_then(|c| c.commit_id.clone())
            .ok_or_else(|| HostingError::bad("Azure DevOps no devolvió el ancestro común."))?;
        let changes = self.changes(op, id, last.id).await?;
        let mut out = Vec::new();
        for (n, c) in changes.iter().filter_map(change_of).enumerate() {
            let mut change = c;
            if n >= limits.max_files {
                out.push(FilePatch {
                    change,
                    patch: None,
                    omitted: Some(format!(
                        "Solo se comparan los primeros {} archivos.",
                        limits.max_files
                    )),
                });
                continue;
            }
            let old_path = change
                .old_path
                .clone()
                .unwrap_or_else(|| change.path.clone());
            let old = if change.status == FileStatus::Added {
                Some(Vec::new())
            } else {
                self.item_text(op, &old_path, &base).await?
            };
            let new = if change.status == FileStatus::Deleted {
                Some(Vec::new())
            } else {
                self.item_text(op, &change.path, &head).await?
            };
            let (Some(old), Some(new)) = (old, new) else {
                out.push(FilePatch {
                    change,
                    patch: None,
                    omitted: Some("No se pudo leer el archivo en el servidor.".into()),
                });
                continue;
            };
            if is_binary(&old) || is_binary(&new) {
                change.binary = true;
                out.push(FilePatch {
                    change,
                    patch: None,
                    omitted: Some("Archivo binario.".into()),
                });
                continue;
            }
            if old.len() > MAX_FILE_BYTES || new.len() > MAX_FILE_BYTES {
                out.push(FilePatch {
                    change,
                    patch: None,
                    omitted: Some(
                        "Archivo demasiado grande para compararlo (más de 1 MiB).".into(),
                    ),
                });
                continue;
            }
            let (o, nw) = (
                String::from_utf8_lossy(&old).into_owned(),
                String::from_utf8_lossy(&new).into_owned(),
            );
            let diff = TextDiff::from_lines(&o, &nw);
            let (mut add, mut del) = (0u32, 0u32);
            for ch in diff.iter_all_changes() {
                match ch.tag() {
                    ChangeTag::Insert => add += 1,
                    ChangeTag::Delete => del += 1,
                    ChangeTag::Equal => {}
                }
            }
            change.additions = Some(add);
            change.deletions = Some(del);
            let a = if change.status == FileStatus::Added {
                "/dev/null".to_owned()
            } else {
                format!("a/{old_path}")
            };
            let b = if change.status == FileStatus::Deleted {
                "/dev/null".to_owned()
            } else {
                format!("b/{}", change.path)
            };
            let patch = diff
                .unified_diff()
                .context_radius(3)
                .header(&a, &b)
                .to_string();
            out.push(FilePatch {
                change,
                patch: (add + del > 0).then_some(patch),
                omitted: None,
            });
        }
        Ok(out)
    }
}

#[async_trait]
impl PullRequestProvider for AzureDevOps {
    fn provider(&self) -> Provider {
        Provider::AzureDevOps
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            provider: Provider::AzureDevOps,
            votes: vec![
                Vote::Approve,
                Vote::ApproveWithSuggestions,
                Vote::NoVote,
                Vote::WaitForAuthor,
                Vote::Reject,
            ],
            strategies: vec![
                MergeStrategy::Merge,
                MergeStrategy::Squash,
                MergeStrategy::Rebase,
                MergeStrategy::RebaseMerge,
            ],
            auto_complete: true,
            resolve_threads: true,
            work_items: true,
            draft: true,
            ai_review: true,
        }
    }

    async fn current_user(&self) -> HostingResult<PrUser> {
        let op = self.op().await?;
        self.me(&op).await
    }

    async fn list(&self, q: &ListQuery) -> HostingResult<PullRequestPage> {
        let op = self.op().await?;
        let per = q.per_page.clamp(1, 100);
        let page = q.page.max(1);
        let top = (per + 1).to_string();
        let skip = ((page - 1) * per).to_string();
        let status = if q.filter == PrFilter::Closed {
            "all"
        } else {
            "active"
        };
        let mut query: Vec<(&str, String)> = vec![
            ("searchCriteria.status", status.to_owned()),
            ("$top", top),
            ("$skip", skip),
        ];
        match q.filter {
            PrFilter::Mine => query.push(("searchCriteria.creatorId", self.me(&op).await?.id)),
            PrFilter::Reviewing => {
                query.push(("searchCriteria.reviewerId", self.me(&op).await?.id));
            }
            PrFilter::Open | PrFilter::Closed => {}
        }
        let refs: Vec<(&str, &str)> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let list: AzList<AzPr> = self
            .get(&op, self.git_url(&["pullrequests"], &refs)?)
            .await?;
        let has_more = list.value.len() > per as usize;
        let items = list
            .value
            .iter()
            .take(per as usize)
            .filter(|p| q.filter != PrFilter::Closed || p.status.as_deref() != Some("active"))
            .map(|p| summary(p, &self.web_repo))
            .collect();
        Ok(PullRequestPage {
            items,
            page,
            has_more,
        })
    }

    async fn summary(&self, id: u64) -> HostingResult<PullRequestSummary> {
        let op = self.op().await?;
        let pr = self.pr(&op, id).await?;
        Ok(summary(&pr, &self.web_repo))
    }

    async fn detail(&self, id: u64) -> HostingResult<PullRequestDetail> {
        let op = self.op().await?;
        let pr = self.pr(&op, id).await?;
        self.build_detail(&op, pr).await
    }

    async fn review_context(&self, id: u64) -> HostingResult<ReviewContext> {
        let op = self.op().await?;
        let (builds, builds_unknown_reason) = match self.builds_for_pr_op(&op, id).await {
            Ok(builds) => (builds, None),
            Err(e)
                if matches!(
                    e,
                    HostingError::Auth { .. }
                        | HostingError::NotFound { .. }
                        | HostingError::Policy { .. }
                        | HostingError::BadResponse { .. }
                ) =>
            {
                (Vec::new(), Some(checks_unknown_reason("los builds", &e)))
            }
            Err(e) => return Err(e),
        };
        // Los estados externos se degradan sin abortar, pero el veredicto debe saber que no
        // pudo evaluarlos. Una lista vacía también deja el estado como desconocido.
        let (statuses, statuses_unknown_reason) = match self.pr_statuses_op(&op, id).await {
            Ok(statuses) if statuses.is_empty() => (
                statuses,
                Some("La PR no publicó estados externos que evaluar.".to_owned()),
            ),
            Ok(statuses) => (statuses, None),
            Err(e)
                if matches!(
                    e,
                    HostingError::Auth { .. }
                        | HostingError::NotFound { .. }
                        | HostingError::Policy { .. }
                        | HostingError::BadResponse { .. }
                ) =>
            {
                (Vec::new(), Some(checks_unknown_reason("los estados", &e)))
            }
            Err(e) => return Err(e),
        };
        Ok(ReviewContext {
            builds,
            statuses,
            builds_unknown_reason,
            statuses_unknown_reason,
        })
    }

    async fn create(&self, new: &NewPullRequest) -> HostingResult<PullRequestDetail> {
        Self::check_text("El título", &new.title, 400)?;
        check_branch(&new.source_branch, "de origen")?;
        check_branch(&new.target_branch, "de destino")?;
        if new.description.chars().count() > 4000 {
            return Err(HostingError::invalid(
                "Azure DevOps limita la descripción a 4000 caracteres.",
            ));
        }
        let mut body = json!({
            "sourceRefName": format!("refs/heads/{}", new.source_branch.trim()),
            "targetRefName": format!("refs/heads/{}", new.target_branch.trim()),
            "title": new.title.trim(),
            "description": new.description,
            "isDraft": new.draft,
        });
        if !new.reviewers.is_empty() {
            body["reviewers"] = Value::Array(
                new.reviewers
                    .iter()
                    .filter(|r| !r.trim().is_empty() && !r.chars().any(char::is_control))
                    .map(|r| json!({ "id": r.trim() }))
                    .collect(),
            );
        }
        if !new.work_item_ids.is_empty() {
            body["workItemRefs"] = Value::Array(
                new.work_item_ids
                    .iter()
                    .map(|w| json!({ "id": w.to_string() }))
                    .collect(),
            );
        }
        let op = self.op().await?;
        let reply = self
            .call(
                &op,
                Method::POST,
                self.git_url(&["pullrequests"], &[])?,
                Some(&body),
            )
            .await?;
        let pr: AzPr = reply.json()?;
        self.build_detail(&op, pr).await
    }

    async fn close(&self, id: u64) -> HostingResult<PullRequestDetail> {
        self.patch_status(id, "abandoned").await
    }

    async fn reopen(&self, id: u64) -> HostingResult<PullRequestDetail> {
        self.patch_status(id, "active").await
    }

    async fn diff(&self, id: u64) -> HostingResult<Vec<FilePatch>> {
        self.diff_with_limits(id, DiffLimits::default()).await
    }

    async fn threads(&self, id: u64) -> HostingResult<Vec<ReviewThread>> {
        let op = self.op().await?;
        let l: AzList<AzThread> = self.get(&op, self.pr_url(id, &["threads"], &[])?).await?;
        Ok(l.value.iter().filter_map(thread_of).collect())
    }

    async fn create_thread(&self, id: u64, thread: &NewThread) -> HostingResult<ReviewThread> {
        Self::check_text("El comentario", &thread.body, 150_000)?;
        let mut body = json!({
            "comments": [{ "parentCommentId": 0, "content": thread.body, "commentType": "text" }],
            "status": "active",
        });
        if let Some(a) = &thread.anchor {
            let path = safe_path(&a.path)
                .ok_or_else(|| HostingError::invalid("La ruta del comentario no es válida."))?;
            if a.line == 0 {
                return Err(HostingError::invalid(
                    "La línea del comentario empieza en 1.",
                ));
            }
            let pos = json!({ "line": a.line, "offset": 1 });
            let (start, end) = match a.side {
                DiffSide::New => ("rightFileStart", "rightFileEnd"),
                DiffSide::Old => ("leftFileStart", "leftFileEnd"),
            };
            body["threadContext"] = json!({ "filePath": format!("/{path}"), start: pos, end: pos });
        }
        let op = self.op().await?;
        let reply = self
            .call(
                &op,
                Method::POST,
                self.pr_url(id, &["threads"], &[])?,
                Some(&body),
            )
            .await?;
        Self::thread_from(&reply)
    }

    async fn reply(&self, id: u64, thread_id: &str, body: &str) -> HostingResult<ReviewThread> {
        Self::check_text("El comentario", body, 150_000)?;
        let tid: u64 = thread_id
            .parse()
            .map_err(|_| HostingError::invalid("El hilo no es válido."))?;
        let tid = tid.to_string();
        let op = self.op().await?;
        self.call(
            &op,
            Method::POST,
            self.pr_url(id, &["threads", &tid, "comments"], &[])?,
            Some(&json!({ "content": body, "parentCommentId": 1, "commentType": "text" })),
        )
        .await?;
        let t: AzThread = self
            .get(&op, self.pr_url(id, &["threads", &tid], &[])?)
            .await?;
        thread_of(&t).ok_or_else(|| HostingError::bad("Azure DevOps devolvió un hilo vacío."))
    }

    async fn set_thread_resolved(
        &self,
        id: u64,
        thread_id: &str,
        resolved: bool,
    ) -> HostingResult<ReviewThread> {
        let tid: u64 = thread_id
            .parse()
            .map_err(|_| HostingError::invalid("El hilo no es válido."))?;
        let tid = tid.to_string();
        let op = self.op().await?;
        let reply = self
            .call(
                &op,
                Method::PATCH,
                self.pr_url(id, &["threads", &tid], &[])?,
                Some(&json!({ "status": if resolved { "fixed" } else { "active" } })),
            )
            .await?;
        Self::thread_from(&reply)
    }

    async fn vote(
        &self,
        id: u64,
        vote: Vote,
        comment: Option<&str>,
    ) -> HostingResult<PullRequestDetail> {
        let value = vote_value(vote)?;
        let op = self.op().await?;
        let me = self.me(&op).await?;
        if me.id.is_empty() {
            return Err(HostingError::bad(
                "Azure DevOps no devolvió tu identificador.",
            ));
        }
        self.call(
            &op,
            Method::PUT,
            self.pr_url(id, &["reviewers", &me.id], &[])?,
            Some(&json!({ "vote": value })),
        )
        .await?;
        if let Some(c) = comment.map(str::trim).filter(|c| !c.is_empty()) {
            let body = json!({
                "comments": [{ "parentCommentId": 0, "content": c, "commentType": "text" }],
                "status": "active",
            });
            self.call(
                &op,
                Method::POST,
                self.pr_url(id, &["threads"], &[])?,
                Some(&body),
            )
            .await?;
        }
        let pr = self.pr(&op, id).await?;
        self.build_detail(&op, pr).await
    }

    async fn complete(
        &self,
        id: u64,
        options: &CompleteOptions,
    ) -> HostingResult<PullRequestDetail> {
        let op = self.op().await?;
        let pr = self.pr(&op, id).await?;
        let head = pr
            .last_merge_source_commit
            .as_ref()
            .and_then(|c| c.commit_id.clone())
            .ok_or_else(|| {
                HostingError::bad("Azure DevOps no devolvió la cabeza de la PR; vuelve a abrirla.")
            })?;
        let mut completion = json!({
            "mergeStrategy": strategy_name(options.strategy),
            "deleteSourceBranch": options.delete_source_branch,
            "transitionWorkItems": options.complete_work_items,
        });
        if let Some(m) = options
            .commit_message
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
        {
            if m.chars().count() > 4000 || m.chars().any(|c| c == '\0') {
                return Err(HostingError::invalid("El mensaje de fusión no es válido."));
            }
            completion["mergeCommitMessage"] = Value::String(m.to_owned());
        }
        let body = if options.auto_complete {
            let me = self.me(&op).await?;
            json!({ "autoCompleteSetBy": { "id": me.id }, "completionOptions": completion })
        } else {
            json!({
                "status": "completed",
                "lastMergeSourceCommit": { "commitId": head },
                "completionOptions": completion,
            })
        };
        let reply = self
            .call(&op, Method::PATCH, self.pr_url(id, &[], &[])?, Some(&body))
            .await?;
        let updated: AzPr = reply.json()?;
        self.build_detail(&op, updated).await
    }
}

#[cfg(test)]
mod tests {
    //! Pruebas del limpiador de HTML de los work items (sin dependencias de terceros).
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::html_to_text;

    #[test]
    fn html_quita_etiquetas_y_conserva_los_saltos_de_bloque() {
        assert_eq!(
            html_to_text("<div>Hola</div><div>mundo</div>"),
            "Hola\nmundo"
        );
        assert_eq!(html_to_text("<p>uno<br/>dos</p>"), "uno\ndos");
        assert_eq!(html_to_text("<ul><li>a</li><li>b</li></ul>"), "a\nb");
        // Las etiquetas en línea desaparecen sin dejar salto.
        assert_eq!(
            html_to_text("un <b>negrita</b> y <i>cursiva</i>"),
            "un negrita y cursiva"
        );
        // Con atributos.
        assert_eq!(html_to_text("<div class=\"x\">texto</div>"), "texto");
        // Etiqueta sin cerrar: se descarta lo que queda.
        assert_eq!(html_to_text("visible <div sin cerrar"), "visible");
    }

    #[test]
    fn html_decodifica_entidades() {
        assert_eq!(
            html_to_text("a &amp; b &lt;c&gt; &#65;&#x42;"),
            "a & b <c> AB"
        );
        assert_eq!(html_to_text("&quot;q&quot; &apos;p&apos;"), "\"q\" 'p'");
        // `&nbsp;` se normaliza a espacio (y no rompe las palabras al recortar líneas).
        assert_eq!(html_to_text("a&nbsp;b"), "a b");
        // Desconocidas o mal formadas: tal cual. Los códigos numéricos que no dan un carácter
        // imprimible tampoco se decodifican.
        assert_eq!(html_to_text("&foo; &amp 5 & 6"), "&foo; &amp 5 & 6");
        assert_eq!(html_to_text("x&#0;y"), "x&#0;y");
    }

    #[test]
    fn html_colapsa_lineas_vacias_y_recorta() {
        assert_eq!(html_to_text("<div>a</div>\n\n\n<div>b</div>"), "a\n\nb");
        assert_eq!(html_to_text("  <p>  con espacios  </p>  "), "con espacios");
        assert_eq!(html_to_text(""), "");
        assert_eq!(html_to_text("<div></div>"), "");
    }

    #[test]
    fn html_conserva_caracteres_unicode() {
        assert_eq!(html_to_text("<p>café ñ 🦀</p>"), "café ñ 🦀");
        assert_eq!(html_to_text("…—«»&#8212;"), "…—«»—");
    }
}
