## Decisiones

1. **La consulta vive en `CliProvider`.** Un método `visible_models` reutiliza la resolución del binario, el entorno por lista blanca, la carpeta vacía y el tiempo máximo que ya usan `availability` y `account`.
2. **Directorio de configuración del perfil.** Se pasa `CODEX_HOME` cuando el perfil está aislado, porque el catálogo puede depender de la cuenta. Sin esto, Empresa podría mostrar los modelos de la sesión personal.
3. **Cualquier fallo equivale a una lista vacía.** La interfaz ya muestra «El del CLI» y «Otro…» cuando `models` está vacío, así que no hacen falta campos nuevos en el IPC ni cambios en los componentes.
4. **Visible significa `visibility == "list"`.** El nombre que se ofrece y se guarda es `slug`, el valor que recibe `-m`. Una entrada sin `visibility` o con otro valor no se muestra.
5. **Tope de salida propio de 8 MiB.** El catálogo puede incluir las instrucciones base de cada modelo y acercarse al tope general de 1 MiB. Una salida truncada se trata como fallo.
6. **Consulta en paralelo con los `--version`.** Se usa el mismo tiempo máximo, 20 s.

## Alternativas descartadas

- **Mantener la lista fija como respaldo.** Contradice la petición.
- **Guardar el catálogo en una caché de Ariadna.** Obligaría a invalidarla al cambiar de cuenta, perfil o binario. Se puede añadir si la espera molesta.
- **Leer los archivos internos de Codex.** No es una interfaz del CLI y la petición nombra el comando.

## Riesgos

- **Formato sin verificar en este repositorio.** No hay ninguna captura de `codex debug models` y aquí no se pueden ejecutar comandos. El formato `{"models":[{"slug","visibility"}]}` procede del conocimiento general de Codex. Es un comando de depuración y puede cambiar entre versiones. Si no coincide, el usuario verá la lista vacía. Hay que probarlo con el CLI real antes de publicar.
- **Espera.** Si Codex tarda, el estado de IA tarda con él, hasta 20 s. Afecta también a cada cambio de ajustes, que recalcula el estado.
- **Red.** Codex puede consultar su servicio para actualizar el catálogo. Ariadna no le envía contenido del repositorio en esa llamada.