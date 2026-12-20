# Rust Notes

**Tus notas en Markdown, enlazadas y siempre en tu disco.**

Rust Notes es una aplicación de escritorio para tomar notas y construir tu
base de conocimiento personal. Trabaja sobre una carpeta normal de archivos
Markdown (un *vault*): puedes abrirlos con cualquier otro editor,
sincronizarlos como quieras y llevártelos cuando quieras. Es nativa, rápida y
funciona sin conexión; no usa navegador embebido ni servicios en la nube.

![Rust Notes](docs/screenshots/principal.png)

## Características

### Escribe con comodidad

- Editor Markdown con resaltado mientras escribes: títulos, énfasis, listas,
  tareas, citas, tablas, bloques de código, fórmulas, enlaces y etiquetas.
- Las listas, numeraciones, tareas y citas continúan solas al pulsar `Enter`;
  `Tab` sangra y `Shift+Tab` desangra.
- Formato con un atajo (negrita, cursiva, código, tachado, resaltado), deshacer
  y rehacer inteligentes, y buscar y reemplazar dentro de la nota.
- Vista previa (`Ctrl+E`) con imágenes, tablas, avisos (`> [!NOTE]`), notas al
  pie y tareas que se marcan con un clic.
- Notas grandes sin esperas: un documento de 5 MB se edita con fluidez.

![Editor con búsqueda](docs/screenshots/editor.png)

![Vista previa](docs/screenshots/vista-previa.png)

### Enlaza tus ideas

- Enlaces internos `[[Nota]]`, `[[Nota|texto]]` y `[[Nota#Sección]]`, además
  de enlaces Markdown normales.
- **Backlinks**: en el panel derecho ves qué notas enlazan a la actual y
  saltas a la línea exacta.
- Un enlace a una nota que no existe se marca; con un clic la creas.
- Al **renombrar o mover** una nota se actualizan todos los enlaces que
  apuntan a ella.
- Panel derecho con propiedades editables (front matter YAML), etiquetas,
  tabla de contenidos, enlaces salientes, notas relacionadas e información
  del documento.

### Organiza a tu manera

- Explorador de carpetas con arrastrar y soltar, menú contextual, favoritos y
  notas recientes.
- **Etiquetas** `#idea`, anidadas `#proyecto/web` o en el front matter, con
  un filtro por etiqueta en la barra lateral.
