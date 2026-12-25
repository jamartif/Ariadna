## 1. Implementación

- [ ] 1.1 Añadir el esfuerzo a los backends de `ariadna-ai`
  Objetivo: que los CLI y los endpoints HTTP acepten un esfuerzo opcional. Sin esfuerzo, los argumentos y los cuerpos HTTP deben ser idénticos a los actuales. Sin dependencias nuevas.
  
  1. `models.rs`: añade el enum público `ReasoningEffort { Low, Medium, High }` (derive Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize; serde `rename_all = "lowercase"`) con `pub fn as_str(self) -> &'static str` (`low`, `medium`, `high`). Expórtalo en `lib.rs`.
  2. `commands.rs`, único módulo que conoce los flags:
     - Añade `effort_args(provider, effort: ReasoningEffort) -> Vec<OsString>`. Claude y Copilot: `["--effort", nivel]`. Codex: `["-c", "model_reasoning_effort=<nivel>"]`. Usa constantes para los flags y las tres cadenas de Codex, con un comentario «SPIKE (no verificado)».
     - Cambia `args_with_model(provider, model)` a `args_with_model(provider, model, effort: Option<ReasoningEffort>)`. Los argumentos de modelo y de esfuerzo se insertan donde hoy va el modelo: en Codex antes del marcador `-`, que debe seguir siendo el último; en los demás, al final.
     - Añade a `cmd_shim_allowed_args` `--effort`, `low`, `medium`, `high`, `-c` y las tres cadenas `model_reasoning_effort=...`. No añadas nombres de modelo.
  3. `provider.rs`: añade `pub effort: Option<ReasoningEffort>` a `CliProviderConfig` (`None` en `new`) y pásalo a `args_with_model` en `complete`.
  4. `http/mod.rs`: añade `pub effort: Option<ReasoningEffort>` a `EndpointConfig` (`None` en `new`) y el constructor `with_effort(mut self, effort: Option<ReasoningEffort>) -> Self`. Da a `HttpEndpointClient` un método `effort()`.
  5. `http/anthropic.rs`, solo en `complete_raw` (no en `ping`): si hay esfuerzo, `body["output_config"] = json!({ "effort": nivel })`.
  6. `http/openai_compat.rs`, en `request_with_mode`: si hay esfuerzo, `body["reasoning_effort"] = nivel`. Debe ir en todos los modos JSON.
  
  Tests:
  - `commands.rs`: adapta el test que llama a `args_with_model`. Añade: argumentos exactos de esfuerzo por proveedor; Codex con modelo y esfuerzo deja `-` al final; sin modelo ni esfuerzo el resultado es igual a `build_args`; los argumentos de esfuerzo de Codex y Copilot están en la lista blanca.
  - `tests/http_backends.rs`: con esfuerzo alto, el cuerpo de Anthropic lleva `output_config.effort = high` y el de OpenAI `reasoning_effort = high`; sin esfuerzo, ninguna de las dos claves aparece (inspecciona `server.received_requests()`).
  
  Verifica con `cargo test -p ariadna-ai`.

