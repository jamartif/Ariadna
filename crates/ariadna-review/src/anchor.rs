//! Validación de anclas de los comentarios contra los hunks reales (§3.7).
//!
//! El modelo cita líneas `N<n>`/`O<n>` del diff numerado; aquí se comprueba que
//! esas líneas existen de verdad en el parche de [`FilePatch`] renumerado por
//! [`crate::numbered::number_file`]:
//!
//! - Rango dentro de las líneas **cambiadas** (añadidas en el lado nuevo,
//!   borradas en el viejo) → `anchor: Some(..)`, `on_context: false`.
//! - Rango dentro del hunk pero solo en líneas de **contexto** → anclado con
//!   `on_context: true`.
//! - Rango fuera de todo hunk → `anchor: None` (comentario de fichero) y la
//!   confianza se reduce a la mitad (§3.7: `confidence *= 0.5`).
//! - `suggestion` sobre un rango no válido (sin ancla o sin ser líneas añadidas
//!   del lado nuevo) → se descarta la sugerencia y se conserva el texto.

use ariadna_hosting::{DiffSide, ThreadAnchor};

use crate::model::{ReviewComment, ReviewReport, Suggestion};
use crate::numbered::{NumberedFile, NumberedHunk};
use crate::parse::ParsedComment;

/// Ancla `c` contra el fichero renumerado `nf` y lo convierte en
/// [`ReviewComment`] con id estable.
pub fn anchor(path: &str, nf: &NumberedFile, c: &ParsedComment) -> ReviewComment {
    let mut confidence = c.confidence;
    let mut suggestion = c.suggestion.as_ref().map(|s| Suggestion {
        replacement: s.replacement.clone(),
        language: s.language.clone(),
    });

    let hunk = hunk_que_cubre(nf, c.side, c.start_line, c.end_line);
    let anchor = hunk.map(|_| ThreadAnchor {
        path: path.to_string(),
        // §3.7: el ancla apunta a la última línea del rango citado.
        line: c.end_line,
        side: c.side,
    });

    // `on_context`: el rango cae en el hunk pero ninguna de sus líneas es
    // cambiada (añadida/borrada), solo contexto.
    let on_context = match hunk {
        None => {
            // Fuera de todo hunk: sin ancla, confianza a la mitad (§3.7) y sin
            // sugerencia (rango inválido).
            confidence *= 0.5;
            suggestion = None;
            false
        }
        Some(h) => {
            let cambiadas = lineas_cambiadas(h, c.side, c.start_line, c.end_line);
            if !sugerencia_valida(c, h) {
                suggestion = None;
            }
            !cambiadas
        }
    };

    ReviewComment {
        id: ReviewReport::new_id(path, c.start_line, c.category, &c.title),
        path: path.to_string(),
        side: c.side,
        start_line: c.start_line,
        end_line: c.end_line,
        category: c.category,
        severity: c.severity,
        title: c.title.clone(),
        body: c.body.clone(),
        suggestion,
        confidence,
        anchor,
        on_context,
    }
}

/// Una sugerencia solo es válida sobre un rango **íntegramente añadido** del
/// lado nuevo (§3.6: `replacement` sustituye líneas del lado nuevo). Sin
/// sugerencia no hay nada que validar.
fn sugerencia_valida(c: &ParsedComment, h: &NumberedHunk) -> bool {
    if c.suggestion.is_none() {
        return true;
    }
    c.side == DiffSide::New && (c.start_line..=c.end_line).all(|n| linea_anadida(h, n))
}

/// ¿La línea nueva `n` del hunk es una línea añadida (`N<n> +…`)?
fn linea_anadida(h: &NumberedHunk, n: u32) -> bool {
    h.text.lines().any(|line| {
        matches!(parse_linea_numerada(line), Some((lado, m, resto)) if lado == 'N' && m == n && resto.starts_with('+'))
    })
}

/// Hunk cuyo rango del lado `side` cubre por completo `start..=end`, si existe.
fn hunk_que_cubre(
    nf: &NumberedFile,
    side: DiffSide,
    start: u32,
    end: u32,
) -> Option<&NumberedHunk> {
    nf.hunks.iter().find(|h| {
        let (ini, n) = rango_del_lado(h, side);
        ini <= start && end < ini.saturating_add(n)
    })
}

