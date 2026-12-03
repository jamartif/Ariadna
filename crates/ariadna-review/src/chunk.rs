//! Empaquetado de diffs en bloques con presupuesto de tokens (§3.5 del plan).
//!
//! La unidad es el fichero: se renumera con [`crate::numbered`] y se empaqueta con
//! *bin packing* voraz, en orden **(directorio, nombre)** para que los ficheros
//! relacionados caigan en el mismo bloque. Del presupuesto del bloque se reserva
//! un 15 % para las instrucciones del prompt y un 25 % para la salida del modelo:
//! los ficheros solo pueden usar el 60 % restante.
//!
//! Un fichero que no cabe entero se parte por hunks: cada partida cubre una región
//! contigua del fichero (hunks separados por [`SPLIT_CONTEXT_LINES`] líneas nuevas
//! o menos) y conserva la cabecera `###`. Un hunk que no cabe ni solo se trunca
//! por el final con una marca y el bloque queda marcado como truncado (el
//! walkthrough debe indicar «revisión parcial»).
//!
//! Los ficheros sin parche (binarios, omitidos por el proveedor) no se empaquetan:
//! el pipeline los registra como omitidos con su motivo. `budget_tokens` debe ser
//! razonable (mayor que la cabecera de un fichero): con presupuestos absurdos la
//! garantía de no superar el presupuesto no se puede mantener.

use ariadna_hosting::FilePatch;

use crate::numbered::{self, NumberedFile, NumberedHunk};
use crate::tokens::estimate_tokens;

/// Reserva del presupuesto para las instrucciones del prompt (§3.5: ~15 %).
pub const INSTRUCTIONS_RESERVE_PERCENT: usize = 15;
/// Reserva del presupuesto para la salida del modelo (§3.5: ~25 %).
pub const OUTPUT_RESERVE_PERCENT: usize = 25;
/// Contexto conservado al partir un fichero grande: hunks separados por más de
/// estas líneas nuevas arrancan una partida nueva (§3.5, «±20 líneas de contexto»).
pub const SPLIT_CONTEXT_LINES: u32 = 20;

/// Marca que cierra un hunk truncado (§3.5: el walkthrough debe indicarlo).
const MARCA_TRUNCADO: &str = "… [truncado: se omiten líneas del final]";

/// Bloque de revisión: el texto que se envía en una llamada al LLM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// Texto numerado de cada fichero (o partida de un fichero partido), en orden
    /// (directorio, nombre). La cabecera `### ruta …` identifica el fichero.
    pub files: Vec<String>,
    /// Tokens estimados del bloque (solo `files`; las reservas van aparte).
    pub tokens: usize,
    /// Algún fichero del bloque quedó truncado (§3.5, «revisión parcial»).
    pub truncated: bool,
}

/// Reparte los ficheros con parche en bloques de hasta `budget_tokens` tokens
/// (descontadas las reservas de instrucciones y salida; véase el módulo).
///
/// Determinista: mismo input, mismos bloques. Los ficheros sin parche se ignoran.
pub fn chunk(files: &[FilePatch], budget_tokens: usize) -> Vec<Chunk> {
    let usable = usable_budget(budget_tokens);

    let mut numbered: Vec<NumberedFile> = files
        .iter()
        .filter(|f| f.patch.is_some())
        .map(numbered::number_file)
        .collect();
    // Orden (directorio, nombre): los relacionados caen juntos (§3.5).
    numbered.sort_by(|a, b| sort_key(&a.path).cmp(&sort_key(&b.path)));

    // Partidas: un fichero entero o una región de un fichero grande.
    let mut partidas: Vec<Piece> = Vec::new();
    for nf in &numbered {
        partidas.extend(partidas_de(nf, usable));
    }

    // Bin packing voraz: mientras quepa, al bloque corriente.
    let mut chunks: Vec<Chunk> = Vec::new();
    for p in partidas {
        match chunks.last_mut() {
            Some(c) if c.tokens + p.tokens <= usable => {
                c.files.push(p.text);
                c.tokens += p.tokens;
                c.truncated |= p.truncated;
            }
            _ => chunks.push(Chunk {
                files: vec![p.text],
                tokens: p.tokens,
                truncated: p.truncated,
            }),
        }
    }
    chunks
}

