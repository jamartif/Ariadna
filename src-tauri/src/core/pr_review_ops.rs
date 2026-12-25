//! Revisión de pull requests con IA (alpha.18, plan
//! `docs/plans/ai-pr-review-azure-devops.md`, §3.4 y §3.9): los comandos IPC que
//! orquestan el pipeline del crate `ariadna-review`.
//!
//! * `ai_review_pull_request`: descarga el contexto de la PR (detalle, diff y, en Azure
//!   DevOps, el detalle de los work items y las políticas), pide el consentimiento con el
//!   texto propio de la revisión (`Purpose::PullRequestReview`), corre el pipeline con el
//!   CLI configurado y guarda el informe en `pr-reviews/` (decisión 10 de §8.4). La
//!   cancelación a mitad devuelve el informe parcial (`partial: true`) y no deja procesos
//!   CLI vivos: el token de la ranura mata al hijo en vuelo. Degradación honesta: si el
//!   detalle de work items falla por permisos (401/403, `AUTH`), la revisión sigue sin él.
//! * `ai_review_cancel`: cancela **solo** la ranura de la revisión (`SLOT_REVIEW`); el
//!   «Generar mensaje de commit» de la misma pestaña sigue su curso, y viceversa.
//! * `ai_review_get`: el último informe guardado, sin volver a llamar a la IA, marcado
//!   como obsoleto (`stale: true`) cuando la PR avanzó a otro `sourceCommit`.
//!
//! La IA solo propone: nada de aquí publica en el proveedor ni toca el repositorio. Los
//! eventos de progreso (`AppEvent::AiReview`) nunca llevan el diff ni el prompt.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

use ariadna_ai::prompt::is_sensitive_path;
use ariadna_ai::{
    AiError, AnthropicBackend, CallContext, CliBackend, EndpointConfig, HttpEndpoint, LlmBackend,
    LlmRequest, OpenAiCompatBackend, ProviderId, ReasoningEffort, ReviewBackend, ReviewSettings,
};
use ariadna_git::GitPath;
use ariadna_hosting::{FilePatch, MergeStatus, ThreadAnchor};
use ariadna_review::Phase;
use ariadna_review::ReviewProgress;
use ariadna_review::WalkthroughStatus;
use ariadna_review::{Category, ChangeKind, CheckVerdictStatus, IntentMatch, RiskLevel, Severity};
use ariadna_review::{ReviewComment, ReviewContext, ReviewError, ReviewOptions, ReviewReport};
use async_trait::async_trait;

use super::ai::{validate_model_name, AiService, Consent, Plan, Purpose, Run, SLOT_REVIEW};
use super::api::{
    AiPreviewFile, AiReviewBuild, AiReviewCategory, AiReviewChangeKind, AiReviewCheckVerdict,
    AiReviewComment, AiReviewEvent, AiReviewEventKind, AiReviewFileWalkthrough,
    AiReviewIntentMatch, AiReviewLocalCheck, AiReviewMissingTest, AiReviewOptions, AiReviewPhase,
    AiReviewReport, AiReviewRisk, AiReviewSeverity, AiReviewSide, AiReviewStats,
    AiReviewSuggestion, AiReviewSynthesis, AiReviewVerdict, AiReviewWalkthroughGroup,
    AiReviewWalkthroughStatus, ApiSessionEventKind, AppEvent,
};
use super::app::AppCore;
use super::error::{ApiError, ApiResult};

/// Cambios por ruta: (adiciones, borrados) del diff, para el walkthrough de la UI.
type Changes = HashMap<String, (Option<u32>, Option<u32>)>;

/// Los CLI lanzan un proceso completo por bloque. Con Codex, ocho procesos a
/// la vez provocaban fallos parciales en PRs grandes, así que se limitan a dos.
const CLI_MAX_CONCURRENCY: u8 = 2;
/// Los backends HTTP sí toleran más paralelismo; el pipeline lo acota a 8.
const HTTP_MAX_CONCURRENCY: u8 = 8;

/// Concurrencia efectiva de la revisión según el backend y el ajuste del perfil.
pub(crate) fn review_concurrency(usa_http: bool, configurada: u8) -> usize {
    let tope = if usa_http {
        HTTP_MAX_CONCURRENCY
    } else {
        CLI_MAX_CONCURRENCY
    };
    usize::from(configurada.clamp(1, tope))
}

