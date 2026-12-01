//! Tipos del informe de revisión (§3.6 y §3.8 del plan
//! `docs/plans/ai-pr-review-azure-devops.md`).
//!
//! Lo que devuelve el modelo se deserializa en tipos estrictos: la validación es a
//! mano con `serde` (decisión 3 de §8.4), los `.schema.json` del crate solo
//! documentan el contrato.
//!
//! Lo que ya existe en `ariadna-hosting` se reutiliza tal cual: [`PolicyCheck`]
//! (con `kind`/`build_id`), [`CheckStatus`], [`DiffSide`] y [`ThreadAnchor`]. Lo
//! que falta para el veredicto (builds de la PR) se define aquí de forma mínima
//! ([`BuildInfo`], anotado) hasta que la fase F2 lo alimente con
//! `azure.rs::builds_for_pr`.

use ariadna_hosting::{CheckStatus, DiffSide, PolicyCheck, ThreadAnchor};
use serde::{Deserialize, Serialize};

// --- enums del informe (§3.6) ---------------------------------------------------------------

/// Severidad de un hallazgo. `nit`/`minor` se publican como hilos informativos
/// (decisión 6 de §8.4); ver §3.7 para el filtrado por defecto.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Critical,
    Major,
    Minor,
    Nit,
}

/// Categoría de un hallazgo (mismos valores que el esquema `file-review`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    Bug,
    Logic,
    Security,
    Performance,
    Tests,
    Style,
    Maintainability,
    Docs,
}

impl Category {
    /// Nombre estable del enum, idéntico a su serialización. Lo usa
    /// [`ReviewReport::new_id`] para que el hash no dependa del orden de variantes.
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Bug => "bug",
            Category::Logic => "logic",
            Category::Security => "security",
            Category::Performance => "performance",
            Category::Tests => "tests",
            Category::Style => "style",
            Category::Maintainability => "maintainability",
            Category::Docs => "docs",
        }
    }
}

/// Riesgo global de la PR (síntesis, §3.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
}

/// ¿Cumple la PR lo que dice su descripción/work item? (síntesis, §3.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IntentMatch {
    Yes,
    Partial,
    No,
    Unknown,
}

/// Tipo de cambio de un fichero, según lo clasifica el modelo (esquema
/// `file-review`); `None` si no lo dijo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeKind {
    Feature,
    Fix,
    Refactor,
    Test,
    Docs,
    Config,
    Chore,
}

/// Estado del walkthrough de un fichero. `Failed` = el bloque del modelo no
/// produjo JSON válido tras el reintento (§3.6); `Partial` = truncado (§3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WalkthroughStatus {
    Ok,
    Partial,
    Failed,
}

/// Veredicto global de los checks (regla de §3.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CheckVerdictStatus {
    Pass,
    Fail,
    Pending,
    Unknown,
}

// --- síntesis (§3.6) ------------------------------------------------------------------------

/// Síntesis de la revisión: la llamada pequeña final del pipeline (§3.4 paso 7).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Synthesis {
    /// Resumen en Markdown de qué hace la PR y por qué (≤ 1500 según el esquema).
    pub summary: String,
    pub risk_level: RiskLevel,
    pub intent_matches: IntentMatch,
    /// Notas sobre el ajuste (o desajuste) entre la PR y su intención declarada.
    pub intent_notes: String,
    /// Agrupación de los ficheros por área para el walkthrough.
    pub walkthrough_groups: Vec<WalkthroughGroup>,
    /// Tests que faltan según el modelo.
    pub missing_tests: Vec<MissingTest>,
    /// Puntos destacados (positivos o a vigilar).
    pub highlights: Vec<String>,
}

/// Grupo del walkthrough: título de área + rutas que la componen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WalkthroughGroup {
    pub title: String,
    pub paths: Vec<String>,
}

/// Test que falta, según la síntesis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingTest {
    pub area: String,
    pub why: String,
}

// --- walkthrough por fichero (§3.6) ---------------------------------------------------------

