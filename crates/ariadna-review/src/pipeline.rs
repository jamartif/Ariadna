//! Pipeline de revisión (§3.4 del plan): revisión determinista con llamadas al
//! LLM acotadas por bloques (§3.5).
//!
//! Flujo: excluir sensibles/ignorados → filtrar por `max_files` priorizando
//! código → trocear → revisar bloque a bloque (validando, anclando y
//! deduplicando) → síntesis → componer el [`ReviewReport`]. Cada paso
//! comprueba el token de cancelación: al cancelar a mitad se devuelve el
//! informe **parcial** (`partial: true`) con lo ya validado, nunca un error.
//!
//! Sin E/S de red: las llamadas al modelo las hace el [`LlmBackend`] que
//! recibe, y el progreso se reporta por [`ReviewProgress`].

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use ariadna_ai::prompt::is_sensitive_path;
use ariadna_ai::{AiError, LlmBackend, LlmRequest};
use ariadna_hosting::{FilePatch, PolicyCheck, WorkItemRef};
use futures::{stream, StreamExt};
use tokio_util::sync::CancellationToken;

use crate::anchor;
use crate::checks::{self, ChecksInput};
use crate::chunk::chunk;
use crate::model::{
    BuildInfo, CheckVerdict, FileWalkthrough, ReviewComment, ReviewReport, ReviewStats, Severity,
    Synthesis, WalkthroughStatus,
};
use crate::numbered::{number_file, NumberedFile};
use crate::parse::{parse_file_review, parse_synthesis, FileReview};
use crate::prompts::{repair_note, PrMeta, PromptBuilder};
use crate::tokens::estimate_tokens;
use crate::{schema_str, Schema};

// --- tipos públicos (los consume src-tauri) --------------------------------------------------

/// Error tipado del motor de revisión.
#[derive(Debug, Clone, PartialEq)]
pub enum ReviewError {
    /// La revisión supera el tope global de tokens (`AI_REVIEW_TOO_LARGE`).
    TooLarge,
    /// La salida del modelo no se pudo validar.
    BadOutput(String),
    /// La revisión se canceló antes de poder validar nada.
    Cancelled,
    /// El backend LLM falló.
    Backend(String),
    /// Error de configuración del backend que conserva su código estable (`AI_*`).
    BackendError(AiError),
}

impl ReviewError {
    /// Código estable del error (para mapear a `AI_*` en la capa Tauri).
    pub fn code(&self) -> &'static str {
        match self {
            ReviewError::TooLarge => "AI_REVIEW_TOO_LARGE",
            ReviewError::BadOutput(_) => "AI_REVIEW_BAD_OUTPUT",
            ReviewError::Cancelled => "AI_REVIEW_CANCELLED",
            ReviewError::Backend(_) => "AI_REVIEW_BACKEND_FAILED",
            ReviewError::BackendError(_) => "AI_REVIEW_BACKEND_FAILED",
        }
    }
}

impl fmt::Display for ReviewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReviewError::TooLarge => write!(
                f,
                "La revisión necesita más tokens de entrada que el tope configurado \
                 (AI_REVIEW_TOO_LARGE). Sube el límite o revisa la PR por partes."
            ),
            ReviewError::BadOutput(m) => {
                write!(
                    f,
                    "La respuesta del modelo no es utilizable (AI_REVIEW_BAD_OUTPUT): {m}"
                )
            }
            ReviewError::Cancelled => write!(
                f,
                "La revisión se canceló (AI_REVIEW_CANCELLED) antes de validar ningún bloque."
            ),
            ReviewError::Backend(m) => {
                write!(f, "El backend de IA falló (AI_REVIEW_BACKEND_FAILED): {m}")
            }
            ReviewError::BackendError(error) => {
                write!(f, "El backend de IA falló: {error}")
            }
        }
    }
}

impl std::error::Error for ReviewError {}

/// Opciones de la revisión (valores por defecto de §3.5).
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewOptions {
    /// Tope de tokens de entrada por llamada al modelo.
    ///
    /// Por defecto 14 000: los CLI responden mejor con bloques pequeños y la
    /// revisión usa un timeout específico de 180 s. A cambio salen más bloques;
    /// el pipeline los ejecuta en paralelo con `max_concurrency`.
    pub max_input_tokens_per_call: u32,
    /// Tope global de tokens de entrada de toda la revisión.
    pub max_total_input_tokens: u32,
    /// Nº máximo de ficheros revisados (se prioriza el código).
    pub max_files: u32,
    /// Incluir los hallazgos de severidad `nit` (§3.7).
    pub include_nits: bool,
    /// Confianza mínima de un comentario (§3.7: 0.4 por defecto).
    pub min_confidence: f32,
    /// Nº máximo de bloques revisados a la vez. Se acota a 1..=8 para no saturar
    /// la sesión y la cuota del CLI o del endpoint HTTP.
    pub max_concurrency: usize,
}

impl Default for ReviewOptions {
    fn default() -> Self {
        Self {
            max_input_tokens_per_call: 14_000,
            max_total_input_tokens: 400_000,
            max_files: 150,
            include_nits: false,
            min_confidence: 0.4,
            max_concurrency: 3,
        }
    }
}

/// Contexto de la revisión: los datos de la PR ya descargados (§3.4 paso 1).
#[derive(Debug, Clone)]
pub struct ReviewContext {
    pub pr_id: u64,
    pub source_commit: String,
    pub iteration_id: Option<u64>,
    pub title: String,
    pub description: String,
    pub work_items: Vec<WorkItemRef>,
    pub files: Vec<FilePatch>,
    pub policies: Vec<PolicyCheck>,
    /// Builds de validación del proveedor (Azure DevOps), ya con la tarea fallida si la hay.
    pub builds: Vec<BuildInfo>,
    /// Estados externos de la PR (`pullrequests/{id}/statuses`), sin bloqueo.
    pub statuses: Vec<PolicyCheck>,
    /// Motivo si los builds no se pudieron leer (scope ausente); no aborta la revisión.
    pub builds_unknown_reason: Option<String>,
    /// Motivo si los estados externos no se pudieron leer (401/403/404 o respuesta inválida).
    pub statuses_unknown_reason: Option<String>,
    pub merge_conflicts: bool,
    /// Idioma de la UI: en él escribe el modelo sus comentarios (decisión 5 §8.4).
    pub locale: String,
    /// Instrucciones del equipo (`.ariadna/review.md` de la rama destino).
    pub custom_instructions: Option<String>,
    /// Etiqueta del backend para el informe («cli:claude», …).
    pub backend_label: String,
    pub options: ReviewOptions,
}

/// Fase del pipeline (§3.9: evento `phase`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Collect,
    Checks,
    Review,
    Synthesis,
    Done,
}

/// Progreso de la revisión (§3.9). Lo implementa la capa Tauri para emitir
/// `ai-review-progress`; los tests del crate usan un grabador.
pub trait ReviewProgress: Send + Sync {
    fn phase(&self, phase: Phase);
    fn files_activity(&self, paths: &[String], done: usize, total: usize, failed: bool);
    fn partial_comments(&self, comments: &[ReviewComment]);
    fn tokens(&self, input: u32, output: u32);
}