impl AppCore {
    /// `ai_review_pull_request`: revisa la PR con la IA configurada y devuelve el informe.
    ///
    /// La revisión corre en su propia ranura de cancelación: no pisa ni es pisada por las
    /// generaciones de la misma pestaña. Además del evento `ai-review-progress` se emiten
    /// `OperationStarted/Finished` en `session-event` (barra de operaciones).
    pub async fn ai_review_pull_request(
        &self,
        tab_id: &str,
        id: u64,
        options: Option<AiReviewOptions>,
    ) -> ApiResult<AiReviewReport> {
        let st = self.ai().snapshot();
        if !st.settings.enabled {
            return Err(ApiError::from(AiError::AiDisabled));
        }
        self.live(tab_id)?;

        let run = self.ai().begin_keyed(tab_id, SLOT_REVIEW);
        let label = "IA: revisión de PR".to_owned();
        self.ai_event(
            tab_id,
            ApiSessionEventKind::OperationStarted {
                operation_id: run.op_id,
                label: label.clone(),
            },
        );
        let result = self
            .ai_review_inner(tab_id, id, options.unwrap_or_default(), &run)
            .await;
        self.ai_event(
            tab_id,
            ApiSessionEventKind::OperationFinished {
                operation_id: run.op_id,
                label,
                ok: result.is_ok(),
                error: result.as_ref().err().cloned(),
            },
        );
        drop(run);
        result
    }