/// Walkthrough de un fichero del diff. Los ficheros omitidos (sensibles,
/// ignorados, binarios, demasiado grandes, fallo) también aparecen aquí, con
/// `omitted_reason` y `status` acorde.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileWalkthrough {
    pub path: String,
    /// Una o dos frases; vacío si el fichero se omitió o falló.
    pub walkthrough: String,
    pub change_kind: Option<ChangeKind>,
    pub status: WalkthroughStatus,
    pub comments_count: u32,
    /// Motivo por el que no se revisó (sensible, ignorado, binario, demasiado
    /// grande, fallo del bloque).
    pub omitted_reason: Option<String>,
}

// --- comentarios (§3.6 y §3.7) --------------------------------------------------------------

/// Sugerencia de corrección: `replacement` sustituye a las líneas
/// `start_line..=end_line` del lado nuevo (mismo modelo que las *suggestions* de
/// CodeRabbit/GitHub). De ahí se genera el parche para «Copiar parche» (F2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub replacement: String,
    /// Lenguaje del bloque de código, si se conoce.
    pub language: Option<String>,
}

/// Hallazgo ya validado y anclado contra el parche real (§3.7, parte 2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewComment {
    /// Hash estable de `(path, start_line, category, title)`; véase
    /// [`ReviewReport::new_id`].
    pub id: String,
    pub path: String,
    pub side: DiffSide,
    /// Línea inicial del rango citado (≥ 1, empieza en 1 como el diff).
    pub start_line: u32,
    pub end_line: u32,
    pub category: Category,
    pub severity: Severity,
    pub title: String,
    pub body: String,
    pub suggestion: Option<Suggestion>,
    /// 0.0–1.0 según el esquema; filtrar por confianza es cosa del pipeline/UI.
    pub confidence: f32,
    /// `Some` solo si las líneas caen dentro de un hunk del parche (§3.7);
    /// `None` = comentario de fichero.
    pub anchor: Option<ThreadAnchor>,
    /// El ancla cae en líneas de contexto (no cambiadas) del hunk (§3.7).
    pub on_context: bool,
}

// --- veredicto de checks (§3.8) -------------------------------------------------------------

/// Build de la PR vinculado a una política o al veredicto. Tipo mínimo **local**:
/// `ariadna-hosting` aún no lo tiene; la fase F2 lo rellenará con
/// `azure.rs::builds_for_pr` y entonces, si procede, se moverá allí.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildInfo {
    pub id: u64,
    /// Nombre de la definición («CI», «Sonar»…).
    pub definition_name: String,
    /// Estado/resultado ya mapeado a [`CheckStatus`].
    pub status: CheckStatus,
    pub url: Option<String>,
    /// Primera tarea fallida del timeline, si se pidió (F4).
    pub failed_task: Option<String>,
}

/// Validación propia de Ariadna: determinista, sin LLM (§3.8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalCheck {
    /// Identificador estable («pr-too-large», «no-tests», «sensitive-file»…).
    pub id: String,
    pub severity: Severity,
    pub title: String,
    pub detail: Option<String>,
}

/// Veredicto de checks: políticas/builds de Azure DevOps (autoritativos) +
/// validaciones propias + hallazgos bloqueantes de la IA (§3.8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckVerdict {
    pub status: CheckVerdictStatus,
    pub azure: Vec<PolicyCheck>,
    pub builds: Vec<BuildInfo>,
    pub local: Vec<LocalCheck>,
    /// Nº de comentarios `critical`/`major` de la IA.
    pub ai_blocking: u32,
}

// --- estadísticas e informe (§3.6) ----------------------------------------------------------

/// Métricas de la revisión.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewStats {
    /// Ficheros revisados (sin contar omitidos).
    pub files: u32,
    /// Bloques enviados al modelo.
    pub chunks: u32,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub duration_ms: u64,
    /// Ficheros truncados por tamaño (revisión parcial).
    pub truncated: u32,
}

