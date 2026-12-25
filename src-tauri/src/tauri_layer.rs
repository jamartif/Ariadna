//! Capa fina de Tauri: `#[tauri::command]` que solo llaman a [`AppCore`], el `Prompter` con
//! diálogos nativos, la emisión de eventos y el arranque.

use std::path::PathBuf;
use std::sync::Arc;

use ariadna_git::{
    Commit, ConflictFile, DiffScope, FileDiff, GitPath, MergeFastForward, MergeResult,
    RecentRepository, Secret,
};
use async_trait::async_trait;
use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::oneshot;

use crate::core::menu::{app_menu, effect_of, Effect, Entry, Role};
use crate::core::{
    default_data_dir, locate_git, validate_external_url, AiAccounts, AiAccountsRequest,
    AiCommitOptions, AiCommitReport, AiCommitSuggestion, AiConflictSuggestion, AiContextPreview,
    AiEndpointTest, AiLoginInfo, AiLoginRequest, AiPrConflictOptions, AiPullRequestOptions,
    AiPullRequestSuggestion, AiReviewOptions, AiReviewReport, AiRunSelection, AiSettingsPatch,
    AiState, AmendDraft, ApiError, ApiSnapshot, AppConfig, AppCore, AppEvent, AppState,
    AuthOptions, CliStatus, CloneAuthArg, CloneMethod, Closed, CommitResult, ConflictResolution,
    ContinueResult, CredentialTest, DeviceLoginPoll, DeviceLoginStart, Done, EventSink, GitDetect,
    GitIdentity, HunkArg, MergeStartResult, MergeState, OpenResult, PrConflictApplied,
    PrConflictResolution, PrConflicts, Prompter, PushBranchResult, RebaseOutcome, RemoteView,
    SavedReport, Settings, SettingsView, WebTarget,
};

use crate::core::{CommentInput, PrAction, PrCheckout, PrDiff, PrSupport};
use ariadna_hosting::{
    CompleteOptions, NewPullRequest, PrFilter, PullRequestDetail, PullRequestPage, ReviewThread,
    Vote,
};

type Cmd<T> = Result<T, ApiError>;

// --- diálogos nativos ---------------------------------------------------------------------

struct TauriPrompter {
    app: AppHandle,
}

#[async_trait]
impl Prompter for TauriPrompter {
    async fn confirm(&self, title: &str, message: &str, detail: &str) -> bool {
        let (tx, rx) = oneshot::channel();
        let text = if detail.trim().is_empty() {
            message.to_owned()
        } else {
            format!("{message}\n\n{detail}")
        };
        self.app
            .dialog()
            .message(text)
            .title(title)
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(
                "Continuar".to_owned(),
                "Cancelar".to_owned(),
            ))
            .show(move |accepted| {
                let _ = tx.send(accepted);
            });
        rx.await.unwrap_or(false)
    }

    async fn pick_folder(&self) -> Option<PathBuf> {
        let (tx, rx) = oneshot::channel();
        self.app.dialog().file().pick_folder(move |p| {
            let _ = tx.send(p);
        });
        rx.await.ok().flatten().and_then(|p| p.into_path().ok())
    }
}

// --- eventos ------------------------------------------------------------------------------

struct TauriSink {
    app: AppHandle,
}

impl EventSink for TauriSink {
    fn emit(&self, event: AppEvent) {
        // Diagnóstico: `ARIADNA_TRACE_EVENTS=1` vuelca a stderr los eventos de estado.
        if std::env::var_os("ARIADNA_TRACE_EVENTS").is_some() {
            match &event {
                AppEvent::Snapshot(p) => eprintln!(
                    "[evento] snapshot tab={} revision={} cambios={}",
                    p.tab_id,
                    p.snapshot.0.revision,
                    p.snapshot.0.status.entries.len()
                ),
                AppEvent::Notice(p) => eprintln!("[evento] notice {}: {}", p.kind, p.message),
                _ => {}
            }
        }
        let result = match &event {
            AppEvent::Snapshot(p) => self.app.emit("snapshot", p),
            AppEvent::TabUpdated(p) => self.app.emit("tab-updated", p),
            AppEvent::Session(p) => self.app.emit("session-event", p),
            AppEvent::TabsChanged(p) => self.app.emit("tabs-changed", p),
            AppEvent::CloneProgress(p) => self.app.emit("clone-progress", p),
            AppEvent::Notice(p) => self.app.emit("notice", p),
            // Progreso de la revisión de PR con IA (alpha.18): misma mecánica que el resto.
            AppEvent::AiReview(p) => self.app.emit("ai-review-progress", p),
        };
        if let Err(e) = result {
            eprintln!("no se pudo emitir el evento: {e}");
        }
    }
}

// --- comandos de aplicación ---------------------------------------------------------------

#[tauri::command]
async fn app_state(core: State<'_, AppCore>) -> Cmd<AppState> {
    Ok(core.app_state())
}

#[tauri::command]
async fn pick_folder(core: State<'_, AppCore>) -> Cmd<Option<String>> {
    Ok(core.pick_folder().await)
}

#[tauri::command]
async fn open_repository(core: State<'_, AppCore>, path: String) -> Cmd<OpenResult> {
    core.open_repository(&path).await
}

#[tauri::command]
async fn close_tab(core: State<'_, AppCore>, tab_id: String) -> Cmd<Closed> {
    core.close_tab(&tab_id)
        .await
        .map(|closed| Closed { closed })
}

#[tauri::command]
async fn activate_tab(core: State<'_, AppCore>, tab_id: String) -> Cmd<()> {
    core.activate_tab(&tab_id)
}

