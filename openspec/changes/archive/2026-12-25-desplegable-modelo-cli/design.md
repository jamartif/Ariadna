## Decisiones

1. **Lista fija para Codex en `suggested_models`.** Es el mecanismo que ya usan Claude y Copilot y llega a la UI por `ProviderState.models` sin tocar el IPC. Lista inicial: `gpt-5.5`, `gpt-5.4`, `gpt-5.4-mini`.
   - Descartado: preguntar los modelos al CLI al abrir la pantalla. El repositorio documenta que `--help` no los publica y no hay otro comando verificado; añadiría un proceso y un formato de salida sin comprobar.
   - Descartado: leer archivos internos de Codex. Es un formato no documentado en el proyecto.
2. **En el diálogo, el modelo es un borrador** hasta pulsar el botón principal, como ya ocurre con el proveedor. Solo se envía el del CLI elegido y solo si cambió.
3. **El desplegable del diálogo solo aparece con un CLI concreto.** En «Automático» no se sabe cuál se usará; se aplica el modelo guardado de cada uno.
4. **«Otro…» se queda solo en Ajustes.** Permite usar modelos nuevos sin esperar a otra versión. En el diálogo no se ofrece, para que no haya que escribir nada.

## Riesgos

- **Los nombres de Codex no están verificados con el CLI real** en este repositorio, y su disponibilidad puede depender de la cuenta. Si uno no vale, la petición a la IA fallará con el error del CLI. Se mitiga manteniendo «El del CLI» por defecto y «Otro…» en Ajustes; conviene probar los nombres antes de publicar.
- La lista fija envejece y habrá que actualizarla a mano, como la de Claude.
- El modelo se guarda por CLI y es común a los perfiles Personal y Empresa. Ya es así hoy y no cambia.