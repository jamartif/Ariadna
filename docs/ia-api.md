# APIs HTTP de IA: NaN, Anthropic y llavero

> **Implementación F3:** `ariadna-ai` incluye los backends HTTP de Anthropic y
> OpenAI-compatible, SSE incremental, salida estructurada, validación de `base_url`, claves en el
> llavero y alternativa de sesión en memoria. Los tests usan exclusivamente `wiremock`; no se ha
> llamado a ningún proveedor real porque este equipo no tiene claves de NaN ni de Anthropic.
> Guardar y recuperar una clave en cada llavero del sistema sigue **SIN VERIFICAR** manualmente.

La revisión pide consentimiento por perfil y endpoint antes de enviar el diff. Si un servidor
compatible rechaza `response_format: json_schema` con 400/404/422, el backend prueba
`json_object` y después texto plano; el pipeline valida el JSON y hace un único reintento, por lo
que dos respuestas inválidas dejan ese bloque como fallido.

Los endpoints y sus límites son propios de cada perfil (Personal/Empresa). «Probar conexión» usa
`GET /models` en OpenAI-compatible o un mensaje mínimo de Anthropic, con un timeout de 30 s.

> **Estado del comportamiento remoto: SIN VERIFICAR salvo lo que se indica.** Lo único comprobado en esta máquina
> (2026-12-01) es que `GET https://api.nan.builders/v1/models` **sin clave** responde `401` con
> cuerpo `{"error":{"message":"Invalid API key.","type":"authentication_error","param":null,"code":"401"}}`.
> No existe ninguna clave de NaN ni de Anthropic en este PC, ni PAT de Azure DevOps: el resto de
> puntos llevan veredicto **SIN VERIFICAR** y su `curl` listo para ejecutar cuando Javier aporte
> las claves. Nada de este documento describe respuestas de servidor que no se hayan recibido aquí.
> Plan: `docs/plans/ai-pr-review-azure-devops.md` (§3.2 backend, §3.3 llavero, §3.6 JSON Schema,
> fase F0 y decisión 8 de §8.4). La parte de Azure DevOps del spike está en
> `docs/pull-requests.md`, sección «Spike de Azure DevOps para la revisión con IA».

Convenciones de los `curl`: la clave va en una variable de entorno (`export NAN_API_KEY=…`,
`export ANTHROPIC_API_KEY=…`) para que no acabe en el historial del shell, y `<modelo>` es un
marcador que se sustituye por uno de los ids reales que devuelva `GET /models` (aquí no se inventa
ningún nombre de modelo). De cada llamada anota el código HTTP y el cuerpo, y cambia su veredicto
**SIN VERIFICAR** por **OK** o **FALLO** con fecha.

## 1. NaN (`https://api.nan.builders/v1`, API compatible con OpenAI)

Backend «OpenAI-compatible» del plan (§3.2): `GET /models`, `POST /chat/completions`, clave en
`Authorization: Bearer`. El preajuste de la UI (fase F3) es «NaN (api.nan.builders/v1)».

### Comprobado en esta máquina (2026-12-01, sin clave)

| Punto | Resultado observado | Veredicto |
|---|---|---|
| `GET /models` sin `Authorization` | `401` con `{"error":{"message":"Invalid API key.","type":"authentication_error","param":null,"code":"401"}}` | **OK** — el endpoint existe y exige clave; no prueba nada más (ni modelos, ni `response_format`, ni streaming) |

### Pendiente de comprobar con clave (todo **SIN VERIFICAR**)

1. **Modelos disponibles** — `GET /models`:

   ```bash
   curl -sS -w '\nHTTP %{http_code}\n' https://api.nan.builders/v1/models \
     -H "Authorization: Bearer $NAN_API_KEY"
   ```

   Anotar: lista exacta de ids de modelos (rellena la tabla de preajustes de abajo), si la forma
   del cuerpo es la de OpenAI (`{"data":[{"id":…}]}`) u otra, y si hay cabeceras de límite de tasa.

2. **`response_format: json_schema` estricto** — `POST /chat/completions`:

   ```bash
   curl -sS -w '\nHTTP %{http_code}\n' https://api.nan.builders/v1/chat/completions \
     -H "Authorization: Bearer $NAN_API_KEY" -H "Content-Type: application/json" \
     -d '{
       "model": "<modelo>",
       "messages": [{"role":"user","content":"Devuelve {\"ok\":true} y nada más."}],
       "response_format": {
         "type": "json_schema",
         "json_schema": {
           "name": "prueba_esquema",
           "strict": true,
           "schema": {
             "type": "object",
             "additionalProperties": false,
             "required": ["ok"],
             "properties": {"ok": {"type": "boolean"}}
           }
         }
       }
     }'
   ```

   Anotar: ¿acepta el parámetro (200) o lo rechaza (400)? ¿El `content` de la respuesta es JSON
   válido contra el esquema? ¿Respeta `strict` (sin campos fuera del esquema)? Si falla, el plan
   prevé caer a `json_object` + reparación (§3.6).

