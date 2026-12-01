//! Estimación de tokens (§3.5 del plan).
//!
//! Heurística deliberadamente simple y **documentada como estimación**: tokens ≈
//! bytes / 3,5, razonable para código. No añade dependencias de tokenizador porque
//! solo hace falta un presupuesto aproximado por bloque; quedarse largo es
//! preferible a quedarse corto. Si algún día hace falta exactitud, se sustituye
//! [`estimate_tokens`] por un tokenizador real sin tocar al resto del crate.

/// Estima los tokens de un texto como `bytes / 3,5` redondeando hacia arriba.
///
/// Cuenta **bytes UTF-8**, no caracteres («ñ» son 2 bytes, «日» son 3). Es una
/// heurística de presupuesto, no un recuento exacto.
pub fn estimate_tokens(text: &str) -> usize {
    estimate_tokens_for_bytes(text.len())
}

/// Igual que [`estimate_tokens`] para un tamaño en bytes conocido.
pub fn estimate_tokens_for_bytes(bytes: usize) -> usize {
    // ceil(bytes / 3.5) = ceil(2·bytes / 7), en aritmética entera y sin floats.
    (bytes * 2).div_ceil(7)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_cuenta_bytes() {
        // 28 bytes → ceil(28 / 3,5) = 8
        assert_eq!(estimate_tokens(&"a".repeat(28)), 8);
    }

    #[test]
    fn utf8_multibyte_cuenta_bytes_no_caracteres() {
        // «ñ» son 2 bytes: 3 «ñ» = 6 bytes → ceil(6 / 3,5) = 2
        assert_eq!(estimate_tokens("ñññ"), 2);
        // «日» son 3 bytes: 1 → 1, 3 → 3
        assert_eq!(estimate_tokens("日"), 1);
        assert_eq!(estimate_tokens("日日日"), 3);
    }

    #[test]
    fn vacio_es_cero() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens_for_bytes(0), 0);
    }

    #[test]
    fn redondea_hacia_arriba() {
        assert_eq!(estimate_tokens("abc"), 1); // 3 bytes → ceil(0,86) = 1
        assert_eq!(estimate_tokens("abcd"), 2); // 4 bytes → ceil(1,14) = 2
        assert_eq!(estimate_tokens("abcdefg"), 2); // 7 bytes → 2 exactos
        assert_eq!(estimate_tokens("abcdefgh"), 3); // 8 bytes → ceil(2,29) = 3
    }
}
