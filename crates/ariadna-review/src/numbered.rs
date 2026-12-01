//! Parche unificado → formato «con números de línea» (§3.5 del plan).
//!
//! El modelo debe citar líneas reales del diff, así que cada línea del parche de
//! [`FilePatch`] se re-numera: `N42 + let b = …;` es la línea 42 del lado
//! **nuevo** y `O41 - vieja();` la 41 del lado **viejo**; las líneas de contexto
//! llevan `N` (el número nuevo, que coincide con el viejo en un diff consistente).
//!
//! La numeración se calcula desde las cabeceras `@@ -a,b +c,d @@` del propio
//! parche: no se consulta el fichero original. Las líneas
//! `\ No newline at end of file` se conservan tal cual, sin número, y las
//! cabeceras `---`/`+++` se descartan (la ruta ya está en la cabecera `###`).
//!
//! Se expone por hunks para que [`crate::chunk`] pueda partir un fichero grande.

use ariadna_hosting::{FilePatch, FileStatus, PrFileChange};

use crate::tokens::estimate_tokens;

/// Un hunk renumerado, listo para el prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumberedHunk {
    /// Cabecera `@@ …` + líneas con prefijo `N<n>`/`O<n>`; termina en salto de línea.
    pub text: String,
    /// Tokens estimados de `text` (heurística de [`crate::tokens`]).
    pub tokens: usize,
    /// Primera línea del lado nuevo que cubre (el `c` de `+c,d`).
    pub new_start: u32,
    /// Líneas del lado nuevo que cubre (el `d` de `+c,d`).
    pub new_count: u32,
}

/// Fichero renumerado, troceable por hunks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumberedFile {
    pub path: String,
    /// Cabecera `### ruta (modified, +12 -3)`, sin salto de línea.
    pub header: String,
    pub hunks: Vec<NumberedHunk>,
    /// Cabecera + todos los hunks (véase [`text_with_header`]).
    pub text: String,
    /// Tokens estimados de `text`.
    pub tokens: usize,
}

/// Convierte el parche de `file` al formato numerado de §3.5.
///
/// Si `patch` es `None` (binario, demasiado grande, omitido por el proveedor) el
/// resultado no tiene hunks: solo la cabecera con `+0 -0`. El conteo de
/// añadidas/borradas de la cabecera usa el del proveedor si está y, si no, se
/// cuenta del propio parche.
pub fn number_file(file: &FilePatch) -> NumberedFile {
    let change = &file.change;
    let (adds, dels) = add_del(change, file.patch.as_deref());
    let header = format!(
        "### {} ({}, +{adds} -{dels})",
        change.path,
        status_word(change.status)
    );

    let mut hunks: Vec<NumberedHunk> = Vec::new();
    let mut cur: Option<HunkBuilder> = None;
    if let Some(patch) = file.patch.as_deref() {
        for line in patch.lines() {
            if let Some((old, new, new_count)) = parse_hunk_header(line) {
                if let Some(b) = cur.take() {
                    hunks.push(b.finish());
                }
                let mut text = String::from(line);
                text.push('\n');
                cur = Some(HunkBuilder {
                    new_start: new,
                    new_count,
                    old,
                    new,
                    text,
                });
            } else if let Some(b) = cur.as_mut() {
                match line.as_bytes().first().copied() {
                    // Añadida: número del lado nuevo.
                    Some(b'+') => {
                        b.push_number('N', b.new, line);
                        b.new += 1;
                    }
                    // Borrada: número del lado viejo.
                    Some(b'-') => {
                        b.push_number('O', b.old, line);
                        b.old += 1;
                    }
                    // Contexto: número del lado nuevo (O queda para lo solo-viejo).
                    Some(b' ') => {
                        b.push_number('N', b.new, line);
                        b.old += 1;
                        b.new += 1;
                    }
                    // `\ No newline…` u otra marca: tal cual, sin número ni avance.
                    _ => {
                        b.text.push_str(line);
                        b.text.push('\n');
                    }
                }
            }
            // Fuera de hunk (---/+++): se descarta; la ruta ya está en la cabecera.
        }
    }
    if let Some(b) = cur.take() {
        hunks.push(b.finish());
    }

    let text = text_with_header(&header, &hunks);
    let tokens = estimate_tokens(&text);
    NumberedFile {
        path: change.path.clone(),
        header,
        hunks,
        text,
        tokens,
    }
}

