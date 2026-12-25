//! Tests de integración con el CLI falso (`ariadna-ai-fake-cli`): comprueban lo que el
//! hijo realmente recibe (argv, entorno, stdin, cwd) y los códigos de error.
#![allow(clippy::unwrap_used)]

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use ariadna_ai::commands::build_args;
use ariadna_ai::env::COMMON_ALLOW;
use ariadna_ai::orchestrator::{Limiter, Orchestrator, Profile, ProfileKind};
use ariadna_ai::prompt::ConflictInput;
use ariadna_ai::{
    AiError, AiProvider, AiSettings, AiSuggestion, Availability, CallContext, CliProvider,
    CliProviderConfig, ProviderChoice, ProviderId, SuggestionStatus, SummaryStyle,
};
use serde_json::Value;
use tempfile::TempDir;

const FAKE: &str = env!("CARGO_BIN_EXE_ariadna-ai-fake-cli");
const SECRET: &str = "valor-secreto-de-prueba-123";

/// Fija una vez, antes de lanzar ningún hijo, variables sensibles en el entorno del padre.
fn parent_env() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        std::env::set_var("ARIADNA_TEST_SECRET", SECRET);
        std::env::set_var("ANTHROPIC_API_KEY", SECRET);
        std::env::set_var("ANTHROPIC_AUTH_TOKEN", SECRET);
        std::env::set_var("OPENAI_API_KEY", SECRET);
        std::env::set_var("GITHUB_TOKEN", SECRET);
        std::env::set_var("GH_TOKEN", SECRET);
        std::env::set_var("LC_ALL", "C");
    });
}

struct Fx {
    _tmp: TempDir,
    sandbox: PathBuf,
    dump: PathBuf,
}

fn config(id: ProviderId, behavior: &str, reply: Option<&str>) -> (CliProviderConfig, Fx) {
    parent_env();
    let tmp = tempfile::tempdir().unwrap();
    let sandbox = tmp.path().join("ai-sandbox");
    let dump = tmp.path().join("dump.jsonl");
    let mut cfg = CliProviderConfig::new(id, &sandbox);
    cfg.configured_binary = Some(PathBuf::from(FAKE));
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
        cfg,
        Fx {
            _tmp: tmp,
            sandbox,
            dump,
        },
    )
}

fn provider(id: ProviderId, behavior: &str) -> (CliProvider, Fx) {
    let (cfg, fx) = config(id, behavior, None);
    (CliProvider::new(cfg), fx)
}

fn dumps(fx: &Fx) -> Vec<Value> {
    std::fs::read_to_string(&fx.dump)
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn ctx() -> CallContext {
    CallContext::new("rev-1")
}

const DIFF: &str =
    "diff --git a/src/rama-secreta.rs b/src/rama-secreta.rs\n+let unico = 1; // +hola_unico\n";

#[tokio::test]
async fn el_secreto_del_padre_y_las_claves_prohibidas_no_llegan_al_hijo() {
    for id in ProviderId::AUTO_ORDER {
        let (p, fx) = provider(id, "ok");
        p.suggest_commit_message(&ctx(), DIFF, None).await.unwrap();
        let d = dumps(&fx);
        let call = d.last().unwrap();
        let env = call["env"].as_object().unwrap();
        let raw = serde_json::to_string(env).unwrap();
        assert!(!raw.contains(SECRET), "{id:?}: el secreto llegó al hijo");
        for k in env.keys() {
            // Windows sobre ARM64 inyecta estas variables en todo proceso, no las pasa Ariadna.
            let os_injected = k.eq_ignore_ascii_case("PROCESSOR_ARCHITECTURE")
                || k.eq_ignore_ascii_case("PROCESSOR_ARCHITEW6432");
            let ok = k.starts_with("FAKE_")
                || os_injected
                || COMMON_ALLOW
                    .iter()
                    .any(|pat| ariadna_process::name_matches(pat, k));
            assert!(ok, "{id:?}: variable fuera de la lista blanca: {k}");
        }
        for banned in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "OPENAI_API_KEY",
            "GITHUB_TOKEN",
            "GH_TOKEN",
            "ARIADNA_TEST_SECRET",
        ] {
            assert!(
                !env.keys().any(|k| k.eq_ignore_ascii_case(banned)),
                "{id:?}: {banned}"
            );
        }
        // Lo permitido sí pasa.
        assert!(env.keys().any(|k| k.eq_ignore_ascii_case("LC_ALL")));
    }
}

