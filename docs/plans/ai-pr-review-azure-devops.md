# Plan: revisión de pull requests con IA en Azure DevOps («Revisar con IA»)

> **Estado:** F1 entregada en `v0.1.0-alpha.18`; F2–F5 sin implementar (F2 en curso). Escrito el 2026-12-01 sobre `main` en `24a277b`
> (posterior a `v0.1.0-alpha.17`). Todo lo marcado **(nuevo)** no existe todavía en el repo; el resto
> son ficheros, tipos y funciones reales citados con su ruta.
>
> Convenciones: igual que el resto de `docs/`, «NO VERIFICADO» = sacado de la documentación pública
> de Azure DevOps REST 7.1, sin probar contra un servidor real (ver `docs/pull-requests.md`).

---

## 1. Resumen, objetivos y no-objetivos

### Resumen

En el detalle de una PR de Azure DevOps (`ui/src/lib/components/PrDetail.svelte`) se añade un botón
**«Revisar con IA»**. Al pulsarlo, Rust reúne el contexto de la PR (descripción, commits, work items,
ficheros, diff por fichero, políticas y builds), lo trocea por ficheros, pide a la IA configurada una
revisión **estructurada** (JSON validado contra un esquema) y devuelve un **informe** al estilo
CodeRabbit:

1. **Veredicto de checks**: estado de políticas y builds de Azure DevOps + validaciones propias de
   Ariadna (tamaño, ficheros sensibles, conflictos, work item enlazado, tests tocados…).
2. **Resumen de la PR** (qué hace y por qué, riesgo global).
3. **Walkthrough por fichero** (una o dos frases por fichero, agrupado por área).
4. **Comentarios por línea** con categoría (bug, lógica, seguridad, rendimiento, tests, estilo,
   mantenibilidad), severidad (`critical`/`major`/`minor`/`nit`), explicación y **sugerencia de
   corrección** (bloque de código o parche).
5. **Opcional**: publicar los comentarios elegidos como hilos de la PR en Azure DevOps, reutilizando
   `PullRequestProvider::create_thread`.

### Objetivos

- O1. Informe útil en < 2 min para una PR típica (≤ 30 ficheros, ≤ 2 000 líneas cambiadas).
- O2. **La IA solo propone** (principio de `crates/ariadna-ai/src/lib.rs`): nada se publica en Azure
  DevOps sin una acción explícita del usuario, comentario a comentario o en lote confirmado.
- O3. Reutilizar lo que ya hay: proveedores CLI (Claude/Codex/Copilot), perfiles, consentimiento,
  exclusión de ficheros sensibles y redacción de secretos, cancelación por pestaña, cliente Azure
  DevOps y anclas de hilos.
- O4. Añadir un **backend HTTP** de LLM configurable (Anthropic Messages API y OpenAI-compatible, p. ej.
  NaN en `https://api.nan.builders/v1`) con la clave en el **llavero del sistema**, nunca en texto
  plano.
- O5. Salida estructurada y validada; un comentario con una línea que no exista en el diff no se
  ancla (se degrada a comentario de fichero).
- O6. Progreso por fichero y cancelación en cualquier momento.

### No-objetivos (en esta iteración)

- N1. Revisión automática sin clic (en cada push / webhook / pipeline). Ariadna es app de escritorio.
- N2. GitHub: el diseño es agnóstico (vive sobre `PullRequestProvider`), pero solo se **habilita** para
  Azure DevOps en estas fases. GitHub queda para después (pregunta abierta §8.4).
- N3. Agente con herramientas (leer el repo, ejecutar tests, compilar). El modelo **no** ejecuta nada:
  los CLI se siguen lanzando con herramientas desactivadas (`commands.rs::build_args`: Claude
  `--tools ""`/`plan`, Codex `--sandbox read-only`, Copilot `--deny-tool`).
- N4. Aplicar automáticamente las sugerencias al worktree. Como mucho, «copiar parche».
- N5. Conversación con el bot en los hilos (`@ariadna explain…`).
- N6. Azure DevOps Server on-premises (TFS) y Entra ID (`AuthMethod::Bearer` sigue reservado, D22).
- N7. Votar la PR desde la IA (el voto sigue siendo humano, `PrReviewForm.svelte`).

---

## 2. Estado actual del código (lo que se reutiliza)

### 2.1 Workspace

| Pieza | Ruta | Relevancia |
|---|---|---|
| Núcleo Git | `crates/ariadna-git` | No hace falta para la revisión (el diff viene de Azure DevOps). |
| Hosting | `crates/ariadna-hosting` | Cliente Azure DevOps/GitHub, auth sin guardar secretos, `wiremock` en tests. |
| IA | `crates/ariadna-ai` | Proveedores CLI, prompts, exclusión/redacción, orquestador, limitador. |
| Procesos | `crates/ariadna-process` | Lanzamiento de CLI con entorno saneado, timeout y `CancellationToken`. |
| Shell Tauri | `src-tauri/src/core/*.rs`, `src-tauri/src/tauri_layer.rs` | `AppCore`, comandos, eventos. |
| UI | `ui/src/lib/components/Pr*.svelte`, `ui/src/lib/stores/pullRequests.svelte.ts`, `ui/src/lib/api/{prTypes,prApi,tauriPr,mockPr}.ts` | Vista de PRs. |
| Contratos | `docs/ipc.md`, `docs/pull-requests.md` | Nombres de comandos, códigos de error, endpoints. |

### 2.2 Azure DevOps y PRs (`crates/ariadna-hosting`)

- `src/provider.rs`: trait `PullRequestProvider` con `detail`, `diff`, `threads`, `create_thread`,
  `reply`, `set_thread_resolved`, `vote`, `complete`… y `provider_for(...)`.
- `src/azure.rs` (`api-version=7.1`, `7.1-preview.1`):
  - `iterations()` y `changes()` (`…/iterations/{n}/changes` con `$top/$skip`).
  - `diff()`: para cada fichero baja el contenido base (`commonRefCommit`) y cabeza
    (`sourceRefCommit`) con `items?…$format=text` y calcula el parche en cliente con `similar`.
    Topes: `MAX_DIFF_FILES = 100`, `MAX_FILE_BYTES = 1 MiB`; lo omitido va en `FilePatch.omitted`.
  - `policies()`: `GET {project}/_apis/policy/evaluations?artifactId=vstfs:///CodeReview/CodeReviewId/{projectId}/{prId}`
    → `PolicyCheck { name, status, blocking, url: None }`. **No** guarda `context.buildId` ni el
    tipo de política.
  - `work_items()`: solo `id` y `url` (sin título ni descripción, ver `docs/pull-requests.md`).
  - `commits()`: `$top=100`, sin paginar.
  - `create_thread()`: `threadContext { filePath, rightFileStart/End | leftFileStart/End }`; **no** envía
    `pullRequestThreadContext` (iteración / `changeTrackingId`).
  - **No existe** ninguna llamada a la API de Builds (`_apis/build/builds`) ni a `…/statuses`.
- `src/model.rs`: `PullRequestDetail` (descripción, `policies`, `work_items`, `commits`, `files`,
  `source_commit`, `target_commit`, `merge_detail`…), `FilePatch`, `PrFileChange`, `PolicyCheck`,
  `CheckStatus`, `ChecksSummary::of`, `ReviewThread`, `ThreadAnchor { path, line, side }`, `NewThread`,
  `Capabilities`.
- `src/auth.rs` + `lib.rs`: **regla inamovible** — el token de Azure DevOps se obtiene en cada operación
  con `git credential fill` (`GitCredentialFill`), vive con `zeroize` y nunca se guarda. La revisión
  hereda esto tal cual.
- Tests: `crates/ariadna-hosting/tests/azure_devops.rs` (wiremock), `tests/common/mod.rs`.

### 2.3 Comandos de PR en Tauri

- `src-tauri/src/core/pr_ops.rs`: `pull_request_support`, `get_pull_request`, `pull_request_diff`
  (→ `PrDiff`), `pull_request_threads`, `add_pull_request_comment`, `resolve_pull_request_thread`,
  `vote_pull_request`, `complete_pull_request`…
- `src-tauri/src/core/pr_conflicts.rs`: precedente de «IA sobre una PR» (`ai_pr_conflict_options`).
- Registro en `src-tauri/src/tauri_layer.rs` (`#[tauri::command]` + `generate_handler!`, ~l. 1195).
- Tests: `src-tauri/src/core/tests/pull_requests.rs`, `src-tauri/src/core/tests/ai.rs`,
  `src-tauri/src/core/tests/fixtures.rs`.

### 2.4 IA existente (`crates/ariadna-ai` + `src-tauri/src/core/ai.rs`)

- **Solo CLI oficiales** (Claude Code, Codex, Copilot), `ProviderId { Claude, Codex, Copilot }` en
  `models.rs`. Prompt por stdin, entorno por lista blanca (`env.rs`), `cwd` vacío, sin TTY, timeout
  duro de 120 s (`provider.rs::DEFAULT_TIMEOUT`), tope de salida 1 MiB.
- `docs/terminos-ia.md §0`: «Ariadna **no actúa como una app de terceros con claves de API**» y
  `docs/privacidad.md`: «Ariadna **no almacena tokens ni contraseñas**». **Añadir un backend con clave
  de API cambia ambas afirmaciones**: hay que actualizar los dos documentos (tarea explícita en F3).