/// Ejecuta la revisión completa (§3.4) y compone el informe.
pub async fn run(
    ctx: ReviewContext,
    backend: &dyn LlmBackend,
    progress: &dyn ReviewProgress,
    cancel: &CancellationToken,
) -> Result<ReviewReport, ReviewError> {
    let inicio = Instant::now();
    progress.phase(Phase::Collect);

    // --- 1. Excluir sensibles/ignorados y filtrar por max_files (§3.4 paso 3) ---
    let mut excluidos: Vec<String> = Vec::new();
    let mut walkthroughs: HashMap<String, FileWalkthrough> = HashMap::new();
    let mut candidatos: Vec<&FilePatch> = Vec::new();

    let registrar_omitido = |walkthroughs: &mut HashMap<String, FileWalkthrough>,
                             excluidos: &mut Vec<String>,
                             path: &str,
                             motivo: &str,
                             excluir: bool| {
        walkthroughs.insert(
            path.to_string(),
            FileWalkthrough {
                path: path.to_string(),
                walkthrough: String::new(),
                change_kind: None,
                status: WalkthroughStatus::Failed,
                comments_count: 0,
                omitted_reason: Some(motivo.to_string()),
            },
        );
        if excluir && !excluidos.contains(&path.to_string()) {
            excluidos.push(path.to_string());
        }
    };

    for f in &ctx.files {
        let path = f.change.path.as_str();
        if is_sensitive_path(path) {
            registrar_omitido(
                &mut walkthroughs,
                &mut excluidos,
                path,
                "fichero sensible: no se envía al modelo",
                true,
            );
        } else if f.change.binary || f.patch.is_none() {
            let motivo = f
                .omitted
                .clone()
                .or_else(|| {
                    f.change
                        .binary
                        .then(|| "binario: no se envía al modelo".to_string())
                })
                .unwrap_or_else(|| "sin parche: no se envía al modelo".to_string());
            registrar_omitido(&mut walkthroughs, &mut excluidos, path, &motivo, false);
        } else if es_ruta_ignorada(path) {
            registrar_omitido(
                &mut walkthroughs,
                &mut excluidos,
                path,
                "ruta ignorada (lockfile, generada o de build)",
                true,
            );
        } else {
            candidatos.push(f);
        }
    }

    // Filtrado por max_files priorizando código (§3.5, «topes globales»).
    let max_files = ctx.options.max_files as usize;
    if candidatos.len() > max_files {
        let mut orden: Vec<&FilePatch> = candidatos.clone();
        orden.sort_by(|a, b| {
            prioridad_codigo(&b.change.path)
                .cmp(&prioridad_codigo(&a.change.path))
                .then_with(|| a.change.path.cmp(&b.change.path))
        });
        candidatos = orden.into_iter().take(max_files).collect();
        for f in &ctx.files {
            let path = f.change.path.as_str();
            if !candidatos.iter().any(|c| c.change.path == path) && !walkthroughs.contains_key(path)
            {
                registrar_omitido(
                    &mut walkthroughs,
                    &mut excluidos,
                    path,
                    "límite de ficheros: se priorizó el código",
                    true,
                );
            }
        }
    }

    // --- 2. Numerar, medir el coste fijo y trocear (§3.4 paso 4) -----------------
    // La lista de rutas del prompt excluye las sensibles: ni la ruta viaja.
    let all_paths: Vec<String> = ctx
        .files
        .iter()
        .map(|f| f.change.path.clone())
        .filter(|p| !is_sensitive_path(p))
        .collect();
    let meta = PrMeta {
        title: &ctx.title,
        description: &ctx.description,
        work_items: &ctx.work_items,
        file_paths: &all_paths,
        custom_instructions: ctx.custom_instructions.as_deref(),
    };
    let prompts = PromptBuilder::new();
    let overhead = prompts.overhead_tokens(&meta, &ctx.locale);
    let presupuesto = (ctx.options.max_input_tokens_per_call as usize)
        .saturating_sub(overhead)
        .max(64);
    let enviados: Vec<FilePatch> = candidatos.into_iter().cloned().collect();
    let numbered: Vec<NumberedFile> = enviados.iter().map(number_file).collect();
    let por_ruta: HashMap<&str, &NumberedFile> =
        numbered.iter().map(|nf| (nf.path.as_str(), nf)).collect();
    let chunks = chunk(&enviados, presupuesto);

    // Tope global de tokens de entrada (§3.5): el coste real de cada llamada es
    // su parte fija + su bloque.
    let total_tokens: usize = chunks.iter().map(|c| c.tokens + overhead).sum();
    if total_tokens > ctx.options.max_total_input_tokens as usize {
        return Err(ReviewError::TooLarge);
    }

    // --- 3. Checks deterministas (§3.4 paso 2, §3.8) -----------------------------
    progress.phase(Phase::Checks);
    let mut local = checks::local_checks(&ChecksInput {
        description: &ctx.description,
        merge_conflicts: ctx.merge_conflicts,
        work_items: ctx.work_items.len(),
        files: &ctx.files,
    });

    // --- 4. Revisar bloque a bloque (§3.4 pasos 5 y 6) ---------------------------
    progress.phase(Phase::Review);
    let system = prompts.system(&ctx.locale);
    let file_schema = serde_json::from_str(schema_str(Schema::FileReview)).ok();
    let mut comentarios: Vec<ReviewComment> = Vec::new();
    let mut tokens_in: u64 = 0;
    let mut tokens_out: u64 = 0;
    let mut bloques_fallidos = 0usize;
    let mut fallos = ResumenFallos::default();
    let total = chunks.len();
    let mut truncados = 0u32;
    // Último error de backend no fatal: si al final fallan TODOS los bloques
    // (§3.6) es el error que se devuelve al usuario.
    let mut ultimo_error_backend: Option<ReviewError> = None;

    // Los bloques se ejecutan con concurrencia acotada. `buffer_unordered`
    // libera un hueco en cuanto termina cualquiera, mientras que los resultados
    // se guardan por índice para fusionarlos en el orden determinista de los
    // bloques, independientemente de cuál haya terminado antes.
    let concurrencia = ctx.options.max_concurrency.clamp(1, 8);
    let mut resultados = stream::iter(chunks.into_iter().enumerate())
        .map(|(indice, bloque)| {
            revisar_bloque(
                indice,
                bloque,
                &numbered,
                &prompts,
                &meta,
                &system,
                file_schema.as_ref(),
                backend,
                cancel,
            )
        })
        .buffer_unordered(concurrencia);
    let mut pendientes: BTreeMap<usize, ChunkOutcome> = BTreeMap::new();
    let mut siguiente = 0usize;
    let mut fusionados = 0usize;
    let mut cancelado = false;

    while let Some(resultado) = resultados.next().await {
        match resultado {
            Ok(resultado) => {
                let indice = resultado.indice;
                pendientes.insert(indice, resultado);
                while let Some(resultado) = pendientes.remove(&siguiente) {
                    fusionar_resultado(
                        resultado,
                        &mut comentarios,
                        &mut walkthroughs,
                        &por_ruta,
                        &ctx.options,
                        progress,
                        fusionados + 1,
                        total,
                        &mut tokens_in,
                        &mut tokens_out,
                        &mut bloques_fallidos,
                        &mut fallos,
                        &mut truncados,
                        &mut ultimo_error_backend,
                    );
                    fusionados += 1;
                    siguiente += 1;
                }
            }
            // Al cancelar se dejan de lanzar bloques nuevos. Los resultados ya
            // terminados y contiguos se incorporan al informe parcial. Se sigue
            // consumiendo el stream para no perder una llamada que ya estaba en
            // vuelo; los bloques aún no iniciados fallan en su comprobación de
            // cancelación sin llamar al backend.
            Err(ReviewError::Cancelled) => {
                cancelado = true;
            }
            // Error fatal (sin proveedor, sin sesión, cuota…): al soltar el
            // stream se cancelan los bloques en vuelo y no se inicia ninguno más.
            Err(e) => return Err(e),
        }
    }
    drop(resultados);
    while let Some(resultado) = pendientes.remove(&siguiente) {
        fusionar_resultado(
            resultado,
            &mut comentarios,
            &mut walkthroughs,
            &por_ruta,
            &ctx.options,
            progress,
            fusionados + 1,
            total,
            &mut tokens_in,
            &mut tokens_out,
            &mut bloques_fallidos,
            &mut fallos,
            &mut truncados,
            &mut ultimo_error_backend,
        );
        fusionados += 1;
        siguiente += 1;
    }
    cancelado |= cancel.is_cancelled();

    // §3.6: solo si fallan TODOS los bloques se devuelve error. Si el motivo
    // fue un fallo del backend (p. ej. timeout en todos los bloques), se
    // devuelve ese error; si fue parseo vacío, el de siempre.
    if total > 0 && bloques_fallidos == total && !cancelado {
        return Err(ultimo_error_backend.unwrap_or_else(|| {
            ReviewError::BadOutput(
                "todos los bloques produjeron una salida inválida tras el reintento".into(),
            )
        }));
    }

    // Ficheros que no llegaron a revisarse (cancelación a mitad).
    for f in &ctx.files {
        let path = f.change.path.as_str();
        walkthroughs.entry(path.to_string()).or_insert_with(|| {
            let mut w = fallido(path);
            if cancelado {
                w.omitted_reason = Some("revisión cancelada antes de su bloque".into());
            }
            w
        });
    }

    // --- 5. Síntesis (§3.4 paso 7) ------------------------------------------------
    let mut sintesis = sintesis_por_defecto(&ctx);
    let mut parcial = cancelado || bloques_fallidos > 0;
    let mut sintesis_fallida = false;
    if !cancelado && total > 0 {
        progress.phase(Phase::Synthesis);
        let synthesis_schema = serde_json::from_str(schema_str(Schema::ReviewSynthesis)).ok();
        // La ruta de un fichero sensible no se envía al modelo ni en la síntesis;
        // el informe final sí conserva su walkthrough omitido.
        let lista: Vec<FileWalkthrough> = ctx
            .files
            .iter()
            .filter(|f| !is_sensitive_path(&f.change.path))
            .filter_map(|f| walkthroughs.get(&f.change.path).cloned())
            .collect();
        let user = prompts.synthesis_user(&meta, &lista, &comentarios);
        match llamar(backend, &user, &system, synthesis_schema.as_ref()).await {
            Ok(raw) => {
                let (tin, tout) =
                    contar_tokens(&user, &system, &raw, &mut tokens_in, &mut tokens_out);
                progress.tokens(tin, tout);
                match parse_synthesis(&raw) {
                    Ok(s) => sintesis = s,
                    Err(e1) => {
                        // Un reintento también para la síntesis (§3.6).
                        let reintento = format!("{user}{}", repair_note(&e1.to_string()));
                        if let Ok(raw2) =
                            llamar(backend, &reintento, &system, synthesis_schema.as_ref()).await
                        {
                            let (tin, tout) = contar_tokens(
                                &reintento,
                                &system,
                                &raw2,
                                &mut tokens_in,
                                &mut tokens_out,
                            );
                            progress.tokens(tin, tout);
                            if let Ok(s) = parse_synthesis(&raw2) {
                                sintesis = s;
                            } else {
                                parcial = true;
                                sintesis_fallida = true;
                            }
                        } else {
                            parcial = true;
                            sintesis_fallida = true;
                        }
                    }
                }
            }
            Err(ReviewError::Cancelled) => {
                parcial = true;
            }
            Err(_) => {
                parcial = true;
                sintesis_fallida = true;
            }
        }
    }

    // --- 6. Componer el informe (§3.4 paso 8) -------------------------------------
    progress.phase(Phase::Done);
    let ai_critical = comentarios
        .iter()
        .filter(|c| c.severity == Severity::Critical)
        .count() as u32;
    let ai_blocking = comentarios
        .iter()
        .filter(|c| matches!(c.severity, Severity::Critical | Severity::Major))
        .count() as u32;
    if let Some(reason) = &ctx.builds_unknown_reason {
        local.push(crate::model::LocalCheck {
            id: "builds-unknown".into(),
            severity: Severity::Minor,
            title: "No se pudieron comprobar los builds de la PR".into(),
            detail: Some(reason.clone()),
        });
    }
    if let Some(reason) = &ctx.statuses_unknown_reason {
        local.push(crate::model::LocalCheck {
            id: "statuses-unknown".into(),
            severity: Severity::Minor,
            title: "No se pudieron comprobar los estados externos de la PR".into(),
            detail: Some(reason.clone()),
        });
    }
    let veredicto = checks::verdict(
        ctx.merge_conflicts,
        &local,
        &ctx.policies,
        &ctx.builds,
        &ctx.statuses,
        ctx.builds_unknown_reason.is_some() || ctx.statuses_unknown_reason.is_some(),
        ai_critical,
    );
    let mut azure = ctx.policies.clone();
    azure.extend(ctx.statuses.iter().cloned());
    let files: Vec<FileWalkthrough> = ctx
        .files
        .iter()
        .filter_map(|f| walkthroughs.get(&f.change.path).cloned())
        .collect();

    let informado = files.iter().filter(|w| w.omitted_reason.is_none()).count() as u32;
    let partial_reason = if cancelado {
        Some("revisión cancelada".to_owned())
    } else if parcial {
        let mut motivos = Vec::new();
        if let Some(resumen) = fallos.resumen(total) {
            motivos.push(resumen);
        }
        if sintesis_fallida {
            motivos.push("no se pudo generar la síntesis final".to_owned());
        }
        Some(if motivos.is_empty() {
            "la revisión quedó incompleta".to_owned()
        } else {
            motivos.join("; ")
        })
    } else {
        None
    };

    Ok(ReviewReport {
        id: format!("pr-{}-{}", ctx.pr_id, ctx.source_commit),
        pr_id: ctx.pr_id,
        source_commit: ctx.source_commit.clone(),
        iteration_id: ctx.iteration_id,
        created_at: ahora_ms(),
        backend: ctx.backend_label.clone(),
        partial: parcial,
        partial_reason,
        checks: CheckVerdict {
            status: veredicto,
            azure,
            builds: ctx.builds.clone(),
            local,
            ai_blocking,
        },
        synthesis: sintesis,
        files,
        comments: comentarios,
        stats: ReviewStats {
            files: informado,
            chunks: total as u32,
            tokens_in,
            tokens_out,
            duration_ms: inicio.elapsed().as_millis() as u64,
            truncated: truncados,
        },
        excluded: excluidos,
    })
}

/// Resultado de un bloque antes de fusionarlo con el resto. Se calcula en
/// paralelo, pero nunca modifica el informe compartido.
struct ChunkOutcome {
    indice: usize,
    rutas: Vec<String>,
    truncado: bool,
    revisiones: Option<Vec<FileReview>>,
    tokens: Vec<(u32, u32)>,
    error_backend: Option<ReviewError>,
}

/// Un motivo de fallo agrupado para el resumen de `AI_REVIEW_PARTIAL`.
struct CausaFallo {
    etiqueta: String,
    bloques: usize,
    detalle: Option<String>,
}