- [ ] 1.2 Aplicar la selección y quitar los topes en el núcleo
  Objetivo: `ai_commit_report` y `ai_review_pull_request` aceptan una selección opcional de modelo y esfuerzo para esa ejecución, y dejan de aplicar topes de contexto y de tokens totales.
  
  1. `src-tauri/src/core/api.rs`: añade `AiRunSelection { provider: Option<String>, model: Option<String>, effort: Option<ariadna_ai::ReasoningEffort> }` (derive Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize; serde camelCase y `default`). Añade `pub selection: Option<AiRunSelection>` a `AiReviewOptions` y `None` en su `Default`. Reexporta el tipo en `core/mod.rs` junto a los demás.
  2. `src-tauri/src/core/ai.rs`, en `AiService`:
     - `provider_with(id, st, effort: Option<ReasoningEffort>) -> CliProvider` con el cuerpo actual de `provider` más `cfg.effort = effort`. `provider(id, st)` pasa a llamar a `provider_with(id, st, None)`.
     - `snapshot_for_run(rule: Option<&RuleMatch>, sel: Option<&AiRunSelection>) -> ApiResult<StoredAi>`: parte de `snapshot_with(rule)` y pone `settings.max_context_bytes = usize::MAX` en la copia. Si hay selección, normaliza el modelo (trim; vacío = `None`) y valídalo con `is_valid_model_name`; si falla, error `INVALID_MODEL` con el mismo mensaje que `update`. Con `provider`: valida con `parse_provider`, fija `settings.provider` con `parse_choice` y llama a `settings.set_model(id, model)`; `None` borra el modelo en la copia y significa «el del CLI». Sin `provider` pero con modelo: `Err(invalid("provider", ""))`. Sin `provider` ni modelo: conserva lo de Ajustes. Nunca guardes esta copia.
  3. Informe de commit: `ai_commit_report(tab_id, sha, selection: Option<AiRunSelection>)`, que la pasa a `ai_report_inner`.
     - Sustituye los dos `snapshot_with` (inicial y posterior al consentimiento) por `snapshot_for_run`.
     - Elimina `clamp_patch` y su llamada: el diff va entero tras `drop_sensitive_chunks`. Quita también la validación con `AiContextPolicy` de esta función. Deja `truncated: false` en la respuesta; el campo se elimina en la última tarea.
     - Crea los proveedores con `provider_with(id, &st, effort)`.
  4. `src-tauri/src/tauri_layer.rs`: `ai_commit_report` recibe `selection: Option<AiRunSelection>` y lo reenvía.
  5. `src-tauri/src/core/pr_review_ops.rs`, `ai_review_inner`:
     - Mira primero el backend con `svc.snapshot_with(rule).profile().review.backend`. Si es `Cli`, usa `snapshot_for_run(rule, options.selection.as_ref())`. Si es HTTP, usa `snapshot_for_run(rule, None)`. Aplica lo mismo en las dos relecturas tras el consentimiento. La validación debe ocurrir antes de descargar la PR.
     - HTTP: tras `selected_http_endpoint`, si la selección trae modelo no vacío, valídalo igual (`INVALID_MODEL`) y sustituye `endpoint.model` solo en la copia local; sin modelo, conserva el del endpoint. La validación del modelo HTTP también debe hacerse antes de descargar la PR. Pasa el esfuerzo con `EndpointConfig::with_effort`. No cambies la clave de consentimiento.
     - CLI: `review_cli_backend` recibe el esfuerzo y usa `provider_with`.
     - `ReviewOptions`: no asignes `max_input_tokens_per_call` (vale el 14 000 de `ReviewOptions::default()`) y pon `max_total_input_tokens: u32::MAX`. Conserva `max_files` y `max_concurrency` del perfil. No cambies `crates/ariadna-review` en esta tarea.
  6. Los demás flujos (mensaje de commit, descripción de PR, conflictos) no cambian y conservan su tope.
  
  Tests:
  - `core/tests/ai.rs`, con `Ai::new(ok_script)`: (a) con `max_context_bytes` a 4 000 y un commit de más de 100 000 bytes, `ai_commit_report` funciona y el stdin contiene la primera y la última línea del diff; (b) con proveedor `claude`, modelo `opus` y esfuerzo alto, el archivo `.args` contiene `--model`, `opus`, `--effort` y `high`, y el modelo de `ai_state` no cambia; (c) con `sonnet` guardado en Ajustes y modelo `None` en la selección, `.args` no contiene `--model`; (d) un modelo `--malo` da `INVALID_MODEL` y el CLI no se ejecuta.
  - `core/tests/pr_review.rs`: una PR con 70 ficheros `grande(i, 30_000)` termina sin `AI_REVIEW_TOO_LARGE`, y el test comprueba que `stats.input_tokens` supera 400 000; un modelo no válido da `INVALID_MODEL` sin llamar al doble LLM. Los tests actuales con `None` deben seguir pasando.
  
  Verifica con `cargo test -p ariadna-app`.

