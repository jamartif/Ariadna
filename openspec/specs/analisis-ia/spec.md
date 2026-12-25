# analisis-ia Specification

## Purpose

Definir cómo se eligen el modelo y el esfuerzo, cómo se trata el tamaño del contexto y qué detalle tiene el resultado al generar con IA el informe de cambios de un commit o la revisión de una pull request.

## Requirements

### Requirement: Pregunta de modelo y esfuerzo antes de analizar

La aplicación SHALL preguntar el modelo y el esfuerzo antes de cada informe de cambios de un commit y de cada revisión de pull request con IA, y MUST NOT iniciar el análisis hasta que el usuario confirme. El modelo SHALL aparecer preseleccionado con el de Ajustes, y el esfuerzo con el valor por defecto del modelo. Los niveles de esfuerzo SHALL ser bajo, medio y alto.

#### Scenario: Informe de un commit

- **WHEN** el usuario pide el informe de cambios de un commit
- **THEN** el diálogo muestra las opciones de modelo y esfuerzo
- **THEN** no se pide ningún informe hasta que el usuario confirma

#### Scenario: Revisión de una pull request

- **WHEN** el usuario pulsa «Revisar con IA» en una pull request sin informe vigente
- **THEN** se abre la vista «Revisión IA» con las opciones de modelo y esfuerzo
- **THEN** la revisión no empieza hasta que el usuario confirma

#### Scenario: Reintentar o volver a revisar

- **WHEN** el usuario reintenta un análisis fallido o vuelve a revisar una pull request con un informe obsoleto
- **THEN** se vuelven a preguntar el modelo y el esfuerzo

#### Scenario: Reintentar una revisión parcial

- **WHEN** una revisión termina incompleta, con un informe parcial del commit actual, y el usuario pulsa «Reintentar»
- **THEN** se vuelven a preguntar el modelo y el esfuerzo, aunque el informe no esté obsoleto

#### Scenario: Cancelar la pregunta

- **WHEN** el usuario cancela la pregunta
- **THEN** no se inicia ningún análisis

#### Scenario: Modelo escrito a mano no válido

- **WHEN** el usuario escribe un nombre de modelo con caracteres no permitidos
- **THEN** se muestra el error y no se puede confirmar

### Requirement: Informe guardado antes de preguntar

Al pulsar el botón de revisión de una pull request, la aplicación SHALL comprobar si hay un informe guardado antes de preguntar modelo y esfuerzo. MUST NOT preguntar si el informe corresponde al commit actual de la pull request, ni mientras no se sepa si existe. Si la comprobación falla, MUST NOT repetirla por su cuenta mientras siga abierta la misma pull request.

#### Scenario: Informe vigente

- **WHEN** el usuario pulsa el botón de una pull request cuyo informe corresponde a su commit actual
- **THEN** se muestra el informe sin preguntar nada

#### Scenario: Informe vigente guardado y aún no cargado

- **WHEN** el usuario reabre la aplicación y pulsa el botón de una pull request con un informe guardado de su commit actual, sin haber entrado antes en «Revisión IA»
- **THEN** se abre «Revisión IA» y se muestra el informe al terminar la carga
- **THEN** no se preguntan modelo ni esfuerzo en ningún momento

#### Scenario: Informe guardado obsoleto

- **WHEN** el informe guardado corresponde a un commit anterior de la pull request
- **THEN** al terminar la carga se preguntan el modelo y el esfuerzo

#### Scenario: Fallo al cargar el informe guardado

- **WHEN** no se puede comprobar si hay un informe guardado
- **THEN** se muestra el error con la opción de reintentar
- **THEN** no se preguntan modelo ni esfuerzo

#### Scenario: Sin reintentos automáticos de la carga

- **WHEN** falla la carga del informe guardado y «Revisión IA» sigue abierta
- **THEN** no se vuelve a pedir el informe hasta que el usuario pulsa «Reintentar» o el botón de revisión
- **THEN** si el usuario cierra el aviso de error, no reaparece solo

### Requirement: La elección se aplica solo a esa ejecución

La aplicación SHALL usar el modelo y el esfuerzo confirmados en todas las llamadas de ese análisis y MUST NOT modificar los ajustes guardados. Si se deja el esfuerzo por defecto, MUST NOT enviar ningún parámetro de esfuerzo al proveedor.

#### Scenario: Modelo y esfuerzo elegidos

- **WHEN** el usuario confirma un modelo y el esfuerzo alto
- **THEN** el proveedor recibe ese modelo y el esfuerzo alto
- **THEN** el modelo guardado en Ajustes no cambia

#### Scenario: Modelo por defecto del CLI

- **WHEN** Ajustes tiene un modelo guardado y el usuario elige el modelo por defecto del CLI
- **THEN** el CLI se lanza sin indicar modelo

#### Scenario: Esfuerzo por defecto

- **WHEN** el usuario confirma sin cambiar el esfuerzo
- **THEN** el proveedor no recibe ningún parámetro de esfuerzo

#### Scenario: Revisión con endpoint HTTP

- **WHEN** la revisión de pull requests usa un endpoint HTTP y el usuario confirma otro modelo
- **THEN** las peticiones de esa revisión usan el modelo elegido
- **THEN** el modelo guardado del endpoint no cambia

