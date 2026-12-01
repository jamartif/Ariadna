//! `pr-reviews/`: último informe de revisión de PR por (remoto, PR) en el directorio de
//! datos (plan `docs/plans/ai-pr-review-azure-devops.md`, §3.1 «Persistencia del informe»
//! y decisión 10 de §8.4).
//!
//! * Un JSON por PR, con versión de formato y escritura atómica (tmp + rename), igual que
//!   `session.json` y `ai-settings.json`.
//! * Tope de 2 MB: si el informe serializado se pasa, se guarda sin los cuerpos de los
//!   comentarios y se marca `truncated`.
//! * El remoto se sanean para el nombre de carpeta (nada de `..`, separadores ni caracteres
//!   de control en la ruta) y se acompaña de un hash del valor original para que dos remotos
//!   que se sanean igual no pisen los informes del otro.
//! * Nunca se registra el contenido del informe: los errores solo llevan el código `IO` y,
//!   como detalle, lo que diga el sistema operativo.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ariadna_review::ReviewReport;
use serde::{Deserialize, Serialize};

use super::app::AppCore;
use super::error::{ApiError, ApiResult};

/// Versión actual del formato en disco.
pub const STORED_REPORT_FORMAT: u32 = 1;
/// Tope del JSON serializado: por encima se guarda sin los cuerpos de los comentarios.
const MAX_SERIALIZED_BYTES: usize = 2 * 1024 * 1024;
/// Tope del trozo legible del remoto en el nombre de la carpeta.
const MAX_REMOTE_PART: usize = 48;
/// Subcarpeta del directorio de datos donde viven los informes.
const SUBDIR: &str = "pr-reviews";

/// Informe guardado: el informe tal cual más la envoltura de versión, fecha y truncado.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredReport {
    pub format: u32,
    /// Epoch Unix en milisegundos.
    pub saved_at: u64,
    /// `true` si los cuerpos de los comentarios se quitaron al guardarlo (tope de 2 MB).
    pub truncated: bool,
    pub report: ReviewReport,
}

/// Persistencia de informes de revisión: uno por (remoto, PR).
#[derive(Debug, Clone)]
pub struct PrReviewStore {
    /// Carpeta de datos de la app; los informes van a `<dir>/pr-reviews/`.
    dir: PathBuf,
}

fn io_error(what: &str, e: std::io::Error) -> ApiError {
    ApiError::new("IO", what, Some(e.to_string()))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// FNV-1a de 64 bits (estable entre versiones de Rust; mismo truco que
/// `ReviewReport::new_id`).
fn fnv1a(bytes: &[u8]) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

/// Remoto saneado para nombre de carpeta: solo alfanuméricos y `_`; el resto (incluidos
/// `/`, `\`, `.` y caracteres de control) se pliega a `-`. Nunca vacío.
fn sanitize_remote(remote: &str) -> String {
    let mut out = String::new();
    let mut last_sep = false;
    for c in remote.chars() {
        if out.len() >= MAX_REMOTE_PART {
            break;
        }
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
            last_sep = false;
        } else if !last_sep {
            out.push('-');
            last_sep = true;
        }
    }
    let out = out.trim_matches('-').to_owned();
    if out.is_empty() {
        "remoto".to_owned()
    } else {
        out
    }
}

/// Nombre de la carpeta del remoto: parte legible + hash del remoto original (dos remotos
/// que se sanean igual no comparten informes).
fn remote_dir_name(remote: &str) -> String {
    format!(
        "{}.{:016x}",
        sanitize_remote(remote),
        fnv1a(remote.as_bytes())
    )
}

/// `a.json` → `a.json.tmp` (hermano, para el rename atómico).
fn sibling(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(suffix);
    file.with_file_name(name)
}

fn serialize(stored: &StoredReport) -> ApiResult<Vec<u8>> {
    let mut json = serde_json::to_vec_pretty(stored).map_err(|e| {
        ApiError::new(
            "IO",
            "No se pudo serializar el informe de revisión.",
            Some(e.to_string()),
        )
    })?;
    json.push(b'\n');
    Ok(json)
}

/// Escritura atómica: temporal hermano + rename (como `session.json`).
fn write_atomic(file: &Path, json: &[u8]) -> ApiResult<()> {
    let dir = file
        .parent()
        .ok_or_else(|| ApiError::new("IO", "No se pudo guardar el informe de revisión.", None))?;
    fs::create_dir_all(dir)
        .map_err(|e| io_error("No se pudo crear la carpeta de informes de revisión.", e))?;
    let tmp = sibling(file, ".tmp");
    let result = (|| {
        let mut h = fs::File::create(&tmp)?;
        h.write_all(json)?;
        h.sync_all()?;
        fs::rename(&tmp, file)
    })();
    result
        .inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
        .map_err(|e| io_error("No se pudo guardar el informe de revisión.", e))
}