- [ ] 1.3 Hacer detallados el informe de commit y el de revisión
  Objetivo: que ambos informes expliquen a fondo lo que cambia. No cambies la forma de `ReviewReport`, `AiReviewReport` ni `AiCommitReport`. Conserva en todos los prompts las reglas de contenido no fiable y de no inventar.
  
  1. Informe de commit, `crates/ariadna-ai/src/prompt.rs`, `PromptBuilder::explain`. Conserva los cuatro encabezados exactos, su orden y el español. Cambia lo que se pide:
     - `## Qué cambia`: un párrafo inicial con el propósito del commit y después un subapartado `###` por área. Cada uno explica el comportamiento anterior, el nuevo, el motivo si se deduce y los archivos o funciones implicados. Debe cubrir todos los cambios relevantes, sin copiar el diff línea a línea.
     - `## Riesgos y zonas sensibles`: para cada riesgo, dónde está, en qué situación aparece y qué consecuencia tiene. Mantén la lista actual de zonas y la indicación de decir cuándo no se puede saber.
     - `## Posibles bugs`: para cada uno, archivo o función, condición que lo provoca, efecto y cómo comprobarlo o corregirlo. Mantén «no inventar; si nada parece arriesgado, decirlo».
     - `## Qué probar`: lista con pasos o comando y resultado esperado, incluidos casos límite y regresiones.
     - Sustituye «be concrete and brief» por «be thorough and concrete»; la extensión debe ser proporcional al commit, sin relleno. Conserva el resto de reglas.
  2. Prompts de PR, `crates/ariadna-review/src/prompts.rs`:
     - `system` o `chunk_user`: `walkthrough` en texto plano (sin encabezados Markdown), con qué cambia, por qué y a qué afecta; varias frases si el cambio es sustancial y una sola si es trivial; máximo 4000 caracteres. `body` de cada comentario: el problema, cuándo ocurre o qué consecuencia tiene y cómo corregirlo; máximo 2000 caracteres. Añade como mucho unos 600 caracteres en total: esta parte fija resta presupuesto a cada bloque. Conserva el máximo de 15 comentarios y la regla de comentar solo lo que se sabe con confianza.
     - `synthesis_user`: sustituye el bloque de «Entre 2 y 4 frases… sin listas ni markdown». `summary` pasa a ser Markdown sencillo sin encabezados: un párrafo inicial con qué cambia para quien usa la app o el servicio, una lista con los cambios principales y su efecto, y un párrafo final con el impacto y los riesgos; máximo 6000 caracteres, proporcional a la PR. Pide además: `intentNotes` con lo que se cumple y lo que falta de los work items o la descripción; `missingTests` con el caso concreto y por qué importa; `highlights` con los puntos que conviene mirar primero. Conserva que diga si se cumple el objetivo declarado. Indica que todos los textos van en el idioma pedido en el system prompt.
     - Actualiza los comentarios de documentación que hablan de un resumen corto.
  3. Topes, `parse.rs` y `schemas/`: `MAX_WALKTHROUGH` = 4000 y `MAX_SUMMARY` = 6000, y los mismos `maxLength` en `file-review.schema.json` y `review-synthesis.schema.json`. Actualiza la `description` del `summary` del esquema para que pida lo mismo que el prompt. Compara `walkthrough`, `summary` y `body` con `chars().count()` en vez de `len()`, porque el tope se expresa en caracteres. No cambies los topes de `body`, título ni sugerencia.
  4. `pipeline.rs`:
     - En `run`, pide la síntesis si `!cancelado && total > 0`, en vez de `total > 1`. El caso «fallan todos los bloques» ya retorna antes. Sin bloques sigue valiendo `sintesis_por_defecto`. Si la síntesis falla, conserva el comportamiento actual: informe parcial con su motivo.
     - En la `lista` de walkthroughs que se pasa a `synthesis_user`, excluye las rutas con `is_sensitive_path`: hoy la ruta de un `.env` llegaría al modelo. El informe final sí las conserva.
     - `fusionar_walkthrough`: si los dos textos no están vacíos y son distintos, únelos con `\n\n` en el orden de los bloques; si son iguales, deja uno. No cambies el cálculo del estado ni del número de comentarios.
     - Actualiza los comentarios que dicen que la síntesis solo se pide con varios bloques.
  5. `ui/src/lib/components/PrAiReviewPanel.svelte`:
     - Tras «Tests que faltan», si `r.synthesis.highlights` no está vacío, muestra una lista con el mismo estilo `.sub`, título `t('pr.aiReview.highlights')` y `data-testid="pr-ai-review-highlights"`. Texto plano, nunca `{@html}`. Usa el índice como clave del `each`.
     - Usa también el índice como clave en la lista de `missingTests`: dos áreas iguales romperían el `each`.
     - La explicación de cada fichero debe ocupar su propia línea y respetar los saltos (`flex-basis: 100%` y `white-space: pre-line`).
     - Añade `pr.aiReview.highlights` en `es.pr.ts` («Puntos destacados») y `en.pr.ts` («Highlights»).
  6. `ui/src/lib/api/mockPr.ts`: corrige el comentario de `REVIEW_SYNTHESIS` que habla de 2-4 frases sin Markdown. No hace falta cambiar los datos.
  
  Tests:
  - `prompt.rs`: amplía `explicar_y_resumir_pr`: siguen los cuatro encabezados, aparece «thorough» y no aparece «be concrete and brief».
  - `prompts.rs`: reescribe los dos tests que fijan «2 y 4 frases», «sin listas ni markdown» y `maxLength` 1500 para que comprueben el nuevo contenido y el tope 6000. Añade que el prompt de bloque pide consecuencia y corrección en los comentarios.
  - `parse.rs`: un walkthrough de 4000 caracteres `ñ` se acepta y uno de 4001 se rechaza; lo mismo para `summary` con 6000 y 6001.
  - `pipeline.rs`: haz que `FakeBackend` y `BackendConcurrente` devuelvan un JSON de síntesis válido cuando el prompt contiene `AriadnaReviewSynthesis`. Sustituye `la_sintesis_se_pide_solo_si_hubo_varios_bloques` por uno que compruebe que con uno y con varios bloques hay una llamada de síntesis, el resumen es el del modelo y `partial` es falso. Añade: síntesis inválida con un solo bloque deja `partial: true` y conserva ficheros y comentarios; sin ficheros revisables no se llama al modelo; un fichero repartido en dos bloques con textos distintos conserva ambos en orden, y con textos iguales, uno. `el_env_no_se_envia_al_modelo_y_aparece_como_critical_local` debe seguir pasando sin relajar sus comprobaciones.
  - `src-tauri/src/core/tests/pr_review.rs`: `FakeLlm` devuelve la misma síntesis válida ante `AriadnaReviewSynthesis` (después de registrar el prompt y de aplicar cancelación y errores). En el test de doce ficheros comprueba que el resumen es el de la síntesis.
  - `tests/http_pipeline.rs` debe seguir pasando. Si un test con presupuesto artificial pequeño cambia de número de bloques porque el prompt fijo ha crecido, ajusta su presupuesto, no lo que comprueba.
  - `PrAiReviewPanel.test.ts`, test «informe completo»: `pr-ai-review-highlights` contiene «La validación de anclas evita comentarios».
  
  Verifica con `cargo test -p ariadna-ai`, `cargo test -p ariadna-review`, `cargo test -p ariadna-app` y, desde `ui/`, `npm run check` y `npx vitest run src/lib/components/PrAiReviewPanel.test.ts --pool=forks`.