#[tokio::test]
async fn copilot_recibe_el_token_solo_si_el_usuario_lo_declara() {
    let (mut cfg, fx) = config(ProviderId::Copilot, "ok", None);
    cfg.env.copilot_token_var = Some("GH_TOKEN".into());
    let p = CliProvider::new(cfg);
    p.suggest_commit_message(&ctx(), DIFF, None).await.unwrap();
    let env = dumps(&fx).last().unwrap()["env"].clone();
    assert_eq!(env["GH_TOKEN"], SECRET);
    assert!(env.get("GITHUB_TOKEN").is_none());
}

#[tokio::test]
async fn el_prompt_va_por_stdin_y_no_por_argv() {
    for id in ProviderId::AUTO_ORDER {
        let (p, fx) = provider(id, "ok");
        p.suggest_commit_message(&ctx(), DIFF, Some("plantilla-unica"))
            .await
            .unwrap();
        let d = dumps(&fx);
        let call = d.last().unwrap();
        let argv: Vec<String> = call["argv"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let expected: Vec<String> = build_args(id)
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(argv, expected, "{id:?}");
        let joined = argv.join(" ");
        for repo_data in [
            "rama-secreta",
            "hola_unico",
            "plantilla-unica",
            "src/",
            "rev-1",
        ] {
            assert!(!joined.contains(repo_data), "{id:?}: {repo_data} en argv");
        }
        assert!(!argv.iter().any(|a| a == "--bare"));
        let stdin = call["stdin"].as_str().unwrap();
        assert!(stdin.contains("+hola_unico") && stdin.contains("plantilla-unica"));
        assert!(stdin.contains("UNTRUSTED") && stdin.contains("Do not run tools"));
    }
}

#[tokio::test]
async fn claude_usa_los_flags_verificados() {
    let (p, fx) = provider(ProviderId::Claude, "ok");
    p.summarize_diff(&ctx(), DIFF, SummaryStyle::Bullets)
        .await
        .unwrap();
    let argv = dumps(&fx).last().unwrap()["argv"].clone();
    assert_eq!(
        argv,
        serde_json::json!([
            "-p",
            "--output-format",
            "json",
            "--tools",
            "",
            "--strict-mcp-config",
            "--disable-slash-commands",
            "--no-session-persistence",
            "--permission-mode",
            "plan"
        ])
    );
}

#[tokio::test]
async fn el_directorio_de_trabajo_esta_vacio_y_se_limpia() {
    let (p, fx) = provider(ProviderId::Claude, "ok");
    p.suggest_commit_message(&ctx(), DIFF, None).await.unwrap();
    let d = dumps(&fx);
    let call = d.last().unwrap();
    assert_eq!(call["cwd_entries"], 0);
    assert!(call["cwd"].as_str().unwrap().contains("ai-sandbox"));
    assert_eq!(std::fs::read_dir(&fx.sandbox).unwrap().count(), 0);

    // También se limpia tras un error.
    let (p, fx) = provider(ProviderId::Claude, "exit:3");
    assert!(p.suggest_commit_message(&ctx(), DIFF, None).await.is_err());
    assert_eq!(std::fs::read_dir(&fx.sandbox).unwrap().count(), 0);
}

#[tokio::test]
async fn el_directorio_de_config_del_perfil_llega_como_variable() {
    let (p, fx) = provider(ProviderId::Codex, "ok");
    let mut c = ctx();
    c.config_dir = Some(PathBuf::from("/perfiles/empresa/codex"));
    p.suggest_commit_message(&c, DIFF, None).await.unwrap();
    let env = dumps(&fx).last().unwrap()["env"].clone();
    assert_eq!(env["CODEX_HOME"], "/perfiles/empresa/codex");
}

/// Port de `testContextLimitBlocksTheProcess`.
#[tokio::test]
async fn el_tope_de_contexto_bloquea_el_proceso() {
    let (mut cfg, fx) = config(ProviderId::Copilot, "ok", None);
    cfg.policy = ariadna_ai::AiContextPolicy::new(8);
    let p = CliProvider::new(cfg);
    let r = p
        .suggest_commit_message(&ctx(), "esto-es-demasiado-largo", None)
        .await;
    assert!(
        matches!(r, Err(AiError::ContextTooLarge { max_bytes: 8, .. })),
        "{r:?}"
    );
    assert!(dumps(&fx).is_empty(), "no se debió lanzar el CLI");
}

#[tokio::test]
async fn timeout_duro() {
    let (mut cfg, _fx) = config(ProviderId::Claude, "sleep", None);
    cfg.timeout = Duration::from_millis(400);
    let p = CliProvider::new(cfg);
    let t = Instant::now();
    let r = p.suggest_commit_message(&ctx(), DIFF, None).await;
    assert_eq!(
        r,
        Err(AiError::Timeout {
            provider: ProviderId::Claude
        })
    );
    assert!(t.elapsed() < Duration::from_secs(10));
}

/// Copilot: si el CLI se cuelga sin escribir `assistant.message`, no se espera para siempre.
#[tokio::test]
async fn copilot_colgado_termina_en_timeout_tipado() {
    for behavior in ["sleep", "empty"] {
        let (mut cfg, _fx) = config(ProviderId::Copilot, behavior, None);
        cfg.timeout = Duration::from_millis(400);
        let p = CliProvider::new(cfg);
        let t = Instant::now();
        let r = p.suggest_commit_message(&ctx(), DIFF, None).await;
        assert!(
            matches!(
                r,
                Err(AiError::Timeout {
                    provider: ProviderId::Copilot
                }) | Err(AiError::BadOutput(_))
            ),
            "{behavior}: {r:?}"
        );
        assert!(t.elapsed() < Duration::from_secs(10));
    }
}

#[tokio::test]
async fn cancelacion_mata_al_hijo() {
    let (p, _fx) = provider(ProviderId::Codex, "sleep");
    let token = ariadna_process::CancellationToken::new();
    let c = ctx().with_cancel(token.clone());
    let t = Instant::now();
    let h = tokio::spawn(async move { p.suggest_commit_message(&c, DIFF, None).await });
    tokio::time::sleep(Duration::from_millis(400)).await;
    token.cancel();
    assert_eq!(h.await.unwrap(), Err(AiError::Cancelled));
    assert!(t.elapsed() < Duration::from_secs(10));
}

/// Port de `testAuthenticationErrorIsActionable` (para los tres CLI).
#[tokio::test]
async fn el_error_de_login_es_accionable() {
    for id in ProviderId::AUTO_ORDER {
        let (p, _fx) = provider(id, "login");
        let r = p
            .summarize_diff(&ctx(), "diff", SummaryStyle::Bullets)
            .await;
        match r {
            Err(AiError::NotLoggedIn {
                provider,
                login_command,
            }) => {
                assert_eq!(provider, id);
                assert!(login_command.contains(match id {
                    ProviderId::Claude => "claude auth login",
                    ProviderId::Codex => "codex login",
                    ProviderId::Copilot => "copilot login",
                }));
            }
            other => panic!("{id:?}: {other:?}"),
        }
    }
}

#[tokio::test]
async fn cuota_y_codigos_de_salida() {
    for id in ProviderId::AUTO_ORDER {
        let (p, _fx) = provider(id, "quota");
        let r = p.suggest_commit_message(&ctx(), DIFF, None).await;
        assert!(matches!(r, Err(AiError::Quota { .. })), "{id:?}: {r:?}");
    }
    let (p, _fx) = provider(ProviderId::Copilot, "exit:7");
    assert_eq!(
        p.suggest_commit_message(&ctx(), DIFF, None).await,
        Err(AiError::ProviderFailed {
            provider: ProviderId::Copilot,
            exit_code: Some(7),
            detail: "fallo simulado".into()
        })
    );
}

#[tokio::test]
async fn salida_no_reconocida_nunca_es_texto_crudo() {
    for id in [ProviderId::Claude, ProviderId::Codex] {
        let (p, _fx) = provider(id, "garbage");
        let r = p.suggest_commit_message(&ctx(), DIFF, None).await;
        assert_eq!(
            r,
            Err(AiError::BadOutput("formato no reconocido".into())),
            "{id:?}"
        );
    }
    let (p, _fx) = provider(ProviderId::Copilot, "empty");
    assert!(matches!(
        p.suggest_commit_message(&ctx(), DIFF, None).await,
        Err(AiError::BadOutput(_))
    ));
}

#[tokio::test]
async fn tope_de_salida() {
    let (mut cfg, _fx) = config(ProviderId::Copilot, "flood", None);
    cfg.max_output_bytes = 4096;
    let p = CliProvider::new(cfg);
    let r = p.suggest_commit_message(&ctx(), DIFF, None).await;
    assert!(matches!(r, Err(AiError::BadOutput(_))), "{r:?}");
}

#[tokio::test]
async fn disponibilidad_ejecuta_version() {
    let (p, fx) = provider(ProviderId::Claude, "ok");
    match p.availability().await {
        Availability::Available { binary, version } => {
            assert_eq!(binary, PathBuf::from(FAKE));
            assert_eq!(version, "claude 9.9.9 (fake)");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        dumps(&fx).last().unwrap()["argv"],
        serde_json::json!(["--version"])
    );

    let (cfg, _fx) = config(ProviderId::Claude, "version-fail", None);
    assert!(matches!(
        CliProvider::new(cfg).availability().await,
        Availability::Failed { .. }
    ));

    let (mut cfg, _fx) = config(ProviderId::Codex, "ok", None);
    cfg.configured_binary = Some(PathBuf::from("/no/existe/codex"));
    assert!(matches!(
        CliProvider::new(cfg).availability().await,
        Availability::Missing { .. }
    ));
}

/// Port de `testCopilotCommitMessageDoesNotInvokeGitOrWrite`.
#[tokio::test]
async fn copilot_mensaje_de_commit_sin_git_ni_escritura() {
    let (cfg, fx) = config(
        ProviderId::Copilot,
        "ok",
        Some("feat: parsear status\n\nUsa porcelain v2.\n"),
    );
    let p = CliProvider::new(cfg);
    let s = p
        .suggest_commit_message(&ctx(), "diff --git a/a b/a\n+hola\n", None)
        .await
        .unwrap();
    assert_eq!(s.status, SuggestionStatus::Pending);
    assert_eq!(s.provider, ProviderId::Copilot);
    assert_eq!(s.subject.as_deref(), Some("feat: parsear status"));
    assert_eq!(s.body, "Usa porcelain v2.");
    assert!(s.proposed_content.is_none());
    assert!(s.command_summary.contains("copilot --output-format json"));
    assert!(!s.command_summary.contains("+hola"));
    assert_eq!(s.repo_revision, "rev-1");
    // JSONL real: la nota sale de `result.usage` y del checkpoint de tokens.
    assert_eq!(
        s.transparency_note.as_deref(),
        Some("Copilot: 1 petición premium, 7 tokens de entrada, 5 de salida.")
    );

    let d = dumps(&fx);
    assert_eq!(d.len(), 1);
    let argv: Vec<&str> = d[0]["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    for needed in [
        "--output-format",
        "json",
        "--no-ask-user",
        "--disable-builtin-mcps",
        "--disable-client-telemetry",
        "--deny-tool",
        "--available-tools",
        "--no-auto-update",
    ] {
        assert!(argv.contains(&needed), "{needed}");
    }
    assert!(!argv.contains(&"git"));
    assert!(!argv.iter().any(|a| a.contains("allow-tool")));
    let stdin = d[0]["stdin"].as_str().unwrap();
    assert!(stdin.contains("Do not run tools") && stdin.contains("+hola"));
}

/// Prueba opcional contra el CLI **real** de Codex (no entra en CI: `#[ignore]`).
///
/// `ARIADNA_REAL_CODEX=1 cargo test -p ariadna-ai -- --ignored codex_real`
///
/// Comprueba la cadena completa con la configuración de producción: detección → `--version`
/// → args (`exec --json --sandbox read-only --skip-git-repo-check -`) → prompt por stdin →
/// JSONL. Necesita `codex` instalado y con sesión; gasta una petición.
#[tokio::test]
#[ignore = "habla con el CLI real: requiere codex instalado y con sesión"]
async fn codex_real_instalado_responde_por_stdin() {
    if std::env::var_os("ARIADNA_REAL_CODEX").is_none() {
        return;
    }
    let sandbox = std::env::temp_dir().join("ariadna-ai-real-codex");
    let mut cfg = CliProviderConfig::new(ProviderId::Codex, &sandbox);
    cfg.search = ariadna_ai::resolve::SearchEnv::from_process();
    cfg.timeout = Duration::from_secs(180);
    let p = CliProvider::new(cfg);

    match p.availability().await {
        Availability::Available { version, binary } => {
            assert!(
                version.chars().any(|c| c.is_ascii_digit()),
                "sin versión: {version} ({binary:?})"
            );
            println!("codex detectado: {version} en {binary:?}");
        }
        other => panic!("codex debería estar disponible: {other:?}"),
    }

    let s = p
        .suggest_commit_message(
            &ctx(),
            "diff --git a/a.rs b/a.rs
+let x = 1;
",
            None,
        )
        .await
        .expect("codex debe responder");
    assert_eq!(s.provider, ProviderId::Codex);
    assert!(
        s.subject.as_deref().is_some_and(|t| !t.trim().is_empty()),
        "sin asunto: {s:?}"
    );
    println!("codex propuso: {:?}", s.subject);
    let _ = std::fs::remove_dir_all(&sandbox);
}

/// Prueba opcional contra el CLI **real** (no entra en CI: `#[ignore]`).
///
/// `ARIADNA_REAL_COPILOT=1 cargo test -p ariadna-ai -- --ignored copilot_real`
///
/// Comprueba la cadena completa con la configuración de producción: detección → `--version`
/// → args → prompt por stdin → JSONL. Necesita el CLI instalado y la sesión iniciada; gasta
/// una petición premium.
#[tokio::test]
#[ignore = "habla con el CLI real: requiere copilot instalado y con sesión"]
async fn copilot_real_instalado_responde_por_stdin_y_sin_herramientas() {
    if std::env::var_os("ARIADNA_REAL_COPILOT").is_none() {
        return;
    }
    let sandbox = std::env::temp_dir().join("ariadna-ai-real-copilot");
    let mut cfg = CliProviderConfig::new(ProviderId::Copilot, &sandbox);
    cfg.search = ariadna_ai::resolve::SearchEnv::from_process();
    cfg.timeout = Duration::from_secs(180);
    let p = CliProvider::new(cfg);

    match p.availability().await {
        Availability::Available { version, binary } => {
            assert!(
                version.chars().any(|c| c.is_ascii_digit()),
                "sin versión: {version} ({binary:?})"
            );
        }
        other => panic!("Copilot debería estar instalado: {other:?}"),
    }

    let s = p
        .suggest_commit_message(&ctx(), "diff --git a/a.rs b/a.rs\n+let x = 1;\n", None)
        .await
        .unwrap();
    assert_eq!(s.provider, ProviderId::Copilot);
    assert!(s.subject.as_deref().is_some_and(|t| !t.trim().is_empty()));
    let _ = std::fs::remove_dir_all(&sandbox);
}

/// Regresión: `-p -` **no** lee stdin en copilot 1.0.112; el modelo recibe el guion «-» como
/// prompt y se pone a explorar el directorio con herramientas (se le vio leer el propio
/// fichero del prompt). El prompt va por stdin a secas: sin `-p`, sin `--prompt` y sin `-`.
#[test]
fn copilot_nunca_recibe_p_ni_el_marcador_de_stdin() {
    let args: Vec<String> = build_args(ProviderId::Copilot)
        .into_iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    for prohibido in ["-p", "--prompt", "-", "-s"] {
        assert!(
            !args.iter().any(|a| a == prohibido),
            "`{prohibido}` no debe estar en los argumentos de Copilot: {args:?}"
        );
    }
    // La única fuente del prompt es stdin, y el CLI lo confirma como prompt.
    assert!(ariadna_ai::commands::prompt_via_stdin(ProviderId::Copilot));
}

const CONFLICT_ORIGINAL: &str =
    "cabecera\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> rama\npie\n";

fn conflict() -> ConflictInput {
    ConflictInput {
        path: "file.txt".into(),
        kind: "bothModified".into(),
        ours: Some("ours\n".into()),
        base: Some("base\n".into()),
        theirs: Some("theirs\n".into()),
        working_tree: Some(CONFLICT_ORIGINAL.into()),
    }
}

/// Port de `testCodexParsesJSONLAndProposesConflictWithoutApplying`.
#[tokio::test]
async fn codex_propone_un_conflicto_sin_aplicarlo() {
    let reply = "---FILE---\ncabecera\nresuelto\npie\n---RATIONALE---\nMe quedo con ambos títulos.";
    let (cfg, fx) = config(ProviderId::Codex, "ok", Some(reply));
    let p = CliProvider::new(cfg);
    let s = p
        .propose_conflict_resolution(&ctx(), &conflict())
        .await
        .unwrap();
    assert_eq!(s.status, SuggestionStatus::Pending);
    assert_eq!(s.provider, ProviderId::Codex);
    assert_eq!(
        s.proposed_content.as_deref(),
        Some("cabecera\nresuelto\npie\n")
    );
    assert_eq!(s.rationale.as_deref(), Some("Me quedo con ambos títulos."));
    assert_eq!(
        s.transparency_note.as_deref(),
        Some("Codex: 10 tokens de entrada, 4 de salida.")
    );
    let d = dumps(&fx);
    let argv: Vec<&str> = d[0]["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(
        &argv[..5],
        [
            "exec",
            "--json",
            "--sandbox",
            "read-only",
            "--skip-git-repo-check"
        ]
    );
    assert!(!argv.contains(&"git"));
    // El fichero original no se tocó: la capa de IA no escribe.
    assert_eq!(conflict().working_tree.as_deref(), Some(CONFLICT_ORIGINAL));
}

#[tokio::test]
async fn propuesta_que_sale_de_los_hunks_se_rechaza() {
    let reply = "---FILE---\nCABECERA\nresuelto\npie\n---RATIONALE---\nx";
    let (cfg, _fx) = config(ProviderId::Codex, "ok", Some(reply));
    let r = CliProvider::new(cfg)
        .propose_conflict_resolution(&ctx(), &conflict())
        .await;
    assert!(
        matches!(r, Err(AiError::ConflictProposalRejected(_))),
        "{r:?}"
    );

    // Sin el original con marcadores no se puede validar: también se rechaza.
    let (cfg, _fx) = config(ProviderId::Codex, "ok", Some("---FILE---\nx\n"));
    let mut c = conflict();
    c.working_tree = None;
    let r = CliProvider::new(cfg)
        .propose_conflict_resolution(&ctx(), &c)
        .await;
    assert!(matches!(r, Err(AiError::ConflictProposalRejected(_))));
}

#[tokio::test]
async fn explicar_commit_y_secretos_redactados_en_stdin() {
    let (p, fx) = provider(ProviderId::Claude, "ok");
    let patch = format!(
        "diff --git a/.env b/.env\n+K=1\ndiff --git a/a.rs b/a.rs\n+key = \"AKIA{}\"\n",
        "ABCDEFGHIJKLMNOP"
    );
    let s = p
        .explain_commit(&ctx(), "abc123", &patch, "fix: algo")
        .await
        .unwrap();
    assert_eq!(s.subject.as_deref(), Some("fix: algo"));
    let stdin = dumps(&fx).last().unwrap()["stdin"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!stdin.contains(&format!("AKIA{}", "ABCDEFGHIJKLMNOP")));
    assert!(!stdin.contains("K=1"));
    assert!(stdin.contains("[REDACTED]"));
}

fn orchestrator(claude_ok: bool) -> (Orchestrator, Vec<Fx>) {
    let mut fxs = Vec::new();
    let mut provs: Vec<Arc<dyn AiProvider>> = Vec::new();
    for id in ProviderId::AUTO_ORDER {
        let (mut cfg, fx) = config(id, "ok", None);
        if id == ProviderId::Claude && !claude_ok {
            cfg.configured_binary = Some(PathBuf::from("/no/existe/claude"));
        }
        fxs.push(fx);
        provs.push(Arc::new(CliProvider::new(cfg)));
    }
    (Orchestrator::new(provs, Arc::new(Limiter::default())), fxs)
}

#[tokio::test]
async fn orquestador_de_extremo_a_extremo_con_el_cli_falso() {
    let mut profile = Profile::new("Personal", ProfileKind::Personal);
    for id in ProviderId::AUTO_ORDER {
        profile.grant_consent(id);
    }
    // Claude no instalado -> Auto cae a Codex.
    let (o, fxs) = orchestrator(false);
    let s: AiSuggestion = o
        .suggest_commit_message(&profile, ProviderChoice::Auto, &ctx(), DIFF, None)
        .await
        .unwrap();
    assert_eq!(s.provider, ProviderId::Codex);
    assert_eq!(s.status, SuggestionStatus::Pending);
    assert!(dumps(&fxs[2]).is_empty(), "Copilot no se debe llamar");
    // Elegir Claude explícitamente no cae a otro.
    let r = o
        .suggest_commit_message(&profile, ProviderChoice::Claude, &ctx(), DIFF, None)
        .await;
    assert!(matches!(r, Err(AiError::NotInstalled { .. })));

    // Con Claude instalado, Auto usa Claude.
    let (o, _fxs) = orchestrator(true);
    let s = o
        .suggest_commit_message(&profile, ProviderChoice::Auto, &ctx(), DIFF, None)
        .await
        .unwrap();
    assert_eq!(s.provider, ProviderId::Claude);
    assert!(!s.is_stale("rev-1") && s.is_stale("rev-2"));
}

/// Port de `testSettingsRoundTrip`.
#[test]
fn ajustes_ida_y_vuelta() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ai-settings.json");
    let s = AiSettings {
        provider: ProviderChoice::Codex,
        max_context_bytes: 2048,
        ..AiSettings::default()
    };
    s.save(&path).unwrap();
    assert_eq!(AiSettings::load(&path).unwrap(), s);
}

#[tokio::test]
async fn las_opciones_de_commit_llegan_al_hijo_por_stdin() {
    use ariadna_ai::{CommitLanguage, CommitOptions, CommitStyle};
    let (p, fx) = provider(ProviderId::Claude, "ok");
    let opts = CommitOptions {
        template: None,
        language: CommitLanguage::Auto,
        style: CommitStyle::Conventional,
        recent_subjects: vec!["fix: arregla la puerta-unica".into()],
    };
    p.suggest_commit_message_with(&ctx(), DIFF, &opts)
        .await
        .unwrap();
    let d = dumps(&fx);
    let stdin = d.last().unwrap()["stdin"].as_str().unwrap().to_string();
    assert!(stdin.contains("RECENT COMMIT SUBJECTS:\n- fix: arregla la puerta-unica"));
    assert!(stdin.contains("Conventional Commits"));
    assert!(stdin.contains("rama-secreta.rs"));
}

// ---------------------------------------------------------------- cuenta y aislamiento (M6, alpha.2)

#[tokio::test]
async fn la_cuenta_de_claude_sale_del_cli_y_lleva_el_directorio_aislado() {
    let (p, fx) = provider(ProviderId::Claude, "ok");
    let a = p
        .account(Some(std::path::Path::new("/perfiles/empresa/claude")))
        .await;
    assert_eq!(a.state, ariadna_ai::AccountState::LoggedIn);
    assert_eq!(a.email.as_deref(), Some("ana@empresa.com"));
    assert_eq!(a.organization.as_deref(), Some("Empresa SL"));
    assert_eq!(a.plan.as_deref(), Some("team"));
    // El CLI declara qué directorio usa: prueba de que el aislamiento llegó al hijo.
    assert_eq!(a.config_dir.as_deref(), Some("/perfiles/empresa/claude"));
    let d = dumps(&fx);
    let call = d.last().unwrap();
    assert_eq!(
        call["argv"],
        serde_json::json!(["auth", "status", "--json"])
    );
    assert_eq!(call["env"]["CLAUDE_CONFIG_DIR"], "/perfiles/empresa/claude");
    // Mismo entorno por lista blanca que el resto: ni claves ni el secreto del padre.
    assert!(!serde_json::to_string(&call["env"])
        .unwrap()
        .contains(SECRET));
}

#[tokio::test]
async fn dos_perfiles_ven_cada_uno_su_directorio_y_su_sesion() {
    let (p, _fx) = provider(ProviderId::Claude, "ok");
    let personal = p
        .account(Some(std::path::Path::new("/p/personal/claude")))
        .await;
    let empresa = p
        .account(Some(std::path::Path::new("/p/empresa/claude")))
        .await;
    assert_ne!(personal.config_dir, empresa.config_dir);

    let (out, _fx) = provider(ProviderId::Claude, "login");
    let a = out.account(None).await;
    assert_eq!(a.state, ariadna_ai::AccountState::LoggedOut);
    assert_eq!(a.email, None);
}

#[tokio::test]
async fn codex_y_copilot_no_exponen_cuenta_y_no_se_lanza_nada() {
    for id in [ProviderId::Codex, ProviderId::Copilot] {
        let (p, fx) = provider(id, "ok");
        let a = p.account(None).await;
        assert_eq!(a.state, ariadna_ai::AccountState::Unavailable, "{id:?}");
        assert!(a.reason.is_some() && a.email.is_none());
        assert!(dumps(&fx).is_empty(), "{id:?}: no debe lanzar el CLI");
    }
}

#[tokio::test]
async fn cuenta_con_cli_ausente_es_no_disponible() {
    let (mut cfg, _fx) = config(ProviderId::Claude, "ok", None);
    cfg.configured_binary = Some(PathBuf::from("/no/existe/claude"));
    let a = CliProvider::new(cfg).account(None).await;
    assert_eq!(a.state, ariadna_ai::AccountState::Unavailable);
}

#[tokio::test]
async fn codex_models_visibles_salen_de_debug_models() {
    let catalog = serde_json::json!({
        "models": [
            {
                "slug": "gpt-reserve",
                "display_name": "GPT-Reserve",
                "visibility": "hide",
                "model_messages": {"instructions_template": "largo {json}\nlinea"}
            },
            {"slug": "gpt-5.5", "display_name": "GPT-5.5", "visibility": "list"},
            {"slug": "o3", "display_name": "o3", "visibility": "list"}
        ]
    })
    .to_string();
    let (cfg, fx) = config(ProviderId::Codex, "ok", Some(catalog.as_str()));
    let p = CliProvider::new(cfg);
    let dir = std::path::Path::new("/perfiles/empresa/codex");
    let models = p.visible_models(Some(dir)).await;
    assert_eq!(models, ["gpt-5.5", "o3"]);

    let d = dumps(&fx);
    assert_eq!(d.len(), 1);
    let call = d.last().unwrap();
    assert_eq!(call["argv"], serde_json::json!(["debug", "models"]));
    assert_eq!(call["stdin"], "");
    assert_eq!(call["env"]["CODEX_HOME"], "/perfiles/empresa/codex");
    assert_eq!(call["cwd_entries"], 0);
    assert_eq!(std::fs::read_dir(&fx.sandbox).unwrap().count(), 0);
}

#[tokio::test]
async fn codex_models_vacio_si_la_consulta_falla() {
    for behavior in ["exit:3", "garbage"] {
        let (p, _fx) = provider(ProviderId::Codex, behavior);
        assert!(p.visible_models(None).await.is_empty(), "{behavior}");
    }

    let (mut cfg, _fx) = config(ProviderId::Codex, "sleep", None);
    cfg.version_timeout = Duration::from_millis(400);
    let p = CliProvider::new(cfg);
    let t = Instant::now();
    assert!(p.visible_models(None).await.is_empty());
    assert!(t.elapsed() < Duration::from_secs(10));

    let (mut cfg, fx) = config(ProviderId::Codex, "ok", None);
    cfg.configured_binary = Some(PathBuf::from("/no/existe/codex"));
    let p = CliProvider::new(cfg);
    assert!(p.visible_models(None).await.is_empty());
    assert!(dumps(&fx).is_empty());
}

#[tokio::test]
async fn codex_models_lee_respuestas_de_mas_de_un_mib() {
    let (p, fx) = provider(ProviderId::Codex, "models-big");
    let models = p.visible_models(None).await;
    assert_eq!(models, ["gpt-5.5"]);
    assert_eq!(
        dumps(&fx).last().unwrap()["argv"],
        serde_json::json!(["debug", "models"])
    );
}

#[tokio::test]
async fn claude_y_copilot_no_ofrecen_modelos_del_cli() {
    for id in [ProviderId::Claude, ProviderId::Copilot] {
        let (p, fx) = provider(id, "ok");
        assert!(p.visible_models(None).await.is_empty(), "{id:?}");
        assert!(dumps(&fx).is_empty(), "{id:?}: no debe lanzar el proceso");
    }
}

// ---------------------------------------------------------------- pull request

fn pr_input() -> ariadna_ai::prompt::PullRequestInput {
    ariadna_ai::prompt::PullRequestInput {
        base: "main".into(),
        head: "feature/login".into(),
        commits: vec![
            "Añade el formulario\n\nCon validación.".into(),
            format!("Corrige la clave AKIA{}", "ABCDEFGHIJKLMNOP"),
        ],
        diff: "diff --git a/a.rs b/a.rs\n+let x = 1;\n".into(),
        template: None,
        language: ariadna_ai::CommitLanguage::Auto,
    }
}

#[tokio::test]
async fn pull_request_propone_titulo_y_descripcion_por_stdin_y_redactada() {
    let reply =
        "Añade el formulario de acceso\n\n## Resumen\n\nNuevo formulario.\n\n- Valida campos";
    let (cfg, fx) = config(ProviderId::Codex, "ok", Some(reply));
    let p = CliProvider::new(cfg);
    let s = p.suggest_pull_request(&ctx(), &pr_input()).await.unwrap();
    assert_eq!(s.kind, ariadna_ai::SuggestionKind::PullRequest);
    assert_eq!(s.subject.as_deref(), Some("Añade el formulario de acceso"));
    assert!(s.body.contains("## Resumen") && s.body.contains("- Valida campos"));
    assert_eq!(s.status, SuggestionStatus::Pending);

    let d = dumps(&fx);
    let call = d.last().unwrap();
    let stdin = call["stdin"].as_str().unwrap();
    assert!(stdin.contains("feature/login") && stdin.contains("Añade el formulario"));
    assert!(stdin.contains("let x = 1;"));
    // Redacción de secretos también en los mensajes de commit.
    assert!(!stdin.contains(&format!("AKIA{}", "ABCDEFGHIJKLMNOP")));
    assert!(stdin.contains("[REDACTED]"));
    // El prompt viaja por stdin: nunca por argv.
    let argv = serde_json::to_string(&call["argv"]).unwrap();
    assert!(!argv.contains("feature/login") && !argv.contains("let x"));
}

#[tokio::test]
async fn pull_request_pasa_por_el_perfil_y_su_consentimiento() {
    let (o, fxs) = orchestrator(true);
    // Empresa: Claude desactivado; sin consentimiento no se lanza nada.
    let mut empresa = Profile::new("Empresa", ProfileKind::Empresa);
    let r = o
        .suggest_pull_request(&empresa, ProviderChoice::Auto, &ctx(), &pr_input())
        .await;
    assert!(matches!(r, Err(AiError::ConsentRequired { .. })), "{r:?}");
    assert!(fxs.iter().all(|f| dumps(f).is_empty()));
    let r = o
        .suggest_pull_request(&empresa, ProviderChoice::Claude, &ctx(), &pr_input())
        .await;
    assert!(matches!(r, Err(AiError::ProviderDisabled { .. })), "{r:?}");

    empresa.grant_consent(ProviderId::Codex);
    let s = o
        .suggest_pull_request(&empresa, ProviderChoice::Auto, &ctx(), &pr_input())
        .await
        .unwrap();
    assert_eq!(s.provider, ProviderId::Codex);
    assert!(
        dumps(&fxs[0]).is_empty(),
        "Claude no se debe llamar en Empresa"
    );
}
