//! `pr-reviews/`: guardar y recuperar el último informe por (remoto, PR), sobrescritura,
//! borrado, saneado del nombre del remoto y truncado por el tope de 2 MB (§3.1 y §8.4-10
//! del plan `docs/plans/ai-pr-review-azure-devops.md`).

use ariadna_hosting::DiffSide;
use ariadna_review::{
    Category, CheckVerdict, CheckVerdictStatus, IntentMatch, ReviewComment, ReviewReport,
    ReviewStats, RiskLevel, Severity, Synthesis,
};

use super::Env;
use crate::core::pr_review_store::{PrReviewStore, STORED_REPORT_FORMAT};

const REMOTO: &str = "https://dev.azure.com/mi-org/mi-proyecto/_git/mi-repo";

/// Informe mínimo pero completo (todos los campos obligatorios).
fn informe(pr_id: u64, cuerpo: &str) -> ReviewReport {
    ReviewReport {
        id: format!("revision-{pr_id}"),
        pr_id,
        source_commit: format!("commit-{pr_id}"),
        iteration_id: Some(1),
        created_at: 1_734_000_000_000,
        backend: "cli:claude".into(),
        partial: false,
        partial_reason: None,
        checks: CheckVerdict {
            status: CheckVerdictStatus::Pending,
            azure: vec![],
            builds: vec![],
            local: vec![],
            ai_blocking: 0,
        },
        synthesis: Synthesis {
            summary: "Añade el parser X".into(),
            risk_level: RiskLevel::Medium,
            intent_matches: IntentMatch::Partial,
            intent_notes: String::new(),
            walkthrough_groups: vec![],
            missing_tests: vec![],
            highlights: vec![],
        },
        files: vec![],
        comments: vec![ReviewComment {
            id: format!("comentario-{pr_id}"),
            path: "src/a.rs".into(),
            side: DiffSide::New,
            start_line: 10,
            end_line: 10,
            category: Category::Bug,
            severity: Severity::Major,
            title: "unwrap".into(),
            body: cuerpo.into(),
            suggestion: None,
            confidence: 0.8,
            anchor: None,
            on_context: false,
        }],
        stats: ReviewStats {
            files: 1,
            chunks: 1,
            tokens_in: 100,
            tokens_out: 20,
            duration_ms: 1500,
            truncated: 0,
        },
        excluded: vec![],
    }
}

/// Carpeta del remoto dentro de `<datos>/pr-reviews/` (hay exactamente una).
fn remote_dir(tmp: &std::path::Path) -> std::path::PathBuf {
    let root = tmp.join("pr-reviews");
    let mut dirs: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    dirs.sort();
    assert_eq!(dirs.len(), 1, "se esperaba una sola carpeta de remoto");
    dirs.pop().unwrap()
}

/// Cuántos `*.json` (informes) hay en la carpeta del remoto.
fn count_reports(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .count()
}

#[test]
fn guarda_y_recupera_el_ultimo_informe() {
    let tmp = tempfile::tempdir().unwrap();
    let store = PrReviewStore::new(tmp.path());
    assert_eq!(
        store.load(REMOTO, 42).unwrap(),
        None,
        "sin guardar no hay nada"
    );

    store
        .save(REMOTO, &informe(42, "Puede ser `None`"))
        .unwrap();
    let stored = store.load(REMOTO, 42).unwrap().expect("guardado");
    assert_eq!(stored.format, STORED_REPORT_FORMAT);
    assert!(!stored.truncated);
    assert!(stored.saved_at > 0);
    assert_eq!(stored.report, informe(42, "Puede ser `None`"));
    // Sin temporales colgando.
    let dir = remote_dir(tmp.path());
    assert!(!dir.join("pr-42.json.tmp").exists());
    // Otro remoto u otra PR no lo ven.
    assert_eq!(
        store.load("https://github.com/otro/repo", 42).unwrap(),
        None
    );
    assert_eq!(store.load(REMOTO, 43).unwrap(), None);
}

#[test]
fn un_segundo_guardado_sobrescribe_sin_duplicar_ficheros() {
    let tmp = tempfile::tempdir().unwrap();
    let store = PrReviewStore::new(tmp.path());
    store.save(REMOTO, &informe(42, "primera")).unwrap();
    store.save(REMOTO, &informe(42, "segunda versión")).unwrap();

    let dir = remote_dir(tmp.path());
    assert_eq!(
        count_reports(&dir),
        1,
        "un JSON por PR, no uno por guardado"
    );
    let stored = store.load(REMOTO, 42).unwrap().expect("guardado");
    assert_eq!(stored.report.comments[0].body, "segunda versión");
    assert_eq!(stored.report.source_commit, "commit-42");
}

#[test]
fn clear_borra_una_pr_o_todo_el_remoto_y_cuenta_lo_borrado() {
    let tmp = tempfile::tempdir().unwrap();
    let store = PrReviewStore::new(tmp.path());
    for id in [7u64, 8, 9] {
        store.save(REMOTO, &informe(id, "cuerpo")).unwrap();
    }
    // Un temporal huérfano (escritura interrumpida) también debe desaparecer.
    let dir = remote_dir(tmp.path());
    std::fs::write(dir.join("pr-99.json.tmp"), b"x").unwrap();
    assert_eq!(count_reports(&dir), 3);

    // Sin la PR: 0.
    assert_eq!(store.clear(REMOTO, Some(6)).unwrap(), 0);
    // Una PR concreta.
    assert_eq!(store.clear(REMOTO, Some(8)).unwrap(), 1);
    assert_eq!(store.load(REMOTO, 8).unwrap(), None);
    assert!(store.load(REMOTO, 7).unwrap().is_some());
    // Todo el remoto (también los temporales).
    assert_eq!(store.clear(REMOTO, None).unwrap(), 2);
    assert!(
        !dir.exists(),
        "la carpeta del remoto desaparece, temporales incluidos"
    );
    for id in [7u64, 9] {
        assert_eq!(store.load(REMOTO, id).unwrap(), None);
    }
    assert_eq!(
        store.clear(REMOTO, None).unwrap(),
        0,
        "borrar lo ya borrado es 0"
    );
}

