//! Deserialización estricta de la salida del modelo (§3.6 del plan).
//!
//! Se reutiliza [`strip_fences`] de `ariadna-ai` (es público) para quitar la
//! valla de markdown que envuelva la respuesta. La validación es a mano con
//! `serde` sobre tipos estrictos con `deny_unknown_fields` (decisión 3 de §8.4):
//! enums y tipos los comprueba serde; los rangos, longitudes y conteos los
//! comprueba [`validar`] y devuelven un [`ReviewError::BadOutput`] con el motivo
//! en español (ese texto viaja al prompt de reparación del reintento).

use ariadna_ai::parse::strip_fences;
use ariadna_hosting::DiffSide;
use serde::Deserialize;

use crate::model::{
    Category, ChangeKind, IntentMatch, MissingTest, RiskLevel, Severity, Synthesis,
    WalkthroughGroup,
};
use crate::pipeline::ReviewError;

/// `schemaVersion` exigido por ambos esquemas (§3.6).
const SCHEMA_VERSION: u32 = 1;
/// Límites del esquema `file-review`.
const MAX_WALKTHROUGH: usize = 4_000;
const MAX_COMMENTS_PER_FILE: usize = 15;
const MAX_TITLE: usize = 120;
const MAX_BODY: usize = 2_000;
const MAX_REPLACEMENT: usize = 4_000;
/// Límite del esquema `review-synthesis`.
const MAX_SUMMARY: usize = 6_000;

// --- DTOs estrictos de `file-review` --------------------------------------------------------

/// Envoltorio `{ schemaVersion, files }` del esquema `file-review`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct FileReviewEnvelope {
    schema_version: u32,
    #[serde(default)]
    files: Vec<FileReview>,
}

/// Revisión de un fichero tal como la devuelve el modelo (sin anclar ni dedup).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct FileReview {
    pub path: String,
    pub walkthrough: String,
    pub change_kind: Option<ChangeKind>,
    #[serde(default)]
    pub comments: Vec<ParsedComment>,
}

/// Comentario tal como lo cita el modelo; aún sin id, ancla ni filtros.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ParsedComment {
    pub side: DiffSide,
    pub start_line: u32,
    pub end_line: u32,
    pub category: Category,
    pub severity: Severity,
    pub title: String,
    pub body: String,
    pub suggestion: Option<ParsedSuggestion>,
    pub confidence: f32,
}

/// Sugerencia del modelo (DTO estricto; [`crate::model::Suggestion`] no lleva
/// `deny_unknown_fields` porque también se deserializa desde el store).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ParsedSuggestion {
    pub replacement: String,
    #[serde(default)]
    pub language: Option<String>,
}

// --- DTOs estrictos de `review-synthesis` ----------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SynthesisEnvelope {
    schema_version: u32,
    summary: String,
    risk_level: RiskLevel,
    intent_matches: IntentMatch,
    #[serde(default)]
    intent_notes: String,
    #[serde(default)]
    walkthrough_groups: Vec<WalkthroughGroupDto>,
    #[serde(default)]
    missing_tests: Vec<MissingTestDto>,
    #[serde(default)]
    highlights: Vec<String>,
}

/// DTO estricto de grupo (el tipo de `model` no lleva `deny_unknown_fields`
/// porque también se deserializa desde el store).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct WalkthroughGroupDto {
    title: String,
    #[serde(default)]
    paths: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct MissingTestDto {
    area: String,
    #[serde(default)]
    why: String,
}

/// Deserializa la respuesta de un bloque al esquema `file-review` (§3.6).
///
/// Quita la valla de markdown, tolera prosa alrededor del JSON (se recorta al
/// primer `{` y al último `}`) y valida rangos, longitudes y conteos. El error
/// devuelto describe el motivo exacto: es el que viaja al reintento.
pub fn parse_file_review(raw: &str) -> Result<Vec<FileReview>, ReviewError> {
    let text = json_body(raw);
    let env: FileReviewEnvelope = serde_json::from_str(&text)
        .map_err(|e| ReviewError::BadOutput(format!("JSON inválido: {e}")))?;
    if env.schema_version != SCHEMA_VERSION {
        return Err(ReviewError::BadOutput(format!(
            "schemaVersion es {} y se esperaba {SCHEMA_VERSION}",
            env.schema_version
        )));
    }
    for fr in &env.files {
        validar_file_review(fr)?;
    }
    Ok(env.files)
}

