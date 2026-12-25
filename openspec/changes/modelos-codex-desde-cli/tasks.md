## 1. Implementación

- [ ] 1.1 Consultar los modelos visibles de Codex en `ariadna-ai`
  Añade a la crate `ariadna-ai` la consulta de `codex debug models`. En esta tarea no cambies `suggested_models` ni `src-tauri`.
  
  1. `crates/ariadna-ai/src/commands.rs`
     - Constantes `CODEX_DEBUG = "debug"` y `CODEX_MODELS = "models"`.
     - `pub fn models_args(provider: ProviderId) -> Option<Vec<OsString>>`: para Codex, `Some(["debug", "models"])`; para Claude y Copilot, `None`.
     - Añade las dos constantes a `cmd_shim_allowed_args`; si no, la consulta fallaría con un shim `.cmd` de Windows.
     - Tests: valor de `models_args` para los tres proveedores y presencia de sus argumentos en la lista blanca.
  
  2. `crates/ariadna-ai/src/parse.rs`
     - `pub fn parse_codex_models(stdout: &str) -> Vec<String>`. Usa `find_json_object` para localizar un objeto cuyo campo `models` sea un array.
     - Formato esperado: `{"models":[{"slug":"gpt-x","visibility":"list", ...}]}`. Ignora los campos extra.
     - Conserva solo las entradas con `visibility` exactamente igual a `"list"` y `slug` de texto que pase `is_valid_model_name`. Guarda el `slug` recortado.
     - Mantén el orden y elimina duplicados conservando el primero: la UI usa el nombre como clave de un `#each` y un duplicado la rompería.
     - Una entrada mal formada se descarta sin afectar al resto. Si no hay JSON reconocible, devuelve un vector vacío.
     - Tests: mezcla de `list`, `hide` y `none`; entrada sin `visibility`; entrada sin `slug`; `slug` con espacios o que empieza por `-`; duplicados; orden conservado; aviso de texto antes del JSON; texto que no es JSON; cadena vacía; `models` que no es un array.
  
  3. `crates/ariadna-ai/src/provider.rs`
     - Constante `MODELS_MAX_OUTPUT: usize = 8 * 1024 * 1024`, con un comentario: el catálogo puede incluir las instrucciones base de cada modelo y superar el tope general.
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
     - `compose_state` recibe un parámetro más, `codex_models: &[String]`. Para Codex, `models` es esa lista; para Claude y Copilot sigue siendo `suggested_models`.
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
  
  4. Interfaz. No cambies `AiSection.svelte` ni `AiConsentDialog.svelte`: ya funcionan con `models` vacío. Mantén los modelos de `mockApi.ts`, que son datos de demostración.
     - `ui/src/lib/i18n/es.settings.ts`, `settings.ai.modelHint`: «Modelo que usará {name}. Si no aparece en la lista, elige «Otro…» y escribe su nombre.»
     - `ui/src/lib/i18n/en.settings.ts`, misma clave: «Model {name} will use. If it is not in the list, choose “Other…” and type its name.» Comprueba que el nombre de la opción coincide con `settings.ai.modelOther` en inglés y ajústalo si no.
     - Actualiza el comentario de `models` en `ui/src/lib/api/types.ts`.
     - `SettingsDialog.test.ts`: con `models: []` en Codex, las opciones son exactamente `''` y `__other`, y «Otro…» permite guardar `o3`. Consigue la lista vacía envolviendo tanto `api.aiState` como `api.aiUpdateSettings`, para que el estado siga vacío tras guardar; tras guardar, `o3` aparece seleccionado.
     - `CommitBarAi.test.ts`: con `models: []` en Codex y sin modelo guardado, el diálogo ofrece solo la opción `''` y ningún campo de texto.
  
  5. Documentación
     - `README.md`, punto «Model per provider»: Codex ofrece los modelos visibles de `codex debug models`; si falla, quedan el valor por defecto del CLI y «Other…». Quita la lista fija de Codex y la frase que dice que ningún CLI publica modelos.
     - `CHANGELOG.md`, sección «Sin publicar»: corrige la entrada del desplegable de Codex, que cita la lista fija, para describir el comportamiento nuevo.
     - `docs/ia-codex.md`: añade el comando, el criterio `visibility == "list"`, el uso de `CODEX_HOME` y el comportamiento si falla. En «Qué falta por comprobar», anota que el formato de `codex debug models` no se ha verificado con el CLI real. Si tienes `codex` instalado, ejecuta el comando y anota la versión y el resultado; si no, no lo des por verificado.
     - `docs/ipc.md`: en `ai_state`, añade `model` y `models` a `ProviderState` y explica de dónde salen los de Codex; en los argumentos por proveedor, añade `debug models`.
  
  Verificación: `cargo test -p ariadna-ai`, `cargo test -p ariadna-app ai` y, desde `ui/`, `npx vitest run src/lib/components/SettingsDialog.test.ts src/lib/components/CommitBarAi.test.ts --pool=forks` y `npm run check`.