/// Una partida: un fichero entero o una región de un fichero partido por hunks.
struct Piece {
    text: String,
    tokens: usize,
    truncated: bool,
}

/// Presupuesto real para ficheros: lo que queda tras las reservas (60 %). Nunca
/// cero, para no entrar en bucles con presupuestos degenerados.
fn usable_budget(budget_tokens: usize) -> usize {
    let usable =
        budget_tokens * (100 - INSTRUCTIONS_RESERVE_PERCENT - OUTPUT_RESERVE_PERCENT) / 100;
    usable.max(1)
}

/// Clave de orden (directorio, nombre) de una ruta con separador `/`.
fn sort_key(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(i) => (&path[..i], &path[i + 1..]),
        None => ("", path),
    }
}

/// Líneas nuevas no mostradas entre el final del hunk `a` y el inicio del `b`.
fn new_line_gap(a: &NumberedHunk, b: &NumberedHunk) -> u32 {
    let fin = a.new_start.saturating_add(a.new_count);
    b.new_start.saturating_sub(fin)
}

/// Partidas de un fichero: entero si cabe; si no, regiones de hunks contiguos que
/// quepan en `usable` (cada una con la cabecera). Un hunk que no quepa ni solo se
/// trunca con marca.
fn partidas_de(nf: &NumberedFile, usable: usize) -> Vec<Piece> {
    if nf.tokens <= usable {
        return vec![Piece {
            text: nf.text.clone(),
            tokens: nf.tokens,
            truncated: false,
        }];
    }
    // Cabecera + el salto que la separa del primer hunk.
    let header_extra = estimate_tokens(&nf.header) + 1;

    let mut partidas: Vec<Piece> = Vec::new();
    let mut actual: Vec<&NumberedHunk> = Vec::new();
    let mut suma = 0usize;
    for h in &nf.hunks {
        // Se cierra la partida si el hunk no cabe o si arranca una región lejana
        // (más de SPLIT_CONTEXT_LINES líneas nuevas de distancia).
        let cerrar = match actual.last() {
            Some(prev) => {
                header_extra + suma + h.tokens > usable
                    || new_line_gap(prev, h) > SPLIT_CONTEXT_LINES
            }
            None => false,
        };
        if cerrar {
            partidas.push(piece_of(&nf.header, &actual));
            actual.clear();
            suma = 0;
        }
        if actual.is_empty() && header_extra + h.tokens > usable {
            // Hunk que no cabe ni solo: truncado con marca (§3.5).
            let max = usable.saturating_sub(header_extra).max(1);
            let (texto, truncado) = truncate_hunk(h, max);
            let mut text = nf.header.clone();
            text.push('\n');
            text.push_str(&texto);
            let tokens = estimate_tokens(&text);
            partidas.push(Piece {
                text,
                tokens,
                truncated: truncado,
            });
        } else {
            actual.push(h);
            suma += h.tokens;
        }
    }
    if !actual.is_empty() {
        partidas.push(piece_of(&nf.header, &actual));
    }
    partidas
}

/// Partida normal: cabecera + hunks seleccionados.
fn piece_of(header: &str, hunks: &[&NumberedHunk]) -> Piece {
    let text = numbered::text_with_header(header, hunks.iter().copied());
    let tokens = estimate_tokens(&text);
    Piece {
        text,
        tokens,
        truncated: false,
    }
}

