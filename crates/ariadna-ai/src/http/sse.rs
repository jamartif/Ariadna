//! Parser mínimo de Server-Sent Events para respuestas de modelos.

/// Un evento SSE ya completo (separado por una línea vacía).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

#[derive(Debug, Default)]
pub struct SseParser {
    buffer: String,
    event: Option<String>,
    data: Vec<String>,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Añade un trozo arbitrario de red y devuelve los eventos completos que contiene.
    pub fn push(&mut self, chunk: &str) -> Vec<SseEvent> {
        self.buffer.push_str(chunk);
        let mut events = Vec::new();
        while let Some(index) = self.buffer.find('\n') {
            let mut line = self.buffer[..index].to_owned();
            self.buffer.drain(..=index);
            if line.ends_with('\r') {
                line.pop();
            }
            if line.is_empty() {
                if !self.data.is_empty() {
                    events.push(SseEvent {
                        event: self.event.take(),
                        data: self.data.join("\n"),
                    });
                    self.data.clear();
                } else {
                    self.event = None;
                }
                continue;
            }
            if line.starts_with(':') {
                continue;
            }
            let (field, value) = line.split_once(':').unwrap_or((&line, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "event" => self.event = Some(value.to_owned()),
                "data" => self.data.push(value.to_owned()),
                _ => {}
            }
        }
        events
    }

    /// Cierra el flujo. Algunos proveedores omiten la última línea vacía.
    pub fn finish(&mut self) -> Option<SseEvent> {
        if self.buffer.ends_with('\r') {
            self.buffer.pop();
        }
        if !self.buffer.is_empty() {
            let line = std::mem::take(&mut self.buffer);
            if let Some(value) = line.strip_prefix("data:") {
                self.data
                    .push(value.strip_prefix(' ').unwrap_or(value).to_owned());
            }
        }
        (!self.data.is_empty()).then(|| SseEvent {
            event: self.event.take(),
            data: self.data.join("\n"),
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn eventos_partidos_entre_trozos_y_crlf() {
        let mut p = SseParser::new();
        assert!(p
            .push("event: content_block_delta\r\ndata: {\"ty")
            .is_empty());
        let events = p.push("pe\":\"x\"}\r\n\r\n");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event.as_deref(), Some("content_block_delta"));
        assert_eq!(events[0].data, "{\"type\":\"x\"}");
    }

    #[test]
    fn varias_lineas_data_se_unen() {
        let mut p = SseParser::new();
        let events = p.push("data: a\ndata: b\n\n");
        assert_eq!(events[0].data, "a\nb");
    }
}