/// Deserializa la respuesta de la llamada de síntesis al esquema
/// `review-synthesis` (§3.6) y la convierte al [`Synthesis`] del informe.
pub fn parse_synthesis(raw: &str) -> Result<Synthesis, ReviewError> {
    let text = json_body(raw);
    let env: SynthesisEnvelope = serde_json::from_str(&text)
        .map_err(|e| ReviewError::BadOutput(format!("JSON inválido: {e}")))?;
    if env.schema_version != SCHEMA_VERSION {
        return Err(ReviewError::BadOutput(format!(
            "schemaVersion es {} y se esperaba {SCHEMA_VERSION}",
            env.schema_version
        )));
    }
    if env.summary.chars().count() > MAX_SUMMARY {
        return Err(ReviewError::BadOutput(format!(
            "summary supera {MAX_SUMMARY} caracteres ({})",
            env.summary.chars().count()
        )));
    }
    for g in &env.walkthrough_groups {
        if g.title.trim().is_empty() {
            return Err(ReviewError::BadOutput(format!(
                "walkthroughGroups: grupo «{}» sin título",
                g.paths.join(", ")
            )));
        }
    }
    Ok(Synthesis {
        summary: env.summary,
        risk_level: env.risk_level,
        intent_matches: env.intent_matches,
        intent_notes: env.intent_notes,
        walkthrough_groups: env
            .walkthrough_groups
            .into_iter()
            .map(|g| WalkthroughGroup {
                title: g.title,
                paths: g.paths,
            })
            .collect(),
        missing_tests: env
            .missing_tests
            .into_iter()
            .map(|m| MissingTest {
                area: m.area,
                why: m.why,
            })
            .collect(),
        highlights: env.highlights,
    })
}

/// Validación propia de un `FileReview` (lo que serde no puede comprobar).
fn validar_file_review(fr: &FileReview) -> Result<(), ReviewError> {
    if fr.path.trim().is_empty() {
        return Err(ReviewError::BadOutput(
            "hay un fichero con path vacío".into(),
        ));
    }
    if fr.walkthrough.chars().count() > MAX_WALKTHROUGH {
        return Err(ReviewError::BadOutput(format!(
            "walkthrough de «{}» supera {MAX_WALKTHROUGH} caracteres",
            fr.path
        )));
    }
    if fr.comments.len() > MAX_COMMENTS_PER_FILE {
        return Err(ReviewError::BadOutput(format!(
            "«{}» trae {} comentarios y el máximo es {MAX_COMMENTS_PER_FILE}",
            fr.path,
            fr.comments.len()
        )));
    }
    for c in &fr.comments {
        let donde = format!("en «{}» ({})", fr.path, c.title);
        if c.start_line == 0 || c.end_line == 0 {
            return Err(ReviewError::BadOutput(format!(
                "startLine/endLine deben ser ≥ 1 {donde}"
            )));
        }
        if c.start_line > c.end_line {
            return Err(ReviewError::BadOutput(format!(
                "startLine ({}) > endLine ({}) {donde}",
                c.start_line, c.end_line
            )));
        }
        if c.title.trim().is_empty() {
            return Err(ReviewError::BadOutput(format!("título vacío {donde}")));
        }
        if c.title.len() > MAX_TITLE {
            return Err(ReviewError::BadOutput(format!(
                "título supera {MAX_TITLE} caracteres {donde}"
            )));
        }
        if c.body.chars().count() > MAX_BODY {
            return Err(ReviewError::BadOutput(format!(
                "body supera {MAX_BODY} caracteres {donde}"
            )));
        }
        if let Some(s) = &c.suggestion {
            if s.replacement.len() > MAX_REPLACEMENT {
                return Err(ReviewError::BadOutput(format!(
                    "suggestion.replacement supera {MAX_REPLACEMENT} caracteres {donde}"
                )));
            }
        }
        if !c.confidence.is_finite() || !(0.0..=1.0).contains(&c.confidence) {
            return Err(ReviewError::BadOutput(format!(
                "confidence ({}) fuera de 0..1 {donde}",
                c.confidence
            )));
        }
    }
    Ok(())
}