#[tauri::command]
async fn reorder_tabs(core: State<'_, AppCore>, tab_ids: Vec<String>) -> Cmd<()> {
    core.reorder_tabs(&tab_ids)
}

#[tauri::command]
async fn toggle_favorite(core: State<'_, AppCore>, path: String) -> Cmd<Vec<RecentRepository>> {
    core.toggle_favorite(&path)
}

#[tauri::command]
async fn forget_recent(core: State<'_, AppCore>, path: String) -> Cmd<Vec<RecentRepository>> {
    core.forget_recent(&path)
}

#[tauri::command]
async fn cancel_operation(
    core: State<'_, AppCore>,
    tab_id: String,
    operation_id: u64,
) -> Cmd<bool> {
    core.cancel_operation(&tab_id, operation_id)
}

/// Clona y abre una pestaña. `secret` es un PAT de un solo uso: no se guarda (ver `clone_ops`).
/// `auth_method` (`""`/`"pat"`, `"gh"`, `"glab"`, `"oauth"`) elige de dónde sale la credencial;
/// con `"gh"`/`"glab"` el token se pide al CLI en Rust y **no** cruza el IPC.
///
/// Los argumentos van planos (es lo que espera `invoke`); se agrupan en `CloneAuthArg` antes de
/// llamar al núcleo.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn clone_repository(
    core: State<'_, AppCore>,
    url: String,
    destination: String,
    branch: Option<String>,
    auth_method: Option<String>,
    username: Option<String>,
    secret: Option<Secret>,
    flow_id: Option<String>,
) -> Cmd<OpenResult> {
    let auth = clone_auth_arg(auth_method.as_deref(), username, secret, flow_id)?;
    core.clone_repository(url, destination, branch, auth).await
}

/// Construye el argumento de autenticación del clonado a partir de los campos del IPC.
fn clone_auth_arg(
    method: Option<&str>,
    username: Option<String>,
    secret: Option<Secret>,
    flow_id: Option<String>,
) -> Cmd<Option<CloneAuthArg>> {
    let method = CloneMethod::parse(method.unwrap_or(""))?;
    match method {
        CloneMethod::Pat => match secret.filter(|s| !s.is_empty()) {
            Some(secret) => Ok(Some(CloneAuthArg {
                method,
                username,
                secret: Some(secret),
                flow_id: None,
            })),
            // Sin token no se envía credencial: el repo puede ser público.
            None => Ok(None),
        },
        CloneMethod::Gh | CloneMethod::Glab | CloneMethod::OAuth => Ok(Some(CloneAuthArg {
            method,
            username,
            secret: None,
            flow_id,
        })),
    }
}

#[tauri::command]
async fn store_credential(
    core: State<'_, AppCore>,
    url: String,
    username: String,
    secret: Secret,
) -> Cmd<()> {
    core.store_credential(&url, &username, secret).await
}

/// `git ls-remote` con el método indicado (o con lo que ya conozca git si no se indica ninguno).
#[tauri::command]
async fn test_credential(
    core: State<'_, AppCore>,
    url: String,
    auth_method: Option<String>,
    username: Option<String>,
    secret: Option<Secret>,
    flow_id: Option<String>,
) -> Cmd<CredentialTest> {
    let auth = clone_auth_arg(auth_method.as_deref(), username, secret, flow_id)?;
    core.test_credential(&url, auth).await
}

/// Métodos de autenticación disponibles para esa URL (estado real de `gh`/`glab`, sin tokens).
#[tauri::command]
async fn clone_auth_options(core: State<'_, AppCore>, url: String) -> Cmd<AuthOptions> {
    core.auth_options(&url).await
}

/// Paso 1 del OAuth device code: devuelve `user_code` + URL y deja el flujo en memoria.
#[tauri::command]
async fn oauth_device_start(core: State<'_, AppCore>, url: String) -> Cmd<DeviceLoginStart> {
    core.device_login_start(&url).await
}

/// Paso 3 del OAuth device code: un sondeo (`pending`, `slowDown`, `authorized`, `expired`,
/// `denied`). La UI repite cada `interval` segundos.
#[tauri::command]
async fn oauth_device_poll(core: State<'_, AppCore>, flow_id: String) -> Cmd<DeviceLoginPoll> {
    core.device_login_poll(&flow_id).await
}

/// Abandona un flujo OAuth y olvida su token.
#[tauri::command]
async fn oauth_device_cancel(core: State<'_, AppCore>, flow_id: String) -> Cmd<()> {
    core.device_login_cancel(&flow_id).await
}

#[tauri::command]
async fn forget_credential(core: State<'_, AppCore>, url: String, username: String) -> Cmd<()> {
    core.forget_credential(&url, &username).await
}

/// Abre una URL en el navegador del sistema. Solo `https` y solo hosts de la lista del
/// contrato (`core::external`); cualquier otra cosa es un error `POLICY`.
#[tauri::command]
async fn open_external_url(app: AppHandle, url: String) -> Cmd<()> {
    let url = validate_external_url(&url)?;
    app.opener()
        .open_url(url.as_str(), None::<&str>)
        .map_err(|e| ApiError::io(format!("no se pudo abrir el navegador: {e}")))
}

/// Abre en el navegador una página web de un remoto del repo (repo, rama o nueva pull request).
/// La URL la construye Rust a partir de la configuración real del remoto y se valida (solo
/// `https`, sin credenciales y con el host del propio remoto); la UI solo envía el nombre del
/// remoto y la rama. Es solo un enlace: la integración por API es M8.
#[tauri::command]
async fn open_remote_url(
    app: AppHandle,
    core: State<'_, AppCore>,
    tab_id: String,
    remote: String,
    kind: WebTarget,
    branch: Option<String>,
) -> Cmd<()> {
    let url = core
        .remote_web_url(&tab_id, &remote, kind, branch.as_deref())
        .await?;
    app.opener()
        .open_url(url.as_str(), None::<&str>)
        .map_err(|e| ApiError::io(format!("no se pudo abrir el navegador: {e}")))
}

