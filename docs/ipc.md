# Contrato IPC (Tauri ↔ interfaz)

Spec §3.3. **El estado vive en Rust**; la interfaz es una vista. Este documento fija nombres y formas para que el backend (`src-tauri`) y la UI (`ui/`) se construyan por separado.

## Reglas generales

- Los comandos son funciones `#[tauri::command]` en `snake_case`; la UI los llama con `invoke("nombre", { argumentos en camelCase })`.
- Las cargas son los tipos de `crates/ariadna-git` (`models.rs`) serializados con `serde` en **camelCase**, tal cual. No se reinventan tipos en el medio.
- `GitPath` viaja como **cadena** si es UTF-8 y como **lista de bytes** (`number[]`) si no lo es. La UI debe aceptar ambas (`type GitPath = string | number[]`) y devolverlas sin tocar.
- Toda llamada de pestaña lleva `tabId` (el `session_id` de Rust). Nunca hay estado global implícito.
- Las rutas del sistema (carpeta de repo) viajan como `string`.
- **Errores**: un comando fallido rechaza la promesa con un objeto `ApiError { code, message, detail?, reason? }`. `code` es estable (`NOT_A_REPOSITORY`, `GIT_NOT_FOUND`, `COMMAND_FAILED`, `NOTHING_TO_COMMIT`, `EMPTY_COMMIT_MESSAGE`, `DETACHED_HEAD_COMMIT`, `CANNOT_AMEND`, `LOCAL_CHANGES_BLOCK_CHECKOUT`, `DIVERGED_LOCAL_BRANCH`, `INVALID_REFERENCE`, `INVALID_TAG_NAME`, `TAG_EXISTS`, `TAG_NOT_FOUND`, `HUNK_NOT_FOUND`, `NO_INTEGRATION`, `CONFIRMATION_REQUIRED`, `PATH_ESCAPES_REPOSITORY`, `TIMEOUT`, `CANCELLED`, `PARSE`, `LOCKED`, `DUBIOUS_OWNERSHIP`, `IO`, `REPO_MISSING`, `AUTH`, `AI_DISABLED`, `AI_NOT_INSTALLED`, `AI_NOT_LOGGED_IN`, `AI_QUOTA`, `AI_BAD_OUTPUT`, `AI_CONTEXT_TOO_LARGE`, `AI_TIMEOUT`, `AI_CONSENT_REQUIRED`, `AI_NO_STAGED_CHANGES`, `AI_SENSITIVE_FILE`, `AI_CONFLICT_NOT_TEXT`, `AI_CONFLICT_INVALID_PROPOSAL`, `AI_NO_BRANCH_CHANGES`, `AI_BASE_NOT_FOUND`, `AI_KEYRING_UNAVAILABLE`, `AI_API_KEY_MISSING`, `AI_ENDPOINT_INVALID`, `AI_HTTP`, `MERGE_CONFLICTS`, `CONFLICTS_PENDING`, `CONFLICT_MARKERS_REMAIN`, `CONFLICT_NOT_TEXT`, `CONFLICT_NOT_FOUND`, `NOT_FOUND`, `POLICY`, `CONFLICT`, `RATE_LIMITED`, `NETWORK`, `INVALID_MODEL`). `message` ya está en español y listo para mostrar. La UI **nunca** interpreta `message`.
- **`CANNOT_AMEND` tipado**: ese error lleva además `reason: AmendRefusal`, un valor con `kind` en `snake_case`: `{ "kind": "no_commits" }`, `{ "kind": "detached_head" }`, `{ "kind": "integration_in_progress" }` o `{ "kind": "already_published", "value": "origin/main" }`. La UI traduce el `kind`; `message` sigue en español para logs y para quien no lo traduzca.
- **Confirmaciones destructivas**: la UI **no** envía ningún "confirmed". Los comandos destructivos abren un **diálogo nativo desde Rust** que nombra repo, rama y ruta, y devuelven `{ done: false }` si el usuario cancela. Lo hacen `discard`, `write_conflict_resolution`, `resolve_conflict`, `abort_integration`, `merge_abort`, `checkout` cuando hay divergencia, `commit` en HEAD detached y cerrar una pestaña con trabajo pendiente. También `checkout_pull_request` (rama local con otra base, o cambios sin confirmar) y `create_pull_request` (rama sin publicar). Del menú contextual del riel: `delete_remote_branch` (rama en el servidor) y `rebase_onto` (reescribe los commits de la rama actual).
- **`safe.directory` (propietario distinto)**: si git rechaza la carpeta con `DUBIOUS_OWNERSHIP`, `open_repository` pregunta con un diálogo nativo que dice que se añadirá **solo esa carpeta** (nunca `*`); si se acepta, Rust ejecuta `git config --global --add safe.directory <carpeta>` y reintenta la apertura **una vez**. Si se cancela, se devuelve el error original. Se rechazan `*`, rutas relativas y rutas con caracteres de control (`INVALID_REFERENCE`).
- **Revisión**: cada `Snapshot` lleva `revision` monótona. La UI descarta un snapshot con revisión menor **o igual** que la que ya tiene. Un cambio externo (editor, `git` en otra terminal) detectado por la vigilancia sube la revisión en 1; un refresco que no encuentra cambios **no publica nada** (ni `snapshot` ni `SnapshotPublished`), así que los ecos de nuestras propias mutaciones no provocan cascadas.
- Operaciones largas (`fetch`, `pull`, `push`, IA): emiten `session-event` con `OperationStarted/Finished`; la UI las muestra y puede llamar a `cancel_operation`.

## Comandos de aplicación

| Comando | Argumentos | Devuelve |
|---|---|---|
| `app_state` | — | `AppState { tabs: TabInfo[], activeTabId: string \| null, recents: RecentRepository[], git: GitInfo \| null, gitProblem: string \| null }` |
| `pick_folder` | — | `string \| null` (diálogo nativo) |
| `open_repository` | `path` | `OpenResult { tab: TabInfo, alreadyOpen: boolean }` (si el repo ya está abierto, devuelve la pestaña existente y la activa) |
| `close_tab` | `tabId` | `{ closed: boolean }` (si hay trabajo pendiente, Rust pregunta con diálogo nativo) |
| `activate_tab` | `tabId` | `void` |
| `reorder_tabs` | `tabIds: string[]` | `void` |
| `toggle_favorite` | `path` | `RecentRepository[]` |
| `forget_recent` | `path` | `RecentRepository[]` |
| `cancel_operation` | `tabId, operationId` | `boolean` |
| `open_external_url` | `url` | `void` (abre el navegador del sistema; **solo `https`** y solo hosts de una lista: `learn.microsoft.com`, `dev.azure.com`, `*.visualstudio.com`, `github.com`, `docs.github.com`, `gitlab.com`, `docs.gitlab.com`, `bitbucket.org`, `support.atlassian.com`; sirve para las ayudas de «cómo crear un PAT») |
| `clone_repository` | `url, destination: string, branch: string \| null, authMethod: "pat" \| "gh" \| "glab" \| "oauth" \| null, username: string \| null, secret: string \| null, flowId: string \| null` | `OpenResult` (clona y abre una pestaña; emite `clone-progress`; se cancela con `cancel_operation` pasando el `operationId` del evento y un `tabId` vacío). `secret` es un **PAT de un solo uso** y solo existe con `authMethod: "pat"`; `flowId` solo con `"oauth"`. Con `"gh"`/`"glab"` el token lo pide Rust al CLI y **no** cruza el IPC. Ver «Clonar y credenciales (D20)» |
| `store_credential` | `url, username, secret` | `void` (acción **explícita** de guardar: entrega el secreto a `git credential approve` por stdin; **nunca** vuelve a la UI; la UI de clonado no la usa) |
| `clone_auth_options` | `url` | `AuthOptions { provider, https: boolean, cli: CliAuthStatus[], oauth: OAuthAvailability \| null }`: qué métodos ofrecer, con el estado **real** de `gh`/`glab` (`auth status`, sin pedir el token) y si hay `client_id` para OAuth. `CliAuthStatus { id: "gh" \| "glab", label, installed, loggedIn, version, detail, loginCommand, username }`; `OAuthAvailability { provider, available, reason, scopes }` |
| `test_credential` | `url, authMethod?, username?, secret?, flowId?` | `{ ok: boolean, code: string \| null }` (`git ls-remote`; **no** abre el repositorio). Con `authMethod` comprueba ese método con su credencial de un solo uso; sin él, lo que ya conozca git. Es el botón «Comprobar» del diálogo |
| `oauth_device_start` | `url` | `DeviceLoginStart { flowId, userCode, verificationUri, expiresIn, interval, provider }`. `POLICY` si falta el `client_id` o el proveedor no es GitHub/GitLab. El `device_code` se queda en memoria de Rust |
| `oauth_device_poll` | `flowId` | `DeviceLoginPoll { state: "pending" \| "slowDown" \| "authorized" \| "expired" \| "denied", interval: number \| null }`. La UI repite cada `interval` s; `slowDown` suma 5 s |
| `oauth_device_cancel` | `flowId` | `void` (olvida el `device_code` y el token pendiente) |
| `forget_credential` | `url, username` | `void` (`git credential reject`) |
| `pull_request_support` | `tabId` | `PrSupport { supported, remote, provider, providerLabel, host, repoLabel, capabilities: PrCapabilities \| null, reason }` (sin red; ver «Pull requests (M8)») |
| `list_pull_requests` | `tabId, filter: "open" \| "mine" \| "reviewing" \| "closed", page` (desde 1) | `PullRequestPage { items: PullRequestSummary[], page, hasMore }` |
| `get_pull_request` | `tabId, id` | `PullRequestDetail` (descripción en Markdown, revisores, políticas, work items, commits, archivos) |
| `create_pull_request` | `tabId, draft: NewPullRequest` | `PullRequestDetail` (si la rama de la PR es la actual y no tiene upstream, **confirmación nativa** para publicarla antes: `CANCELLED` si se rechaza) |
| `pull_request_template` | `tabId` | `string \| null` (plantilla de descripción del repo, leída por Rust) |
| `pull_request_diff` | `tabId, id` | `PrDiff { files: PrFileChange[], diffs: FileDiff[], omitted: { path, reason }[] }` |
| `pull_request_threads` | `tabId, id` | `ReviewThread[]` |
| `add_pull_request_comment` | `tabId, id, thread: { kind: "new", body, anchor? } \| { kind: "reply", threadId, body }` | `ReviewThread` |
| `resolve_pull_request_thread` | `tabId, id, threadId, resolved` | `ReviewThread` |
| `vote_pull_request` | `tabId, id, vote, comment?: string \| null` | `PrAction { done, detail }` (**confirmación nativa** si el voto es de rechazo: `reject` o `waitForAuthor`) |
| `complete_pull_request` | `tabId, id, options: CompleteOptions` | `PrAction` (**confirmación nativa**; las políticas del proveedor mandan) |
| `abandon_pull_request` | `tabId, id` | `PrAction` (**confirmación nativa**; en GitHub es «cerrar») |
| `reopen_pull_request` | `tabId, id` | `PrAction` (sin confirmación) |
| `checkout_pull_request` | `tabId, id` | `PrCheckout { done, branch: string \| null, head: string \| null, created, updated }` (baja la rama de la PR, también desde un fork; **confirmación nativa** si la rama local ya existe con otro commit o si hay cambios sin confirmar) |
| `open_remote_url` | `tabId, remote, kind: "repo" \| "branch" \| "pull-request", branch: string \| null` | `void` (abre el navegador del sistema; ver «Remotos»: la URL la construye y valida Rust; solo `https` y solo el host del remoto) |
| `list_remotes` | `tabId` | `RemoteView[]` (ver «Remotos») |
| `add_remote` | `tabId, name, url` | `{ done: boolean }` (confirmación nativa) |
| `rename_remote` | `tabId, old, new` | `{ done: boolean }` (confirmación nativa) |
| `remove_remote` | `tabId, name` | `{ done: boolean }` (confirmación nativa) |

`TabInfo { tabId, path, name, branch: string \| null, detached: boolean, changeCount: number, conflictCount: number, busy: string \| null, missing: boolean }`. `GitInfo { path, version }`. `OpenResult { tab, alreadyOpen, warning?: string }`: `warning` (ausente si no hay nada que avisar) sale al pasar del **tope blando de 20 pestañas** («Tienes 21 pestañas abiertas. Más de 20 puede ir lento: cierra las que no uses.») o al abrir un worktree de un repo ya abierto; la interfaz lo muestra como aviso y **no impide** abrir.