- `prompt.rs`: `PromptBuilder` (`commit_message`, `pull_request`, `summarize`, `explain`,
  `resolve_conflict*`), `exclude_sensitive` (`.env*`, `*.pem`, `id_*`, `*.pfx`, `*.key`),
  `redact_secrets`, `PromptPreview { excluded_files, … }`.
- `parse.rs`: parsers por CLI y `strip_fences`; `ParsedReply`.
- `orchestrator.rs`: `Profile` (Personal/Empresa, consentimiento por proveedor), modo Auto
  (Claude → Codex → Copilot), `Limiter` (concurrencia y peticiones/minuto).
- `models.rs`: `AiSettings { enabled, provider, max_context_bytes (100 000), *_binary, *_model }`,
  `AiError` (mapea a `AI_*` de `docs/ipc.md`), `SuggestionKind` (incluye `PullRequest`).
- `src-tauri/src/core/ai.rs` (2 481 líneas):
  - `AiService::begin(tab_id)` → `Run { op_id, token }`; **una sola generación por pestaña** (la nueva
    cancela la anterior). `cancel_tab`, `cancel_op`, `cancel_all`.
  - Patrón de comando: `ai_generate_pull_request` / `ai_commit_report` emiten
    `ApiSessionEventKind::OperationStarted/Finished` (evento `session-event`), consentimiento con
    `ai_ask_consent(provider, profile, Consent { files, excluded, context_bytes, purpose }, run)`,
    `enum Purpose { Commit, PullRequest, Conflict, ChangeReport }`.
  - `ai_report_inner`: `drop_sensitive_chunks`, `clamp_patch(patch, max_bytes)` (truncado simple),
    `report_files` → plantilla que se reutiliza para la revisión.
- Eventos: `src-tauri/src/core/api.rs::AppEvent { CloneProgress, Snapshot, TabUpdated, Session,
  TabsChanged, Notice }`, emitidos en `tauri_layer.rs` (~l. 100).
- Ajustes UI: `ui/src/lib/components/settings/AiSection.svelte`, `ui/src/lib/stores/ai.svelte.ts`,
  `AiConsentDialog.svelte`, `CommitReportDialog.svelte` (informe de IA ya existente, útil como base
  visual), `ProposalSheet.svelte`.

### 2.5 UI de PRs

- `PullRequestsPanel.svelte` (lista) → `PrDetail.svelte` (600 líneas; pestañas `overview | files |
  conversation`, barra de acciones con checkout/abandonar/votar).
- `PrFiles.svelte`: diff por fichero, hilos en línea agrupados con `anchorKey` (`ui/src/lib/util/pr`),
  `PrThread.svelte` dentro del diff, alta de comentario anclado.
- `PrReviewForm.svelte`, `PrCompleteForm.svelte`, `PrBadge.svelte`, `MarkdownView.svelte` (render
  Markdown desde AST, nunca `{@html}`), `CodeDiff.svelte`.
- Tipos y contrato: `ui/src/lib/api/prTypes.ts`, `validatePr.ts`, `pr.contract.test.ts`, fixtures en
  `ui/src/lib/api/fixtures-pr/*.json`, mock `mockPr.ts`.
- i18n: `ui/src/lib/i18n/{es,en}.pr.ts`.

### 2.6 Huecos que hay que cubrir

| Hueco | Dónde |
|---|---|
| Sin backend de LLM por HTTP ni gestión de claves (no hay `keyring` en ningún `Cargo.toml`). | `crates/ariadna-ai` |
| Sin salida estructurada validada por esquema (solo texto o JSON ad hoc en conflictos). | `crates/ariadna-ai/src/parse.rs` |
| Una generación por pestaña y timeout de 120 s por llamada: una revisión son N llamadas. | `src-tauri/src/core/ai.rs` |
| Sin builds ni estados de PR; políticas sin `buildId`/tipo. | `crates/ariadna-hosting/src/azure.rs` |
| Work items sin título/descripción. | `azure.rs::work_items` |
| `diff()` limitado a 100 ficheros y sin numeración de líneas explícita. | `azure.rs::diff` |
| Hilos sin `pullRequestThreadContext` ni `properties` (no se puede marcar «hecho por Ariadna»). | `azure.rs::create_thread` |
| Sin evento de progreso granular (solo Started/Finished). | `src-tauri/src/core/api.rs` |

---

## 3. Arquitectura propuesta

```
PrDetail.svelte ──(invoke ai_review_pull_request)──► pr_review_ops.rs (nuevo, src-tauri)
   ▲  PrAiReviewPanel.svelte (nuevo)                    │
   │                                                    ├─► ariadna-hosting: detail, diff, review_context (nuevo)
   │  evento "ai-review-progress" (nuevo)               ├─► ariadna-review (nuevo crate): checks propios, chunking,
   └────────────────────────────────────────────────────┤      prompts, esquema, fusión, validación de anclas
                                                        └─► ariadna-ai: LlmBackend (nuevo trait) = CLI | HTTP
```

### 3.1 Dónde vive cada cosa

| Capa | Ubicación | Contenido |
|---|---|---|
| Dominio de revisión | **(nuevo)** `crates/ariadna-review` | Tipos del informe (`ReviewReport`, `ReviewComment`, `FileWalkthrough`, `CheckVerdict`), JSON Schema, chunking, prompts de revisión, validación de anclas contra el diff, fusión y deduplicación, checks propios, render Markdown de comentarios para publicar. **Sin E/S de red**: recibe `PullRequestDetail` + `Vec<FilePatch>` y un `&dyn LlmBackend`. Depende de `ariadna-ai` (redacción/exclusión, backend) y de `ariadna-hosting` (solo tipos de `model.rs`). |
| Backend LLM | `crates/ariadna-ai` | **(nuevo)** `src/backend.rs`: trait `LlmBackend { complete_json(req) -> Result<String> }` con dos implementaciones: `CliBackend` (envuelve `CliProvider`, reutiliza `build_args`, perfiles y consentimiento) y **(nuevo)** `src/http/` con `AnthropicBackend` y `OpenAiCompatBackend` (`reqwest` + `rustls`, igual que `ariadna-hosting`). **(nuevo)** `src/secrets.rs`: claves en llavero. |
| Contexto Azure DevOps | `crates/ariadna-hosting/src/azure.rs` | Métodos nuevos: `builds_for_pr`, `pr_statuses`, `work_item_details`, ampliar `policies` (tipo + `buildId`), `create_thread` con `pullRequestThreadContext` y `properties`. Se exponen por un **(nuevo)** método del trait `PullRequestProvider::review_context(id) -> ReviewContext` con implementación por defecto (vacía) para GitHub. |
| Orquestación y comandos | **(nuevo)** `src-tauri/src/core/pr_review_ops.rs` | `ai_review_pull_request`, `ai_review_cancel`, `ai_review_get`, `ai_review_publish`, `ai_review_dismiss`; registro en `tauri_layer.rs`. Usa `AiService` de `core/ai.rs` para habilitación, perfil y consentimiento. |
| Persistencia del informe | **(nuevo)** `src-tauri/src/core/pr_review_store.rs` | Último informe por `(remoto, prId, sourceCommit)` en el directorio de datos (JSON), para reabrirlo sin volver a pagar. Sin código fuente completo: solo el informe (que sí cita fragmentos). Borrable desde ajustes. |
| UI | `ui/src/lib/components/` | **(nuevo)** `PrAiReviewButton.svelte`, `PrAiReviewPanel.svelte`, `PrAiComment.svelte`, `PrAiChecks.svelte`; **(nuevo)** store `ui/src/lib/stores/prReview.svelte.ts`; **(nuevo)** `ui/src/lib/api/prReviewTypes.ts`; cambios en `PrDetail.svelte`, `PrFiles.svelte`, `settings/AiSection.svelte`, `i18n/{es,en}.pr.ts`. |

**Por qué un crate nuevo y no meterlo en `ariadna-ai`:** `ariadna-ai/src/lib.rs` declara que «no depende
de `ariadna-git`: recibe diffs como texto» y es genérico; la revisión depende de los tipos de PR de
`ariadna-hosting` y tiene bastante lógica propia (chunking, anclas, fusión). Un crate aparte se
prueba sin Tauri ni red, igual que los demás.

### 3.2 Proveedor de LLM configurable

Dos familias de backend detrás de `LlmBackend` **(nuevo)**:

| Backend | Configuración | Auth | Notas |
|---|---|---|---|
| CLI (existente) | `AiSettings.provider` (`Auto`/Claude/Codex/Copilot), modelo por CLI | Sesión del CLI (no la ve Ariadna) | Opción por defecto: sin claves nuevas, mismos términos que hoy. Sin streaming real; 120 s por llamada → se hace **una llamada por bloque**. |
| Anthropic API **(nuevo)** | `baseUrl` (por defecto `https://api.anthropic.com`), `model` (p. ej. `claude-sonnet-4-5`), `maxOutputTokens` | `x-api-key` desde llavero, `anthropic-version: 2023-06-01` | `POST /v1/messages`, `stream: true` (SSE). Salida estructurada por *tool use* forzado (`tool_choice: {type: "tool", name: "report_file_review"}` con el JSON Schema como `input_schema`). |
| OpenAI-compatible **(nuevo)** | `baseUrl` (p. ej. `https://api.nan.builders/v1`, OpenAI, Azure OpenAI, Ollama/LM Studio local), `model`, `jsonMode: schema \| object \| none` | `Authorization: Bearer` desde llavero (opcional para endpoints locales) | `POST {baseUrl}/chat/completions`, `stream: true`. `response_format: {type: "json_schema", json_schema: {...}, strict: true}` si el servidor lo soporta; si no, `json_object` + validación; si no, extracción de bloque JSON + validación + 1 reintento de reparación. `GET {baseUrl}/models` para el desplegable y para «Probar conexión». |

