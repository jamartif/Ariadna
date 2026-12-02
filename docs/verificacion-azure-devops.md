# Verificación de Azure DevOps y «Revisar con IA» sin PAT

> **Estado: pendiente de cuenta real.** Este documento y `scripts/verificar-azure-devops.sh` se
> prepararon el 2026-12-02 sin ningún PAT ni organización de Azure DevOps. Las rutas y el
> checklist salen de `docs/pull-requests.md` y del plan
> [`ai-pr-review-azure-devops.md`](plans/ai-pr-review-azure-devops.md); no son resultados.

El objetivo es separar lo que se puede comprobar hoy (wiremock, motor, UI, fixtures y reglas de
seguridad) de lo que exige una cuenta. El guion solo lee: no crea hilos, no publica el informe, no
vota y no completa la PR.

## 1. Guion de lectura con PAT

### Permisos

| Uso | Scopes mínimos |
|---|---|
| Clonar, listar y abrir PR | **Code (Read)** |
| Políticas, hilos, iteraciones y estados | **Code (Read)** |
| Builds y timeline | **Build (Read)** |
| Work items enlazados | **Work Items (Read)** |

Para un primer descarte se puede probar sin `Build (Read)` y sin `Work Items (Read)`: el cliente
debe seguir abriendo la PR y la revisión debe degradar esos bloques con el motivo, no abortar.
Publicar comentarios requiere además **Code (Read & write)** y se hará en una fase posterior con
un proyecto de prueba, confirmación explícita y una prueba de idempotencia.

### Ejecutar

```bash
export AZDO_ORG='organizacion'
export AZDO_PROJECT='proyecto'
export AZDO_REPO='repo'
export AZDO_PR='123'
# Pega el PAT en la terminal cuando lo pida; no lo escribas en un fichero del repo.
read -r -s AZDO_PAT
export AZDO_PAT
bash scripts/verificar-azure-devops.sh
unset AZDO_PAT
```

El script exige `curl`, `jq` y `node`, crea `artifacts/azure-devops-pr-<id>/` con permiso `0600` y
guarda cada respuesta, su código HTTP y una tabla resumida. El PAT viaja a `curl --config -` por
stdin y no aparece en `argv`. No uses un PAT de producción: crea uno temporal con caducidad corta
y revócalo al terminar.

### Casillas que rellena el script

- [ ] `connectionData`: forma de `authenticatedUser` y versión `7.1-preview.1` aceptada.
- [ ] Detalle de la PR: `reviewers[].vote`, `mergeStatus`, `isDraft`, `lastMergeSourceCommit`,
      `autoCompleteSetBy` y `repository.project.id`.
- [ ] Políticas: `policy/evaluations` exige el `artifactId` con el **GUID del proyecto**, no su
      nombre; anotar `configuration.type.displayName`, estado y si bloquea.
- [ ] Commits: forma de `value[]` y si el `$top=100` se queda corto.
- [ ] Iteraciones y cambios: `changeEntries`, `nextSkip`, renombrados y `changeTrackingId`.
- [ ] Diff de archivo: contenido con `$format=text`, BOM, CRLF, binarios, LFS y rutas con acentos.
- [ ] Hilos: `threadContext`, comentarios `system`, `isDeleted` y propiedades devueltas.
- [ ] Estados de PR: forma de `context.{name,genre}`, `state` y `description`.
- [ ] Builds: `definition.id/name`, `status`, `result`, enlace web y si
      `branchName=refs/pull/{id}/merge` lista las validaciones de la PR.
- [ ] Timeline del build fallido: primera tarea con `result=failed` y nombre mostrado.
- [ ] Work items: si `System.Description` llega en HTML y si `AcceptanceCriteria` viene siempre.
- [ ] 401/403 por scope ausente: el cliente conserva el detalle y la UI no muestra el token.
- [ ] 429 real: `Retry-After` y espera acotada.
- [ ] TLS/proxy corporativo: certificado válido con las raíces del sistema; uno inválido debe
      terminar en `NETWORK`, nunca continuar.

Los `curl` de escritura del spike (`POST threads`, `PATCH` de estado, voto, finalización) siguen
en `docs/pull-requests.md` §«Spike de Azure DevOps para la revisión con IA». No los ejecuta este
guion.

## 2. Checklist de humo de «Revisar con IA»

Se ejecuta en una instalación de la alfa con un repositorio y una PR de prueba. La revisión debe
funcionar con la IA desactivada (error claro) y después con un CLI real habilitado.

### Preparación

- [ ] La PR tiene descripción Markdown, al menos dos commits, un work item enlazado, un build
      verde o rojo, una política y un fichero sensible falso (`.env` o `*.key`).
- [ ] El PAT tiene los scopes de la tabla; si se prueba la degradación, retira `Build (Read)` y
      `Work Items (Read)` en una segunda ejecución.
- [ ] El repo está en un perfil **Empresa**; el CLI elegido tiene sesión de organización.
- [ ] Anotar versión de Ariadna, SO, CLI, versión del CLI, organización y fecha (sin correo ni PAT).

### Flujo

- [ ] Abrir la PR: detalles, archivos y conversación coinciden con la web.
- [ ] «Revisar con IA» pide consentimiento la primera vez; rechazarlo no lanza ningún proceso.
- [ ] Aceptado, el progreso avanza por fases y ficheros; «Cancelar» mata el proceso y deja el
      informe parcial marcado como tal.
- [ ] El informe muestra checks de Azure por separado de las validaciones locales y de la opinión
      de la IA. Un build fallido enseña definición y tarea; una política pendiente bloqueante sale
      como `pending`.
- [ ] Sin `Build (Read)`/`Work Items (Read)`, el bloque queda `unknown` con el motivo y el resto de
      la revisión termina.
- [ ] Los hallazgos aparecen como borradores en el diff, con severidad y ancla solo si la línea
      existe. Un ancla inventada se degrada a comentario de fichero.
- [ ] `.env`/claves no aparecen en la vista previa ni en el informe; se listan como excluidos. Los
      secretos del diff aparecen como `[REDACTED]`.
- [ ] **Solo propone:** antes y después de revisar, la web de Azure no tiene hilos nuevos, el voto
      no cambió, la PR sigue activa y `git status`/`git log` del repo local no cambiaron.
- [ ] Cerrar y reabrir la PR muestra el último informe sin volver a llamar a la IA. Un push nuevo
      lo marca obsoleto y ofrece revisar de nuevo.
- [ ] Con IA desactivada, sin CLI o sin consentimiento, el error es traducible y no muestra rutas,
      prompts ni credenciales.

### Qué sigue siendo manual

- Cuenta y organización reales, SSO/MFA, cuota agotada y sesión caducada.
- CLI reales con cuentas de empresa: Claude, Codex y Copilot en Windows y macOS.
- Lectura con NVDA/VoiceOver, colores forzados del sistema y zoom real al 200 %.
- Builds que solo existen en la organización del usuario y validación del `changeTrackingId` con
  un push nuevo.
- Publicación de hilos y edición del resumen: no existen en `alpha.18`; se probarán en F4 con un
  proyecto desechable y confirmación expresa.

## 3. Registro

| Fecha | Ariadna / SO | Organización / proyecto | PAT (scopes) | Caso | Resultado | Evidencia / siguiente paso |
|---|---|---|---|---|---|---|
| 2026-12-02 | alpha.18 / macOS | sin cuenta | — | preparación del guion | **NO EJECUTADO** | script y checklist revisados; falta PAT real |