    async fn ai_review_inner(
        &self,
        tab_id: &str,
        id: u64,
        options: AiReviewOptions,
        run: &Run,
    ) -> ApiResult<AiReviewReport> {
        let svc = self.ai();
        let rule = self.rule_for_tab(tab_id);
        let backend_es_cli =
            svc.snapshot_with(rule.as_ref()).profile().review.backend == ReviewBackend::Cli;
        let sel_cli = if backend_es_cli {
            options.selection.as_ref()
        } else {
            None
        };
        let mut st = svc.snapshot_for_run(rule.as_ref(), sel_cli)?;
        let effort = options.selection.as_ref().and_then(|sel| sel.effort);

        // El endpoint HTTP activo se valida antes de descargar la PR. El modelo elegido para
        // esta ejecución solo cambia la copia local del endpoint; la clave de consentimiento
        // (id + URL) no cambia.
        let mut http_endpoint = selected_http_endpoint(&st.profile().review)?;
        let model = options
            .selection
            .as_ref()
            .and_then(|sel| sel.model.as_deref())
            .map(str::trim)
            .filter(|m| !m.is_empty());
        if let (Some(endpoint), Some(model)) = (http_endpoint.as_mut(), model) {
            validate_model_name(model)?;
            endpoint.model = model.to_owned();
        }

        // Contexto de la PR: solo proveedores que aportan lo que la revisión necesita.
        let c = self.pr_ctx(tab_id).await?;
        if !c.provider.capabilities().ai_review {
            return Err(ApiError::new(
                "POLICY",
                format!(
                    "{} aún no aporta el contexto que necesita la revisión con IA; revisa la pull request en el navegador.",
                    c.info.provider.label()
                ),
                None,
            ));
        }
        let detail = c.provider.detail(id).await?;
        let patches = c.provider.diff(id).await?;
        let review_checks = c.provider.review_context(id).await?;
        if run.token.is_cancelled() {
            return Err(AiError::Cancelled.into());
        }

        // Work items con detalle (solo Azure DevOps): si el token no llega al scope de
        // Work Items (401/403), se revisa con los enlaces básicos del detalle.
        let ids: Vec<u64> = detail.work_items.iter().map(|w| w.id).collect();
        let mut work_items = detail.work_items.clone();
        let git = self.runner()?.git_path().to_path_buf();
        if let Some(extras) = self.inner.pr.factory().review_extras(&c.info, &git)? {
            match extras.work_item_details(&ids).await {
                Ok(v) if !v.is_empty() => work_items = v,
                Ok(_) => {}
                Err(e) if e.code() == "AUTH" => {
                    eprintln!("revisión sin detalle de work items (sin permiso): {e}");
                }
                Err(e) => return Err(e.into()),
            }
        }

        // Consentimiento por perfil y proveedor, con el texto propio de la revisión. Los
        // endpoints HTTP tienen su propia clave por perfil y no pasan por el plan del CLI.
        let (files, excluded, context_bytes) = consent_preview(&patches);
        if let Some(endpoint) = http_endpoint.as_ref() {
            self.ai_ask_review_consent(
                endpoint,
                st.active_profile,
                Consent {
                    files: &files,
                    excluded,
                    context_bytes,
                    purpose: Purpose::PullRequestReview,
                },
                run,
            )
            .await?;
            st = svc.snapshot_for_run(rule.as_ref(), None)?;
        } else {
            if let Plan::NeedConsent(provider) = svc.plan(&st)? {
                self.ai_ask_consent(
                    provider,
                    st.active_profile,
                    Consent {
                        files: &files,
                        excluded,
                        context_bytes,
                        purpose: Purpose::PullRequestReview,
                    },
                    run,
                )
                .await?;
                st = svc.snapshot_for_run(rule.as_ref(), sel_cli)?;
            }
        }
        if run.token.is_cancelled() {
            return Err(AiError::Cancelled.into());
        }

        let source_commit = detail
            .source_commit
            .clone()
            .unwrap_or_else(|| run.op_id.to_string());
        let locale = resolve_locale(
            options.language.as_deref(),
            &self.inner.settings.snapshot().language,
        );
        let usa_http = http_endpoint.is_some();
        let (base, backend_label): (Arc<dyn LlmBackend>, String) =
            if let Some(endpoint) = http_endpoint {
                let label = format!("{}:{}", endpoint.backend.display_name(), endpoint.model);
                let secrets = self.review_secret_store();
                let config = EndpointConfig::new(endpoint.clone())
                    .with_cancel(run.token.clone())
                    .with_effort(effort);
                let backend: Arc<dyn LlmBackend> = match endpoint.backend {
                    ReviewBackend::Anthropic => Arc::new(AnthropicBackend::new(
                        config,
                        secrets,
                        st.active_profile.dir_name(),
                    )?),
                    ReviewBackend::OpenAiCompat => Arc::new(OpenAiCompatBackend::new(
                        config,
                        secrets,
                        st.active_profile.dir_name(),
                    )?),
                    ReviewBackend::Cli => unreachable!("selected_http_endpoint excluye el CLI"),
                };
                (backend, label)
            } else {
                let provider_id = svc.likely_provider(&st).ok_or_else(|| {
                    ApiError::new(
                        "AI_DISABLED",
                        "No hay ningún proveedor de IA utilizable para la revisión.".to_owned(),
                        None,
                    )
                })?;
                let base = self.review_backend().unwrap_or_else(|| {
                    Arc::new(self.review_cli_backend(
                        svc,
                        &st,
                        provider_id,
                        run,
                        &source_commit,
                        effort,
                    ))
                });
                (base, format!("cli:{}", provider_id.binary_name()))
            };

        let review_settings = st.profile().review.clone();
        let ctx = ReviewContext {
            pr_id: id,
            source_commit: source_commit.clone(),
            iteration_id: None,
            title: detail.summary.title.clone(),
            description: detail.description.clone(),
            work_items,
            files: patches,
            policies: detail.policies.clone(),
            builds: review_checks.builds,
            statuses: review_checks.statuses,
            builds_unknown_reason: review_checks.builds_unknown_reason,
            statuses_unknown_reason: review_checks.statuses_unknown_reason,
            merge_conflicts: detail.summary.merge_status == MergeStatus::Conflicts,
            locale,
            custom_instructions: options.custom_instructions.clone(),
            backend_label,
            options: ReviewOptions {
                include_nits: options.include_nits,
                max_total_input_tokens: u32::MAX,
                max_files: review_settings.max_files,
                max_concurrency: review_concurrency(usa_http, review_settings.concurrency),
                ..ReviewOptions::default()
            },
        };

        // Progreso por evento + `fileStarted` desde las cabeceras del prompt del bloque.
        let events = ReviewEvents {
            core: self.clone(),
            tab_id: tab_id.to_owned(),
            review_id: format!("rev-{}", run.op_id),
            contadores: Arc::default(),
        };
        let backend = ReportingBackend {
            inner: base,
            events: events.clone(),
        };

        match ariadna_review::pipeline::run(ctx, &backend, &events, &run.token).await {
            Ok(mut report) => {
                filtrar_min_severidad(&mut report, options.min_severity);
                // Cancelada a mitad no se persiste: no pisa el último informe completo.
                if !run.token.is_cancelled() {
                    if let Some(remote) = self.pr_remote(tab_id).await?.0 {
                        if let Err(e) = self.inner.pr_review.save(&remote.fetch_url, &report) {
                            eprintln!("no se pudo guardar el informe de revisión: {e:?}");
                        }
                    }
                }
                let cancelada = run.token.is_cancelled();
                let motivo = if cancelada {
                    "revisión cancelada".to_owned()
                } else {
                    report
                        .partial_reason
                        .clone()
                        .unwrap_or_else(|| "algún bloque de ficheros no se pudo revisar".to_owned())
                };
                events.finished(
                    !report.partial,
                    report
                        .partial
                        .then(|| ApiError::ai_review_partial(Some(motivo))),
                );
                let changes = changes_de(&detail.files);
                Ok(proyectar(&report, &changes, false))
            }
            Err(e) => {
                let error = review_error(e);
                events.finished(false, Some(error.clone()));
                Err(error)
            }
        }
    }

