//! Revisión de pull requests con IA (alpha.18): los comandos de `pr_review_ops.rs`
//! contra un proveedor de hosting falso (como `pull_requests.rs`) y un backend LLM
//! falso. Nada toca la red ni lanza un CLI real: el «claude» configurado existe para
//! que el plan de IA lo encuentre, pero el doble del backend lo sustituye.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ariadna_ai::resolve::SearchEnv;
use ariadna_ai::{
    AiError, HttpEndpoint, JsonMode, LlmBackend, LlmRequest, ProviderId, ReviewBackend,
    ReviewSettings,
};
use ariadna_hosting::{
    Capabilities, CheckStatus, CompleteOptions, FilePatch, FileStatus, HostingError, HostingResult,
    ListQuery, MergeStatus, MergeStrategy, NewPullRequest, NewThread, PolicyCheck, PrCommit,
    PrFileChange, PrState, PrUser, Provider, PullRequestDetail, PullRequestPage,
    PullRequestProvider, PullRequestSummary, RemoteInfo, ReviewThread, Vote, WorkItemRef,
};
use async_trait::async_trait;

use super::*;
use crate::core::ai::SLOT_REVIEW;
use crate::core::api::{
    AiReviewEvent, AiReviewEventKind, AiReviewPhase, AiReviewVerdict, AiReviewWalkthroughStatus,
};
use crate::core::pr_ops::PrReviewExtras;
use crate::core::pr_review_ops::{review_concurrency, review_error, selected_http_endpoint};
use crate::core::{PrProviderFactory, StoredReport};

// --- dobles -----------------------------------------------------------------------------------

/// Cambio de un fichero modificado con una línea añadida y otra borrada.
fn cambio(path: &str) -> PrFileChange {
    PrFileChange {
        path: path.to_owned(),
        old_path: None,
        status: FileStatus::Modified,
        additions: Some(1),
        deletions: Some(1),
        binary: false,
    }
}

fn http_review_settings() -> ariadna_ai::ReviewSettings {
    use ariadna_ai::{HttpEndpoint, JsonMode, ReviewBackend, ReviewSettings};
    ReviewSettings {
        backend: ReviewBackend::OpenAiCompat,
        endpoints: vec![HttpEndpoint {
            id: "nan".into(),
            label: "NaN".into(),
            backend: ReviewBackend::OpenAiCompat,
            base_url: "https://api.nan.builders/v1".into(),
            model: "modelo".into(),
            requires_api_key: false,
            json_mode: JsonMode::Schema,
            max_output_tokens: 512,
        }],
        active_endpoint: Some("nan".into()),
        ..ReviewSettings::default()
    }
}

/// Fichero `src/fXX.rs` con una línea añadida de la longitud pedida (para forzar varios
/// bloques cuando hace falta).
fn fichero(path: &str, patch: &str) -> FilePatch {
    FilePatch {
        change: cambio(path),
        patch: Some(patch.to_owned()),
        omitted: None,
    }
}

fn grande(i: usize, longitud: usize) -> FilePatch {
    let contenido = format!("let dato_{i} = \"{}\";", "x".repeat(longitud));
    fichero(
        &format!("src/f{i:02}.rs"),
        &format!("--- a/src/f{i:02}.rs\n+++ b/src/f{i:02}.rs\n@@ -1 +1 @@\n-vieja\n+{contenido}\n"),
    )
}

/// Proveedor de hosting de mentira (Azure DevOps, con `ai_review`): detalle y diff de
/// datos fijos; el `sourceCommit` se puede mover para probar el estado obsoleto.
struct FakeHost {
    patches: Mutex<Vec<FilePatch>>,
    source_commit: Mutex<String>,
    calls: Mutex<Vec<String>>,
}

impl FakeHost {
    fn new(patches: Vec<FilePatch>) -> Arc<Self> {
        Arc::new(Self {
            patches: Mutex::new(patches),
            source_commit: Mutex::new("abc123".to_owned()),
            calls: Mutex::new(Vec::new()),
        })
    }