La sesión (pestañas abiertas y orden) se guarda en `session.json` (versionado, escritura atómica) y se restaura al arrancar; una ruta que ya no existe aparece como pestaña con `missing: true`.

## Comandos de pestaña (todos con `tabId`)

| Comando | Argumentos | Devuelve |
|---|---|---|
| `get_snapshot` | — | `Snapshot` (`revision`, `status`, `branches`, `remoteBranches`, `remotes`, `integration`, `conflicts`) |
| `refresh` | `includeIgnored?: boolean` (activa o desactiva que los snapshots traigan los ignorados; omitido = sin cambios) | `Snapshot` o `null` si se omitió |
| `stage` / `unstage` | `paths: GitPath[]` | `void` |
| `stage_hunk` / `unstage_hunk` | `path: GitPath, hunk: DiffHunk` | `void` |
| `stage_lines` / `unstage_lines` | `path: GitPath, hunk: DiffHunk, lines: number[]` | `void` (ver «Líneas sueltas y stash»; `lines` son índices en `hunk.lines`) |
| `stash_list` | — | `StashEntry[]` (del más reciente al más antiguo) |
| `stash_push` | `message: string \| null, includeUntracked: boolean, stagedOnly: boolean` | `StashEntry` |
| `stash_apply` / `stash_pop` | `oid: string` | `StashApplyResult { conflicts: GitPath[], dropped: boolean }` |
| `stash_drop` | `oid: string` | `{ done: boolean }` (**confirmación nativa**) |
| `stash_diff` | `oid: string` | `FileDiff[]` (cambios guardados; los archivos sin seguimiento, como nuevos) |
| `discard` | `paths: GitPath[]` | `{ done: boolean }` (confirmación nativa) |
| `commit` | `message, allowDetached` | `{ done: boolean, sha: string \| null }` (si HEAD está detached y `allowDetached` es falso, Rust pregunta) |
| `amend` | `message` | `string` (sha) |
| `amend_draft` | — | `{ message: string, canAmend: boolean, reason: AmendRefusal \| null, warning: string \| null }` (`reason` es el motivo **tipado**; `warning` avisa de que el último commit es un merge) |
| `diff` | `scope: DiffScope, paths: GitPath[]` | `FileDiff[]` |
| `log` | `limit, query: string \| null` | `Commit[]` (con `query`, busca en todo el historial) |
| `log_page` | `skip, limit (≤ 500), query: string \| null, cursor?: string[] \| null, scope?: "all" \| "current"` | `Commit[]` (página del historial; con `query` busca por mensaje, autor o hash y pagina el resultado por `skip`; cada `Commit` lleva `parents` y `refs` para pintar el grafo). `scope: "all"` = **grafo completo** (`git log --branches --remotes --tags HEAD --date-order`: todas las ramas locales y remotas, las etiquetas y HEAD; sin `--all`, para no meter el stash, las notas ni `refs/pull/*`); `"current"` = solo HEAD, y **ausente también es el grafo completo** (el defecto de la vista: un cliente que olvide el campo no puede quedarse mirando solo HEAD). Sin `cursor` usa `git log --skip` (compatible con clientes antiguos); **con `cursor` continúa el recorrido desde esa frontera, sin `--skip`** (ver «Historial por cursor»). `cursor` se ignora si hay `query` o si el ámbito es `all` |
| `create_branch` | `name, startPoint: string \| null` | `void` |
| `rename_branch` | `old, new` | `void` |
| `checkout` | `reference` | `{ done: boolean }` (Rust gestiona la divergencia con diálogo) |
| `delete_branch` | `name, force` | `{ done: boolean }` (confirmación nativa que nombra repo, rama y ruta; si git la considera **no fusionada** pide una segunda confirmación y reintenta con `-D`) |
| `merge` | `branch, fastForward: "allow" \| "only" \| "never"` | `MergeResult` (si hay conflictos deja el merge en curso; ver `merge_start`) |
| `merge_clean` | `branch, fastForward` | `MergeResult` sin conflictos; si los hay **aborta el merge** (el repo queda como estaba, sin diálogo) y rechaza con `MERGE_CONFLICTS` (`detail`: rutas, una por línea) |
| `continue_integration` | — | `void` |
| `abort_integration` | — | `{ done: boolean }` (confirmación nativa) |
| `get_conflicts` | — | `ConflictFile[]` |
| `write_conflict_resolution` | `path: GitPath, contents: number[]` | `{ done: boolean }` (confirmación nativa; escribe bytes, no hace `git add`) |
| `mark_resolved` | `path: GitPath` | `void` |
| `merge_start` | `branch, fastForward` | `MergeStartResult { result: MergeResult, state: MergeState \| null }`. Como `merge`, pero con conflictos **deja el merge en curso** y devuelve ya el `MergeState` para abrir el estudio de conflictos. `merge_clean` sigue existiendo (aborta si hay conflictos) |
| `merge_state` | — | `MergeState { integration, otherHead: string \| null, sourceLabel: string \| null, message: string, conflicts: ConflictSummary[], canContinue: boolean }`. Sirve para merge, cherry-pick y rebase; `message` es `MERGE_MSG` sin comentarios (mensaje por defecto editable); `otherHead` es `MERGE_HEAD`/`CHERRY_PICK_HEAD`. `ConflictSummary { path, kind, binary, hunkCount, textSafe, oursPresent, basePresent, theirsPresent }` (`kind` = UU/AA/DD/AU/UA/DU/UD como `bothModified`…) |
| `resolve_conflict` | `path: GitPath, resolution` | `{ done: boolean }`. `resolution` = `{ side: "ours" \| "theirs" \| "base" }` (versión entera del índice `:2`/`:3`/`:1`; si ese lado no existe —borrado— **borra** el archivo), `{ hunks: [{ id, choice: "ours" \| "theirs" \| "base" \| "both" }] }` (debe cubrir todos los bloques) o `{ manual: number[] }` (bytes del texto final). **Confirmación nativa antes de tocar nada**; luego escribe (atómico, bytes tal cual) o borra y hace `git add` en una sola operación. Errores: `CONFLICT_NOT_FOUND` (el archivo ya no está en conflicto, o pide `base` sin base), `CONFLICT_NOT_TEXT` (binario o no UTF-8 con `hunks`/`manual`), `CONFLICT_MARKERS_REMAIN` (el resultado conserva `<<<<<<<`, o falta elegir algún bloque, que se nombra), `HUNK_NOT_FOUND` (un `id` repetido o que no existe) — todos antes de preguntar |
| `merge_continue` | `message: string \| null` | `ContinueResult { done, sha: string \| null, integration }`. Falla con `CONFLICTS_PENDING` (`detail`: rutas) si quedan sin resolver. Merge con `message` → commit con ese mensaje; sin él, el de git. Cherry-pick/rebase: continúa (`message` se ignora) y `integration` indica si hay un nuevo paso en curso |
| `merge_abort` | — | `{ done: boolean }` (confirmación nativa). Solo merge: con rebase/cherry-pick responde `NO_INTEGRATION`; para esos, `abort_integration` |
| `fetch` | `remote` | `void` |
| `pull` | `remote, refspec: string \| null, rebase?: boolean \| null` | `MergeResult` (sin `rebase` usa el ajuste `pullRebase`) |
| `push` | `remote, refspec: string \| null, setUpstream` | `void` |
| `push_branch` | `branch, setUpstream` | `PushBranchResult { remote }`. Publica **cualquier** rama (no solo la actual). El remoto lo resuelve Rust: el de su upstream, si no `origin`, si no el primero (sin remotos: `POLICY`). Con `setUpstream` y una rama sin origen la publica y fija el seguimiento (`git push --set-upstream <remoto> <rama>`) |
| `rebase_onto` | `branch` | `RebaseOutcome { done, result: MergeResult, state: MergeState \| null }`. Rebasa la **rama actual** sobre `branch` (`git rebase`). **Confirmación nativa** (reescribe historia; el reflog conserva los commits anteriores). Con conflictos no es un error: `result` = `conflicts` y `state` trae el rebase en curso, que se continúa o aborta como un merge (`merge_continue`, `abort_integration`). `done: false` si se cancela. Rechaza con `INVALID_REFERENCE` si la rama es la actual, no existe, HEAD está separado o hay otra integración en curso — siempre antes de preguntar |
| `delete_remote_branch` | `remote, branch` | `{ done: boolean }` (**confirmación nativa** que nombra repo, remoto y rama, y cuántas ramas locales la siguen; no toca la copia local). `git push <remoto> --delete <rama>`; si la rama ya no está en el remoto, `INVALID_REFERENCE` sin preguntar |
| `branch_diff_against` | `base, head` | `FileDiff[]`. `git diff base...head` (de la base común a `head`): lo que `head` aporta desde que se separó de `base`. Binarios y renombrados igual que `diff`. Sin historia común: `INVALID_REFERENCE` |
| `list_tags` | — | `Tag[]` (ligeras y anotadas, de la más reciente a la más antigua; ver «Etiquetas») |
| `create_tag` | `name, target: string \| null, message: string \| null` | `Tag`. `target` = SHA o revisión del commit (`null` = HEAD); con `message` no vacío la etiqueta es **anotada**. Errores: `INVALID_TAG_NAME`, `TAG_EXISTS`, `INVALID_REFERENCE` |
| `delete_tag` | `name` | `{ done: boolean }` (**confirmación nativa**; solo la etiqueta local). `TAG_NOT_FOUND` sin preguntar si ya no existe |
| `push_tag` | `remote, name` | `void` (`git push <remote> refs/tags/<name>`; sin confirmación, como `push`). `TAG_NOT_FOUND`, `AUTH`, `COMMAND_FAILED` (p. ej. el remoto ya tiene otra con ese nombre) |
| `delete_remote_tag` | `remote, name` | `{ done: boolean }` (**confirmación nativa**; `git push <remote> --delete refs/tags/<name>`; no toca la local) |

### Estudio de conflictos

- **Tres vías**: las versiones son las etapas del índice (`get_conflicts` y `Snapshot.conflicts`: `ours` = `:2`, `base` = `:1`, `theirs` = `:3`, más `workingTree` con marcadores y `hunks`). Los contenidos de texto viajan como cadena (con pérdida si no es UTF-8, de ahí `ConflictSummary.textSafe`); los binarios no llevan contenido.
- **Nada se escribe hasta confirmar**: la UI edita el resultado en memoria; `resolve_conflict` pregunta (diálogo nativo con repo, rama y ruta) y entonces escribe/borra + `git add`. Cancelar deja el archivo intacto.
- **Especiales**: borrado-vs-modificado (`deletedByUs`/`deletedByThem`) y añadido por un solo lado se resuelven con `side` (aceptar el borrado = borrar + `git add`); binarios y no UTF-8 solo admiten `side`; `bothDeleted` (DD) también.
- **Fin de línea y BOM**: el motor trabaja con bytes. La UI restituye el EOL dominante del archivo al editar (el `textarea` normaliza a LF); un archivo con EOL mezclados se normaliza al dominante al editarlo a mano (con `side`/`hunks` en Rust se conserva byte a byte).
- **UI**: el panel «Conflictos» (cuarta pestaña del workspace) solo existe con `integration != none`; banner con contador en la pestaña; atajos de ámbito `editor`: `Alt+↓/↑` (siguiente/anterior bloque), `Alt+1/2/3` (nuestro/suyo/ambos). «Marcar como resuelto» está deshabilitado mientras queden marcadores. Abortar con ediciones sin aplicar avisa antes en la UI y luego Rust confirma.
- **Resolver con IA (`ai_resolve_conflict`)**: propone el archivo **completo** ya resuelto a partir de las tres versiones del índice (`ours`/`base`/`theirs`) y del archivo de trabajo con marcadores (que solo se usa para validar, no se envía). Mismos filtros y garantías que el resto de la IA: `.env`/claves/certificados → `AI_SENSITIVE_FILE`; binarios, `workingTree` ausente o texto que no es UTF-8 → `AI_CONFLICT_NOT_TEXT` (sin lanzar el CLI ni preguntar nada); tope de contexto (`AI_CONTEXT_TOO_LARGE`) antes de llamar al CLI; consentimiento por perfil y proveedor (el diálogo dice «las tres versiones (base, nuestra y suya) del archivo en conflicto»); una generación por pestaña, cancelable, con `session-event` (`IA: resolver conflicto`). La respuesta se pide como `---FILE---` + `---RATIONALE---` y se **valida** antes de devolverla: sin marcadores de conflicto, sin `[REDACTED]` que se comería un secreto y sin tocar una sola línea fuera de los bloques (`AI_CONFLICT_INVALID_PROPOSAL`, con el motivo en `detail`). El prompt viaja por **stdin**.
- **Nada se escribe hasta que el usuario acepta**: la propuesta vuelve a la UI; «Usar» la pone como **texto editable** del editor (un borrador, los contadores de bloques se recalculan solos) y sigue haciendo falta «Marcar como resuelto», que es quien escribe y hace `git add` con confirmación nativa. Un `path` que ya no está en conflicto → `CONFLICT_NOT_FOUND`.
- **UI**: botón ✨ «Resolver con IA» en la cabecera del editor (atajo `Alt+R`, ámbito `editor`, y en la paleta), con estado de carga y «Cancelar» (`Esc`). Al llegar la propuesta se abre un panel con la justificación, las **diferencias contra el resultado actual** (+/–) y **Usar**, **Regenerar** y **Descartar**. Con la IA desactivada el botón queda inactivo y se muestra un aviso con enlace a Ajustes › IA. Al ser una propuesta del archivo entero, sustituye el contenido del editor; el trabajo por bloques (`Alt+1/2/3`) sigue disponible después.

