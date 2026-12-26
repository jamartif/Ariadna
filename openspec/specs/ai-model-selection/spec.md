# ai-model-selection Specification

## Purpose

Permitir que el usuario elija de una lista el modelo que usará cada CLI de IA, tanto al activar la IA como en Ajustes.

## Requirements

### Requirement: Desplegable de modelo al activar la IA

El diálogo de activación de la IA SHALL mostrar un desplegable de modelo cuando el usuario tenga seleccionado un CLI concreto. El desplegable SHALL ofrecer «El del CLI (por defecto)», los modelos conocidos de ese CLI y «Otro…», con el modelo guardado seleccionado. El campo para escribir el nombre SHALL mostrarse solo cuando el usuario elija «Otro…». La elección SHALL guardarse solo al confirmar el diálogo.

#### Scenario: Elegir un CLI muestra sus modelos

- **WHEN** el usuario selecciona Codex en el diálogo de activación
- **THEN** aparece un desplegable con «El del CLI (por defecto)», los modelos conocidos de Codex y «Otro…»
- **THEN** no aparece ningún campo para escribir el nombre del modelo

#### Scenario: Confirmar guarda el modelo

- **WHEN** el usuario elige un CLI y un modelo y pulsa «Activar IA» o «Guardar»
- **THEN** ese modelo queda guardado para ese CLI

#### Scenario: Escribir un modelo fuera de la lista

- **WHEN** el usuario elige «Otro…», escribe un nombre válido y pulsa «Activar IA» o «Guardar»
- **THEN** ese modelo queda guardado para ese CLI y el diálogo se cierra

#### Scenario: Nombre no válido en el diálogo

- **WHEN** el usuario elige «Otro…», escribe un nombre con espacios y pulsa «Activar IA» o «Guardar»
- **THEN** se muestra un error, el diálogo sigue abierto y no se guarda ningún ajuste

#### Scenario: Campo vacío en el diálogo

- **WHEN** el usuario elige «Otro…», deja el campo vacío y pulsa «Activar IA» o «Guardar»
- **THEN** el CLI queda sin modelo guardado y usa el suyo por defecto

#### Scenario: Desactivar con un nombre no válido

- **WHEN** el usuario ha escrito un nombre no válido en «Otro…» y pulsa «Desactivar IA»
- **THEN** la IA se desactiva y el modelo guardado no cambia

#### Scenario: Volver al modelo del CLI

- **WHEN** hay un modelo guardado y el usuario elige «El del CLI (por defecto)» y confirma
- **THEN** el CLI queda sin modelo guardado y usa el suyo por defecto

#### Scenario: Cancelar no guarda el modelo

- **WHEN** el usuario cambia el modelo en el diálogo y lo cierra sin confirmar
- **THEN** el modelo guardado no cambia

#### Scenario: Modo automático

- **WHEN** el usuario tiene seleccionado «Automático»
- **THEN** el diálogo no muestra ningún desplegable de modelo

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

### Requirement: Modelo guardado siempre visible

Los desplegables de modelo SHALL mostrar como opción seleccionada el modelo guardado del CLI aunque no figure entre los modelos conocidos.

#### Scenario: Modelo guardado a mano

- **WHEN** un CLI tiene guardado un modelo que no está en su lista y el usuario abre el diálogo con ese CLI elegido o Ajustes › IA
- **THEN** el desplegable incluye ese modelo y lo muestra seleccionado

### Requirement: Modelos de Codex obtenidos del CLI

Los modelos conocidos de Codex SHALL ser los que `codex debug models` marque como visibles, en el orden en que los devuelva el CLI. La consulta SHALL usar el binario y el directorio de configuración de Codex del perfil en uso. Ariadna MUST NOT completar ni sustituir esa lista con nombres propios.

#### Scenario: Solo se ofrecen los modelos visibles

- **WHEN** `codex debug models` devuelve modelos visibles y ocultos
- **THEN** los desplegables de modelo de Codex ofrecen los visibles, en el orden del CLI
- **THEN** los ocultos no aparecen como modelos conocidos

#### Scenario: El comando falla

- **WHEN** Codex no está instalado o `codex debug models` termina con error, agota el tiempo o devuelve una salida no reconocida
- **THEN** los desplegables de Codex en Ajustes › IA y en el diálogo de activación ofrecen «El del CLI (por defecto)» y «Otro…», sin modelos conocidos
- **THEN** el resto del estado de la IA se muestra con normalidad

#### Scenario: Perfil con sesión propia

- **WHEN** el perfil en uso tiene su propio directorio de configuración de Codex
- **THEN** la lista se obtiene ejecutando el comando con ese directorio

### Requirement: Cambio de perfil con un modelo sin guardar

Al cambiar de perfil en el diálogo de activación, el diálogo SHALL descartar el modelo elegido de la lista y aún sin guardar si no está entre los modelos conocidos del perfil nuevo ni es el modelo guardado. El desplegable SHALL mostrar entonces el modelo guardado o, si no hay, «El del CLI (por defecto)». La elección de «El del CLI (por defecto)» y el nombre escrito con «Otro…» SHALL conservarse.

#### Scenario: El perfil nuevo no ofrece el modelo elegido

- **WHEN** el usuario elige un modelo de la lista de Codex y cambia a un perfil cuya lista no lo incluye o está vacía
- **THEN** el desplegable muestra seleccionado el modelo guardado o, si no hay, «El del CLI (por defecto)»
- **THEN** al confirmar, el modelo guardado no cambia

#### Scenario: El perfil nuevo también ofrece el modelo elegido

- **WHEN** el usuario elige un modelo de la lista y cambia a un perfil cuya lista también lo incluye
- **THEN** el modelo elegido sigue seleccionado y se guarda al confirmar

#### Scenario: Nombre escrito a mano

- **WHEN** el usuario elige «Otro…», escribe un nombre y cambia de perfil
- **THEN** el campo sigue visible con el nombre escrito

### Requirement: Un solo cambio de perfil a la vez en el diálogo

Mientras un cambio de perfil iniciado en el diálogo de activación esté pendiente, el diálogo SHALL impedir elegir otro perfil. Al terminar, con éxito o con error, SHALL permitirlo de nuevo y mostrar marcado el perfil en uso.

#### Scenario: Volver al perfil anterior durante la espera

- **WHEN** el usuario cambia de Personal a Empresa y pulsa Personal antes de que termine el cambio
- **THEN** Empresa sigue marcado y no se inicia otro cambio
- **THEN** al terminar el cambio, el diálogo muestra los modelos de Empresa y permite volver a Personal

#### Scenario: El cambio de perfil falla

- **WHEN** el usuario cambia de Personal a Empresa y el cambio falla
- **THEN** el diálogo vuelve a marcar Personal, con sus modelos y la elección que había
- **THEN** el usuario puede volver a elegir perfil