/// Informe final de la revisión: lo compone el pipeline (§3.4 paso 8), no el LLM.
/// Lo consumen la UI y la persistencia (`pr_review_store.rs`, F2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewReport {
    pub id: String,
    pub pr_id: u64,
    pub source_commit: String,
    pub iteration_id: Option<u64>,
    /// Epoch Unix en milisegundos.
    pub created_at: u64,
    /// Backend que lo generó: «cli:claude», «anthropic:claude-sonnet-4-5»,
    /// «openai:nan/…».
    pub backend: String,
    /// La revisión se canceló o hubo bloques fallidos: el informe está incompleto.
    pub partial: bool,
    pub checks: CheckVerdict,
    pub synthesis: Synthesis,
    /// Incluye los omitidos, con `omitted_reason`.
    pub files: Vec<FileWalkthrough>,
    /// Validados, con id estable y ancla.
    pub comments: Vec<ReviewComment>,
    pub stats: ReviewStats,
    /// Rutas sensibles o ignoradas que no se enviaron al modelo (§3.4 paso 3).
    pub excluded: Vec<String>,
}

impl ReviewReport {
    /// Id estable de comentario: FNV-1a de 64 bits sobre la forma canónica
    /// (longitud en little-endian + bytes de cada campo) de
    /// `(path, start_line, category, title)`.
    ///
    /// Es la **clave de idempotencia** del informe (§3.6/§5.4): re-revisar los
    /// mismos cambios regenera los mismos ids y, al publicar, viajan como
    /// `Ariadna.AiReview.CommentId` en las propiedades del hilo para no duplicar.
    /// El prefijo de longitud evita colisiones por concatenación
    /// («a»+«bc» ≠ «ab»+«c»). FNV-1a a mano porque `DefaultHasher` no garantiza
    /// estabilidad entre versiones de Rust.
    pub fn new_id(path: &str, start_line: u32, category: Category, title: &str) -> String {
        fn mix(hash: &mut u64, parte: &[u8]) {
            // Longitud primero: delimita los campos sin escaparlos.
            let len = u64::try_from(parte.len()).unwrap_or(u64::MAX);
            for b in len.to_le_bytes() {
                *hash ^= u64::from(b);
                *hash = hash.wrapping_mul(FNV_PRIME);
            }
            for b in parte {
                *hash ^= u64::from(*b);
                *hash = hash.wrapping_mul(FNV_PRIME);
            }
        }
        let mut hash = FNV_OFFSET;
        mix(&mut hash, path.as_bytes());
        mix(&mut hash, &start_line.to_le_bytes());
        mix(&mut hash, category.as_str().as_bytes());
        mix(&mut hash, title.as_bytes());
        format!("{hash:016x}")
    }
}

/// Offset basis de FNV-1a de 64 bits.
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
/// Primo de FNV-1a de 64 bits.
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

#[cfg(test)]
mod tests {
    use super::*;