    /// `ai_review_cancel`: cancela la revisión en curso de la pestaña (su ranura). `true`
    /// si había algo que cancelar. No toca las generaciones de commit de la misma pestaña.
    pub fn ai_review_cancel(&self, tab_id: &str) -> ApiResult<bool> {
        self.live(tab_id)?;
        Ok(self.ai().cancel_keyed(tab_id, SLOT_REVIEW))
    }

    /// `ai_review_get`: el último informe guardado de esa PR (clave: fetch_url del remoto),
    /// sin llamar a la IA. `stale: true` si la PR avanzó a otro `sourceCommit`.
    pub async fn ai_review_get(&self, tab_id: &str, id: u64) -> ApiResult<Option<AiReviewReport>> {
        let c = self.pr_ctx(tab_id).await?;
        let Some(remote) = self.pr_remote(tab_id).await?.0 else {
            return Ok(None);
        };
        let Some(stored) = self.inner.pr_review.load(&remote.fetch_url, id)? else {
            return Ok(None);
        };
        // El commit actual de la PR decide si el informe guardado quedó obsoleto.
        let detail = c.provider.detail(id).await?;
        let stale = !stored.report.source_commit.is_empty()
            && detail
                .source_commit
                .as_deref()
                .is_some_and(|actual| actual != stored.report.source_commit);
        let changes = changes_de(&detail.files);
        Ok(Some(proyectar(&stored.report, &changes, stale)))
    }

    /// El `CliBackend` de la revisión: CLI configurado, con el tope y el directorio aislado
    /// del perfil, y la cancelación de la ranura (mata el proceso en vuelo).
    fn review_cli_backend(
        &self,
        svc: &AiService,
        st: &super::ai::StoredAi,
        id: ProviderId,
        run: &Run,
        source_commit: &str,
        effort: Option<ReasoningEffort>,
    ) -> CliBackend {
        let provider = svc.provider_with(id, st, effort);
        let profile = svc.call_profile(st);
        let mut ctx = CallContext::new(source_commit.to_owned()).with_cancel(run.token.clone());
        ctx.config_dir = profile.config_dirs.get(&id).cloned();
        ctx.max_context_bytes = Some(profile.max_context_bytes);
        CliBackend::with_context(provider, ctx)
    }

    /// Doble del backend LLM instalado por las pruebas, si lo hay.
    fn review_backend(&self) -> Option<Arc<dyn LlmBackend>> {
        #[cfg(test)]
        {
            self.inner
                .review_backend
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        }
        #[cfg(not(test))]
        {
            None
        }
    }

