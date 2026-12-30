# lpac

Terminal ligera para macOS, en Rust: sesiones en la barra lateral, que se agrupan y renombran, y varias consolas en pestañas por sesión.

```sh
./scripts/bundle.sh          # arma dist/lpac.app
cargo run --release          # o directo, sin empaquetar
cargo test                   # incluye la app completa sin ventana, con shells reales
```

`bundle.sh` firma con el certificado *Developer ID Application* del llavero, para que macOS conserve los permisos entre versiones. `ELEPE_SIGN` permite elegir otro.

La app se llamaba *elepe console*: el identificador (`com.lopongoaca.elepe-console`) y la carpeta de datos conservan ese nombre para no perder permisos, sesiones ni notas.

## Uso

- **Renombrar**: doble clic en una sesión, grupo o pestaña. Vacío vuelve al nombre automático.
- **Agrupar**: clic derecho → *Mover a grupo*, o arrastrar sobre el grupo.
- **Ordenar**: arrastrar sesiones y grupos, que se pueden mezclar en cualquier orden. La línea turquesa marca dónde cae; el borde de un grupo es "junto a" y su centro, "dentro".
- **Fijar**: clic derecho → *Fijar arriba*, en sesiones, grupos y notas. Arrastrar junto a algo fijado también fija, y sacarlo de ahí lo suelta.
- **Agentes de IA**: un arco que gira indica que un agente trabaja; un punto naranja, que espera tu respuesta. Con Claude Code y Codex se lee de lo que ellos informan; con opencode se deduce de su actividad.
- **Servidores**: abajo a la izquierda salen los que están corriendo, con su puerto y proyecto. Clic lleva a su consola, la flecha lo abre en el navegador y el cuadro lo detiene. Un aro en vez del color indica que se levantó fuera de la app; ahí el clic abre el navegador y detenerlo pide confirmación.
- **Proyectos apagados**: bajo los servidores salen los proyectos abiertos que tienen un script de desarrollo en su `package.json`. ▶ lo levanta en una pestaña «servidor» de su sesión.
- **lazygit**: si lanzas un comando que redacta el mensaje del commit y te vas a otra pestaña, avisa cuando el editor está listo para revisarlo. Nada más de lazygit avisa.
- **Notificaciones**: si un agente termina o te necesita en una pestaña que no estás viendo, avisa macOS; un clic abre esa pestaña. Solo funcionan desde la app empaquetada.
- **Comandos que no recuerdas**: escribe `# lo que quieres hacer` y Enter; Claude Code sugiere opciones y la que elijas queda escrita, sin ejecutarse. Se envían el pedido y si hay archivos como `package.json` en la carpeta.
- **SSH**: los servidores de `~/.ssh/config` salen en esa misma lista y en ⇧⌘P. Un clic entra en una sesión propia, donde cada consola nueva también se conecta; al reabrir la app se vuelve a conectar.
- **Archivos de un servidor**: en una sesión ssh, ⇧⌘B muestra los del servidor (hace falta entrar con llave). Sigue los `cd` si el servidor pone la carpeta en el título, como Debian y Ubuntu. Al guardar comprueba que nadie más lo haya cambiado y deja una copia de lo anterior en `~/.lpac-copias`, en el servidor.
- **Notas**: ⇧⌘N abre una sesión de notas. Cada pestaña es una nota dividida en bloques, y se guarda sola en `~/Library/Application Support/elepe-console/notas`. Al cerrar una nota con texto, su archivo pasa a `notas/cerradas` con su título; se abre desde el menú *lpac → Abrir notas cerradas*. Cada bloque puede tener un lenguaje, que colorea su texto.
- **Archivos**: ⇧⌘B muestra la carpeta de la consola activa. Doble clic abre el archivo en su propia ventana; ⌘S guarda y avisa si otro programa lo cambió mientras tanto.
- **Abrir o cerrar todo**: los botones de puntas, sobre las sesiones y sobre los archivos. En los archivos no abre lo oculto ni lo generado (`node_modules`, `dist`…).
- **Enlaces**: ⌘ + clic. **Archivos**: arrastrarlos pega su ruta.
- **Punto turquesa**: una consola que no estás viendo tocó la campana.
- Con programas que capturan el ratón, Shift + arrastrar selecciona texto.