/// Agrupa los fallos por causa. La fusión se hace en orden de bloque, así que
/// el resumen también es determinista aunque las llamadas terminen desordenadas.
#[derive(Default)]
struct ResumenFallos {
    bloques: usize,
    causas: Vec<CausaFallo>,
}

impl ResumenFallos {
    fn registrar(&mut self, error: Option<&ReviewError>) {
        self.bloques += 1;
        let (etiqueta, detalle) = clasificar_fallo(error);
        match self
            .causas
            .iter_mut()
            .find(|causa| causa.etiqueta == etiqueta)
        {
            Some(causa) => {
                causa.bloques += 1;
                if causa.detalle.is_none() {
                    causa.detalle = detalle;
                }
            }
            None => self.causas.push(CausaFallo {
                etiqueta,
                bloques: 1,
                detalle,
            }),
        }
    }

    fn resumen(&self, total: usize) -> Option<String> {
        if self.bloques == 0 {
            return None;
        }
        let mut partes = Vec::with_capacity(self.causas.len());
        for causa in &self.causas {
            let mut parte = if causa.bloques == 1 {
                format!("1 por {}", causa.etiqueta)
            } else {
                format!("{} por {}", causa.bloques, causa.etiqueta)
            };
            if let Some(detalle) = &causa.detalle {
                parte.push_str(&format!(": {detalle}"));
            }
            partes.push(parte);
        }
        let resumen = format!(
            "{} de {} bloques fallaron: {}.",
            self.bloques,
            total,
            partes.join("; ")
        );
        Some(ariadna_ai::parse::truncate_detail(&resumen, 700))
    }
}

/// Clasifica un fallo de bloque con una etiqueta corta y un primer detalle útil.
fn clasificar_fallo(error: Option<&ReviewError>) -> (String, Option<String>) {
    let Some(error) = error else {
        return ("salida JSON inválida tras el reintento".into(), None);
    };
    let texto = match error {
        ReviewError::Backend(mensaje) | ReviewError::BadOutput(mensaje) => mensaje.clone(),
        otro => otro.to_string(),
    };
    let (redactado, _) = ariadna_ai::prompt::redact_secrets(&texto);
    let compacto = redactado.split_whitespace().collect::<Vec<_>>().join(" ");
    let minusculas = compacto.to_lowercase();
    let etiqueta = if minusculas.contains("tardó demasiado")
        || minusculas.contains("timeout")
        || minusculas.contains("timed out")
    {
        "timeout del backend".to_owned()
    } else if minusculas.contains("demasiadas peticiones")
        || minusculas.contains("rate limit")
        || minusculas.contains("rate_limit")
        || minusculas.contains("429")
    {
        "límite de peticiones".to_owned()
    } else if let Some(codigo) = codigo_tras(&compacto, "(código ") {
        format!("error del CLI (código {codigo})")
    } else if let Some(status) = codigo_tras(&compacto, "HTTP ") {
        format!("respuesta HTTP {status}")
    } else if matches!(error, ReviewError::BadOutput(_))
        || minusculas.contains("no utilizable")
        || minusculas.contains("formato no reconocido")
    {
        "salida inválida del modelo".to_owned()
    } else {
        "error del backend".to_owned()
    };
    let detalle = detalle_corto(&compacto, &etiqueta);
    (etiqueta, detalle)
}

fn codigo_tras(texto: &str, marca: &str) -> Option<u16> {
    let resto = texto.split_once(marca)?.1;
    let digitos: String = resto.chars().take_while(char::is_ascii_digit).collect();
    (!digitos.is_empty())
        .then(|| digitos.parse().ok())
        .flatten()
}

/// Quita el prefijo común del error para no repetir la etiqueta y recorta la
/// salida del CLI/HTTP a un tamaño seguro, sin secretos ni saltos de línea.
fn detalle_corto(compacto: &str, etiqueta: &str) -> Option<String> {
    let cuerpo = if etiqueta.starts_with("error del CLI") {
        compacto
            .split_once("). ")
            .map(|(_, detalle)| detalle)
            .unwrap_or(compacto)
    } else if etiqueta.starts_with("respuesta HTTP") {
        compacto
            .split_once(": ")
            .map(|(_, detalle)| detalle)
            .unwrap_or(compacto)
    } else {
        compacto
    };
    let detalle = ariadna_ai::parse::truncate_detail(cuerpo, 180);
    (!detalle.is_empty()).then_some(detalle)
}

/// Revisa un bloque y sus posibles reparaciones sin tocar el informe común.
///
/// Los errores no fatales se devuelven dentro de [`ChunkOutcome`] para que el
/// fichero quede como fallido y la revisión siga. Cancelación y errores de
/// configuración se propagan para detener el resto de bloques.
#[allow(clippy::too_many_arguments)]
async fn revisar_bloque(
    indice: usize,
    bloque: crate::chunk::Chunk,
    numbered: &[NumberedFile],
    prompts: &PromptBuilder,
    meta: &PrMeta<'_>,
    system: &str,
    schema: Option<&serde_json::Value>,
    backend: &dyn LlmBackend,
    cancel: &CancellationToken,
) -> Result<ChunkOutcome, ReviewError> {
    if cancel.is_cancelled() {
        return Err(ReviewError::Cancelled);
    }

    // Rutas del bloque: cada pieza empieza por la cabecera `### ruta …` del
    // fichero renumerado al que pertenece.
    let mut rutas: Vec<String> = Vec::new();
    for pieza in &bloque.files {
        if let Some(nf) = numbered.iter().find(|nf| pieza.starts_with(&nf.header)) {
            if !rutas.contains(&nf.path) {
                rutas.push(nf.path.clone());
            }
        }
    }

    let user = prompts.chunk_user(meta, &bloque.files);
    let raw = match llamar(backend, &user, system, schema).await {
        Ok(texto) => texto,
        Err(ReviewError::Cancelled) => return Err(ReviewError::Cancelled),
        Err(error) if es_fatal(&error) => return Err(error),
        // Timeout, proveedor lento, red o salida inválida: falla este bloque,
        // no toda la revisión.
        Err(error) => {
            return Ok(ChunkOutcome {
                indice,
                rutas,
                truncado: bloque.truncated,
                revisiones: None,
                tokens: Vec::new(),
                error_backend: Some(error),
            });
        }
    };
    let mut tokens = vec![medir_tokens(&user, system, &raw)];

    let mut revisiones = match parse_file_review(&raw) {
        Ok(revisiones) => Some(revisiones),
        Err(error) => {
            let reintento = format!("{user}{}", repair_note(&error.to_string()));
            match llamar(backend, &reintento, system, schema).await {
                Ok(raw2) => {
                    tokens.push(medir_tokens(&reintento, system, &raw2));
                    parse_file_review(&raw2).ok()
                }
                Err(ReviewError::Cancelled) => return Err(ReviewError::Cancelled),
                Err(error) if es_fatal(&error) => return Err(error),
                Err(error) => {
                    return Ok(ChunkOutcome {
                        indice,
                        rutas,
                        truncado: bloque.truncated,
                        revisiones: None,
                        tokens,
                        error_backend: Some(error),
                    });
                }
            }
        }
    };

    if revisiones.as_ref().is_some_and(Vec::is_empty) {
        revisiones = None;
    }
    Ok(ChunkOutcome {
        indice,
        rutas,
        truncado: bloque.truncated,
        revisiones,
        tokens,
        error_backend: None,
    })
}

/// Fusiona un bloque ya terminado. El llamador lo hace en orden de índice, así
/// que comentarios, walkthroughs, deduplicación y progreso no dependen del orden
/// en que terminaron las llamadas concurrentes.
#[allow(clippy::too_many_arguments)]
fn fusionar_resultado(
    resultado: ChunkOutcome,
    comentarios: &mut Vec<ReviewComment>,
    walkthroughs: &mut HashMap<String, FileWalkthrough>,
    por_ruta: &HashMap<&str, &NumberedFile>,
    opciones: &ReviewOptions,
    progress: &dyn ReviewProgress,
    done: usize,
    total: usize,
    tokens_in: &mut u64,
    tokens_out: &mut u64,
    bloques_fallidos: &mut usize,
    fallos: &mut ResumenFallos,
    truncados: &mut u32,
    ultimo_error_backend: &mut Option<ReviewError>,
) {
    if resultado.truncado {
        *truncados += 1;
    }
    for (tin, tout) in &resultado.tokens {
        *tokens_in += u64::from(*tin);
        *tokens_out += u64::from(*tout);
        progress.tokens(*tin, *tout);
    }
    if let Some(error) = &resultado.error_backend {
        *ultimo_error_backend = Some(error.clone());
    }

    let comentarios_antes = comentarios.len();
    let mut bloque_fallido = true;
    if let Some(revisiones) = resultado.revisiones {
        for revision in revisiones {
            // El fichero debe estar en este bloque (§3.7).
            if !resultado.rutas.contains(&revision.path) {
                continue;
            }
            let Some(nf) = por_ruta.get(revision.path.as_str()).copied() else {
                continue;
            };
            let mut del_fichero: Vec<ReviewComment> = Vec::new();
            for comentario in &revision.comments {
                let revisado = anchor::anchor(&revision.path, nf, comentario);
                // Filtros de §3.7: nits y confianza.
                if revisado.severity == Severity::Nit && !opciones.include_nits {
                    continue;
                }
                if revisado.confidence < opciones.min_confidence {
                    continue;
                }
                // Deduplicación por (path, start_line, category) + título similar.
                if es_duplicado(comentarios, &revisado) || es_duplicado(&del_fichero, &revisado) {
                    continue;
                }
                del_fichero.push(revisado);
            }
            let comentarios_count = del_fichero.len() as u32;
            comentarios.extend(del_fichero);
            fusionar_walkthrough(
                walkthroughs,
                FileWalkthrough {
                    path: revision.path.clone(),
                    walkthrough: revision.walkthrough,
                    change_kind: revision.change_kind,
                    status: if resultado.truncado {
                        WalkthroughStatus::Partial
                    } else {
                        WalkthroughStatus::Ok
                    },
                    comments_count: comentarios_count,
                    omitted_reason: None,
                },
            );
            bloque_fallido = false;
        }
    }

    // Los ficheros del bloque que no trajo el modelo quedan como fallidos.
    for ruta in &resultado.rutas {
        walkthroughs
            .entry(ruta.clone())
            .or_insert_with(|| fallido(ruta));
    }
    if bloque_fallido {
        *bloques_fallidos += 1;
        fallos.registrar(resultado.error_backend.as_ref());
    }
    progress.files_activity(&resultado.rutas, done, total, bloque_fallido);
    progress.partial_comments(&comentarios[comentarios_antes..]);
}

