## Why

El informe de cambios de un commit y la revisión de una pull request con IA dependen de topes que hay que ajustar a mano, y se lanzan sin preguntar con qué modelo ni con cuánto esfuerzo. Además, el resultado es escaso para lo que se analiza. Quien los usa quiere decidir modelo y esfuerzo en cada análisis, no configurar límites de contexto o tokens y recibir un informe detallado.

Comportamiento actual:

- **Informe de un commit** (`ai_report_inner`, en `src-tauri/src/core/ai.rs`): recorta el diff a `max_context_bytes` (100 000 bytes por defecto) con `clamp_patch` y después valida el prompt completo contra el mismo tope, así que puede acabar en `AI_CONTEXT_TOO_LARGE`. `CommitReportDialog.svelte` lanza la petición nada más abrirse y, si falla por tamaño, ofrece subir el ajuste global.
- **Revisión de PR** (`ai_review_inner`, en `src-tauri/src/core/pr_review_ops.rs`): usa `max_input_tokens_per_call` (14 000) y `max_total_input_tokens` (400 000) del perfil. Si se supera el total, `crates/ariadna-review/src/pipeline.rs` devuelve `AI_REVIEW_TOO_LARGE`. Con un CLI, cada llamada se valida además contra `max_context_bytes`.
- **Botón «Revisar con IA»** (`PrAiReviewButton.svelte`): decide si lanza la revisión mirando solo el informe que ya está en memoria. Si el guardado no se ha cargado todavía, lanza otra revisión aunque haya uno vigente.
- **Carga del informe guardado** (`PrAiReviewPanel.svelte` y `stores/prReview.svelte.ts`): si `ai_review_get` falla, el panel vuelve a pedirlo sin parar mientras está abierto, y un error descartado reaparece.
- **«Reintentar»** del panel: relanza la revisión, también cuando terminó parcial y ya hay un informe del commit actual. En ese caso es la única forma de repetirla.
- **Modelo**: sale de Ajustes, por proveedor o por endpoint HTTP. No se pregunta al lanzar.
- **Esfuerzo**: no existe en ninguna parte del código.
- **Detalle del informe de commit**: el prompt (`PromptBuilder::explain`, en `crates/ariadna-ai/src/prompt.rs`) pide ser «concrete and brief».
- **Detalle del informe de PR**:
  - La síntesis solo se pide si la PR ocupa más de un bloque. En una PR de un solo bloque, el resumen es el título y el número de ficheros, el riesgo sale siempre bajo y no hay grupos, tests que faltan ni puntos destacados.
  - Con varios bloques, el prompt pide un resumen de 2 a 4 frases.
  - La explicación de cada fichero no puede pasar de 600 bytes. Si el fichero se reparte en varios bloques, solo se conserva la del primero.
  - Los puntos destacados llegan a la interfaz, pero `PrAiReviewPanel.svelte` no los muestra.

## What Changes

- Antes de generar el informe de un commit o de revisar una PR (también al reintentar o volver a revisar), la interfaz pregunta modelo y esfuerzo. El modelo viene preseleccionado con el de Ajustes; el esfuerzo, con «El del modelo (por defecto)». Los niveles son bajo, medio y alto.
- Al pulsar el botón de una PR, la interfaz abre «Revisión IA», espera a que se cargue el informe guardado y solo pregunta si no hay informe o está obsoleto. Si la carga falla, muestra el error, no pregunta y no repite la carga por su cuenta.
- «Reintentar» repite lo que falló: si no se pudo cargar el informe, lo vuelve a cargar; si falló la revisión o quedó parcial, vuelve a preguntar.
- La elección vale solo para esa ejecución y no modifica Ajustes.
- El esfuerzo se traduce a la opción de cada CLI o API. Sin esfuerzo elegido no se envía ningún parámetro nuevo.
- En estos dos análisis deja de aplicarse `max_context_bytes`, y en la revisión de PR deja de haber tope total de tokens de entrada.
- El informe de un commit pide explicar todos los cambios relevantes por área, con el antes y el después, los archivos implicados, los riesgos, los posibles bugs y las pruebas. Conserva sus cuatro secciones.
- La revisión de PR pide siempre la síntesis, también con un solo bloque. El resumen y la explicación de cada fichero son más extensos, los hallazgos explican problema, consecuencia y solución, y se muestran los puntos destacados.
- La síntesis deja de recibir las rutas de los archivos sensibles. Hoy las incluye cuando hay varios bloques; al pedirla siempre, afectaría a todas las PR.
- **BREAKING** (contrato interno IPC): `ReviewSettings` pierde `maxInputTokensPerCall` y `maxTotalInputTokens`, y `AiCommitReport` pierde `truncated`. Los archivos `ai-settings.json` existentes se siguen leyendo: los campos sobrantes se ignoran.
- Desaparecen de Ajustes «Tokens de entrada por llamada» y «Tokens de entrada totales», y del informe el aviso de tope y el botón «Reintentar con…».

No cambia:

- «Tamaño de contexto» sigue en Ajustes para el mensaje de commit, la descripción de PR y la resolución de conflictos.
- La revisión sigue troceando la PR en bloques internos de 14 000 tokens. Un fragmento continuo del diff que no cabe en un bloque se sigue truncando y marcando.
- Siguen el máximo de ficheros por revisión, el máximo de 15 hallazgos por fichero, la concurrencia, los tiempos máximos por llamada, las exclusiones y el consentimiento.
- Los informes de PR ya guardados se muestran tal como se generaron.

## Capabilities

### New Capabilities

- `analisis-ia`: elección de modelo y esfuerzo, tratamiento del contexto y nivel de detalle al generar el informe de un commit o revisar una pull request con IA.

### Modified Capabilities

Ninguna: `openspec/specs/` no contiene todavía ninguna especificación.

## Impact

- **`crates/ariadna-ai`**: `models.rs`, `commands.rs`, `provider.rs`, `prompt.rs`, `lib.rs`, `http/mod.rs`, `http/anthropic.rs`, `http/openai_compat.rs` y sus tests.
- **`crates/ariadna-review`**: `prompts.rs`, `parse.rs`, `pipeline.rs`, los dos esquemas de `schemas/` y sus tests.
- **`src-tauri`**: `core/ai.rs`, `core/api.rs`, `core/mod.rs`, `core/pr_review_ops.rs`, `tauri_layer.rs`, `core/tests/ai.rs`, `core/tests/pr_review.rs`.
- **`ui`**: componente nuevo `AiRunOptions.svelte`; `CommitReportDialog.svelte`, `PrAiReviewButton.svelte`, `PrAiReviewPanel.svelte`, `settings/AiSection.svelte`, `stores/prReview.svelte.ts`, contrato y mocks de `lib/api`, textos en español e inglés, y tests.
- **Documentación**: `docs/ipc.md` y `CHANGELOG.md`.
- **Dependencias**: ninguna nueva.
- **Consumo**: sin tope total, una PR muy grande puede gastar bastante más cuota o dinero que hoy. Los informes más largos gastan más tokens de salida, y las PR de un solo bloque hacen una llamada más.