| Atajo | Acción |
| --- | --- |
| ⌘N / ⌘O | Nueva sesión / abrir carpeta como sesión |
| ⇧⌘N | Nueva sesión de notas |
| ⌘S | Exportar la nota como `.txt` |
| ⌘T / ⌘W | Nueva consola o nota / cerrarla |
| ⇧⌘W | Cerrar sesión |
| ⌘1…9, ⌃Tab, ⌥⌘← → | Cambiar de consola |
| ⌃Q | Volver a la sesión anterior; con ⌃ sostenido, elegir entre las recientes |
| ⌃1…9 | Ir a una sesión de la barra (⌃ sostenido muestra los números) |
| ⌥⌘↑ ↓ | Cambiar de sesión |
| ⌘R / ⇧⌘R | Renombrar consola / sesión |
| ⇧⌘P | Buscar sesiones, consolas y texto dentro de las notas |
| ⌘I | Sugerir comandos para la consola a la vista, también en un servidor |
| ⌘B / ⇧⌘B | Mostrar u ocultar sesiones / archivos |
| ⌘+ ⌘- ⌘0 | Tamaño de letra |
| ⌘K | Limpiar |
| ⇧Enter | Salto de línea sin enviar (Claude Code) |

En las notas, los atajos de bloques son los de Heynote:

| Atajo | Acción |
| --- | --- |
| ⌘Enter / ⌥Enter | Bloque nuevo después / antes |
| ⇧⌘Enter / ⌥⇧Enter | Bloque nuevo al final / al principio |
| ⌥⌘Enter | Dividir el bloque en el cursor |
| ⌘↑ ⌘↓ | Bloque anterior / siguiente |
| ⌘L | Elegir el lenguaje del bloque |
| ⌘A | Seleccionar el bloque |
| Retroceso | En un bloque vacío, lo quita |

## Cómo funciona

- `terminal.rs`: PTY y emulación con `alacritty_terminal`, un hilo por consola.
- `view.rs`, `glyphs.rs`: dibujo de la rejilla, teclado, ratón y selección.
- `app.rs`: barra lateral, pestañas, atajos y diálogos (egui + OpenGL).
- `files.rs`, `editor.rs`, `palette.rs`: explorador, ventanas de edición y buscador.
- `agent.rs`, `lazygit.rs`: estado de los agentes de IA y de lazygit.
- `ask.rs`: cuadro que sugiere comandos (⌘I).
- `hotkeys.rs`: lista de atajos del menú; hay que actualizarla con esta tabla.
- `ssh.rs`: servidores guardados en `~/.ssh/config` y acceso a sus archivos.
- `servers.rs`: servidores en marcha, consultados con `lsof` en un hilo aparte.
- `menu.rs`: menú de la app y «Acerca de».
- `notify.rs`: notificaciones de macOS.
- `notes.rs`: notas por bloques.
- `syntax.rs`: colores de sintaxis, para el editor y las notas.
- `model.rs`: sesiones y grupos, guardados en `~/Library/Application Support/elepe-console/state.json`.

Solo se dibuja cuando hay salida o entrada.

## Restauración

Al reabrir vuelven sesiones, grupos, nombres, carpetas y lo que estaba corriendo en cada consola (requiere zsh):

- **Se relanzan solos** los programas interactivos y servidores de desarrollo: Claude Code (en la misma conversación), lazygit, vim, htop, `pnpm dev`, `npm start`… La lista está en `is_safe`, en `restore.rs`.
- **Cualquier otro comando queda escrito** en el prompt para que decidas con Enter: así un deploy o un `git push` nunca se repite solo.
- Los comandos que empiezan con un espacio no se anotan.

Para saber qué corre, `hooks.zsh` añade dos funciones a zsh sin tocar tu configuración.