#[tauri::command]
async fn list_remotes(core: State<'_, AppCore>, tab_id: String) -> Cmd<Vec<RemoteView>> {
    core.list_remote_views(&tab_id).await
}

#[tauri::command]
async fn add_remote(
    core: State<'_, AppCore>,
    tab_id: String,
    name: String,
    url: String,
) -> Cmd<Done> {
    core.add_remote(&tab_id, name, url).await
}

#[tauri::command]
async fn rename_remote(
    core: State<'_, AppCore>,
    tab_id: String,
    old: String,
    new: String,
) -> Cmd<Done> {
    core.rename_remote(&tab_id, old, new).await
}

#[tauri::command]
async fn remove_remote(core: State<'_, AppCore>, tab_id: String, name: String) -> Cmd<Done> {
    core.remove_remote(&tab_id, name).await
}

// --- pull requests (M8; contrato en `docs/ipc.md`) -------------------------------------
// Solo hay red cuando la UI llama a estos comandos (sin sondeo). El token nunca pasa por aquí:
// lo obtiene `ariadna-hosting` con `git credential fill` en cada operación.

#[tauri::command]
async fn pull_request_support(core: State<'_, AppCore>, tab_id: String) -> Cmd<PrSupport> {
    core.pull_request_support(&tab_id).await
}

#[tauri::command]
async fn list_pull_requests(
    core: State<'_, AppCore>,
    tab_id: String,
    filter: PrFilter,
    page: u32,
) -> Cmd<PullRequestPage> {
    core.list_pull_requests(&tab_id, filter, page).await
}

#[tauri::command]
async fn get_pull_request(
    core: State<'_, AppCore>,
    tab_id: String,
    id: u64,
) -> Cmd<PullRequestDetail> {
    core.get_pull_request(&tab_id, id).await
}

/// Baja la rama de la PR y se cambia a ella (también desde un fork). Confirmación nativa si la
/// rama local ya existe con otro commit o si hay cambios sin confirmar.
#[tauri::command]
async fn checkout_pull_request(
    core: State<'_, AppCore>,
    tab_id: String,
    id: u64,
) -> Cmd<PrCheckout> {
    core.checkout_pull_request(&tab_id, id).await
}

#[tauri::command]
async fn create_pull_request(
    core: State<'_, AppCore>,
    tab_id: String,
    draft: NewPullRequest,
) -> Cmd<PullRequestDetail> {
    core.create_pull_request(&tab_id, draft).await
}

#[tauri::command]
async fn pull_request_template(core: State<'_, AppCore>, tab_id: String) -> Cmd<Option<String>> {
    core.pull_request_template(&tab_id).await
}

#[tauri::command]
async fn pull_request_diff(core: State<'_, AppCore>, tab_id: String, id: u64) -> Cmd<PrDiff> {
    core.pull_request_diff(&tab_id, id).await
}

#[tauri::command]
async fn pull_request_threads(
    core: State<'_, AppCore>,
    tab_id: String,
    id: u64,
) -> Cmd<Vec<ReviewThread>> {
    core.pull_request_threads(&tab_id, id).await
}

#[tauri::command]
async fn add_pull_request_comment(
    core: State<'_, AppCore>,
    tab_id: String,
    id: u64,
    thread: CommentInput,
) -> Cmd<ReviewThread> {
    core.add_pull_request_comment(&tab_id, id, thread).await
}

#[tauri::command]
async fn resolve_pull_request_thread(
    core: State<'_, AppCore>,
    tab_id: String,
    id: u64,
    thread_id: String,
    resolved: bool,
) -> Cmd<ReviewThread> {
    core.resolve_pull_request_thread(&tab_id, id, &thread_id, resolved)
        .await
}

/// Confirmación nativa desde Rust si el voto es de rechazo.
#[tauri::command]
async fn vote_pull_request(
    core: State<'_, AppCore>,
    tab_id: String,
    id: u64,
    vote: Vote,
    comment: Option<String>,
) -> Cmd<PrAction> {
    core.vote_pull_request(&tab_id, id, vote, comment).await
}

/// Confirmación nativa desde Rust; las políticas del proveedor mandan.
#[tauri::command]
async fn complete_pull_request(
    core: State<'_, AppCore>,
    tab_id: String,
    id: u64,
    options: CompleteOptions,
) -> Cmd<PrAction> {
    core.complete_pull_request(&tab_id, id, options).await
}

/// Confirmación nativa desde Rust.
#[tauri::command]
async fn abandon_pull_request(core: State<'_, AppCore>, tab_id: String, id: u64) -> Cmd<PrAction> {
    core.abandon_pull_request(&tab_id, id).await
}

#[tauri::command]
async fn reopen_pull_request(core: State<'_, AppCore>, tab_id: String, id: u64) -> Cmd<PrAction> {
    core.reopen_pull_request(&tab_id, id).await
}

// --- menú nativo ----------------------------------------------------------------------------

/// Carga de `menu-action`: id del atajo en el registro de la interfaz.
#[derive(Clone, Serialize)]
struct MenuActionEvent {
    id: &'static str,
}