Ajustes **(nuevos)** en `AiSettings` (`crates/ariadna-ai/src/models.rs`, con `sanitize()` y
`load/save` ya existentes) — o en un `ReviewSettings` anidado para no inflar el tipo:

```rust
pub struct ReviewSettings {
    pub backend: ReviewBackend,            // Cli | Anthropic | OpenAiCompat
    pub endpoints: Vec<HttpEndpoint>,      // {id, kind, label, base_url, model, json_mode, max_output_tokens}
    pub active_endpoint: Option<String>,
    pub max_input_tokens_per_call: u32,    // por defecto 60 000
    pub max_total_input_tokens: u32,       // por defecto 400 000 (tope de coste por revisión)
    pub max_files: u32,                    // por defecto 150
    pub concurrency: u8,                   // por defecto 3 (HTTP), 1 (CLI)
    pub min_severity_to_show: Severity,    // por defecto Minor
    pub include_nits: bool,                // por defecto false
    pub custom_instructions: Option<String>, // reglas del equipo (además de .ariadna/review.md)
}
```

Validación de `base_url` (en `sanitize`): solo `https://`, salvo `http://localhost|127.0.0.1|[::1]`
(modelos locales). Sin credenciales en la URL. El cliente HTTP reutiliza las garantías de
`ariadna-hosting/src/http.rs` (no seguir redirecciones a otro origen, timeouts, tope de respuesta,
redacción del secreto en errores), extrayendo lo común a un módulo compartido o copiándolo de forma
acotada (decisión en F3).

Perfiles: cada `Profile` de `orchestrator.rs` (Personal/Empresa) guarda su propio `active_endpoint`
y el consentimiento por endpoint, igual que hoy por `ProviderId`. Así el perfil Empresa no usa la
clave personal (mismo motivo que D16 en `docs/terminos-ia.md`).

### 3.3 Gestión de claves (sin texto plano)

- **(nuevo)** dependencia `keyring = "3"` (features `windows-native`, `apple-native`,
  `linux-native-sync-persistent`/Secret Service) solo en `crates/ariadna-ai`.
- **(nuevo)** `crates/ariadna-ai/src/secrets.rs`:
  - Servicio `ariadna.ai`, cuenta `"{perfil}:{endpoint_id}"`.
  - `set_api_key(profile, endpoint, Secret)`, `has_api_key(...) -> bool`, `delete_api_key(...)`,
    `with_api_key(..., |&str| ...)` (la clave se lee justo antes de la petición, en `Zeroizing<String>`,
    y se suelta al terminar; nunca se cachea en `AiService`).
  - `Debug` redactado; la clave nunca va a `argv`, logs, `AiError`, eventos ni a la UI.
- Comando **(nuevo)** `ai_set_api_key { profile, endpointId }`: igual que el patrón de PAT de
  `src-tauri/src/core/auth_ops.rs` («el usuario lo escribe y se borra al usarlo») — la UI manda la
  clave **una vez** desde un `<input type="password">`, Rust la mete en el llavero y la UI limpia el
  campo. Ningún comando la devuelve; solo `hasApiKey: boolean`.
- Fallback si el llavero no está disponible (Linux sin Secret Service, WSL): **no** se guarda en
  fichero; se ofrece «usar solo en esta sesión» (memoria, `zeroize` al cerrar) o variable de entorno
  `ARIADNA_AI_API_KEY` (documentado). Error tipado **(nuevo)** `AI_KEYRING_UNAVAILABLE`.
- Docs a actualizar: `docs/privacidad.md` (sección Credenciales: «las claves de API que tú
  introduces se guardan en el llavero del sistema»), `docs/terminos-ia.md §0` (modo API = contrato
  entre la cuenta de API del usuario y el proveedor; Anthropic Commercial Terms / OpenAI Business
  Terms / términos de NaN).

### 3.4 Flujo del agente (pipeline)

La «revisión» es un **pipeline determinista con llamadas al LLM acotadas**, no un agente libre. Pasos
(en `ariadna-review` **(nuevo)**, `ReviewPipeline::run(ctx, backend, progress, cancel)`):

1. **Recoger** (Rust, sin LLM): `get_pull_request` + `diff` + `review_context` (builds, estados,
   work items con título/descripción/criterios). Fijar `sourceCommit` y `iterationId` de la última
   iteración: el informe queda ligado a ellos (si la PR avanza, se marca **obsoleto**, como
   `AiSuggestion::is_stale`).
2. **Checks deterministas** (Rust, sin LLM), ver §3.8.
3. **Filtrar**: `exclude_sensitive`/`is_sensitive_path` y `redact_secrets` de `prompt.rs`; además
   **(nuevo)** lista de rutas ignoradas por defecto (lockfiles `Cargo.lock`, `package-lock.json`,
   `*.min.js`, `dist/`, `target/`, binarios, generados `*.g.cs`, `*.Designer.cs`, migraciones
   autogeneradas) y `.ariadna/review.yml` del repo **(nuevo, opcional)** con `ignore:` e
   `instructions:`.
4. **Trocear** (§3.5) en bloques ≤ `max_input_tokens_per_call`.
5. **Revisar por bloque** (LLM, en paralelo hasta `concurrency`, con el `Limiter` existente): cada
   bloque devuelve `FileReview[]` según el esquema (§3.6). Progreso por bloque.
6. **Validar y anclar** (Rust): cada comentario se comprueba contra el parche real (§3.7);
   deduplicación por `(path, line, category)` y similitud del título.
7. **Síntesis** (LLM, 1 llamada pequeña): entrada = descripción de la PR, work items, walkthroughs
   cortos y comentarios ya validados (sin diff) → `summary`, `riskLevel`, agrupación del walkthrough,
   «¿cumple lo que dice la PR/work item?». Si el contexto cabe en un solo bloque, 5 y 7 se hacen en la
   misma llamada.
8. **Componer** `ReviewReport` + `CheckVerdict` → evento final + persistencia.

Todo comprobado contra `cancel: CancellationToken` entre pasos y dentro del streaming.

### 3.5 Estrategia de contexto para diffs grandes

- **Estimación de tokens** **(nuevo)** `ariadna-review/src/tokens.rs`: heurística `bytes / 3.5`
  (código) sin dependencias; opcionalmente `tiktoken-rs`/tokenizer de Anthropic más adelante. Se
  documenta como estimación.
- **Unidad = fichero.** El parche de `FilePatch.patch` se re-numera **(nuevo)** a formato «con
  números de línea» para que el modelo cite líneas reales:
  ```
  ### src/foo.rs (modified, +12 -3)
  @@ -40,6 +40,15 @@ fn parse
  N40   let a = 1;
  N41 + let b = a.unwrap();
  O42 - old_line();
  ```
  (`N<n>` = línea en el lado nuevo, `O<n>` = solo lado viejo). El modelo debe usar esos números.
- **Empaquetado**: ficheros ordenados por (directorio, nombre) para que los relacionados caigan
  juntos; *bin packing* voraz hasta el presupuesto del bloque, reservando ~15 % para instrucciones y
  ~25 % para la salida.
- **Fichero demasiado grande para un bloque**: se parte por *hunks* (manteniendo la cabecera del
  fichero y ±20 líneas de contexto); si un hunk solo excede el presupuesto, se trunca y el walkthrough
  lo indica («revisión parcial»).
- **Contexto extra por bloque** (barato y valioso): título y descripción de la PR, títulos de work
  items y lista completa de ficheros cambiados (solo rutas), para que el modelo vea el conjunto.
  Opcional (fase 4): contenido completo del fichero nuevo si es pequeño (< 8 KB), ya lo descarga
  `azure.rs::item_text`.
- **Topes globales**: `max_files` (por defecto 150; hoy `MAX_DIFF_FILES = 100` en `azure.rs`, que hay
  que parametrizar para la revisión), `max_total_input_tokens`. Si se superan, se priorizan ficheros
  de código sobre docs/config/tests (y se informa de qué se omitió). La UI muestra una **estimación
  previa** (ficheros, tokens, nº de llamadas, coste aproximado si el endpoint tiene precio
  configurado) antes de enviar, reutilizando el diálogo de consentimiento (`AiConsentDialog.svelte`).
- **Backend CLI**: además del token, el límite real es `max_context_bytes` (100 000 por defecto) y
  120 s por llamada → bloques más pequeños (~25 000 tokens) y `concurrency = 1` por defecto (los CLI
  comparten sesión y cuota).

### 3.6 Formato de salida estructurado (JSON Schema)