/// Una llamada al backend con el system y el user prompt; `Cancelled` del
/// proveedor se trata como cancelación de la revisión (no como error).
async fn llamar(
    backend: &dyn LlmBackend,
    user: &str,
    system: &str,
    schema: Option<&serde_json::Value>,
) -> Result<String, ReviewError> {
    backend
        .complete_raw(LlmRequest {
            prompt: user.to_string(),
            system: Some(system.to_string()),
            max_output_bytes: None,
            schema: schema.cloned(),
        })
        .await
        .map_err(|error| match error {
            AiError::Cancelled => ReviewError::Cancelled,
            error if es_error_fatal(&error) => ReviewError::BackendError(error),
            otro => ReviewError::Backend(otro.to_string()),
        })
}

/// Errores que requieren que el usuario cambie la configuración: se conservan para que la
/// capa Tauri responda con su código exacto (por ejemplo `AI_KEYRING_UNAVAILABLE`).
fn es_error_fatal(error: &AiError) -> bool {
    matches!(
        error,
        AiError::NotInstalled { .. }
            | AiError::NotLoggedIn { .. }
            | AiError::Quota { .. }
            | AiError::ConsentRequired { .. }
            | AiError::ProviderDisabled { .. }
            | AiError::AiDisabled
            | AiError::NoProviderAvailable { .. }
            | AiError::KeyringUnavailable { .. }
            | AiError::ApiKeyMissing { .. }
            | AiError::InvalidEndpoint(_)
    )
}

/// ¿Es este un error fatal para toda la revisión?
///
/// Un error es fatal cuando cualquier bloque fallaría igual: no hay proveedor
/// instalado o disponible, falta la sesión o el consentimiento, la cuota está
/// agotada o la IA está desactivada. En esos casos se propaga el error porque
/// seguir solo produciría el mismo fallo bloque tras bloque y el usuario tiene
/// que arreglar la configuración.
///
/// El resto (timeout del CLI, proveedor que termina con error, red, límite de
/// peticiones, salida inválida) se considera transitorio: falla el bloque, no
/// la revisión.
///
/// [`llamar`] aplana las variantes de [`AiError`] a [`ReviewError::Backend`]
/// con su mensaje de `Display` (la forma pública de `ReviewError` no puede
/// cambiar para conservar la variante), así que aquí se clasifica por marcadores
/// estables del texto. Los marcadores son los mensajes `#[error(...)]` de
/// `AiError` en `ariadna-ai`, que son la interfaz que ya ve el usuario y por
/// tanto se mantienen estables.
fn es_fatal(e: &ReviewError) -> bool {
    if matches!(e, ReviewError::BackendError(_)) {
        return true;
    }
    let ReviewError::Backend(msg) = e else {
        // TooLarge / BadOutput / Cancelled no son errores de configuración.
        return false;
    };
    [
        "no está instalado",                    // AiError::NotInstalled
        "no tiene sesión",                      // AiError::NotLoggedIn
        "ha agotado su cuota",                  // AiError::Quota
        "Falta el consentimiento",              // AiError::ConsentRequired
        "está desactivado en este perfil",      // AiError::ProviderDisabled
        "La IA está desactivada",               // AiError::AiDisabled
        "No hay un proveedor de IA disponible", // AiError::NoProviderAvailable
    ]
    .iter()
    .any(|m| msg.contains(m))
}

/// Cuenta los tokens de una llamada y los acumula; devuelve los de esta llamada.
fn contar_tokens(
    user: &str,
    system: &str,
    salida: &str,
    tokens_in: &mut u64,
    tokens_out: &mut u64,
) -> (u32, u32) {
    let (tin, tout) = medir_tokens(user, system, salida);
    *tokens_in += u64::from(tin);
    *tokens_out += u64::from(tout);
    (tin, tout)
}

/// Tokens de una llamada sin acumularlos, para medir bloques en paralelo.
fn medir_tokens(user: &str, system: &str, salida: &str) -> (u32, u32) {
    let tin = (estimate_tokens(user) + estimate_tokens(system)) as u32;
    let tout = estimate_tokens(salida) as u32;
    (tin, tout)
}

/// Walkthrough fallido genérico.
fn fallido(path: &str) -> FileWalkthrough {
    FileWalkthrough {
        path: path.to_string(),
        walkthrough: String::new(),
        change_kind: None,
        status: WalkthroughStatus::Failed,
        comments_count: 0,
        omitted_reason: Some("el modelo no devolvió una revisión válida de este fichero".into()),
    }
}

/// Fusiona el walkthrough de un fichero partido en varios bloques: suma los
/// comentarios, se queda con el peor estado y une los textos distintos en orden.
fn fusionar_walkthrough(map: &mut HashMap<String, FileWalkthrough>, nuevo: FileWalkthrough) {
    match map.remove(&nuevo.path) {
        None => {
            map.insert(nuevo.path.clone(), nuevo);
        }
        Some(previo) => {
            let status = match (previo.status, nuevo.status) {
                (WalkthroughStatus::Failed, s) | (s, WalkthroughStatus::Failed) => s,
                (WalkthroughStatus::Partial, _) | (_, WalkthroughStatus::Partial) => {
                    WalkthroughStatus::Partial
                }
                (WalkthroughStatus::Ok, WalkthroughStatus::Ok) => WalkthroughStatus::Ok,
            };
            let walkthrough = if previo.walkthrough.is_empty() {
                nuevo.walkthrough
            } else if nuevo.walkthrough.is_empty() || nuevo.walkthrough == previo.walkthrough {
                previo.walkthrough
            } else {
                format!("{}\n\n{}", previo.walkthrough, nuevo.walkthrough)
            };
            map.insert(
                nuevo.path.clone(),
                FileWalkthrough {
                    path: nuevo.path,
                    walkthrough,
                    change_kind: nuevo.change_kind.or(previo.change_kind),
                    status,
                    comments_count: previo.comments_count + nuevo.comments_count,
                    omitted_reason: None,
                },
            );
        }
    }
}

/// Síntesis de reserva cuando no hay llamada de síntesis (sin bloques revisables,
/// §3.4 paso 7) o esta falló.
fn sintesis_por_defecto(ctx: &ReviewContext) -> Synthesis {
    Synthesis {
        summary: format!("{} ({} ficheros cambiados)", ctx.title, ctx.files.len()),
        risk_level: crate::model::RiskLevel::Low,
        intent_matches: crate::model::IntentMatch::Unknown,
        intent_notes: String::new(),
        walkthrough_groups: Vec::new(),
        missing_tests: Vec::new(),
        highlights: Vec::new(),
    }
}

/// Deduplicación (§3.4 paso 6): misma `(path, start_line, category)` y títulos
/// similares (Jaccard ≥ 0,6 sobre palabras normalizadas).
fn es_duplicado(existentes: &[ReviewComment], nuevo: &ReviewComment) -> bool {
    existentes.iter().any(|c| {
        c.path == nuevo.path
            && c.start_line == nuevo.start_line
            && c.category == nuevo.category
            && titulos_similares(&c.title, &nuevo.title)
    })
}

/// Similitud de títulos: Jaccard de las palabras (minúsculas, alfanuméricas).
fn titulos_similares(a: &str, b: &str) -> bool {
    let palabras = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(String::from)
            .collect()
    };
    let (wa, wb) = (palabras(a), palabras(b));
    if wa.is_empty() && wb.is_empty() {
        return true;
    }
    let comunes = wa.iter().filter(|w| wb.contains(w)).count();
    let union = wa.len() + wb.len() - comunes;
    union > 0 && comunes as f64 / union as f64 >= 0.6
}

/// Prioridad de revisión de una ruta: el código primero, luego el resto (§3.5).
fn prioridad_codigo(path: &str) -> u8 {
    let p = path.to_ascii_lowercase();
    let base = p.rsplit('/').next().unwrap_or(&p);
    let es_codigo = [
        ".rs", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".py", ".cs", ".go", ".java", ".c", ".h",
        ".cpp", ".hpp", ".kt", ".swift", ".sql", ".svelte", ".vue",
    ]
    .iter()
    .any(|e| base.ends_with(e));
    let es_doc = base.ends_with(".md") || base.ends_with(".txt") || base.ends_with(".rst");
    let es_config = base.starts_with('.')
        || base.contains(".config.")
        || base.ends_with(".json")
        || base.ends_with(".toml")
        || base.ends_with(".yml")
        || base.ends_with(".yaml");
    if es_codigo {
        2
    } else if es_doc || es_config {
        0
    } else {
        1
    }
}

/// Rutas ignoradas por defecto (§3.4 paso 3): lockfiles, minificados, build,
/// generados de designer y snapshots.
fn es_ruta_ignorada(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    let base = p.rsplit('/').next().unwrap_or(&p);
    let lockfiles = [
        "cargo.lock",
        "package-lock.json",
        "yarn.lock",
        "pnpm-lock.yaml",
        "poetry.lock",
        "go.sum",
        "composer.lock",
        "gemfile.lock",
        "pipfile.lock",
        "packages.lock.json",
    ];
    lockfiles.contains(&base)
        || base.ends_with(".lock")
        || base.ends_with(".min.js")
        || base.ends_with(".min.css")
        || base.ends_with(".g.cs")
        || base.ends_with(".designer.cs")
        || base.ends_with(".g.i.cs")
        || base.ends_with(".snap")
        || p.starts_with("dist/")
        || p.contains("/dist/")
        || p.starts_with("target/")
        || p.contains("/target/")
        || p.starts_with("out/")
        || p.contains("/out/")
        || p.starts_with("build/")
        || p.contains("/build/")
}