/// Rango `(inicio, conteo)` que cubre el hunk en el lado pedido: del propio hunk
/// para el lado nuevo y de la cabecera `@@ -a,b +c,d @@` para el viejo.
fn rango_del_lado(h: &NumberedHunk, side: DiffSide) -> (u32, u32) {
    match side {
        DiffSide::New => (h.new_start, h.new_count),
        DiffSide::Old => parse_old_range(&h.text).unwrap_or((0, 0)),
    }
}

/// Parsea `@@ -a,b +c,d @@ …` → `(a, b)`.
fn parse_old_range(text: &str) -> Option<(u32, u32)> {
    let l = text.lines().next()?;
    let rest = l.strip_prefix("@@")?.trim_start();
    let rest = rest.strip_prefix('-')?;
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    let start: u32 = rest[..end].parse().ok()?;
    let rest = &rest[end..];
    match rest.strip_prefix(',') {
        Some(r) => {
            let e2 = r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len());
            if e2 == 0 {
                return None;
            }
            let count: u32 = r[..e2].parse().ok()?;
            Some((start, count))
        }
        None => Some((start, 1)),
    }
}

/// ¿Hay alguna línea cambiada (añadida en el lado nuevo, borrada en el viejo)
/// dentro de `start..=end` del lado `side`?
///
/// Las líneas numeradas `N<n> +…` son añadidas, las `O<n> -…` borradas y las
/// `N<n>  …` (con espacio) de contexto. Las de contexto del lado viejo no llevan
/// marca `O`, así que cuentan como contexto.
fn lineas_cambiadas(h: &NumberedHunk, side: DiffSide, start: u32, end: u32) -> bool {
    for line in h.text.lines() {
        let Some((lado, n, resto)) = parse_linea_numerada(line) else {
            continue;
        };
        if !(start..=end).contains(&n) {
            continue;
        }
        let cambiada = match side {
            DiffSide::New => lado == 'N' && resto.starts_with('+'),
            DiffSide::Old => lado == 'O' && resto.starts_with('-'),
        };
        if cambiada {
            return true;
        }
    }
    false
}

