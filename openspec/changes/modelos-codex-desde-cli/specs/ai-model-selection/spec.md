## ADDED Requirements

### Requirement: Modelos de Codex obtenidos del CLI

Los modelos conocidos de Codex SHALL ser los que `codex debug models` marque como visibles, en el orden en que los devuelva el CLI. La consulta SHALL usar el binario y el directorio de configuración de Codex del perfil en uso. Ariadna MUST NOT completar ni sustituir esa lista con nombres propios.

#### Scenario: Solo se ofrecen los modelos visibles

- **WHEN** `codex debug models` devuelve modelos visibles y ocultos
- **THEN** los desplegables de modelo de Codex ofrecen los visibles, en el orden del CLI
- **THEN** los ocultos no aparecen como modelos conocidos

#### Scenario: El comando falla

- **WHEN** Codex no está instalado o `codex debug models` termina con error, agota el tiempo o devuelve una salida no reconocida
- **THEN** el desplegable de Codex en Ajustes › IA ofrece «El del CLI (por defecto)» y «Otro…», sin modelos conocidos
- **THEN** el desplegable de Codex en el diálogo de activación ofrece «El del CLI (por defecto)», sin modelos conocidos
- **THEN** el resto del estado de la IA se muestra con normalidad

#### Scenario: Perfil con sesión propia

- **WHEN** el perfil en uso tiene su propio directorio de configuración de Codex
- **THEN** la lista se obtiene ejecutando el comando con ese directorio

## MODIFIED Requirements

### Requirement: Desplegable de modelo en Ajustes

Ajustes › IA SHALL ofrecer para Claude, Codex y Copilot un desplegable con «El del CLI (por defecto)», los modelos conocidos de ese CLI y «Otro…». Para Claude y Copilot SHALL haber al menos un modelo conocido. El campo para escribir el nombre SHALL mostrarse solo cuando el usuario elija «Otro…».

#### Scenario: Codex se elige de la lista

- **WHEN** el usuario abre Ajustes › IA y elige un modelo en el desplegable de Codex
- **THEN** el modelo queda guardado sin haber mostrado un campo de texto

#### Scenario: Modelo fuera de la lista

- **WHEN** el usuario elige «Otro…» y confirma un nombre válido
- **THEN** el modelo queda guardado y el campo de texto se oculta

#### Scenario: Nombre no válido

- **WHEN** el usuario elige «Otro…» y confirma un nombre con espacios
- **THEN** se muestra un error y el modelo guardado no cambia
