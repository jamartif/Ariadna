## 1. Implementación

- [x] 1.1 Consultar los modelos visibles de Codex en `ariadna-ai`
  Añade a la crate `ariadna-ai` la consulta de `codex debug models`. En esta tarea no cambies `suggested_models` ni `src-tauri`.
  
  1. `crates/ariadna-ai/src/commands.rs`
     - Constantes `CODEX_DEBUG = "debug"` y `CODEX_MODELS = "models"`.
     - `pub fn models_args(provider: ProviderId) -> Option<Vec<OsString>>`: para Codex, `Some(["debug", "models"])`; para Claude y Copilot, `None`.
     - Añade las dos constantes a `cmd_shim_allowed_args`; si no, la consulta fallaría con un shim `.cmd` de Windows.
     - Tests: valor de `models_args` para los tres proveedores y presencia de sus argumentos en la lista blanca.
  
  2. `crates/ariadna-ai/src/parse.rs`
     - `pub fn parse_codex_models(stdout: &str) -> Vec<String>`. Usa `find_json_object` para localizar un objeto cuyo campo `models` sea un array.
     - Formato real (abreviado): `{"models":[{"slug":"gpt-reserve","display_name":"GPT-Reserve","supported_reasoning_levels":[{"effort":"low","description":"…"}],"visibility":"hide","priority":1,"upgrade":null,"model_messages":{"instructions_template":"texto muy largo\n…"}}]}`. Ignora todos los campos salvo `slug` y `visibility`.
     - Conserva solo las entradas con `visibility` exactamente igual a `"list"` y `slug` de texto que pase `is_valid_model_name`. Guarda el `slug` recortado, no `display_name`.
     - Mantén el orden y elimina duplicados conservando el primero: la UI usa el nombre como clave de un `#each` y un duplicado la rompería.
     - Una entrada mal formada se descarta sin afectar al resto. Si no hay JSON reconocible, devuelve un vector vacío.
     - Tests: un catálogo con los campos del ejemplo real (con llaves y saltos de línea dentro de `instructions_template`), `gpt-reserve` oculto y otro modelo `list`, que devuelve solo el segundo; mezcla de `list`, `hide` y `none`; entrada sin `visibility`; entrada sin `slug`; `slug` con espacios interiores o que empieza por `-`; duplicados; orden conservado; aviso de texto antes del JSON; texto que no es JSON; cadena vacía; `models` que no es un array.
  
  3. `crates/ariadna-ai/src/provider.rs`
     - Constante `MODELS_MAX_OUTPUT: usize = 8 * 1024 * 1024`, con un comentario: el catálogo incluye las instrucciones completas de cada modelo y puede superar el tope general.
     - Método propio de `CliProvider` (no del trait `AiProvider`): `pub async fn visible_models(&self, config_dir: Option<&Path>) -> Vec<String>`.
     - Sigue el patrón de `account`: argumentos con `models_args` (si es `None`, devuelve vacío sin lanzar nada), `resolve`, `CallDir::create`, `CallContext` con `config_dir`, `spec`, tiempo máximo `version_timeout` y sin stdin. Aplica `.max_output_bytes(MODELS_MAX_OUTPUT)` al `ProcessSpec`.
     - Devuelve vacío ante cualquier error, `timed_out`, `cancelled`, `truncated` o código de salida distinto de 0. En otro caso, `parse_codex_models(&out.stdout_lossy())`. No registres la salida.
  
  4. `crates/ariadna-ai/src/bin/fake_cli.rs`
     - Antes de leer stdin: si el modo es `codex`, los argumentos son exactamente `debug models` y el comportamiento es `ok`, llama a `dump(&args, "")`, imprime `FAKE_REPLY` o, si falta, un catálogo por defecto con un modelo `list` y otro `hide`, y termina con código 0. Los demás comportamientos (`exit:<n>`, `garbage`, `sleep`…) siguen por el camino actual.
     - Actualiza el comentario inicial del archivo.
  
  5. `crates/ariadna-ai/tests/cli.rs`
     - Codex con respuesta correcta: devuelve solo los visibles; el volcado muestra `argv` igual a `["debug","models"]`, stdin vacío y `CODEX_HOME` igual al directorio pasado; la carpeta sandbox queda vacía.
     - Lista vacía con `exit:3`, con `garbage`, con `sleep` y `version_timeout` de 400 ms, y con un binario inexistente.
     - Una respuesta válida de más de 1 MiB (campo extra largo en una entrada) se lee bien. Si pasarla por `FAKE_REPLY` supera el límite de tamaño del entorno del sistema, haz que el CLI falso la genere con un comportamiento nuevo, por ejemplo `models-big`.
     - Claude y Copilot devuelven vacío y no lanzan ningún proceso.
  
  Verificación: `cargo test -p ariadna-ai`.