fn role_item(app: &AppHandle, role: Role) -> tauri::Result<PredefinedMenuItem<tauri::Wry>> {
    match role {
        Role::About => PredefinedMenuItem::about(app, None, None),
        Role::Undo => PredefinedMenuItem::undo(app, None),
        Role::Redo => PredefinedMenuItem::redo(app, None),
        Role::Cut => PredefinedMenuItem::cut(app, None),
        Role::Copy => PredefinedMenuItem::copy(app, None),
        Role::Paste => PredefinedMenuItem::paste(app, None),
        Role::SelectAll => PredefinedMenuItem::select_all(app, None),
        Role::Minimize => PredefinedMenuItem::minimize(app, None),
        Role::Maximize => PredefinedMenuItem::maximize(app, None),
        Role::Fullscreen => PredefinedMenuItem::fullscreen(app, None),
        Role::Hide => PredefinedMenuItem::hide(app, None),
        Role::HideOthers => PredefinedMenuItem::hide_others(app, None),
        Role::ShowAll => PredefinedMenuItem::show_all(app, None),
    }
}

/// Construye el menú nativo a partir de la especificación de `core::menu`.
fn build_menu(app: &AppHandle, mac: bool) -> tauri::Result<Menu<tauri::Wry>> {
    let menu = Menu::new(app)?;
    for sub in app_menu(mac) {
        let submenu = Submenu::new(app, sub.label, true)?;
        for entry in sub.entries {
            match entry {
                Entry::Separator => submenu.append(&PredefinedMenuItem::separator(app)?)?,
                Entry::Role { role } => submenu.append(&role_item(app, role)?)?,
                Entry::Item {
                    id,
                    label,
                    accelerator,
                    ..
                } => submenu.append(&MenuItem::with_id(app, id, label, true, accelerator)?)?,
            }
        }
        menu.append(&submenu)?;
    }
    Ok(menu)
}

/// Salir por el mismo camino que cerrar la ventana: confirma el trabajo pendiente (spec §3.1).
fn request_quit(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let core = app.state::<AppCore>().inner().clone();
        if core.shutdown().await {
            app.exit(0);
        }
    });
}

fn on_menu_event(app: &AppHandle, id: &str) {
    match effect_of(id) {
        Some(Effect::Shortcut(shortcut)) => {
            if let Err(e) = app.emit("menu-action", MenuActionEvent { id: shortcut }) {
                eprintln!("no se pudo emitir menu-action: {e}");
            }
        }
        Some(Effect::Quit) => request_quit(app.clone()),
        Some(Effect::Url(raw)) => {
            let opened = validate_external_url(raw).and_then(|url| {
                app.opener()
                    .open_url(url.as_str(), None::<&str>)
                    .map_err(|e| ApiError::io(format!("no se pudo abrir el navegador: {e}")))
            });
            if let Err(e) = opened {
                eprintln!("{}", e.message);
            }
        }
        None => {}
    }
}

// --- comandos de IA -----------------------------------------------------------------------

// --- ajustes (docs/ipc.md «Ajustes») ---------------------------------------------------

#[tauri::command]
async fn get_settings(core: State<'_, AppCore>) -> Cmd<SettingsView> {
    Ok(core.get_settings())
}

#[tauri::command]
async fn save_settings(core: State<'_, AppCore>, settings: Settings) -> Cmd<SettingsView> {
    core.save_settings(settings).await
}

#[tauri::command]
async fn detect_git(core: State<'_, AppCore>, path: Option<String>) -> Cmd<GitDetect> {
    Ok(core.detect_git(path).await)
}

#[tauri::command]
async fn git_identity(core: State<'_, AppCore>) -> Cmd<GitIdentity> {
    Ok(core.git_identity().await)
}

#[tauri::command]
async fn get_cli_status(core: State<'_, AppCore>) -> Cmd<Vec<CliStatus>> {
    Ok(core.get_cli_status().await)
}

#[tauri::command]
async fn ai_state(core: State<'_, AppCore>, tab_id: String) -> Cmd<AiState> {
    core.ai_state(&tab_id).await
}

#[tauri::command]
async fn ai_update_settings(core: State<'_, AppCore>, patch: AiSettingsPatch) -> Cmd<AiState> {
    core.ai_update_settings(patch).await
}

#[tauri::command]
async fn ai_set_api_key(
    core: State<'_, AppCore>,
    profile: String,
    endpoint_id: String,
    key: String,
) -> Cmd<bool> {
    core.ai_set_api_key(&profile, &endpoint_id, &key)
}

#[tauri::command]
async fn ai_set_session_api_key(
    core: State<'_, AppCore>,
    profile: String,
    endpoint_id: String,
    key: String,
) -> Cmd<bool> {
    core.ai_set_session_api_key(&profile, &endpoint_id, &key)
}

#[tauri::command]
async fn ai_delete_api_key(
    core: State<'_, AppCore>,
    profile: String,
    endpoint_id: String,
) -> Cmd<bool> {
    core.ai_delete_api_key(&profile, &endpoint_id)
}

#[tauri::command]
async fn ai_test_endpoint(
    core: State<'_, AppCore>,
    profile: String,
    endpoint_id: String,
) -> Cmd<AiEndpointTest> {
    core.ai_test_endpoint(&profile, &endpoint_id).await
}

#[tauri::command]
async fn ai_preview_context(
    core: State<'_, AppCore>,
    tab_id: String,
    options: Option<AiCommitOptions>,
) -> Cmd<AiContextPreview> {
    core.ai_preview_context(&tab_id, options).await
}

#[tauri::command]
async fn ai_generate_commit_message(
    core: State<'_, AppCore>,
    tab_id: String,
    options: AiCommitOptions,
) -> Cmd<AiCommitSuggestion> {
    core.ai_generate_commit_message(&tab_id, options).await
}

#[tauri::command]
async fn ai_cancel(core: State<'_, AppCore>, tab_id: String) -> Cmd<bool> {
    core.ai_cancel(&tab_id)
}