    /// Instala el doble del backend LLM de la revisión (pruebas).
    #[cfg(test)]
    pub(crate) fn set_review_backend(&self, backend: Arc<dyn LlmBackend>) {
        *self
            .inner
            .review_backend
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(backend);
    }
}

/// Endpoint HTTP activo de la revisión. El CLI devuelve `None`; un ajuste HTTP incompleto
/// falla antes de descargar nada o enviar el diff.
pub(crate) fn selected_http_endpoint(
    settings: &ReviewSettings,
) -> Result<Option<HttpEndpoint>, AiError> {
    if settings.backend == ReviewBackend::Cli {
        return Ok(None);
    }
    let id = settings.active_endpoint.as_deref().ok_or_else(|| {
        AiError::InvalidEndpoint("no hay un endpoint HTTP activo para la revisión".into())
    })?;
    let endpoint = settings
        .endpoints
        .iter()
        .find(|endpoint| endpoint.id == id)
        .ok_or_else(|| {
            AiError::InvalidEndpoint(format!("el endpoint activo «{id}» ya no existe"))
        })?;
    endpoint.validate()?;
    if endpoint.backend != settings.backend {
        return Err(AiError::InvalidEndpoint(
            "el backend activo no coincide con el tipo del endpoint".into(),
        ));
    }
    Ok(Some(endpoint.clone()))
}

// --- progreso (§3.9) -------------------------------------------------------------------------

/// Contadores compartidos entre el progreso y el backend que reporta `fileStarted`.
#[derive(Default)]
struct Contadores {
    tokens_in: AtomicU64,
    tokens_out: AtomicU64,
    done: AtomicU32,
    total: AtomicU32,
}

/// [`ReviewProgress`] que emite `AppEvent::AiReview` por cada fase, bloque, tanda de
/// comentarios validados y llamada al modelo.
#[derive(Clone)]
struct ReviewEvents {
    core: AppCore,
    tab_id: String,
    review_id: String,
    contadores: Arc<Contadores>,
}

impl ReviewEvents {
    fn emit(&self, kind: AiReviewEventKind) {
        self.core.emit(AppEvent::AiReview(AiReviewEvent {
            tab_id: self.tab_id.clone(),
            review_id: self.review_id.clone(),
            kind,
        }));
    }

    /// `fileStarted` con las rutas del bloque que empieza (las saca el backend del prompt).
    fn file_started(&self, paths: &[String]) {
        if paths.is_empty() {
            return;
        }
        let done = self.contadores.done.load(Ordering::Relaxed);
        let total = self.contadores.total.load(Ordering::Relaxed);
        self.emit(AiReviewEventKind::FileStarted {
            paths: paths.to_vec(),
            done,
            total,
        });
    }

    /// Fin de la revisión, también en error (`AI_REVIEW_PARTIAL` es informativo).
    fn finished(&self, ok: bool, error: Option<ApiError>) {
        self.emit(AiReviewEventKind::Finished { ok, error });
    }
}

impl ReviewProgress for ReviewEvents {
    fn phase(&self, phase: Phase) {
        let phase = match phase {
            Phase::Collect => AiReviewPhase::Collect,
            Phase::Checks => AiReviewPhase::Checks,
            Phase::Review => AiReviewPhase::Review,
            Phase::Synthesis => AiReviewPhase::Synthesis,
            Phase::Done => AiReviewPhase::Done,
        };
        self.emit(AiReviewEventKind::Phase { phase });
    }

    fn files_activity(&self, paths: &[String], done: usize, total: usize, failed: bool) {
        let (done, total) = (done as u32, total as u32);
        self.contadores.done.store(done, Ordering::Relaxed);
        self.contadores.total.store(total, Ordering::Relaxed);
        let paths = paths.to_vec();
        self.emit(if failed {
            AiReviewEventKind::FileFailed { paths, done, total }
        } else {
            AiReviewEventKind::FileDone { paths, done, total }
        });
    }

    fn partial_comments(&self, comments: &[ReviewComment]) {
        if comments.is_empty() {
            return;
        }
        self.emit(AiReviewEventKind::PartialComments {
            comments: comments.iter().map(comentario_ipc).collect(),
        });
    }

