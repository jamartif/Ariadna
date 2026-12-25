## Why

La lista de modelos de Codex está escrita a mano en `suggested_models` (`crates/ariadna-ai/src/models.rs`): `gpt-5.5`, `gpt-5.4` y `gpt-5.4-mini`. El propio código la marca como no verificada con el CLI real. Puede ofrecer modelos que la cuenta no tiene y omitir otros nuevos. Codex puede dar su catálogo con `codex debug models`.

## What Changes

Hoy `compose_state` (`src-tauri/src/core/ai.rs`) copia la lista fija de `suggested_models` en `AiProviderState.models`. De ahí la leen el desplegable de Ajustes › IA (`AiSection.svelte`) y el del diálogo de activación (`AiConsentDialog.svelte`).

- Al calcular el estado de IA, Ariadna ejecuta `codex debug models` con el binario y el directorio de configuración del perfil en uso, y ofrece solo los modelos visibles, en el orden del CLI.
- Desaparece la lista fija de Codex. No queda como respaldo.
- Si el comando falla, tarda demasiado, devuelve algo irreconocible o Codex no está instalado, la lista queda vacía. Ajustes muestra entonces «El del CLI (por defecto)» y «Otro…», sin mensaje de error.
- Se corrige el texto de ayuda de Ajustes, que afirma que ningún CLI publica su lista de modelos.

No cambian las listas de Claude y Copilot, la validación de nombres, el modelo ya guardado (sigue visible y seleccionado aunque no esté en la lista), la forma del IPC ni los endpoints HTTP de la revisión de PR.

## Capabilities

### New Capabilities

Ninguna.

### Modified Capabilities

- `ai-model-selection`: los modelos de Codex salen del CLI y Ajustes deja de garantizar al menos un modelo conocido para Codex.

## Impact

- `crates/ariadna-ai`: argumentos y lista blanca del shim `.cmd` (`src/commands.rs`), lectura del catálogo (`src/parse.rs`), ejecución (`src/provider.rs`), `suggested_models` (`src/models.rs`), CLI falso (`src/bin/fake_cli.rs`) y `tests/cli.rs`.
- `src-tauri/src/core/ai.rs`, el comentario de `src-tauri/src/core/api.rs` y `src-tauri/src/core/tests/ai.rs`.
- `ui/`: texto de ayuda en español e inglés, comentario de `types.ts` y tests. Los componentes no cambian.
- `README.md`, `CHANGELOG.md`, `docs/ia-codex.md` y `docs/ipc.md`.
- `ai_state` y `ai_update_settings` lanzan un proceso más, en paralelo con los `--version`.
- Sin dependencias nuevas.