- [ ] 1.4 Preguntar modelo y esfuerzo en la interfaz
  Objetivo: el informe de commit y la revisión de PR preguntan modelo y esfuerzo antes de empezar. Si una PR ya tiene un informe guardado y vigente, se muestra sin preguntar. Lee `AGENTS.md`: en iteración, ejecuta solo los tests afectados.
  
  1. Contrato:
     - `types.ts`: `AiEffort = 'low' | 'medium' | 'high'` y `AiRunSelection { provider: string | null; model: string | null; effort: AiEffort | null }`.
     - `api.ts` y `tauriApi.ts`: `aiCommitReport(tabId, sha, selection: AiRunSelection | null)`; el comando recibe `{ tabId, sha, selection }`.
     - `prReviewTypes.ts`: `selection: AiRunSelection | null` en `AiReviewOptions`.
     - `mockApi.ts`: `aiCommitReport` acepta la selección; si trae proveedor usa ese y su modelo. Quita solo de este método el caso `ai-too-large`; se mantiene en el mensaje de commit.
     - Adapta la llamada de `contract.test.ts` pasando `null`.
  2. Componente nuevo `ui/src/lib/components/AiRunOptions.svelte`, con props `tab`, `kind: 'report' | 'review'`, `startLabel`, `onstart(selection)` y `oncancel()`.
     - Al montar llama a `tab.ai.loadState()` y muestra un estado de carga hasta que termina, para no usar ajustes antiguos.
     - Destino: si `kind === 'review'` y `state.review.backend !== 'cli'`, es el endpoint activo (`provider: null`, modelo inicial `endpoint.model`, sin opción «por defecto»). En otro caso es un CLI: con `choice` distinto de `auto`, ese proveedor; con `auto`, el primero habilitado, `available` y consentido y, si no hay, el primero habilitado y `available`. Muestra el nombre del destino.
     - Modelo: un `select` con «El del CLI (por defecto)» (valor vacío, solo CLI), `provider.models`, el modelo guardado si no está en la lista y «Otro…», que muestra un campo de texto. Valida con la misma expresión `MODEL_RE` de `AiSection.svelte` y reutiliza las claves `settings.ai.model*`. Vacío o no válido en «Otro…» muestra el error y desactiva el botón de inicio. Valor inicial: el modelo guardado.
     - Esfuerzo: un `select` con «El del modelo (por defecto)» (= `null`), «Bajo», «Medio» y «Alto». Siempre empieza en el valor por defecto.
     - Si no hay destino utilizable, oculta el modelo y permite iniciar con `provider: null` y `model: null`: el núcleo devolverá el error correspondiente.
     - Test ids: `ai-run-options`, `ai-run-model`, `ai-run-model-name`, `ai-run-effort`, `ai-run-start`, `ai-run-cancel`. Etiquetas accesibles y estilos con las variables CSS existentes.
  3. `CommitReportDialog.svelte`: no llames a `start()` al montar. Muestra primero `AiRunOptions` (kind `report`; cancelar cierra el diálogo). Al confirmar, `start(selection)`. En error, «Reintentar» vuelve a la pregunta. Elimina `contextLimit`, `nextLimit`, `MAX_CONTEXT_BYTES`, `formatBytes`, `retryWithMoreContext`, el aviso y el botón de más contexto, y las claves `report.tooLargeHint` y `report.moreContext` en los dos idiomas.
  4. `stores/prReview.svelte.ts`:
     - Añade `askingFor = $state<number | null>(null)`, `ask(prId)` (no hace nada si está `running`; borra `error` y fija `askingFor`) y `cancelAsk()`. `start(prId, sourceCommit, selection)` pone `askingFor` a `null` e incluye `selection` en las opciones. `release()` también lo limpia.
     - Haz que la carga en curso se pueda esperar: guarda en un campo privado no reactivo `pending: Promise<void> | null` la promesa de la petición. `load(prId)` conserva sus condiciones actuales (`disposed`, ya cargada), pero, si `loading` es `true`, devuelve `pending` en vez de resolver al momento. `loading` debe pasar a `true` de forma síncrona al llamar a `load`, como hoy: el `$effect` del panel lo usa para no duplicar la petición.
     - Recuerda la carga fallida: añade `loadFailedFor = $state<number | null>(null)` (la PR cuyo informe no se pudo cargar). El `catch` de `load` lo fija a `prId` a la vez que `error` y antes de que `loading` pase a `false`; no toques `loadedPrId`, porque no se sabe si hay informe. Al empezar una petición nueva en `load` (de cualquier PR) y en `release()`, si `loadFailedFor` no es `null`, ponlo a `null` y borra `error`: ese error era de la carga anterior. Si es `null`, `load` no debe borrar `error`, que puede ser de una revisión. `dismissError()` borra solo `error` y conserva `loadFailedFor`: así el aviso cerrado no provoca otra carga. `load` no comprueba `loadFailedFor` para negarse a cargar; eso lo decide el `$effect` del panel.
     - Añade `async openOrAsk(pr: PullRequestsController): Promise<void>` (importa el tipo con `import type`), con estos pasos:
       a. Toma `prId = pr.detail?.id`. Si no hay detalle, o el controlador está `running` o `disposed`, termina.
       b. Si `!loadedFor(prId)`: si `loading`, espera a `pending` (puede ser la carga de otra PR) y, si después `loadFailedFor === prId`, termina, porque la carga que se esperaba era la de esta PR y acaba de fallar; si sigue sin estar cargada, `await this.load(prId)`; si aún no lo está, termina sin preguntar, porque la carga falló y `error` ya se muestra. Si al empezar no había ninguna carga en curso, un `loadFailedFor` anterior no impide cargar: es un reintento pedido por el usuario.
       c. Vuelve a leer `pr.detail`. Si `disposed` o su id ya no es `prId` (el usuario cambió de PR o se hibernó la pestaña), termina.
       d. Llama a `track(detail.sourceCommit)` y llama a `ask(prId)` solo si `report?.prId !== prId` o `stale`.
  5. `PrAiReviewButton.svelte`: `go()` llama primero a `pr.setView('aiReview')` y después a `void review.openOrAsk(pr)`. No decidas en el botón con `r`: puede ser `null` solo porque el informe no se ha cargado. No pongas lógica posterior a un `await` en el componente: el botón del estado vacío se desmonta durante la carga.
  6. `PrAiReviewPanel.svelte`:
     - Si `review.askingFor === d?.id` y no está en curso, muestra `AiRunOptions` (kind `review`) arriba del panel; confirmar llama a `review.start(d.id, d.sourceCommit, selection)` y cancelar a `cancelAsk()`. Oculta el estado vacío mientras se pregunta.
     - «Volver a revisar» llama a `review.ask(d.id)`.
     - «Reintentar» de `PrError`, si hay detalle: si `review.loadedFor(d.id)` es `true`, llama a `review.ask(d.id)` (el error es de la revisión; `ask` ya lo borra). Si es `false`, llama a `review.dismissError()` y a `void review.openOrAsk(pr)` (el error es de la carga). No uses `openOrAsk` en el primer caso: una revisión que termina parcial emite `finished` con el error `AI_REVIEW_PARTIAL` y además devuelve un informe del commit actual, así que `openOrAsk` no preguntaría y no habría forma de repetirla.
     - En el `$effect` que carga el informe, añade solo la condición `review.loadFailedFor !== id`. Sin ella, cada fallo de `aiReviewGet` pone `loading` a `false`, vuelve a disparar el efecto y lanza otra carga sin fin. No cambies el resto del efecto ni la presentación del informe.
  7. Textos nuevos en `es.screens.ts` y `en.screens.ts` con prefijo `ai.run.`.
  
  Tests:
  - Reescribe `CommitReportDialog.test.ts`: al abrir se pregunta y `aiCommitReport` no se ha llamado; al elegir `opus` y esfuerzo alto se llama con `{ provider: 'claude', model: 'opus', effort: 'high' }`; un modelo no válido desactiva el inicio; tras un error (`ai-quota`), «Reintentar» vuelve a preguntar.
  - `HistoryPanel.test.ts`: pulsa `ai-run-start` antes de esperar el informe.
  - `PrAiReviewPanel.test.ts`: en los tres tests que lanzan la revisión, tras el botón espera `ai-run-start` con `findByTestId` (aparece al acabar la carga) y púlsalo. Añade: pulsar el botón no llama a `aiReviewPullRequest`; cancelar vuelve al estado vacío; la selección llega en las opciones; con un endpoint HTTP activo aparece su modelo y `provider` es `null`.
  - `PrAiReviewPanel.test.ts`, informe guardado y no cargado. Genera el informe llamando directamente a `ctx.api.aiReviewPullRequest(ctx.tab.id, 101, …)`, que lo guarda en el mock sin pasar por el store, y comprueba que `aiReviewOf(ctx.tab).loadedFor(101)` es `false`. Sustituye `ctx.api.aiReviewGet` con `vi.spyOn` por una promesa que resuelve el test, y restaura los espías al acabar. Casos:
    a. Informe vigente: al pulsar `pr-ai-review-button` la vista es `aiReview` y `ai-run-options` no existe mientras la carga está pendiente; al resolverla aparece `pr-ai-review-header`, `ai-run-options` sigue sin existir, `askingFor` es `null` y no hay otra llamada a `aiReviewPullRequest`.
    b. Igual que (a), pero con `review.load(101)` ya iniciado antes de pulsar: `aiReviewGet` se llama una sola vez y no se pregunta.
    c. Informe obsoleto: `aiReviewGet` devuelve el informe con otro `sourceCommit`; al resolverse aparece `ai-run-options`.
    d. Fallo de carga, sin renderizar el panel: crea el contexto con `prTab({ url: AZ })`, llama a `ctx.pr.select(101)`, espera el detalle y haz que `aiReviewGet` rechace. Tras `await review.openOrAsk(ctx.pr)`, `askingFor` es `null`, `error` no es `null` y `loadFailedFor` es 101.
    e. Fallo de carga con el panel renderizado (`openAzure`): haz que `aiReviewGet` rechace siempre con `{ code: 'NETWORK', message: 'sin red' }` y abre la pestaña «Revisión IA». Cuando se vea el error, espera unos 50 ms reales y comprueba que `aiReviewGet` se ha llamado una sola vez y que no existe `ai-run-options`. Pulsa «Reintentar»: hay dos llamadas en total, también tras otra espera. Haz que resuelva `null` y pulsa «Reintentar» de nuevo: hay tres llamadas y aparece `ai-run-options`.
    f. Igual que el principio de (e), pero pulsando «Cerrar aviso»: tras la espera el error no reaparece, sigue habiendo una sola llamada y se ve `pr-ai-review-empty`.
    g. Informe parcial vigente: `aiReviewGet` devuelve el informe con `partial: true` y el `sourceCommit` actual. Abre la pestaña, espera `pr-ai-review-header` y asigna `review.error = toApiError({ code: 'AI_REVIEW_PARTIAL', message: 'La revisión quedó incompleta' })`. Usa `toApiError`, no `new ApiError`: ese código no está en `API_ERROR_CODES` de `types.ts` y la interfaz lo convierte en `UNKNOWN`. No añadas el código. Con `review.stale` en `false`, al pulsar «Reintentar» aparece `ai-run-options`, `error` es `null`, el informe sigue visible y no se ha vuelto a llamar a `aiReviewPullRequest` ni a `aiReviewGet`.
  
  Verifica desde `ui/` con `npm run check` y `npx vitest run` de esos archivos con `--pool=forks`.