#[tauri::command]
async fn ai_accounts(
    core: State<'_, AppCore>,
    request: Option<AiAccountsRequest>,
) -> Cmd<AiAccounts> {
    core.ai_accounts(request.unwrap_or_default()).await
}

#[tauri::command]
async fn ai_login(core: State<'_, AppCore>, request: AiLoginRequest) -> Cmd<AiLoginInfo> {
    core.ai_login(request).await
}

#[tauri::command]
async fn ai_generate_pull_request(
    core: State<'_, AppCore>,
    tab_id: String,
    options: Option<AiPullRequestOptions>,
) -> Cmd<AiPullRequestSuggestion> {
    core.ai_generate_pull_request(&tab_id, options.unwrap_or_default())
        .await
}

#[tauri::command]
async fn ai_resolve_conflict(
    core: State<'_, AppCore>,
    tab_id: String,
    path: GitPath,
) -> Cmd<AiConflictSuggestion> {
    core.ai_resolve_conflict(&tab_id, path).await
}

/// Informe de cambios de un commit concreto (Markdown, solo propuesta).
#[tauri::command]
async fn ai_commit_report(
    core: State<'_, AppCore>,
    tab_id: String,
    sha: String,
    selection: Option<AiRunSelection>,
) -> Cmd<AiCommitReport> {
    core.ai_commit_report(&tab_id, sha, selection).await
}

/// Guarda el informe en el repositorio (solo cuando el usuario lo pide).
#[tauri::command]
fn save_commit_report(
    core: State<'_, AppCore>,
    tab_id: String,
    file_name: String,
    markdown: String,
) -> Cmd<SavedReport> {
    core.save_commit_report(&tab_id, file_name, markdown)
}

/// Conflictos de una PR, con sus tres versiones (solo lectura).
#[tauri::command]
async fn pr_conflicts(core: State<'_, AppCore>, tab_id: String, id: u64) -> Cmd<PrConflicts> {
    core.pr_conflicts(&tab_id, id).await
}

/// Borra los informes de revisión de IA guardados de una pestaña: de la PR indicada o de
/// todas las de su remoto si `prId` es `null` (botón de ajustes, decisión 10 de §8.4).
#[tauri::command]
async fn ai_review_forget(
    core: State<'_, AppCore>,
    tab_id: String,
    pr_id: Option<u64>,
) -> Cmd<usize> {
    core.ai_review_forget(&tab_id, pr_id).await
}

/// Revisión de una pull request con IA (solo propone: el informe se queda en la UI).
#[tauri::command]
async fn ai_review_pull_request(
    core: State<'_, AppCore>,
    tab_id: String,
    id: u64,
    options: Option<AiReviewOptions>,
) -> Cmd<AiReviewReport> {
    core.ai_review_pull_request(&tab_id, id, options).await
}

/// Cancela la revisión en curso de la pestaña (su ranura; no la de commit).
#[tauri::command]
fn ai_review_cancel(core: State<'_, AppCore>, tab_id: String) -> Cmd<bool> {
    core.ai_review_cancel(&tab_id)
}

/// Último informe de revisión guardado de esa PR, sin volver a llamar a la IA.
#[tauri::command]
async fn ai_review_get(
    core: State<'_, AppCore>,
    tab_id: String,
    id: u64,
) -> Cmd<Option<AiReviewReport>> {
    core.ai_review_get(&tab_id, id).await
}

/// Alternativas de resolución de un fichero en conflicto (solo propone).
#[tauri::command]
async fn ai_pr_conflict_options(
    core: State<'_, AppCore>,
    tab_id: String,
    id: u64,
    path: String,
) -> Cmd<AiPrConflictOptions> {
    core.ai_pr_conflict_options(&tab_id, id, path).await
}

/// Deja la PR preparada en local con las resoluciones elegidas (confirmación nativa).
#[tauri::command]
async fn pr_apply_conflicts(
    core: State<'_, AppCore>,
    tab_id: String,
    id: u64,
    resolutions: Vec<PrConflictResolution>,
) -> Cmd<PrConflictApplied> {
    core.pr_apply_conflicts(&tab_id, id, resolutions).await
}

// --- comandos de pestaña ------------------------------------------------------------------

#[tauri::command]
async fn get_snapshot(core: State<'_, AppCore>, tab_id: String) -> Cmd<ApiSnapshot> {
    core.get_snapshot(&tab_id).await
}

#[tauri::command]
async fn refresh(
    core: State<'_, AppCore>,
    tab_id: String,
    include_ignored: Option<bool>,
) -> Cmd<Option<ApiSnapshot>> {
    core.refresh(&tab_id, include_ignored).await
}

#[tauri::command]
async fn stage(core: State<'_, AppCore>, tab_id: String, paths: Vec<GitPath>) -> Cmd<()> {
    core.stage(&tab_id, paths).await
}

#[tauri::command]
async fn unstage(core: State<'_, AppCore>, tab_id: String, paths: Vec<GitPath>) -> Cmd<()> {
    core.unstage(&tab_id, paths).await
}

#[tauri::command]
async fn stage_hunk(
    core: State<'_, AppCore>,
    tab_id: String,
    path: GitPath,
    hunk: HunkArg,
) -> Cmd<()> {
    core.stage_hunk(&tab_id, path, hunk).await
}

#[tauri::command]
async fn unstage_hunk(
    core: State<'_, AppCore>,
    tab_id: String,
    path: GitPath,
    hunk: HunkArg,
) -> Cmd<()> {
    core.unstage_hunk(&tab_id, path, hunk).await
}