- [ ] 1.2 Usar esos modelos en el estado de IA y retirar la lista fija
  Requiere `CliProvider::visible_models(config_dir: Option<&Path>) -> Vec<String>` de la tarea anterior.
  
  1. `crates/ariadna-ai/src/models.rs`
     - En `suggested_models`, la rama `ProviderId::Codex` devuelve `&[]`. No cambies Claude ni Copilot.
     - Actualiza los comentarios: los modelos de Codex salen de `codex debug models` y no hay lista de respaldo.
     - En el test `cada_cli_ofrece_modelos_validos`, exige al menos un modelo solo para Claude y Copilot, y comprueba que la lista fija de Codex está vacía.
  
  2. `src-tauri/src/core/ai.rs`
     - `compose_state` recibe un parámetro más, `codex_models: &[String]`. Para Codex, `models` es esa lista; para Claude y Copilot sigue siendo `suggested_models`. Ajusta todos sus llamadores.
     - En `ai_state_now`, tras obtener `st` con `snapshot_with(rule)`, calcula el directorio con `ensure_config_dir(&st, st.active_profile, ProviderId::Codex)` y crea el proveedor con `provider(ProviderId::Codex, &st)`. Ejecuta `ai_availability(&st)` y `visible_models(dir.as_deref())` en paralelo con `tokio::join!`.
     - No metas la consulta en `ai_availability`: también la usa `get_cli_status` en `src-tauri/src/core/settings.rs`, que no necesita modelos.
     - Un fallo de la consulta no cambia `availability`, `hint` ni el resultado de `ai_state` o `ai_update_settings`.
     - Actualiza el comentario de `AiProviderState.models` en `src-tauri/src/core/api.rs`.
  
  3. `src-tauri/src/core/tests/ai.rs` (el CLI falso es un script `sh`)
     - Añade un ayudante que escriba un `codex` falso ejecutable: responde a `--version`; con `debug models` guarda el valor de `CODEX_HOME` en un archivo y ejecuta el cuerpo que reciba el test. Configúralo con `BinaryPathPatch { id: "codex", .. }`.
     - Catálogo con modelos `list` y `hide`: `ai_state` devuelve en Codex solo los visibles y en orden; Claude conserva `sonnet`.
     - Si `debug models` sale con código 1: `models` de Codex vacío, `availability` sigue en `available` y `ai_state` no falla.
     - Codex sin instalar: `models` vacío.
     - Perfil Empresa: `CODEX_HOME` es `profiles_dir()/empresa/codex`. Perfil Personal sin aislar: Ariadna no fija ese directorio.
     - Un modelo de Codex guardado que no está en el catálogo se conserva en `model`.
  
  4. Interfaz. No cambies los componentes en esta tarea: ya funcionan con `models` vacío. Mantén los modelos de `mockApi.ts`, que son datos de demostración.
     - `ui/src/lib/i18n/es.settings.ts`, `settings.ai.modelHint`: «Modelo que usará {name}. Si no aparece en la lista, elige «Otro…» y escribe su nombre.»
     - `ui/src/lib/i18n/en.settings.ts`, misma clave: «Model {name} will use. If it is not in the list, choose “Other…” and type its name.»
     - Actualiza el comentario de `models` en `ui/src/lib/api/types.ts`.
     - `SettingsDialog.test.ts`: con `models: []` en Codex, las opciones son exactamente `''` y `__other`, y «Otro…» permite guardar `o3`. Consigue la lista vacía envolviendo tanto `api.aiState` como `api.aiUpdateSettings`, para que el estado siga vacío tras guardar; tras guardar, `o3` aparece seleccionado.
  
  5. Documentación
     - `README.md`, punto «Model per provider»: Codex ofrece los modelos visibles de `codex debug models`; si falla, quedan el valor por defecto del CLI y «Other…». Quita la lista fija de Codex y la frase que dice que ningún CLI publica modelos.
     - `CHANGELOG.md`, sección «Sin publicar»: corrige la entrada del desplegable de Codex, que cita la lista fija, para describir el comportamiento nuevo.
     - `docs/ia-codex.md`: añade el comando, el formato (`models[].slug` y `models[].visibility`), el criterio `visibility == "list"`, el uso de `CODEX_HOME` y el comportamiento si falla. El formato y el valor `hide` proceden de una salida real aportada por el usuario, sin versión de Codex conocida. En «Qué falta por comprobar», anota que el valor `list` de los modelos visibles no se ha visto en esa muestra, que estaba cortada. Si tienes `codex` instalado, ejecuta el comando y anota la versión y el resultado; si no, no lo des por verificado.
     - `docs/ipc.md`: en `ai_state`, añade `model` y `models` a `ProviderState` y explica de dónde salen los de Codex; en los argumentos por proveedor, añade `debug models`.
  
  Verificación: `cargo test -p ariadna-ai`, `cargo test -p ariadna-app ai` y, desde `ui/`, `npx vitest run src/lib/components/SettingsDialog.test.ts --pool=forks` y `npm run check`.

