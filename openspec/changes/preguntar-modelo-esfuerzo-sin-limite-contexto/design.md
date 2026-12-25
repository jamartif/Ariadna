## Contexto

El informe de commit siempre usa un CLI (Claude, Codex o Copilot) a través del `Orchestrator`. La revisión de PR usa un CLI o un endpoint HTTP, según `ReviewSettings.backend`. Ambos parten de una copia de los ajustes (`AiService::snapshot_with`) y la vuelven a leer tras el consentimiento.

## Decisiones

1. **La elección viaja con la petición y no se guarda.** Un tipo `AiRunSelection { provider, model, effort }` se aplica a la copia de ajustes de esa ejecución. Descartado: guardar la elección en Ajustes, porque cambiaría también el modelo del mensaje de commit.
2. **La interfaz envía el proveedor junto al modelo.** Los nombres de modelo dependen del proveedor. Con «Auto», la interfaz calcula el proveedor con la misma prioridad que `likely_provider` (habilitado, disponible y consentido; si no, habilitado y disponible) y el núcleo lo fija para esa ejecución. Así un modelo de Claude nunca llega a Codex. No se añade un selector de proveedor.
3. **Sin tope significa `usize::MAX` en la copia de ajustes.** `call_profile`, `provider` y `review_cli_backend` ya leen `settings.max_context_bytes`, así que basta un único punto. El ajuste guardado no se toca y los demás flujos conservan su tope.
4. **El troceo interno se mantiene en 14 000 tokens.** No limita cuánto se revisa: es el tamaño que el `CHANGELOG` (#81) fijó para no agotar los 180 s por llamada. Descartado: mandar la PR entera en una sola llamada.
5. **Tres niveles de esfuerzo más «por defecto».** Por defecto no se envía nada, para no romper modelos que no admiten el parámetro.
6. **La pregunta de la PR va dentro del panel «Revisión IA».** El store guarda `askingFor` y los cuatro puntos de lanzamiento (botón, estado vacío, reintentar y volver a revisar) pasan por él. El informe de commit usa el mismo componente dentro de su diálogo.
7. **Primero se carga el informe guardado y después se decide si preguntar.** El botón cambia a la vista «Revisión IA» y llama a `review.openOrAsk(pr)`, que espera la carga y solo pregunta si no hay informe o está obsoleto. La lógica vive en el store, porque el botón del estado vacío se desmonta mientras se carga. Descartado: preguntar enseguida y retirar la pregunta al llegar el informe, porque invita a pagar otra revisión.
8. **Si la carga falla, no se pregunta ni se repite sola.** `ai_review_get` consulta el proveedor y puede fallar por red; en ese caso no se sabe si hay informe. El store recuerda en `loadFailedFor` la PR cuya carga falló, y el `$effect` del panel no vuelve a cargarla. Solo la repite una acción del usuario o volver a la PR tras haber cargado otra. Descartado: marcarla como cargada (`loadedPrId`), porque equivaldría a afirmar que no hay informe y se preguntaría.
9. **«Reintentar» depende de lo que falló.** Si el informe de esa PR ya está cargado, el error es de la revisión y se llama a `ask`. Si no, el error es de la carga y se llama a `openOrAsk`. No sirve llamar siempre a `openOrAsk`: una revisión parcial deja a la vez el error y un informe del commit actual, así que no preguntaría y no habría forma de repetirla.
10. **La síntesis se pide siempre que haya bloques y la revisión no se cancele.** Es la causa principal del informe escaso en PR pequeñas. Cuesta una llamada sin diff. Descartado: añadir los campos de síntesis a la respuesta del bloque, porque obligaría a mantener dos esquemas según el número de bloques.
11. **Más detalle con los mismos campos.** Se cambian los prompts y se amplían los topes de texto (explicación por fichero, de 600 a 4 000 caracteres; resumen, de 1 500 a 6 000), sin tocar la forma del informe ni los guardados. Los topes pasan a contar caracteres, como dice el esquema; hoy cuentan bytes y las tildes valen doble.
12. **El detalle es proporcional al cambio.** Un fichero trivial se explica en una frase. Así no se rellena texto ni se agota la salida del modelo en bloques con muchos ficheros.

## Traducción del esfuerzo

| Destino | Parámetro |
|---|---|
| Claude CLI | `--effort <nivel>` |
| Codex CLI | `-c model_reasoning_effort=<nivel>`, antes del marcador `-` |
| Copilot CLI | `--effort <nivel>` |
| Anthropic HTTP | `"output_config": { "effort": "<nivel>" }` |
| OpenAI-compatible | `"reasoning_effort": "<nivel>"` |

## Riesgos

- **Opciones no comprobadas.** El repositorio no contiene evidencia de estas opciones. Si un CLI o modelo las rechaza, se muestra su error; con el esfuerzo por defecto no se envían.
- **Contexto mayor que el del modelo.** Un commit enorme se envía entero y puede fallar en el proveedor. Se muestra su error; no hay recorte silencioso. En una PR con muchos ficheros también crece la entrada de la síntesis; si falla, el informe queda parcial con los ficheros y hallazgos ya revisados.
- **Tiempo máximo.** El informe sigue limitado a 120 s, y la revisión a 180 s por llamada con CLI y 120 s con HTTP. Más detalle, esfuerzo alto y mucho contexto aumentan la probabilidad de agotarlo.
- **Salida HTTP.** `maxOutputTokens` del endpoint (8 192 en los preajustes) no cambia. Un informe más largo o un esfuerzo alto pueden agotarlo y dejar el JSON cortado: el bloque se reintenta una vez y, si vuelve a fallar, queda marcado como fallido.
- **La extensión real depende del modelo.** Los tests comprueban qué se pide y que no se recorta, no la calidad del texto.
- **Shim `.cmd` de Windows.** Solo admite argumentos de una lista constante. Se añaden los del esfuerzo; elegir un modelo por esa vía ya falla hoy y seguirá fallando.
- **Espera al pulsar el botón.** Si el informe no está en memoria, la pregunta aparece cuando termina la carga, que puede requerir una consulta al proveedor de la PR.