/// `header` + `\n` + hunks concatenados. Cada hunk ya termina en salto de línea,
/// así que no se añade separador entre ellos.
pub(crate) fn text_with_header<'a>(
    header: &str,
    hunks: impl IntoIterator<Item = &'a NumberedHunk>,
) -> String {
    let mut s = String::from(header);
    let mut primero = true;
    for h in hunks {
        if primero {
            s.push('\n');
            primero = false;
        }
        s.push_str(&h.text);
    }
    s
}

/// Hunk en construcción mientras se recorre el parche.
struct HunkBuilder {
    new_start: u32,
    new_count: u32,
    /// Siguiente línea vieja sin consumir.
    old: u32,
    /// Siguiente línea nueva sin consumir.
    new: u32,
    text: String,
}

impl HunkBuilder {
    /// Añade `N<n> línea` (o `O<n> …`) al texto del hunk.
    fn push_number(&mut self, lado: char, n: u32, line: &str) {
        self.text.push(lado);
        self.text.push_str(&n.to_string());
        self.text.push(' ');
        self.text.push_str(line);
        self.text.push('\n');
    }

    fn finish(self) -> NumberedHunk {
        let tokens = estimate_tokens(&self.text);
        NumberedHunk {
            text: self.text,
            tokens,
            new_start: self.new_start,
            new_count: self.new_count,
        }
    }
}

/// Parsea `@@ -a[,b] +c[,d] @@ contexto` → `(a, c, d)`; los conteos que falten
/// valen 1. Devuelve `None` si la línea no es una cabecera de hunk.
fn parse_hunk_header(line: &str) -> Option<(u32, u32, u32)> {
    let rest = line.strip_prefix("@@")?.trim_start();
    let (old, _old_count, rest) = parse_range(rest, b'-')?;
    let rest = rest.trim_start();
    let (new, new_count, _rest) = parse_range(rest, b'+')?;
    Some((old, new, new_count))
}

/// Parsea `-12,3` o `+7` al principio de `s` → `(inicio, conteo, resto)`.
fn parse_range(s: &str, sign: u8) -> Option<(u32, u32, &str)> {
    let s = s.strip_prefix(sign as char)?;
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    if end == 0 {
        return None;
    }
    let start: u32 = s[..end].parse().ok()?;
    let rest = &s[end..];
    match rest.strip_prefix(',') {
        Some(r) => {
            let end2 = r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len());
            if end2 == 0 {
                return None;
            }
            let count: u32 = r[..end2].parse().ok()?;
            Some((start, count, &r[end2..]))
        }
        None => Some((start, 1, rest)),
    }
}

/// Palabra de estado para la cabecera `###`, igual que la serialización de
/// [`FileStatus`].
fn status_word(status: FileStatus) -> &'static str {
    match status {
        FileStatus::Added => "added",
        FileStatus::Modified => "modified",
        FileStatus::Deleted => "deleted",
        FileStatus::Renamed => "renamed",
        FileStatus::Copied => "copied",
        FileStatus::Other => "other",
    }
}

/// Añadidas/borradas de la cabecera: las del proveedor si las trae; si no, se
/// cuentan del parche (sin las líneas `+++`/`---`).
fn add_del(change: &PrFileChange, patch: Option<&str>) -> (u32, u32) {
    match (change.additions, change.deletions) {
        (Some(a), Some(d)) => (a, d),
        _ => {
            let mut adds = 0u32;
            let mut dels = 0u32;
            if let Some(p) = patch {
                for line in p.lines() {
                    if line.starts_with("+++") {
                        // cabecera
                    } else if line.starts_with('+') {
                        adds += 1;
                    } else if line.starts_with("---") {
                        // cabecera
                    } else if line.starts_with('-') {
                        dels += 1;
                    }
                }
            }
            (adds, dels)
        }
    }
}

#[cfg(test)]
mod tests {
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

