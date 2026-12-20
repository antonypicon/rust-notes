# Rust Notes

Aplicación de escritorio para la gestión del conocimiento personal, construida
íntegramente en Rust con [egui](https://github.com/emilk/egui). Tus notas son
archivos Markdown normales en una carpeta (*vault*): sin formato propietario,
sin navegador embebido y sin conexión obligatoria.

![Rust Notes — editor con búsqueda](docs/screenshots/fase3_editor.png)

![Rust Notes — vista previa](docs/screenshots/fase3_preview.png)

![Rust Notes — grafo](docs/screenshots/fase6_grafo.png)

![Rust Notes — búsqueda global](docs/screenshots/fase5_busqueda.png)

![Rust Notes — tema claro y configuración](docs/screenshots/fase7_configuracion.png)

![Rust Notes — conocimiento: propiedades, tabla de contenidos, enlaces y backlinks](docs/screenshots/fase4_conocimiento.png)

## Estado

| Fase | Contenido | Estado |
|---|---|---|
| 1 — Fundación | Ventana, tema, paneles, explorador, sesión | ✅ |
| 2 — Gestión de notas | Crear/renombrar/mover/eliminar, pestañas, watcher, paleta de comandos | ✅ |
| 3 — Editor | Buffer propio, deshacer, resaltado, búsqueda, vista previa | ✅ |
| 4 — Conocimiento | Wikilinks, backlinks, etiquetas, propiedades, índice SQLite | ✅ |
| 5 — Búsqueda | Índice de texto completo (tantivy), filtros, fragmentos | ✅ |
| 6 — Grafo | Grafo de conocimiento interactivo | ✅ |
| 7 — Producto | Temas, configuración, atajos, copias, recuperación, paquete .deb (Linux) | ✅ |

### Qué hace hoy

**Vault y explorador (Fase 1)**

- Abre cualquier carpeta como vault: diálogo nativo (`Ctrl+O`), lista de
  recientes o argumento de línea de órdenes.
- Escanea el vault **en segundo plano** y muestra un explorador virtualizado
  (carpetas primero, notas sin extensión, ocultos excluidos).
- Panel de propiedades (documento y vault), barra de estado y diseño adaptable:
  paneles redimensionables y plegables; el derecho se oculta por debajo de
  960 px y la barra lateral por debajo de 620 px.

**Gestión de notas (Fase 2)**

- Crear notas y carpetas, renombrar (`F2`), mover (diálogo con filtro o
  **arrastrando** en el explorador) y eliminar con confirmación. Eliminar
  mueve a la papelera del vault, `.rust-notes/trash/`, de donde se puede
  recuperar a mano.
- Todas las escrituras son **atómicas**: archivo temporal, `fsync` y
  `rename`. Se conservan BOM y finales de línea CRLF.
- **Pestañas** con indicador de cambios, `Ctrl+Tab`, `Ctrl+W`, clic central
  y un historial atrás/adelante (`Ctrl+Alt+←/→`). Las pestañas abiertas se
  restauran al volver a abrir el vault.
- **Guardado** con `Ctrl+S` y **autoguardado** tras 1,5 s sin escribir
  (desactivable desde el menú del vault).
- **Cambios externos**: un *watcher* actualiza el árbol solo. Si cambia en
  disco una nota abierta sin cambios locales, se recarga. Si tiene cambios
  locales, se muestra un **conflicto** («Recargar desde disco» / «Conservar
  mi versión»), y nada se sobrescribe sin que lo decidas.
- Al salir, cerrar o cambiar de vault primero se guarda todo. Si algo no se
  puede guardar (conflicto, error), un diálogo lo explica antes de perderlo.
- **Paleta de comandos** (`Ctrl+P`): búsqueda difusa (insensible a acentos)
  sobre comandos y notas; si no hay coincidencia exacta ofrece «Crear nota».

**Editor (Fase 3)**

- **Editor propio** sobre un *rope* (`ropey`): el texto no se copia en cada
  frame y solo se maquetan las líneas visibles. Una nota de 5 MB se abre y se
  edita con frames por debajo de 16 ms (medido, ver «Desarrollo»).
- Cursor, selección con ratón (doble clic: palabra; triple: línea; arrastrar
  con desplazamiento automático) y teclado (por carácter, palabra, línea,
  página, documento; `Inicio` inteligente), portapapeles del sistema y
  métodos de entrada (IME).
- **Deshacer/rehacer** con agrupación por palabras; los comandos de formato y
  pegar son un único paso.
- **Resaltado de Markdown** mientras escribes: títulos, énfasis, código,
  bloques de código, enlaces, wikilinks, etiquetas, listas, tareas, citas,
  tablas, matemáticas, front matter y comentarios. Incremental: editar una
  línea no vuelve a analizar el documento.
- Ayudas de escritura: continuar listas, numeraciones, tareas y citas con
  `Enter` (un elemento vacío termina la lista), sangrar/desangrar con
  `Tab`/`Shift+Tab`, alternar **negrita**, *cursiva*, código, tachado y
  resaltado sobre la selección, insertar enlaces y marcar tareas.
- **Buscar y reemplazar** en la nota (`Ctrl+F`, `Ctrl+H`): mayúsculas y
  palabra completa, contador «n de m», reemplazar una o todas (un solo paso
  de deshacer). Las coincidencias se actualizan al editar sin volver a
  recorrer el documento.
- Números de línea opcionales (paleta → «Mostrar u ocultar números de
  línea») y posición del cursor en la barra de estado.
- **Vista previa** (`Ctrl+E` o el icono del ojo): títulos, párrafos con
  formato, listas anidadas, **tareas que se marcan con un clic** (modifican el
  texto), citas y avisos (`> [!NOTE]`), bloques de código, tablas, notas al
  pie, front matter, separadores, matemáticas (se muestra la fuente LaTeX) e
  **imágenes locales** del vault (también `![[imagen.png]]`). Los enlaces
  abren notas (relativos o `[[wikilinks]]`) o el navegador del sistema. Las
  imágenes remotas no se descargan.
- Las imágenes adjuntas se pueden abrir en su propia pestaña.

**Conocimiento (Fase 4)**

- **Wikilinks** `[[nota]]`, `[[nota|alias]]`, `[[nota#título]]` y
  `[[carpeta/nota]]`, además de enlaces Markdown relativos. La resolución no
  distingue mayúsculas, admite rutas y, si hay varias notas con el mismo
  nombre, elige la más cercana (misma carpeta, menos profundidad) y avisa de
  la ambigüedad.
- **Enlaces rotos** atenuados en la vista previa; un clic **crea la nota**
  (con sus carpetas) y la abre.
- Panel derecho: **Propiedades** editables (YAML del front matter; añadir,
  cambiar y quitar sin reescribir el resto del archivo), **Etiquetas**,
  **Tabla de contenidos** (salta al título), **Enlaces salientes**
  (ambiguos y rotos marcados), **Backlinks** (abren la nota en la línea del
  enlace), **Notas relacionadas** (comparten etiquetas o propiedades),
  información del documento y lista de enlaces rotos del vault.
- **Etiquetas** `#tag`, anidadas `#a/b` y del front matter (`tags:`), con una
  pestaña en la barra lateral que filtra notas por etiqueta (`#a` incluye
  `#a/b`).
- **Favoritos** y **notas recientes** por vault en la barra lateral.
- **Renombrar o mover actualiza los enlaces** de todas las notas afectadas de
  forma atómica: o se reescriben todas, o se deshace todo (también el
  renombrado). Solo se tocan los enlaces cuyo destino cambiaría; las notas
  abiertas se editan en memoria (un único paso de deshacer).
- **Índice en SQLite** (`.rust-notes/index.sqlite`) con los datos derivados;
  el Markdown sigue siendo la fuente de verdad. Se actualiza en segundo plano
  e incrementalmente (tamaño, fecha y hash), se migra por versiones y, si está
  dañado, se reconstruye solo. 5000 notas se indexan en ~0,25 s y se reabren
  en ~40 ms.

**Búsqueda (Fase 5)**

- **Búsqueda global** (`Ctrl+Shift+F` o la lupa de la barra lateral) en
  título, nombre y contenido, sin distinguir mayúsculas ni acentos, con
  resultados mientras escribes (la última palabra cuenta como prefijo).
- Cada resultado muestra la línea que mejor coincide con las palabras
  resaltadas; al pulsarlo (o `Enter` para el primero) se abre la nota en esa
  línea.
- Sintaxis: `"frase exacta"`, `-excluir`, `title:`, `path:`, `tag:x` o `#x`
  (incluye etiquetas anidadas), `created:` y `modified:` con fechas
  (`2024`, `2024-03`, `2024-03-15`, `hoy`, `ayer`, `7d`, `2w`), operadores
  `> >= < <=` e intervalos `2024-01..2024-03`. Las fechas son UTC.
- Índice tantivy en `.rust-notes/search/`, actualizado en segundo plano junto
  al de enlaces. Si falta, es de otra versión o está dañado, se reconstruye
  solo; la paleta tiene «Reconstruir índices». Con 10 000 notas: indexación
  inicial ≈ 0,9 s y consultas ≤ 11 ms.
- Busca en lo guardado en disco: los cambios sin guardar de una nota abierta
  aparecen tras guardar (o tras el autoguardado).

**Grafo (Fase 6)**

- **Grafo** (`Ctrl+G`) en el área central: notas como nodos (mayores cuantos
  más enlaces) y enlaces resueltos como aristas.
- **Global** o **local** (la nota activa hasta 1, 2 o 3 saltos); filtros por
  etiqueta, carpeta y notas huérfanas.
- Rueda para acercar (alrededor del puntero), arrastrar el fondo para
  desplazarse, arrastrar un nodo para moverlo (el resto se reacomoda),
  «Centrar» o doble clic para encuadrar, clic para abrir la nota. Al pasar
  el ratón se resaltan los vecinos; los títulos aparecen al acercarse.
- El layout se calcula en segundo plano y se detiene al estabilizarse: en
  reposo no consume CPU. Con 5000 notas y 50 000 enlaces cada frame tarda
  ≤ 15 ms.

**Adjuntos y vaults**

- **Insertar imágenes y adjuntos**: arrastra archivos desde el gestor de
  archivos a la ventana, o usa «Insertar imagen o adjunto…» en la paleta.
  Se copian junto a la nota activa (`foto.png`, `foto 1.png`… si el nombre
  existe) y se inserta el enlace en el cursor: `![](foto.png)` para imágenes
  y `[informe.pdf](informe.pdf)` para el resto. Un archivo que ya está en el
  vault no se copia, solo se enlaza. Sin nota abierta se copian a la carpeta
  actual.
- **Abrir o crear un vault escribiendo la ruta** (pantalla de inicio, menú
  del vault o paleta): admite `~/` y crea la carpeta si no existe. Sirve
  también en Linux sin `xdg-desktop-portal`, donde no hay selector nativo.

  ![Adjuntos insertados](docs/screenshots/adjuntos.png)

**Paneles divididos**

- `Ctrl+\` divide el área central en dos: la nota activa pasa a la derecha y
  la anterior queda a la izquierda. El panel con el foco lleva una línea de
  acento; hacer clic en un panel lo enfoca y abrir una nota (pestaña,
  explorador, enlace o búsqueda) la muestra en ese panel. Cerrar una de las
  dos notas, o volver a pulsar `Ctrl+\`, une el área.

  ![Dos paneles](docs/screenshots/paneles.png)

**Producto (Fase 7)**

- **Configuración** (`Ctrl+,`): tema (Sistema, Oscuro, Claro o uno propio),
  autoguardado y su retardo, números de línea y copias de seguridad. Los
  cambios se aplican al momento; «Sistema» sigue al tema del escritorio.
- **Copias de seguridad e historial** (activadas por defecto; se pueden
  desactivar): antes de sobrescribir una nota se copia la versión anterior a
  `.rust-notes/backups/<ruta>/<marca>.md`; como mucho una cada 10 minutos por
  nota y se conservan las 10 últimas. «Historial de copias de la nota» (paleta
  o panel derecho) las lista; «Restaurar» pone esa versión como cambio sin
  guardar, que `Ctrl+Z` deshace.

  ![Historial de copias](docs/screenshots/copias.png)
- **Recuperación tras un cierre inesperado**: cada 5 s se copian los
  documentos con cambios sin guardar a `~/.local/share/rust-notes/recovery/`.
  Si la aplicación se cierra mal, al volver a abrir el vault se ofrece
  recuperarlos (se abren como cambios sin guardar) o descartarlos.

  ![Diálogo de recuperación](docs/screenshots/fase7_recuperacion.png)
- **Atajos y temas en archivos** dentro de `~/.local/share/rust-notes/`
  (se leen al arrancar; los errores se muestran en Configuración):

  ```toml
  # keys.toml — id del comando (ver la paleta) = atajo, lista o "" para quitarlo
  "view.graph" = "Ctrl+Alt+G"
  "search.global" = ["Ctrl+Shift+F", "F4"]
  "app.quit" = ""
  ```

  ```toml
  # themes/sepia.toml — aparece como «sepia» en Configuración
  base = "claro"                 # o "oscuro"
  [colors]                       # #rrggbb o #rrggbbaa
  accent = "#2a7ab8"
  workspace_bg = "#f4ecd8"
  [typography]                   # todo opcional
  editor_size = 17               # texto del editor y la vista previa (8–40)
  ui_size = 14                   # texto de la interfaz (9–24)
  spacing = 1.2                  # escala de espaciados y márgenes (0,5–2)
  radius = 10                    # radio de las esquinas (0–20)
  border = 1                     # grosor de los bordes (0–4)
  font = "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf"   # TTF/OTF; relativa a themes/
  mono_font = "Iosevka.ttf"
  ```

  ![Tema con tipografía propia](docs/screenshots/tema_tipografia.png)

  Colores: `workspace_bg panel_bg bar_bg surface hover border text
  text_muted text_faint text_strong accent accent_text selection_bg folder
  danger success link code code_bg tag_bg highlight_bg find_match_bg
  find_current_bg`.

## Requisitos

- Rust ≥ 1.95 (lo exige eframe 0.38) (`rustup update`).
- Linux: bibliotecas de ejecución de X11/Wayland y OpenGL habituales
  (`libxkbcommon-x11-0`, `libgl1`). Para el diálogo de carpetas hace falta
  `xdg-desktop-portal`; si no está disponible, usa «Escribir la ruta…» o
  pasa el vault como argumento.
- Windows y macOS: sin dependencias adicionales.

## Uso

```bash
cargo run --release                       # abre el último vault usado
cargo run --release -- ./sample-vault     # abre un vault concreto
RUST_LOG=rust_notes=debug cargo run       # registro detallado
```

### Paquete .deb (Linux)

```bash
cargo install cargo-deb
cargo deb                                  # target/debian/rust-notes_<versión>_<arq>.deb
sudo apt install ./target/debian/rust-notes_*.deb
```

Instala el binario en `/usr/bin`, la entrada de menú y el icono. Las
dependencias de bibliotecas se calculan solas (`dpkg-shlibdeps`). Por ahora
solo se empaqueta para Linux; MSI, DMG y AppImage quedan pendientes.

### Atajos

`Ctrl` es `⌘` en macOS.

| Atajo | Acción |
|---|---|
| `Ctrl+P` | Paleta de comandos |
| `Ctrl+O` | Abrir vault |
| `Ctrl+N` | Nueva nota (en la carpeta actual) |
| `Ctrl+S` | Guardar |
| `F2` | Renombrar |
| `Ctrl+W` | Cerrar pestaña |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Pestaña siguiente / anterior |
| `Ctrl+Alt+←` / `Ctrl+Alt+→` | Atrás / adelante |
| `Ctrl+Shift+R` | Volver a escanear el vault |
| `Ctrl+[` | Mostrar/ocultar barra lateral |
| `Ctrl+]` | Mostrar/ocultar panel derecho |
| `Ctrl+Shift+F` | Buscar en el vault |
| `Ctrl+G` | Mostrar u ocultar el grafo |
| `Ctrl+\` | Dividir el área central en dos paneles (o unirla) |
| `Ctrl+Shift+E` | Barra lateral: archivos |
| `Ctrl+Shift+T` | Barra lateral: etiquetas |
| `Ctrl+Shift+B` | Barra lateral: favoritos y recientes |
| `Ctrl+Shift+D` | Añadir/quitar la nota de favoritos |
| `Ctrl+,` | Configuración |
| `Ctrl+Q` | Salir |

**En el editor**

| Atajo | Acción |
|---|---|
| `Ctrl+Z` / `Ctrl+Y` (o `Ctrl+Shift+Z`) | Deshacer / rehacer |
| `Ctrl+X` / `Ctrl+C` / `Ctrl+V` | Cortar / copiar / pegar |
| `Ctrl+A` | Seleccionar todo |
| `Ctrl+B` / `Ctrl+I` | Negrita / cursiva |
| `Ctrl+K` | Insertar enlace |
| `Ctrl+L` | Marcar o desmarcar tarea |
| `Ctrl+F` / `Ctrl+H` | Buscar / reemplazar |
| `F3` / `Shift+F3` | Coincidencia siguiente / anterior |
| `Ctrl+E` | Alternar edición y vista previa |
| `Tab` / `Shift+Tab` | Sangrar / desangrar (listas o selección) |
| `Ctrl+←/→`, `Ctrl+Retroceso/Supr` | Moverse / borrar por palabras (`⌥` en macOS) |
| `Ctrl+Inicio` / `Ctrl+Fin` | Principio / final del documento |

Todos se pueden cambiar en `keys.toml` (ver Fase 7). Los comandos sin atajo están en la paleta, entre ellos nueva carpeta, mover,
eliminar, guardar todo, cerrar vault, expandir/contraer todo y activar o
desactivar el autoguardado.

## Desarrollo

```bash
cargo test                       # pruebas unitarias e integración (sin ventana)
cargo clippy --all-targets       # debe terminar sin avisos

# Rendimiento con un documento de 5 MB (editor y vista previa), en release:
cargo test --release -- --ignored --nocapture large_document preview_large

# Aceptación F5: indexación de 10 000 notas y tiempos de consulta, en release:
cargo test --release --lib indexing_thousands -- --ignored --nocapture

# Aceptación F6: frames del grafo con 5000 nodos y 50 000 aristas, en release:
cargo test --release --lib graph_frames -- --ignored --nocapture
```

Arquitectura, decisiones, riesgos y criterios de aceptación de cada fase:
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

```text
src/
├── main.rs        arranque, logging, ventana
├── app/           orquestador: estado, acciones, eventos, transiciones y
│                  archivos de configuración (keys.toml, themes/)
├── commands/      acciones, registro de comandos y búsqueda de la paleta
├── keymap.rs      atajos → acciones (derivado del registro)
├── session.rs     estado persistido entre ejecuciones
├── state.rs       estado en memoria (vault abierto, diálogos, avisos)
├── core/          dominio sin egui: rutas, árbol, NoteStore (E/S atómica),
│                  resolución de enlaces, análisis de notas, front matter,
│                  etiquetas, grafo de conocimiento y refactorización de enlaces
├── storage/       índice SQLite (datos derivados) y migraciones
├── search/        búsqueda: lenguaje de consulta, índice tantivy, fragmentos
├── graph/         grafo: modelo filtrado y layout de fuerzas (Barnes–Hut)
├── editor/        motor del editor sin egui: buffer, selección, historial,
│                  comandos, resaltado y búsqueda
├── markdown/      Markdown → modelo de bloques para la vista previa
├── workspace/     documentos abiertos, pestañas e historial (sin egui)
├── services/      segundo plano: escaneo, carga/guardado, operaciones, watcher,
│                  análisis de Markdown e imágenes, indexador, renombrado
│                  con actualización de enlaces, hilo de consultas, layout del
│                  grafo y borradores de recuperación
└── ui/            presentación egui: paneles, pestañas, editor, diálogos
packaging/         entrada de menú e icono para el paquete .deb
```

## Licencia

MIT — ver [LICENSE](LICENSE).