#[tauri::command]
async fn stage_lines(
    core: State<'_, AppCore>,
    tab_id: String,
    path: GitPath,
    hunk: HunkArg,
    lines: Vec<u32>,
) -> Cmd<()> {
    core.stage_lines(&tab_id, path, hunk, lines).await
}

#[tauri::command]
async fn unstage_lines(
    core: State<'_, AppCore>,
    tab_id: String,
    path: GitPath,
    hunk: HunkArg,
    lines: Vec<u32>,
) -> Cmd<()> {
    core.unstage_lines(&tab_id, path, hunk, lines).await
}

#[tauri::command]
async fn stash_list(core: State<'_, AppCore>, tab_id: String) -> Cmd<Vec<ariadna_git::StashEntry>> {
    core.stash_list(&tab_id).await
}

#[tauri::command]
async fn stash_push(
    core: State<'_, AppCore>,
    tab_id: String,
    message: Option<String>,
    include_untracked: bool,
    staged_only: bool,
) -> Cmd<ariadna_git::StashEntry> {
    core.stash_push(&tab_id, message, include_untracked, staged_only)
        .await
}

#[tauri::command]
async fn stash_apply(
    core: State<'_, AppCore>,
    tab_id: String,
    oid: String,
) -> Cmd<ariadna_git::StashApplyResult> {
    core.stash_apply(&tab_id, oid).await
}

#[tauri::command]
async fn stash_pop(
    core: State<'_, AppCore>,
    tab_id: String,
    oid: String,
) -> Cmd<ariadna_git::StashApplyResult> {
    core.stash_pop(&tab_id, oid).await
}

#[tauri::command]
async fn stash_drop(core: State<'_, AppCore>, tab_id: String, oid: String) -> Cmd<Done> {
    core.stash_drop(&tab_id, oid).await
}

#[tauri::command]
async fn stash_diff(core: State<'_, AppCore>, tab_id: String, oid: String) -> Cmd<Vec<FileDiff>> {
    core.stash_diff(&tab_id, oid).await
}

#[tauri::command]
async fn discard(core: State<'_, AppCore>, tab_id: String, paths: Vec<GitPath>) -> Cmd<Done> {
    core.discard(&tab_id, paths).await
}

#[tauri::command]
async fn commit(
    core: State<'_, AppCore>,
    tab_id: String,
    message: String,
    allow_detached: bool,
) -> Cmd<CommitResult> {
    core.commit(&tab_id, message, allow_detached).await
}

#[tauri::command]
async fn amend(core: State<'_, AppCore>, tab_id: String, message: String) -> Cmd<String> {
    core.amend(&tab_id, message).await
}

#[tauri::command]
async fn amend_draft(core: State<'_, AppCore>, tab_id: String) -> Cmd<AmendDraft> {
    core.amend_draft(&tab_id).await
}

#[tauri::command]
async fn diff(
    core: State<'_, AppCore>,
    tab_id: String,
    scope: DiffScope,
    paths: Vec<GitPath>,
) -> Cmd<Vec<FileDiff>> {
    core.diff(&tab_id, scope, paths).await
}

#[tauri::command]
async fn log(
    core: State<'_, AppCore>,
    tab_id: String,
    limit: usize,
    query: Option<String>,
) -> Cmd<Vec<Commit>> {
    core.log(&tab_id, limit, query).await
}

#[tauri::command]
async fn log_page(
    core: State<'_, AppCore>,
    tab_id: String,
    skip: usize,
    limit: usize,
    query: Option<String>,
    cursor: Option<Vec<String>>,
    scope: Option<String>,
) -> Cmd<Vec<Commit>> {
    // Con cursor (y sin búsqueda) se recorre desde la frontera: sin `--skip`, coste constante.
    // El grafo completo (`all`) no usa cursor: pagina por `skip`, que es lo que git permite con
    // `--all` sin recalcular fronteras de varias puntas.
    let searching = query.as_deref().is_some_and(|q| !q.trim().is_empty());
    // Sin ámbito se asume el **completo** (el que muestra la vista por defecto); solo «current»
    // recorta a HEAD. Así el cursor (que es de HEAD) únicamente se usa con `current`.
    let all = !scope
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| s == "current");
    match cursor {
        Some(cursor) if !searching && !all => core.log_after(&tab_id, cursor, limit).await,
        _ => core.log_page(&tab_id, skip, limit, query, scope).await,
    }
}

// --- etiquetas (contrato en `docs/ipc.md`, «Etiquetas») --------------------------------

#[tauri::command]
async fn list_tags(core: State<'_, AppCore>, tab_id: String) -> Cmd<Vec<ariadna_git::Tag>> {
    core.list_tags(&tab_id).await
}

/// Refs de pull request y worktrees: lectura explícita para el riel (fuera del refresco).
#[tauri::command]
async fn extra_refs(core: State<'_, AppCore>, tab_id: String) -> Cmd<crate::core::ExtraRefs> {
    core.extra_refs(&tab_id).await
}

#[tauri::command]
async fn create_tag(
    core: State<'_, AppCore>,
    tab_id: String,
    name: String,
    target: Option<String>,
    message: Option<String>,
) -> Cmd<ariadna_git::Tag> {
    core.create_tag(&tab_id, name, target, message).await
}

#[tauri::command]
async fn delete_tag(core: State<'_, AppCore>, tab_id: String, name: String) -> Cmd<Done> {
    core.delete_tag(&tab_id, name).await
}

#[tauri::command]
async fn push_tag(
    core: State<'_, AppCore>,
    tab_id: String,
    remote: String,
    name: String,
) -> Cmd<()> {
    core.push_tag(&tab_id, remote, name).await
}