3. **`response_format: json_object`** (fallback del plan §3.6):

   ```bash
   curl -sS -w '\nHTTP %{http_code}\n' https://api.nan.builders/v1/chat/completions \
     -H "Authorization: Bearer $NAN_API_KEY" -H "Content-Type: application/json" \
     -d '{
       "model": "<modelo>",
       "messages": [{"role":"user","content":"Devuelve {\"ok\":true} y nada más."}],
       "response_format": {"type": "json_object"}
     }'
   ```

   Anotar: ¿acepta el modo `json_object`? ¿El contenido es JSON parseable sin reparación?

4. **Streaming SSE** — `POST /chat/completions` con `"stream": true`:

   ```bash
   curl -sS -N https://api.nan.builders/v1/chat/completions \
     -H "Authorization: Bearer $NAN_API_KEY" -H "Content-Type: application/json" \
     -d '{
       "model": "<modelo>",
       "messages": [{"role":"user","content":"Cuenta del 1 al 5."}],
       "stream": true
     }'
   ```

   Anotar: ¿llegan eventos `data:` troceados (`text/event-stream`)? ¿Hay un evento de fin
   (`[DONE]` u otro)? ¿Qué pasa al cerrar la conexión a mitad (lo que hará «Cancelar»)?

### Preajustes propuestos (decisión 8 del plan — SIN CERRAR)

| Preajuste | `base_url` | `model` | Modo JSON preferido | `stream` | Veredicto |
|---|---|---|---|---|---|
| NaN (principal) | `https://api.nan.builders/v1` | *(vacío: rellenar desde `GET /models`)* | `json_schema` estricto; fallback `json_object` (§3.6) | `true` | SIN VERIFICAR |
| NaN (alternativo) | `https://api.nan.builders/v1` | *(vacío: rellenar desde `GET /models`)* | ídem | `true` | SIN VERIFICAR |

No hay nombres de modelo inventados: cada hueco se rellena con un id devuelto por `GET /models`
una vez exista clave. La decisión 8 («preajustes de modelos NaN se deciden en el spike») sigue
abierta hasta que esta tabla tenga `model` y veredicto reales (ver §4).

## 2. Anthropic (Messages API)

Backend HTTP propio del plan (§3.2): `POST https://api.anthropic.com/v1/messages`. Cabeceras:
`x-api-key` con la clave, `anthropic-version: 2023-06-01` y `Content-Type: application/json`. La
salida estructurada se pide con **herramienta forzada**: `tools` con `input_schema` (el JSON Schema
del plan §3.6) y `tool_choice: {"type":"tool","name":…}`, en lugar de `response_format`.

Todo **SIN VERIFICAR** (no hay clave de Anthropic en este PC).

1. **Mensaje mínimo con las cabeceras correctas**:

   ```bash
   curl -sS -w '\nHTTP %{http_code}\n' https://api.anthropic.com/v1/messages \
     -H "x-api-key: $ANTHROPIC_API_KEY" \
     -H "anthropic-version: 2023-06-01" \
     -H "Content-Type: application/json" \
     -d '{
       "model": "<modelo>",
       "max_tokens": 64,
       "messages": [{"role":"user","content":"Responde con la palabra: listo"}]
     }'
   ```

   Anotar: ¿`200` con `content` en el cuerpo? ¿`401` con clave inválida? ¿Qué responde si se
   quita o cambia `anthropic-version`?

2. **`tool_choice` forzado con `input_schema`** (equivalente al `json_schema` estricto):

   ```bash
   curl -sS -w '\nHTTP %{http_code}\n' https://api.anthropic.com/v1/messages \
     -H "x-api-key: $ANTHROPIC_API_KEY" \
     -H "anthropic-version: 2023-06-01" \
     -H "Content-Type: application/json" \
     -d '{
       "model": "<modelo>",
       "max_tokens": 256,
       "messages": [{"role":"user","content":"Devuelve la revisión usando la herramienta."}],
       "tools": [{
         "name": "publicar_revision",
         "description": "Publica la revisión estructurada del fichero",
         "input_schema": {
           "type": "object",
           "additionalProperties": false,
           "required": ["ok"],
           "properties": {"ok": {"type": "boolean"}}
         }
       }],
       "tool_choice": {"type": "tool", "name": "publicar_revision"}
     }'
   ```

   Anotar: ¿la respuesta trae un bloque `tool_use` cuyo `input` cumpla el `input_schema`?
   ¿Respeta `additionalProperties:false` o hace falta validar igualmente con `serde` (se valida
   siempre, decisión 3 de §8.4)? ¿Qué `stop_reason` llega?

