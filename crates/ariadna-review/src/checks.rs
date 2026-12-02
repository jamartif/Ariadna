//! Checks deterministas de la revisión (§3.8 del plan).
//!
//! Validaciones propias en Rust puro, sin LLM. Los builds y estados vienen del
//! proveedor ya descargados. Cada regla produce un [`LocalCheck`] con id
//! estable; la regla de veredicto es la de §3.8:
//!
//! - `fail` si hay conflictos de merge o algún hallazgo `critical` (local o de
//!   la IA), una política bloqueante fallida o un build fallido;
//! - `pending` si hay políticas bloqueantes o builds en curso;
//! - `unknown` si no se pudieron leer los builds (scope ausente) y no hay nada
//!   que ya decida fail/pending;
//! - `pass` en otro caso.

use ariadna_ai::prompt::{has_conflict_markers, is_sensitive_path, redact_secrets};
use ariadna_hosting::{CheckStatus, FilePatch, PolicyCheck};

use crate::model::{BuildInfo, CheckVerdictStatus, LocalCheck, Severity};

/// Umbral de «PR grande» (§3.8): > 400 líneas cambiadas.
const MAX_CHANGED_LINES: u32 = 400;
/// Umbral de «PR grande» (§3.8): > 30 ficheros.
const MAX_FILES: usize = 30;
/// Umbral de descripción corta (§3.8): < 30 caracteres.
const MIN_DESCRIPTION_CHARS: usize = 30;

/// Entrada de los checks deterministas: lo que el pipeline ya tiene en memoria.
pub struct ChecksInput<'a> {
    pub description: &'a str,
    /// `true` si la PR tiene conflictos de merge (`merge_status == conflicts`).
    pub merge_conflicts: bool,
    /// Work items enlazados.
    pub work_items: usize,
    pub files: &'a [FilePatch],
}

/// Las validaciones propias, sin veredicto.
pub fn local_checks(input: &ChecksInput<'_>) -> Vec<LocalCheck> {
    let mut out: Vec<LocalCheck> = Vec::new();
    let check = |out: &mut Vec<LocalCheck>,
                 id: &str,
                 severity: Severity,
                 title: &str,
                 detail: Option<String>| {
        out.push(LocalCheck {
            id: id.into(),
            severity,
            title: title.into(),
            detail,
        });
    };

    // Conflictos de merge.
    if input.merge_conflicts {
        check(
            &mut out,
            "merge-conflicts",
            Severity::Critical,
            "La PR tiene conflictos de fusión",
            None,
        );
    }

    // PR sin work item enlazado.
    if input.work_items == 0 {
        check(
            &mut out,
            "no-work-item",
            Severity::Major,
            "La PR no tiene ningún work item enlazado",
            None,
        );
    }

    // Descripción vacía o demasiado corta.
    let chars = input.description.trim().chars().count();
    if chars < MIN_DESCRIPTION_CHARS {
        check(
            &mut out,
            "short-description",
            Severity::Minor,
            "Descripción de la PR vacía o demasiado corta",
            Some(format!(
                "{chars} caracteres (mínimo {MIN_DESCRIPTION_CHARS})"
            )),
        );
    }

    // Tamaño: líneas cambiadas y nº de ficheros.
    let lineas: u32 = input.files.iter().map(lineas_cambiadas).sum();
    if lineas > MAX_CHANGED_LINES || input.files.len() > MAX_FILES {
        check(
            &mut out,
            "pr-too-large",
            Severity::Minor,
            "PR grande",
            Some(format!(
                "{} líneas en {} ficheros (topes: {MAX_CHANGED_LINES} líneas, {MAX_FILES} ficheros)",
                lineas,
                input.files.len()
            )),
        );
    }

    // Código en src/** sin tests.
    if hay_codigo_sin_tests(input.files) {
        check(
            &mut out,
            "no-tests",
            Severity::Minor,
            "Cambia código de src/ sin ningún test",
            None,
        );
    }

    // Ficheros sensibles en la PR.
    let sensibles: Vec<&str> = input
        .files
        .iter()
        .map(|f| f.change.path.as_str())
        .filter(|p| is_sensitive_path(p))
        .collect();
    if !sensibles.is_empty() {
        check(
            &mut out,
            "sensitive-file",
            Severity::Critical,
            "La PR toca ficheros sensibles",
            Some(sensibles.join(", ")),
        );
    }

    // Secretos en líneas añadidas.
    let con_secretos: Vec<&str> = input
        .files
        .iter()
        .filter(|f| {
            f.patch
                .as_deref()
                .map(|p| lineas_anadidas(p).any(|l| redact_secrets(l).1 > 0))
                .unwrap_or(false)
        })
        .map(|f| f.change.path.as_str())
        .collect();
    if !con_secretos.is_empty() {
        check(
            &mut out,
            "secrets-in-diff",
            Severity::Critical,
            "Posible secreto en líneas añadidas",
            Some(con_secretos.join(", ")),
        );
    }

    // Marcadores de conflicto en líneas añadidas (sin el prefijo `+` del diff).
    let con_marcadores: Vec<&str> = input
        .files
        .iter()
        .filter(|f| {
            f.patch
                .as_deref()
                .map(|p| {
                    lineas_anadidas(p)
                        .any(|l| has_conflict_markers(l.strip_prefix('+').unwrap_or(l)))
                })
                .unwrap_or(false)
        })
        .map(|f| f.change.path.as_str())
        .collect();
    if !con_marcadores.is_empty() {
        check(
            &mut out,
            "conflict-markers",
            Severity::Major,
            "Marcadores de conflicto en el diff",
            Some(con_marcadores.join(", ")),
        );
    }

    // Restos de depuración o tareas pendientes nuevos (nit).
    let mut restos: Vec<String> = Vec::new();
    for f in input.files {
        let Some(p) = f.patch.as_deref() else {
            continue;
        };
        let (todos, logs) = lineas_anadidas(p).fold((0u32, 0u32), |(t, l), line| {
            let es_todo = line.contains("TODO") || line.contains("FIXME");
            let es_log = line.contains("console.log(")
                || line.contains("dbg!(")
                || line.contains("println!(");
            (t + u32::from(es_todo), l + u32::from(es_log))
        });
        if todos > 0 || logs > 0 {
            restos.push(format!(
                "{}: {} TODO/FIXME, {} logs",
                f.change.path, todos, logs
            ));
        }
    }
    if !restos.is_empty() {
        check(
            &mut out,
            "leftovers",
            Severity::Nit,
            "TODO/FIXME o llamadas de depuración nuevas",
            Some(restos.join("; ")),
        );
    }

    out
}