- Pestañas, historial atrás/adelante y **dos paneles** lado a lado
  (`Ctrl+\`).
- **Imágenes y adjuntos**: arrástralos a la ventana y se copian al vault con
  su enlace ya insertado en la nota.

![Dos notas lado a lado](docs/screenshots/paneles.png)

### Encuentra cualquier cosa

- **Búsqueda global** (`Ctrl+Shift+F`) instantánea, incluso con miles de
  notas, sin distinguir mayúsculas ni acentos y con el fragmento de
  cada resultado resaltado.
- Filtros: `"frase exacta"`, `-excluir`, `title:`, `path:`, `tag:` o `#tag`,
  `created:` y `modified:` (`hoy`, `ayer`, `7d`, `2024-03`,
  `2024-01..2024-03`, `>=2024-06-01`).
- **Paleta de comandos** (`Ctrl+P`) para abrir notas y ejecutar cualquier
  acción desde el teclado.

![Búsqueda global](docs/screenshots/busqueda.png)

### Visualiza tu conocimiento

- **Grafo** interactivo (`Ctrl+G`) de todas tus notas o solo del entorno de
  la nota activa, con filtros por etiqueta y carpeta.
- Cada nota toma el **color de su primera etiqueta** (las anidadas, como
  `#ideas/activas`, comparten el de `#ideas`), con una leyenda de los grupos
  más usados.
- Acerca, desplaza, arrastra nodos y abre notas con un clic. Se mantiene
  fluido con miles de notas.

![Grafo de conocimiento](docs/screenshots/grafo.png)

### Tus datos, seguros

- Tus notas son siempre archivos `.md` legibles; los índices son datos
  auxiliares que se reconstruyen solos si hace falta.
- Guardado atómico y **autoguardado**. Si un archivo cambia fuera de la
  aplicación, se recarga, y si tú también lo habías cambiado se te pregunta
  antes de sobrescribir nada.
- **Historial de copias**: antes de sobrescribir una nota se guarda la
  versión anterior y puedes restaurarla cuando quieras.
- **Recuperación** tras un cierre inesperado: lo que no se había guardado se
  ofrece al volver a abrir.
- Eliminar mueve a una papelera dentro del vault, no borra.

![Recuperación de cambios](docs/screenshots/recuperacion.png)

### Hazla tuya

- Temas **Oscuro**, **Claro** o **Sistema**, y temas propios con tus colores,
  tipografía, tamaños, espaciado y bordes.
- Todos los atajos se pueden cambiar.
- Configuración (`Ctrl+,`) con autoguardado, números de línea, copias de
  seguridad y tema.

![Configuración y tema claro](docs/screenshots/configuracion.png)

## Instalación

### Linux (Debian, Ubuntu y derivadas)

```bash
cargo install cargo-deb
cargo deb
sudo apt install ./target/debian/rust-notes_*.deb
```

Rust Notes aparecerá en el menú de aplicaciones. También puedes lanzarlo
desde la terminal con `rust-notes` o `rust-notes ~/MisNotas`.

### Arch Linux (y derivadas: Manjaro, EndeavourOS)

```bash
sudo pacman -S --needed base-devel git rust
git clone https://github.com/antonypicon/rust-notes
cd rust-notes/packaging/arch
makepkg -si
```

`makepkg` compila, pasa los tests e instala el paquete con sus dependencias;
para desinstalarlo, `sudo pacman -R rust-notes`. Si usas `rustup` en lugar del
paquete `rust`, no instales este último. Para actualizar: `git pull` y de nuevo
`makepkg -si`.

### Desde el código fuente

Necesitas Rust 1.95 o posterior (`rustup update`).

```bash
git clone https://github.com/antonypicon/rust-notes
cd rust-notes
cargo run --release
```

En Linux hacen falta las bibliotecas gráficas habituales (`libgl1` y
`libxkbcommon-x11-0` en Debian; `libglvnd` y `libxkbcommon-x11` en Arch). Linux es la plataforma probada; en Windows y macOS se
puede compilar desde el código, pero no se distribuye instalador.

## Primeros pasos

1. **Abre un vault**: elige una carpeta con «Abrir carpeta como vault…»
   (`Ctrl+O`), o «Escribir la ruta…» para indicarla a mano; si la carpeta no
   existe, se crea. Puedes probar con la carpeta `sample-vault` incluida.
2. **Crea una nota** con `Ctrl+N` y escribe. Se guarda sola.
3. **Enlázala** escribiendo `[[` y el nombre de otra nota. Si no existe, haz
   clic en el enlace en la vista previa para crearla.
4. **Etiquétala** con `#etiqueta` y encuéntrala luego en la pestaña
   «Etiquetas» o con `Ctrl+Shift+F`.
5. **Explora** las relaciones con el grafo (`Ctrl+G`) y los backlinks del
   panel derecho.

¿No recuerdas un atajo? `Ctrl+P` muestra todos los comandos.

## Atajos de teclado

En macOS, `Ctrl` es `⌘`.

| Atajo | Acción |
|---|---|
| `Ctrl+P` | Paleta de comandos |
| `Ctrl+O` | Abrir vault |
| `Ctrl+N` | Nueva nota |
| `Ctrl+S` | Guardar |
| `F2` | Renombrar |
| `Ctrl+W` | Cerrar pestaña |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Pestaña siguiente / anterior |
| `Ctrl+Alt+←` / `Ctrl+Alt+→` | Atrás / adelante |
| `Ctrl+Shift+F` | Buscar en el vault |
| `Ctrl+G` | Grafo |
| `Ctrl+\` | Dividir en dos paneles / unir |
| `Ctrl+[` / `Ctrl+]` | Mostrar u ocultar la barra lateral / el panel derecho |
| `Ctrl+Shift+E` / `T` / `B` | Barra lateral: archivos / etiquetas / favoritos |
| `Ctrl+Shift+D` | Añadir o quitar de favoritos |
| `Ctrl+Shift+R` | Volver a escanear el vault |
| `Ctrl+,` | Configuración |
| `Ctrl+Q` | Salir |

**En el editor**

| Atajo | Acción |
|---|---|
| `Ctrl+Z` / `Ctrl+Y` | Deshacer / rehacer |
| `Ctrl+B` / `Ctrl+I` | Negrita / cursiva |
| `Ctrl+K` | Insertar enlace |
| `Ctrl+L` | Marcar o desmarcar tarea |
| `Ctrl+F` / `Ctrl+H` | Buscar / reemplazar |
| `F3` / `Shift+F3` | Siguiente / anterior coincidencia |
| `Ctrl+E` | Edición / vista previa |
| `Tab` / `Shift+Tab` | Sangrar / desangrar |

## Personalización

La configuración personal está en `~/.local/share/rust-notes/`. Los cambios
en estos archivos se aplican al reiniciar, y si algo no es válido lo verás
explicado en Configuración (`Ctrl+,`).

### Atajos: `keys.toml`

Cada línea asigna un atajo al identificador de un comando: una lista de
atajos, o `""` para quitarlo. Si el atajo lo tenía otro comando, se le quita.

```toml
"view.graph" = "Ctrl+Alt+G"
"search.global" = ["Ctrl+Shift+F", "F4"]
"app.quit" = ""
```

Identificadores útiles: `app.command-palette`, `app.settings`, `file.new-note`,
`file.save`, `file.rename`, `search.global`, `view.graph`, `view.split`,
`view.toggle-mode`, `edit.bold`, `edit.italic`, `edit.link`, `edit.find`.

### Temas: `themes/<nombre>.toml`

Cada archivo aparece con su nombre en Configuración → Tema. Todo es opcional:
lo que no indiques se toma del tema base.

```toml
base = "claro"                 # o "oscuro"

[colors]                       # #rrggbb o #rrggbbaa
accent = "#2a7ab8"
workspace_bg = "#f4ecd8"

[typography]
editor_size = 17               # texto del editor (8–40)
ui_size = 14                   # texto de la interfaz (9–24)
spacing = 1.2                  # espaciado (0,5–2)
radius = 10                    # radio de las esquinas (0–20)
border = 1                     # grosor de los bordes (0–4)
font = "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf"   # TTF/OTF
mono_font = "Iosevka.ttf"      # ruta relativa a la carpeta themes/
```

Colores disponibles: `workspace_bg`, `panel_bg`, `bar_bg`, `surface`, `hover`,
`border`, `text`, `text_muted`, `text_faint`, `text_strong`, `accent`,
`accent_text`, `selection_bg`, `folder`, `danger`, `success`, `link`, `code`,
`code_bg`, `tag_bg`, `highlight_bg`, `find_match_bg`, `find_current_bg`.

![Tema con tipografía propia](docs/screenshots/tema-propio.png)

## Dónde se guarda cada cosa

| Qué | Dónde |
|---|---|
| Tus notas y adjuntos | La carpeta del vault, tal cual |
| Índices de búsqueda y enlaces | `<vault>/.rust-notes/` (se reconstruyen solos) |
| Copias de seguridad | `<vault>/.rust-notes/backups/` (10 por nota como máximo) |
| Papelera | `<vault>/.rust-notes/trash/` |
| Configuración, atajos y temas | `~/.local/share/rust-notes/` |
| Recuperación de cambios sin guardar | `~/.local/share/rust-notes/recovery/` |

Si sincronizas el vault con otra herramienta, puedes excluir `.rust-notes/`
salvo las copias de seguridad, si quieres conservarlas.

## Para desarrolladores

```bash
cargo test                   # pruebas (no necesitan ventana)
cargo clippy --all-targets   # sin avisos
RUST_LOG=rust_notes=debug cargo run -- ./sample-vault

# Pruebas de rendimiento, en release:
cargo test --release -- --ignored --nocapture
```

Rust Notes está escrito en Rust con [egui](https://github.com/emilk/egui):
la lógica (notas, editor, enlaces, búsqueda con
[tantivy](https://github.com/quickwit-oss/tantivy), índice SQLite, grafo) no
depende de la interfaz y se prueba sin ventana. La arquitectura y las
decisiones de diseño están en [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Licencia

MIT — ver [LICENSE](LICENSE).