#[tauri::command]
async fn delete_remote_tag(
    core: State<'_, AppCore>,
    tab_id: String,
    remote: String,
    name: String,
) -> Cmd<Done> {
    core.delete_remote_tag(&tab_id, remote, name).await
}

#[tauri::command]
async fn create_branch(
    core: State<'_, AppCore>,
    tab_id: String,
    name: String,
    start_point: Option<String>,
) -> Cmd<()> {
    core.create_branch(&tab_id, name, start_point).await
}

#[tauri::command]
async fn rename_branch(
    core: State<'_, AppCore>,
    tab_id: String,
    old: String,
    new: String,
) -> Cmd<()> {
    core.rename_branch(&tab_id, old, new).await
}

#[tauri::command]
async fn checkout(core: State<'_, AppCore>, tab_id: String, reference: String) -> Cmd<Done> {
    core.checkout(&tab_id, reference).await
}

#[tauri::command]
async fn delete_branch(
    core: State<'_, AppCore>,
    tab_id: String,
    name: String,
    force: bool,
) -> Cmd<Done> {
    core.delete_branch(&tab_id, name, force).await
}

#[tauri::command]
async fn merge(
    core: State<'_, AppCore>,
    tab_id: String,
    branch: String,
    fast_forward: MergeFastForward,
) -> Cmd<MergeResult> {
    core.merge(&tab_id, branch, fast_forward).await
}

/// Fusiona sin conflictos: si los hay, aborta y devuelve `MERGE_CONFLICTS`.
#[tauri::command]
async fn merge_clean(
    core: State<'_, AppCore>,
    tab_id: String,
    branch: String,
    fast_forward: MergeFastForward,
) -> Cmd<MergeResult> {
    core.merge_clean(&tab_id, branch, fast_forward).await
}

#[tauri::command]
async fn continue_integration(core: State<'_, AppCore>, tab_id: String) -> Cmd<()> {
    core.continue_integration(&tab_id).await
}

#[tauri::command]
async fn abort_integration(core: State<'_, AppCore>, tab_id: String) -> Cmd<Done> {
    core.abort_integration(&tab_id).await
}

#[tauri::command]
async fn get_conflicts(core: State<'_, AppCore>, tab_id: String) -> Cmd<Vec<ConflictFile>> {
    core.get_conflicts(&tab_id).await
}

#[tauri::command]
async fn write_conflict_resolution(
    core: State<'_, AppCore>,
    tab_id: String,
    path: GitPath,
    contents: Vec<u8>,
) -> Cmd<Done> {
    core.write_conflict_resolution(&tab_id, path, contents)
        .await
}

#[tauri::command]
async fn mark_resolved(core: State<'_, AppCore>, tab_id: String, path: GitPath) -> Cmd<()> {
    core.mark_resolved(&tab_id, path).await
}

/// Empieza un merge y, si hay conflictos, lo deja en curso para resolverlos.
#[tauri::command]
async fn merge_start(
    core: State<'_, AppCore>,
    tab_id: String,
    branch: String,
    fast_forward: MergeFastForward,
) -> Cmd<MergeStartResult> {
    core.merge_start(&tab_id, branch, fast_forward).await
}

/// Estado de la integración en curso y resumen de sus conflictos.
#[tauri::command]
async fn merge_state(core: State<'_, AppCore>, tab_id: String) -> Cmd<MergeState> {
    core.merge_state(&tab_id).await
}

/// Resuelve un archivo (escribe o borra + `git add`) tras confirmación nativa.
#[tauri::command]
async fn resolve_conflict(
    core: State<'_, AppCore>,
    tab_id: String,
    path: GitPath,
    resolution: ConflictResolution,
) -> Cmd<Done> {
    core.resolve_conflict(&tab_id, path, resolution).await
}

/// Termina el merge (o continúa rebase/cherry-pick) con mensaje opcional.
#[tauri::command]
async fn merge_continue(
    core: State<'_, AppCore>,
    tab_id: String,
    message: Option<String>,
) -> Cmd<ContinueResult> {
    core.merge_continue(&tab_id, message).await
}

/// Aborta el merge en curso (confirmación nativa).
#[tauri::command]
async fn merge_abort(core: State<'_, AppCore>, tab_id: String) -> Cmd<Done> {
    core.merge_abort(&tab_id).await
}

#[tauri::command]
async fn fetch(core: State<'_, AppCore>, tab_id: String, remote: String) -> Cmd<()> {
    core.fetch(&tab_id, remote).await
}

/// Actualiza una rama local que **no** está activa desde su remoto (solo avance rápido).
#[tauri::command]
async fn fetch_branch(
    core: State<'_, AppCore>,
    tab_id: String,
    remote: String,
    branch: String,
) -> Cmd<()> {
    core.fetch_branch(&tab_id, remote, branch).await
}

#[tauri::command]
async fn pull(
    core: State<'_, AppCore>,
    tab_id: String,
    remote: String,
    refspec: Option<String>,
    rebase: Option<bool>,
) -> Cmd<MergeResult> {
    core.pull(&tab_id, remote, refspec, rebase).await
}

#[tauri::command]
async fn push(
    core: State<'_, AppCore>,
    tab_id: String,
    remote: String,
    refspec: Option<String>,
    set_upstream: bool,
) -> Cmd<()> {
    core.push(&tab_id, remote, refspec, set_upstream).await
}

/// Publica una rama **cualquiera** (no solo la actual): el remoto lo resuelve Rust (el de su
/// upstream, `origin` o el primero). Con `setUpstream` fija el seguimiento si no lo tenía.
#[tauri::command]
async fn push_branch(
    core: State<'_, AppCore>,
    tab_id: String,
    branch: String,
    set_upstream: bool,
) -> Cmd<PushBranchResult> {
    core.push_branch(&tab_id, branch, set_upstream).await
}