/// Regla de veredicto de §3.8. `ai_critical` es el nº de hallazgos `critical`
/// de la IA (los `major` cuentan como `aiBlocking` pero no fallan la PR).
pub fn verdict(
    merge_conflicts: bool,
    local: &[LocalCheck],
    policies: &[PolicyCheck],
    builds: &[BuildInfo],
    statuses: &[PolicyCheck],
    unknown_checks: bool,
    ai_critical: u32,
) -> CheckVerdictStatus {
    if merge_conflicts
        || ai_critical > 0
        || local.iter().any(|c| c.severity == Severity::Critical)
        || builds
            .iter()
            .any(|b| matches!(b.status, CheckStatus::Failing | CheckStatus::Broken))
        || statuses
            .iter()
            .any(|s| matches!(s.status, CheckStatus::Failing | CheckStatus::Broken))
        || policies.iter().any(|p| {
            p.blocking == Some(true)
                && matches!(p.status, CheckStatus::Failing | CheckStatus::Broken)
        })
    {
        return CheckVerdictStatus::Fail;
    }
    if policies
        .iter()
        .any(|p| p.blocking == Some(true) && p.status == CheckStatus::Pending)
        || builds.iter().any(|b| b.status == CheckStatus::Pending)
        || statuses.iter().any(|s| s.status == CheckStatus::Pending)
    {
        return CheckVerdictStatus::Pending;
    }
    if unknown_checks {
        return CheckVerdictStatus::Unknown;
    }
    CheckVerdictStatus::Pass
}

/// Líneas añadidas del parche (sin las cabeceras `+++`).
fn lineas_anadidas(patch: &str) -> impl Iterator<Item = &str> {
    patch
        .lines()
        .filter(|l| l.starts_with('+') && !l.starts_with("+++"))
}

/// Líneas añadidas + borradas de un fichero: del proveedor si las trae y, si no,
/// contadas del parche.
fn lineas_cambiadas(f: &FilePatch) -> u32 {
    match (f.change.additions, f.change.deletions) {
        (Some(a), Some(d)) => a + d,
        _ => f
            .patch
            .as_deref()
            .map(|p| {
                p.lines().fold(0u32, |n, l| {
                    n + u32::from(
                        (l.starts_with('+') && !l.starts_with("+++"))
                            || (l.starts_with('-') && !l.starts_with("---")),
                    )
                })
            })
            .unwrap_or(0),
    }
}