/// `N12 + let a = 1;` → `('N', 12, "+ let a = 1;")`.
fn parse_linea_numerada(line: &str) -> Option<(char, u32, &str)> {
    let mut chars = line.chars();
    let lado = chars.next()?;
    if lado != 'N' && lado != 'O' {
        return None;
    }
    let resto = chars.as_str();
    let end = resto
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(resto.len());
    if end == 0 {
        return None;
    }
    let n: u32 = resto[..end].parse().ok()?;
    let resto = resto[end..].strip_prefix(' ')?;
    Some((lado, n, resto))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Category, Severity};
    use ariadna_hosting::{FilePatch, FileStatus, PrFileChange};

    fn fichero() -> NumberedFile {
        // Hunk con contexto (N10), borrada (O11), añadidas (N11, N12) y más
        // contexto (N13, N14); y un segundo hunk lejano que empieza en N100.
        let f = FilePatch {
            change: PrFileChange {
                path: "src/app.rs".to_string(),
                old_path: None,
                status: FileStatus::Modified,
                additions: None,
                deletions: None,
                binary: false,
            },
            patch: Some(
                "--- a/src/app.rs\n+++ b/src/app.rs\n\
                 @@ -10,5 +10,5 @@ fn main() {\n     let a = 1;\n-    let b = 2;\n+    let b = 3;\n+    let c = 4;\n     let d = 5;\n }\n\
                 @@ -100,2 +100,2 @@ fn fin() {\n     ctx();\n+    nueva();\n"
                    .to_string(),
            ),
            omitted: None,
        };
        crate::numbered::number_file(&f)
    }

    fn comentario(side: DiffSide, start: u32, end: u32, con_sugerencia: bool) -> ParsedComment {
        ParsedComment {
            side,
            start_line: start,
            end_line: end,
            category: Category::Bug,
            severity: Severity::Major,
            title: "unwrap peligroso".into(),
            body: "puede ser None".into(),
            suggestion: con_sugerencia.then(|| crate::parse::ParsedSuggestion {
                replacement: "a?".into(),
                language: Some("rust".into()),
            }),
            confidence: 0.9,
        }
    }

    #[test]
    fn dentro_de_lineas_cambiadas_se_ancla_sin_contexto() {
        let nf = fichero();
        let rc = anchor("src/app.rs", &nf, &comentario(DiffSide::New, 11, 12, true));
        let a = rc.anchor.as_ref().expect("anclado");
        assert_eq!((a.line, a.side), (12, DiffSide::New));
        assert_eq!(a.path, "src/app.rs");
        assert!(!rc.on_context);
        // La sugerencia sobre líneas añadidas se conserva.
        assert!(rc.suggestion.is_some());
        assert_eq!(
            rc.id,
            ReviewReport::new_id("src/app.rs", 11, Category::Bug, "unwrap peligroso")
        );
        assert!((rc.confidence - 0.9).abs() < 1e-6);
    }

    #[test]
    fn dentro_del_hunk_pero_en_contexto_se_ancla_marcado() {
        let nf = fichero();
        let rc = anchor("src/app.rs", &nf, &comentario(DiffSide::New, 13, 14, false));
        assert!(rc.anchor.is_some(), "la línea 13 está en el hunk");
        assert_eq!(rc.anchor.as_ref().expect("ancla").line, 14);
        assert!(rc.on_context, "son líneas de contexto");
    }

    #[test]
    fn fuera_de_todo_hunk_queda_sin_ancla_y_confianza_a_la_mitad() {
        let nf = fichero();
        // La 50 no está en ningún hunk (el segundo empieza en la 100).
        let rc = anchor("src/app.rs", &nf, &comentario(DiffSide::New, 50, 51, true));
        assert!(rc.anchor.is_none(), "comentario de fichero");
        assert!(!rc.on_context);
        assert!((rc.confidence - 0.45).abs() < 1e-6, "confianza a la mitad");
        // La sugerencia sobre un rango sin ancla se descarta; el texto queda.
        assert!(rc.suggestion.is_none());
        assert_eq!(rc.body, "puede ser None");
    }

    #[test]
    fn la_sugerencia_sobre_un_rango_invalido_se_descarta() {
        let nf = fichero();
        // Rango de contexto (13-13): anclado, pero la sugerencia no es válida
        // porque no sustituye líneas añadidas.
        let rc = anchor("src/app.rs", &nf, &comentario(DiffSide::New, 13, 13, true));
        assert!(rc.anchor.is_some());
        assert!(rc.on_context);
        assert!(rc.suggestion.is_none(), "sugerencia descartada");
        assert_eq!(rc.body, "puede ser None", "el texto se conserva");
        assert_eq!(rc.title, "unwrap peligroso");

        // Una sugerencia en el lado viejo tampoco es válida (las sugerencias
        // sustituyen líneas del lado nuevo, §3.6).
        let rc_viejo = anchor("src/app.rs", &nf, &comentario(DiffSide::Old, 11, 11, true));
        assert!(rc_viejo.anchor.is_some());
        assert!(rc_viejo.suggestion.is_none());
    }

    #[test]
    fn el_lado_viejo_se_cubre_con_las_lineas_borradas() {
        let nf = fichero();
        // O11 es la línea borrada: cambiada en el lado viejo.
        let rc = anchor("src/app.rs", &nf, &comentario(DiffSide::Old, 11, 11, false));
        assert!(rc.anchor.is_some());
        assert_eq!(rc.anchor.as_ref().expect("ancla").line, 11);
        assert!(!rc.on_context, "línea borrada = cambiada");
        // La 10 del lado viejo es contexto.
        let rc_ctx = anchor("src/app.rs", &nf, &comentario(DiffSide::Old, 10, 10, false));
        assert!(rc_ctx.anchor.is_some());
        assert!(rc_ctx.on_context);
    }

    #[test]
    fn un_rango_que_cruza_hunks_no_se_ancla() {
        let nf = fichero();
        // De la 14 (fin del primer hunk) a la 100 (segundo hunk): no hay un solo
        // hunk que cubra el rango completo.
        let rc = anchor(
            "src/app.rs",
            &nf,
            &comentario(DiffSide::New, 14, 100, false),
        );
        assert!(rc.anchor.is_none());
    }
}