/// Quita la valla y, si queda prosa alrededor, recorta al primer `{` y al último
/// `}` del texto.
fn json_body(raw: &str) -> String {
    let t = strip_fences(raw);
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) {
        if v.is_object() {
            return t;
        }
    }
    match (t.find('{'), t.rfind('}')) {
        (Some(a), Some(b)) if b > a => t[a..=b].to_string(),
        _ => t,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comentario_json(start: u32, end: u32) -> String {
        format!(
            r#"{{
                "side": "new", "startLine": {start}, "endLine": {end},
                "category": "bug", "severity": "major",
                "title": "posible unwrap", "body": "puede ser None",
                "confidence": 0.8
            }}"#
        )
    }

    fn review_json(files: &str) -> String {
        format!(r#"{{"schemaVersion": 1, "files": [{files}]}}"#)
    }

    #[test]
    fn deserializa_una_respuesta_valida_con_valla_y_prosa() {
        let raw = format!(
            "Aquí tienes la revisión:\n```json\n{}\n```\nGracias.",
            review_json(&format!(
                r#"{{"path": "src/a.rs", "walkthrough": "cambia el parser", "changeKind": "fix", "comments": [{}]}}"#,
                comentario_json(10, 12)
            ))
        );
        let files = parse_file_review(&raw).expect("válida");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "src/a.rs");
        assert_eq!(files[0].change_kind, Some(ChangeKind::Fix));
        assert_eq!(files[0].comments.len(), 1);
        let c = &files[0].comments[0];
        assert_eq!((c.start_line, c.end_line), (10, 12));
        assert_eq!(c.category, Category::Bug);
        assert_eq!(c.severity, Severity::Major);
        assert_eq!(c.side, DiffSide::New);
    }

    #[test]
    fn rechaza_campos_desconocidos() {
        let raw =
            review_json(r#"{"path": "a.rs", "walkthrough": "x", "comments": [], "votes": 3}"#);
        let err = parse_file_review(&raw).expect_err("debe fallar");
        assert!(matches!(err, ReviewError::BadOutput(_)));
        assert!(err.to_string().contains("JSON inválido"));
    }

    #[test]
    fn rechaza_schema_version_incorrecto() {
        let raw = r#"{"schemaVersion": 2, "files": []}"#;
        let err = parse_file_review(raw).expect_err("debe fallar");
        assert!(err.to_string().contains("schemaVersion es 2"));
    }

    #[test]
    fn rechaza_start_mayor_que_end() {
        let raw = review_json(&format!(
            r#"{{"path": "a.rs", "walkthrough": "x", "comments": [{}]}}"#,
            comentario_json(12, 10)
        ));
        let err = parse_file_review(&raw).expect_err("debe fallar");
        assert!(err.to_string().contains("startLine (12) > endLine (10)"));
    }

    #[test]
    fn rechaza_lineas_en_cero() {
        let raw = review_json(&format!(
            r#"{{"path": "a.rs", "walkthrough": "x", "comments": [{}]}}"#,
            comentario_json(0, 3)
        ));
        let err = parse_file_review(&raw).expect_err("debe fallar");
        assert!(err.to_string().contains("≥ 1"));
    }

    #[test]
    fn rechaza_mas_de_quince_comentarios_por_fichero() {
        let muchos: Vec<String> = (0..16).map(|i| comentario_json(i + 1, i + 1)).collect();
        let raw = review_json(&format!(
            r#"{{"path": "a.rs", "walkthrough": "x", "comments": [{}]}}"#,
            muchos.join(",")
        ));
        let err = parse_file_review(&raw).expect_err("debe fallar");
        assert!(err.to_string().contains("16 comentarios"));
    }

    #[test]
    fn rechaza_enums_desconocidos() {
        let raw = review_json(
            r#"{"path": "a.rs", "walkthrough": "x", "comments": [{"side": "left", "startLine": 1, "endLine": 1, "category": "bug", "severity": "major", "title": "t", "body": "b", "confidence": 0.5}]}"#,
        );
        assert!(parse_file_review(&raw).is_err());

        let raw2 = review_json(
            r#"{"path": "a.rs", "walkthrough": "x", "changeKind": "magia", "comments": []}"#,
        );
        assert!(parse_file_review(&raw2).is_err());
    }

    #[test]
    fn rechaza_confidence_fuera_de_rango() {
        let raw = review_json(&format!(
            r#"{{"path": "a.rs", "walkthrough": "x", "comments": [{}]}}"#,
            comentario_json(1, 1).replace("0.8", "1.5")
        ));
        let err = parse_file_review(&raw).expect_err("debe fallar");
        assert!(err.to_string().contains("confidence (1.5) fuera de 0..1"));
    }

    #[test]
    fn rechaza_walkthrough_demasiado_largo() {
        let largo = "x".repeat(MAX_WALKTHROUGH + 1);
        let raw = review_json(&format!(
            r#"{{"path": "a.rs", "walkthrough": "{largo}", "comments": []}}"#
        ));
        let err = parse_file_review(&raw).expect_err("debe fallar");
        assert!(err.to_string().contains("walkthrough de «a.rs» supera"));
    }

    #[test]
    fn deserializa_la_sintesis_y_rechaza_campos_desconocidos() {
        let ok = r#"{
            "schemaVersion": 1,
            "summary": "Añade el parser X",
            "riskLevel": "medium",
            "intentMatches": "partial",
            "intentNotes": "falta Y",
            "walkthroughGroups": [{"title": "Núcleo", "paths": ["src/a.rs"]}],
            "missingTests": [{"area": "parse", "why": "caso vacío"}],
            "highlights": ["bien documentado"]
        }"#;
        let s = parse_synthesis(ok).expect("válida");
        assert_eq!(s.summary, "Añade el parser X");
        assert_eq!(s.risk_level, RiskLevel::Medium);
        assert_eq!(s.intent_matches, IntentMatch::Partial);
        assert_eq!(s.walkthrough_groups.len(), 1);
        assert_eq!(s.missing_tests[0].area, "parse");

        let mal =
            r#"{"schemaVersion": 1, "summary": "x", "riskLevel": "bajo", "intentMatches": "yes"}"#;
        assert!(parse_synthesis(mal).is_err());

        let mal2 = r#"{"schemaVersion": 1, "summary": "x", "riskLevel": "low", "intentMatches": "yes", "extra": 1}"#;
        assert!(parse_synthesis(mal2).is_err());
    }

    #[test]
    fn la_sintesis_rechaza_summary_demasiado_largo() {
        let largo = "x".repeat(MAX_SUMMARY + 1);
        let raw = format!(
            r#"{{"schemaVersion": 1, "summary": "{largo}", "riskLevel": "low", "intentMatches": "yes"}}"#
        );
        let err = parse_synthesis(&raw).expect_err("debe fallar");
        assert!(err.to_string().contains("summary supera"));
    }

    #[test]
    fn los_topes_de_walkthrough_y_summary_cuentan_caracteres() {
        let walk_ok = "ñ".repeat(MAX_WALKTHROUGH);
        let raw = review_json(&format!(
            r#"{{"path": "a.rs", "walkthrough": "{walk_ok}", "comments": []}}"#
        ));
        assert!(parse_file_review(&raw).is_ok());
        let walk_bad = "ñ".repeat(MAX_WALKTHROUGH + 1);
        let raw = review_json(&format!(
            r#"{{"path": "a.rs", "walkthrough": "{walk_bad}", "comments": []}}"#
        ));
        assert!(parse_file_review(&raw).is_err());

        let summary_ok = "ñ".repeat(MAX_SUMMARY);
        let raw = format!(
            r#"{{"schemaVersion": 1, "summary": "{summary_ok}", "riskLevel": "low", "intentMatches": "yes"}}"#
        );
        assert!(parse_synthesis(&raw).is_ok());
        let summary_bad = "ñ".repeat(MAX_SUMMARY + 1);
        let raw = format!(
            r#"{{"schemaVersion": 1, "summary": "{summary_bad}", "riskLevel": "low", "intentMatches": "yes"}}"#
        );
        assert!(parse_synthesis(&raw).is_err());
    }
}
