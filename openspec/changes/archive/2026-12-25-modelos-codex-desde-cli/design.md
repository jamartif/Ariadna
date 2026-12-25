## Decisiones

1. **La consulta vive en `CliProvider`.** Un método `visible_models` reutiliza la resolución del binario, el entorno por lista blanca, la carpeta vacía y el tiempo máximo que ya usan `availability` y `account`.
2. **Directorio de configuración del perfil.** Se pasa `CODEX_HOME` cuando el perfil está aislado, porque el catálogo puede depender de la cuenta. Sin esto, Empresa podría mostrar los modelos de la sesión personal.
3. **Cualquier fallo equivale a una lista vacía.** Los desplegables ya funcionan con `models` vacío, así que no hacen falta campos nuevos en el IPC.
4. **Visible significa `visibility == "list"`.** La salida real aportada por el usuario confirma un objeto con el array `models` y, en cada modelo, `slug` y `visibility`; su primer modelo, `gpt-reserve`, lleva `"visibility":"hide"` y por tanto no se ofrece. Una entrada sin `visibility` o con otro valor tampoco se muestra.
5. **Se muestra y se guarda `slug`.** Es el valor que recibe `-m`. La salida trae también `display_name`, pero usarlo exigiría cambiar el IPC y los desplegables, y la petición no lo pide.
6. **Tope de salida propio de 8 MiB.** La salida real incluye las instrucciones completas de cada modelo (`model_messages.instructions_template`) y puede acercarse al tope general de 1 MiB. Una salida truncada se trata como fallo.
7. **Consulta en paralelo con los `--version`.** Se usa el mismo tiempo máximo, 20 s.
8. **«Otro…» en el diálogo, siempre y para los tres CLI.** Confirmado por el usuario. Así el diálogo y Ajustes ofrecen lo mismo.
9. **En el diálogo, lo escrito es un borrador.** Ajustes guarda al salir del campo; el diálogo guarda solo al confirmar, como el resto de sus opciones. Un nombre no válido impide confirmar y muestra el error. Un campo vacío equivale a «El del CLI», igual que en Ajustes.
10. **«Desactivar IA» nunca queda bloqueado.** Si el nombre escrito no es válido, se desactiva la IA y el modelo guardado no cambia.
11. **Una sola expresión de validación en la interfaz.** Pasa de `AiSection.svelte` a un módulo pequeño que usan los dos componentes, para que no diverjan.
12. **Al cambiar de perfil se descartan los borradores que ya no son una opción.** La lista de Codex pasa a depender del perfil. Sin esto, el desplegable quedaría en blanco y al confirmar se enviaría un modelo que el usuario no ve. Se conservan «El del CLI», los modelos que el perfil nuevo también ofrece, el modelo guardado y lo escrito con «Otro…», que sigue a la vista en su campo.
13. **Un solo cambio de perfil a la vez.** Un estado `switching` deshabilita los radios de perfil hasta que termina `ai.setProfile`. Sin esto, volver al perfil anterior durante la espera no lanzaría otra petición, porque `ai.state` aún lo tiene, y el diálogo quedaría marcando un perfil con la lista del otro.
14. **Si el cambio falla, se marca de nuevo el perfil en uso.** `ai.setProfile` captura el error y deja `ai.state` como estaba. Si el perfil nuevo siguiera marcado, se vería con la lista del anterior.
15. **El foco no se pierde al deshabilitar los radios.** El radio pulsado tiene el foco y, al deshabilitarlo, el navegador puede llevarlo fuera del diálogo, donde Escape y la trampa de foco no actúan. El foco pasa al diálogo durante la espera y vuelve al radio marcado si el usuario no lo ha movido.

## Alternativas descartadas

- **Mantener la lista fija como respaldo.** Contradice la petición.
- **Mostrar «Otro…» en el diálogo solo cuando falla el comando.** Exigiría distinguir el fallo en el IPC y daría un diálogo distinto de Ajustes.
- **Guardar el catálogo en una caché de Ariadna.** Obligaría a invalidarla al cambiar de cuenta, perfil o binario. Se puede añadir si la espera molesta.
- **Leer los archivos internos de Codex.** No es una interfaz del CLI y la petición nombra el comando.
- **Añadir el borrador como opción extra tras cambiar de perfil.** El desplegable no quedaría en blanco, pero ofrecería un modelo que ese perfil no tiene.
- **Borrar todos los borradores al cambiar de perfil.** Perdería elecciones que siguen siendo válidas y nombres escritos a mano.
- **Permitir varios cambios de perfil seguidos.** Exigiría encolar peticiones o descartar respuestas antiguas. Deshabilitar los radios es más simple.

## Riesgos

- **Valor de los modelos visibles.** La muestra aportada está cortada dentro del primer modelo, que es oculto (`hide`). El valor `list` de los visibles no aparece en ella: procede del conocimiento general de Codex. Si fuera otro, la lista saldría vacía y quedarían «El del CLI» y «Otro…». Conviene comprobarlo con el CLI real antes de publicar.
- **Comando de depuración.** Su formato puede cambiar entre versiones de Codex. El efecto sería el mismo: lista vacía.
- **Espera.** Si Codex tarda, el estado de IA tarda con él, hasta 20 s. Afecta también a cada cambio de ajustes, que recalcula el estado. Mientras se espera la respuesta a un cambio de perfil, los radios de perfil están deshabilitados y el diálogo sigue mostrando la lista del perfil anterior; si el usuario confirma en ese intervalo, se guarda el modelo que ve seleccionado.
- **Cerrar y reabrir durante un cambio de perfil.** `switching` pertenece al diálogo abierto. Si el usuario lo cierra y lo reabre antes de que llegue la respuesta, el diálogo nuevo parte del perfil anterior y puede acabar con la lista del otro. Volver a cerrarlo y abrirlo lo corrige. Se acepta por ser un caso poco frecuente.
- **Red.** Codex puede consultar su servicio para actualizar el catálogo. Ariadna no le envía contenido del repositorio en esa llamada.