/// Epoch Unix en milisegundos.
fn ahora_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use crate::model::{ChangeKind, CheckVerdictStatus};
    use ariadna_ai::ProviderId;
    use ariadna_hosting::{CheckStatus, FileStatus, PrFileChange};

    // --- utilidades ------------------------------------------------------------

    fn fichero(path: &str, patch: &str) -> FilePatch {
        FilePatch {
            change: PrFileChange {
                path: path.to_string(),
                old_path: None,
                status: FileStatus::Modified,
                additions: None,
                deletions: None,
                binary: false,
            },
            patch: Some(patch.to_string()),
            omitted: None,
        }
    }

    /// Fichero `src/fXX.rs` con una línea añadida larga (para forzar varios
    /// bloques con presupuestos pequeños).
    fn grande(i: usize, longitud: usize) -> FilePatch {
        let contenido = format!("let dato_{i} = \"{}\";", "x".repeat(longitud));
        fichero(
            &format!("src/f{i:02}.rs"),
            &format!(
                "--- a/src/f{i:02}.rs\n+++ b/src/f{i:02}.rs\n@@ -1 +1 @@\n-vieja\n+{contenido}\n"
            ),
        )
    }

    fn contexto(files: Vec<FilePatch>, opciones: ReviewOptions) -> ReviewContext {
        ReviewContext {
            pr_id: 42,
            source_commit: "abc123deadbeef".into(),
            iteration_id: Some(3),
            title: "Añade el módulo X".into(),
            description: "Una descripción suficientemente larga de la pull request de prueba."
                .into(),
            work_items: vec![WorkItemRef {
                id: 7,
                url: None,
                title: Some("Tarea 7".into()),
                state: None,
                work_item_type: Some("Task".into()),
                description: None,
                acceptance_criteria: None,
            }],
            files,
            policies: vec![],
            builds: vec![],
            statuses: vec![],
            builds_unknown_reason: None,
            statuses_unknown_reason: None,
            merge_conflicts: false,
            locale: "es".into(),
            custom_instructions: Some("Cuida los unwraps.".into()),
            backend_label: "fake:test".into(),
            options: opciones,
        }
    }

    /// Resumen de la síntesis válida que devuelven los backends falsos.
    const SINTESIS_RESUMEN: &str = "Síntesis del modelo para la revisión.";
    const SINTESIS_JSON: &str = r#"{"schemaVersion":1,"summary":"Síntesis del modelo para la revisión.","riskLevel":"low","intentMatches":"yes","intentNotes":"Cumple lo declarado.","walkthroughGroups":[],"missingTests":[],"highlights":["Punto destacado"]}"#;

    /// JSON de `file-review` válido para las rutas `### ` que aparecen en el
    /// prompt, con un comentario anclado en la línea 1 (añadida).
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

    /// Backend falso: registra los prompts, puede fallar las N primeras llamadas
    /// y puede cancelar el token tras la llamada K.
    struct FakeBackend {
        llamadas: AtomicUsize,
        prompts: Mutex<Vec<String>>,
        /// Las primeras N llamadas devuelven basura (y consumen reintento).
        fallar_primeras: usize,
        /// Cancelar el token al terminar la llamada K.
        cancelar_en: Option<usize>,
        cancel: CancellationToken,
        /// Llamadas (1-based) que devuelven `error` (timeout, sin sesión…).
        error_en: Vec<usize>,
        /// Error del proveedor que devuelven las llamadas de `error_en`.
        error: Option<AiError>,
    }

    impl FakeBackend {
        fn nuevo(cancel: &CancellationToken) -> Self {
            Self {
                llamadas: AtomicUsize::new(0),
                prompts: Mutex::new(Vec::new()),
                fallar_primeras: 0,
                cancelar_en: None,
                cancel: cancel.clone(),
                error_en: Vec::new(),
                error: None,
            }
        }

        fn prompts(&self) -> Vec<String> {
            self.prompts.lock().expect("prompts").clone()
        }

        fn llamadas(&self) -> usize {
            self.llamadas.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl LlmBackend for FakeBackend {
        async fn complete_raw(&self, req: LlmRequest) -> Result<String, AiError> {
            let n = self.llamadas.fetch_add(1, Ordering::SeqCst) + 1;
            self.prompts
                .lock()
                .expect("prompts")
                .push(req.prompt.clone());
            if let Some(k) = self.cancelar_en {
                if n == k {
                    self.cancel.cancel();
                }
            }
            if self.error_en.contains(&n) {
                if let Some(e) = &self.error {
                    return Err(e.clone());
                }
            }
            if req.prompt.contains("AriadnaReviewSynthesis") {
                return Ok(SINTESIS_JSON.into());
            }
            if n <= self.fallar_primeras {
                return Ok("esto desde luego no es JSON valido".into());
            }
            Ok(json_desde_prompt(&req.prompt))
        }
    }

    /// Backend con latencia y contador de llamadas simultáneas. La primera
    /// llamada tarda más para que, al paralelizar, los bloques posteriores
    /// terminen antes y se pueda comprobar que la fusión sigue siendo ordenada.
    struct BackendConcurrente {
        llamadas: AtomicUsize,
        en_curso: AtomicUsize,
        maximo: AtomicUsize,
    }

    impl BackendConcurrente {
        fn nuevo() -> Self {
            Self {
                llamadas: AtomicUsize::new(0),
                en_curso: AtomicUsize::new(0),
                maximo: AtomicUsize::new(0),
            }
        }

        fn llamadas(&self) -> usize {
            self.llamadas.load(Ordering::SeqCst)
        }

        fn maximo(&self) -> usize {
            self.maximo.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl LlmBackend for BackendConcurrente {
        async fn complete_raw(&self, req: LlmRequest) -> Result<String, AiError> {
            let llamada = self.llamadas.fetch_add(1, Ordering::SeqCst);
            let en_curso = self.en_curso.fetch_add(1, Ordering::SeqCst) + 1;
            self.maximo.fetch_max(en_curso, Ordering::SeqCst);
            let espera = if llamada == 0 {
                std::time::Duration::from_millis(80)
            } else {
                std::time::Duration::from_millis(10)
            };
            tokio::time::sleep(espera).await;
            self.en_curso.fetch_sub(1, Ordering::SeqCst);
            if req.prompt.contains("AriadnaReviewSynthesis") {
                return Ok(SINTESIS_JSON.into());
            }
            Ok(json_desde_prompt(&req.prompt))
        }
    }

    /// Backend que falla SIEMPRE con el mismo error del proveedor.
    struct BackendSiempreError {
        error: AiError,
        llamadas: AtomicUsize,
    }

    impl BackendSiempreError {
        fn nuevo(error: AiError) -> Self {
            Self {
                error,
                llamadas: AtomicUsize::new(0),
            }
        }

        fn llamadas(&self) -> usize {
            self.llamadas.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl LlmBackend for BackendSiempreError {
        async fn complete_raw(&self, _req: LlmRequest) -> Result<String, AiError> {
            self.llamadas.fetch_add(1, Ordering::SeqCst);
            Err(self.error.clone())
        }
    }

    /// Grabador de progreso.
    #[derive(Default)]
    struct Registro {
        fases: Mutex<Vec<Phase>>,
        bloques: Mutex<Vec<(usize, usize, bool)>>,
        parciales: Mutex<usize>,
        tokens: Mutex<Vec<(u32, u32)>>,
    }

    impl ReviewProgress for Registro {
        fn phase(&self, phase: Phase) {
            self.fases.lock().expect("fases").push(phase);
        }
        fn files_activity(&self, _paths: &[String], done: usize, total: usize, failed: bool) {
            self.bloques
                .lock()
                .expect("bloques")
                .push((done, total, failed));
        }
        fn partial_comments(&self, comments: &[ReviewComment]) {
            *self.parciales.lock().expect("parciales") += comments.len();
        }
        fn tokens(&self, input: u32, output: u32) {
            self.tokens.lock().expect("tokens").push((input, output));
        }
    }

    fn sin_politicas() -> CancellationToken {
        CancellationToken::new()
    }

    // --- tests -----------------------------------------------------------------

    #[tokio::test]
    async fn doce_ficheros_producen_walkthroughs_y_comentarios_anclados() {
        let files: Vec<FilePatch> = (0..12).map(|i| grande(i, 20)).collect();
        let ctx = contexto(files, ReviewOptions::default());
        let cancel = sin_politicas();
        let backend = FakeBackend::nuevo(&cancel);
        let registro = Registro::default();

        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe");

        assert!(!informe.partial);
        assert_eq!(informe.files.len(), 12, "walkthrough de los 12 ficheros");
        assert!(informe
            .files
            .iter()
            .all(|w| w.status == WalkthroughStatus::Ok));
        assert_eq!(informe.comments.len(), 12);
        for c in &informe.comments {
            let a = c.anchor.as_ref().expect("anclado");
            assert_eq!(a.line, 1);
            assert_eq!(a.side, ariadna_hosting::DiffSide::New);
            assert!(!c.on_context);
            assert_eq!(c.id.len(), 16);
        }
        assert!(informe.stats.files == 12);
        assert!(informe.stats.chunks >= 1);
        assert!(informe.stats.tokens_in > 0 && informe.stats.tokens_out > 0);
        assert!(informe.excluded.is_empty());
        // Progreso: fases en orden y al menos un bloque reportado.
        let fases = registro.fases.lock().expect("fases");
        assert_eq!(fases.first(), Some(&Phase::Collect));
        assert_eq!(fases.last(), Some(&Phase::Done));
        assert!(!registro.bloques.lock().expect("bloques").is_empty());
        assert!(
            *registro.parciales.lock().expect("parciales") >= 12,
            "los comentarios parciales se reportan"
        );
        assert!(!registro.tokens.lock().expect("tokens").is_empty());
    }

    #[tokio::test]
    async fn la_revision_paraleliza_bloques_sin_pasar_el_limite() {
        let files: Vec<FilePatch> = (0..12).map(|i| grande(i, 400)).collect();
        let ctx = contexto(
            files,
            ReviewOptions {
                max_input_tokens_per_call: 2_000,
                max_concurrency: 3,
                ..ReviewOptions::default()
            },
        );
        let cancel = sin_politicas();
        let backend = BackendConcurrente::nuevo();
        let registro = Registro::default();

        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe");

        assert!(backend.llamadas() > 3, "hay varios bloques y la síntesis");
        assert!(
            (2..=3).contains(&backend.maximo()),
            "llamadas simultáneas máximas: {}",
            backend.maximo()
        );

        let bloques = registro.bloques.lock().expect("bloques").clone();
        assert_eq!(bloques.len(), informe.stats.chunks as usize);
        assert_eq!(
            bloques.iter().map(|(done, _, _)| *done).collect::<Vec<_>>(),
            (1..=informe.stats.chunks as usize).collect::<Vec<_>>(),
            "el progreso termina los bloques en orden estable"
        );
        assert!(bloques
            .iter()
            .all(|(_, total, _)| *total == informe.stats.chunks as usize));
        assert_eq!(
            *registro.parciales.lock().expect("parciales"),
            informe.comments.len(),
            "los comentarios parciales coinciden con los validados"
        );
        let tokens = registro.tokens.lock().expect("tokens");
        let tin: u64 = tokens.iter().map(|(input, _)| u64::from(*input)).sum();
        let tout: u64 = tokens.iter().map(|(_, output)| u64::from(*output)).sum();
        assert_eq!(
            (tin, tout),
            (informe.stats.tokens_in, informe.stats.tokens_out)
        );
    }

    #[tokio::test]
    async fn el_orden_del_informe_no_depende_de_que_bloque_termine_antes() {
        let files: Vec<FilePatch> = (0..12).map(|i| grande(i, 400)).collect();
        let opciones = |max_concurrency| ReviewOptions {
            max_input_tokens_per_call: 2_000,
            max_concurrency,
            ..ReviewOptions::default()
        };

        let cancel_uno = sin_politicas();
        let backend_uno = BackendConcurrente::nuevo();
        let informe_uno = run(
            contexto(files.clone(), opciones(1)),
            &backend_uno,
            &Registro::default(),
            &cancel_uno,
        )
        .await
        .expect("informe secuencial");

        let cancel_tres = sin_politicas();
        let backend_tres = BackendConcurrente::nuevo();
        let informe_tres = run(
            contexto(files, opciones(3)),
            &backend_tres,
            &Registro::default(),
            &cancel_tres,
        )
        .await
        .expect("informe concurrente");

        assert!(backend_uno.maximo() == 1);
        assert!(backend_tres.maximo() > 1);
        assert_eq!(informe_uno.comments, informe_tres.comments);
        assert_eq!(informe_uno.files, informe_tres.files);
    }

    #[tokio::test]
    async fn el_informe_conserva_build_fallido_y_motivo_sin_scope() {
        let cancel = CancellationToken::new();
        let registro = Registro::default();
        let backend = FakeBackend::nuevo(&cancel);
        let mut ctx = contexto(vec![grande(0, 20)], ReviewOptions::default());
        ctx.builds = vec![BuildInfo {
            id: 52,
            definition_name: "CI".into(),
            status: CheckStatus::Failing,
            url: Some("https://dev.azure.com/org/proj/_build/results?buildId=52".into()),
            failed_task: Some("Test unitarios".into()),
        }];
        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe con build fallido");
        assert_eq!(informe.checks.status, CheckVerdictStatus::Fail);
        assert_eq!(informe.checks.builds[0].definition_name, "CI");
        assert_eq!(
            informe.checks.builds[0].failed_task.as_deref(),
            Some("Test unitarios")
        );

        let cancel = CancellationToken::new();
        let backend = FakeBackend::nuevo(&cancel);
        let mut ctx = contexto(vec![grande(0, 20)], ReviewOptions::default());
        ctx.builds_unknown_reason = Some("El PAT no tiene Build (Read).".into());
        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe degradado");
        assert_eq!(informe.checks.status, CheckVerdictStatus::Unknown);
        let aviso = informe
            .checks
            .local
            .iter()
            .find(|c| c.id == "builds-unknown")
            .expect("aviso de builds desconocidos");
        assert!(aviso
            .detail
            .as_deref()
            .is_some_and(|d| d.contains("Build (Read)")));

        let cancel = CancellationToken::new();
        let backend = FakeBackend::nuevo(&cancel);
        let mut ctx = contexto(vec![grande(0, 20)], ReviewOptions::default());
        ctx.statuses = vec![PolicyCheck {
            name: "Sonar / quality-gate".into(),
            status: CheckStatus::Failing,
            blocking: None,
            url: None,
            kind: Some("Status".into()),
            build_id: None,
        }];
        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe con estados fallidos");
        assert_eq!(informe.checks.status, CheckVerdictStatus::Fail);
        assert_eq!(informe.checks.azure[0].name, "Sonar / quality-gate");

        let cancel = CancellationToken::new();
        let backend = FakeBackend::nuevo(&cancel);
        let mut ctx = contexto(vec![grande(0, 20)], ReviewOptions::default());
        ctx.statuses_unknown_reason = Some("La PR no publicó estados externos.".into());
        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe sin estados");
        assert_eq!(informe.checks.status, CheckVerdictStatus::Unknown);
        assert!(informe
            .checks
            .local
            .iter()
            .any(|c| c.id == "statuses-unknown"));
    }

    #[tokio::test]
    async fn sin_estados_externos_con_politicas_y_builds_en_verde_da_pass() {
        let cancel = CancellationToken::new();
        let registro = Registro::default();
        let backend = FakeBackend::nuevo(&cancel);
        let mut ctx = contexto(vec![grande(0, 20)], ReviewOptions::default());
        ctx.policies = vec![PolicyCheck {
            name: "Reviewers".into(),
            status: CheckStatus::Passing,
            blocking: Some(true),
            url: None,
            kind: Some("Minimum number of reviewers".into()),
            build_id: None,
        }];
        ctx.builds = vec![BuildInfo {
            id: 52,
            definition_name: "CI".into(),
            status: CheckStatus::Passing,
            url: None,
            failed_task: None,
        }];
        assert!(ctx.statuses.is_empty());
        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe sin estados externos");
        assert_eq!(informe.checks.status, CheckVerdictStatus::Pass);
        assert!(!informe
            .checks
            .local
            .iter()
            .any(|c| c.id == "statuses-unknown"));
    }

    #[tokio::test]
    async fn un_comentario_con_linea_fuera_del_diff_sale_sin_ancla() {
        // Un solo fichero; el backend responde con un comentario en la línea 999.
        struct FueraDeRango;
        #[async_trait]
        impl LlmBackend for FueraDeRango {
            async fn complete_raw(&self, _req: LlmRequest) -> Result<String, AiError> {
                Ok(r#"{"schemaVersion":1,"files":[{"path":"src/f00.rs","walkthrough":"cambia","changeKind":"fix","comments":[{"side":"new","startLine":999,"endLine":999,"category":"bug","severity":"major","title":"linea inventada","body":"el modelo se fue","confidence":0.9}]}]}"#.into())
            }
        }

        let files = vec![grande(0, 20)];
        let ctx = contexto(files, ReviewOptions::default());
        let cancel = sin_politicas();
        let registro = Registro::default();
        let backend = FueraDeRango;

        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe");
        assert_eq!(informe.comments.len(), 1);
        let c = &informe.comments[0];
        assert!(c.anchor.is_none(), "comentario de fichero");
        assert!(!c.on_context);
        // §3.7: la confianza se reduce a la mitad (0,9 → 0,45) y sigue por
        // encima del mínimo 0,4.
        assert!((c.confidence - 0.45).abs() < 1e-6);
    }

    #[tokio::test]
    async fn el_env_no_se_envia_al_modelo_y_aparece_como_critical_local() {
        // Falsa a propósito y sin forma de credencial (nada de prefijos tipo AKIA).
        let secreto = "NO-ES-UNA-CLAVE-REAL";
        let files = vec![
            fichero(
                ".env",
                &format!("--- a/.env\n+++ b/.env\n@@ -1 +1 @@\n-old\n+API_KEY={secreto}\n"),
            ),
            grande(0, 20),
        ];
        let ctx = contexto(files, ReviewOptions::default());
        let cancel = sin_politicas();
        let backend = FakeBackend::nuevo(&cancel);
        let registro = Registro::default();

        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe");

        // El .env no viaja al modelo: no aparece en ningún prompt.
        let prompts = backend.prompts();
        assert!(!prompts.is_empty());
        for p in &prompts {
            assert!(!p.contains(".env"), "el .env llegó al modelo");
            assert!(!p.contains(secreto), "el secreto llegó al modelo");
        }
        // Y queda registrado como excluido y como hallazgo critical local.
        assert!(informe.excluded.contains(&".env".to_string()));
        let env = informe
            .files
            .iter()
            .find(|w| w.path == ".env")
            .expect("walkthrough del .env");
        assert_eq!(env.status, WalkthroughStatus::Failed);
        assert!(env.omitted_reason.is_some());
        let checks: Vec<&str> = informe.checks.local.iter().map(|c| c.id.as_str()).collect();
        assert!(checks.contains(&"sensitive-file"), "{checks:?}");
        assert_eq!(
            informe
                .checks
                .local
                .iter()
                .find(|c| c.id == "sensitive-file")
                .expect("check")
                .severity,
            Severity::Critical
        );
        assert_eq!(informe.checks.status, CheckVerdictStatus::Fail);
        // El único fichero revisado es el de código.
        assert_eq!(informe.stats.files, 1);
        assert_eq!(informe.comments.len(), 1);
    }

    #[tokio::test]
    async fn cancelar_a_mitad_devuelve_informe_parcial_con_lo_validado() {
        // Presupuesto pequeño: varios bloques; el backend cancela tras la
        // primera llamada, que ya devuelve JSON válido.
        let files: Vec<FilePatch> = (0..12).map(|i| grande(i, 400)).collect();
        let opciones = ReviewOptions {
            max_input_tokens_per_call: 2_000,
            ..ReviewOptions::default()
        };
        let ctx = contexto(files, opciones);
        let cancel = sin_politicas();
        let mut backend = FakeBackend::nuevo(&cancel);
        backend.cancelar_en = Some(1);
        let registro = Registro::default();

        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe parcial");

        assert!(informe.partial, "el informe debe marcarse como parcial");
        // Se validó al menos el primer bloque (su fichero quedó Ok).
        assert!(
            informe
                .files
                .iter()
                .any(|w| w.status == WalkthroughStatus::Ok),
            "algún fichero revisado antes de cancelar"
        );
        // Los ficheros posteriores quedan como fallidos por cancelación.
        assert!(informe.files.iter().any(|w| w
            .omitted_reason
            .as_deref()
            .is_some_and(|m| m.contains("cancelada"))));
        // Y no hay error: solo el informe parcial.
    }

    #[tokio::test]
    async fn bloques_con_json_invalido_quedan_como_failed_y_el_resto_sigue() {
        // Presupuesto pequeño → varios bloques; las dos primeras llamadas
        // (bloque 1 + su reintento) devuelven basura: ese bloque falla y el
        // resto se revisa con normalidad.
        let files: Vec<FilePatch> = (0..12).map(|i| grande(i, 400)).collect();
        let opciones = ReviewOptions {
            max_input_tokens_per_call: 2_000,
            ..ReviewOptions::default()
        };
        let ctx = contexto(files, opciones);
        let cancel = sin_politicas();
        let mut backend = FakeBackend::nuevo(&cancel);
        backend.fallar_primeras = 2;
        let registro = Registro::default();

        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe");

        assert!(informe.partial, "un bloque fallido marca el parcial");
        let motivo = informe
            .partial_reason
            .as_deref()
            .expect("motivo del informe parcial");
        assert!(motivo.contains("bloques fallaron"), "{motivo}");
        assert!(motivo.contains("salida JSON inválida"), "{motivo}");
        assert_eq!(informe.files.len(), 12);
        let fallidos = informe
            .files
            .iter()
            .filter(|w| w.status == WalkthroughStatus::Failed)
            .count();
        assert!(fallidos > 0, "el primer bloque queda como Failed");
        let ok = informe
            .files
            .iter()
            .filter(|w| w.status == WalkthroughStatus::Ok)
            .count();
        assert!(ok > 0, "el resto de bloques sigue");
        assert_eq!(informe.comments.len(), ok, "un comentario por fichero Ok");
        // El reintento consumió una llamada extra con la nota de reparación.
        let prompts = backend.prompts();
        assert!(
            prompts.len() >= 3,
            "bloque 1 + reintento + resto: {} llamadas",
            prompts.len()
        );
        assert!(prompts[1].contains("REJECTED"), "la segunda llamada repara");
        // El bloque fallido se reporta como tal.
        assert!(registro
            .bloques
            .lock()
            .expect("bloques")
            .iter()
            .any(|(_, _, failed)| *failed));
    }

    #[tokio::test]
    async fn si_fallan_todos_los_bloques_se_devuelve_error() {
        let files: Vec<FilePatch> = (0..3).map(|i| grande(i, 400)).collect();
        let opciones = ReviewOptions {
            max_input_tokens_per_call: 1_200,
            ..ReviewOptions::default()
        };
        let ctx = contexto(files, opciones);
        let cancel = sin_politicas();
        let mut backend = FakeBackend::nuevo(&cancel);
        backend.fallar_primeras = 100; // todo basura
        let registro = Registro::default();

        let err = run(ctx, &backend, &registro, &cancel)
            .await
            .expect_err("todos los bloques fallidos");
        assert!(matches!(err, ReviewError::BadOutput(_)));
        assert_eq!(err.code(), "AI_REVIEW_BAD_OUTPUT");
    }

    #[tokio::test]
    async fn un_timeout_en_un_bloque_no_mata_la_revision() {
        // Varios bloques; la llamada del PRIMER bloque agota el tiempo de
        // espera del CLI: ese bloque falla, sus ficheros quedan como fallidos
        // y el resto se revisa con normalidad.
        let files: Vec<FilePatch> = (0..12).map(|i| grande(i, 400)).collect();
        let opciones = ReviewOptions {
            max_input_tokens_per_call: 2_000,
            ..ReviewOptions::default()
        };
        let ctx = contexto(files, opciones);
        let cancel = sin_politicas();
        let mut backend = FakeBackend::nuevo(&cancel);
        backend.error = Some(AiError::Timeout {
            provider: ProviderId::Claude,
        });
        backend.error_en = vec![1];
        let registro = Registro::default();

        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe");

        assert!(informe.partial, "el bloque con timeout marca el parcial");
        let motivo = informe
            .partial_reason
            .as_deref()
            .expect("motivo del informe parcial");
        assert!(motivo.contains("timeout del backend"), "{motivo}");
        assert_eq!(informe.files.len(), 12);
        let fallidos = informe
            .files
            .iter()
            .filter(|w| w.status == WalkthroughStatus::Failed)
            .count();
        let ok = informe
            .files
            .iter()
            .filter(|w| w.status == WalkthroughStatus::Ok)
            .count();
        assert!(fallidos > 0, "los ficheros del bloque con timeout fallan");
        assert!(ok > 0, "el resto de bloques se revisa igual");
        assert_eq!(informe.comments.len(), ok, "un comentario por fichero Ok");
        // La revisión siguió tras el bloque fallido.
        assert!(
            backend.llamadas() > 1,
            "hay más llamadas tras el timeout: {}",
            backend.llamadas()
        );
        // El bloque con timeout se reporta como fallido por `files_activity`.
        assert!(registro
            .bloques
            .lock()
            .expect("bloques")
            .iter()
            .any(|(_, _, failed)| *failed));
    }

    #[tokio::test]
    async fn el_motivo_parcial_resume_el_error_del_cli_sin_secretos_ni_volcados() {
        let files: Vec<FilePatch> = (0..12).map(|i| grande(i, 400)).collect();
        let opciones = ReviewOptions {
            max_input_tokens_per_call: 2_000,
            max_concurrency: 1,
            ..ReviewOptions::default()
        };
        let ctx = contexto(files, opciones);
        let cancel = sin_politicas();
        let mut backend = FakeBackend::nuevo(&cancel);
        // Se construye en tiempo de ejecución para no dejar una credencial
        // con forma real en el repositorio.
        let secreto = format!("sk-{}", "A".repeat(48));
        backend.error = Some(AiError::ProviderFailed {
            provider: ProviderId::Codex,
            exit_code: Some(7),
            detail: format!("token={secreto} {}", "x".repeat(5_000)),
        });
        backend.error_en = vec![1];
        let registro = Registro::default();

        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe parcial");

        let motivo = informe
            .partial_reason
            .as_deref()
            .expect("motivo del informe parcial");
        assert!(motivo.contains("1 de"), "{motivo}");
        assert!(motivo.contains("error del CLI (código 7)"), "{motivo}");
        assert!(motivo.contains("[REDACTED]"), "{motivo}");
        assert!(!motivo.contains(&secreto), "la clave llegó al motivo");
        assert!(!motivo.contains('\n'), "el detalle debe ser de una línea");
        assert!(
            motivo.chars().count() <= 700,
            "el motivo no debe volcar la salida: {} caracteres",
            motivo.chars().count()
        );
    }

    #[tokio::test]
    async fn el_reintento_de_reparacion_con_timeout_no_mata_la_revision() {
        // El primer bloque devuelve JSON inválido y su reintento de reparación
        // se queda sin tiempo: el bloque falla (como si el parseo saliera
        // vacío) y el resto de bloques se revisa con normalidad.
        let files: Vec<FilePatch> = (0..12).map(|i| grande(i, 400)).collect();
        let opciones = ReviewOptions {
            max_input_tokens_per_call: 2_000,
            ..ReviewOptions::default()
        };
        let ctx = contexto(files, opciones);
        let cancel = sin_politicas();
        let mut backend = FakeBackend::nuevo(&cancel);
        backend.fallar_primeras = 1; // bloque 1: basura → reintento
        backend.error = Some(AiError::Timeout {
            provider: ProviderId::Claude,
        });
        backend.error_en = vec![2]; // reintento del bloque 1: timeout
        let registro = Registro::default();

        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe");

        assert!(informe.partial);
        let fallidos = informe
            .files
            .iter()
            .filter(|w| w.status == WalkthroughStatus::Failed)
            .count();
        let ok = informe
            .files
            .iter()
            .filter(|w| w.status == WalkthroughStatus::Ok)
            .count();
        assert!(fallidos > 0, "el bloque cuyo reinteto falló queda Failed");
        assert!(ok > 0, "el resto de bloques sigue");
        assert_eq!(informe.comments.len(), ok);
    }

    #[tokio::test]
    async fn timeout_en_todos_los_bloques_devuelve_error() {
        // Si TODOS los bloques agotan el tiempo de espera no hay informe vacío:
        // se devuelve el error del backend.
        let files: Vec<FilePatch> = (0..12).map(|i| grande(i, 400)).collect();
        let opciones = ReviewOptions {
            max_input_tokens_per_call: 2_000,
            ..ReviewOptions::default()
        };
        let ctx = contexto(files, opciones);
        let cancel = sin_politicas();
        let backend = BackendSiempreError::nuevo(AiError::Timeout {
            provider: ProviderId::Claude,
        });
        let registro = Registro::default();

        let err = run(ctx, &backend, &registro, &cancel)
            .await
            .expect_err("todos los bloques con timeout");
        assert!(matches!(err, ReviewError::Backend(_)));
        assert_eq!(err.code(), "AI_REVIEW_BACKEND_FAILED");
        assert!(err.to_string().contains("tardó demasiado"));
    }

    #[tokio::test]
    async fn un_error_fatal_de_configuracion_aborta_la_revision() {
        // Sin sesión no tiene sentido seguir: todos los bloques fallarían
        // igual. El error se propaga ya en el primer bloque.
        let files: Vec<FilePatch> = (0..3).map(|i| grande(i, 20)).collect();
        let ctx = contexto(
            files,
            ReviewOptions {
                max_concurrency: 1,
                ..ReviewOptions::default()
            },
        );
        let cancel = sin_politicas();
        let backend = BackendSiempreError::nuevo(AiError::NotLoggedIn {
            provider: ProviderId::Claude,
            login_command: "claude login".into(),
        });
        let registro = Registro::default();

        let err = run(ctx, &backend, &registro, &cancel)
            .await
            .expect_err("error fatal propagado");
        assert!(matches!(err, ReviewError::BackendError(_)));
        assert_eq!(err.code(), "AI_REVIEW_BACKEND_FAILED");
        assert!(err.to_string().contains("no tiene sesión"));
        // No se intentó ningún bloque más tras el error fatal.
        assert_eq!(
            backend.llamadas(),
            1,
            "el error fatal se propaga sin probar más bloques"
        );
    }

    #[tokio::test]
    async fn un_error_fatal_concurrente_no_lanza_los_bloques_restantes() {
        let files: Vec<FilePatch> = (0..12).map(|i| grande(i, 400)).collect();
        let ctx = contexto(
            files,
            ReviewOptions {
                max_input_tokens_per_call: 2_000,
                max_concurrency: 2,
                ..ReviewOptions::default()
            },
        );
        let cancel = sin_politicas();
        let backend = BackendSiempreError::nuevo(AiError::NotLoggedIn {
            provider: ProviderId::Claude,
            login_command: "claude login".into(),
        });
        let registro = Registro::default();

        let err = run(ctx, &backend, &registro, &cancel)
            .await
            .expect_err("error fatal propagado");
        assert!(matches!(err, ReviewError::BackendError(_)));
        assert!(
            backend.llamadas() <= 2,
            "solo arrancan los bloques que caben en la concurrencia: {}",
            backend.llamadas()
        );
    }

    #[test]
    fn es_fatal_distingue_configuracion_de_transitorios() {
        let timeout = ReviewError::Backend(
            AiError::Timeout {
                provider: ProviderId::Claude,
            }
            .to_string(),
        );
        assert!(!es_fatal(&timeout), "el timeout es transitorio");
        let proveedor_caido = ReviewError::Backend(
            AiError::ProviderFailed {
                provider: ProviderId::Claude,
                exit_code: Some(1),
                detail: "boom".into(),
            }
            .to_string(),
        );
        assert!(
            !es_fatal(&proveedor_caido),
            "un CLI que muere es transitorio"
        );
        let limite = ReviewError::Backend(
            AiError::RateLimited {
                retry_after_secs: 30,
            }
            .to_string(),
        );
        assert!(!es_fatal(&limite), "el límite de peticiones es transitorio");

        assert!(es_fatal(&ReviewError::Backend(
            AiError::NotLoggedIn {
                provider: ProviderId::Claude,
                login_command: "claude login".into(),
            }
            .to_string()
        )));
        assert!(es_fatal(&ReviewError::Backend(
            AiError::Quota {
                provider: ProviderId::Claude,
                detail: "límite semanal".into(),
            }
            .to_string()
        )));
        assert!(es_fatal(&ReviewError::Backend(
            AiError::NotInstalled {
                provider: ProviderId::Codex,
                hint: "instálalo".into(),
            }
            .to_string()
        )));
        assert!(!es_fatal(&ReviewError::TooLarge));
        assert!(!es_fatal(&ReviewError::Cancelled));
        assert!(!es_fatal(&ReviewError::BadOutput("x".into())));
    }

    #[test]
    fn el_tope_por_defecto_por_llamada_cabe_en_el_timeout_del_cli() {
        // El default debe estar en el rango pedido para el CLI (12 000–14 000):
        // bloques más pequeños terminan dentro del timeout específico de 180 s.
        let por_defecto = ReviewOptions::default().max_input_tokens_per_call;
        assert!(
            (12_000..=14_000).contains(&por_defecto),
            "el default debe estar entre 12 000 y 14 000: {por_defecto}"
        );
        assert_eq!(ReviewOptions::default().max_concurrency, 3);
        // Y con ese default un contexto grande NO cabe en un solo bloque:
        // más bloques, pero cada uno termina dentro del timeout.
        let files: Vec<FilePatch> = (0..30).map(|i| grande(i, 4_000)).collect();
        let bloques = chunk(&files, por_defecto as usize);
        assert!(
            bloques.len() > 1,
            "un contexto grande produce varios bloques, hubo {}",
            bloques.len()
        );
    }

    #[tokio::test]
    async fn superar_el_tope_global_de_tokens_da_too_large() {
        let files: Vec<FilePatch> = (0..5).map(|i| grande(i, 200)).collect();
        let opciones = ReviewOptions {
            max_total_input_tokens: 10,
            ..ReviewOptions::default()
        };
        let ctx = contexto(files, opciones);
        let cancel = sin_politicas();
        let backend = FakeBackend::nuevo(&cancel);
        let registro = Registro::default();

        let err = run(ctx, &backend, &registro, &cancel)
            .await
            .expect_err("demasiado grande");
        assert_eq!(err, ReviewError::TooLarge);
        assert_eq!(err.code(), "AI_REVIEW_TOO_LARGE");
        // Nada viajó al modelo.
        assert!(backend.prompts().is_empty());
    }

    #[tokio::test]
    async fn el_max_filos_prioriza_codigo_y_rellena_walkthroughs() {
        // 4 ficheros: 2 de código y 2 de docs; max_files = 2 → se quedan los de
        // código y los de docs quedan omitidos.
        let files = vec![
            fichero("docs/README.md", "--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y\n"),
            fichero("docs/CAMBIOS.md", "--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y\n"),
            grande(0, 20),
            grande(1, 20),
        ];
        let opciones = ReviewOptions {
            max_files: 2,
            ..ReviewOptions::default()
        };
        let ctx = contexto(files, opciones);
        let cancel = sin_politicas();
        let backend = FakeBackend::nuevo(&cancel);
        let registro = Registro::default();

        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe");
        assert_eq!(informe.stats.files, 2, "solo se revisan los de código");
        assert_eq!(informe.comments.len(), 2);
        for doc in ["docs/README.md", "docs/CAMBIOS.md"] {
            assert!(
                informe.excluded.contains(&doc.to_string()),
                "{doc} excluido"
            );
            let w = informe
                .files
                .iter()
                .find(|w| w.path == doc)
                .expect("walkthrough");
            assert_eq!(w.status, WalkthroughStatus::Failed);
            assert!(w
                .omitted_reason
                .as_deref()
                .is_some_and(|m| m.contains("priorizó")));
        }
        // Ningún prompt lleva los docs.
        assert!(backend.prompts().iter().all(|p| !p.contains("### docs/")));
    }

    #[tokio::test]
    async fn los_lockfiles_y_generados_se_ignoran() {
        let files = vec![
            fichero("Cargo.lock", "--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y\n"),
            fichero("web/app.min.js", "--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y\n"),
            fichero("ui/Form.Designer.cs", "--- a\n+++ b\n@@ -1 +1 @@\n-x\n+y\n"),
            fichero("img/logo.png", ""), // sin parche: binario
            grande(0, 20),
        ];
        let mut files = files;
        files[3].patch = None;
        files[3].change.binary = true;
        let ctx = contexto(files, ReviewOptions::default());
        let cancel = sin_politicas();
        let backend = FakeBackend::nuevo(&cancel);
        let registro = Registro::default();

        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe");
        for ruta in ["Cargo.lock", "web/app.min.js", "ui/Form.Designer.cs"] {
            assert!(informe.excluded.contains(&ruta.to_string()), "{ruta}");
        }
        assert_eq!(informe.stats.files, 1, "solo el .rs");
        assert!(backend.prompts().iter().all(|p| {
            !p.contains("### Cargo.lock")
                && !p.contains("### web/app.min.js")
                && !p.contains("### ui/Form.Designer.cs")
        }));
        // El binario queda omitido pero no «excluido por sensible».
        let logo = informe
            .files
            .iter()
            .find(|w| w.path == "img/logo.png")
            .expect("logo");
        assert_eq!(logo.status, WalkthroughStatus::Failed);
    }

    #[tokio::test]
    async fn la_sintesis_se_pide_con_uno_y_varios_bloques() {
        // Con varios bloques hay una llamada de síntesis.
        let files: Vec<FilePatch> = (0..12).map(|i| grande(i, 400)).collect();
        let opciones = ReviewOptions {
            max_input_tokens_per_call: 2_000,
            ..ReviewOptions::default()
        };
        let ctx = contexto(files, opciones);
        let cancel = sin_politicas();
        let backend = FakeBackend::nuevo(&cancel);
        let registro = Registro::default();
        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe");
        let prompts = backend.prompts();
        assert_eq!(
            prompts
                .iter()
                .filter(|p| p.contains("AriadnaReviewSynthesis"))
                .count(),
            1,
            "hay una llamada de síntesis"
        );
        assert!(informe.stats.chunks > 1);
        assert_eq!(informe.synthesis.summary, SINTESIS_RESUMEN);
        assert!(!informe.partial);

        // Con un solo bloque también se pide la síntesis (§3.4 paso 7).
        let files1: Vec<FilePatch> = (0..2).map(|i| grande(i, 20)).collect();
        let ctx1 = contexto(files1, ReviewOptions::default());
        let cancel1 = sin_politicas();
        let backend1 = FakeBackend::nuevo(&cancel1);
        let registro1 = Registro::default();
        let informe1 = run(ctx1, &backend1, &registro1, &cancel1)
            .await
            .expect("informe");
        assert_eq!(
            backend1
                .prompts()
                .iter()
                .filter(|p| p.contains("AriadnaReviewSynthesis"))
                .count(),
            1,
            "también hay una llamada de síntesis con un solo bloque"
        );
        assert_eq!(informe1.stats.chunks, 1);
        assert_eq!(informe1.synthesis.summary, SINTESIS_RESUMEN);
        assert!(!informe1.partial);
    }

    #[tokio::test]
    async fn una_sintesis_invalida_con_un_bloque_deja_el_informe_parcial() {
        struct SintesisInvalida;
        #[async_trait]
        impl LlmBackend for SintesisInvalida {
            async fn complete_raw(&self, req: LlmRequest) -> Result<String, AiError> {
                if req.prompt.contains("AriadnaReviewSynthesis") {
                    Ok("esto no es JSON de síntesis".into())
                } else {
                    Ok(json_desde_prompt(&req.prompt))
                }
            }
        }

        let ctx = contexto(vec![grande(0, 20)], ReviewOptions::default());
        let cancel = sin_politicas();
        let informe = run(ctx, &SintesisInvalida, &Registro::default(), &cancel)
            .await
            .expect("informe");

        assert!(informe.partial);
        assert!(informe
            .partial_reason
            .as_deref()
            .is_some_and(|m| m.contains("síntesis final")));
        assert_eq!(informe.stats.chunks, 1);
        assert_eq!(informe.files.len(), 1);
        assert_eq!(informe.files[0].status, WalkthroughStatus::Ok);
        assert_eq!(informe.comments.len(), 1);
        assert_eq!(
            informe.synthesis.summary,
            "Añade el módulo X (1 ficheros cambiados)"
        );
    }

    #[tokio::test]
    async fn sin_ficheros_revisables_no_se_llama_al_modelo() {
        let ctx = contexto(vec![], ReviewOptions::default());
        let cancel = sin_politicas();
        let backend = FakeBackend::nuevo(&cancel);
        let informe = run(ctx, &backend, &Registro::default(), &cancel)
            .await
            .expect("informe");
        assert_eq!(backend.llamadas(), 0);
        assert_eq!(informe.stats.chunks, 0);
        assert!(!informe.partial);

        // Solo un fichero sensible: tampoco hay bloques ni síntesis.
        let patch = "--- a/.env\n+++ b/.env\n@@ -1 +1 @@\n-old\n+NUEVO=1\n";
        let files = vec![fichero(".env", patch)];
        let ctx = contexto(files, ReviewOptions::default());
        let cancel = sin_politicas();
        let backend = FakeBackend::nuevo(&cancel);
        let informe = run(ctx, &backend, &Registro::default(), &cancel)
            .await
            .expect("informe");
        assert_eq!(backend.llamadas(), 0);
        assert_eq!(informe.stats.chunks, 0);
        assert!(!informe.partial);
    }

    #[test]
    fn fusionar_walkthrough_une_textos_distintos_en_orden_y_deja_uno_si_son_iguales() {
        fn w(texto: &str) -> FileWalkthrough {
            FileWalkthrough {
                path: "src/a.rs".into(),
                walkthrough: texto.into(),
                change_kind: Some(ChangeKind::Feature),
                status: WalkthroughStatus::Ok,
                comments_count: 1,
                omitted_reason: None,
            }
        }

        let mut distintos = HashMap::new();
        fusionar_walkthrough(&mut distintos, w("primero"));
        fusionar_walkthrough(&mut distintos, w("segundo"));
        let fusionado = distintos.get("src/a.rs").expect("walkthrough");
        assert_eq!(fusionado.walkthrough, "primero\n\nsegundo");
        assert_eq!(fusionado.comments_count, 2);
        assert_eq!(fusionado.status, WalkthroughStatus::Ok);

        let mut iguales = HashMap::new();
        fusionar_walkthrough(&mut iguales, w("igual"));
        fusionar_walkthrough(&mut iguales, w("igual"));
        let fusionado = iguales.get("src/a.rs").expect("walkthrough");
        assert_eq!(fusionado.walkthrough, "igual");
        assert_eq!(fusionado.comments_count, 2);
        assert_eq!(fusionado.status, WalkthroughStatus::Ok);
    }

    #[tokio::test]
    async fn los_comentarios_duplicados_entre_bloques_se_deduplican() {
        // El mismo fichero en dos bloques (partido por hunks) devuelve el mismo
        // comentario dos veces: debe quedar uno.
        let mut parche = String::from("--- a/src/grande.rs\n+++ b/src/grande.rs\n");
        for base in [1u32, 1000] {
            parche.push_str(&format!("@@ -{base},30 +{base},30 @@\n"));
            for k in 0..30 {
                parche.push_str(&format!("+linea-{base}-{k}\n"));
            }
        }
        let ctx = contexto(
            vec![fichero("src/grande.rs", &parche)],
            ReviewOptions {
                max_input_tokens_per_call: 900,
                ..ReviewOptions::default()
            },
        );
        let cancel = sin_politicas();
        let backend = FakeBackend::nuevo(&cancel);
        let registro = Registro::default();

        let informe = run(ctx, &backend, &registro, &cancel)
            .await
            .expect("informe");
        // Cada bloque comenta la línea 1 del fichero con el mismo título.
        assert!(informe.stats.chunks >= 2, "esperaba varios bloques");
        let del_fichero: Vec<&ReviewComment> = informe
            .comments
            .iter()
            .filter(|c| c.path == "src/grande.rs")
            .collect();
        assert_eq!(
            del_fichero.len(),
            1,
            "el duplicado se elimina: {:?}",
            del_fichero
        );
    }

    #[test]
    fn los_titulos_similares_se_detectan() {
        assert!(titulos_similares(
            "Posible unwrap en el parser",
            "posible UNWRAP en el parser!"
        ));
        assert!(!titulos_similares(
            "Posible unwrap en el parser",
            "Falta manejar el error de red"
        ));
        assert!(titulos_similares("", "  "));
    }

    #[test]
    fn el_error_muestra_mensaje_en_espanol_y_codigo() {
        assert!(ReviewError::TooLarge.to_string().contains("tope"));
        assert_eq!(ReviewError::TooLarge.code(), "AI_REVIEW_TOO_LARGE");
        assert!(ReviewError::Backend("boom".into())
            .to_string()
            .contains("backend de IA falló"));
        assert_eq!(
            ReviewError::BadOutput("x".into()).code(),
            "AI_REVIEW_BAD_OUTPUT"
        );
        assert_eq!(ReviewError::Cancelled.code(), "AI_REVIEW_CANCELLED");
    }
}