#### Scenario: Selección no válida

- **WHEN** el núcleo recibe un nombre de modelo no permitido
- **THEN** rechaza la petición con `INVALID_MODEL` sin enviar nada al proveedor

### Requirement: Análisis sin límite de contexto configurado

El informe de cambios de un commit y la revisión de pull requests SHALL ignorar el ajuste «Tamaño de contexto» y MUST NOT rechazarse por un tope total de tokens de entrada. El informe de un commit SHALL enviar el diff completo, salvo los archivos sensibles. La revisión MAY repartir la pull request en bloques internos de tamaño fijo.

#### Scenario: Commit mayor que el tamaño de contexto

- **WHEN** el diff de un commit supera el «Tamaño de contexto» de Ajustes
- **THEN** el informe se genera con el diff completo, sin recortarlo

#### Scenario: Pull request que supera el antiguo tope total

- **WHEN** los bloques de una pull request suman más de 400 000 tokens de entrada estimados
- **THEN** la revisión se ejecuta y no devuelve `AI_REVIEW_TOO_LARGE`

#### Scenario: Archivos sensibles

- **WHEN** el commit o la pull request incluye un archivo sensible
- **THEN** el contenido de ese archivo sigue sin enviarse a la IA
- **THEN** en la revisión de una pull request tampoco se envía su ruta

#### Scenario: Otras funciones de IA

- **WHEN** se genera un mensaje de commit cuyo contexto supera el «Tamaño de contexto»
- **THEN** se rechaza con `AI_CONTEXT_TOO_LARGE`, como hasta ahora

### Requirement: Informe de commit detallado

La aplicación SHALL pedir a la IA que el informe de un commit explique todos los cambios relevantes del diff por área, con el comportamiento anterior, el nuevo y los archivos implicados. El informe SHALL conservar las secciones «Qué cambia», «Riesgos y zonas sensibles», «Posibles bugs» y «Qué probar». La petición MUST exigir que no se inventen datos ausentes del diff.

#### Scenario: Commit que toca varias áreas

- **WHEN** se genera el informe de un commit que cambia varias áreas
- **THEN** se pide a la IA una explicación de cada área, con el antes, el después y sus archivos

#### Scenario: Riesgos, bugs y pruebas

- **WHEN** se genera el informe de un commit
- **THEN** se pide que cada riesgo o posible bug indique dónde está, cuándo ocurre y qué consecuencia tiene
- **THEN** se piden pruebas con sus pasos y el resultado esperado

### Requirement: Explicación detallada por fichero y hallazgo

La revisión SHALL pedir, para cada fichero revisado, qué cambia, por qué y a qué afecta, con una extensión proporcional al cambio, y para cada hallazgo el problema, su consecuencia y cómo corregirlo. SHALL admitir hasta 4 000 caracteres de explicación por fichero y bloque. Si un fichero se reparte en varios bloques, SHALL conservar la explicación de todos.

#### Scenario: Explicación extensa

- **WHEN** la IA devuelve para un fichero una explicación de 3 000 caracteres con tildes
- **THEN** el informe la muestra completa

#### Scenario: Fichero repartido en varios bloques

- **WHEN** un fichero se revisa en dos bloques con explicaciones distintas
- **THEN** el informe muestra las dos, en el orden de los bloques

### Requirement: Síntesis en toda revisión completada

Toda revisión no cancelada con al menos un bloque válido SHALL pedir una síntesis a la IA, también si la pull request cabe en un solo bloque. La síntesis SHALL incluir un resumen detallado de los cambios y su impacto, el riesgo, el cumplimiento de lo declarado, los tests que faltan y los puntos destacados, y la vista «Revisión IA» SHALL mostrarlos.

#### Scenario: Pull request pequeña

- **WHEN** termina la revisión de una pull request que cabe en un solo bloque
- **THEN** el informe muestra el resumen redactado por la IA, no solo el título y el número de ficheros

#### Scenario: Puntos destacados

- **WHEN** la síntesis trae puntos destacados
- **THEN** la vista «Revisión IA» los muestra junto al resumen

#### Scenario: Fallo de la síntesis

- **WHEN** la síntesis falla pero los ficheros se han revisado
- **THEN** el informe se marca como parcial y conserva las explicaciones y los hallazgos

#### Scenario: Revisión cancelada

- **WHEN** el usuario cancela la revisión antes de la síntesis
- **THEN** no se pide la síntesis y se conserva lo ya revisado

### Requirement: Ajustes de revisión sin topes de tokens

Los ajustes de la revisión de pull requests MUST NOT ofrecer topes de tokens de entrada, ni por llamada ni totales. SHALL conservar el máximo de ficheros y las peticiones simultáneas, y los ajustes guardados por versiones anteriores SHALL seguir cargándose.

#### Scenario: Pantalla de Ajustes

- **WHEN** el usuario abre los ajustes de la revisión con IA
- **THEN** ve el máximo de ficheros y las peticiones simultáneas
- **THEN** no ve campos de tokens de entrada

#### Scenario: Ajustes de una versión anterior

- **WHEN** el archivo de ajustes guardado contiene los topes de tokens antiguos
- **THEN** se carga sin error y conserva el resto de valores