impl PrReviewStore {
    /// `dir` es la carpeta de datos de la app (la de `recents.json` y `session.json`).
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// Store en el directorio de datos estándar de Ariadna. No es el trait `Default`
    /// porque localizar la carpeta puede fallar.
    #[allow(clippy::should_implement_trait)]
    pub fn default() -> ApiResult<Self> {
        let dir = super::app::default_data_dir().map_err(|e| {
            ApiError::new(
                "IO",
                "No se pudo localizar el directorio de datos de Ariadna.",
                Some(e),
            )
        })?;
        Ok(Self::new(dir))
    }

    /// `<datos>/pr-reviews/<remoto>/pr-<id>.json`.
    fn file(&self, remote: &str, pr_id: u64) -> PathBuf {
        self.dir
            .join(SUBDIR)
            .join(remote_dir_name(remote))
            .join(format!("pr-{pr_id}.json"))
    }

    /// Guarda el último informe de esa PR (pisa el anterior). Si el JSON serializado pasa
    /// de 2 MB, se guardan los comentarios sin `body` y `truncated: true`.
    pub fn save(&self, remote: &str, report: &ReviewReport) -> ApiResult<()> {
        let mut stored = StoredReport {
            format: STORED_REPORT_FORMAT,
            saved_at: now_ms(),
            truncated: false,
            report: report.clone(),
        };
        let mut json = serialize(&stored)?;
        if json.len() > MAX_SERIALIZED_BYTES {
            stored.truncated = true;
            for c in &mut stored.report.comments {
                c.body.clear();
            }
            json = serialize(&stored)?;
        }
        write_atomic(&self.file(remote, report.pr_id), &json)
    }

    /// Último informe guardado de esa PR: `None` si no hay (o si lo escribió un Ariadna
    /// con un formato más nuevo, que no se interpreta ni se pisa).
    pub fn load(&self, remote: &str, pr_id: u64) -> ApiResult<Option<StoredReport>> {
        let file = self.file(remote, pr_id);
        let bytes = match fs::read(&file) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(io_error(
                    "No se pudo leer el informe de revisión guardado.",
                    e,
                ))
            }
        };
        match serde_json::from_slice::<StoredReport>(&bytes) {
            Ok(d) if d.format == STORED_REPORT_FORMAT => Ok(Some(d)),
            Ok(_) => Ok(None),
            Err(e) => Err(ApiError::new(
                "IO",
                "El informe de revisión guardado está dañado y no se puede leer.",
                Some(e.to_string()),
            )),
        }
    }

    /// Borra los informes guardados: el de esa PR, o todos los del remoto si `pr_id` es
    /// `None` (también los temporales). Devuelve cuántos informes ha borrado.
    pub fn clear(&self, remote: &str, pr_id: Option<u64>) -> ApiResult<usize> {
        match pr_id {
            Some(id) => {
                let file = self.file(remote, id);
                let removed = fs::remove_file(&file);
                // Su temporal, si quedó de una escritura interrumpida.
                let _ = fs::remove_file(sibling(&file, ".tmp"));
                removed.map(|_| 1).or_else(|e| {
                    if e.kind() == std::io::ErrorKind::NotFound {
                        Ok(0)
                    } else {
                        Err(io_error(
                            "No se pudo borrar el informe de revisión guardado.",
                            e,
                        ))
                    }
                })
            }
            None => {
                let dir = self.dir.join(SUBDIR).join(remote_dir_name(remote));
                let entries = match fs::read_dir(&dir) {
                    Ok(e) => e,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
                    Err(e) => {
                        return Err(io_error(
                            "No se pudo borrar los informes de revisión guardados.",
                            e,
                        ))
                    }
                };
                let count = entries
                    .flatten()
                    .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                    .count();
                fs::remove_dir_all(&dir).map_err(|e| {
                    io_error("No se pudo borrar los informes de revisión guardados.", e)
                })?;
                Ok(count)
            }
        }
    }
}

impl AppCore {
    /// Borra los informes de revisión guardados de esa pestaña (botón de ajustes,
    /// decisión 10 de §8.4): solo los de la PR indicada, o todos los de su remoto si
    /// `pr_id` es `None`. Devuelve cuántos ha borrado.
    pub async fn ai_review_forget(&self, tab_id: &str, pr_id: Option<u64>) -> ApiResult<usize> {
        let (session, _meta) = self.live(tab_id)?;
        let snap = Self::fresh_snapshot(&session).await;
        let Some(remote) = super::pr_ops::pick_remote(&snap.remotes) else {
            // Sin remoto no puede haber informes guardados para esta pestaña.
            return Ok(0);
        };
        self.inner.pr_review.clear(&remote.fetch_url, pr_id)
    }
}