    fn rec(&self, what: &str) {
        self.calls.lock().unwrap().push(what.to_owned());
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

fn usuario(login: &str) -> PrUser {
    PrUser {
        id: format!("id-{login}"),
        display_name: login.to_uppercase(),
        login: login.to_owned(),
    }
}

fn resumen(id: u64) -> PullRequestSummary {
    PullRequestSummary {
        id,
        title: format!("Añade el módulo {id}"),
        author: usuario("ana"),
        source_branch: "feature/x".into(),
        target_branch: "main".into(),
        state: PrState::Active,
        is_draft: false,
        created_at: "2026-11-01T10:00:00Z".into(),
        updated_at: Some("2026-11-02T10:00:00Z".into()),
        reviewers: vec![],
        checks: None,
        merge_status: MergeStatus::Clean,
        web_url: format!("https://example.test/pr/{id}"),
    }
}

#[async_trait]
impl PullRequestProvider for FakeHost {
    fn provider(&self) -> Provider {
        Provider::AzureDevOps
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            provider: Provider::AzureDevOps,
            votes: vec![Vote::Approve, Vote::Reject],
            strategies: vec![MergeStrategy::Merge, MergeStrategy::Squash],
            auto_complete: true,
            resolve_threads: true,
            work_items: true,
            draft: true,
            ai_review: true,
        }
    }
    async fn current_user(&self) -> HostingResult<PrUser> {
        Ok(usuario("yo"))
    }
    async fn list(&self, q: &ListQuery) -> HostingResult<PullRequestPage> {
        self.rec("list");
        Ok(PullRequestPage {
            items: vec![resumen(5)],
            page: q.page,
            has_more: false,
        })
    }
    async fn summary(&self, id: u64) -> HostingResult<PullRequestSummary> {
        self.rec("summary");
        Ok(resumen(id))
    }
    async fn detail(&self, id: u64) -> HostingResult<PullRequestDetail> {
        self.rec("detail");
        let patches = self.patches.lock().unwrap().clone();
        Ok(PullRequestDetail {
            summary: resumen(id),
            description: "Una descripción suficientemente larga de la pull request.".into(),
            policies: vec![PolicyCheck {
                name: "Build".into(),
                status: CheckStatus::Passing,
                blocking: Some(true),
                url: None,
                kind: Some("Build".into()),
                build_id: Some(42),
            }],
            work_items: vec![WorkItemRef {
                id: 7,
                url: Some("https://example.test/wi/7".into()),
                title: Some("Arreglar el login".into()),
                state: Some("Active".into()),
                work_item_type: Some("Bug".into()),
                description: None,
                acceptance_criteria: None,
            }],
            commits: vec![PrCommit {
                sha: "abc".into(),
                subject: "feat".into(),
                author: "Ana".into(),
                date: None,
            }],
            files: patches.iter().map(|p| p.change.clone()).collect(),
            source_commit: Some(self.source_commit.lock().unwrap().clone()),
            target_commit: None,
            checkout_ref: "refs/heads/feature/x".into(),
            is_fork: false,
            auto_complete: false,
            merge_detail: Some("clean".into()),
        })
    }
    async fn create(&self, _new: &NewPullRequest) -> HostingResult<PullRequestDetail> {
        self.rec("create");
        Ok(self.detail(10).await?)
    }
    async fn close(&self, id: u64) -> HostingResult<PullRequestDetail> {
        self.rec("close");
        Ok(self.detail(id).await?)
    }
    async fn reopen(&self, id: u64) -> HostingResult<PullRequestDetail> {
        self.rec("reopen");
        Ok(self.detail(id).await?)
    }
    async fn diff(&self, id: u64) -> HostingResult<Vec<FilePatch>> {
        self.rec(&format!("diff {id}"));
        Ok(self.patches.lock().unwrap().clone())
    }
    async fn threads(&self, _id: u64) -> HostingResult<Vec<ReviewThread>> {
        Ok(Vec::new())
    }
    async fn create_thread(&self, _id: u64, _t: &NewThread) -> HostingResult<ReviewThread> {
        Err(HostingError::Invalid {
            message: "sin hilos en el doble".into(),
        })
    }
    async fn reply(&self, _id: u64, _t: &str, _b: &str) -> HostingResult<ReviewThread> {
        Err(HostingError::Invalid {
            message: "sin hilos en el doble".into(),
        })
    }
    async fn set_thread_resolved(
        &self,
        _id: u64,
        _t: &str,
        _r: bool,
    ) -> HostingResult<ReviewThread> {
        Err(HostingError::Invalid {
            message: "sin hilos en el doble".into(),
        })
    }
    async fn vote(&self, _id: u64, _v: Vote, _c: Option<&str>) -> HostingResult<PullRequestDetail> {
        Err(HostingError::Invalid {
            message: "sin votos en el doble".into(),
        })
    }
    async fn complete(&self, _id: u64, _o: &CompleteOptions) -> HostingResult<PullRequestDetail> {
        Err(HostingError::Invalid {
            message: "sin completar en el doble".into(),
        })
    }
}

/// Extras de revisión de mentira: fallan con `AUTH` (sin scope de Work Items), que es la
/// degradación honesta que debe tolerar la revisión.
struct FakeExtras {
    host: Arc<FakeHost>,
}

#[async_trait]
impl PrReviewExtras for FakeExtras {
    async fn work_item_details(&self, ids: &[u64]) -> HostingResult<Vec<WorkItemRef>> {
        self.host.rec(&format!("work_items {}", ids.len()));
        Err(HostingError::Auth {
            message: "Sin permiso para leer work items".to_owned(),
            missing_permission: Some("work_items=read".to_owned()),
        })
    }
}

struct FakeFactory {
    host: Arc<FakeHost>,
}

impl PrProviderFactory for FakeFactory {
    fn supports(&self, info: &RemoteInfo) -> bool {
        info.provider.supports_in_app_pull_requests() || !info.is_complete()
    }