3. **Streaming SSE** (`"stream": true`):

   ```bash
   curl -sS -N https://api.anthropic.com/v1/messages \
     -H "x-api-key: $ANTHROPIC_API_KEY" \
     -H "anthropic-version: 2023-06-01" \
     -H "Content-Type: application/json" \
     -d '{
       "model": "<modelo>",
       "max_tokens": 128,
       "messages": [{"role":"user","content":"Cuenta del 1 al 5."}],
       "stream": true
     }'
   ```

   Anotar: tipos de evento que llegan (inicio, bloques de contenido, fin) y si el `tool_use`
   llega troceado (habría que unir los fragmentos de `input` en el cliente, `sse.rs` de F3).

## 3. `keyring` (llavero del sistema) por plataforma

Fase F3 del plan (§3.3): `crates/ariadna-ai/src/secrets.rs` con el crate `keyring`. Si no hay
llavero disponible, el error debe ser `AI_KEYRING_UNAVAILABLE` con opción de guardar la clave solo
en memoria de sesión, nunca en disco. El código y la compilación con `keyring` están cubiertos; el
acceso real a cada llavero y la persistencia tras reiniciar siguen **SIN VERIFICAR**:

| Plataforma | Almacén esperado | Qué probar a mano | Veredicto |
|---|---|---|---|
| Windows | Credential Manager (Credenciales de Windows) | Guardar y borrar una clave desde Ariadna; comprobar que la entrada aparece/desaparece en «Administrador de credenciales» (`control /name Microsoft.CredentialManager`); que no abre ningún diálogo inesperado | SIN VERIFICAR |
| macOS | Keychain (llavero de inicio de sesión) | Ídem con «Acceso a llaveros»; si el primer acceso pide permiso al usuario, documentarlo | SIN VERIFICAR |
| Linux | Secret Service por D-Bus (GNOME Keyring / KWallet) | Con sesión gráfica y llavero desbloqueado debe funcionar; sin D-Bus (`$DBUS_SESSION_BUS_ADDRESS` vacío) debe salir `AI_KEYRING_UNAVAILABLE`, no un panic ni fichero en disco | SIN VERIFICAR |
| WSL | Ninguno por defecto (el subsistema no tiene Secret Service) | Esperado: `AI_KEYRING_UNAVAILABLE` + opción de sesión. Comprobar también si algún reenvío de D-Bus desde el anfitrión lo cambia (no se asume) | SIN VERIFICAR |

Pasos manuales de `secrets.rs`: guardar la clave, reiniciar la app y comprobar que
la recupera; borrarla desde ajustes; probar el caso sin llavero (Linux sin D-Bus / WSL) y verificar
que la clave no aparece en `ai-settings.json`, registros, eventos ni errores (criterio de F3).

## 4. Cómo se decide el preajuste de NaN (decisión 8 — regla provisional)

- Cuando exista una clave válida, el desplegable de modelo del ajuste se rellena con `GET /models`
  (fase F3: «modelo con desplegable de `/models`») y solo entonces se cierra la tabla de
  preajustes del §1.
- Hasta entonces Ariadna muestra el campo `model` **vacío** en el preajuste de NaN y valida al
  guardar: un perfil sin `model` no se guarda (error de validación local, sin llamar a la red).
- La decisión 8 del plan queda **abierta**: «preajustes de modelos NaN se deciden en el spike»
  (modelos disponibles, soporte de `response_format: json_schema` y streaming). Este documento es
  la plantilla de ese spike, no su resultado.

## 5. Pendiente de Javier

- [ ] Clave de API de NaN (para los `curl` del §1 y cerrar la tabla de preajustes).
- [ ] Clave de API de Anthropic (para los `curl` del §2).
- [ ] PAT real de Azure DevOps con los scopes del spike (ver `docs/pull-requests.md`, sección
      «Spike de Azure DevOps para la revisión con IA»).
- [ ] Ejecutar cada `curl` en un proyecto de prueba, anotar código HTTP y cuerpo, y cambiar cada
      **SIN VERIFICAR** por **OK** o **FALLO** con fecha.