/// Recorta un hunk por el final para que quepa en `max_tokens`, reservando sitio
/// para la marca. Devuelve el texto y si de verdad hubo que truncar.
fn truncate_hunk(h: &NumberedHunk, max_tokens: usize) -> (String, bool) {
    let marca = estimate_tokens(MARCA_TRUNCADO);
    let mut text = String::new();
    let mut usado = 0usize;
    let mut truncado = false;
    for line in h.text.lines() {
        let t = estimate_tokens(line) + 1; // + salto de línea
        if usado + t + marca > max_tokens {
            // Un hunk puede tener una sola línea enorme (minificado, JSON o un
            // string generado). Descartarla entera dejaría el bloque sin el
            // contenido que se pretendía revisar; conservamos el mayor prefijo
            // UTF-8 que quepa y marcamos el final como truncado.
            let disponible = max_tokens.saturating_sub(usado + marca);
            let max_bytes = disponible.saturating_mul(7) / 2;
            let fin = line
                .char_indices()
                .map(|(i, _)| i)
                .take_while(|i| *i <= max_bytes)
                .last()
                .unwrap_or(0);
            if fin > 0 {
                text.push_str(&line[..fin]);
                text.push('\n');
            }
            truncado = true;
            break;
        }
        text.push_str(line);
        text.push('\n');
        usado += t;
    }
    if truncado {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(MARCA_TRUNCADO);
        text.push('\n');
    }
    (text, truncado)
}

#[cfg(test)]
mod tests {
    use ariadna_hosting::{FilePatch, FileStatus, PrFileChange};

    use super::*;

