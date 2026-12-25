## Why

Al elegir el CLI de IA, el modelo no siempre se puede escoger de una lista:

- **Al principio**: el diálogo de activación (`ui/src/lib/components/AiConsentDialog.svelte`, abierto desde `CommitBar.svelte`) deja elegir perfil y proveedor, pero no muestra ningún modelo. Hay que ir después a Ajustes.
- **En Ajustes › IA** (`ui/src/lib/components/settings/AiSection.svelte`): cada proveedor ya tiene un desplegable, pero la lista de Codex está vacía (`suggested_models` en `crates/ariadna-ai/src/models.rs`). Por eso aparece siempre un campo de texto y hay que escribir el nombre a mano.
- Además, un modelo guardado que no está en la lista no tiene opción propia en el desplegable, que no puede mostrarlo como seleccionado.

## What Changes

- El diálogo de activación muestra un desplegable de modelo bajo el CLI seleccionado. La elección se guarda con el botón principal, junto al perfil y al proveedor.
- Codex pasa a ofrecer una lista corta de modelos, igual que Claude y Copilot.
- En Ajustes, el campo de texto solo aparece si el usuario elige «Otro…». Deja de mostrarse por defecto en Codex.
- Un modelo guardado que no esté en la lista aparece como una opción más y queda seleccionado, en los dos sitios.

No cambian: «El del CLI (por defecto)» como valor inicial, la validación de nombres, la forma de pasar el modelo al CLI, las listas de Claude y Copilot ni los modelos de los endpoints HTTP de «Revisión de PR».

## Capabilities

### New Capabilities

- `ai-model-selection`: elección del modelo de cada CLI de IA mediante un desplegable, en el diálogo de activación y en Ajustes.

### Modified Capabilities

Ninguna: `openspec/specs/` todavía no contiene especificaciones.

## Impact

- Núcleo: `crates/ariadna-ai/src/models.rs` (`suggested_models` y su test). `src-tauri/src/core/ai.rs` ya envía esa lista en `ProviderState.models` y no cambia.
- UI: `AiConsentDialog.svelte`, `settings/AiSection.svelte` y el simulador `ui/src/lib/api/mockApi.ts`.
- Tests: `CommitBarAi.test.ts`, `SettingsDialog.test.ts` y los de `models.rs`.
- Documentación: `README.md` y `CHANGELOG.md`.
- Sin cambios de IPC, de formato de ajustes ni de dependencias: `AiSettingsPatch.model` ya existe y se puede enviar junto a `enabled`, `profile` y `choice`.