    fn tokens(&self, input: u32, output: u32) {
        let input = self
            .contadores
            .tokens_in
            .fetch_add(u64::from(input), Ordering::Relaxed)
            + u64::from(input);
        let output = self
            .contadores
            .tokens_out
            .fetch_add(u64::from(output), Ordering::Relaxed)
            + u64::from(output);
        self.emit(AiReviewEventKind::Tokens { input, output });
    }
}

/// Backend que envuelve al real para emitir `fileStarted` justo antes de revisar cada
/// bloque: las rutas van en las cabeceras `### ruta (…)` del prompt del bloque. La llamada
/// de síntesis no las lleva, así que no emite nada.
struct ReportingBackend {
    inner: Arc<dyn LlmBackend>,
    events: ReviewEvents,
}

#[async_trait]
impl LlmBackend for ReportingBackend {
    async fn complete_raw(&self, req: LlmRequest) -> Result<String, AiError> {
        let paths: Vec<String> = req
            .prompt
            .lines()
            .filter_map(|l| l.strip_prefix("### "))
            .map(|l| l.split(" (").next().unwrap_or(l).to_owned())
            .collect();
        if !paths.is_empty() {
            self.events.file_started(&paths);
        }
        self.inner.complete_raw(req).await
    }
}

// --- proyección y utilidades -----------------------------------------------------------------

/// Archivos del diff que vería el diálogo de consentimiento: los sensibles y los que no
/// traen parche no se envían nunca, así que se cuentan como excluidos.
fn consent_preview(patches: &[FilePatch]) -> (Vec<AiPreviewFile>, usize, usize) {
    let mut files = Vec::new();
    let mut excluded = 0usize;
    let mut bytes = 0usize;
    for p in patches {
        let path = p.change.path.as_str();
        if is_sensitive_path(path) || p.patch.is_none() {
            excluded += 1;
            continue;
        }
        let len = p.patch.as_deref().map_or(0, str::len);
        bytes += len;
        files.push(AiPreviewFile {
            path: GitPath::new(path.as_bytes().to_vec()),
            bytes: len,
        });
    }
    (files, excluded, bytes)
}

/// Idioma de los comentarios: el pedido por la UI y, si no, el de sus ajustes («system»
/// se resuelve del entorno del proceso). Decisión 5 de §8.4.
fn resolve_locale(pedida: Option<&str>, ajuste: &str) -> String {
    if let Some(pasada) = pedida {
        let primera = pasada.split(['-', '_']).next().unwrap_or(pasada);
        match primera {
            "en" => return "en".to_owned(),
            "es" => return "es".to_owned(),
            _ => {}
        }
    }
    match ajuste {
        "en" => "en".to_owned(),
        "es" => "es".to_owned(),
        _ => locale_del_sistema(),
    }
}

/// «system»: el idioma del entorno (`LC_ALL`, `LANG`…); «es» si no se puede saber.
fn locale_del_sistema() -> String {
    for clave in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
        if let Ok(valor) = std::env::var(clave) {
            let valor = valor.to_ascii_lowercase();
            if valor.starts_with("en") {
                return "en".to_owned();
            }
            if valor.starts_with("es") {
                return "es".to_owned();
            }
        }
    }
    "es".to_owned()
}

/// Orden de severidad, de `nit` (0) a `critical` (3).
fn orden_severidad(s: &Severity) -> u8 {
    match s {
        Severity::Critical => 3,
        Severity::Major => 2,
        Severity::Minor => 1,
        Severity::Nit => 0,
    }
}

fn orden_severidad_ipc(s: &AiReviewSeverity) -> u8 {
    match s {
        AiReviewSeverity::Critical => 3,
        AiReviewSeverity::Major => 2,
        AiReviewSeverity::Minor => 1,
        AiReviewSeverity::Nit => 0,
    }
}

/// Deja solo los comentarios de la severidad mínima pedida y recalcula el contador de
/// cada fichero (el pipeline ya quitó los `nit` cuando no se pidieron).
fn filtrar_min_severidad(report: &mut ReviewReport, minima: AiReviewSeverity) {
    let minima = orden_severidad_ipc(&minima);
    if report
        .comments
        .iter()
        .all(|c| orden_severidad(&c.severity) >= minima)
    {
        return;
    }
    report
        .comments
        .retain(|c| orden_severidad(&c.severity) >= minima);
    for w in &mut report.files {
        w.comments_count = report.comments.iter().filter(|c| c.path == w.path).count() as u32;
    }
}

