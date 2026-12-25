## Contexto

El informe de commit siempre usa un CLI (Claude, Codex o Copilot) a través del `Orchestrator`. La revisión de PR usa un CLI o un endpoint HTTP, según `ReviewSettings.backend`. Ambos parten de una copia de los ajustes (`AiService::snapshot_with`) y la vuelven a leer tras el consentimiento.

## Decisiones

1. **La elección viaja con la petición y no se guarda.** Un tipo `AiRunSelection { provider, model, effort }` se aplica a la copia de ajustes de esa ejecución. Descartado: guardar la elección en Ajustes, porque cambiaría también el modelo del mensaje de commit.
2. **La interfaz envía el proveedor junto al modelo.** Los nombres de modelo dependen del proveedor. Con «Auto», la interfaz calcula el proveedor con la misma prioridad que `likely_provider` (habilitado, disponible y consentido; si no, habilitado y disponible) y el núcleo lo fija para esa ejecución. Así un modelo de Claude nunca llega a Codex. No se añade un selector de proveedor.
3. **Sin tope significa `usize::MAX` en la copia de ajustes.** `call_profile`, `provider` y `review_cli_backend` ya leen `settings.max_context_bytes`, así que basta un único punto. El ajuste guardado no se toca y los demás flujos conservan su tope.
4. **El troceo interno se mantiene en 14 000 tokens.** No limita cuánto se revisa: es el tamaño que el `CHANGELOG` (#81) fijó para no agotar los 180 s por llamada. Descartado: mandar la PR entera en una sola llamada.
5. **Tres niveles de esfuerzo más «por defecto».** Bajo, medio y alto son los comunes a los tres CLI y a las dos API. Por defecto no se envía nada, para no romper modelos que no admiten el parámetro.
6. **La pregunta de la PR va dentro del panel «Revisión IA».** El store guarda `askingFor` y los cuatro puntos de lanzamiento (botón, estado vacío, reintentar y volver a revisar) pasan por él. El informe de commit usa el mismo componente dentro de su diálogo.

## Traducción del esfuerzo

| Destino | Parámetro |
|---|---|
| Claude CLI | `--effort <nivel>` |
| Codex CLI | `-c model_reasoning_effort=<nivel>`, antes del marcador `-` |
| Copilot CLI | `--effort <nivel>` |
| Anthropic HTTP | `"output_config": { "effort": "<nivel>" }` |
| OpenAI-compatible | `"reasoning_effort": "<nivel>"` |

## Riesgos

- **Opciones no comprobadas.** El repositorio no contiene evidencia de estas opciones. Si un CLI o modelo las rechaza, se muestra su error; con el esfuerzo por defecto todo funciona como hoy.
- **Contexto mayor que el del modelo.** Un commit enorme se envía entero y puede fallar en el proveedor. Se muestra su error; no hay recorte silencioso.
- **Tiempo máximo.** El informe sigue limitado a 120 s, y la revisión a 180 s por llamada con CLI y 120 s con HTTP. Esfuerzo alto y mucho contexto aumentan la probabilidad de agotarlo.
- **Salida HTTP.** `maxOutputTokens` del endpoint (8 192 en los preajustes) no cambia; un esfuerzo alto puede consumir parte de ese margen.
- **Shim `.cmd` de Windows.** Solo admite argumentos de una lista constante. Se añaden los del esfuerzo; elegir un modelo por esa vía ya falla hoy y seguirá fallando.