Para ver los archivos y el diff de un commit se usa `diff` con `scope: { commit: sha }` (primer padre en merges; los commits raíz también). El historial de la UI es una lista virtualizada que pide `log_page` al acercarse al final; el grafo de ramas se calcula en la UI a partir de `parents` (algoritmo incremental, `ui/src/lib/util/graph.ts`).

### Historial por cursor

`git log --skip=N` recorre los N commits saltados: el coste de una página crece con la profundidad (481 ms en la última página de 100 000 commits sin commit-graph; `rendimiento.md`). Con `cursor`, `log_page` ejecuta `git log -n <limit> <frontera…> --` y tarda lo mismo a cualquier profundidad.

- **El cursor es la *frontera* del historial ya cargado**, no el hash del último commit: los commits que son padres de algo ya mostrado y aún no se han mostrado, en el orden en que `git log` los fue encolando (`ariadna_git::history_cursor`; la UI usa el equivalente incremental `Frontier` de `ui/src/lib/util/cursor.ts`). En un historial lineal es solo el padre del último commit, pero con merges hacen falta todas las ramas pendientes: `git log <último>^@` perdería las que quedan en la cola y daría otro orden. Frontera vacía = no hay más historial (la UI se ahorra la petición).
- Cada entrada debe ser un SHA completo (40 o 64 hex) y como mucho 1 000; si no, `INVALID_REFERENCE` sin llegar a git. Un SHA con buena forma que no existe es `COMMAND_FAILED`. Cursor vacío → página vacía.
- **Equivalencia con `--skip`** (probada con historiales generados con merges, octopus y fechas repetidas, página de 1 a 1 000): los commits no mostrados salen en el mismo orden y con el mismo contenido. Única diferencia: con fechas **iguales** git puede haber emitido un commit antes que un descendiente suyo, y el recorrido nuevo lo vuelve a alcanzar; esos repetidos se descartan en el cliente (`append_new`/`Frontier.has`) y una página de puros repetidos se pide por `skip`, que es exacto. El contrato antiguo (`skip` sin `cursor`) sigue funcionando.
- Con `query` (búsqueda) no hay cursor: se pagina por `skip` sobre los resultados.

### Etiquetas

`Tag { name, annotated, commit, message: string \| null, tagger: string \| null, dateIso }`. `name` va sin `refs/tags/` y puede llevar `/`. `commit` es el SHA completo del commit al que apunta (en las anotadas, ya «pelado»). `message` (asunto + cuerpo, sin firma PGP) y `tagger` solo existen en las anotadas; `dateIso` es la fecha de la etiqueta o, en una ligera, la del commit. Se leen con `git for-each-ref refs/tags --format=…` (salida estructurada; no se interpreta texto de git).