/// Mapa de ruta → (adiciones, borrados) a partir de los cambios de la PR.
fn changes_de(files: &[ariadna_hosting::PrFileChange]) -> Changes {
    files
        .iter()
        .map(|f| (f.path.clone(), (f.additions, f.deletions)))
        .collect()
}

/// Proyección IPC del informe del pipeline (§3.6): misma información, formas del contrato
/// de `docs/ipc.md` y de `prReviewTypes.ts`.
fn proyectar(report: &ReviewReport, changes: &Changes, stale: bool) -> AiReviewReport {
    let comentario = |c: &ReviewComment| comentario_ipc(c);
    AiReviewReport {
        id: report.id.clone(),
        pr_id: report.pr_id,
        source_commit: report.source_commit.clone(),
        iteration_id: report.iteration_id,
        created_at: report.created_at,
        backend: report.backend.clone(),
        partial: report.partial,
        stale,
        checks: AiReviewCheckVerdict {
            status: match report.checks.status {
                CheckVerdictStatus::Pass => AiReviewVerdict::Pass,
                CheckVerdictStatus::Fail => AiReviewVerdict::Fail,
                CheckVerdictStatus::Pending => AiReviewVerdict::Pending,
                CheckVerdictStatus::Unknown => AiReviewVerdict::Unknown,
            },
            azure: report.checks.azure.clone(),
            builds: report
                .checks
                .builds
                .iter()
                .map(|b| AiReviewBuild {
                    id: b.id,
                    name: b.definition_name.clone(),
                    status: b.status,
                    url: b.url.clone(),
                    failed_task: b.failed_task.clone(),
                })
                .collect(),
            local: report
                .checks
                .local
                .iter()
                .map(|l| AiReviewLocalCheck {
                    id: l.id.clone(),
                    name: l.title.clone(),
                    status: if l.id == "builds-unknown" || l.id == "statuses-unknown" {
                        AiReviewVerdict::Unknown
                    } else if orden_severidad(&l.severity) >= 2 {
                        AiReviewVerdict::Fail
                    } else {
                        AiReviewVerdict::Pending
                    },
                    detail: l.detail.clone(),
                })
                .collect(),
            ai_blocking: report.checks.ai_blocking,
        },
        synthesis: AiReviewSynthesis {
            summary: report.synthesis.summary.clone(),
            risk_level: match report.synthesis.risk_level {
                RiskLevel::Low => AiReviewRisk::Low,
                RiskLevel::Medium => AiReviewRisk::Medium,
                RiskLevel::High => AiReviewRisk::High,
            },
            intent_matches: match report.synthesis.intent_matches {
                IntentMatch::Yes => AiReviewIntentMatch::Yes,
                IntentMatch::Partial => AiReviewIntentMatch::Partial,
                IntentMatch::No => AiReviewIntentMatch::No,
                IntentMatch::Unknown => AiReviewIntentMatch::Unknown,
            },
            intent_notes: (!report.synthesis.intent_notes.trim().is_empty())
                .then(|| report.synthesis.intent_notes.clone()),
            walkthrough_groups: report
                .synthesis
                .walkthrough_groups
                .iter()
                .map(|g| AiReviewWalkthroughGroup {
                    title: g.title.clone(),
                    paths: g.paths.clone(),
                })
                .collect(),
            missing_tests: report
                .synthesis
                .missing_tests
                .iter()
                .map(|m| AiReviewMissingTest {
                    area: m.area.clone(),
                    why: m.why.clone(),
                })
                .collect(),
            highlights: report.synthesis.highlights.clone(),
        },
        files: report
            .files
            .iter()
            .map(|w| {
                let (additions, deletions) = changes.get(&w.path).copied().unwrap_or((None, None));
                AiReviewFileWalkthrough {
                    path: w.path.clone(),
                    // Los omitidos explican su motivo en el propio walkthrough.
                    walkthrough: if w.walkthrough.trim().is_empty() {
                        w.omitted_reason.clone().unwrap_or_default()
                    } else {
                        w.walkthrough.clone()
                    },
                    change_kind: w.change_kind.map(|k| match k {
                        ChangeKind::Feature => AiReviewChangeKind::Feature,
                        ChangeKind::Fix => AiReviewChangeKind::Fix,
                        ChangeKind::Refactor => AiReviewChangeKind::Refactor,
                        ChangeKind::Test => AiReviewChangeKind::Test,
                        ChangeKind::Docs => AiReviewChangeKind::Docs,
                        ChangeKind::Config => AiReviewChangeKind::Config,
                        ChangeKind::Chore => AiReviewChangeKind::Chore,
                    }),
                    additions,
                    deletions,
                    status: match w.status {
                        WalkthroughStatus::Ok => AiReviewWalkthroughStatus::Reviewed,
                        WalkthroughStatus::Partial => AiReviewWalkthroughStatus::Truncated,
                        WalkthroughStatus::Failed => AiReviewWalkthroughStatus::Failed,
                    },
                }
            })
            .collect(),
        comments: report.comments.iter().map(comentario).collect(),
        stats: AiReviewStats {
            files: report.stats.files,
            blocks: report.stats.chunks,
            input_tokens: report.stats.tokens_in,
            output_tokens: report.stats.tokens_out,
            duration_ms: report.stats.duration_ms,
            truncated: report.stats.truncated > 0,
        },
        excluded: report.excluded.clone(),
    }
}