    #[test]
    fn numera_exacto_un_parche_real_de_tres_hunks() {
        // Tres hunks con añadidas, borradas y contexto; el último termina sin
        // salto de línea. additions/deletions a None: se cuentan del parche.
        let p = parche(
            "src/app.rs",
            r#"--- a/src/app.rs
+++ b/src/app.rs
@@ -10,4 +10,5 @@ fn main() {
     let a = 1;
-    let b = 2;
+    let b = 3;
+    let c = 4;
     let d = 5;
 }
@@ -40,2 +41,3 @@ fn otra() {
     contexto();
+    nueva();
     mas();
@@ -80,2 +82,1 @@ fn fin() {
-    vieja();
     queda();
\ No newline at end of file
"#,
        );
        let nf = number_file(&p);
        assert_eq!(
            nf.text,
            r#"### src/app.rs (modified, +3 -2)
@@ -10,4 +10,5 @@ fn main() {
N10      let a = 1;
O11 -    let b = 2;
N11 +    let b = 3;
N12 +    let c = 4;
N13      let d = 5;
N14  }
@@ -40,2 +41,3 @@ fn otra() {
N41      contexto();
N42 +    nueva();
N43      mas();
@@ -80,2 +82,1 @@ fn fin() {
O80 -    vieja();
N82      queda();
\ No newline at end of file
"#
        );
        // La numeración sale de las cabeceras de hunk, no de recuentos.
        assert_eq!(nf.hunks.len(), 3);
        assert_eq!((nf.hunks[0].new_start, nf.hunks[0].new_count), (10, 5));
        assert_eq!((nf.hunks[1].new_start, nf.hunks[1].new_count), (41, 3));
        assert_eq!((nf.hunks[2].new_start, nf.hunks[2].new_count), (82, 1));
        assert_eq!(nf.header, "### src/app.rs (modified, +3 -2)");
    }

    #[test]
    fn la_marca_de_sin_salto_de_linea_se_conserva_sin_numero() {
        let p = parche(
            "a.txt",
            "--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-vieja\n+nueva\n\\ No newline at end of file\n",
        );
        let nf = number_file(&p);
        assert!(nf.text.ends_with("\\ No newline at end of file\n"));
        assert!(!nf.text.contains("N2 \\"));
    }

    #[test]
    fn hunks_sin_conteo_valen_una_linea() {
        let p = parche(
            "a.txt",
            "--- a/a.txt\n+++ b/a.txt\n@@ -5 +6 @@\n-vieja\n+nueva\n",
        );
        let nf = number_file(&p);
        assert_eq!(
            nf.text,
            "### a.txt (modified, +1 -1)\n@@ -5 +6 @@\nO5 -vieja\nN6 +nueva\n"
        );
    }

    #[test]
    fn respeta_las_adiciones_y_borradas_del_proveedor() {
        let mut p = parche(
            "gen.cs",
            "--- a/gen.cs\n+++ b/gen.cs\n@@ -1,2 +1,2 @@\n-a\n+b\n",
        );
        p.change.additions = Some(9);
        p.change.deletions = Some(8);
        let nf = number_file(&p);
        assert_eq!(nf.header, "### gen.cs (modified, +9 -8)");
    }

    #[test]
    fn fichero_sin_parche_queda_solo_con_cabecera() {
        let mut p = parche("bin.png", "");
        p.patch = None;
        p.change.binary = true;
        let nf = number_file(&p);
        assert_eq!(nf.text, "### bin.png (modified, +0 -0)");
        assert!(nf.hunks.is_empty());
        assert_eq!(nf.tokens, estimate_tokens(&nf.text));
    }

    #[test]
    fn fichero_anadido_empieza_en_linea_uno() {
        let p = parche(
            "nuevo.rs",
            "--- /dev/null\n+++ b/nuevo.rs\n@@ -0,0 +1,2 @@\n+fn main() {}\n+\n",
        );
        let nf = number_file(&p);
        assert_eq!(
            nf.text,
            "### nuevo.rs (modified, +2 -0)\n@@ -0,0 +1,2 @@\nN1 +fn main() {}\nN2 +\n"
        );
    }
}