/// Rebasa la rama actual sobre otra (confirmación nativa: reescribe historia). Con conflictos,
/// el rebase queda en curso y se devuelve su estado para abrir el estudio de conflictos.
#[tauri::command]
async fn rebase_onto(
    core: State<'_, AppCore>,
    tab_id: String,
    branch: String,
) -> Cmd<RebaseOutcome> {
    core.rebase_onto(&tab_id, branch).await
}

/// Borra una rama en el remoto (confirmación nativa). No toca la copia local.
#[tauri::command]
async fn delete_remote_branch(
    core: State<'_, AppCore>,
    tab_id: String,
    remote: String,
    branch: String,
) -> Cmd<Done> {
    core.delete_remote_branch(&tab_id, remote, branch).await
}

/// `git diff base...head` en `FileDiff[]`: lo que `head` aporta desde que se separó de `base`.
#[tauri::command]
async fn branch_diff_against(
    core: State<'_, AppCore>,
    tab_id: String,
    base: String,
    head: String,
) -> Cmd<Vec<FileDiff>> {
    core.branch_diff_against(&tab_id, base, head).await
}

// --- arranque -----------------------------------------------------------------------------

/// Arranca la aplicación.
pub fn run() {
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let handle = app.handle().clone();
            let handle_for_menu = handle.clone();
            let data_dir = match default_data_dir() {
                Ok(d) => d,
                Err(_) => app.path().app_config_dir()?,
            };
            let core = AppCore::new(
                AppConfig {
                    data_dir,
                    git: locate_git(),
                    // En macOS el `recents.json` del Swift es el mismo archivo.
                    legacy_recents: None,
                },
                Arc::new(TauriPrompter {
                    app: handle.clone(),
                }),
                Arc::new(TauriSink { app: handle }),
            );
            // El menú nativo solo se adjunta en macOS (barra de menús del sistema). En Windows y
            // Linux la barra de título es de la interfaz y una barra nativa la duplicaría.
            if cfg!(target_os = "macos") {
                app.set_menu(build_menu(&handle_for_menu, true)?)?;
            }
            app.manage(core.clone());
            tauri::async_runtime::spawn(async move {
                core.restore_session().await;
            });
            Ok(())
        })
        .on_menu_event(|app, event| on_menu_event(app, event.id().as_ref()))
        .on_window_event(|window, event| {
            if let WindowEvent::Focused(focused) = event {
                // Al volver a la ventana se refresca la pestaña activa (y el sondeo de
                // respaldo solo corre con la ventana enfocada).
                let core = window.app_handle().state::<AppCore>().inner().clone();
                let focused = *focused;
                tauri::async_runtime::spawn(async move {
                    core.set_window_focus(focused);
                });
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                // Cerrar la ventana sigue el mismo camino que cerrar pestañas (spec §3.1).
                api.prevent_close();
                request_quit(window.app_handle().clone());
            }
        })
        .invoke_handler(tauri::generate_handler![
            app_state,
            pick_folder,
            open_repository,
            close_tab,
            activate_tab,
            reorder_tabs,
            toggle_favorite,
            forget_recent,
            cancel_operation,
            open_external_url,
            open_remote_url,
            list_remotes,
            add_remote,
            rename_remote,
            remove_remote,
            pull_request_support,
            list_pull_requests,
            get_pull_request,
            checkout_pull_request,
            create_pull_request,
            pull_request_template,
            pull_request_diff,
            pull_request_threads,
            add_pull_request_comment,
            resolve_pull_request_thread,
            vote_pull_request,
            complete_pull_request,
            abandon_pull_request,
            reopen_pull_request,
            clone_repository,
            clone_auth_options,
            oauth_device_start,
            oauth_device_poll,
            oauth_device_cancel,
            store_credential,
            test_credential,
            forget_credential,
            get_settings,
            save_settings,
            detect_git,
            git_identity,
            get_cli_status,
            ai_state,
            ai_update_settings,
            ai_set_api_key,
            ai_set_session_api_key,
            ai_delete_api_key,
            ai_test_endpoint,
            ai_preview_context,
            ai_generate_commit_message,
            ai_cancel,
            ai_accounts,
            ai_login,
            ai_generate_pull_request,
            ai_commit_report,
            save_commit_report,
            pr_conflicts,
            ai_review_forget,
            ai_review_pull_request,
            ai_review_cancel,
            ai_review_get,
            ai_pr_conflict_options,
            pr_apply_conflicts,
            ai_resolve_conflict,
            get_snapshot,
            refresh,
            stage,
            unstage,
            stage_hunk,
            unstage_hunk,
            stage_lines,
            unstage_lines,
            stash_list,
            stash_push,
            stash_apply,
            stash_pop,
            stash_drop,
            stash_diff,
            discard,
            commit,
            amend,
            amend_draft,
            diff,
            log,
            log_page,
            list_tags,
            extra_refs,
            create_tag,
            delete_tag,
            push_tag,
            delete_remote_tag,
            merge_clean,
            create_branch,
            rename_branch,
            checkout,
            delete_branch,
            merge,
            continue_integration,
            abort_integration,
            get_conflicts,
            write_conflict_resolution,
            mark_resolved,
            merge_start,
            merge_state,
            resolve_conflict,
            merge_continue,
            merge_abort,
            fetch,
            fetch_branch,
            pull,
            push,
            push_branch,
            rebase_onto,
            delete_remote_branch,
            branch_diff_against,
        ])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        eprintln!("error al ejecutar Ariadna: {e}");
        std::process::exit(1);
    }
}
