## 1. Implementación

- [x] 1.1 Dar lista de modelos a Codex y dejar el campo de texto de Ajustes solo para «Otro…»
  Lee AGENTS.md: ejecuta solo los tests afectados.
  
  1. `crates/ariadna-ai/src/models.rs`, función `suggested_models`: la rama `ProviderId::Codex` devuelve `&["gpt-5.5", "gpt-5.4", "gpt-5.4-mini"]`. No cambies las listas de Claude ni de Copilot. Actualiza el comentario de la rama y el de la función: los nombres de Codex son una lista mantenida a mano, NO VERIFICADA con el CLI real y sin alias publicados en `codex --help`.
  2. En el mismo archivo, test `la_lista_de_modelos_es_la_que_publica_cada_cli`: renómbralo a `cada_cli_ofrece_modelos_validos`. Mantén las comprobaciones de Claude (`sonnet`) y Copilot (`auto`), quita la que exige que Codex esté vacío y comprueba, para cada `ProviderId::AUTO_ORDER`, que la lista no está vacía y que todos los nombres pasan `is_valid_model_name`.
  3. `ui/src/lib/api/mockApi.ts`: en el proveedor `codex` del estado `ai` inicial cambia `models: []` por la misma lista.
  4. `ui/src/lib/components/settings/AiSection.svelte`, bloque `modelrow`:
     - El campo de texto se muestra solo con `{#if manualModel[p.id]}`; quita `|| p.models.length === 0`.
     - Tras las opciones de `p.models` y antes de `__other`, añade `<option value={p.model}>{p.model}</option>` solo si `p.model` no es null y no está en `p.models`.
     - No cambies la validación, `selectModel`, `saveManualModel` ni la sección «Revisión de PR».
  5. `ui/src/lib/components/SettingsDialog.test.ts`, test «el modelo se elige de la lista del CLI o se escribe a mano, y se guarda»: conserva la parte de Claude y sustituye la de Codex por esta secuencia:
     - El desplegable `Modelo de Codex` existe y no hay campo `Nombre del modelo` dentro de Codex.
     - Al elegir `gpt-5.5`, `api.aiState('tab-ariadna')` devuelve ese modelo para codex.
     - Al elegir `__other` aparece el campo, relleno con el modelo actual. Límpialo, escribe `o3{Enter}` y comprueba que se guarda `o3`, que el campo desaparece y que el desplegable tiene valor `o3`.
     - Al elegir `__other` de nuevo, limpiar y escribir `dos palabras{Enter}`, sale la alerta «Nombre no válido» y el modelo guardado sigue siendo `o3`.
     Espera con `waitFor` a que el desplegable esté habilitado antes de cada interacción, porque se deshabilita mientras guarda.
  6. `README.md`, punto «Model per provider»: sustituye «none for Codex» por la lista nueva, aclara que la de Codex la mantiene Ariadna y no está verificada con el CLI, y que «Other…» abre el campo de texto.
  7. `CHANGELOG.md`, bajo «[Sin publicar]»: añade «### Cambiado» con una línea sobre el desplegable de modelos de Codex en Ajustes.
  
  Verifica con `cargo test -p ariadna-ai` y, desde `ui/`, `npx vitest run src/lib/components/SettingsDialog.test.ts --pool=forks` y `npm run check`.

- [ ] 1.2 Añadir el desplegable de modelo al diálogo de activación de la IA
  Requiere la tarea anterior (Codex ya tiene lista en `mockApi.ts`).
  
  1. `ui/src/lib/components/AiConsentDialog.svelte`:
     - Añade un borrador local por proveedor: `let modelDraft = $state<Record<string, string>>({})`. La cadena vacía significa «El del CLI».
     - Dentro del `{#each providers as p}`, justo DESPUÉS del `</label>` de cada proveedor (nunca dentro: su radio cubre toda la tarjeta), si `choice === p.id` muestra una fila con el texto visible `t('settings.ai.model')` y un `<select class="field">` con `aria-label={t('settings.ai.modelFor', { name: p.displayName })}`.
     - Valor del select: `modelDraft[p.id] ?? p.model ?? ''`. En `onchange` actualiza solo `modelDraft`, sin llamar a la API.
     - Opciones, en orden: valor vacío con `t('settings.ai.modelDefault')`; cada nombre de `p.models`; y `p.model` si no es null y no está en `p.models`. No añadas «Otro…» ni campo de texto.
     - Deshabilita el select si `saving` o `!p.enabled`, como hace Ajustes con los proveedores desactivados.
     - Con `choice === 'auto'` no se muestra ningún select.
     - En `save(turnOn)`: si `choice` no es `auto`, hay borrador para ese proveedor y difiere de `p.model ?? ''`, añade al parche `model: { id: choice, model: borrador === '' ? null : borrador }`. En los demás casos no incluyas la clave `model`. Todo va en la única llamada existente a `ai.saveSettings`.
     - Los borradores de otros proveedores no se envían. Cerrar o cancelar no guarda el modelo. Cambiar de perfil sigue funcionando como hoy.
     - Añade el CSS mínimo para que la fila quede alineada bajo la tarjeta y el select ocupe el ancho disponible. Reutiliza las claves i18n indicadas; no crees otras.
  2. `ui/src/lib/components/CommitBarAi.test.ts`, con el escenario `ai-disabled` y abriendo el diálogo con el botón de IA, añade tests para:
     - En «Automático» no hay desplegable de modelo. Al elegir Codex aparece `Modelo de Codex` con valor vacío y sus modelos, y no hay ningún cuadro de texto en el diálogo.
     - Elegir Codex y `gpt-5.5` y pulsar «Activar IA» deja `tab.ai.state.choice` en `codex` y el modelo de codex en `gpt-5.5`, con una sola llamada a `api.aiUpdateSettings`.
     - Elegir un modelo y pulsar «Cancelar» no llama a `api.aiUpdateSettings`, y el modelo sigue en null.
     - Con `o3` guardado antes de montar o recargando el estado con `tab.ai.loadState()`, el desplegable de Codex muestra `o3`; elegir la opción vacía y confirmar deja el modelo en null.
     - Si no se toca el modelo, el parche enviado no contiene la clave `model`.
     Los tests existentes deben seguir pasando sin cambios.
  3. `CHANGELOG.md`, en «[Sin publicar]»: añade una línea sobre el desplegable de modelo en el diálogo de activación.
  
  Verifica desde `ui/` con `npx vitest run src/lib/components/CommitBarAi.test.ts --pool=forks` y `npm run check`. Como es la última tarea, ejecuta después una vez `npm test` y `npm run build`.