#[test]
fn un_remoto_malicioso_no_escapa_del_directorio_de_informes() {
    let tmp = tempfile::tempdir().unwrap();
    let store = PrReviewStore::new(tmp.path());
    let malo = "..\\../../etc/passwd\u{7}x";
    store.save(malo, &informe(1, "cuerpo")).unwrap();

    // El informe cae dentro de <datos>/pr-reviews/, en una sola carpeta.
    let dir = remote_dir(tmp.path());
    assert!(
        dir.is_dir(),
        "la carpeta del remoto queda dentro de pr-reviews: {}",
        dir.display()
    );
    assert_eq!(count_reports(&dir), 1);
    let name = dir.file_name().unwrap().to_string_lossy().into_owned();
    assert!(!name.contains(".."), "sin puntos de ruta relativa: {name}");
    assert!(!name.contains('/'), "sin separadores: {name}");
    assert!(!name.contains('\\'), "sin separadores: {name}");
    assert!(
        name.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.'),
        "solo caracteres seguros: {name}"
    );
    // Fuera de pr-reviews no se ha creado nada (la fuga escribiría en el padre).
    let root = tmp.path();
    let fuera: Vec<_> = std::fs::read_dir(root)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        fuera,
        vec!["pr-reviews".to_owned()],
        "nada fuera: {fuera:?}"
    );

    // Dos remotos que se sanean igual no pisan los informes del otro (hash distinto).
    let otro = "../..\\../etc/passwdx";
    store.save(otro, &informe(2, "cuerpo")).unwrap();
    let mut dirs: Vec<_> = std::fs::read_dir(root.join("pr-reviews"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    dirs.sort();
    assert_eq!(dirs.len(), 2, "un directorio por remoto");
    assert!(store.load(malo, 1).unwrap().is_some());
    assert!(store.load(otro, 2).unwrap().is_some());
}

#[test]
fn pasa_de_2mb_guarda_sin_cuerpos_y_lo_marca() {
    let tmp = tempfile::tempdir().unwrap();
    let store = PrReviewStore::new(tmp.path());
    // 3 MB de cuerpo: el JSON serializado se pasa del tope.
    let grande = "x".repeat(3 * 1024 * 1024);
    store.save(REMOTO, &informe(5, &grande)).unwrap();

    let stored = store.load(REMOTO, 5).unwrap().expect("guardado");
    assert!(stored.truncated, "queda marcado como truncado");
    assert!(
        stored.report.comments.iter().all(|c| c.body.is_empty()),
        "los cuerpos no se guardan"
    );
    // Lo demás sí: el título, el path y la síntesis quedan.
    assert_eq!(stored.report.comments[0].title, "unwrap");
    assert_eq!(stored.report.comments[0].path, "src/a.rs");
    assert_eq!(stored.report.synthesis.summary, "Añade el parser X");
    // El fichero en disco queda por debajo del tope.
    let dir = remote_dir(tmp.path());
    let size = std::fs::metadata(dir.join("pr-5.json")).unwrap().len();
    assert!(size <= 2 * 1024 * 1024, "el fichero pesa {size} bytes");

    // Un informe pequeño no se trunca.
    store.save(REMOTO, &informe(6, "cuerpo corto")).unwrap();
    let stored = store.load(REMOTO, 6).unwrap().expect("guardado");
    assert!(!stored.truncated);
    assert_eq!(stored.report.comments[0].body, "cuerpo corto");
}

#[tokio::test]
async fn ai_review_forget_borra_los_informes_de_la_pestaña() {
    let env = Env::new();
    let repo = env.repo("repo");
    let bare = env.bare("bare.git");
    env.git(&repo, &["remote", "add", "origin", &Env::s(&bare)]);
    let tab = env.open(&repo).await;

    // El remoto real que ve el núcleo (lo mismo que usará el guardado de la revisión).
    let views = env.core.list_remote_views(&tab).await.unwrap();
    let url = views
        .iter()
        .find(|r| r.name == "origin")
        .expect("origin en la lista")
        .fetch_url
        .clone();

    env.core
        .inner
        .pr_review
        .save(&url, &informe(7, "cuerpo"))
        .unwrap();
    env.core
        .inner
        .pr_review
        .save(&url, &informe(8, "cuerpo"))
        .unwrap();

    // Una pestaña que no existe se rechaza como siempre.
    let e = env
        .core
        .ai_review_forget("no-existe", None)
        .await
        .unwrap_err();
    assert_eq!(e.code, "REPO_MISSING");

    // Solo la PR indicada.
    assert_eq!(env.core.ai_review_forget(&tab, Some(7)).await.unwrap(), 1);
    assert_eq!(env.core.inner.pr_review.load(&url, 7).unwrap(), None);
    assert!(env.core.inner.pr_review.load(&url, 8).unwrap().is_some());

    // Todas las del remoto de la pestaña.
    assert_eq!(env.core.ai_review_forget(&tab, None).await.unwrap(), 1);
    assert_eq!(env.core.inner.pr_review.load(&url, 8).unwrap(), None);
    assert_eq!(env.core.ai_review_forget(&tab, None).await.unwrap(), 0);
}