/// Un comentario del pipeline a su forma IPC.
fn comentario_ipc(c: &ReviewComment) -> AiReviewComment {
    AiReviewComment {
        id: c.id.clone(),
        path: c.path.clone(),
        side: match c.side {
            ariadna_hosting::DiffSide::New => AiReviewSide::New,
            ariadna_hosting::DiffSide::Old => AiReviewSide::Old,
        },
        // Sin ancla las líneas no existen en el diff: comentario general del fichero.
        start_line: c.anchor.as_ref().map(|_| c.start_line),
        end_line: c.anchor.as_ref().map(|_| c.end_line),
        anchor: c.anchor.clone().map(|a| ThreadAnchor {
            path: a.path,
            line: a.line,
            side: a.side,
        }),
        on_context: c.on_context,
        category: match c.category {
            Category::Bug => AiReviewCategory::Bug,
            Category::Logic => AiReviewCategory::Logic,
            Category::Security => AiReviewCategory::Security,
            Category::Performance => AiReviewCategory::Performance,
            Category::Tests => AiReviewCategory::Tests,
            Category::Style => AiReviewCategory::Style,
            Category::Maintainability => AiReviewCategory::Maintainability,
            Category::Docs => AiReviewCategory::Docs,
        },
        severity: match c.severity {
            Severity::Critical => AiReviewSeverity::Critical,
            Severity::Major => AiReviewSeverity::Major,
            Severity::Minor => AiReviewSeverity::Minor,
            Severity::Nit => AiReviewSeverity::Nit,
        },
        title: c.title.clone(),
        body: c.body.clone(),
        suggestion: c.suggestion.as_ref().map(|s| AiReviewSuggestion {
            replacement: s.replacement.clone(),
            language: s.language.clone(),
        }),
        confidence: c.confidence,
    }
}

/// Error del pipeline al código estable del contrato (sin crear códigos nuevos):
/// `AI_REVIEW_TOO_LARGE` tal cual; el resto cae en los ya existentes.
pub(crate) fn review_error(e: ReviewError) -> ApiError {
    match e {
        ReviewError::TooLarge => ApiError::ai_review_too_large(None),
        ReviewError::Cancelled => ApiError::new(
            "CANCELLED",
            "La revisión se canceló antes de validar ningún bloque.".to_owned(),
            None,
        ),
        ReviewError::BadOutput(m) => ApiError::new(
            "AI_BAD_OUTPUT",
            format!("La respuesta del modelo no es utilizable: {m}"),
            Some(m),
        ),
        ReviewError::Backend(m) => ApiError::new(
            "COMMAND_FAILED",
            format!("El backend de IA falló durante la revisión: {m}"),
            Some(m),
        ),
        ReviewError::BackendError(error) => error.into(),
    }
}
