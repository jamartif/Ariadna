## Why

El informe de cambios de un commit y la revisión de una pull request con IA dependen de topes que hay que ajustar a mano, y se lanzan sin preguntar con qué modelo ni con cuánto esfuerzo. Quien los usa quiere decidir modelo y esfuerzo en cada análisis y no tener que configurar límites de contexto o tokens.

Comportamiento actual:

- **Informe de un commit** (`ai_report_inner`, en `src-tauri/src/core/ai.rs`): recorta el diff a `max_context_bytes` (100 000 bytes por defecto) con `clamp_patch` y después valida el prompt completo contra el mismo tope, así que puede acabar en `AI_CONTEXT_TOO_LARGE`. `CommitReportDialog.svelte` lanza la petición nada más abrirse y, si falla por tamaño, ofrece subir el ajuste global.
- **Revisión de PR** (`ai_review_inner`, en `src-tauri/src/core/pr_review_ops.rs`): usa `max_input_tokens_per_call` (14 000) y `max_total_input_tokens` (400 000) del perfil. Si se supera el total, `crates/ariadna-review/src/pipeline.rs` devuelve `AI_REVIEW_TOO_LARGE`. Con un CLI, cada llamada se valida además contra `max_context_bytes`.
- **Botón «Revisar con IA»** (`PrAiReviewButton.svelte`): decide si lanza la revisión mirando solo el informe que ya está en memoria. El informe guardado se carga al montar `PrAiReviewPanel.svelte` o `PrFiles.svelte`. Si no se ha abierto antes ninguna de esas vistas, el botón lanza otra revisión aunque haya un informe vigente guardado.
- **Modelo**: sale de Ajustes, por proveedor o por endpoint HTTP. No se pregunta al lanzar.
- **Esfuerzo**: no existe en ninguna parte del código.

## What Changes

- Antes de generar el informe de un commit o de revisar una PR (también al reintentar o volver a revisar), la interfaz pregunta modelo y esfuerzo. El modelo viene preseleccionado con el de Ajustes; el esfuerzo, con «El del modelo (por defecto)». Los niveles son bajo, medio y alto.
- Al pulsar el botón de una PR, la interfaz abre «Revisión IA», espera a que se cargue el informe guardado y solo pregunta si no hay informe o está obsoleto. Si la carga falla, muestra el error y no pregunta.
- La elección vale solo para esa ejecución y no modifica Ajustes.
- El esfuerzo se traduce a la opción de cada CLI o API. Sin esfuerzo elegido no se envía ningún parámetro nuevo.
- En estos dos análisis deja de aplicarse `max_context_bytes`, y en la revisión de PR deja de haber tope total de tokens de entrada.
- **BREAKING** (contrato interno IPC): `ReviewSettings` pierde `maxInputTokensPerCall` y `maxTotalInputTokens`, y `AiCommitReport` pierde `truncated`. Los archivos `ai-settings.json` existentes se siguen leyendo: los campos sobrantes se ignoran.
- Desaparecen de Ajustes «Tokens de entrada por llamada» y «Tokens de entrada totales», y del informe el aviso de tope y el botón «Reintentar con…».

No cambia:

- «Tamaño de contexto» sigue en Ajustes para el mensaje de commit, la descripción de PR y la resolución de conflictos.
- La revisión sigue troceando la PR en bloques internos de 14 000 tokens. Un fragmento continuo del diff que no cabe en un bloque se sigue truncando y marcando.
- Siguen el máximo de ficheros por revisión, la concurrencia, los tiempos máximos por llamada, las exclusiones y el consentimiento.

## Capabilities

### New Capabilities

- `analisis-ia`: elección de modelo y esfuerzo, y tratamiento del contexto, al generar el informe de un commit o revisar una pull request con IA.

### Modified Capabilities

Ninguna: `openspec/specs/` no contiene todavía ninguna especificación.

## Impact

- **`crates/ariadna-ai`**: `models.rs`, `commands.rs`, `provider.rs`, `lib.rs`, `http/mod.rs`, `http/anthropic.rs`, `http/openai_compat.rs` y sus tests.
- **`src-tauri`**: `core/ai.rs`, `core/api.rs`, `core/mod.rs`, `core/pr_review_ops.rs`, `tauri_layer.rs`, `core/tests/ai.rs`, `core/tests/pr_review.rs`.
- **`ui`**: componente nuevo `AiRunOptions.svelte`; `CommitReportDialog.svelte`, `PrAiReviewButton.svelte`, `PrAiReviewPanel.svelte`, `settings/AiSection.svelte`, `stores/prReview.svelte.ts`, contrato y mock de `lib/api`, textos en español e inglés, y tests.
- **Documentación**: `docs/ipc.md` y `CHANGELOG.md`.
- **Dependencias**: ninguna nueva.
- **Consumo**: sin tope total, una PR muy grande puede gastar bastante más cuota o dinero que hoy.