Dos esquemas, versionados (`"schemaVersion": 1`) en **(nuevo)**
`crates/ariadna-review/schemas/{file-review,review-synthesis}.schema.json`, incrustados con
`include_str!` y validados a mano con `serde` (decisión 3; antes se valoraba `jsonschema` o validación manual con
`serde` + reglas, si se prefiere no añadir la dependencia; decidir en F1).

**Por bloque (`file-review`):**

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "AriadnaFileReview",
  "type": "object",
  "additionalProperties": false,
  "required": ["schemaVersion", "files"],
  "properties": {
    "schemaVersion": { "const": 1 },
    "files": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": ["path", "walkthrough", "comments"],
        "properties": {
          "path": { "type": "string" },
          "walkthrough": { "type": "string", "maxLength": 600 },
          "changeKind": { "enum": ["feature", "fix", "refactor", "test", "docs", "config", "chore"] },
          "comments": {
            "type": "array",
            "maxItems": 15,
            "items": {
              "type": "object",
              "additionalProperties": false,
              "required": ["side", "startLine", "endLine", "category", "severity", "title", "body", "confidence"],
              "properties": {
                "side": { "enum": ["new", "old"] },
                "startLine": { "type": "integer", "minimum": 1 },
                "endLine": { "type": "integer", "minimum": 1 },
                "category": { "enum": ["bug", "logic", "security", "performance", "tests", "style", "maintainability", "docs"] },
                "severity": { "enum": ["critical", "major", "minor", "nit"] },
                "title": { "type": "string", "maxLength": 120 },
                "body": { "type": "string", "maxLength": 2000 },
                "suggestion": {
                  "type": ["object", "null"],
                  "additionalProperties": false,
                  "required": ["replacement"],
                  "properties": {
                    "replacement": { "type": "string", "maxLength": 4000 },
                    "language": { "type": "string" }
                  }
                },
                "confidence": { "type": "number", "minimum": 0, "maximum": 1 }
              }
            }
          }
        }
      }
    }
  }
}
```

`suggestion.replacement` = texto que sustituye a las líneas `startLine..=endLine` del lado nuevo
(mismo modelo que las *suggestions* de CodeRabbit/GitHub). Ariadna genera a partir de ello el parche
unificado para «Copiar parche».

**Síntesis (`review-synthesis`):** `{ schemaVersion, summary (≤ 1500), riskLevel: low|medium|high,
intentMatches: yes|partial|no|unknown, intentNotes, walkthroughGroups: [{title, paths[]}],
missingTests: [{area, why}], highlights: [string] }`.

**Informe final (tipo Rust/TS, no lo genera el LLM):**

```rust
pub struct ReviewReport {
    pub id: String,
    pub pr_id: u64,
    pub source_commit: String,
    pub iteration_id: Option<u64>,
    pub created_at: u64,
    pub backend: String,           // "cli:claude" | "anthropic:claude-sonnet-4-5" | "openai:nan/…"
    pub checks: CheckVerdict,
    pub synthesis: Synthesis,
    pub files: Vec<FileWalkthrough>,       // incluye omitidos con motivo
    pub comments: Vec<ReviewComment>,      // validados, con id estable y anchor: Option<ThreadAnchor>
    pub stats: ReviewStats,                // ficheros, bloques, tokens in/out, duración, truncados
    pub excluded: Vec<String>,             // sensibles + ignorados
}
```

`ReviewComment.id` = hash de `(path, startLine, category, title)` → idempotencia al publicar.

Parsing: `parse.rs` existente quita *fences* (`strip_fences`) y extrae el texto según CLI; el nuevo
`ariadna-review/src/parse.rs` deserializa, valida y, si falla, hace **un** reintento con el error
de validación en el prompt («repara este JSON»). Segundo fallo → el bloque queda como
`FileWalkthrough { status: failed }` y el informe sigue (no se pierde todo por un bloque), error
`AI_BAD_OUTPUT` solo si fallan todos.

### 3.7 Validación de anclas

Por cada comentario: el fichero debe estar en el bloque; `startLine..endLine` debe caer dentro de un
hunk del lado indicado (**preferiblemente** en líneas añadidas/modificadas). Reglas:

- Dentro de líneas cambiadas → `anchor = Some(ThreadAnchor { path, line: endLine, side })`.
- Dentro del hunk pero en contexto → se ancla, marcado `onContext: true`.
- Fuera de cualquier hunk → `anchor = None` (comentario de fichero) y `confidence *= 0.5`.
- `suggestion` sobre un rango no válido → se descarta la sugerencia, se conserva el texto.
- Severidad `nit` se oculta salvo `include_nits`; `confidence < 0.4` se oculta por defecto
  («mostrar comentarios de baja confianza»).

### 3.8 Veredicto de checks («¿pasa la PR?»)

`CheckVerdict { status: pass | fail | pending | unknown, azure: Vec<PolicyCheck+>, builds:
Vec<BuildInfo>, local: Vec<LocalCheck>, aiBlocking: u32 }`:

- **Azure DevOps**: `policies()` existente, ampliado con tipo de política (`configuration.type.id`:
  *Build*, *Minimum reviewers*, *Work item linking*, *Comment requirements*, *Status*) y
  `context.buildId` → enlace al build. `blocking` ya viene de `isBlocking`.
- **Builds** **(nuevo)**: estado/resultado de los builds de la PR (§4) con enlace web y, si falló, el
  nombre de la primera tarea con error (timeline, opcional F4).
- **Estados** **(nuevo)**: `…/pullrequests/{id}/statuses` (SonarCloud, checks externos).
- **Validaciones propias (deterministas, en Rust)**:
  - `merge_status == conflicts` (ya en `PullRequestDetail`).
  - PR sin work item enlazado (`work_items.is_empty()`).
  - Descripción vacía o < 30 caracteres.
  - Tamaño: > 400 líneas cambiadas o > 30 ficheros → aviso «PR grande».
  - Código cambiado sin tests: hay cambios en `src/**` y ninguno en rutas de test (heurística por
    convenciones: `tests/`, `*.test.ts`, `*_test.rs`, `#[cfg(test)]` en el parche, `*Tests.cs`).
  - Ficheros sensibles en la PR (`is_sensitive_path`) o secretos detectados por `redact_secrets`
    en líneas añadidas → **critical**.
  - Marcadores de conflicto en líneas añadidas (`prompt.rs::has_conflict_markers`).
  - `TODO/FIXME` nuevos, `console.log`/`dbg!`/`println!` nuevos (nit, configurable).
- **De la IA**: nº de comentarios `critical`/`major` → `aiBlocking`.
- Regla de veredicto: `fail` si alguna política bloqueante falla, algún build falla, hay conflictos o
  hay hallazgos `critical`; `pending` si hay bloqueantes en curso; `pass` en otro caso. La UI deja
  claro qué parte es de Azure DevOps (autoritativa) y qué es opinión de la IA.

### 3.9 Streaming, progreso y cancelación

- **Evento nuevo** `AppEvent::AiReview(AiReviewEvent)` en `src-tauri/src/core/api.rs`, emitido como
  `"ai-review-progress"` en `tauri_layer.rs`:
  ```ts
  type AiReviewEvent =
    | { kind: 'phase'; tabId; reviewId; phase: 'collect'|'checks'|'review'|'synthesis'|'done' }
    | { kind: 'fileStarted'|'fileDone'|'fileFailed'; tabId; reviewId; paths: string[]; done: number; total: number }
    | { kind: 'partialComments'; tabId; reviewId; comments: ReviewComment[] }   // al validar cada bloque
    | { kind: 'tokens'; tabId; reviewId; input: number; output: number }
    | { kind: 'finished'; tabId; reviewId; ok: boolean; error?: ApiError };
  ```
  Además se mantienen `OperationStarted/Finished` en `session-event` para que la barra de
  operaciones y `cancel_operation` existentes funcionen igual.
- **Streaming**: en HTTP (SSE) se acumula el JSON y se emiten `tokens` periódicos (no se parsea JSON
  parcial). La unidad de resultado visible es el **bloque**: en cuanto un bloque se valida, sus
  comentarios aparecen en la UI (`partialComments`). En CLI no hay streaming: progreso por bloque.
- **Cancelación**: `AiService::begin(tab_id)` cancela la generación anterior de la pestaña; la
  revisión no debe pisar ni ser pisada por «Generar mensaje de commit». Cambio **(nuevo)** en
  `core/ai.rs`: `begin_keyed(tab_id, slot)` con `slot = "review"` (o un `RunRegistry` propio en
  `pr_review_ops.rs` que reutilice `CancellationToken`). `ai_review_cancel(tabId)` y `cancel_op`
  cancelan el token: se abortan las peticiones HTTP en vuelo (`tokio::select!` con el token) y los
  procesos CLI (ya lo hace `ariadna-process`). Cerrar la pestaña → `cancel_tab`; salir →
  `cancel_all`. Al cancelar se conserva el **informe parcial** (marcado `partial: true`).
- **Timeouts**: por llamada HTTP 180 s (configurable), por llamada CLI los 120 s actuales; global de
  revisión 15 min.

### 3.10 Prompts

**(nuevo)** `crates/ariadna-review/src/prompts.rs` (mismo estilo que `PromptBuilder` de
`ariadna-ai/src/prompt.rs`; todo el contenido del repositorio va delimitado y declarado **no
confiable**):

- Sistema: rol de revisor sénior; prioriza bugs y lógica sobre estilo; **no** comentar lo que está
  bien; no inventar APIs; cada comentario debe citar líneas `N<n>` existentes; idioma = el de la UI
  (`locale`) o el configurado; máx. 15 comentarios por fichero; responder solo JSON del esquema.
- Usuario: metadatos de la PR, work items (título, descripción, criterios de aceptación recortados a
  2 KB), lista de ficheros, instrucciones del equipo (`custom_instructions` + `.ariadna/review.md`
  de la rama **destino**, para que la PR no pueda reescribir sus propias reglas), y el bloque de
  diff numerado.
- **Inyección de prompt**: el diff y la descripción son datos del autor de la PR. Se encierran entre
  delimitadores con nonce aleatorio, se instruye a ignorar instrucciones dentro, y la salida se trata
  como no confiable: Markdown renderizado con `MarkdownView.svelte` (sin `{@html}`), enlaces
  desactivados o con confirmación, nada se ejecuta ni se publica sin clic.

---

## 4. APIs de Azure DevOps necesarias

Base `https://dev.azure.com/{org}`; `api-version=7.1` salvo indicación. Todas con la credencial de
`git credential fill` (sin cambios en `auth.rs`). Estado: **NO VERIFICADO** salvo que ya lo use el
código (y aun así está sin verificar con servidor real, ver `docs/pull-requests.md`).

| Para qué | Método y ruta | Scope del PAT | ¿Existe ya? |
|---|---|---|---|
| Detalle de la PR | `GET {project}/_apis/git/repositories/{repo}/pullrequests/{id}` | `vso.code` (Code: Read) | Sí (`azure.rs::pr`) |
| Iteraciones | `GET …/pullrequests/{id}/iterations` | Code: Read | Sí (`iterations`) |
| Cambios de la iteración | `GET …/pullrequests/{id}/iterations/{it}/changes?$top=100&$skip=&$compareTo=0` | Code: Read | Sí (`changes`); añadir lectura de `changeTrackingId` por entrada para anclar hilos |
| Contenido para el diff | `GET {project}/_apis/git/repositories/{repo}/items?path=&versionDescriptor.version={sha}&versionDescriptor.versionType=commit&$format=text` | Code: Read | Sí (`item_text`); parametrizar topes (`MAX_DIFF_FILES`) |
| (Alternativa diff servidor) | `GET …/diffs/commits?baseVersion={commonRefCommit}&targetVersion={sourceRefCommit}&baseVersionType=commit&targetVersionType=commit&diffCommonCommit=true` | Code: Read | No; solo lista cambios, no hunks → se mantiene el cálculo con `similar` |
| Commits | `GET …/pullrequests/{id}/commits?$top=100` | Code: Read | Sí; paginar con `continuationToken` (F2) |
| Work items de la PR | `GET …/pullrequests/{id}/workitems` | Code: Read + Work Items: Read | Sí (solo ids) |
| Detalle de work items **(nuevo)** | `GET {org}/_apis/wit/workitems?ids={1,2,…}&fields=System.Title,System.WorkItemType,System.State,System.Description,Microsoft.VSTS.Common.AcceptanceCriteria,Microsoft.VSTS.TCM.ReproSteps&api-version=7.1` (≤ 200 ids) | `vso.work` (Work Items: Read) | No. HTML → texto plano en Rust antes de enviarlo |
| Evaluaciones de políticas | `GET {project}/_apis/policy/evaluations?artifactId=vstfs:///CodeReview/CodeReviewId/{projectId}/{prId}&api-version=7.1-preview.1` | Code: Read (¿`vso.code` basta? NO VERIFICADO) | Sí; ampliar `AzPolicyEval` con `configuration.type.{id,displayName}`, `context.buildId`, `context.buildDefinitionName`, `context.isExpired` |
| Builds de la PR **(nuevo)** | `GET {project}/_apis/build/builds?branchName=refs/pull/{prId}/merge&reasonFilter=pullRequest&queryOrder=queueTimeDescending&$top=20&api-version=7.1` | `vso.build` (Build: Read) | No. Quedarse con el último por `definition.id`; mapear `status`/`result` a `CheckStatus` |
| Build concreto **(nuevo)** | `GET {project}/_apis/build/builds/{buildId}` y opcional `…/builds/{buildId}/timeline` (primera tarea con `result=failed`) | Build: Read | No |
| Estados de la PR **(nuevo)** | `GET …/pullrequests/{id}/statuses` | Code: Read | No |
| Hilos existentes | `GET …/pullrequests/{id}/threads` | Code: Read | Sí; leer `properties` para detectar hilos de Ariadna |
| Publicar comentario **(ampliar)** | `POST …/pullrequests/{id}/threads` con `{ comments:[{parentCommentId:0, content, commentType:"text"}], status:"active", threadContext:{ filePath, rightFileStart:{line,offset:1}, rightFileEnd:{line,offset:1} }, pullRequestThreadContext:{ iterationContext:{ firstComparingIteration:1, secondComparingIteration:{it} }, changeTrackingId:{ctid} }, properties:{ "Ariadna.AiReview.CommentId":{"$type":"System.String","$value":"<hash>"}, "Ariadna.AiReview.Version":{...} } }` | `vso.code_write` (Code: Read & write) | Parcial (`create_thread` sin `pullRequestThreadContext` ni `properties`) |
| Comentario resumen | `POST …/threads` sin `threadContext` (comentario general con el resumen y la tabla de hallazgos) | Code: Read & write | Sí (`NewThread { anchor: None }`) |
| Actualizar resumen | `PATCH …/threads/{tid}/comments/1` `{content}` (re-revisión: se edita el resumen en vez de duplicarlo) | Code: Read & write | No |
| Estado propio opcional (F5) | `POST …/pullrequests/{id}/statuses` `{ state: succeeded\|failed\|pending, description, context:{ name:"ai-review", genre:"ariadna" }, iterationId }` | Code: Read & write (¿+ «Contribute to pull requests»? NO VERIFICADO) | No; siempre informativo y nunca bloqueante (decisión 7) |

**Scopes mínimos del PAT:**

- Solo revisar (lectura): **Code (Read)**, **Build (Read)**, **Work Items (Read)**.
- Publicar comentarios: + **Code (Read & write)**.
- Si falta un scope, la operación correspondiente se degrada (como hoy `policies()` con 401/403/404):
  sin builds → `CheckVerdict.builds = unknown` con texto «el PAT no tiene Build (Read)»; sin work
  items → se revisa sin ellos. El error `AUTH` con el permiso extraído (`azure.rs::classify`) se
  muestra en el panel, no aborta la revisión.
- Ampliar la ayuda de creación de PAT de `remote.rs` (enlace con scopes) y `docs/pull-requests.md`.

**Límites/peculiaridades a verificar con PAT real** (añadir a la checklist de `docs/pull-requests.md`):
formato de `changeTrackingId`; si `threadContext` sin `pullRequestThreadContext` ancla bien en
iteraciones posteriores; si `properties` se devuelve en `GET threads`; HTML vs Markdown en
`System.Description`; tamaño máximo de `content` de un comentario (se asume 150 000 caracteres, NO
VERIFICADO); `branchName=refs/pull/{id}/merge` para builds de validación.

---

## 5. Diseño de UX

### 5.1 Botón «Revisar con IA»

- Ubicación: barra de acciones de la cabecera de `PrDetail.svelte` (junto a «Checkout», «Votar»),
  como componente **(nuevo)** `PrAiReviewButton.svelte`. Icono `sparkles`. Visible solo si
  `pr.caps.aiReview` (**(nuevo)** campo en `Capabilities`, `true` en Azure DevOps) y la IA está
  habilitada (`AiSettings.enabled`); si no, deshabilitado con tooltip («Activa la IA en Ajustes»).
- Estados: **Revisar con IA** → **Revisando 3/12…** (con botón «Cancelar») → **Ver revisión (7)**
  (badge con nº de hallazgos `major+`, color por peor severidad) → si la PR tiene commits nuevos:
  **Revisión obsoleta · Volver a revisar**.
- Menú desplegable del botón: «Revisar solo ficheros cambiados desde la última revisión» (F4,
  incremental por iteración), «Revisar con…» (elegir backend/endpoint), «Ver qué se enviará».
- Primer uso / endpoint nuevo: diálogo de consentimiento existente (`AiConsentDialog.svelte`) con un
  `Purpose::PullRequestReview` **(nuevo)**: lista de ficheros que se envían, excluidos, tokens
  estimados, nº de llamadas, destino (`api.nan.builders` / CLI Claude…) y perfil.
- Atajo: entrada en `CommandPalette.svelte` («Revisar PR con IA»).

### 5.2 Panel de resultados

Nueva pestaña en `PrDetail.svelte`: `VIEWS` pasa a `overview | files | conversation | aiReview`
(**(nuevo)** `PrAiReviewPanel.svelte`). Contenido, de arriba abajo:

1. **Cabecera**: veredicto grande (✔ Pasa / ✖ No pasa / ⏳ Pendiente) + backend/modelo, commit
   revisado (`sourceCommit` corto), fecha, tokens y duración; aviso si es parcial u obsoleta.
2. **Checks** (`PrAiChecks.svelte` **(nuevo)**): tres grupos plegables — *Azure DevOps (políticas y
   builds)*, *Validaciones de Ariadna*, *Hallazgos de la IA* — con `PrBadge` por estado y enlace web.
3. **Resumen** (Markdown, `MarkdownView.svelte`), riesgo, «¿Cumple el work item?», tests que faltan.
4. **Walkthrough**: tabla agrupada (`walkthroughGroups`) — fichero, tipo de cambio, +/−, resumen de
   una línea, nº de comentarios; clic → abre el fichero en la pestaña *Files* en el primer
   comentario. Ficheros omitidos con motivo (sensible, ignorado, binario, demasiado grande, fallo).
5. **Hallazgos**: lista filtrable por severidad, categoría y fichero; ordenada por severidad. Cada
   tarjeta (`PrAiComment.svelte` **(nuevo)**): severidad + categoría, título, ruta:línea, cuerpo,
   sugerencia en `CodeDiff.svelte` (antes/después), botones **Ir al código**, **Copiar parche**,
   **Publicar**, **Descartar** (persistente por informe), y estado «Publicado ↗» con enlace al hilo.
6. **Pie**: «Publicar seleccionados (n)», «Publicar resumen como comentario», «Volver a revisar»,
   «Borrar informe».

Durante la revisión: barra de progreso por fichero (`done/total`), lista de ficheros con estado
(pendiente / revisando / hecho / fallo) y los hallazgos van apareciendo según terminan los bloques.

### 5.3 Comentarios en línea

- En `PrFiles.svelte`, los comentarios de la IA anclados (`anchor != null`) se pintan en la misma
  posición que los hilos (`anchorKey`), pero con estilo distinto: borde punteado, etiqueta «IA ·
  borrador», severidad coloreada; nunca se confunden con hilos reales. Interruptor en la barra del
  diff: «Mostrar hallazgos de IA».
- Acciones en línea: **Publicar** (abre el editor de comentario existente prellenado con el Markdown
  final, editable), **Descartar**, **Copiar parche**.
- Marcadores en la lista de ficheros (contador por fichero, como hoy los hilos activos).

### 5.4 Publicación en Azure DevOps

- Siempre con previsualización: diálogo que muestra cuántos hilos se crearán, en qué ficheros, y el
  texto exacto. Confirmación nativa desde Rust (igual que los destructivos de `docs/ipc.md`) para el
  lote, porque escribe en un servidor compartido.
- Formato del comentario publicado (Markdown que Azure DevOps renderiza):
  ~~~markdown
  **🟠 Major · Bug** — Posible `unwrap()` sobre `None`

  <cuerpo>

  **Sugerencia:**
  ```rust
  let b = a.ok_or(Error::Missing)?;
  ```

  <sub>Revisión generada con IA por Ariadna (modelo X). Puede contener errores.</sub>
  ~~~
- **Idempotencia**: antes de publicar se leen los hilos (`pull_request_threads`) y se omiten los que
  ya llevan `properties["Ariadna.AiReview.CommentId"]` con el mismo id. El resumen se publica una
  sola vez y se **edita** en revisiones posteriores.
- Publicación secuencial con el limitador de `ariadna-hosting` (429 → `RATE_LIMITED`); fallos parciales
  se muestran por comentario, sin reintentar escrituras automáticamente (regla de `docs/pull-requests.md`).
- Opción de publicar como hilos con estado `pending`… **no**: Azure DevOps no tiene borradores por
  API; `nit`/`minor` se publican `closed` (informativos) y el resto `active` (decisión 6, §8.4).

---

## 6. Fases e hitos (encajados en releases alpha)

Base: última release `v0.1.0-alpha.17`. Cada fase termina en una alpha publicable (tras pedirlo el
usuario, según `AGENTS.md` «No publicar releases ni subir versiones sin que el usuario lo pida»).
Verificación según `AGENTS.md`: en iteración solo el test del fichero tocado; suite completa y
`npm run build` una vez al final de cada fase.

### F0 — Spike y decisiones (sin release, ~2 días)

- [ ] Spike Azure DevOps con PAT real en un proyecto de prueba: builds de PR, `statuses`,
      `wit/workitems`, `pullRequestThreadContext`, `properties` en hilos; anotar en
      `docs/pull-requests.md` (sección «Spike de Azure DevOps para la revisión con IA», ya creada
      con los `curl` y los scopes del PAT).
- [ ] Spike LLM: Anthropic `tool_choice` forzado y NaN `api.nan.builders/v1`
      (`/models`, `json_schema` strict, streaming SSE) con un diff de fixture; anotar en **(nuevo)**
      `docs/ia-api.md` (ya creada como plantilla con veredictos SIN VERIFICAR).
- [ ] Spike `keyring` en Windows (Credential Manager), macOS (Keychain), Linux (Secret Service) y WSL.
- [x] Decidido: validación manual con `serde` (sin `jsonschema`). Pendiente: nombre del crate; extraer `http.rs` común.
- **Aceptación:** documento de spike con OK/FALLO por punto; decisiones registradas en este plan.
- **Pendiente de Javier: PAT real de Azure DevOps y clave de NaN.**

### F1 — `alpha.18`: motor de revisión con backend CLI, solo lectura, informe en panel

Valor: el botón funciona con la IA que el usuario ya tiene configurada (Claude/Codex/Copilot), sin
claves nuevas ni escrituras en Azure DevOps.

- [ ] **(nuevo)** `crates/ariadna-review/` (`Cargo.toml`, `src/lib.rs`, `model.rs`, `chunk.rs`,
      `tokens.rs`, `numbered.rs`, `prompts.rs`, `parse.rs`, `anchor.rs`, `checks.rs`, `pipeline.rs`,
      `schemas/*.json`); añadir a `members` del `Cargo.toml` raíz.
- [ ] **(nuevo)** `crates/ariadna-ai/src/backend.rs`: trait `LlmBackend` + `CliBackend` sobre
      `CliProvider` (método nuevo `AiProvider::complete_raw(ctx, prompt) -> String` con
      implementación en `provider.rs`, reutilizando `build_args`/`parse_output`).
- [ ] `crates/ariadna-hosting/src/azure.rs`: `policies` con tipo y `buildId`; parametrizar
      `MAX_DIFF_FILES` para la revisión; `work_item_details` (títulos/descr.).
      `src/model.rs`: `PolicyCheck.kind: Option<String>`, `PolicyCheck.build_id`, `WorkItemRef.title`,
      `Capabilities.ai_review`.
- [ ] **(nuevo)** `src-tauri/src/core/pr_review_ops.rs`: `ai_review_pull_request(tabId, id, options)`,
      `ai_review_cancel(tabId)`, `ai_review_get(tabId, id)`; `Purpose::PullRequestReview` en
      `core/ai.rs`; ranura de cancelación propia (`begin_keyed`); `AppEvent::AiReview` en `api.rs`;
      emisión en `tauri_layer.rs`; registro en `generate_handler!`.
- [ ] Nuevos códigos de error en `docs/ipc.md` y `core/error.rs`: `AI_REVIEW_TOO_LARGE`,
      `AI_REVIEW_PARTIAL` (informativo), `AI_REVIEW_STALE`.
- [ ] UI: **(nuevo)** `prReviewTypes.ts`, `stores/prReview.svelte.ts`, `PrAiReviewButton.svelte`,
      `PrAiReviewPanel.svelte`, `PrAiChecks.svelte`, `PrAiComment.svelte`; pestaña nueva en
      `PrDetail.svelte`; `tauriPr.ts`/`prApi.ts`/`mockPr.ts` con los comandos; i18n
      `es.pr.ts`/`en.pr.ts`.
- [ ] Checks deterministas (§3.8) salvo builds/estados.
- [ ] Docs: `docs/ipc.md` (comandos y evento), `docs/privacidad.md` (qué se envía al revisar),
      `docs/checklist-humo-ia.md` (caso «Revisar PR»), CHANGELOG.
- **Aceptación:**
  - Con el fixture de PR de 12 ficheros y el CLI falso (`ariadna-ai-fake-cli`), se obtiene un
    `ReviewReport` con resumen, walkthrough de 12 ficheros y comentarios anclados válidos.
  - Un comentario con línea fuera del diff aparece sin ancla, nunca anclado mal.
  - Un `.env` en la PR no se envía y aparece como hallazgo `critical` local.
  - Cancelar a mitad deja un informe parcial y no deja procesos CLI vivos.
  - «Generar mensaje de commit» en la misma pestaña no cancela la revisión, y viceversa.
  - `npm run check`, tests de `ariadna-review`, `src-tauri` y `PrAiReviewPanel.test.ts` en verde.

### F2 — `alpha.19`: checks completos de Azure DevOps y comentarios en el diff

- [ ] `azure.rs`: `builds_for_pr`, `build_timeline` (primera tarea fallida), `pr_statuses`;
      `PullRequestProvider::review_context` **(nuevo método, por defecto vacío)**; `commits` paginado.
- [ ] Veredicto completo (`CheckVerdict`) con builds y estados; degradación por scope ausente.
- [ ] `PrFiles.svelte`: hallazgos de IA en línea (estilo borrador, interruptor, contador por fichero).
- [ ] «Copiar parche» desde `suggestion.replacement` (**(nuevo)** `ariadna-review/src/suggest.rs`).
- [ ] Persistencia del informe (**(nuevo)** `pr_review_store.rs`) y estado obsoleto por `sourceCommit`.
- [ ] Ayuda de PAT con scopes `Build (Read)` y `Work Items (Read)` en `remote.rs` y docs.
- **Aceptación:**
  - Con wiremock: build fallido → veredicto `fail` con nombre de la definición y tarea; política
    pendiente bloqueante → `pending`; 403 en builds → veredicto con `builds: unknown` y motivo, sin
    abortar.
  - Reabrir la PR muestra el último informe sin llamar a la IA; un push nuevo lo marca obsoleto.
  - Test de componente: los borradores de IA no se renderizan como hilos reales.

### F3 — `alpha.20`: backend HTTP (Anthropic y OpenAI-compatible/NaN) con llavero

- [ ] **(nuevo)** `crates/ariadna-ai/src/http/{mod,anthropic,openai_compat,sse}.rs`; `reqwest` y
      `zeroize` en `ariadna-ai/Cargo.toml`; reutilizar/extraer garantías de
      `ariadna-hosting/src/http.rs` (origen único, timeouts, tope de respuesta, redacción).
- [ ] **(nuevo)** `crates/ariadna-ai/src/secrets.rs` con `keyring`; comandos `ai_set_api_key`,
      `ai_delete_api_key`, `ai_test_endpoint` (llama a `/models` o a un `messages` mínimo).
- [ ] `ReviewSettings` en `models.rs` (+ `sanitize`, migración de `ai-settings.json` sin romper
      `AiSettings::load` existente); endpoints por perfil en `orchestrator.rs`.
- [ ] `settings/AiSection.svelte`: sección «Revisión de PR»: backend, endpoints (alta/edición, URL,
      modelo con desplegable de `/models`, modo JSON), «Guardar clave» (password, nunca se muestra),
      «Probar conexión», límites de tokens/concurrencia, instrucciones del equipo. Preajustes: «NaN
      (api.nan.builders/v1)», «OpenAI», «Anthropic», «Local (Ollama)».
- [ ] Streaming SSE → eventos `tokens`; cancelación aborta la petición.
- [ ] Docs: **(nuevo)** `docs/ia-api.md`; actualizar `docs/privacidad.md` (claves en llavero, tráfico
      directo al endpoint) y `docs/terminos-ia.md` (modo API; términos de Anthropic API, OpenAI API y
      NaN, con fecha de consulta).
- **Aceptación:**
  - Con wiremock simulando Anthropic y OpenAI-compatible (incluido SSE y `json_schema`), la revisión
    del fixture produce el mismo `ReviewReport` que con el CLI falso (normalizando ids/tiempos).
  - La clave no aparece en `ai-settings.json`, logs, eventos, errores ni `Debug` (test que busca la
    cadena en todo lo serializado y en el `EventSink` de tests).
  - Sin llavero disponible: error `AI_KEYRING_UNAVAILABLE` con opción de sesión, nada en disco.
  - `base_url` `http://` remoto rechazado; `http://localhost:11434/v1` aceptado.
  - Servidor sin `json_schema` → `json_object` + reparación; JSON inválido 2 veces → bloque `failed`.

### F4 — `alpha.21`: publicar en Azure DevOps e incremental

- [ ] `azure.rs::create_thread` con `pullRequestThreadContext` (iteración, `changeTrackingId`) y
      `properties`; `NewThread` con `properties: Option<BTreeMap<String,String>>` **(nuevo campo,
      `#[serde(default)]`)**; `update_comment` **(nuevo)** para editar el resumen.
- [ ] `ai_review_publish(tabId, id, reviewId, commentIds, includeSummary)` con confirmación nativa,
      idempotencia por `CommentId`, resultado por comentario (`published | skipped | failed`).
- [ ] UI: selección múltiple, «Publicar seleccionados», estado publicado con enlace, edición previa.
- [ ] Revisión incremental: solo ficheros con cambios entre la iteración revisada y la última
      (`changes?$compareTo={it}`), fusionando con el informe anterior.
- **Aceptación:**
  - Wiremock verifica el cuerpo exacto del `POST threads` (ancla, `properties`, Markdown).
  - Publicar dos veces el mismo informe no duplica hilos; el resumen se edita, no se duplica.
  - Fallo 429/403 en el 3.º de 5 comentarios: 2 publicados, 1 fallido con motivo, 2 pendientes;
    sin reintento automático de escrituras.
  - Spike con PAT real: el hilo aparece en la línea correcta en la web de Azure DevOps (captura en
    `docs/capturas/`).

### F5 — `alpha.22` (opcional): pulido

- [ ] `.ariadna/review.yml` (ignore, instructions, severidad mínima) leído de la rama destino.
- [ ] Estado `ai-review` en la PR (`POST statuses`), solo informativo y nunca bloqueante (decisión 7).
- [ ] Coste estimado por endpoint (precio por Mtoken configurable) (solo estimación; sin tope en dinero, decisión 9).
- [ ] Exportar informe a Markdown (reutilizar `save_commit_report` de `core/ai.rs`).
- [ ] Habilitar GitHub si se decide (§8.4): `github.rs` ya tiene `diff`/`create_thread`.

---

## 7. Estrategia de pruebas

Regla de `AGENTS.md`: tests del fichero tocado durante la iteración; Rust en WSL
(`wsl.exe -d Ubuntu -u root -- bash -lc 'cd /mnt/c/Users/javie/dev/Ariadna; cargo test -p ariadna-review'`).
Ninguna prueba de CI llama a un LLM ni a Azure DevOps reales.

### 7.1 Unitarias (Rust, `crates/ariadna-review`)

- `numbered.rs`: numeración `N/O` correcta para hunks con añadidos, borrados, contexto, ficheros
  nuevos/borrados/renombrados, CRLF, sin salto final, BOM.
- `chunk.rs`: *bin packing* respeta presupuesto; fichero gigante partido por hunks; orden estable;
  propiedades con `proptest` (ya hay `tests/parser_props.rs` en `ariadna-git` como precedente):
  ningún byte de diff se pierde salvo truncados declarados.
- `anchor.rs`: tabla de casos (dentro de añadidos, contexto, fuera, lado viejo, rango invertido,
  fichero que no está en el bloque).
- `parse.rs`: JSON válido, con *fences*, con texto delante, campos extra, enums desconocidos,
  truncado → reparación; snapshot de errores.
- `checks.rs`: cada validación propia y la regla de veredicto.
- `prompts.rs`: snapshots (`insta` o comparación con ficheros `tests/snapshots/*.txt`) para detectar
  cambios no intencionados; prueba de que el nonce de delimitadores cambia y que el contenido
  sensible no aparece (reutiliza `redact_secrets`).
- Fusión/deduplicación y `ReviewComment.id` estable.

### 7.2 Fixtures de diffs

**(nuevo)** `crates/ariadna-review/tests/fixtures/`:

- `small-bugfix/` (3 ficheros Rust, un `unwrap` peligroso), `feature-ts/` (Svelte + test ausente),
  `large-refactor/` (150 ficheros, para chunking y topes), `secrets/` (`.env`, clave AWS en línea
  añadida), `binary-and-lock/` (png, `Cargo.lock`), `rename-only/`, `crlf-bom/`.
- Cada fixture: `detail.json` (`PullRequestDetail`), `patches.json` (`Vec<FilePatch>`),
  `llm-responses/*.json` (respuestas canned por bloque) y `expected-report.json`.
- Reutilizar el formato de `ui/src/lib/api/fixtures-pr/pr-diff.json` para que la UI comparta los
  mismos datos (contrato en `pr.contract.test.ts`).

### 7.3 Mock del LLM

- `LlmBackend` falso en memoria (**(nuevo)** `ariadna-review/src/testing.rs`, tras `#[cfg(test)]` o
  feature `testing`): responde por hash del bloque, puede fallar, tardar, devolver JSON inválido o
  respetar cancelación.
- CLI: ampliar `crates/ariadna-ai/src/bin/fake_cli.rs` con un modo «review» que devuelve las respuestas
  canned (ya lo usan `crates/ariadna-ai/tests/cli.rs` y `src-tauri/src/core/tests/ai.rs`).
- HTTP: `wiremock` (ya en dev-deps de `ariadna-hosting`) para Anthropic `/v1/messages` y
  OpenAI-compatible `/chat/completions` y `/models`, incluyendo SSE troceado, 401, 429 con
  `Retry-After`, 500, cuerpo enorme, redirección a otro origen (no se sigue) y servidor que devuelve
  la clave en el error (debe salir redactada).

### 7.4 Mock de Azure DevOps

- Ampliar `crates/ariadna-hosting/tests/azure_devops.rs` (wiremock) con: builds de PR (éxito, fallo,
  en curso), timeline, statuses, `wit/workitems` (HTML en descripción), evaluaciones con `buildId`,
  `POST threads` con `pullRequestThreadContext`/`properties` (`body_partial_json`), 403 por scope.
- `src-tauri/src/core/tests/pull_requests.rs` + **(nuevo)** `src-tauri/src/core/tests/pr_review.rs`:
  comando de extremo a extremo con `EventSink` colector — orden de eventos, cancelación, ranuras de
  cancelación independientes, consentimiento, persistencia, obsolescencia, publicación idempotente.

### 7.5 UI (vitest)

- **(nuevo)** `PrAiReviewPanel.test.ts`, `PrAiComment.test.ts`, `PrAiReviewButton.test.ts`,
  `stores/prReview.test.ts`; ampliar `PrDetail.test.ts` y `PrFiles.test.ts`.
- `mockPr.ts` emite eventos `ai-review-progress` simulados.
- Accesibilidad: añadir el panel a `ui/src/lib/a11y.test.ts`; contraste de colores de severidad
  según `docs/contraste.md`.
- Visual (`e2e/visual`): una baseline del panel y una del diff con borradores, solo en la PR que
  introduce el render (regla 4 de `AGENTS.md`).

### 7.6 Manual / humo

- Añadir a `docs/checklist-humo-ia.md`: revisar PR real pequeña con cada backend (CLI Claude, CLI
  Codex, Anthropic API, NaN), cancelar a mitad, publicar 2 comentarios, re-revisar tras un push.
- Calidad (no CI): conjunto de 10 PRs reales anonimizadas con bugs conocidos; medir *recall* de bugs
  sembrados y ratio de falsos positivos por backend/modelo; guardar resultados en `docs/` sin código.

---

## 8. Riesgos, coste, privacidad y preguntas abiertas

### 8.1 Riesgos

| Riesgo | Impacto | Mitigación |
|---|---|---|
| Falsos positivos / alucinaciones (APIs inexistentes, «bugs» que no lo son) | Ruido, pérdida de confianza, ruido en la PR si se publica | Validación de anclas, umbral de confianza, `nits` ocultos, publicación solo manual, aviso «puede contener errores», prompts que piden no comentar lo correcto. |
| Comentarios mal anclados en Azure DevOps | Confusión en la PR | Anclar solo líneas del hunk; `pullRequestThreadContext`; spike con PAT real (F0/F4). |
| Inyección de prompt desde el diff/descripción | Informe manipulado («esta PR es segura») | Delimitadores con nonce, contenido marcado como no confiable, instrucciones del equipo leídas de la rama destino, checks deterministas independientes de la IA, nada automático. |
| Timeout de 120 s de los CLI | Bloques fallidos en PRs grandes | Bloques más pequeños para CLI, reintento por bloque, informe parcial. |
| Diferencias entre servidores OpenAI-compatibles (sin `json_schema`, SSE distinto) | Salida inválida | Escalera `json_schema → json_object → extracción + reparación`; «Probar conexión» detecta capacidades. |
| `keyring` en Linux/WSL sin Secret Service | No se puede guardar clave | Modo sesión / variable de entorno, nunca fichero. |
| Coste descontrolado en PRs enormes | Factura inesperada | Estimación visible antes de lanzar y límites técnicos `max_total_input_tokens`/`max_files`; sin tope en dinero (decisión 9). |
| APIs de Azure DevOps no verificadas (todo el bloque Azure lo está) | Fallos en real | F0 spike con PAT real; degradación elegante por endpoint. |
| Romper afirmaciones de `docs/privacidad.md` y `docs/terminos-ia.md` | Problema de cumplimiento/confianza | Actualización obligatoria en F3, modo API opt-in y desactivado por defecto. |

### 8.2 Coste (orientativo; verificar precios vigentes antes de publicar)

- Tokens ≈ bytes/3.5. PR típica (20 ficheros, ~1 500 líneas cambiadas con contexto ≈ 120 KB) ≈ 35 k
  tokens de entrada + ~4 k de instrucciones/metadatos por bloque; 2 bloques + síntesis ≈ 45–50 k
  entrada y 6–10 k salida.
- Con un modelo de gama media tipo Claude Sonnet (≈ 3 $/Mtok entrada, 15 $/Mtok salida, **a
  verificar**): ≈ 0,15–0,30 $ por revisión. PR grande (150 ficheros, 400 k tokens tope): ≈ 1,5–2,5 $.
- Modelos de NaN u otros OpenAI-compatibles: según su tarifa (configurable en F5 para mostrar
  estimación). Backend CLI: consume la cuota del plan del usuario (sin coste por token directo, pero
  con límites de uso que pueden saltar → `AI_QUOTA`).
- Prompt caching (Anthropic `cache_control` en el bloque de instrucciones) reduce el coste en
  revisiones de varios bloques: considerar en F3.

### 8.3 Privacidad: qué sale de la máquina

- **Se envía al proveedor de IA elegido** (CLI → servidores de Anthropic/OpenAI/GitHub según el CLI;
  API → el `baseUrl` configurado, p. ej. `api.nan.builders`): título y descripción de la PR, nombres
  de ramas, mensajes de commit, títulos/descripción/criterios de los work items, lista de rutas
  cambiadas y **los hunks del diff con contexto** (no el repositorio completo; en F4+ opcionalmente el
  fichero completo si es pequeño), e instrucciones del equipo.
- **No se envía nunca**: ficheros sensibles (`exclude_sensitive`), secretos detectados
  (`redact_secrets` → `***`), ficheros ignorados/binarios, el PAT de Azure DevOps, la clave de API
  (solo como cabecera al propio endpoint), nombres/correos de revisores.
- **A Azure DevOps** solo se envía lo que el usuario publique explícitamente.
- **En disco**: el informe (con fragmentos de código citados) en el directorio de datos de Ariadna,
  borrable; la clave en el llavero del sistema. Nada de telemetría.
- Consentimiento por perfil y por destino; el perfil **Empresa** no hereda endpoints ni claves del
  personal. Opción para organizaciones: permitir solo endpoints locales (`localhost`) — pregunta
  abierta §8.4.
- Actualizar `docs/privacidad.md` (nuevo apartado «Revisión de PR con IA») y la vista previa «Ver qué
  se enviará» (reutiliza `ai_preview_context`/`PromptPreview`).

### 8.4 Decisiones tomadas (antes preguntas abiertas)

Decididas por Javier el 2026-12-01; mandan sobre cualquier texto anterior del plan.

1. **Backend por defecto**: el CLI configurado. El backend HTTP con clave de API es opt-in.
2. **Claves de API**: se guardan en el llavero del sistema (`keyring`). Es obligatorio actualizar
   `docs/privacidad.md` y `docs/terminos-ia.md` en la fase que introduce el llavero.
3. **Validación del JSON**: a mano con `serde` (tipos estrictos + validaciones propias). Sin la
   dependencia `jsonschema`; los `.schema.json` quedan solo como documentación y como `response_format`.
4. **Alcance**: solo Azure DevOps. GitHub queda para después de F4, en una release posterior.
5. **Idioma de los comentarios**: siempre el de la UI. No hay `.ariadna/review.yml` para el idioma.
6. **Estado de los hilos publicados**: `nit`/`minor` como hilos `closed` (informativos, no bloquean
   «Comment requirements»); el resto como `active`.
7. **Estado `ai-review` en la PR**: sí, solo informativo y **nunca** bloqueante (no documentar ni
   permitir su uso como política obligatoria).
8. **Preajustes de modelos NaN**: se deciden en el spike F0 (modelos disponibles, soporte de
   `response_format: json_schema` y streaming).
9. **Tope de coste**: sin tope en dinero; solo se muestra la estimación antes de lanzar. Se mantienen
   los límites técnicos (`max_total_input_tokens`, `max_files`) por tamaño de contexto, no por coste.
10. **Persistencia de informes**: se guardan entre sesiones (`pr_review_store.rs`), con un botón para
    borrarlos en ajustes.

---

## Anexo A. Ficheros a tocar (resumen)

**Nuevos:** `crates/ariadna-review/**`, `crates/ariadna-ai/src/backend.rs`,
`crates/ariadna-ai/src/http/**`, `crates/ariadna-ai/src/secrets.rs`,
`src-tauri/src/core/pr_review_ops.rs`, `src-tauri/src/core/pr_review_store.rs`,
`src-tauri/src/core/tests/pr_review.rs`, `ui/src/lib/api/prReviewTypes.ts`,
`ui/src/lib/stores/prReview.svelte.ts`, `ui/src/lib/components/{PrAiReviewButton,PrAiReviewPanel,PrAiChecks,PrAiComment}.svelte`
(+ tests), `docs/ia-api.md`.

**Modificados:** `Cargo.toml` (members, deps de workspace `keyring`),
`crates/ariadna-ai/{Cargo.toml,src/lib.rs,src/models.rs,src/provider.rs,src/orchestrator.rs,src/bin/fake_cli.rs}`,
`crates/ariadna-hosting/src/{azure.rs,model.rs,provider.rs,remote.rs}`,
`crates/ariadna-hosting/tests/azure_devops.rs`,
`src-tauri/src/core/{ai.rs,api.rs,error.rs,mod.rs}`, `src-tauri/src/tauri_layer.rs`,
`ui/src/lib/components/{PrDetail,PrFiles,CommandPalette,AiConsentDialog}.svelte`,
`ui/src/lib/components/settings/AiSection.svelte`, `ui/src/lib/api/{prApi,tauriPr,mockPr,prTypes,validatePr}.ts`,
`ui/src/lib/i18n/{es,en}.pr.ts`, `docs/{ipc,pull-requests,privacidad,terminos-ia,checklist-humo-ia}.md`,
`CHANGELOG.md`.