/// Heurística de «código sin tests» (§3.8): hay cambios en `src/**` y ninguno en
/// rutas de test ni `#[cfg(test)]` en los parches.
fn hay_codigo_sin_tests(files: &[FilePatch]) -> bool {
    let hay_src = files.iter().any(|f| {
        let p = f.change.path.as_str();
        p.starts_with("src/") || p.contains("/src/")
    });
    if !hay_src {
        return false;
    }
    if files.iter().any(|f| es_ruta_de_test(&f.change.path)) {
        return false;
    }
    !files
        .iter()
        .filter_map(|f| f.patch.as_deref())
        .any(|p| p.contains("#[cfg(test)]") || p.contains("#[test]"))
}

/// Ruta de test por convenciones (`tests/`, `*.test.ts`, `*_test.rs`,
/// `*Tests.cs`…).
fn es_ruta_de_test(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    let base = p.rsplit('/').next().unwrap_or(&p);
    p.starts_with("tests/")
        || p.contains("/tests/")
        || base.contains(".test.")
        || base.contains(".spec.")
        || base.ends_with("_test.rs")
        || base.ends_with("_tests.rs")
        || base.ends_with("tests.cs")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ariadna_hosting::{FileStatus, PrFileChange};

    /// Atajo para las pruebas anteriores a F2 (sin builds ni degradación).
    fn verdict(
        merge_conflicts: bool,
        local: &[LocalCheck],
        policies: &[PolicyCheck],
        ai_critical: u32,
    ) -> CheckVerdictStatus {
        super::verdict(
            merge_conflicts,
            local,
            policies,
            &[],
            &[],
            false,
            ai_critical,
        )
    }

    fn fichero(path: &str, patch: &str, adds: Option<u32>, dels: Option<u32>) -> FilePatch {
        FilePatch {
            change: PrFileChange {
                path: path.to_string(),
                old_path: None,
                status: FileStatus::Modified,
                additions: adds,
                deletions: dels,
                binary: false,
            },
            patch: Some(patch.to_string()),
            omitted: None,
        }
    }

    fn entrada<'a>(
        description: &'a str,
        files: &'a [FilePatch],
        work_items: usize,
        merge_conflicts: bool,
    ) -> ChecksInput<'a> {
        ChecksInput {
            description,
            merge_conflicts,
            work_items,
            files,
        }
    }

    fn ids(checks: &[LocalCheck]) -> Vec<&str> {
        checks.iter().map(|c| c.id.as_str()).collect()
    }

    #[test]
    fn una_pr_sana_no_produce_checks_y_pasa() {
        let files = [fichero(
            "lib/a.rs",
            "--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y\n",
            Some(10),
            Some(5),
        )];
        let local = local_checks(&entrada(
            "Una descripción suficientemente larga de la pull request",
            &files,
            1,
            false,
        ));
        assert!(local.is_empty(), "{local:?}");
        assert_eq!(verdict(false, &local, &[], 0), CheckVerdictStatus::Pass);
    }

    #[test]
    fn los_conflictos_de_merge_dan_un_check_critical_y_fallan() {
        let files = [fichero(
            "lib/a.rs",
            "--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y\n",
            None,
            None,
        )];
        let local = local_checks(&entrada(
            "descripción larga de la pull request",
            &files,
            1,
            true,
        ));
        assert!(ids(&local).contains(&"merge-conflicts"));
        assert_eq!(verdict(true, &local, &[], 0), CheckVerdictStatus::Fail);
    }

    #[test]
    fn una_pr_sin_work_item_se_marca() {
        let files = [fichero(
            "src/a.rs",
            "--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y\n",
            None,
            None,
        )];
        let local = local_checks(&entrada(
            "descripción larga de la pull request",
            &files,
            0,
            false,
        ));
        assert!(ids(&local).contains(&"no-work-item"));
    }

    #[test]
    fn la_descripcion_corta_o_vacia_se_marca() {
        let files = [fichero(
            "src/a.rs",
            "--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y\n",
            None,
            None,
        )];
        for descripcion in ["", "corta"] {
            let local = local_checks(&entrada(descripcion, &files, 1, false));
            assert!(
                ids(&local).contains(&"short-description"),
                "«{descripcion}» no se marcó"
            );
        }
        let larga = "x".repeat(MIN_DESCRIPTION_CHARS);
        let local = local_checks(&entrada(&larga, &files, 1, false));
        assert!(!ids(&local).contains(&"short-description"));
    }

    #[test]
    fn una_pr_grande_por_lineas_o_por_ficheros_se_marca() {
        // Por líneas: 401 líneas contadas del parche.
        let mut parche = String::from("--- a\n+++ b\n");
        parche.push_str("@@ -1,401 +1,401 @@\n");
        for _ in 0..401 {
            parche.push_str("+nueva\n");
        }
        let local = local_checks(&entrada(
            "descripción larga de la pull request",
            &[fichero("gen/a.rs", &parche, None, None)],
            1,
            false,
        ));
        assert!(ids(&local).contains(&"pr-too-large"), "{:?}", ids(&local));

        // Por ficheros: 31 ficheros de una línea.
        let files: Vec<FilePatch> = (0..31)
            .map(|i| {
                fichero(
                    &format!("gen/f{i}.rs"),
                    "--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y\n",
                    Some(1),
                    Some(1),
                )
            })
            .collect();
        let local = local_checks(&entrada(
            "descripción larga de la pull request",
            &files,
            1,
            false,
        ));
        assert!(ids(&local).contains(&"pr-too-large"));
    }

    #[test]
    fn codigo_en_src_sin_tests_se_marca_y_con_tests_no() {
        let sin = [fichero(
            "src/parser.rs",
            "--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y\n",
            None,
            None,
        )];
        let local = local_checks(&entrada(
            "descripción larga de la pull request",
            &sin,
            1,
            false,
        ));
        assert!(ids(&local).contains(&"no-tests"));

        // Con un fichero de test junto al código: no se marca.
        let con = [
            fichero(
                "src/parser.rs",
                "--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y\n",
                None,
                None,
            ),
            fichero(
                "src/parser_test.rs",
                "--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y\n",
                None,
                None,
            ),
        ];
        let local = local_checks(&entrada(
            "descripción larga de la pull request",
            &con,
            1,
            false,
        ));
        assert!(!ids(&local).contains(&"no-tests"));

        // Con #[cfg(test)] en el propio parche: tampoco.
        let inline = [fichero(
            "src/parser.rs",
            "--- a\n+++ b\n@@ -1,2 +1,3 @@\n-x\n+y\n+#[cfg(test)]\n",
            None,
            None,
        )];
        let local = local_checks(&entrada(
            "descripción larga de la pull request",
            &inline,
            1,
            false,
        ));
        assert!(!ids(&local).contains(&"no-tests"));
    }

    #[test]
    fn un_fichero_sensible_da_un_check_critical_y_falla_el_veredicto() {
        let files = [
            fichero(
                "src/a.rs",
                "--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y\n",
                None,
                None,
            ),
            fichero(".env", "--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y\n", None, None),
        ];
        let local = local_checks(&entrada(
            "descripción larga de la pull request",
            &files,
            1,
            false,
        ));
        assert!(ids(&local).contains(&"sensitive-file"));
        assert_eq!(
            local
                .iter()
                .find(|c| c.id == "sensitive-file")
                .expect("check")
                .severity,
            Severity::Critical
        );
        assert_eq!(verdict(false, &local, &[], 0), CheckVerdictStatus::Fail);
    }

    #[test]
    fn un_secreto_en_lineas_anadidas_da_un_check_critical() {
        // El secreto se construye en tiempo de ejecución para que gitleaks no
        // marque el código fuente (mismo patrón que los tests de ariadna-ai).
        let secreto = format!("AKIA{}", "ABCDEFGHIJKLMNOP");
        let parche = format!("--- a\n+++ b\n@@ -1 +1 @@\n-x\n+key = {secreto}\n");
        let files = [fichero("src/cfg.rs", &parche, None, None)];
        let local = local_checks(&entrada(
            "descripción larga de la pull request",
            &files,
            1,
            false,
        ));
        assert!(
            ids(&local).contains(&"secrets-in-diff"),
            "{:?}",
            ids(&local)
        );
        assert_eq!(verdict(false, &local, &[], 0), CheckVerdictStatus::Fail);
    }

    #[test]
    fn los_marcadores_de_conflicto_en_lineas_anadidas_se_marcan() {
        let parche = "--- a\n+++ b\n@@ -1,3 +1,3 @@\n contexto\n+<<<<<<< HEAD\n+nuestro\n";
        let files = [fichero("lib/a.rs", parche, None, None)];
        let local = local_checks(&entrada(
            "descripción larga de la pull request",
            &files,
            1,
            false,
        ));
        assert!(
            ids(&local).contains(&"conflict-markers"),
            "{:?}",
            ids(&local)
        );
    }

    #[test]
    fn los_todo_y_logs_nuevos_se_marcan_como_nit() {
        let parche = "--- a\n+++ b\n@@ -1,4 +1,4 @@\n ctx\n+// TODO: revisar\n+console.log(\"x\");\n+dbg!(y);\n";
        let files = [fichero("src/a.rs", parche, None, None)];
        let local = local_checks(&entrada(
            "descripción larga de la pull request",
            &files,
            1,
            false,
        ));
        let c = local
            .iter()
            .find(|c| c.id == "leftovers")
            .expect("check leftovers");
        assert_eq!(c.severity, Severity::Nit);
        assert!(c.detail.as_deref().unwrap_or_default().contains("src/a.rs"));
    }

    #[test]
    fn el_veredicto_sigue_a_las_politicas_bloqueantes() {
        let local = vec![];
        let politica = |status, blocking| PolicyCheck {
            name: "Build".into(),
            status,
            blocking: Some(blocking),
            url: None,
            kind: Some("Build".into()),
            build_id: None,
        };
        use ariadna_hosting::CheckStatus::*;
        // Bloqueante fallida → fail.
        assert_eq!(
            verdict(false, &local, &[politica(Failing, true)], 0),
            CheckVerdictStatus::Fail
        );
        // Bloqueante en curso → pending.
        assert_eq!(
            verdict(false, &local, &[politica(Pending, true)], 0),
            CheckVerdictStatus::Pending
        );
        // Bloqueante ok → pass.
        assert_eq!(
            verdict(false, &local, &[politica(Passing, true)], 0),
            CheckVerdictStatus::Pass
        );
        // No bloqueante fallida → pass (no bloquea).
        assert_eq!(
            verdict(false, &local, &[politica(Failing, false)], 0),
            CheckVerdictStatus::Pass
        );
        // Un hallazgo local critical → fail.
        let critico = vec![LocalCheck {
            id: "sensitive-file".into(),
            severity: Severity::Critical,
            title: "t".into(),
            detail: None,
        }];
        assert_eq!(
            verdict(false, &critico, &[politica(Passing, true)], 0),
            CheckVerdictStatus::Fail
        );
        // Un hallazgo critical de la IA → fail.
        assert_eq!(
            verdict(false, &local, &[politica(Passing, true)], 2),
            CheckVerdictStatus::Fail
        );
    }

    #[test]
    fn builds_y_scope_ausente_se_reflejan_en_el_veredicto() {
        use ariadna_hosting::CheckStatus::*;
        let build = |status| BuildInfo {
            id: 7,
            definition_name: "CI".into(),
            status,
            url: None,
            failed_task: None,
        };
        // Un build fallido basta para fail, sin política.
        assert_eq!(
            super::verdict(false, &[], &[], &[build(Failing)], &[], false, 0),
            CheckVerdictStatus::Fail
        );
        // Un build en curso deja la PR pendiente.
        assert_eq!(
            super::verdict(false, &[], &[], &[build(Pending)], &[], false, 0),
            CheckVerdictStatus::Pending
        );
        // Sin scope de Build (Read) y sin nada que decida antes: unknown con motivo.
        assert_eq!(
            super::verdict(false, &[], &[], &[], &[], true, 0),
            CheckVerdictStatus::Unknown
        );
        // Una política bloqueante pendiente pesa más que la parte desconocida.
        let pendiente = PolicyCheck {
            name: "Reviewers".into(),
            status: Pending,
            blocking: Some(true),
            url: None,
            kind: Some("Minimum number of reviewers".into()),
            build_id: None,
        };
        assert_eq!(
            super::verdict(false, &[], &[pendiente], &[], &[], true, 0),
            CheckVerdictStatus::Pending
        );
    }

    #[test]
    fn los_estados_externos_deciden_el_veredicto() {
        use ariadna_hosting::CheckStatus::*;
        let estado = |status| PolicyCheck {
            name: "Sonar / quality-gate".into(),
            status,
            blocking: None,
            url: None,
            kind: Some("Status".into()),
            build_id: None,
        };
        assert_eq!(
            super::verdict(false, &[], &[], &[], &[estado(Failing)], false, 0),
            CheckVerdictStatus::Fail
        );
        assert_eq!(
            super::verdict(false, &[], &[], &[], &[estado(Pending)], false, 0),
            CheckVerdictStatus::Pending
        );
        assert_eq!(
            super::verdict(false, &[], &[], &[], &[], true, 0),
            CheckVerdictStatus::Unknown
        );
    }
}
