//! Motor de revisión de pull requests con IA (plan
//! `docs/plans/ai-pr-review-azure-devops.md`, fase F1 / alpha.18): tipos del
//! informe, estimación de tokens, renumeración de diffs y empaquetado por bloques.
//!
//! **Sin E/S de red.** El crate recibe los datos ya descargados
//! ([`PullRequestDetail`](ariadna_hosting::PullRequestDetail) y
//! [`FilePatch`](ariadna_hosting::FilePatch)) y produce textos y tipos en memoria;
//! las llamadas al modelo las hace quien lo orquesta a través de
//! [`LlmBackend`](ariadna_ai::LlmBackend). Igual que en `ariadna-ai`, la IA solo
//! propone: nada de aquí escribe en el proveedor de alojamiento.
//!
//! La respuesta del modelo se valida **a mano con `serde`** contra tipos estrictos
//! (decisión 3 de §8.4 del plan); los esquemas JSON de `schemas/` son
//! documentación y `response_format` del backend HTTP, no validación en runtime.
//!
//! Módulos:
//! - [`model`]: tipos del informe ([`ReviewReport`](model::ReviewReport),
//!   [`ReviewComment`](model::ReviewComment), …).
//! - [`tokens`]: estimación de tokens (heurística bytes/3,5).
//! - [`numbered`]: parche unificado → formato con números de línea `N`/`O`.
//! - [`chunk`]: empaquetado por fichero en bloques con presupuesto.
//!
//! Parte 2 (pendiente de otro cambio sobre este código): prompts, parseo y
//! validación de la respuesta, anclas, checks deterministas y pipeline.

pub mod chunk;
pub mod model;
pub mod numbered;
pub mod tokens;

pub use chunk::Chunk;
pub use model::{
    BuildInfo, Category, ChangeKind, CheckVerdict, CheckVerdictStatus, FileWalkthrough,
    IntentMatch, LocalCheck, MissingTest, ReviewComment, ReviewReport, ReviewStats, RiskLevel,
    Severity, Suggestion, Synthesis, WalkthroughGroup, WalkthroughStatus,
};
pub use numbered::{NumberedFile, NumberedHunk};
pub use tokens::estimate_tokens;

/// Esquema JSON de salida estructurada (§3.6 del plan).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Schema {
    /// `schemas/file-review.schema.json`: la respuesta de cada bloque.
    FileReview,
    /// `schemas/review-synthesis.schema.json`: la síntesis final.
    ReviewSynthesis,
}

/// Contenido literal del esquema pedido, incrustado en el binario con `include_str!`.
///
/// Sirve como documentación del contrato y como `response_format` del backend HTTP;
/// la validación de la respuesta es a mano con `serde` (decisión 3 de §8.4).
pub fn schema_str(schema: Schema) -> &'static str {
    match schema {
        Schema::FileReview => include_str!("../schemas/file-review.schema.json"),
        Schema::ReviewSynthesis => include_str!("../schemas/review-synthesis.schema.json"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_esquemas_son_json_valido_y_versionados() {
        for (nombre, schema) in [
            ("file-review", Schema::FileReview),
            ("review-synthesis", Schema::ReviewSynthesis),
        ] {
            let v: serde_json::Value = serde_json::from_str(schema_str(schema))
                .unwrap_or_else(|e| panic!("esquema {nombre} inválido: {e}"));
            assert_eq!(
                v["$schema"], "https://json-schema.org/draft/2020-12/schema",
                "esquema {nombre}"
            );
            assert!(
                v["properties"]["schemaVersion"].is_object(),
                "esquema {nombre} sin schemaVersion"
            );
            assert_eq!(v["additionalProperties"], false, "esquema {nombre}");
        }
        assert!(schema_str(Schema::FileReview).contains("AriadnaFileReview"));
        assert!(schema_str(Schema::ReviewSynthesis).contains("AriadnaReviewSynthesis"));
    }
}