    fn parche(path: &str, patch: &str) -> FilePatch {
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

    fn binario(path: &str) -> FilePatch {
        let mut f = parche(path, "");
        f.patch = None;
        f.change.binary = true;
        f
    }

    /// Fichero `src/por-regiones.rs` con un hunk de `lineas` añadidas que empieza
    /// en cada línea nueva de `bases`.
    fn por_regiones(bases: &[u32], lineas: usize) -> FilePatch {
        let mut p = String::from("--- a/src/por-regiones.rs\n+++ b/src/por-regiones.rs\n");
        for (i, &base) in bases.iter().enumerate() {
            p.push_str(&format!("@@ -{base},{lineas} +{base},{lineas} @@\n"));
            for k in 0..lineas {
                p.push_str(&format!("+    linea-{i}-{k}\n"));
            }
        }
        parche("src/por-regiones.rs", &p)
    }

    /// `n` hunks de `lineas` añadidas separados ~500 líneas nuevas entre sí.
    fn grande(n: usize, lineas: usize) -> FilePatch {
        let bases: Vec<u32> = (0..n).map(|i| 100 + i as u32 * 500).collect();
        por_regiones(&bases, lineas)
    }

    #[test]
    fn varios_ficheros_caben_en_un_bloque_y_se_ordenan_por_directorio_y_nombre() {
        let files = [
            parche("src/z.rs", "--- a\n+++ b\n@@ -1 +1 @@\n+a\n"),
            parche("src/a.rs", "--- a\n+++ b\n@@ -1 +1 @@\n+b\n"),
            parche("lib/c.rs", "--- a\n+++ b\n@@ -1 +1 @@\n+c\n"),
            binario("img/logo.png"),
        ];
        let chunks = chunk(&files, 10_000);
        assert_eq!(chunks.len(), 1);
        let c = &chunks[0];
        assert_eq!(c.files.len(), 3, "el binario sin parche no se empaqueta");
        assert!(c.files[0].starts_with("### lib/c.rs"));
        assert!(c.files[1].starts_with("### src/a.rs"));
        assert!(c.files[2].starts_with("### src/z.rs"));
        assert!(!c.truncated);
        assert!(c.tokens > 0 && c.tokens <= 6_000);
    }

    #[test]
    fn un_fichero_grande_se_parte_por_hunks_sin_perder_ninguno() {
        let files = [grande(6, 40)];
        let chunks = chunk(&files, 800); // útil: 800 · 60 % = 480
        assert!(
            chunks.len() >= 2,
            "esperaba varios bloques, hubo {}",
            chunks.len()
        );
        for c in &chunks {
            assert!(
                c.tokens <= 480,
                "bloque de {} tokens sobre el presupuesto",
                c.tokens
            );
            assert!(!c.truncated);
            for f in &c.files {
                assert!(
                    f.starts_with("### src/por-regiones.rs"),
                    "la partida pierde la cabecera"
                );
            }
        }
        // Ningún hunk se pierde ni se repite, y salen en orden.
        let todo: String = chunks
            .iter()
            .flat_map(|c| c.files.iter())
            .cloned()
            .collect();
        assert_eq!(todo.matches("@@ -").count(), 6);
        let mut pos_anterior = 0;
        for i in 0..6 {
            let cabecera = format!("@@ -{},", 100 + i * 500);
            let pos = todo.find(&cabecera).expect("hunk presente");
            assert!(pos >= pos_anterior, "hunk {i} desordenado");
            pos_anterior = pos;
        }
    }

    #[test]
    fn hunks_cercanos_quedan_en_la_misma_partida() {
        // Dos parejas de hunks a 5 líneas entre sí, las parejas a ~1000 líneas:
        // cada pareja viaja junta en su propia partida y bloque.
        let files = [por_regiones(&[10, 45, 1000, 1035], 30)];
        let chunks = chunk(&files, 750); // útil: 450
        assert_eq!(chunks.len(), 2, "bloques: {}", chunks.len());
        for c in &chunks {
            assert_eq!(c.files.len(), 1, "una partida por bloque");
            assert_eq!(c.files[0].matches("@@ -").count(), 2, "la pareja se parte");
            assert!(c.tokens <= 450);
        }
        assert!(chunks[0].files[0].contains("@@ -10,"));
        assert!(chunks[0].files[0].contains("@@ -45,"));
        assert!(chunks[1].files[0].contains("@@ -1000,"));
        assert!(chunks[1].files[0].contains("@@ -1035,"));
    }

    #[test]
    fn hunks_lejanos_arrancan_partida_nueva() {
        // Tres hunks a ~1000 líneas entre sí: cada uno es su propia partida,
        // aunque dos cabrían juntos en el presupuesto.
        let files = [por_regiones(&[10, 1000, 2000], 30)];
        let chunks = chunk(&files, 750); // útil: 450
        let total_partidas: usize = chunks.iter().map(|c| c.files.len()).sum();
        assert_eq!(total_partidas, 3, "cada hunk lejano es su propia partida");
        for c in &chunks {
            for f in &c.files {
                assert_eq!(f.matches("@@ -").count(), 1);
                assert!(f.starts_with("### src/por-regiones.rs"));
            }
            assert!(c.tokens <= 450);
        }
    }

    #[test]
    fn un_hunk_que_no_cabe_ni_solo_queda_truncado() {
        let files = [grande(1, 500)];
        let chunks = chunk(&files, 100); // útil: 60
        assert_eq!(chunks.len(), 1);
        let c = &chunks[0];
        assert!(c.truncated, "el bloque debe marcarse como truncado");
        assert!(
            c.files[0].contains("linea-0-0"),
            "una línea larga conserva su prefijo: {}",
            c.files[0]
        );
        assert!(c.files[0].contains("truncado"));
        assert!(c.tokens <= 60, "{} tokens", c.tokens);
    }

    #[test]
    fn varias_lineas_enormes_no_colapsan_en_un_bloque_vacio() {
        let files: Vec<FilePatch> = (0..4)
            .map(|i| {
                let patch = format!(
                    "--- a/src/larga{i}.rs\n+++ b/src/larga{i}.rs\n@@ -1 +1 @@\n-vieja\n+let dato_{i} = \"{}\";\n",
                    "x".repeat(1_000)
                );
                parche(&format!("src/larga{i}.rs"), &patch)
            })
            .collect();
        let chunks = chunk(&files, 300);
        assert!(chunks.len() > 1, "{}", chunks.len());
        for chunk in chunks {
            assert!(chunk.truncated);
            assert!(
                chunk.files.iter().any(|file| file.contains("let dato_")),
                "el bloque no puede quedarse solo con la cabecera"
            );
        }
    }

    #[test]
    fn el_empaquetado_es_determinista() {
        let files = [
            grande(3, 20),
            parche("lib/otro.rs", "--- a\n+++ b\n@@ -1,2 +1,2 @@\n-x\n+y\n"),
        ];
        assert_eq!(chunk(&files, 300), chunk(&files, 300));
    }

    #[test]
    fn sin_ficheros_no_hay_bloques() {
        assert!(chunk(&[], 1_000).is_empty());
        assert!(chunk(&[binario("b.png")], 1_000).is_empty());
    }
}