- [ ] 1.3 Añadir «Otro…» al diálogo de activación de la IA y ajustar el modelo al cambiar de perfil
  El desplegable de modelo de `ui/src/lib/components/AiConsentDialog.svelte` debe ofrecer «Otro…» para Claude, Codex y Copilot, siempre, haya o no modelos conocidos. Toma como referencia la fila de modelo de `ui/src/lib/components/settings/AiSection.svelte`, pero aquí nada se guarda hasta confirmar el diálogo. Además, la lista de Codex depende ahora del perfil, así que al cambiar de perfil hay que descartar la elección que ya no exista e impedir otro cambio hasta que termine el que está en curso.
  
  1. Validación compartida
     - Crea `ui/src/lib/util/aiModel.ts` y mueve ahí `MODEL_RE` desde `AiSection.svelte`, con su comentario, exportada y sin cambiar la expresión. Impórtala en `AiSection.svelte`, que la usa en `saveManualModel` y `reviewProblemText`. No cambies nada más de ese componente.
  
  2. `AiConsentDialog.svelte`: «Otro…»
     - Estado nuevo: `manualModel` (`Record<string, boolean>`) y un error de modelo por proveedor (`Record<string, string | null>`). Sigue usando `modelDraft` para el texto.
     - Última opción del desplegable: `<option value="__other">{t('settings.ai.modelOther')}</option>`. El valor del `select` es `__other` si `manualModel[p.id]`; si no, `modelDraft[p.id] ?? p.model ?? ''`. El punto 3 garantiza que ese valor siempre tenga una opción.
     - Al elegir `__other`: `manualModel[p.id] = true` y `modelDraft[p.id]` toma `modelDraft[p.id] ?? p.model ?? ''`. Nunca guardes `__other` en `modelDraft`.
     - Al elegir otra opción: `manualModel[p.id] = false`, `modelDraft[p.id]` toma el valor elegido y se borra el error.
     - Si `manualModel[p.id]`, muestra debajo un `<label class="mini">` con `t('settings.ai.modelName')` y un `<input class="field" type="text" maxlength={64}>` con `placeholder={t('settings.ai.modelPlaceholder')}`, `disabled={saving || !p.enabled}` y `aria-invalid` cuando haya error. `oninput` actualiza `modelDraft` y borra el error. Enter no necesita comportamiento propio.
     - Si hay error, muéstralo en un `<p class="hint bad" role="alert">` con color `var(--danger)`. Usa el texto existente `settings.ai.modelInvalid`. No hacen falta claves de idioma nuevas.
     - Separa el desplegable, el campo y el error dentro de `.modelrow` con los espacios ya usados en el archivo.
     - En `save(turnOn)`, solo para el CLI elegido y si `choice !== 'auto'`: si `manualModel[choice]`, recorta el texto antes de compararlo y guardarlo. Un texto vacío equivale a `null`.
     - Si el texto no está vacío y no cumple `MODEL_RE`: con `turnOn === true`, muestra el error, no llames a `saveSettings`, no dejes `saving` activo y mantén el diálogo abierto; con `turnOn === false` («Desactivar IA»), guarda el resto sin incluir `model`.
     - Se mantiene lo actual: si el modelo no cambia, el parche no lleva la clave `model`; todo se guarda en una sola llamada; un borrador de un CLI que no es el elegido se ignora; cancelar o cerrar no guarda nada.
  
  3. `AiConsentDialog.svelte`: cambio de perfil
     - Hoy `pickProfile` marca el perfil y llama a `ai.setProfile`, que sustituye `ai.state` con los proveedores del perfil nuevo, pero no toca `modelDraft`. Hay dos problemas:
       - Si el borrador no está en la lista nueva, el `select` queda en blanco y al confirmar se envía un modelo que no se ve.
       - Si el usuario pulsa Empresa y vuelve a Personal antes de la respuesta, la guarda `ai.state.profile.kind !== kind` no lanza otra petición; al llegar la respuesta, el diálogo marca Personal con la lista de Empresa.
     - Estado nuevo `switching` (`$state(false)`). Pon `disabled={switching}` en los dos radios `ai-profile`. No deshabilites nada más: elegir CLI o modelo, confirmar, cancelar y cerrar siguen disponibles durante la espera.
     - `pickProfile` conserva `profile = kind` y la guarda actual. Si hay que cambiar: mueve el foco al elemento del diálogo (ver abajo), pon `switching = true` y, en un `try`, haz `await ai.setProfile(kind)`, `profile = ai.state.profile.kind` (comprobando que `ai.state` no es nulo) y la limpieza de borradores. En el `finally`, `switching = false`. Si no hay que cambiar, no toques `switching`.
     - `ai.setProfile` captura los errores y no los relanza: si falla, `ai.state` no cambia y la asignación anterior vuelve a marcar el perfil que sigue en uso. El aviso de error ya lo muestra el controlador.
     - Limpieza: recorre los proveedores del `ai.state` ya actualizado y elimina de `modelDraft` (quitando la clave, no poniendo `''`) la entrada de cada proveedor `p` que cumpla todo esto: hay borrador; `manualModel[p.id]` es falso; el borrador no es `''`; no está en `p.models`; y no es igual a `p.model`. Asigna un objeto nuevo a `modelDraft`, como hace el resto del archivo.
     - Lee `modelDraft` y `manualModel` después del `await`, no antes: el usuario puede haber elegido algo mientras esperaba.
     - Haz la limpieza para todos los proveedores, no solo para el elegido en ese momento.
     - Al quitar el borrador, el desplegable vuelve a `p.model ?? ''` y `save` no incluye `model`. No muestres ningún aviso.
     - Si `ai.setProfile` falla, las listas no cambian y los borradores válidos se conservan con la misma regla.
     - Foco: el radio pulsado tiene el foco y, al deshabilitarlo, el navegador puede llevarlo fuera del diálogo, donde Escape y `focusTrap` no actúan. Guarda el elemento `role="dialog"` con `bind:this` (ya tiene `tabindex="-1"`) y enfócalo antes de poner `switching = true`. Después de `switching = false`, espera a `tick()` y, solo si el diálogo sigue montado y `document.activeElement` es ese elemento, enfoca el radio `ai-profile` marcado. Si el usuario ya movió el foco, no lo cambies.
     - En los estilos, haz que `.opt` y su `input` no muestren el cursor de mano mientras el radio está deshabilitado.
  
  4. `ui/src/lib/components/CommitBarAi.test.ts`
     - En el test «en Automático no hay desplegable de modelo…», las opciones pasan a ser `['', 'gpt-5.5', 'gpt-5.4', 'gpt-5.4-mini', '__other']`; sigue sin haber campo de texto hasta elegir «Otro…».
     - Tests nuevos de «Otro…»:
       - Con `models: []` en Codex y sin modelo guardado, las opciones son exactamente `''` y `__other`. Envuelve `api.aiState` y vuelve a cargar el estado, o ajusta `tab.ai.state`, antes de abrir el diálogo.
       - Elegir «Otro…», escribir ` o3 ` y pulsar «Activar IA» guarda `o3` con una sola llamada a `aiUpdateSettings` y cierra el diálogo.
       - Escribir `dos palabras` y pulsar «Activar IA» muestra «Nombre no válido», no llama a `aiUpdateSettings` y deja el diálogo abierto. Al corregir el texto desaparece el error y se puede guardar.
       - Con un modelo guardado, «Otro…» lo muestra en el campo; al vaciarlo y confirmar, el modelo queda en `null`.
       - Elegir «Otro…» y después un modelo de la lista oculta el campo y guarda el de la lista.
       - Escribir un nombre y cancelar no llama a `aiUpdateSettings`.
       - Con la IA activa (abre el diálogo como en el test «desactivar la IA desde el diálogo…», con el escenario `ai-not-logged`) y un nombre no válido, «Desactivar IA» la desactiva y el parche no lleva `model`.
     - Tests nuevos de cambio de perfil, con el escenario `ai-disabled`, que parte de Personal. Envuelve `api.aiUpdateSettings`: guarda antes la función original, llámala y, si el estado devuelto tiene `profile.kind === 'empresa'`, devuelve una copia con `models: []` en Codex. Tras pulsar Empresa, espera a que `tab.ai.state?.profile.kind` sea `empresa` y a que los radios de perfil vuelvan a estar habilitados.
       - Con `o3` guardado para Codex (como en el test «un modelo guardado fuera de la lista…»): elige Codex y `gpt-5.5`, y cambia a Empresa. El `select` muestra `o3`. Al pulsar «Activar IA», el último parche no tiene la clave `model` y el modelo guardado sigue siendo `o3`.
       - Sin modelo guardado: igual, pero el `select` muestra `''`. Comprueba también `select.selectedIndex === 0`, porque un `select` en blanco también tiene valor `''`. El último parche no tiene la clave `model`.
       - Con las listas del mock sin alterar, iguales en los dos perfiles: `gpt-5.5` sigue elegido tras cambiar a Empresa y se guarda al confirmar.
       - Con la lista vacía en Empresa: elegir «Otro…», escribir `o3` y cambiar a Empresa conserva el campo con `o3`, y al confirmar se guarda.
       - Cambio pendiente: haz que la llamada con `profile: 'empresa'` espere a una promesa que controla el test. Elige Codex y `gpt-5.5`, y pulsa Empresa. Los dos radios de perfil están deshabilitados y el foco está en el diálogo. Pulsa Personal: Empresa sigue marcado y solo ha habido una llamada a `aiUpdateSettings`. Libera la promesa: los radios se habilitan, Empresa sigue marcado y tiene el foco, y el desplegable de Codex solo tiene `''` y `__other`. Pulsa Personal: ahora sí hay una segunda llamada, con `profile: 'personal'`; al terminar, Personal está marcado y el desplegable vuelve a ofrecer `gpt-5.5`.
       - Cambio fallido: la llamada con `profile: 'empresa'` se rechaza. Los radios se habilitan de nuevo, Personal vuelve a estar marcado y `gpt-5.5` sigue elegido.
     - Al buscar el campo, usa la etiqueta «Nombre del modelo» dentro del diálogo.
  
  5. Documentación
     - `CHANGELOG.md`, sección «Sin publicar»: en la entrada del desplegable del diálogo de activación, añade que «Otro…» permite escribir el modelo.
     - `README.md`, punto «Model per provider»: indica que el modelo también se puede elegir o escribir en el diálogo de activación.
  
  Verificación, desde `ui/`: `npx vitest run src/lib/components/CommitBarAi.test.ts src/lib/components/SettingsDialog.test.ts --pool=forks` y `npm run check`. Como es la última tarea, ejecuta una vez `npm test` y `npm run build` al terminar.