- **Nombre**: reglas de `git check-ref-format` (sin espacios, `~ ^ : ? * [ \`, `..`, `@{`, `//`, empezar o terminar en `/`, terminar en `.`, tramos que empiezan por `.` o acaban en `.lock`, empezar por `-`) más: no `HEAD` ni más de 255 caracteres. Se valida en Rust antes de tocar nada y se confirma con `git check-ref-format`; la UI repite la comprobación solo para dar feedback inmediato (`ui/src/lib/util/tagName.ts`). Error: `INVALID_TAG_NAME` (`detail` = nombre; `message` explica el motivo).
- **Crear**: nunca pisa una existente (`TAG_EXISTS`). `target` se resuelve a un commit (`<rev>^{commit}`); un árbol, un blob, un nombre inexistente o un HEAD sin commits dan `INVALID_REFERENCE`. Con `message` no vacío se crea anotada (`git tag -a -F -`, el mensaje viaja por stdin; `--no-sign` ignora `tag.gpgSign`); una anotada necesita identidad (`user.name`/`user.email`), si falta git lo dice (`COMMAND_FAILED`).
- **Borrar en local** y **borrar en el remoto** abren una confirmación nativa que nombra repo, rama, etiqueta, destino y (en local) si es anotada; `{ done: false }` si se cancela. Con una etiqueta que ya no existe, `delete_tag` falla con `TAG_NOT_FOUND` sin preguntar. Borrar en el remoto de algo que el servidor no tiene depende de éste: un remoto local solo avisa; GitHub/Azure lo rechazan con un error de git.
- **Publicar** (`push_tag`) envía solo esa etiqueta, nunca `--tags`, y git rechaza pisar una etiqueta remota que apunta a otro objeto (no se usa `--force`). Pasa por la cola de operaciones de red (credenciales/`AUTH` como `push`).
- Los `refs` de cada `Commit` (`log_page`) ya incluyen `tag: <nombre>`: el historial pinta las etiquetas como chips y el detalle del commit las lista. **Sin estado «publicada»**: saberlo exige red (`ls-remote`), y no se consulta.
- UI: sección «Etiquetas» en el panel de Ramas (lista, nueva etiqueta en HEAD, publicar, borrar del remoto, borrar), y «Crear etiqueta aquí» en el detalle de un commit del historial (en ese commit). Con varios remotos hay un selector; por defecto `origin`.

### Líneas sueltas y stash

**Líneas sueltas** (`stage_lines` / `unstage_lines`). Rust vuelve a pedir el diff actual del archivo, localiza el hunk por sus rangos y **comprueba que las líneas elegidas siguen siendo las mismas** (tipo y texto): si el diff cambió debajo, rechaza con `HUNK_NOT_FOUND` y no toca nada. Construye un parche parcial y lo aplica por stdin con `git apply --cached --recount` (`--reverse` al quitar):

| Línea sin elegir | Preparar | Quitar de preparados |
|---|---|---|
| borrada (`-`) | pasa a **contexto** | se **omite** |
| añadida (`+`) | se **omite** | pasa a **contexto** |

Las líneas se copian con sus bytes (CRLF intacto); `\ No newline at end of file` solo viaja con la línea a la que acompaña. Un archivo nuevo se crea con solo las líneas elegidas; al quitar líneas de un archivo nuevo ya preparado, el parche es una modificación del índice. Si se eligen **todas** las líneas que cambian, se usa el parche entero del hunk. Rechazos claros con `PATCH_REJECTED` (`detail` = motivo o `stderr` de `git apply`): ninguna línea que cambie elegida, índice fuera del hunk, binario, quitar líneas sueltas de un archivo **borrado**, o parche que git no aplica. La UI elige líneas dentro de **un** hunk a la vez (al preparar líneas de un hunk, los siguientes cambian de posición en el índice).

**Stash**. `StashEntry { index, oid, message, branch: string \| null, autoMessage, createdAtIso }`. Un stash se identifica por su **SHA** (`oid`, completo o prefijo único): Rust lo traduce a `stash@{n}` con la lista leída en ese instante, de modo que un cambio de orden entre medias no afecta a otro stash. Un `oid` que no es hexadecimal se rechaza con `INVALID_REFERENCE` antes de llegar a git; uno que ya no existe, con `STASH_NOT_FOUND`.

- `stash_push`: `message` opcional (se recorta), `includeUntracked` (`-u`; se ignora con `stagedOnly`) y `stagedOnly` (`--staged`: guarda solo lo preparado). Sin nada que guardar responde `NOTHING_TO_STASH` y no crea nada (se comprueba que `refs/stash` no se mueve).
- `stash_apply` aplica y conserva; `stash_pop` aplica y borra **solo si no hay conflictos**. Con conflictos **no es un error**: devuelve `{ conflicts: [...], dropped: false }`, el stash se conserva y el repo queda con las entradas sin resolver (`snapshot.conflicts`, `integration: "none"`). La UI avisa y abre el panel de Conflictos, que se muestra también sin integración en curso (sin continuar/abortar: no hay merge). Si git se niega porque los cambios locales se pisarían, es un `COMMAND_FAILED` con el `stderr` de git y no se pierde nada.
- `stash_drop`: **confirmación nativa** (repo, rama, `stash@{n}` y mensaje) antes de borrar; `{ done: false }` si se cancela. Con un `oid` inexistente o inválido falla **sin preguntar**.
- `stash_diff`: `git diff <stash>^1 <stash>` más, si el stash lleva archivos sin seguimiento (tercer padre), esos archivos como nuevos; todo en un solo diff, así los ids de línea no se repiten.
- Los comandos de stash lanzan git con `GIT_LITERAL_PATHSPECS=0`: `stash -u` usa pathspecs mágicos por dentro y con la protección global no limpiaría los archivos sin seguimiento. No reciben ninguna ruta del usuario.

Códigos nuevos: `PATCH_REJECTED`, `STASH_NOT_FOUND`, `NOTHING_TO_STASH`. Interfaz: panel «Stashes» (lista + detalle con diff de solo lectura y Aplicar / Sacar / Borrar), sección «Stashes» en la barra lateral, botón «Guardar cambios en stash» en Cambios (mensaje, «Incluir archivos sin seguimiento», «Solo lo preparado»), y atajos `Mod+Shift+S` (guardar), `Mod+Shift+H` (mostrar stashes) y `Mod+Shift+Intro` (preparar/quitar las líneas seleccionadas), además de la paleta.

### Remotos y «Abrir en el navegador» (D19)

Sección «Remotos» al principio del panel **Ramas** (`RemotesSection`) y botones «Abrir rama en el navegador» / «Crear pull request» en el detalle de rama (`BranchDetail`). `fetch`, `pull` y `push` son los comandos de pestaña de siempre; la UI los usa sobre la rama actual (`pull` con refspec si la rama no sigue a ese remoto; `push` con `--set-upstream` si todavía no tiene origen).

`RemoteView { name, fetchUrl, pushUrl, provider: "azureDevOps" \| "github" \| "gitlab" \| "bitbucket" \| "other", providerLabel, host, canOpen, canCreatePullRequest, ssh }`. Lo calcula Rust con `ariadna-hosting` (`RemoteInfo::parse`) sobre el snapshot (las credenciales de la URL ya vienen redactadas); `host` es el normalizado (`dev.azure.com` para toda forma de Azure DevOps) y vacío en remotos locales. `canOpen` = hay página web del repo y su host pasa la política; `canCreatePullRequest` = además el proveedor tiene página de «nueva PR» (GitHub, Azure DevOps, GitLab, Bitbucket; no `other`).

- **Añadir / renombrar / quitar**: diálogo **nativo desde Rust** (nombra repo, remoto y URL; «quitar» cuenta las ramas de seguimiento que se borran y las ramas locales que pierden su origen y avisa de que no se toca el servidor); `{ done: false }` si se cancela. Se valida **antes** de preguntar: nombre de remoto válido y existente, y para `add_remote` la URL no puede estar vacía, empezar por `-`, llevar caracteres de control, usar transportes auxiliares `algo::…` (p. ej. `ext::`) ni llevar **contraseña o token** (`https://usuario:secreto@…`, también con `%3A`, o un usuario que parece un token: prefijos `ghp_`, `github_pat_`, `glpat-`… o 32 caracteres o más sin separadores; un usuario normal sí vale) — se rechazan con `INVALID_REFERENCE` y sin repetir el secreto en el mensaje. `git remote rename` actualiza ramas de seguimiento y `branch.<x>.remote`; `remove` borra las ramas de seguimiento.
- **`open_remote_url`**: la UI envía solo `remote` y `branch`. Rust busca el remoto en la configuración real del repo, valida la rama (nombre de rama de git válido; en `branch` y `pull-request` es obligatoria) y construye la URL con `RemoteInfo` (`repo_web_url`, `branch_web_url`, `new_pull_request_url`: GitHub `/tree/{rama}` y `/pull/new/{rama}`; Azure DevOps `?version=GB{rama}` y `/pullrequestcreate?sourceRef={rama}`; GitLab `/-/tree/{rama}` y `/-/merge_requests/new?…`; Bitbucket `/branch/{rama}` y `/pull-requests/new?source=…`; la rama va codificada). Después `validate_remote_web_url`: **solo `https`**, sin credenciales, puerto estándar, nombre de dominio (nada de IP ni `localhost`) y **host idéntico al del remoto**. Sin página conocida (remoto local, proveedor `other` en PR, sin dueño en la ruta…) rechaza con `POLICY`. Solo es un enlace: la integración por API es M8. El puerto de una URL https no se conserva (no se distingue del de SSH): el enlace va al puerto estándar del mismo host.
- **Capability del plugin `opener`**: la ventana **no tiene ningún permiso `opener:*`**. Abrir el navegador lo hacen únicamente `open_external_url` (lista cerrada de hosts de ayuda) y `open_remote_url` (host del remoto) desde Rust, que validan antes de llamar al plugin; la interfaz no puede abrir URLs por su cuenta. Un test (`window_config`) lo comprueba.

### Menú contextual del riel de ramas

Clic derecho sobre una fila del riel —o la tecla **Menú** / **Mayús+F10** con la fila enfocada— abre `BranchMenu.svelte`: un `role="menu"` con `role="menuitem"` (↑/↓/Inicio/Fin mueven el foco, `Escape` cierra y devuelve el foco a la fila, `Tab` sale, y se recoloca —volteando hacia la izquierda/arriba— si no cabe en la ventana). Las acciones que no aplican llevan `aria-disabled` con el **motivo en el `title`**, siguen siendo enfocables y no ejecutan nada.

| Grupo | Acción | Comando |
|---|---|---|
| Cambiar | Cambiar a esta rama | `checkout` |
| | Crear una rama desde esta… (prellena el punto de partida) | `create_branch` |
| | Fusionar esta rama en la actual (pide confirmación en el riel) | `merge_start` |
| | Rebasar la actual sobre esta | `rebase_onto` |
| Red | Traer del remoto de esa rama | `fetch` |
| | Subir la rama (`--set-upstream` si no tiene) | `push_branch` |
| | Bajar (solo la rama actual) | `pull` |
| Escribir | Renombrar… (abre el formulario del inspector) | `rename_branch` |
| | Borrar la rama | `delete_branch` |
| | Borrar en el remoto (solo ramas remotas) | `delete_remote_branch` |
| Copiar/comparar | Copiar el nombre / el SHA | (portapapeles, sin IPC) |
| | Ver el diff contra la actual (`git diff actual...esta`) | `branch_diff_against` |
| | Comparar con… (segundo paso del mismo menú: elegir la otra rama) | `branch_diff_against` |
| Web | Abrir en el navegador / Crear pull request | `open_remote_url` |

- **Rama actual**: cambiar, fusionar, rebasar sobre sí misma, renombrar a sí misma y borrar quedan deshabilitados con su motivo; «Bajar» solo está disponible en ella.
- **Ramas del remoto** (`origin/x`): se deshabilitan «Subir», «Renombrar» y «Borrar la rama» (locales) y se habilita «Borrar en el remoto»; «Cambiar» crea la local.
- **Diff**: se pinta en el detalle de la rama (`BranchDiff.svelte`: lista de archivos + visor `CodeDiff` de solo lectura). Es `git diff A...B` (base común → `B`), así que enseña lo que la rama aportaría al fusionarla.
- Con una operación en curso en la pestaña (`b.busy` o la cola de remotos) las acciones que mutan quedan deshabilitadas con «Hay una operación en curso».
- Las confirmaciones destructivas siguen siendo **diálogos nativos de Rust** (`delete_branch`, `delete_remote_branch`, `rebase_onto`): el menú solo llama al comando.

### Clonar y credenciales (D20)

Tres métodos, **ninguno guarda un token** (`authMethod` en `clone_repository`):

- **PAT** (`"pat"`, por defecto): lo escribe el usuario y viaja una sola vez hacia Rust.
- **Sesión de GitHub/GitLab CLI** (`"gh"` / `"glab"`): Rust ejecuta `<cli> auth token` (`glab auth status --show-token` en GitLab) con el entorno saneado, 10 s de tiempo máximo y `stderr` descartado; el token se queda en memoria y **no cruza el IPC**. Si el CLI no está o no tiene sesión, el error es `AUTH` con el comando exacto (`gh auth login`). El método se rechaza con `POLICY` si no encaja con el proveedor de la URL (un token de GitLab no se manda nunca a GitHub) y con `INVALID_REFERENCE` si la URL no es HTTPS. `clone_auth_options` da el estado real (`installed`/`loggedIn`/`version`) sin pedir el token.
- **OAuth device code** (`"oauth"`): `oauth_device_start` pide el código (RFC 8628), la UI muestra `userCode` y abre `verificationUri`, y `oauth_device_poll` sondea (`pending`, `slowDown` +5 s, `authorized`, `expired`, `denied`). El `access_token` vive solo en memoria de Rust, asociado al `flowId` opaco, y se consume en el `clone_repository`. **Llega desactivado**: sin `client_id` en Ajustes, `oauth.available` es `false` y la UI oculta la opción (registro de la app y permisos en `docs/oauth-cli.md`; GitHub pide marcar *Enable Device Flow* y el scope `repo`; GitLab, `read_repository`/`write_repository`).

El PAT es **de un solo uso** y no se guarda en ningún sitio:

- Viaja de la UI a Rust una sola vez (`secret`, tipo `Secret`: sin `Clone`/`Serialize`, `Debug` redactado, `zeroize` al soltarlo). La UI lo borra del formulario en cuanto pulsa «Clonar», haya éxito o error.
- Rust lo pasa a git **solo por `GIT_ASKPASS`**: un script temporal en una carpeta privada (`0700`, sin secretos dentro) imprime el usuario o el secreto leyendo dos variables de entorno que existen **solo en el proceso hijo** de git. Nunca va en `argv`, ni en la URL (las contraseñas incrustadas se rechazan), ni en `.git/config`, ni en un fichero, ni en un registro.
- Se ejecuta con `-c credential.helper=` (lista vacía): ni el Git Credential Manager ni el llavero reciben `credential approve`, así que nada lo persiste. La carpeta temporal se borra al terminar (también al fallar o cancelar).
- Todo texto de error se limpia (`scrub_error`: el secreto y las credenciales de URL se sustituyen por `***`) antes de salir del motor.
- Errores: URL inválida (`INVALID_REFERENCE`), destino ocupado/relativo (`IO`), 401/403 (`AUTH`, con pista de qué hacer), cancelación (`CANCELLED`, borra solo lo creado).
- `clone-progress` lleva `phase` ya en español y `percent`; el primer evento (fase «Preparando el clonado») trae el `operationId` para cancelar.
- La credencial se resuelve **antes** de tocar el disco: si falta la sesión del CLI, el token OAuth o el PAT, el destino no se crea.
- Con `authMethod` distinto de `"pat"` la UI manda **solo el método** (y el `flowId`); ningún token vuelve a la interfaz ni aparece en `Debug`, en un registro o en un mensaje de error (hay tests con un `gh`/`glab` falso que lo comprueban).
- «Comprobar» (`test_credential` con `authMethod`) hace `git ls-remote --exit-code -q -- <url>` con `GIT_ASKPASS` temporal y `credential.helper=` vacío: valida sin descargar ni abrir el repositorio.

Tras cualquier mutación con éxito, Rust ya ha programado un refresco: la UI no tiene que pedirlo, recibirá `snapshot`.

### Pull requests (M8)

Pull requests (Azure DevOps y GitHub). Crate `ariadna-hosting` (`trait PullRequestProvider` con Azure DevOps y GitHub); el núcleo (`core/pr_ops.rs`) solo elige el remoto y confirma. **Estado: probado contra un servidor simulado; los endpoints reales NO están verificados** (`docs/pull-requests.md`, con el checklist para el spike con PAT reales).

- **Proveedor y remoto**: lo decide Rust, nunca la UI. Se usa `origin` si su proveedor admite PR (Azure DevOps o GitHub, incluidos GitHub Enterprise por host, `{org}.visualstudio.com` y SSH → HTTPS); si no, el primer remoto que las admita. GitLab, Bitbucket y `other`: `POLICY` («se abren en el navegador») y `pull_request_support.supported = false`.
- **Sin secretos en el IPC**: ningún comando recibe, devuelve ni guarda un token. En **cada** llamada Rust obtiene la credencial con `git credential fill` (stdin/stdout, `GIT_TERMINAL_PROMPT=0`, `GCM_INTERACTIVE=never`, entorno saneado), la usa en memoria (`zeroize`) y la suelta. Nunca aparece en `argv`, URL, registro, `Debug` ni mensaje de error (los textos del servidor se redactan). Si el helper no tiene token: `AUTH` y la UI abre el formulario de credenciales de «Clonar y PAT».
- **Red**: solo cuando la UI llama (sin sondeo; el refresco manual o a intervalo ≥ 60 s con el panel abierto lo pide la UI). TLS verificado, solo el origen del proveedor (redirecciones y enlaces `next` a otros orígenes no se siguen), timeout 30 s, respuesta ≤ 8 MiB, reintentos acotados (429 con `Retry-After` ≤ 10 s; 502/503/504 y red solo en lecturas).
- **Errores** (`ApiError`): `AUTH` (`detail` = permiso que falta si el servidor lo indica, p. ej. `pull_requests=write`), `NOT_FOUND` (en GitHub también es lo que ve un token sin acceso), `POLICY` (política o regla incumplida, o acción no permitida: el motivo del proveedor va en `message`), `CONFLICT` (409 / estado obsoleto / PR duplicada), `RATE_LIMITED` (`detail` = segundos de espera si se conocen), `NETWORK` (sin conexión, TLS, tiempo agotado, 5xx), `INVALID_REFERENCE` (petición que el proveedor no admite: voto, estrategia, hilo), `PARSE` (respuesta mal formada o por encima del tope), `IO`. `message` ya está en español.
- **Formas** (camelCase, `ui/src/lib/api/prTypes.ts`; fixtures reales de Rust en `ui/src/lib/api/fixtures-pr/`, comprobados por `pr.contract.test.ts`):
  - `PullRequestSummary { id, title, author: PrUser, sourceBranch, targetBranch, state: "active" | "completed" | "abandoned", isDraft, createdAt, updatedAt, reviewers: { user, vote, required }[], checks: { passing, failing, pending } | null, mergeStatus: "clean" | "conflicts" | "unknown", webUrl }`. `vote`: `approve`, `approveWithSuggestions`, `noVote`, `waitForAuthor`, `reject`, `comment`.
  - `PullRequestDetail` = `PullRequestSummary` + `{ description, policies: { name, status: "passing" | "failing" | "pending" | "notApplicable" | "broken", blocking: boolean | null, url }[], workItems: { id, url }[], commits: { sha, subject, author, date }[], files: PrFileChange[], sourceCommit, targetCommit, checkoutRef, isFork, autoComplete, mergeDetail }`. `description` y los comentarios son **Markdown**: se renderizan desde el AST, nunca con `{@html}`.
  - `NewPullRequest { title, description, sourceBranch, targetBranch, draft, reviewers: string[], workItemIds: number[] }` (revisores: GUID/correo en Azure DevOps, login en GitHub; work items solo Azure DevOps).
  - `ReviewThread { id, status: "active" | "resolved" | "closed", anchor: { path, line, side: "old" | "new" } | null, outdated, comments: { id, author, body, createdAt }[], canResolve }`. En GitHub los comentarios generales tienen `id` `issue:{n}`, no se anidan ni se resuelven (`canResolve: false`).
  - `CompleteOptions { strategy: "merge" | "squash" | "rebase" | "rebaseMerge", deleteSourceBranch, completeWorkItems, autoComplete, commitMessage: string | null }`.
  - `PrCapabilities { provider, votes, strategies, autoComplete, resolveThreads, workItems, draft }`: la UI ofrece solo lo que el proveedor admite (Azure DevOps: 5 votos, 4 estrategias, auto-complete y work items; GitHub: `approve`/`reject` (solicitar cambios)/`comment`, `merge`/`squash`/`rebase`).
  - `PrAction { done, detail }`: `done: false` si el usuario cancela la confirmación nativa; con `done: true`, `detail` es el estado actualizado.
- **Confirmaciones nativas** (desde Rust; la UI no manda ningún «confirmed»): abandonar/cerrar, completar (también al activar *auto-complete*) y votar `reject`/`waitForAuthor`. El diálogo nombra repo (`host/propietario/proyecto/repo`), carpeta, PR (#id y título), rama de origen y **rama destino**, y la estrategia y opciones al completar. Todo se valida **antes** de preguntar (voto o estrategia no soportados → `INVALID_REFERENCE`; PR ya no abierta → `POLICY`). Crear, comentar, resolver hilos, aprobar y reabrir no preguntan.
- **Diff**: `pull_request_diff` convierte los parches del proveedor al mismo `FileDiff` del visor (Azure DevOps lo calcula pidiendo las dos versiones de cada archivo; GitHub usa el `patch` de `pulls/{n}/files`). Los archivos sin diff (binarios, enormes, solo renombrados) van en `omitted` con el motivo.
- **Plantilla**: `pull_request_template` busca `pull_request_template.md` (sin distinguir mayúsculas) en `.azuredevops/`, la raíz y `docs/` (Azure DevOps) o `.github/`, la raíz y `docs/` (GitHub); solo ficheros regulares ≤ 64 KiB.
- **Bajar la rama de una PR** (`checkout_pull_request`): en GitHub se baja `refs/pull/N/head` del remoto de la PR (ese ref existe en el repositorio destino **también para los forks**, así que no hace falta el remoto del fork); en Azure DevOps se baja el `checkoutRef` del detalle (`refs/heads/<rama>`) del mismo remoto y, si la PR viene de un fork cuya rama no está en el destino, el error `INVALID_REFERENCE` (mensaje «añade el remoto del fork») lo dice. La rama local se llama `pr-<id>-<autor>-<rama>` (solo caracteres válidos, con tope; si no, `pr-<id>`). Sin conflictos no pregunta nada (`created: true`); si la rama local ya existe en **otro** commit, confirmación nativa antes de moverla (`updated: true`; el commit anterior queda en el reflog); si hay cambios sin confirmar que chocan, confirmación para **guardarlos en el stash** (`ariadna: cambios antes de bajar la PR #N`) y seguir. `done: false` si se cancela. El `fetch` usa el remoto del repo (credenciales del helper) y clasifica el fallo como `AUTH` o «el remoto no tiene esa referencia».
- **Push previo al crear** (`create_pull_request`): si la rama de la PR es la actual y no tiene upstream, confirmación nativa para publicarla con `git push --set-upstream <remoto de la PR> <rama>`; al aceptar se publica y luego se crea la PR. Si se cancela, la PR **no** se crea y el error es `CANCELLED` (mensaje «Se canceló la publicación de la rama…»). Las ramas con forma de fork (`usuario:rama`) y las que no son la rama actual no se tocan.
- **Nuevo error tipado**: `MissingRemoteRef` (el remoto no tiene esa referencia) se expone como `INVALID_REFERENCE` con el detalle de la referencia, para que la UI no tenga que interpretar el texto de git.
- **Pendiente (siguiente tarea)**: UI del panel de PR y «Generar título y descripción con IA».
- **Backend simulado de la UI** (`mockPr.ts`): mismos comandos, formas y errores con datos en memoria; escenarios `?scenario=pr-auth`, `pr-rate-limit`, `pr-network`, `pr-empty`.

## Ajustes (`settings.json`)

Ajustes de la aplicación, **sin ningún secreto** (los PAT no se guardan y las claves de API de la revisión van al llavero, no a la configuración). Pantalla: diálogo `SettingsDialog` (barra de título, `Mod+,` y paleta) con General, Git, Inteligencia artificial, Cuentas y credenciales y Acerca de. Los ajustes de IA (activar, perfil, proveedor, habilitar por perfil) siguen en `ai-settings.json` y se aplican al momento con `ai_update_settings`; el resto se edita como borrador y se guarda de una vez con `save_settings`.

| Comando | Argumentos | Devuelve |
|---|---|---|
| `get_settings` | – | `SettingsView { settings: Settings, load: { status: "ok" \| "missing" \| "migrated" \| "resetCorrupt", warning: string \| null }, about: { version, license: "MIT", repository, issues }, git: GitInfo \| null, gitProblem: string \| null }` |
| `save_settings` | `settings: Settings` | `SettingsView` (valida, guarda de forma atómica y aplica; ver errores) |
| `detect_git` | `path: string \| null` | `GitDetect { ok, source: "configured" \| "auto", path: string \| null, version: string \| null, problem: string \| null }`. `null` = búsqueda automática (PATH y ubicaciones conocidas); una ruta se valida **sola** (sin buscar otro git en silencio). No guarda nada |
| `git_identity` | – | `{ name: string \| null, email: string \| null }` (`user.name`/`user.email` de la config de git; solo lectura) |
| `get_cli_status` | – | `CliStatus[]` (orden Claude, Codex, Copilot): `{ id, displayName, installed, availability: "available" \| "missing" \| "failed", version, path, hint, loginCommand }`. Ejecuta `--version` de cada CLI con el resolutor de `ariadna-ai` (rutas manuales, shims `.cmd`/`node.exe`) |

`Settings` (camelCase): `{ version: 1, language: "system" \| "es" \| "en", theme: "system" \| "light" \| "dark", diffFontSize: 10..=24, gitPath: string \| null, pullRebase: boolean, profileRules: { pattern: string, profile: "personal" \| "empresa" }[], oauthGitHubClientId: string \| null, oauthGitLabClientId: string \| null }`.

- **Archivo**: `settings.json` en la carpeta de datos. Escritura atómica (tmp + `sync_all` + rename). Versionado: sin campo `version` (o anterior) se migra al esquema actual y se reescribe; una versión **futura** se trata como no legible. Los campos desconocidos se toleran.
- **Archivo corrupto** (JSON roto, tipos o valores inválidos, versión futura, ilegible): **no impide arrancar**. Se renombra a `settings.json.bak`, se usan los valores por defecto y `get_settings.load = { status: "resetCorrupt", warning }`; la UI muestra el aviso (banner en Ajustes y aviso al arrancar). El aviso vale para esa ejecución.
- **Validación estricta** (errores `PARSE` con el campo en `detail`): `language` ∈ `system` \| `es` \| `en` (se recorta y pasa a minúsculas; un archivo sin el campo se migra a `es`, el idioma con el que nació la app); `diffFontSize` entero 10–24; `gitPath` absoluta, ≤ 1024 caracteres, sin NUL (vacía = automática); `oauthGitHubClientId`/`oauthGitLabClientId`: opcionales, ≤ 200 caracteres, solo `[A-Za-z0-9._-]` (vacío = `null`, y entonces OAuth no aparece al clonar); `profileRules` ≤ 50, patrón normalizado (minúsculas, sin `/` final) con forma `host[/propietario[/proyecto[/repo]]]`, solo `[a-z0-9._-~/]`, sin esquema ni usuario, host con punto, sin segmentos vacíos, **sin duplicados**. Nada se guarda si algo falla.
- **Ruta de git**: al cambiar `gitPath`, `save_settings` la valida con el localizador (versión mínima incluida) y rechaza con `GIT_NOT_FOUND` si no sirve. Si es válida, el motor usa ese git en las pestañas que se abran **desde ese momento** (las abiertas conservan el anterior hasta reabrirlas) y se emite `tabs-changed` con el nuevo `git`/`gitProblem`. Vacía = detección automática. Al arrancar manda la ruta guardada; si ya no sirve se usa la detectada y `load.warning` lo dice.
- **`pull`**: el argumento `rebase` es ahora **opcional** (`null`/omitido = ajuste `pullRebase`); si se envía, manda sobre el ajuste.
- **Reglas repo → perfil (D16)**: al generar con IA (`ai_state`, `ai_preview_context`, `ai_generate_commit_message`) Rust toma el remoto de la pestaña (`origin`, o el primero), lo normaliza con `ariadna-hosting` (Azure DevOps y sus formas SSH → `dev.azure.com`) y compara **por segmentos**; gana la regla más específica. Si hay coincidencia, el perfil de la regla manda sobre el perfil elegido en Ajustes y `AiState.profile.rule` lleva el patrón (ausente si no hay regla). El **consentimiento se guarda en el perfil de la regla**, no en el «activo». Reglas por defecto: `dev.azure.com` → Empresa, `github.com` → Personal. Empresa tiene Claude desactivado por defecto.
- `ai_update_settings` admite `tabId?` para que el `AiState` devuelto aplique la regla de esa pestaña; con un parche vacío es la lectura de IA que no necesita pestaña (la usa Ajustes).
- Tema y tamaño del diff: la UI los aplica al instante, los guarda en `settings.json` y arranca con lo que diga Rust (copia en `localStorage` solo para el primer pintado).

## Comandos de IA (spec §5)

La IA **solo propone**: nunca hace commit ni toca el repo. La UI **nunca** lee el diff para la IA: lo lee Rust (`staged`), lo filtra y lo envía al CLI del proveedor.

| Comando | Argumentos | Devuelve |
|---|---|---|
| `ai_state` | `tabId` | `AiState { enabled, profile: { name, kind, isolated, rule? }, choice, providers, maxContextBytes, review }` con `ProviderState { id, displayName, availability, version, hint, enabled, consented, loginCommand, sharesLogin, isolated, isolationVerified, model, models }`. `model` es el modelo guardado para el proveedor (`null` = el del CLI). `models` son los modelos conocidos del desplegable: alias documentados por Claude y Copilot, y en Codex los `slug` con `visibility == "list"` que devuelve `codex debug models` con el binario y el `CODEX_HOME` del perfil en uso (vacío si falla, sin afectar al resto del estado). `review` es la configuración del perfil activo: backend, endpoints, endpoint activo y límites; nunca contiene una clave. |
| `ai_update_settings` | `patch: { tabId?: string, enabled?: boolean, choice?: string, profile?: "personal" \| "empresa", providerEnabled?: { id, enabled }, binaryPath?: { id, path }, isolated?: boolean, maxContextBytes?: number, review?: ReviewSettings }` | `AiState` (se guarda en `ai-settings.json`, escritura atómica). `review` se guarda en el perfil seleccionado por `profile` (o el activo) y usa `{ backend: "cli" \| "anthropic" \| "openAiCompat", endpoints: [{ id, label, backend, baseUrl, model, requiresApiKey, jsonMode: "schema" \| "object" \| "none", maxOutputTokens }], activeEndpoint, maxFiles, concurrency }`. Un `http://` remoto devuelve `AI_ENDPOINT_INVALID`; HTTP solo se acepta en loopback. `concurrency` se acota a 8; con CLI el tope efectivo es 2 procesos para no saturar Codex. Los campos antiguos `maxInputTokensPerCall` y `maxTotalInputTokens` se ignoran al leer `ai-settings.json`. |
| `ai_set_api_key` | `{ profile, endpointId, key }` | `boolean`: guarda la clave en el llavero. No la devuelve y no la escribe en ajustes, eventos ni errores. |
| `ai_set_session_api_key` | `{ profile, endpointId, key }` | `boolean`: guarda la clave solo en memoria para esta ejecución. Si el llavero falla pero hay clave de sesión, se usa esa; si tampoco la hay se devuelve `AI_KEYRING_UNAVAILABLE`. `AI_API_KEY_MISSING` queda reservado para un llavero operativo sin entrada. |
| `ai_delete_api_key` | `{ profile, endpointId }` | `boolean`: borra la clave del llavero y la copia de sesión de ese perfil/endpoint. |
| `ai_test_endpoint` | `{ profile, endpointId }` | `AiEndpointTest { models: string[] }`: llama a `GET /models` en OpenAI-compatible o a un `/v1/messages` mínimo sin streaming en Anthropic. Timeout de 30 s; nunca devuelve ni registra la clave. |
| `ai_preview_context` | `tabId` | `ContextPreview { provider: string \| null, bytes: number, maxBytes: number, files: { path: GitPath, bytes: number }[], excluded: { path: GitPath, reason: "sensitive" \| "binary" \| "too-large" }[], redactions: number, recentSubjects: number }` (lo que **se enviaría**, sin enviarlo) |
| `ai_generate_commit_message` | `tabId, options: { template: string \| null, language: "auto" \| "es" \| "en", style: "plain" \| "conventional" }` | `AiCommitSuggestion { subject: string, body: string, provider: string, commandSummary: string, repoRevision: number }` |
| `ai_cancel` | `tabId` | `boolean` |
| `ai_accounts` | `request?: { tabId?: string, profile?: "personal" \| "empresa" }` | `AiAccounts { profile: { name, kind, isolated, rule? }, accounts: AiAccount[] }` (orden Claude, Codex, Copilot) con `AiAccount { provider, state: "loggedIn" \| "loggedOut" \| "unavailable", email, organization, plan, authMethod, configDir, reason }` (todo `string \| null`) |
| `ai_login` | `request: { tabId?: string, profile?: "personal" \| "empresa", provider: string, launch?: boolean }` | `AiLoginInfo { provider, profile, command: string \| null, shell: "posix" \| "cmd", configDir: string \| null, isolated, sharesLogin, launched, verified, note: string \| null }` |
| `ai_generate_pull_request` | `tabId, options?: { base?: string \| null, template?: string \| null, language?: "auto" \| "es" \| "en" }` | `AiPullRequestSuggestion { title, body, provider, commandSummary, repoRevision, base, head, commitCount }` |
| `ai_resolve_conflict` | `tabId, path: GitPath` | `AiConflictSuggestion { path: GitPath, content: string, rationale: string \| null, provider: string, commandSummary: string, repoRevision: number }`: el archivo **completo** resuelto, sin escribir nada |
| `ai_commit_report` | `tabId, sha: string, selection?: AiRunSelection \| null` | `AiCommitReport { markdown, sha, subject, provider, commandSummary, filesChanged, repoRevision }`: informe de cambios de ese commit (solo propuesta; no escribe nada). No aplica el tope de contexto `max_context_bytes`. |
| `save_commit_report` | `tabId, fileName: string, markdown: string` | `SavedReport { path, bytes }`: escribe `<repo>/informes-cambios/<fileName>` (nombre validado, nunca sobrescribe → `CONFLICT`) |
| `pr_conflicts` | `tabId, id: number` | `PrConflicts { number, base, head, baseSha, headSha, files: PrConflictFile[], truncated, tab }` con `PrConflictFile { path, ours, theirs, base, binary }`: `git fetch` + `git merge-tree`, sin tocar el árbol de trabajo |
| `ai_pr_conflict_options` | `tabId, id: number, path: string` | `AiPrConflictOptions { path, options: PrConflictOption[], provider, commandSummary, repoRevision }` con `PrConflictOption { title, content, rationale }`: hasta 3 alternativas, solo propuesta |
| `pr_apply_conflicts` | `tabId, id: number, resolutions: [{ path, content }]` | `PrConflictApplied { done, branch, files, mergeReady }`: **confirmación nativa**; checkout de la rama de la PR, merge de la base, ficheros escritos y preparados. No hace commit ni push |

Reglas:
- `AiRunSelection` (opcional; `null` = ajustes guardados): `{ provider: string | null, model: string | null, effort: "low" | "medium" | "high" | null }`. Vale solo para esa ejecución y no se guarda en Ajustes. Lo usan `ai_commit_report` y `ai_review_pull_request` (`options.selection`). `provider` es `claude`, `codex` o `copilot`; si se elige `model`, hace falta `provider` (salvo en la revisión con endpoint HTTP, donde solo se usan `model` y `effort`). Un modelo no válido devuelve `INVALID_MODEL`. En HTTP el esfuerzo se traduce a `output_config.effort` (Anthropic) o `reasoning_effort` (compatible con OpenAI), sin verificar. Sin esfuerzo no se envía ningún parámetro nuevo.
- Genera el mensaje a partir del **diff preparado (staged)**. Sin nada preparado: `AI_NO_STAGED_CHANGES`.
- Primer uso por perfil y proveedor: Rust abre un **diálogo nativo** de consentimiento (qué se envía, a quién, tamaño). Si el usuario rechaza: `AI_CONSENT_REQUIRED`. El consentimiento se guarda por perfil y proveedor.
- `language: "auto"` imita el idioma y el estilo de los últimos commits del repo (asuntos de los últimos 20, incluidos en la vista previa).
- Se excluyen del contexto `.env*`, claves, certificados y binarios, y se redactan secretos (spec §5.1). Si **todos** los archivos preparados son sensibles: `AI_SENSITIVE_FILE`.
- `AI_NOT_LOGGED_IN` y `AI_NOT_INSTALLED` llevan en `detail` el comando que hay que ejecutar (`claude auth login`, `codex login`, `copilot login`).
- La sugerencia lleva `repoRevision`: si el repo cambió mientras la IA pensaba, la UI debe avisar de que puede estar obsoleta.
- El resultado **rellena** los campos de la UI; el usuario siempre revisa y pulsa «Crear commit».
- **Estado de verificación de los proveedores**: `ProviderId::verified_with()` devuelve la versión del CLI con la que se verificaron flags, transporte del prompt y formato de salida (`claude 2.1.319`, `GitHub Copilot CLI 1.0.112`, 2026-11-14) y `is_experimental()` es `true` **solo** para Codex. `ProviderStatus` expone `experimental` y `verified_with` para que ningún texto de la UI publique Copilot como experimental (`docs/ia-copilot.md`).

Comportamiento de `ai_generate_commit_message` (el comando que genera asunto y descripción; no existe un `propose_commit_message` aparte):
- **Contexto**: Rust lee `diff --staged` y hasta 20 asuntos recientes (`git log`); excluye sensibles, binarios y archivos que por sí solos superan el tope (`max_context_bytes`, 100 000 por defecto); redacta secretos. Si lo que queda supera el tope: `AI_CONTEXT_TOO_LARGE` sin lanzar el CLI. El informe de un commit y la revisión de PR no aplican este tope. El prompt viaja por **stdin**, nunca por argv.
- **Convención** (en el prompt): asunto imperativo ≤ 72 caracteres; en español salvo que `language`/historial reciente indiquen otro idioma o Conventional Commits (`style`); descripción en párrafos o viñetas.
- **Orden de comprobaciones y errores**: IA desactivada → `AI_DISABLED`; nada preparado → `AI_NO_STAGED_CHANGES`; todo sensible → `AI_SENSITIVE_FILE`; demasiado grande → `AI_CONTEXT_TOO_LARGE`; sin proveedor habilitado e instalado → `AI_NOT_INSTALLED` (o el error de «ningún proveedor»); consentimiento rechazado → `AI_CONSENT_REQUIRED`; el CLI tarda más de 120 s → `AI_TIMEOUT`; salida ilegible → `AI_BAD_OUTPUT`; sin sesión → `AI_NOT_LOGGED_IN`; cuota → `AI_QUOTA`; cancelada → `CANCELLED`; otro fallo del CLI → `COMMAND_FAILED`.
- **Una sola generación por pestaña**: una nueva cancela la anterior (que termina con `CANCELLED`). `ai_cancel(tabId)` y `cancel_operation(tabId, operationId)` matan el proceso hijo. Cerrar la pestaña o salir de la app también cancela.
- **Progreso**: emite `session-event` con `OperationStarted { operationId, label: "IA: mensaje de commit" }` al empezar y `OperationFinished { ok, error }` al terminar (con `error` si falló o se canceló).
- **Nunca aplica nada**: no hace commit, no prepara ni descarta archivos. No se registran ni el prompt ni el diff.
- **Interfaz** (`CommitBar`): botón ✨ «Generar con IA» junto al asunto y atajo `Mod+Shift+G` (`ai.generate`, también en la paleta). Inactivo con tooltip si no hay nada preparado. Mientras genera: spinner, botón «Cancelar» (y `Esc`), campos en solo lectura. Si hay texto previo no se pierde: aviso «Propuesto por <proveedor>» con **Deshacer**. IA desactivada o `AI_CONSENT_REQUIRED`: aviso con acción que abre el diálogo de consentimiento y ajustes (`AiConsentDialog`: qué se envía y a quién, perfil Personal/Empresa, proveedor Auto/Claude/Codex/Copilot, activar/desactivar). El diálogo nativo de Rust sigue confirmando el primer envío por perfil y proveedor.

### Perfiles con sesión aislada, cuenta activa e inicio de sesión (M6, alpha.2)

**Aislamiento de la sesión por perfil y proveedor (D16).** Cada perfil tiene `isolated`: `true` = cada CLI que lo permita usa su propio directorio de configuración `<datos de Ariadna>/ai-profiles/<personal|empresa>/<proveedor>` (variable `CLAUDE_CONFIG_DIR` o `CODEX_HOME`, que Rust fija en el entorno del hijo; el directorio se crea al usarlo). Por defecto **Empresa aísla y Personal no**: Personal conserva la sesión normal del CLI para que nadie pierda su login al actualizar; activar `isolated` en Personal le da su propio directorio, distinto del de Empresa. `ai_update_settings({ isolated })` cambia el aislamiento del perfil activo. Lo aplican el mensaje de commit, la descripción de PR, la consulta de cuenta y el login.
- **Claude**: aislamiento **verificado** con `claude 2.1.319` (`CLAUDE_CONFIG_DIR` vacío → `claude auth status` devuelve `loggedIn: false` y `configDirectory` con ese directorio).
- **Codex**: `CODEX_HOME` según la documentación, **NO verificado** (CLI no instalado en la máquina de desarrollo). `ProviderState.isolationVerified = false` y la UI lo dice.
- **Copilot**: **verificado que no se puede aislar el login** (`copilot 1.0.112`, 2026-11-14): `COPILOT_HOME` mueve configuración y estado, pero el token OAuth vive en el almacén de credenciales del sistema y la sesión sigue activa con un `COPILOT_HOME` vacío. Se queda **comparte login entre perfiles**: `ProviderState.sharesLogin = true`, la UI lo avisa en Ajustes y en el login, y Ariadna solo controla si se permite el proveedor, no con qué cuenta. `COPILOT_HOME` **no se inyecta** (daría a entender un aislamiento que no existe).

**Argumentos por proveedor (`crates/ariadna-ai/src/commands.rs`, único módulo que los conoce).** El prompt va **siempre por stdin**; ningún dato del repo (rama, ruta, mensaje) aparece en `argv`. El esfuerzo opcional (SPIKE, **sin verificar** en los tres proveedores) se traduce a: Claude `--effort <low|medium|high>`; Codex `-c model_reasoning_effort=<low|medium|high>` antes del marcador `-`; Copilot `--effort <low|medium|high>`. Sin esfuerzo elegido no se añade ningún argumento.
- **Claude** (`claude 2.1.319`): `-p --output-format json --tools "" --strict-mcp-config --disable-slash-commands --no-session-persistence --permission-mode plan`.
- **Codex**: `exec --json --sandbox read-only --skip-git-repo-check -` (**NO VERIFICADO**: CLI no instalado). Para los modelos visibles del desplegable se usa `debug models` con el binario y el `CODEX_HOME` del perfil en uso.
- **Copilot** (`copilot 1.0.112`, verificado el 2026-11-14): `--output-format json --no-ask-user --disable-builtin-mcps --disable-client-telemetry --deny-tool shell write read url memory task --available-tools ariadna-no-tools --no-auto-update`, **sin `-p`**. Con stdin canalizado (no TTY) y sin `--prompt`, el CLI usa el texto de stdin como prompt: es la única forma verificada. **`-p -` no sirve**: manda el literal «-» al modelo, que entonces se pone a explorar el directorio con herramientas (se le vio leer el propio fichero del prompt). El modelo no ve ninguna herramienta: `--available-tools` con un nombre inexistente deja el catálogo vacío (la lista sin valores la ignora) y `--deny-tool` es la segunda barrera (`shell`, `write`, `read`, `url`, `memory`, `task`). Comprobado pidiéndole ejecutar shell y escribir un fichero: cero llamadas a herramientas y el fichero no se crea. `--no-auto-update` evita que una generación descargue una versión nueva del CLI. La salida es **JSONL**: el texto final está en `assistant.message.data.content`, los errores en `session.error` y el cierre en `result.exitCode`; el resto (`session.start`, `assistant.idle`, `assistant.message_delta`, `session.usage_checkpoint`…) se ignora. La nota de transparencia lleva las peticiones premium y los tokens que declara el CLI.

**`ai_accounts`** (RF-IA12) ejecuta el subcomando de estado del propio CLI con el entorno del perfil; **no lee** `.credentials.json`, llaveros ni variables. Solo Claude lo expone de forma verificada (`claude auth status --json`: `loggedIn`, `email`, `orgName`, `subscriptionType`, `authMethod`, `configDirectory`; el CLI sale con código 1 sin sesión pero imprime igualmente el JSON). Del resto solo se propagan esos campos (sin `orgId` ni nada más), sin caracteres de control y acotados a 200. Codex y Copilot devuelven `state: "unavailable"` con `reason` y **no se lanza ningún proceso**: se comprobó que `copilot help` no tiene subcomando de cuenta ni de estado de sesión (`app`, `login`, `init`, `config`, `update`, `version`, `workflow`, `sessions`, `memories`, `plugin`, `mcp`, `skill`, `instruction`, `lsp`, `sandbox`, `completion`). Sin `profile`, el perfil sale de la regla repo → perfil de `tabId` y, si no, del activo. Un perfil desconocido: `PARSE`.

**`ai_login`** prepara el inicio de sesión **oficial** del CLI con el entorno del perfil; Ariadna nunca pide ni ve credenciales. Con `launch: false` solo devuelve `command` (listo para copiar: `CLAUDE_CONFIG_DIR='…' claude auth login` en POSIX, `set "CLAUDE_CONFIG_DIR=…" && claude auth login` en `cmd.exe`). Con `launch: true` escribe un script de arranque `login-<proveedor>.command|.cmd` en `ai-profiles/<perfil>/` y abre una terminal: `cmd /c start` en Windows y `open` (Terminal.app) en macOS; en otros sistemas no se abre nada. El script solo contiene constantes y la ruta del perfil (nada del repo), elimina las variables prohibidas de RF-IA3 (`ANTHROPIC_API_KEY`…) y fija el directorio aislado. Si un valor no se puede entrecomillar con seguridad (en `cmd.exe`: `"`, `%`, `^`, `!`, saltos de línea) o no se puede abrir la terminal, **no se lanza nada**: `launched = false`, `command` puede ser `null` y `note` explica el motivo para que la UI muestre el comando. Errores: proveedor no instalado → `AI_NOT_INSTALLED` (con el comando en `detail`); desactivado en el perfil → `AI_DISABLED`; proveedor o perfil desconocidos → `PARSE`. `verified = true` solo para Claude (`claude auth login`); `codex login` y `copilot login` no están verificados: en Copilot se comprobó que el subcomando existe y que `--with-token` procesa el token, pero el flujo OAuth del navegador no se ha recorrido a mano (2026-11-14, `copilot 1.0.112`).

**`ai_generate_pull_request`** (backend de M8; todavía sin pantalla de PR) propone `title` y `body` (Markdown) a partir de la rama actual, sus commits y el diff **contra el ancestro común** con la base (`git merge-base`), de solo lectura. La base es `options.base` o, si falta, `origin/HEAD`, `origin/main`, `origin/master`, `main`, `master` (la primera que exista y no sea la propia rama). `base` solo admite caracteres de nombre de referencia (sin `..`, espacios ni `-` inicial): si no, `PARSE`; Rust resuelve la base a un SHA y el resto de comandos usan solo SHAs. Se envían hasta 50 commits (asunto y cuerpo, más antiguos primero) y el diff, **siempre por stdin**. Mismas garantías que el mensaje de commit: exclusión de sensibles y binarios, redacción de secretos también en mensajes de commit y nombres de rama, tope de contexto, consentimiento por perfil y proveedor (el diálogo nombra «pull request»), cola de IA, una generación por pestaña, cancelación y `session-event` (`IA: descripción de PR`). **Solo propone**: no crea la PR, no hace commit ni toca el repo. Errores añadidos: `AI_BASE_NOT_FOUND` (sin base utilizable o sin historia común) y `AI_NO_BRANCH_CHANGES` (la rama no aporta commits ni cambios); el resto como `ai_generate_commit_message` (`AI_DISABLED`, `AI_CONSENT_REQUIRED`, `AI_SENSITIVE_FILE`, `AI_CONTEXT_TOO_LARGE`…).

**Interfaz.** `ProposalSheet` es la hoja de propuesta reutilizable (modal con foco atrapado, `Esc` cierra): proveedor, perfil, cuenta (o «Cuenta no disponible»), asunto/título y descripción editables y cuatro acciones: **Copiar** (lo que se ve, incluido lo editado), **Usar** (escribe en los campos; nunca hace commit), **Regenerar** (otra propuesta sin cerrar la hoja; conserva el «antes» original) y **Descartar** (restaura el texto de antes de la IA). En `CommitBar` el aviso «Propuesto por …» gana el botón «Ver propuesta»; el flujo anterior (campos rellenos + «Deshacer») no cambia. Regenerar solo reescribe los campos si aún contenían la propuesta anterior; si el usuario los tocó, decide «Usar». En Ajustes → Inteligencia artificial: casilla «Sesión propia para este perfil», insignia por proveedor (sesión propia / normal / comparte sesión) con su aviso, la cuenta activa, el botón «Iniciar sesión» (muestra el comando con el entorno del perfil y «Abrir terminal») y «Actualizar cuentas».

### Revisión de pull requests con IA (alpha.18)

> Diseño y decisiones: `docs/plans/ai-pr-review-azure-devops.md` (solo Azure DevOps de
> momento; la IA **solo propone**, nada se publica sin una acción explícita). Motor en el
> crate `ariadna-review`, orquestación en `src-tauri/src/core/pr_review_ops.rs`.

| Comando | Argumentos | Devuelve |
|---|---|---|
| `ai_review_pull_request` | `tabId, id: number, options?: { includeNits: boolean, minSeverity: "critical" \| "major" \| "minor" \| "nit", language: string \| null, customInstructions?: string \| null, selection?: AiRunSelection \| null }` | `AiReviewReport` — informe completo de la revisión (veredicto de checks, síntesis, walkthrough por fichero y comentarios por línea ya validados y anclados al diff; ver forma abajo) |
| `ai_review_cancel` | `tabId` | `boolean` — cancela la ranura «review» de esa pestaña (mata procesos CLI y aborta peticiones); no toca las generaciones de commit de la misma pestaña |
| `ai_review_get` | `tabId, id: number` | `AiReviewReport \| null` — último informe persistido de esa PR, sin volver a llamar a la IA; lleva `stale: true` cuando la PR avanzó a otro `sourceCommit` |
| `ai_review_forget` | `tabId, prId?: number \| null` | `number` — informes guardados borrados (de esa PR o de todas las del remoto) |

Forma de `AiReviewReport` (camelCase; `id` de comentario = hash estable de
`(path, startLine, category, title)`, la clave de idempotencia al publicar):

```ts
{
  id: string;                       // "pr-<prId>-<sourceCommit>"
  prId: number;
  sourceCommit: string;             // si la PR avanza, el informe queda obsoleto
  iterationId: number | null;
  createdAt: number;                // epoch ms
  backend: string;                  // "cli:claude" | "cli:codex" | "cli:copilot"
  partial: boolean;                 // cancelada o con bloques fallidos: incompleto
  stale: boolean;                   // solo ai_review_get: sourceCommit antiguo
  checks: {
    status: "pass" | "fail" | "pending" | "unknown";
    azure: PolicyCheck[];           // tal como llegan del proveedor
    builds: { id: number; name: string; status: CheckStatus; url: string | null; failedTask: string | null }[];
    local: { id: string; name: string; status: "pass" | "fail" | "pending" | "unknown"; detail: string | null }[];
    aiBlocking: number;             // hallazgos critical + major de la IA
  };
  synthesis: {
    summary: string;                // Markdown (render AST, nunca {&#64;html}); máximo 6000 caracteres
    riskLevel: "low" | "medium" | "high";
    intentMatches: "yes" | "partial" | "no" | "unknown";
    intentNotes: string | null;
    walkthroughGroups: { title: string; paths: string[] }[];
    missingTests: { area: string; why: string }[];
    highlights: string[];
  };
  files: { path: string; walkthrough: string; changeKind: string | null; additions: number | null; deletions: number | null; status: "reviewed" | "failed" | "truncated" }[];
                                     // incluye los omitidos, con su motivo en `walkthrough`; walkthrough máximo 4000 caracteres por bloque
  comments: AiReviewComment[];
  stats: { files: number; blocks: number; inputTokens: number; outputTokens: number; durationMs: number; truncated: boolean };
  excluded: string[];               // sensibles + ignorados: no se enviaron al modelo
}
```

`AiReviewComment` (el mismo del evento `partialComments`): `{ id, path, side: "new" |
"old", startLine: number | null, endLine: number | null, anchor: { path, line, side } |
null, onContext: boolean, category, severity, title, body, suggestion?: { replacement,
language? } | null, confidence }`. `anchor`/`startLine`/`endLine` son `null` cuando la
línea citada no estaba en el diff (comentario general del fichero); nunca se ancla mal.

Comportamiento:

- Flujo de `ai_review_pull_request`: `get_pull_request` → `diff` → (Azure DevOps) detalle
  de los work items enlazados, políticas, builds de `refs/pull/{id}/merge` (con la primera
  tarea fallida de su timeline) y estados de la PR → pipeline de `ariadna-review`
  (excluye sensibles/ignorados, trocea, valida, ancla y sintetiza) con el CLI configurado
  (perfil, modelo y consentimiento de `AiService`, o la selección de esta ejecución) o el
  endpoint HTTP activo → informe, guardado en `pr-reviews/` por (remoto, PR). La síntesis se
  pide siempre que haya bloques, también con uno solo. La revisión no aplica el tope de
  contexto `max_context_bytes` ni tiene tope total de tokens de entrada. Requiere un proveedor
  con `capabilities.ai_review` (solo Azure DevOps hoy): si no, `POLICY`.
- **Degradación honesta**: si el detalle de work items falla por permisos (401/403,
  `AUTH`), la revisión sigue con los enlaces básicos del detalle. Sin `Build (Read)`, el
  veredicto queda `unknown` (cuando nada anterior lo decide) y `checks.local` incluye
  `builds-unknown` con el motivo. Los estados externos viajan como `PolicyCheck` con
  `kind: "Status"` dentro de `checks.azure` y cuentan para el veredicto (fallido → `fail`,
  pendiente → `pending`). Si la consulta falla (401/403/404 o respuesta inválida), el
  veredicto queda `unknown` y `checks.local` incluye `statuses-unknown` con el motivo; una
  lista vacía válida no cuenta y puede dar `pass`. El error `AI_REVIEW_TOO_LARGE` queda
  reservado en el motor: la app fija el tope total de tokens de entrada en el máximo
  (`u32::MAX`), así que no se dispara por tokens; se conservan el máximo de ficheros y la
  concurrencia.
- La revisión corre en su **propia ranura de cancelación** (plan §3.9): no pisa ni es
  pisada por el «Generar mensaje de commit» de la misma pestaña (`ai_cancel` solo toca la
  ranura de generaciones). Cerrar la pestaña o salir de la app cancela todas las ranuras,
  y `cancel_operation(tabId, operationId)` encuentra la operación en la ranura que sea.
- **Cancelación a mitad**: la promesa se resuelve con el informe parcial (`partial: true`,
  lo revisado hasta entonces) y el evento `finished` llega con `ok: false` y el aviso
  informativo `AI_REVIEW_PARTIAL`; el token mata el proceso CLI en vuelo (no quedan hijos
  vivos). Un informe cancelado **no se persiste**: no pisa el último completo.
- `minSeverity` filtra los hallazgos por debajo de esa severidad (recalculando los
  contadores por fichero); `language` fija el idioma de los comentarios y `null` usa el de
  la UI (ajuste Idioma; decisión 5 de §8.4).
- Además del evento de progreso, se mantienen `OperationStarted/Finished` en
  `session-event` (etiqueta «IA: revisión de PR») para la barra de operaciones.

Errores propios (además de los del resto de la IA: `AI_DISABLED`, `AI_CONSENT_REQUIRED`,
`AI_QUOTA`…):

- `AI_REVIEW_TOO_LARGE`: reservado en el motor (`ariadna-review`) para el tope total de
  tokens de entrada; la revisión lanzada desde la app no lo aplica, pero si el motor lo
  devolviera no se envía nada al proveedor.
- `AI_REVIEW_PARTIAL`: **informativo, no aborta** — la revisión quedó incompleta
  (cancelada o con bloques fallidos); viaja en el evento `finished`, no como rechazo de la
  promesa (que devuelve el informe parcial). Su `detail` resume cuántos bloques fallaron y
  por qué (timeout, error de CLI con código de salida, límite de peticiones, respuesta HTTP,
  JSON inválido), con la salida redactada y truncada.
- `AI_REVIEW_STALE` está representado por el campo `stale: true` de `ai_review_get` (la UI
  también puede deducirlo comparando `sourceCommit` con el de la PR abierta); no se lanza
  como error para no impedir leer el informe guardado.
- Salida del modelo no validable → `AI_BAD_OUTPUT`; fallo del backend durante la revisión
  → `COMMAND_FAILED`; cancelada antes de validar nada → `CANCELLED`.

**Evento `ai-review-progress`** (unión discriminada por `kind`, camelCase; el informe
completo llega como respuesta de `ai_review_pull_request`/`ai_review_get`):

| `kind` | Campos | Cuándo |
|---|---|---|
| `phase` | `phase: "collect" \| "checks" \| "review" \| "synthesis" \| "done"` | Cambio de fase del pipeline |
| `fileStarted` | `paths: string[], done: number, total: number` | Empieza el bloque de esos ficheros (las rutas del bloque que va al modelo; hasta la primera respuesta `total` es 0) |
| `fileDone` | `paths, done, total` | Bloque revisado (sus comentarios llegan en `partialComments`) |
| `fileFailed` | `paths, done, total` | Bloque fallido; la revisión sigue con el resto |
| `partialComments` | `comments: AiReviewComment[]` | Comentarios validados y anclados de un bloque |
| `tokens` | `input: number, output: number` | Tokens consumidos hasta el momento (estimación local: en CLI no hay streaming) |
| `finished` | `ok: boolean, error?: ApiError` | Fin de la revisión (con `AI_REVIEW_PARTIAL` como aviso si quedó incompleta); también en error |

Todos los `kind` llevan además `tabId` y `reviewId` (uno nuevo por cada
`ai_review_pull_request`). `AiReviewComment` es la proyección IPC del `ReviewComment` de
`ariadna-review` descrita arriba. Los eventos nunca llevan el diff ni el prompt.

## Ventana

- Windows y Linux: ventana **sin decoraciones** del sistema; la UI dibuja los controles (minimizar, maximizar/restaurar, cerrar) con `@tauri-apps/api/window` y una región arrastrable (`data-tauri-drag-region`).
- macOS: barra de título integrada (`titleBarStyle: "Overlay"`, `hiddenTitle`); la UI deja hueco a la izquierda para los semáforos.
- La configuración es por plataforma (`tauri.windows.conf.json`, `tauri.linux.conf.json`, `tauri.macos.conf.json`) y las capabilities de ventana se limitan a `core:window:allow-minimize|toggle-maximize|close|start-dragging|is-maximized` (más `core:default` y `dialog:default`; ningún `opener:*`).
- **Tamaño mínimo 980×640** (`minWidth`/`minHeight` en las cuatro configuraciones; tamaño inicial 1280×800). Lo comprueba el test `window_config`.
- **macOS**: `trafficLightPosition { x: 16, y: 13 }` sitúa los semáforos centrados en la barra de 40 px (`--titlebar-h`); la UI deja 68 px de hueco (`.mac-inset`) más el relleno de la barra. **No verificado a ojo en macOS** (solo hay CI de compilación): comprobar que los semáforos no pisan la marca ni la primera pestaña y que el arrastre funciona en el hueco.

### Menú nativo y atajos

El menú es **dato** (`core/menu.rs`, `app_menu(mac)`) y la capa Tauri lo construye: Archivo (Abrir repositorio… `⌘/Ctrl+O`, Clonar… `⌘/Ctrl+Mayús+O`, Nueva pestaña `⌘/Ctrl+T`, Cerrar pestaña `⌘/Ctrl+W`; en Windows/Linux también Ajustes… y Salir), Editar (deshacer, rehacer, cortar, copiar, pegar, seleccionar todo), Ver (Refrescar `⌘/Ctrl+R`, Paleta de comandos `⌘/Ctrl+K`, pantalla completa), Ventana (minimizar, zoom, pestaña siguiente/anterior `Ctrl+Tab`/`Ctrl+Mayús+Tab`) y Ayuda (documentación e incidencias, enlaces fijos que pasan por `validate_external_url`). macOS añade el menú «Ariadna» (Acerca de, Ajustes… `⌘,`, ocultar, Salir `⌘Q`).

- **Solo macOS adjunta el menú** (barra de menús del sistema). En Windows y Linux la barra de título es la de la interfaz y una barra nativa la duplicaría: no se adjunta y las mismas acciones están en los atajos y en la paleta. Sin verificar en una ventana real de Windows/Linux (decisión de diseño, no probada visualmente).
- **Un solo registro de atajos**: cada elemento propio lleva el **id del registro** (`ui/src/lib/shortcuts/registry.ts`) y su acelerador es el mismo combo (`Mod` → `CmdOrCtrl`). Al pulsarlo, Rust emite `menu-action { id }` y la UI lo ejecuta con `runMenuAction(id)`, que ignora el eco si la misma tecla acaba de ejecutarlo (250 ms; nunca se ejecuta dos veces). El test de Rust genera `ui/src/lib/api/fixtures/menu.json` (falla si cambia sin regenerar) y Vitest comprueba que cada acelerador coincide con el registro. Salir (`app.quit`) y los enlaces de ayuda los resuelve Rust: salir sigue el mismo camino que cerrar la ventana (confirma trabajo pendiente).
- «Mover pestaña» (`Alt+Mayús+←/→`) **no** está en el menú: en macOS un acelerador de menú impediría «seleccionar por palabras» en los campos de texto. Además el atajo se ignora cuando el foco está en un campo de texto fuera de la barra de pestañas.
- `⌘/Ctrl+R` se **consume siempre** (sin repo abierto no hace nada): si no, la WebView recargaría la página y perdería el estado de la interfaz.
- Atajos nuevos: `repo.open` (`Mod+O`, global, también en la paleta y en el menú).

### Pestañas: tope, orden con teclado, indicadores e hibernación

- **Tope blando de 20** (spec §8): Rust avisa en `OpenResult.warning` y la UI avisa también al crear una pestaña nueva a partir de 20 (una sola vez por pestaña nueva). No impide abrir más.
- **Reordenar**: ratón (arrastrar) o teclado (`Alt+Mayús+←/→`, atajo global `tab.moveLeft`/`tab.moveRight`; las flechas sin modificador solo mueven el foco entre pestañas). Persiste con `reorder_tabs`.
- **Indicadores** (`TabInfo`): rama, nº de cambios, nº de conflictos, ocupado y `missing`, accesibles en el nombre de la pestaña. Las pestañas ocultas muestran el último contador conocido; se corrige al activarlas (spec §8: el sondeo ligero cada 60 s queda para después).
- **Hibernación**: Rust ya libera el vigilante de las pestañas no activas y las refresca al activarse (ver «Vigilancia de archivos»). La UI, además, tras **10 minutos** oculta (`HIBERNATE_AFTER_MS`, revisión cada minuto) libera el `Snapshot` y el historial cargado (commits, grafo, diffs) de la pestaña (`TabState.hibernate()`); conserva borrador del commit, panel y contadores. Una pestaña hibernada **ignora** los `snapshot` que lleguen; al activarse se rehidrata (`load()`; Rust refresca además al activar). No hiberna con operación en curso, commit/IA en marcha, conflictos o integración en curso (hay ediciones sin aplicar).

## Eventos (Rust → UI)

| Evento | Carga |
|---|---|
| `snapshot` | `{ tabId, snapshot: Snapshot }` |
| `tab-updated` | `TabInfo` (rama, nº de cambios, ocupado…) |
| `session-event` | `SessionEvent` de `ariadna-git` (`sessionId`, `revision`, `kind`) |
| `tabs-changed` | `AppState` (abrir, cerrar, reordenar, restaurar) |
| `notice` | `{ kind: string, message: string }`: aviso no intrusivo (toast de advertencia). Hoy solo `watcherFallback`: la vigilancia nativa no pudo arrancar o desbordó (p. ej. límite de inotify) y se sondea; sale **una sola vez** por ejecución |
| `menu-action` | `{ id: string }`: elemento del menú nativo pulsado (solo macOS); `id` es un id del registro de atajos (ver «Menú nativo y atajos») |
| `clone-progress` | `{ operationId, phase: string, percent: number \| null }` (`operationId` en un rango propio, no pertenece a ninguna pestaña) |
| `ai-review-progress` | `AiReviewEvent` (progreso de la revisión de PR con IA, unión por `kind`; ver «Revisión de pull requests con IA», alpha.18) |

## Vigilancia de archivos

No hay comando: la vigilancia es interna de Rust y solo se manifiesta como `snapshot` / `tab-updated`.

- **Qué vigila**: solo la pestaña **activa** (las demás liberan su vigilante y se refrescan al activarse). El worktree de forma recursiva y `.git/{HEAD,index,MERGE_HEAD,CHERRY_PICK_HEAD,REVERT_HEAD,REBASE_HEAD,packed-refs,shallow,config}`, `.git/refs/**`, `rebase-merge/`, `rebase-apply/` y `sequencer/`. Se ignoran `.git/objects`, `.git/logs`, `*.lock`, `node_modules`, `target`, `dist`, `.svelte-kit`, `.vs` y similares, y temporales de editor (`*.swp`, `*~`, `.#*`, `.DS_Store`). `bin`, `obj` y `packages` (compilación de .NET/NuGet) solo se ignoran si git los ignora (`git check-ignore`, una vez por carpeta), porque `bin/` también puede llevar scripts versionados. En Linux el tope de carpetas vigiladas (8.192) es uno para toda la vida del vigilante, y mientras dura un refresco los eventos nuevos solo dejan un aviso pendiente, no una cola.
- **Debounce**: 300 ms de silencio, con tope de 2 s desde el primer evento; luego se pide el refresco coalescido de la sesión.
- **Respaldo**: si no arranca, desborda, o el sistema de archivos no emite eventos (UNC en Windows; 9p/drvfs/NFS/CIFS en Linux, p. ej. `/mnt/c` en WSL), se sondea cada 2,5 s solo con la ventana enfocada (`WindowEvent::Focused` en Rust). Un fallo inesperado emite `notice`; los entornos conocidos sin eventos sondean sin avisar.
- **Foco**: al recuperar el foco, Rust y la UI (`window` `focus` → `refresh(tabId)`) refrescan la pestaña activa.

## Verificación del contrato

- `src-tauri` genera **fixtures JSON reales** (salida del motor sobre repos git temporales) en `ui/src/lib/api/fixtures/` mediante un test, y falla si cambian sin regenerarlos.
- `ui` tiene tests (Vitest + `svelte-check`) que cargan esos fixtures y los comprueban contra `types.ts`, de modo que un cambio en los modelos de Rust rompe la compilación de la UI.
- La UI trae un **backend simulado** (`mockApi`) con la misma interfaz `Api`, para desarrollar y previsualizar sin Tauri y para los tests de componentes.
