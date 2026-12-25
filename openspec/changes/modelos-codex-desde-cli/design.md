## Decisiones

1. **La consulta vive en `CliProvider`.** Un método `visible_models` reutiliza la resolución del binario, el entorno por lista blanca, la carpeta vacía y el tiempo máximo que ya usan `availability` y `account`.
2. **Directorio de configuración del perfil.** Se pasa `CODEX_HOME` cuando el perfil está aislado, porque el catálogo puede depender de la cuenta. Sin esto, Empresa podría mostrar los modelos de la sesión personal.
3. **Cualquier fallo equivale a una lista vacía.** Los desplegables ya funcionan con `models` vacío, así que no hacen falta campos nuevos en el IPC.
4. **Visible significa `visibility == "list"`.** El nombre que se ofrece y se guarda es `slug`, el valor que recibe `-m`. Una entrada sin `visibility` o con otro valor no se muestra.
5. **Tope de salida propio de 8 MiB.** El catálogo puede incluir las instrucciones base de cada modelo y acercarse al tope general de 1 MiB. Una salida truncada se trata como fallo.
6. **Consulta en paralelo con los `--version`.** Se usa el mismo tiempo máximo, 20 s.
7. **«Otro…» en el diálogo, siempre y para los tres CLI.** Así el diálogo y Ajustes ofrecen lo mismo, y la opción no aparece y desaparece según falle el comando.
8. **En el diálogo, lo escrito es un borrador.** Ajustes guarda al salir del campo; el diálogo guarda solo al confirmar, como el resto de sus opciones. Un nombre no válido impide confirmar y muestra el error. Un campo vacío equivale a «El del CLI», igual que en Ajustes.
9. **«Desactivar IA» nunca queda bloqueado.** Si el nombre escrito no es válido, se desactiva la IA y el modelo guardado no cambia.
10. **Una sola expresión de validación en la interfaz.** Pasa de `AiSection.svelte` a un módulo pequeño que usan los dos componentes, para que no diverjan.
11. **Al cambiar de perfil se descartan los borradores que ya no son una opción.** La lista de Codex pasa a depender del perfil. Sin esto, el desplegable quedaría en blanco y al confirmar se enviaría un modelo que el usuario no ve. Se conservan «El del CLI», los modelos que el perfil nuevo también ofrece, el modelo guardado y lo escrito con «Otro…», que sigue a la vista en su campo.

## Alternativas descartadas

- **Mantener la lista fija como respaldo.** Contradice la petición.
- **Mostrar «Otro…» en el diálogo solo cuando falla el comando.** Exigiría distinguir el fallo en el IPC y daría un diálogo distinto de Ajustes.
- **Guardar el catálogo en una caché de Ariadna.** Obligaría a invalidarla al cambiar de cuenta, perfil o binario. Se puede añadir si la espera molesta.
- **Leer los archivos internos de Codex.** No es una interfaz del CLI y la petición nombra el comando.
- **Añadir el borrador como opción extra tras cambiar de perfil.** El desplegable no quedaría en blanco, pero ofrecería un modelo que ese perfil no tiene.
- **Borrar todos los borradores al cambiar de perfil.** Perdería elecciones que siguen siendo válidas y nombres escritos a mano.

## Riesgos

- **Formato sin verificar en este repositorio.** No hay ninguna captura de `codex debug models` y aquí no se pueden ejecutar comandos. El formato `{"models":[{"slug","visibility"}]}` procede del conocimiento general de Codex. Es un comando de depuración y puede cambiar entre versiones. Si no coincide, el usuario verá la lista vacía. Hay que probarlo con el CLI real antes de publicar.
- **Espera.** Si Codex tarda, el estado de IA tarda con él, hasta 20 s. Afecta también a cada cambio de ajustes, que recalcula el estado. Mientras se espera la respuesta a un cambio de perfil, el diálogo sigue mostrando la lista del perfil anterior; si el usuario confirma en ese intervalo, se guarda el modelo que ve seleccionado.
- **Red.** Codex puede consultar su servicio para actualizar el catálogo. Ariadna no le envía contenido del repositorio en esa llamada.