# ai-model-selection Specification

## Purpose

Permitir que el usuario elija de una lista el modelo que usará cada CLI de IA, tanto al activar la IA como en Ajustes.

## Requirements

### Requirement: Desplegable de modelo al activar la IA

El diálogo de activación de la IA SHALL mostrar un desplegable de modelo cuando el usuario tenga seleccionado un CLI concreto. El desplegable SHALL ofrecer «El del CLI (por defecto)» y los modelos conocidos de ese CLI, con el modelo guardado seleccionado. La elección SHALL guardarse solo al confirmar el diálogo.

#### Scenario: Elegir un CLI muestra sus modelos

- **WHEN** el usuario selecciona Codex en el diálogo de activación
- **THEN** aparece un desplegable con «El del CLI (por defecto)» y los modelos conocidos de Codex
- **THEN** no aparece ningún campo para escribir el nombre del modelo

#### Scenario: Confirmar guarda el modelo

- **WHEN** el usuario elige un CLI y un modelo y pulsa «Activar IA» o «Guardar»
- **THEN** ese modelo queda guardado para ese CLI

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

Ajustes › IA SHALL ofrecer para Claude, Codex y Copilot un desplegable con «El del CLI (por defecto)», al menos un modelo conocido y «Otro…». El campo para escribir el nombre SHALL mostrarse solo cuando el usuario elija «Otro…».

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