    fn informe() -> ReviewReport {
        ReviewReport {
            id: "revision-1".into(),
            pr_id: 42,
            source_commit: "abc123".into(),
            iteration_id: Some(3),
            created_at: 1_734_000_000_000,
            backend: "cli:claude".into(),
            partial: false,
            checks: CheckVerdict {
                status: CheckVerdictStatus::Pending,
                azure: vec![PolicyCheck {
                    name: "Build".into(),
                    status: CheckStatus::Passing,
                    blocking: Some(true),
                    url: None,
                    kind: Some("Build".into()),
                    build_id: Some(77),
                }],
                builds: vec![BuildInfo {
                    id: 77,
                    definition_name: "CI".into(),
                    status: CheckStatus::Passing,
                    url: Some("https://dev.azure.com/ejemplo".into()),
                    failed_task: None,
                }],
                local: vec![LocalCheck {
                    id: "pr-too-large".into(),
                    severity: Severity::Minor,
                    title: "PR grande".into(),
                    detail: Some("40 ficheros".into()),
                }],
                ai_blocking: 1,
            },
            synthesis: Synthesis {
                summary: "Añade el parser X".into(),
                risk_level: RiskLevel::Medium,
                intent_matches: IntentMatch::Partial,
                intent_notes: "Falta la parte Y".into(),
                walkthrough_groups: vec![WalkthroughGroup {
                    title: "Núcleo".into(),
                    paths: vec!["src/a.rs".into()],
                }],
                missing_tests: vec![MissingTest {
                    area: "parse".into(),
                    why: "no hay tests del caso vacío".into(),
                }],
                highlights: vec!["Bien documentado".into()],
            },
            files: vec![FileWalkthrough {
                path: "src/a.rs".into(),
                walkthrough: "Cambia el parser".into(),
                change_kind: Some(ChangeKind::Feature),
                status: WalkthroughStatus::Ok,
                comments_count: 1,
                omitted_reason: None,
            }],
            comments: vec![ReviewComment {
                id: ReviewReport::new_id("src/a.rs", 10, Category::Bug, "unwrap"),
                path: "src/a.rs".into(),
                side: DiffSide::New,
                start_line: 10,
                end_line: 10,
                category: Category::Bug,
                severity: Severity::Major,
                title: "unwrap".into(),
                body: "Puede ser `None`".into(),
                suggestion: Some(Suggestion {
                    replacement: "a?".into(),
                    language: Some("rust".into()),
                }),
                confidence: 0.8,
                anchor: Some(ThreadAnchor {
                    path: "src/a.rs".into(),
                    line: 10,
                    side: DiffSide::New,
                }),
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
            excluded: vec![".env".into()],
        }
    }

    #[test]
    fn el_id_de_comentario_es_estable_y_distingue_cada_campo() {
        let id = ReviewReport::new_id("src/a.rs", 10, Category::Bug, "unwrap");
        assert_eq!(
            id,
            ReviewReport::new_id("src/a.rs", 10, Category::Bug, "unwrap")
        );
        assert_eq!(id.len(), 16, "hex de 64 bits");
        assert_ne!(
            id,
            ReviewReport::new_id("src/b.rs", 10, Category::Bug, "unwrap")
        );
        assert_ne!(
            id,
            ReviewReport::new_id("src/a.rs", 11, Category::Bug, "unwrap")
        );
        assert_ne!(
            id,
            ReviewReport::new_id("src/a.rs", 10, Category::Style, "unwrap")
        );
        assert_ne!(
            id,
            ReviewReport::new_id("src/a.rs", 10, Category::Bug, "unwrap ")
        );
    }

    #[test]
    fn el_id_no_colisiona_por_concatenacion_de_campos() {
        // Sin el prefijo de longitud, («ab», «c») y («a», «bc») darían el mismo hash.
        assert_ne!(
            ReviewReport::new_id("ab", 1, Category::Bug, "c"),
            ReviewReport::new_id("a", 1, Category::Bug, "bc"),
        );
    }

    #[test]
    fn serializa_camelcase_y_hace_roundtrip() {
        let v = serde_json::to_value(informe()).expect("serializable");
        for clave in [
            "prId",
            "sourceCommit",
            "iterationId",
            "createdAt",
            "partial",
            "excluded",
        ] {
            assert!(v.get(clave).is_some(), "falta la clave {clave}");
        }
        for clave in ["status", "azure", "builds", "local", "aiBlocking"] {
            assert!(v["checks"].get(clave).is_some(), "falta checks.{clave}");
        }
        for clave in [
            "summary",
            "riskLevel",
            "intentMatches",
            "walkthroughGroups",
            "missingTests",
        ] {
            assert!(
                v["synthesis"].get(clave).is_some(),
                "falta synthesis.{clave}"
            );
        }
        assert!(v["files"][0].get("commentsCount").is_some());
        assert!(v["files"][0].get("omittedReason").is_some());
        assert!(v["files"][0].get("changeKind").is_some());
        assert!(v["comments"][0].get("onContext").is_some());
        assert!(v["comments"][0].get("suggestion").is_some());
        assert!(v["checks"]["builds"][0].get("failedTask").is_some());
        assert!(v["stats"].get("tokensIn").is_some());
        let vuelta: ReviewReport = serde_json::from_value(v).expect("deserializable");
        assert_eq!(vuelta, informe());
    }
}