    fn provider(
        &self,
        _info: &RemoteInfo,
        _git: &Path,
    ) -> HostingResult<Arc<dyn PullRequestProvider>> {
        Ok(self.host.clone())
    }

    fn review_extras(
        &self,
        _info: &RemoteInfo,
        _git: &Path,
    ) -> HostingResult<Option<Arc<dyn PrReviewExtras>>> {
        Ok(Some(Arc::new(FakeExtras {
            host: self.host.clone(),
        })))
    }
}

/// Backend LLM de mentira: registra los prompts (para comprobar qué se envió), puede
/// responder con una línea fuera del diff y puede cancelar la revisión en la llamada K.
struct FakeLlm {
    prompts: Mutex<Vec<String>>,
    llamadas: AtomicUsize,
    fuera_de_rango: AtomicBool,
    cancelar_en: Option<usize>,
    error_en: Option<usize>,
    error: Option<AiError>,
    core: AppCore,
    tab: String,
}

impl FakeLlm {
    fn prompts(&self) -> Vec<String> {
        self.prompts.lock().unwrap().clone()
    }
}

/// Resumen de la síntesis válida que devuelve el doble LLM.
const SINTESIS_RESUMEN: &str = "La revisión resume el cambio de la PR.";
const SINTESIS_JSON: &str = r#"{"schemaVersion":1,"summary":"La revisión resume el cambio de la PR.","riskLevel":"low","intentMatches":"yes","intentNotes":"Cumple lo declarado.","walkthroughGroups":[],"missingTests":[],"highlights":[]}"#;

/// JSON de `file-review` válido para las rutas `### ` que aparecen en el prompt, con un
/// comentario anclado en la línea 1 (añadida) por fichero.
fn json_desde_prompt(prompt: &str) -> String {
    let rutas: Vec<&str> = prompt
        .lines()
        .filter_map(|l| l.strip_prefix("### "))
        .map(|l| l.split(" (").next().unwrap_or(l))
        .collect();
    let files: Vec<String> = rutas
        .iter()
        .map(|p| {
            format!(
                r#"{{"path":"{p}","walkthrough":"cambia {p}","changeKind":"feature","comments":[{{"side":"new","startLine":1,"endLine":1,"category":"bug","severity":"major","title":"problema en {p}","body":"detalle del problema","confidence":0.9}}]}}"#
            )
        })
        .collect();
    format!(r#"{{"schemaVersion":1,"files":[{}]}}"#, files.join(","))
}

#[async_trait]
impl LlmBackend for FakeLlm {
    async fn complete_raw(&self, req: LlmRequest) -> Result<String, AiError> {
        let n = self.llamadas.fetch_add(1, Ordering::SeqCst) + 1;
        self.prompts.lock().unwrap().push(req.prompt.clone());
        if let Some(k) = self.cancelar_en {
            if n == k {
                // Cancela solo la ranura de la revisión, como haría el botón.
                self.core.ai().cancel_keyed(&self.tab, SLOT_REVIEW);
            }
        }
        if self.error_en == Some(n) {
            if let Some(error) = &self.error {
                return Err(error.clone());
            }
        }
        if req.prompt.contains("AriadnaReviewSynthesis") {
            return Ok(SINTESIS_JSON.into());
        }
        if self.fuera_de_rango.load(Ordering::Relaxed) {
            return Ok(r#"{"schemaVersion":1,"files":[{"path":"src/f00.rs","walkthrough":"cambia","changeKind":"fix","comments":[{"side":"new","startLine":999,"endLine":999,"category":"bug","severity":"major","title":"linea inventada","body":"el modelo se fue","confidence":0.9}]}]}"#.into());
        }
        Ok(json_desde_prompt(&req.prompt))
    }
}

/// Configuración del doble LLM.
#[derive(Default)]
struct LlmCfg {
    fuera_de_rango: bool,
    cancelar_en: Option<usize>,
    error_en: Option<usize>,
    error: Option<AiError>,
}

/// Escribe un CLI falso: basta con que exista para que el plan de IA lo encuentre (el
/// doble del backend evita lanzarlo). Es `codex` porque el remoto de Azure DevOps activa
/// el perfil Empresa (regla `dev.azure.com`), que solo habilita Codex y Copilot.
fn fake_cli(dir: &Path, nombre: &str) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(nombre);
    std::fs::write(&path, "#!/bin/sh\necho \"fake 9.9.9\"\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

struct Setup {
    env: Env,
    tab: String,
    host: Arc<FakeHost>,
    llm: Arc<FakeLlm>,
    repo: PathBuf,
}

/// Repo con remoto de Azure DevOps, `claude` falso configurado, proveedor de hosting
/// falso y doble del backend LLM instalado.
async fn setup(files: Vec<FilePatch>, cfg: LlmCfg) -> Setup {
    let env = Env::new();
    let repo = env.repo("r");
    // Remoto de Azure DevOps: activa la regla repo → perfil Empresa, así que el CLI
    // configurado es `codex` (Empresa solo habilita Codex y Copilot).
    env.git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://org.visualstudio.com/proj/_git/app",
        ],
    );
    let bin = fake_cli(&env.root.join("bin"), "codex");
    env.core.inner.ai.set_search_env(SearchEnv::default());
    env.core
        .ai_update_settings(crate::core::api::AiSettingsPatch {
            binary_path: Some(crate::core::api::BinaryPathPatch {
                id: "codex".into(),
                path: Some(bin.to_string_lossy().into_owned()),
            }),
            ..crate::core::api::AiSettingsPatch::default()
        })
        .await
        .unwrap();
    let tab = env.open(&repo).await;
    let host = FakeHost::new(files);
    env.core
        .set_pr_factory(Arc::new(FakeFactory { host: host.clone() }));
    let llm = Arc::new(FakeLlm {
        prompts: Mutex::new(Vec::new()),
        llamadas: AtomicUsize::new(0),
        fuera_de_rango: AtomicBool::new(cfg.fuera_de_rango),
        cancelar_en: cfg.cancelar_en,
        error_en: cfg.error_en,
        error: cfg.error,
        core: env.core.clone(),
        tab: tab.clone(),
    });
    env.core.set_review_backend(llm.clone());
    Setup {
        env,
        tab,
        host,
        llm,
        repo,
    }
}

/// Eventos `ai-review-progress` recogidos por el colector.
fn eventos_review(env: &Env) -> Vec<AiReviewEvent> {
    env.sink
        .all()
        .into_iter()
        .filter_map(evento_review)
        .collect()
}

fn evento_review(e: AppEvent) -> Option<AiReviewEvent> {
    match e {
        AppEvent::AiReview(e) => Some(e),
        _ => None,
    }
}

// --- tests ------------------------------------------------------------------------------------

/// Una revisión de un fixture de 12 ficheros produce un informe con resumen, walkthrough
/// de 12 ficheros y comentarios anclados válidos; los eventos de progreso acompañan y la
/// revisión sigue aunque el detalle de work items falle por permisos.
#[tokio::test]
async fn doce_ficheros_producen_informe_con_resumen_y_comentarios_anclados() {
    let files: Vec<FilePatch> = (0..12).map(|i| grande(i, 20)).collect();
    let s = setup(files, LlmCfg::default()).await;

    // Consentimiento con el texto propio de la revisión (Purpose::PullRequestReview).
    assert_eq!(s.env.prompter.count(), 0);
    let report = s
        .env
        .core
        .ai_review_pull_request(&s.tab, 5, None)
        .await
        .unwrap();
    assert_eq!(s.env.prompter.count(), 1);
    assert!(s.env.prompter.last().message.contains("revisión"));

    assert!(!report.partial);
    assert!(!report.stale);
    assert_eq!(report.backend, "cli:codex");
    assert_eq!(report.pr_id, 5);
    assert_eq!(report.source_commit, "abc123");
    assert_eq!(report.synthesis.summary, SINTESIS_RESUMEN);
    assert_eq!(report.files.len(), 12, "walkthrough de los 12 ficheros");
    assert!(report
        .files
        .iter()
        .all(|w| w.status == AiReviewWalkthroughStatus::Reviewed));
    assert_eq!(report.comments.len(), 12);
    for c in &report.comments {
        let a = c.anchor.as_ref().expect("anclado al diff");
        assert_eq!(a.line, 1);
        assert_eq!(a.side, ariadna_hosting::DiffSide::New);
        assert_eq!(c.start_line, Some(1));
        assert_eq!(c.end_line, Some(1));
        assert!(!c.on_context);
        assert_eq!(c.id.len(), 16);
    }
    assert_eq!(report.stats.files, 12);
    assert!(report.stats.blocks >= 1);
    assert!(report.stats.input_tokens > 0 && report.stats.output_tokens > 0);
    assert!(report.excluded.is_empty());

    // El detalle de work items falló por permisos y la revisión siguió sin él.
    assert!(s.host.calls().iter().any(|c| c.starts_with("work_items")));
    // Progreso: fases en orden, bloques, comentarios parciales, tokens y fin con ok.
    let eventos = eventos_review(&s.env);
    assert!(eventos.len() >= 6, "{eventos:?}");
    assert!(matches!(
        eventos.first().map(|e| &e.kind),
        Some(AiReviewEventKind::Phase {
            phase: AiReviewPhase::Collect
        })
    ));
    assert!(matches!(
        eventos.last().map(|e| &e.kind),
        Some(AiReviewEventKind::Finished { ok: true, .. })
    ));
    assert!(eventos.iter().any(|e| matches!(
        &e.kind,
        AiReviewEventKind::FileStarted { .. } | AiReviewEventKind::FileDone { .. }
    )));
    assert!(eventos.iter().any(|e| matches!(
        &e.kind,
        AiReviewEventKind::PartialComments { comments } if comments.len() == 12
    )));
    assert!(eventos
        .iter()
        .any(|e| matches!(&e.kind, AiReviewEventKind::Tokens { .. })));
    // Y la operación quedó en `session-event` para la barra de operaciones.
    assert!(s.env.sink.all().iter().any(|e| matches!(
        e,
        AppEvent::Session(se) if matches!(
            &se.kind,
            crate::core::api::ApiSessionEventKind::OperationStarted { label, .. }
                if label == "IA: revisión de PR"
        )
    )));
    // El repo no se tocó.
    assert!(s
        .env
        .git(&s.repo, &["status", "--porcelain"])
        .trim()
        .is_empty());
}

/// Una PR de 70 ficheros grandes no choca con el tope total de tokens y manda todo el diff.
#[tokio::test]
async fn una_pr_grande_no_tiene_tope_total_de_tokens() {
    let files: Vec<FilePatch> = (0..70).map(|i| grande(i, 30_000)).collect();
    let s = setup(files, LlmCfg::default()).await;

    let report = s
        .env
        .core
        .ai_review_pull_request(&s.tab, 5, None)
        .await
        .expect("la revisión no debe fallar por tamaño");
    assert!(
        report.stats.input_tokens > 400_000,
        "tokens de entrada: {}",
        report.stats.input_tokens
    );
}

/// Un modelo no válido en la selección falla antes de descargar la PR o llamar al modelo.
#[tokio::test]
async fn un_modelo_invalido_en_la_seleccion_falla_sin_llamar_al_llm() {
    let files = vec![grande(0, 20)];
    let s = setup(files, LlmCfg::default()).await;
    let error = s
        .env
        .core
        .ai_review_pull_request(
            &s.tab,
            5,
            Some(crate::core::api::AiReviewOptions {
                selection: Some(crate::core::api::AiRunSelection {
                    provider: Some("codex".into()),
                    model: Some("--malo".into()),
                    effort: None,
                }),
                ..crate::core::api::AiReviewOptions::default()
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "INVALID_MODEL", "{error:?}");
    assert_eq!(s.llm.llamadas.load(Ordering::Relaxed), 0);
    assert!(
        !s.host
            .calls()
            .iter()
            .any(|c| c == "detail" || c.starts_with("diff")),
        "no se debe descargar la PR: {:?}",
        s.host.calls()
    );
}

/// Lo mismo en el camino HTTP: el modelo de la selección se valida antes de descargar.
#[tokio::test]
async fn un_modelo_invalido_en_http_falla_sin_llamar_al_llm() {
    let files = vec![grande(0, 20)];
    let s = setup(files, LlmCfg::default()).await;
    s.env
        .core
        .ai_update_settings(crate::core::api::AiSettingsPatch {
            profile: Some("empresa".into()),
            review: Some(http_review_settings()),
            ..crate::core::api::AiSettingsPatch::default()
        })
        .await
        .unwrap();
    let error = s
        .env
        .core
        .ai_review_pull_request(
            &s.tab,
            5,
            Some(crate::core::api::AiReviewOptions {
                selection: Some(crate::core::api::AiRunSelection {
                    provider: None,
                    model: Some("--malo".into()),
                    effort: None,
                }),
                ..crate::core::api::AiReviewOptions::default()
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "INVALID_MODEL", "{error:?}");
    assert_eq!(s.llm.llamadas.load(Ordering::Relaxed), 0);
    assert!(
        !s.host
            .calls()
            .iter()
            .any(|c| c == "detail" || c.starts_with("diff")),
        "no se debe descargar la PR: {:?}",
        s.host.calls()
    );
}

/// Un comentario con línea fuera del diff sale sin ancla (comentario de fichero).
#[tokio::test]
async fn un_comentario_con_linea_fuera_del_diff_sale_sin_ancla() {
    let files = vec![grande(0, 20)];
    let s = setup(
        files,
        LlmCfg {
            fuera_de_rango: true,
            ..LlmCfg::default()
        },
    )
    .await;

    let report = s
        .env
        .core
        .ai_review_pull_request(&s.tab, 5, None)
        .await
        .unwrap();
    assert_eq!(report.comments.len(), 1);
    let c = &report.comments[0];
    assert!(c.anchor.is_none(), "sin ancla: {c:?}");
    assert!(c.start_line.is_none() && c.end_line.is_none());
    assert!(!c.on_context);
}

/// Un `.env` en la PR no se envía al backend y sale como hallazgo `critical` local.
#[tokio::test]
async fn el_env_no_se_envia_al_modelo_y_sale_como_hallazgo_critical() {
    // Cadena obviamente falsa y sin forma de credencial: gitleaks no debe marcarla.
    let secreto = "NO-ES-UNA-CLAVE-REAL";
    let files = vec![
        fichero(
            ".env",
            &format!("--- a/.env\n+++ b/.env\n@@ -1 +1 @@\n-old\n+API_KEY={secreto}\n"),
        ),
        grande(0, 20),
    ];
    let s = setup(files, LlmCfg::default()).await;

    let report = s
        .env
        .core
        .ai_review_pull_request(&s.tab, 5, None)
        .await
        .unwrap();

    let prompts = s.llm.prompts();
    assert!(!prompts.is_empty());
    for p in &prompts {
        assert!(!p.contains(".env"), "el .env llegó al modelo");
        assert!(!p.contains(secreto), "el secreto llegó al modelo");
    }
    assert!(report.excluded.contains(&".env".to_owned()));
    let env_file = report
        .files
        .iter()
        .find(|w| w.path == ".env")
        .expect("walkthrough del .env");
    assert_eq!(env_file.status, AiReviewWalkthroughStatus::Failed);
    assert!(env_file.walkthrough.contains("sensible"), "{env_file:?}");
    let check = report
        .checks
        .local
        .iter()
        .find(|c| c.id == "sensitive-file")
        .expect("check sensible");
    assert_eq!(check.status, AiReviewVerdict::Fail);
    assert_eq!(report.stats.files, 1, "solo se revisó el de código");
    assert_eq!(report.comments.len(), 1);
}

/// Cancelar a mitad deja un informe parcial (`partial: true`) con `finished { ok: false }`
/// y no cancela la sugerencia de commit de la misma pestaña (dos ranuras).
#[tokio::test]
async fn cancelar_a_mitad_deja_informe_parcial_y_no_toca_al_commit() {
    // Líneas grandes: varios bloques; el doble cancela la revisión en la segunda llamada.
    let files: Vec<FilePatch> = (0..12).map(|i| grande(i, 25_000)).collect();
    let s = setup(
        files,
        LlmCfg {
            cancelar_en: Some(2),
            ..LlmCfg::default()
        },
    )
    .await;

    // Sin nada en curso no hay nada que cancelar.
    assert!(!s.env.core.ai_review_cancel(&s.tab).unwrap());
    // Una generación de commit de la misma pestaña corre en su propia ranura.
    let commit = s.env.core.ai().begin(&s.tab);

    let report = s
        .env
        .core
        .ai_review_pull_request(&s.tab, 5, None)
        .await
        .expect("informe parcial");

    assert!(report.partial, "el informe debe marcarse como parcial");
    assert!(report
        .files
        .iter()
        .any(|w| w.status == AiReviewWalkthroughStatus::Reviewed));
    assert!(
        report
            .files
            .iter()
            .any(|w| w.walkthrough.contains("cancelada")),
        "algún fichero quedó sin revisar por la cancelación"
    );
    // Fin con ok:false y el aviso informativo de parcial (no aborta la promesa).
    let eventos = eventos_review(&s.env);
    let fin = eventos
        .iter()
        .rev()
        .find(|e| matches!(e.kind, AiReviewEventKind::Finished { .. }))
        .expect("evento finished");
    match &fin.kind {
        AiReviewEventKind::Finished { ok, error } => {
            assert!(!ok);
            assert_eq!(error.as_ref().expect("aviso").code, "AI_REVIEW_PARTIAL");
        }
        otro => panic!("esperaba finished, llegó {otro:?}"),
    }
    // La generación de commit de la misma pestaña sigue viva.
    assert!(!commit.token.is_cancelled(), "el commit sigue vivo");
    drop(commit);
    // La ranura de revisión quedó libre (el `Run` se dio de baja).
    assert!(!s.env.core.ai().cancel_keyed(&s.tab, SLOT_REVIEW));
    // La cancelada no se persiste: no pisa el último informe completo.
    assert!(s.env.core.ai_review_get(&s.tab, 5).await.unwrap().is_none());
}

/// `ai_review_get` devuelve lo guardado y lo marca obsoleto si cambia el commit de
/// origen de la PR.
#[tokio::test]
async fn ai_review_get_devuelve_lo_guardado_y_marca_obsoleto() {
    let files: Vec<FilePatch> = (0..12).map(|i| grande(i, 20)).collect();
    let s = setup(files, LlmCfg::default()).await;

    let report = s
        .env
        .core
        .ai_review_pull_request(&s.tab, 5, None)
        .await
        .unwrap();

    let guardado = s
        .env
        .core
        .ai_review_get(&s.tab, 5)
        .await
        .unwrap()
        .expect("informe guardado");
    assert!(!guardado.stale);
    assert_eq!(guardado.id, report.id);
    assert_eq!(guardado.source_commit, "abc123");
    assert_eq!(guardado.comments.len(), report.comments.len());
    assert_eq!(guardado.files.len(), 12);
    // El walkthrough lleva las adiciones/borrados del diff.
    assert!(guardado.files.iter().all(|w| w.additions == Some(1)));

    // La PR avanza a otro commit: el informe guardado queda obsoleto.
    *s.host.source_commit.lock().unwrap() = "def456".to_owned();
    let obsoleto = s
        .env
        .core
        .ai_review_get(&s.tab, 5)
        .await
        .unwrap()
        .expect("informe guardado");
    assert!(obsoleto.stale);
    assert_eq!(obsoleto.source_commit, "abc123", "muestra lo revisado");

    // Otra PR sin informes guardados: null (y sin llamar a la IA).
    let antes = s.llm.prompts().len();
    assert!(s.env.core.ai_review_get(&s.tab, 9).await.unwrap().is_none());
    assert_eq!(s.llm.prompts().len(), antes, "no se llamó a la IA");
}

/// La forma del informe guardado en disco es la del store (envoltura + informe).
#[tokio::test]
async fn el_informe_se_guarda_con_la_envoltura_del_store() {
    let files: Vec<FilePatch> = (0..12).map(|i| grande(i, 20)).collect();
    let s = setup(files, LlmCfg::default()).await;
    s.env
        .core
        .ai_review_pull_request(&s.tab, 5, None)
        .await
        .unwrap();
    let dir = s.env.data.join("pr-reviews");
    let mut ficheros: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .flat_map(|remote| std::fs::read_dir(remote.path()).unwrap().flatten())
        .collect();
    assert_eq!(ficheros.len(), 1, "un informe por (remoto, PR)");
    let texto = std::fs::read_to_string(ficheros.remove(0).path()).unwrap();
    let stored: StoredReport = serde_json::from_str(&texto).unwrap();
    assert_eq!(stored.report.pr_id, 5);
    assert_eq!(stored.report.comments.len(), 12);
}

#[tokio::test]
async fn el_camino_http_pide_consentimiento_antes_de_enviar_nada() {
    let files = vec![grande(0, 20)];
    let s = setup(files, LlmCfg::default()).await;
    s.env
        .core
        .ai_update_settings(crate::core::api::AiSettingsPatch {
            profile: Some("empresa".into()),
            review: Some(http_review_settings()),
            ..crate::core::api::AiSettingsPatch::default()
        })
        .await
        .unwrap();
    s.env.prompter.reject_all();
    let error = s
        .env
        .core
        .ai_review_pull_request(&s.tab, 5, None)
        .await
        .unwrap_err();
    assert_eq!(error.code, "AI_CONSENT_REQUIRED");
    assert_eq!(
        s.llm.llamadas.load(Ordering::Relaxed),
        0,
        "no se llamó al backend"
    );
    assert_eq!(s.env.prompter.count(), 1);
    assert!(s.env.prompter.last().title.contains("NaN"));
}

#[test]
fn un_error_del_llavero_conserva_su_codigo_en_la_revision() {
    let api = review_error(ariadna_review::ReviewError::BackendError(
        AiError::KeyringUnavailable {
            detail: "llavero bloqueado".into(),
        },
    ));
    assert_eq!(api.code, "AI_KEYRING_UNAVAILABLE");
}

#[test]
fn el_endpoint_http_activo_se_valida_antes_de_revisar() {
    let mut settings = ReviewSettings::default();
    assert!(selected_http_endpoint(&settings).unwrap().is_none());

    settings.backend = ReviewBackend::OpenAiCompat;
    assert!(matches!(
        selected_http_endpoint(&settings),
        Err(AiError::InvalidEndpoint(_))
    ));

    let endpoint = HttpEndpoint {
        id: "nan".into(),
        label: "NaN".into(),
        backend: ReviewBackend::OpenAiCompat,
        base_url: "http://api.nan.builders/v1".into(),
        model: "modelo".into(),
        requires_api_key: true,
        json_mode: JsonMode::Schema,
        max_output_tokens: 512,
    };
    settings.endpoints = vec![endpoint.clone()];
    settings.active_endpoint = Some("nan".into());
    assert!(matches!(
        selected_http_endpoint(&settings),
        Err(AiError::InvalidEndpoint(_))
    ));

    settings.endpoints[0].base_url = "https://api.nan.builders/v1".into();
    let mut esperado = endpoint;
    esperado.base_url = "https://api.nan.builders/v1".into();
    assert_eq!(selected_http_endpoint(&settings).unwrap(), Some(esperado));

    settings.backend = ReviewBackend::Anthropic;
    assert!(matches!(
        selected_http_endpoint(&settings),
        Err(AiError::InvalidEndpoint(_))
    ));
}

#[test]
fn la_concurrencia_separa_el_tope_de_cli_y_el_de_http() {
    assert_eq!(review_concurrency(false, 8), 2, "CLI: máximo seguro");
    assert_eq!(review_concurrency(false, 1), 1, "CLI: se respeta 1");
    assert_eq!(review_concurrency(true, 8), 8, "HTTP: hasta 8");
    assert_eq!(review_concurrency(true, 3), 3, "HTTP: valor del perfil");
    assert_eq!(review_concurrency(true, 0), 1, "el mínimo siempre es 1");
}

#[tokio::test]
async fn el_aviso_parcial_detalla_la_causa_real_y_redacta_la_salida() {
    let secreto = format!("sk-{}", "B".repeat(48));
    let files: Vec<FilePatch> = (0..12).map(|i| grande(i, 4_000)).collect();
    let s = setup(
        files,
        LlmCfg {
            error_en: Some(1),
            error: Some(AiError::ProviderFailed {
                provider: ProviderId::Codex,
                exit_code: Some(7),
                detail: format!("token={secreto} {}", "x".repeat(5_000)),
            }),
            ..LlmCfg::default()
        },
    )
    .await;

    let report = s
        .env
        .core
        .ai_review_pull_request(&s.tab, 5, None)
        .await
        .expect("informe parcial");
    assert!(report.partial);

    let eventos = eventos_review(&s.env);
    let fin = eventos
        .iter()
        .rev()
        .find(|e| matches!(e.kind, AiReviewEventKind::Finished { .. }))
        .expect("evento finished");
    let AiReviewEventKind::Finished { ok, error } = &fin.kind else {
        panic!("esperaba finished, llegó {:?}", fin.kind);
    };
    assert!(!ok);
    let aviso = error.as_ref().expect("aviso parcial");
    assert_eq!(aviso.code, "AI_REVIEW_PARTIAL");
    let detalle = aviso.detail.as_deref().expect("detalle técnico");
    assert!(detalle.contains("bloques fallaron"), "{detalle}");
    assert!(detalle.contains("error del CLI (código 7)"), "{detalle}");
    assert!(detalle.contains("[REDACTED]"), "{detalle}");
    assert!(!detalle.contains(&secreto), "la clave llegó al aviso");
    assert!(detalle.chars().count() <= 700, "detalle demasiado largo");
}