- [ ] 1.5 Retirar los topes de tokens de Ajustes y del contrato, y actualizar la documentación
  Objetivo: eliminar la configuración que ya no se usa. Conserva `maxContextBytes`, `maxFiles` y `concurrency`.
  
  1. `crates/ariadna-ai/src/models.rs`: quita `max_input_tokens_per_call` y `max_total_input_tokens` de `ReviewSettings`, de su `Default` y de `sanitize`. No añadas `deny_unknown_fields`: los JSON antiguos deben seguir cargando. No toques los campos del mismo nombre de `ReviewOptions` en `crates/ariadna-review`, que son internos.
  2. Interfaz: quita `maxInputTokensPerCall` y `maxTotalInputTokens` de `types.ts`, de `validate.ts` y de `mockApi.ts` (valores iniciales y `reviewProblem`). En `AiSection.svelte` quita los dos campos, sus constantes `REVIEW_INPUT_MIN`, `REVIEW_INPUT_MAX` y `REVIEW_TOTAL_MAX`, sus validaciones y sus nombres en `updateReviewLimit`. Quita las claves `settings.ai.review.maxInput` y `settings.ai.review.maxTotal` en los dos idiomas.
  3. Quita `truncated` de `AiCommitReport` en `src-tauri/src/core/api.rs`, `src-tauri/src/core/ai.rs`, `types.ts`, `validate.ts` y `mockApi.ts`, junto con el aviso de `CommitReportDialog.svelte` y la clave `report.truncated` en los dos idiomas. No toques los `truncated` de conflictos ni de `AiReviewStats`.
  4. `settings.ai.maxContextHint` en los dos idiomas: debe decir que lo usan el mensaje de commit, la descripción de PR y la resolución de conflictos, que lo que no cabe no se envía, y que el informe de un commit y la revisión de PR no usan este tope. Corrige los comentarios de `maxContextBytes` y `max_context_bytes` que mencionan el informe de cambios (`types.ts`, `validate.ts`, `api.rs`, `ai.rs`).
  5. `docs/ipc.md`: actualiza `ai_update_settings` (forma de `review`), `ai_commit_report` (argumento `selection`, sin `truncated`), `ai_review_pull_request` (`options.selection`), la forma de `AiRunSelection` y los argumentos de esfuerzo por proveedor, marcados como no verificados. Indica que la revisión no tiene tope total de tokens, que `AI_REVIEW_TOO_LARGE` queda reservado en el motor, que la síntesis se pide también con un solo bloque y los nuevos máximos de `summary` (6000 caracteres) y de `walkthrough` (4000 por bloque).
  6. `CHANGELOG.md`: añade en `[Sin publicar]` la pregunta de modelo y esfuerzo, la retirada de los topes, los informes más detallados y que un fallo al cargar el informe guardado ya no se reintenta solo. No subas la versión.
  
  Tests:
  - `models.rs`: un JSON de `ReviewSettings` con `maxInputTokensPerCall` y `maxTotalInputTokens` se carga sin error y conserva `maxFiles` y `concurrency`.
  - `AiSection.test.ts`: la sección de revisión no muestra «Tokens de entrada por llamada» ni «Tokens de entrada totales», y sí «Ficheros por revisión» y «Peticiones simultáneas».
  
  Verifica con `cargo test -p ariadna-ai`, `cargo test -p ariadna-app` y, desde `ui/`, `npm run check`, `npm test` y `npm run build` una sola vez.
