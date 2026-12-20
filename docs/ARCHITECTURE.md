# Rust Notes — Arquitectura

> Documento vivo. Cada fase actualiza las secciones afectadas. Las decisiones
> cerradas se registran en el §9 («Registro de decisiones»).

## 1. Análisis de requisitos

| Requisito | Consecuencia arquitectónica |
|---|---|
| Markdown abierto como fuente de verdad | Ningún dato del usuario vive solo en SQLite. La base de datos es **derivada y reconstruible**: si se borra `.rust-notes/`, no se pierde nada. |
| egui (modo inmediato) | La UI se reconstruye en cada frame → el estado debe estar **fuera** de los widgets, y los widgets no pueden hacer trabajo caro (disco, parseo de vaults, layout del grafo). |
| Sin bloquear el hilo de UI | Toda E/S de vault, indexación, layout del grafo y búsqueda corren en hilos de fondo que publican eventos. |
| Miles de notas | Explorador virtualizado, indexación incremental (mtime + hash), grafo con layout incremental y *culling*. |
| Editor propio, buffer independiente de egui | El buffer (rope + undo + selección) es un módulo sin egui; el widget solo lo pinta y le traduce eventos. |
| Extensibilidad futura (plugins) | Todo lo que el usuario puede "hacer" es una **acción/comando** registrado; los paneles y procesadores se registran a través de traits. El núcleo usa la misma API que usarán los plugins. |
| Lógica probable sin ventana | `core`, `editor`, `markdown`, `workspace` y `services` `search`, `storage` y `graph` no dependen de egui. |
| Multiplataforma | Nada específico de SO fuera de `eframe`/`rfd`; atajos con `Modifiers::COMMAND` (Ctrl/⌘). |

## 2. Arquitectura

### 2.1 Capas

```text
┌─────────────────────────────────────────────────────────────┐
│ ui/        Presentación egui. Lee una `View` inmutable,      │
│            emite `Action`s. No toca disco ni muta estado.    │
├─────────────────────────────────────────────────────────────┤
│ app/       Orquestador: posee el estado, aplica Actions,     │
│            consume ServiceEvents, compone los paneles.       │
│ commands / keymap / state / session / workspace              │
├─────────────────────────────────────────────────────────────┤
│ services/  Trabajo en segundo plano (escaneo, watcher,       │
│            autoguardado, indexación). Canal + Notifier.      │
├─────────────────────────────────────────────────────────────┤
│ core/ editor/ markdown/ storage/ search/ graph/  Dominio.    │
└─────────────────────────────────────────────────────────────┘
          las dependencias solo apuntan hacia abajo
```

### 2.2 Flujo de datos (unidireccional)

```text
  input ─► Keymap ─┐
                   ├─► Vec<Action> ─► App::apply ─► estado ─► View ─► ui (frame siguiente)
  ui (clicks) ─────┘                     │
                                         └─► BackgroundTasks ─► hilo ─► ServiceEvent
                                                                         │
                     App::logic (drena el canal al inicio del frame) ◄───┘
```

* **Acciones** (`commands/action.rs`): único modo de cambiar el estado desde
  la UI. El `CommandRegistry` asocia a cada acción sin parámetros un id
  estable, una etiqueta, una categoría y un atajo. De él salen la paleta de
  comandos y el `Keymap`, y también los menús (que muestran el atajo
  registrado). Un atajo duplicado es un error de registro, no un conflicto
  silencioso.
  Dos excepciones documentadas a «la UI no muta estado»:
  1. El widget del editor aplica al momento, sobre el `Editor` del documento
     activo, los `EditorCommand` que traduce del teclado y el ratón
     (`doc.editor_mut().apply(..)`), y la barra de búsqueda edita su
     `FindState`. Pasar cada pulsación por la cola de acciones retrasaría un
     frame la respuesta y obligaría a duplicar en `Action` todo el
     vocabulario del editor. El cambio sigue siendo un comando puro y
     probado sin UI; el widget solo decide *cuál*. Los comandos que también
     tienen atajo global o están en la paleta (negrita, deshacer, buscar…)
     sí pasan por `Action::Edit`.
  2. Los diálogos reciben `&mut Overlay` para su propio texto de entrada.

  Ambas se limitan al documento o diálogo que se muestra; la E/S sigue
  pasando por acciones.
* **Eventos de servicio**: cada petición lleva un `Generation`; los resultados
  obsoletos (p. ej. escaneo de un vault ya cerrado) se descartan.
* **Notifier**: los servicios no conocen egui; reciben un
  `Arc<dyn Fn() + Send + Sync>` que en la app llama a `request_repaint`. Sin
  bucles de repintado: egui solo repinta con input o eventos.

### 2.3 Crate único → workspace

El proyecto es **un crate con `lib` + `bin`**. La separación de capas se hace
con módulos, y `lib.rs` permite pruebas de integración sin ventana. Se dividirá
en un workspace (`rn-core`, `rn-editor`, `rn-search`, `rn-graph`,
`rn-storage`, `rust-notes`) cuando la separación aporte algo concreto
(aplazado de nuevo en la Fase 5, decisión 38): así el
compilador **impide** que el núcleo dependa de egui y las compilaciones
incrementales son más rápidas. Se pospuso desde la Fase 3 porque `editor`
depende de `core::text_stats` y `workspace` de ambos: partirlo ahora obligaría
a mover `core` a su propio crate a la vez, un cambio grande sin beneficio
inmediato. Mientras tanto, la regla «sin egui» de `core`, `editor`,
`markdown`, `workspace` y `services` se comprueba con
`grep -rnE "eframe|egui::" src/{core,editor,markdown,workspace,services,search,storage,graph}` (sin resultados).

## 3. Bibliotecas seleccionadas

| Biblioteca | Versión | Fase | Justificación |
|---|---|---|---|
| `eframe` / `egui` | 0.38 | 1 | Requisito. Backend **glow** (OpenGL): arranque y binario menores que wgpu; se cambiará a wgpu solo si hace falta (shaders del grafo). Feature `persistence` para el estado de sesión. |
| `rfd` | 0.18 | 1 | Diálogos nativos. En Linux con `xdg-portal` (sin GTK en compilación, sin tokio: usa `pollster`). |
| `serde` | 1 | 1 | Sesión, configuración, temas. |
| `thiserror` / `anyhow` | 2 / 1 | 1 | Errores tipados en el dominio; `anyhow` solo en `main`. |
| `tracing` + `tracing-subscriber` | 0.1 / 0.3 | 1 | Registro estructurado; `RUST_LOG=rust_notes=debug`. |
| `tempfile` (dev) | 3 | 1 | Vaults temporales en pruebas. |
| `notify` | 9 | 2 | Cambios externos. El *debounce* es propio (≈ 40 líneas, 250 ms de silencio y 2 s como máximo) y agrupa por ruta: `notify-debouncer-full` aportaba un caché de ids de archivo que no necesitamos, porque tras un cambio estructural se re-escanea igualmente. |
| `directories` | — | no necesario | La sesión y las preferencias viven en el almacenamiento de eframe, que ya resuelve el directorio de configuración de cada SO. |
| `ropey` | 1.6 (estable) | 3 | Buffer del editor: inserción/borrado O(log n), índices línea↔carácter, apto para archivos grandes. La 2.0 sigue en beta: no se usa. |
| `pulldown-cmark` | 0.13 | 3 | Parser de la **vista previa**, sin features por defecto (sin generador HTML). Da offsets de origen (`into_offset_iter`), que usamos para saber la línea de cada tarea. Soporta GFM (tablas, tareas, tachado, avisos), matemáticas, front matter YAML y `ENABLE_WIKILINKS`. El resaltado del editor **no** lo usa (ver decisión 15). |
| `comrak` | — | descartado | Genera AST/HTML completo; aporta poco sobre pulldown-cmark para un renderizador propio en egui y duplica el parser. |
| `syntect` | — | aplazado | Resaltado por lenguaje de los bloques de código. Añade unos 2–3 MB al binario y tiempo de carga de sintaxis; los bloques de código ya se distinguen (fuente monoespaciada, fondo y color propios). Sigue aplazado tras la F7: el binario ya ocupa ≈ 22 MB y no se ha pedido. |
| `image` | 0.25 | 3 | Decodificar imágenes locales para la vista previa (PNG, JPEG, GIF, WebP, BMP), en un hilo de fondo y con límites de memoria. Solo esos formatos: sin features por defecto. |
| `rusqlite` (`bundled`) | 0.44 | 4 | Datos derivados: notas (tamaño, mtime, hash, título), enlaces, etiquetas y propiedades, para la indexación incremental. `bundled` evita depender del SQLite del sistema; sin features por defecto (no hace falta la caché de sentencias). |
| `tantivy` | 0.27 | 5 | Texto completo con BM25, campos (`title`, `path`, `tags`), rangos de fechas. Solo features `mmap` y `lz4-compression` (sin stemmer, stopwords ni zstd). Índice en `.rust-notes/search/`, reconstruible. Binario de release: 15,0 → 22,0 MB. |
| `toml` | — | 7 | Temas y configuración editable por el usuario. |
| `chrono` | — | no necesario | Los filtros de fecha solo convierten entre fechas civiles y segundos Unix en UTC: ≈ 60 líneas en `core/date.rs`. |
| `serde_yaml` / `yaml-rust2` | — | descartado (F4) | Reserializar el YAML perdería comentarios, comillas y orden del usuario; un analizador del subconjunto habitual (escalares, listas en línea y en bloque) edita solo la línea afectada (decisión 27). |
| `uuid` | — | evaluar | Solo si hacen falta identificadores estables independientes de la ruta (p. ej. sesiones de historial). Las notas se identifican por ruta. |
| `egui_dock` | — | descartado (F2) | Solo hace falta una fila de pestañas, no paneles acoplables. Las pestañas propias (`ui/tabs.rs`, unas 150 líneas) cubren lo necesario y no atan las actualizaciones de egui a un tercero. |
| `egui_plot` | — | no previsto | El grafo se pinta con el `Painter`; no se necesita un trazador. |
| `walkdir` | — | retirado | El escaneo recursivo con `read_dir` produce directamente la estructura de árbol; walkdir obligaba a reconstruirla. |

**Política de versiones**: versión menor fijada (`0.38`, no `*`). egui rompe
API en cada versión menor (p. ej. en 0.38: `App::ui` sustituye a `update`, y
`Panel` unifica `SidePanel`/`TopBottomPanel`), así que las actualizaciones de
egui son tareas explícitas con su propia verificación.

## 4. Riesgos técnicos

| Riesgo | Impacto | Mitigación |
|---|---|---|
| **Editor de texto propio** (IME, bidi, selección, archivos grandes) | Alto | **Implementado (F3).** Buffer en `ropey`; solo se maquetan las líneas visibles (egui guarda en caché las galerías de texto); IME vía `egui::Event::Ime` con texto en composición pintado en el cursor; comandos y deshacer probados sin UI, incluida una prueba aleatoria de ida y vuelta. Pendiente: texto bidireccional (depende de egui, que aún no lo maqueta) y selección múltiple. |
| **Cambios de API de egui** | Medio | Versión fijada; UI aislada en `ui/`; la lógica no depende de egui. |
| **Cobertura tipográfica** (emoji, CJK, símbolos) | Medio | Ya observado: los glifos de símbolo no se pintan con las fuentes por defecto → iconos vectoriales propios (`ui/icons.rs`). Empaquetar fuentes (emoji, CJK) sigue pendiente tras la F7: añade varios MB; los iconos no dependen de ello. |
| **Sobrescritura de cambios externos** | Alto (pérdida de datos) | **Implementado (F2).** `SaveMode::IfUnchanged(huella)`: justo antes de escribir se relee el archivo y se compara longitud + hash FNV-1a con la huella conocida. Si difiere, se devuelve `Conflict` y no se escribe. Escritura atómica (temporal oculto en la misma carpeta + `fsync` + `rename`). Queda una ventana de carrera entre comprobar y renombrar, inevitable sin bloqueos de archivo entre procesos; el watcher la cubre después. |
| **Tormentas de eventos del watcher** (git checkout, sincronizadores) | Medio | **Implementado (F2).** Debounce con agregación por ruta. Los cambios en rutas ocultas (incluidos nuestros temporales) se ignoran. Solo los cambios estructurales provocan un re-escaneo. Las modificaciones se resuelven con una comprobación en segundo plano de las notas abiertas, y si el contenido coincide con la huella conocida (nuestra propia escritura) no pasa nada. Un error del watcher se notifica y la app sigue funcionando sin él. |
| **Coste de tantivy** (compilación, tamaño de binario) | Medio | **Medido (F5):** +7 MB en release con features mínimas. Aislado en `search/`; sin trait `SearchEngine` porque solo hay un motor (decisión 38). |
| **Grafo con miles de nodos** | Medio | Layout Barnes–Hut en hilo propio con *snapshots* de posiciones; *culling* y nivel de detalle en el pintado; nada se recalcula por frame si no cambia. |
| **Diálogo de carpeta en Linux** sin `xdg-desktop-portal` | Bajo | `rfd` devuelve `None`; alternativa: pasar la ruta por línea de órdenes (`rust-notes <vault>`). Resuelto: diálogo «Abrir o crear vault por ruta» (inicio, menú del vault y paleta). |
| **Dependencias de ejecución en Linux** (`libxkbcommon-x11`, `libGL`) | Bajo | Documentadas en README; los instaladores (Fase 7) las declaran. |
| **Plugins de terceros** | Alto (seguridad) | Ningún código de terceros nativo. Solo WASM (wasmtime) con API por capacidades, tras auditoría de diseño. |

## 5. Interfaces entre módulos

Implementado (Fases 1–3):

```rust
// core — sin egui
pub struct VaultPath(String);                 // relativa, validada, sin `..`
impl VaultPath { fn parse(&str); fn from_fs(root, full); fn join(&self, name); fn to_fs(&self, root) -> PathBuf; }
pub struct Vault;                              // raíz canónica + nombre
pub struct FileTree { root: TreeNode, stats: TreeStats }
impl FileTree { fn scan(root); fn find(&VaultPath); fn visible_rows(is_expanded); fn notes(); fn folder_paths(); }

pub struct Fingerprint { len, hash /* FNV-1a */, modified }
pub enum SaveMode { IfUnchanged(Fingerprint), CreateNew, Overwrite }
pub enum DiskCheck<T = LoadedNote> { Unchanged, Modified(T), Deleted }   // map(): los servicios lo preparan
pub struct NoteStore { root }                  // toda la E/S de notas; síncrona, llamada desde hilos
impl NoteStore {
    fn read(&VaultPath) -> Result<LoadedNote, StoreError>;          // texto + TextFormat (BOM, CRLF) + huella
    fn check(&VaultPath, known: &Fingerprint) -> Result<DiskCheck, StoreError>;
    fn save(&VaultPath, text, TextFormat, SaveMode) -> Result<Fingerprint, StoreError>; // StoreError::Conflict
    fn create_note(parent, name: Option<&str>) / create_folder(parent, name) -> Result<VaultPath, _>;
    fn rename(from, new_name) / move_to(path, folder) -> Result<VaultPath, _>;
    fn delete(path) -> Result<PathBuf, _>;     // a .rust-notes/trash/<ms>/
}

// core::links — sin egui
fn resolve_relative(from: &VaultPath, target) -> Option<VaultPath>;     // `../a%20b.md`, `/raíz`, nunca fuera del vault
fn resolve_wikilink(&FileTree, from, name) -> Resolution;                // Unique | Ambiguous(Vec) | Missing

// editor — sin egui
pub struct Editor { buffer: Buffer /* Rope */, selection, history, syntax: SyntaxCache, find: FindState, version, .. }
impl Editor {
    fn new(&str); fn reset(PreparedText);                 // recarga: conserva el cursor, vacía el historial
    fn apply(&mut self, EditorCommand, now) -> Applied;   // { text_changed, selection_changed }
    fn rope(&self) -> Rope;                               // copia O(1) para hilos (guardar, vista previa)
    fn stats(&self) -> TextStats;                         // incremental
    fn splices_since(version) -> Option<impl Iterator<Item = &LineSplice>>;  // para cachés por línea de la vista
    fn block_state(&mut self, line) -> BlockState;        // estado de bloque (código, front matter…) incremental
}
pub enum EditorCommand { Insert(String), Paste(String), Newline, Backspace, Delete, DeleteWord…, Cut,
    Move { motion: Motion, extend }, Select(Selection), SelectAll, SelectWordAt(usize), SelectLineAt(usize),
    Undo, Redo, Indent, Outdent, ToggleFormat(InlineFormat), InsertLink, ToggleTask, ToggleTaskAt(line),
    FindNext, FindPrevious, ReplaceCurrent, ReplaceAll }
fn syntax::highlight_line(line: &str, BlockState, first_line) -> Vec<Run>;  // Run { range, style: Style }

// markdown — sin egui
fn parse(&str) -> Markdown;          // Markdown { blocks: Vec<Block>, sizes: Vec<SizeHint> }
pub enum Block { Heading, Paragraph(Vec<Inline>), Quote { callout }, List { start, items }, Code, Math, Table, Rule, Html, FrontMatter, Footnote }
pub enum Inline { Text { text, style: InlineStyle, link: Option<Link> }, Image { src, alt, wiki }, Break }

// workspace — sin egui
pub struct Document { id: DocId, path, kind, mode: ViewMode, /* Editor, revisiones, DiskState, vista previa */ }
impl Document {
    fn editor(&self) -> &Editor; fn editor_mut(&mut self) -> &mut Editor;   // revisión = versión del editor
    fn begin_save(&mut self) -> Option<SaveRequest /* Rope */>; fn finish_save(rev, Result<Fingerprint, SaveFailure>);
    fn finish_load(Result<LoadedDoc, String>); fn apply_disk_check(DiskCheck<LoadedDoc>) -> DiskOutcome;
    fn begin_preview(&mut self) -> Option<(u64, Rope)>; fn finish_preview(rev, Arc<Markdown>);
    fn keep_mine(); fn needs_autosave(now, delay) -> bool;
}
pub struct Workspace { docs, active, history: NavHistory }
impl Workspace { fn open(path, kind) -> Opened; fn close(id); fn cycle(step); fn rename(from, to); fn close_within(path); }

// services — sin egui
pub type Notifier = Arc<dyn Fn() + Send + Sync>;
pub enum ServiceEvent { VaultScanned, NoteLoaded, NoteSaved, NotesChecked, FileOpFinished, FsChanged,
                         WatcherFailed, PreviewParsed, ImageDecoded }
impl BackgroundTasks {
    fn scan_vault(&mut self, root) -> Generation;
    fn load_note / save_note / check_notes / file_op(&self, NoteStore, ...);   // la carga ya construye el rope
    fn parse_markdown(&self, DocId, version, Rope); fn decode_image(&self, NoteStore, VaultPath);
    fn watch(&self, root) -> Result<VaultWatcher, notify::Error>;   // se detiene al soltarlo
    fn poll(&self) -> impl Iterator<Item = ServiceEvent>;
}

// commands
pub struct Command { id: &'static str, label, category, action: Action, shortcuts: Vec<KeyboardShortcut>, scope: Scope }
// Scope::Editor: el atajo solo actúa con el editor enfocado (o sin foco), p. ej. Ctrl+B.
impl CommandRegistry { fn with_builtins() -> (Self, Vec<RegistryError>); fn register(Command) -> Result<(), RegistryError>; }
fn palette::search(query, &CommandRegistry, notes: &[&TreeNode]) -> Vec<PaletteItem>;

// ui
pub struct View<'a> { palette, keymap, registry, session, vault, workspace, notice, panels }
fn sidebar::show(ui, &View, &mut Vec<Action>);   // mismo contrato en todos los paneles
fn editor::show(ui, &Palette, &mut Document, &DocContext, &mut EditorViews, DocOptions, &mut Actions);
```

### 5.1 Editor (Fase 3)

```text
teclado/ratón ─► ui/editor/source.rs ──EditorCommand──► Editor::apply ─► commands::* (puro) ─► Plan
                     ▲   pinta líneas visibles                               │ ediciones en coordenadas
                     │   (HeightIndex + galerías por línea)                  ▼ originales + selección final
                     └── splices_since(v) ◄── Editor::replace (única mutación del rope):
                                               recuento de palabras local, invalidación del resaltado
                                               desde la línea, búsqueda incremental, versión + 1
```

* **Comandos puros**: cada comando produce un `Plan` (ediciones ordenadas y
  sin solapes, en coordenadas del texto original, más la selección final) que
  `Editor` aplica de atrás hacia delante. Una transacción del historial guarda
  las ediciones con el texto quitado; deshacer aplica las inversas. Escribir
  agrupa hasta un límite de palabra o 1 s de pausa; los borrados contiguos se
  agrupan; formato, pegar y reemplazar son siempre un paso.
* **Resaltado**: analizador propio por líneas (`editor::syntax`). El estado
  entre líneas (`BlockState`: normal, front matter, bloque de código,
  matemáticas) se guarda por línea y se invalida desde la línea editada; las
  rachas en línea solo se calculan para las líneas visibles.
* **Vista**: `HeightIndex` (sumas prefijas) con alturas estimadas para todas
  las líneas y reales para las ya maquetadas; los `LineSplice` del editor
  permiten actualizarlo sin recorrer el documento.
* **Búsqueda**: KMP sobre los fragmentos del rope (los bytes ASCII sin
  decodificar), con plegado de mayúsculas 1:1 para que las posiciones
  coincidan. Tras una edición solo se busca de nuevo alrededor del cambio.
* **Vista previa**: `markdown::parse` en un hilo de fondo sobre una copia del
  rope, guardada por revisión en el `Document`; mientras se analiza se muestra
  la anterior. El renderizador está virtualizado por bloques de primer nivel,
  con alturas estimadas a partir de los `SizeHint` del análisis.
* **Imágenes**: `services::images` decodifica (formatos limitados, como máximo
  2048 px por lado, 64 MB de archivo, 512 MB de memoria del decodificador);
  `ui::image_cache` guarda las texturas y libera las menos usadas por encima
  de 256 MB. Las imágenes remotas no se cargan.

### 5.2 Conocimiento (Fase 4)

```text
                      ┌──────────── hilo del indexador (services::indexer) ────────────┐
VaultScanned ─Sync──► │ diff por (tamaño, mtime) → hash → analyze() solo si cambió     │
NoteSaved / FsChanged │ storage::Index::apply (una transacción)                         │
        ─Refresh────► │ KnowledgeGraph::build(notas, LinkResolver) ─► Arc<snapshot>    │──► IndexUpdated
                      └─────────────────────────────────────────────────────────────────┘
UI (inspector, sidebar) lee el Arc<KnowledgeGraph> sin bloquear; el documento activo
se analiza aparte (Derived<NoteAnalysis>, un trabajo en vuelo) para reflejar lo no guardado.
```

```rust
// core: puro, sin E/S
fn analysis::analyze(text: &str) -> NoteAnalysis;      // frontmatter, links, tags, headings
fn frontmatter::parse(text) -> Option<FrontMatter>;
fn frontmatter::set_property(text, old_key, key, value) -> Result<TextEdit, PropertyError>;
struct links::LinkResolver;                             // índice nombre→rutas y ruta→archivo
  fn resolve(&self, from, kind, target) -> Resolution;  // Found | Ambiguous(ordenadas) | Missing
  fn shortest_name(&self, from, target) -> String;
struct graph::KnowledgeGraph;                           // backlinks, rotos, etiquetas, similares
struct refactor::Relocation { from, to };
fn refactor::update_links(text, source, &Relocation, before, after) -> Vec<TextEdit>;
fn refactor::affected_notes(&KnowledgeGraph, &Relocation) -> Vec<VaultPath>;

// storage: caché derivada y desechable
struct Index;  fn open(path) / load() -> Snapshot / apply(&[IndexChange])

// services
struct Indexer; fn send(IndexRequest::{Sync(Vec<FileEntry>), Refresh(Vec<VaultPath>)})
fn relocate::run(store, FileOp, LinkPlan) -> FileOpOutcome::Renamed { updated, open_edits }
```

* **Resolución**: sin distinguir mayúsculas; `[[a/b]]` por sufijo de ruta;
  enlaces Markdown relativos a la nota (se admite omitir `.md`). Si hay varias
  candidatas se ordenan por misma carpeta, profundidad y ruta, y se usa la
  primera con un aviso.
* **Renombrar/mover**: se ejecuta la operación, se calculan las notas
  afectadas con el grafo y se preparan **todas** las ediciones antes de
  escribir. Un enlace se reescribe solo si su resolución cambiaría. Si una
  lectura o escritura falla se restauran los archivos ya escritos y se deshace
  el movimiento. Las notas abiertas no se escriben en disco: reciben sus
  ediciones (`EditorCommand::ReplaceRanges`, un paso de deshacer) si su versión
  no cambió entretanto.

### 5.3 Búsqueda (Fase 5)

```text
indexador (escribe) ── SearchIndex::apply(Upsert/Remove) ─► commit + reload
       │ SearchReader (clon)                                      │
       ▼                                                          ▼
hilo «search»: última consulta pendiente ─► search::parse ─► SearchReader::search ─► SearchFinished{id}
       ▲ Indexer::search(id, texto)        se repite al cambiar el índice
UI (pestaña Buscar) ─ Action::Search ─┘    la app descarta respuestas con id antiguo
```

* `search::query` es puro (sin tantivy) y produce cláusulas: texto (todas las
  palabras, en título ×2 o contenido), frase, exclusión, título, ruta,
  etiqueta y rangos de fecha.
* El fragmento se calcula con el mismo analizador que el índice (minúsculas y
  sin acentos), así que lo resaltado coincide con lo encontrado, prefijos
  incluidos.

### 5.4 Grafo (Fase 6)

```text
App::logic: grafo abierto y cambió (índice, filtro o nota activa en local)
   └─ LayoutRequest::Build ─► hilo «graph-layout»: GraphModel::build + Layout
                               pasos durante ≤ 15 ms, publica cada 33 ms ──► GraphLayout{model, posiciones}
                               estable → espera (0 CPU en reposo)
UI graph_view: pinta el último GraphLayout; arrastrar ─ PinGraphNode ─► el hilo fija el nodo
```

* `graph::model` aplica los filtros (local por saltos, etiqueta, carpeta,
  huérfanas) sobre `KnowledgeGraph`; `graph::layout` es Fruchterman–Reingold
  con repulsión Barnes–Hut limitada a 15·K y gravedad lineal. Determinista.
* El hilo recuerda la posición de cada nota: cambiar de filtro parte de las
  posiciones anteriores.
* Pintado: todas las aristas en una sola malla (un cuadrilátero por arista,
  recortadas a la vista), nodos como círculos, etiquetas solo con zoom ≥ 0,9
  (máximo 300) o para el nodo bajo el puntero y sus vecinos.

Previsto:

```rust

// extensibilidad (futuro): los comandos de plugins se registrarán como
// `Command` con una variante `Action::Plugin { id, args }`; no hace falta un trait.
trait PanelProvider { fn id(&self) -> &'static str; fn ui(&mut self, &mut egui::Ui, &View, &mut Actions); }
trait DocumentProcessor { fn process(&self, &mut NoteAnalysis, &str); }
```

## 6. Árbol de directorios

`✓` = existe (Fases 1–4). El resto se crea en la fase indicada, **solo**
cuando tenga contenido real.

```text
rust-notes/
├── Cargo.toml                      ✓
├── README.md  LICENSE  .gitignore  ✓
├── docs/ARCHITECTURE.md            ✓   docs/screenshots/ ✓
├── sample-vault/                   ✓ vault de ejemplo para probar
├── assets/{fonts,themes,icons}/      F7 (fuentes empaquetadas, temas TOML)
├── tests/
│   ├── vault_flow.rs               ✓ integración sin ventana
│   ├── external_changes.rs         ✓ aceptación F2: recarga / conflicto
│   └── knowledge_flow.rs           ✓ aceptación F4: resolución y renombrado
│       (aceptación F5: services::indexer::indexing_thousands_of_notes, ignorada)
└── src/
    ├── main.rs  lib.rs             ✓
    ├── app/
    │   ├── mod.rs                  ✓ estado, logic(), ui(), composición de paneles,
    │   │                             tema activo, borradores periódicos
    │   ├── handlers.rs             ✓ apply(Action), eventos, transiciones
    │   └── config.rs               ✓ keys.toml y themes/ del directorio de datos
    ├── commands/
    │   ├── action.rs               ✓ enum Action
    │   ├── mod.rs builtin.rs       ✓ CommandRegistry + comandos integrados
    │   └── palette.rs              ✓ búsqueda de la paleta (sin egui)
    ├── keymap.rs                   ✓ atajos derivados del registro
    ├── session.rs                  ✓ estado persistido (pestañas, preferencias)
    ├── state.rs                    ✓ VaultState, Overlay, Notice
    ├── core/
    │   ├── error.rs  path.rs       ✓
    │   ├── vault.rs  tree.rs       ✓
    │   ├── store.rs                ✓ NoteStore: E/S atómica, huellas, papelera
    │   ├── fuzzy.rs text_stats.rs  ✓
    │   ├── links.rs                ✓ LinkResolver: wikilinks, rutas, ambigüedad
    │   ├── text.rs                 ✓ LineIndex, TextEdit, apply_edits
    │   ├── analysis.rs             ✓ NoteAnalysis: enlaces, etiquetas, títulos
    │   ├── tags.rs frontmatter.rs  ✓ etiquetas; YAML (subconjunto) editable
    │   ├── graph.rs                ✓ KnowledgeGraph: backlinks, rotos, similares
    │   └── refactor.rs             ✓ actualización de enlaces al renombrar
    ├── workspace/
    │   ├── mod.rs                  ✓ documentos abiertos y pestañas
    │   ├── document.rs             ✓ modelo de documento (revisiones, DiskState)
    │   └── history.rs              ✓ atrás/adelante
    ├── services/
    │   ├── mod.rs scanner.rs       ✓
    │   ├── notes.rs watcher.rs     ✓ operaciones de archivo, watcher con debounce
    │   ├── images.rs               ✓ decodificación de imágenes locales
    │   ├── indexer.rs              ✓ indexación incremental (hilo propio)
    │   ├── relocate.rs             ✓ renombrar/mover con enlaces, transaccional
    │   ├── search.rs               ✓ hilo de consultas
    │   ├── layout.rs               ✓ hilo del layout del grafo
    │   └── recovery.rs             ✓ borradores de recuperación
    ├── editor/                     ✓ mod.rs (Editor) buffer.rs selection.rs history.rs
    │                                 commands.rs syntax.rs find.rs
    ├── markdown/mod.rs             ✓ Markdown → bloques para la vista previa
    ├── storage/                    ✓ mod.rs (Index) migrations.rs
    ├── search/                     ✓ query.rs index.rs snippet.rs
    ├── graph/                      ✓ model.rs layout.rs
    └── ui/
        ├── mod.rs theme.rs icons.rs widgets.rs format.rs   ✓
        ├── topbar.rs sidebar.rs center.rs                  ✓
        ├── inspector.rs statusbar.rs                       ✓
        ├── tabs.rs dialogs.rs command_palette.rs           ✓
        ├── virtual_list.rs image_cache.rs                  ✓
        ├── editor/  mod.rs source.rs style.rs              ✓ editor, estilos, métricas
        │            find_bar.rs preview.rs                 ✓ búsqueda, vista previa
        ├── search.rs                                       ✓ pestaña Buscar
        ├── graph_view.rs                                   ✓ vista de grafo
        └── settings.rs                                     ✓ Configuración y Recuperación
packaging/  rust-notes.desktop rust-notes.svg               ✓ paquete .deb
```

Cambios respecto a la estructura propuesta inicialmente:

* `ui/explorer.rs` sigue dentro de `ui/sidebar.rs` (≈ 550 líneas con las
  pestañas de etiquetas y favoritos de la F4); se separará si crece más.
* `utils/errors.rs` → `core/error.rs`: los errores pertenecen al dominio que los
  produce; un cajón de sastre `utils` tiende a acumular dependencias cruzadas.
* `ui/icons.rs` es nuevo: iconografía vectorial independiente de fuentes.
* F2: `core/fs_ops.rs` → `core/store.rs` (`NoteStore`); `services/autosave.rs`
  no existe porque el autoguardado es una política del documento
  (`Document::needs_autosave`) que el orquestador consulta en cada frame, y la
  escritura reutiliza `save_note`. `ui/workspace.rs` → `ui/center.rs`, para no
  confundirlo con el módulo `workspace/`. `app.rs` → `app/` (orquestación y manejo
  de acciones/eventos por separado).
* F3: `editor/undo.rs` → `history.rs`; no hay `layout.rs` en `editor/`
  porque la maquetación depende de las fuentes de egui y vive en
  `ui/editor/source.rs`. `ui/preview.rs` → `ui/editor/preview.rs` (comparte
  estilos y métricas con el editor). El análisis Markdown de la vista previa
  es un módulo propio (`markdown/`) y no `core/markdown.rs`: produce un modelo
  de presentación, distinto del análisis de enlaces y etiquetas de la F4.
* F4: `storage/` es `mod.rs` + `migrations.rs`: un repositorio aparte no
  aportaba nada sobre `Index` (solo hay una tabla de notas con sus derivados).
  El modelo de enlaces vive en `core/graph.rs` (en memoria) y no en SQLite,
  que solo persiste los análisis para no repetirlos (decisión 28).
* `graph/renderer.rs` → `ui/graph_view.rs`: el pintado es UI; `graph/` queda
  puro (modelo + layout) y probable sin ventana.
* F7: no hay módulo `settings/`. Las preferencias siguen en `session.rs`
  (persistidas por eframe), los temas en `ui/theme.rs` (`Palette::light`,
  `Palette::from_toml`), los atajos sobrescribibles en `commands`
  (`parse_shortcut`, `override_shortcuts`) y la lectura de archivos en
  `app/config.rs`. Las copias de seguridad son `NoteStore::backup`.

## 7. Fases y criterios de aceptación

Criterios comunes a todas las fases: `cargo build` y `cargo clippy --all-targets`
sin avisos, `cargo test` en verde, README actualizado, ninguna operación de
disco en el hilo de UI (salvo el diálogo modal nativo).

**Fase 1 — Fundación** ✅
- Ventana con barra superior, barra lateral, área central, panel derecho y barra de estado.
- Tema oscuro propio; diseño adaptable (paneles redimensionables y plegables; el derecho se oculta < 960 px y el izquierdo < 620 px).
- Abrir vault (diálogo nativo, recientes, argumento CLI); escaneo en segundo plano; explorador virtualizado con expandir/contraer y menú contextual.
- Sesión persistida (vault, recientes, paneles, carpetas expandidas).
- Rutas validadas contra *traversal*; pruebas de dominio y de integración.

**Fase 2 — Gestión de notas** ✅
- Crear/renombrar/mover/eliminar (con confirmación) notas y carpetas; escrituras atómicas.
- Pestañas (abrir, cerrar, cambiar, indicador de modificado, Ctrl+Tab/Ctrl+W), historial atrás/adelante, restauración de pestañas.
- Watcher: el árbol se actualiza solo; cambios externos en una nota abierta → recarga o conflicto.
- `CommandRegistry` + paleta de comandos (Ctrl+P).
- *Aceptación*: editar externamente una nota abierta sin cambios locales la recarga; con cambios locales muestra conflicto y nunca sobrescribe en silencio (prueba de integración).
- *Verificado*: `tests/external_changes.rs` (recarga, conflicto sin sobrescritura y guardado que compite con una edición externa no detectada) ejecutado 8 veces sin fallos intermitentes. Además, recorrido manual en la app: pestañas, autoguardado, conflicto y «Conservar mi versión», diálogo de salida con cambios sin guardar, eliminar a la papelera, mover arrastrando y con diálogo, nueva carpeta y paleta.

**Fase 3 — Editor** ✅
- Buffer `ropey` independiente de egui; cursor, selección, portapapeles, IME, deshacer/rehacer agrupado. La selección múltiple queda como evolución.
- Resaltado Markdown incremental; números de línea opcionales; buscar/reemplazar en documento. Bloques de código sin resaltado por lenguaje (syntect aplazado, decisión 16).
- Vista previa renderizada con egui (encabezados, listas, tareas marcables, tablas, citas y avisos, código, notas al pie, imágenes locales); matemáticas como fuente LaTeX.
- *Aceptación*: archivo de 5 MB se abre y edita con frames < 16 ms (medido); pruebas unitarias de buffer/undo sin UI.
- *Verificado* (release, Linux, documento de 5,1 MB y 290 000 líneas, `cargo test --release -- --ignored --nocapture`):
  - Abrir: el rope y el recuento de palabras se preparan en el hilo de carga (≈ 25–35 ms fuera de la UI); instalarlo en el documento cuesta microsegundos; primer frame ≈ 10 ms.
  - Editar: escribir al principio y al final, saltar con `Ctrl+Fin` (calcula el estado de bloque de todo el documento) y pasar páginas: peor frame ≈ 8 ms, media ≈ 0,5 ms, **también con la búsqueda abierta**.
  - Buscar en todo el documento: ≈ 11 ms (23 000 coincidencias).
  - Vista previa: análisis ≈ 150–200 ms en segundo plano; primer frame ≈ 5 ms; desplazamiento ≈ 2 ms por frame.
  - Pruebas sin UI de buffer, selección, historial, comandos, resaltado, búsqueda y Markdown, más una prueba aleatoria (40 sesiones × 60 comandos) que comprueba que deshacer todo devuelve el original, rehacer todo el final, y que estadísticas, estado de bloque y búsqueda incrementales coinciden con un cálculo completo.
  - Recorrido manual en la app: escritura y continuación de listas, deshacer, negrita, buscar/reemplazar, números de línea, selección con ratón, portapapeles del sistema en ambos sentidos, vista previa con imagen, marcar tareas y seguir wikilinks desde ella, adjunto de imagen y una nota de 5 MB.

**Fase 4 — Conocimiento** ✅
- Wikilinks `[[n]]`, `[[n|alias]]`, `[[n#h]]`, `[[ruta/n]]`; resolución con ambigüedad; enlaces rotos; crear nota desde enlace.
- Backlinks y salientes; etiquetas (`#tag`, anidadas y frontmatter); propiedades YAML editables; notas relacionadas; actualización de enlaces al renombrar o mover.
- Índice SQLite incremental en segundo plano, con migraciones y recuperación ante corrupción.
- Panel derecho (propiedades, etiquetas, tabla de contenidos, salientes, backlinks, relacionadas, información) y barra lateral (archivos, etiquetas, favoritos y recientes).
- *Aceptación*: suite de resolución con fixtures (duplicados, rutas, mayúsculas); renombrar actualiza todas las referencias de forma atómica.
- *Verificado*:
  - `tests/knowledge_flow.rs`: vault temporal con nombres duplicados, rutas y mayúsculas; backlinks, enlaces rotos y etiquetas; renombrar reescribe todas las referencias (conservando alias y títulos), no toca enlaces que seguían resolviendo igual y el índice queda coherente. Las pruebas de `core::refactor` cubren además mover notas y carpetas y conservar el estilo de ruta.
  - `services::relocate`: fallo de escritura a mitad → se restauran los archivos escritos y se deshace el renombrado; nota abierta → ediciones en memoria, no en disco.
  - `storage`: migraciones, esquema futuro, archivo corrupto (se reconstruye) y reapertura incremental.
  - Rendimiento (release, 5000 notas, 50 000 enlaces): indexación en frío ≈ 244 ms; reapertura ≈ 37 ms sin reanalizar nada; construir el grafo ≈ 45 ms; notas similares ≈ 32 µs.
  - Recorrido en la app: editar y añadir propiedades (guardadas en disco), crear nota desde un enlace roto de la vista previa, filtrar por etiqueta, renombrar con F2 con una nota que enlaza abierta (editada en memoria; el enlace ambiguo a otra nota no se tocó), saltar a un título y a la línea de un backlink, favoritos y recientes.

**Fase 5 — Búsqueda** ✅
- Índice tantivy incremental; búsqueda global (Ctrl+Shift+F) con *snippets*; filtros `tag: path: title: created: modified:`; reconstrucción automática si el índice está corrupto.
- *Verificado*:
  - Release, 10 000 notas de ≈ 300 palabras (100 000 enlaces): indexación inicial (SQLite + búsqueda) ≈ 0,88 s; reapertura ≈ 0,17 s sin reanalizar nada. Consultas (palabra, dos palabras, prefijo de 2 letras, frase, término raro, exclusión, etiqueta + texto, fecha + texto, solo fecha, título + ruta): **peor caso 11 ms**, con fragmentos para los 200 primeros.
  - Pruebas sin ventana: lenguaje de consulta y fechas; índice (acentos, prefijos, frases, pesos del título, filtros, orden por fecha, actualizar/borrar); índice dañado, de otra versión, marcado `REBUILD` y bloqueado por otra instancia (pasa a memoria); el indexador rellena la búsqueda si falta su índice sin reanalizar; hilo de consultas que responde a la última.
  - Recorrido en la app: Ctrl+Shift+F con ayuda de sintaxis, resultados resaltados al escribir, filtros con exclusión, prefijo «pla» + Enter abre la nota en la línea.
- *Aceptación*: vault sintético de 10 000 notas: consulta < 50 ms, indexación inicial medida y documentada.

**Fase 6 — Grafo** ✅
- Modelo y layout separados del pintado; grafo global y local; zoom, desplazamiento, arrastre, centrar; filtros por etiqueta/carpeta; huérfanos.
- *Aceptación*: 5 000 nodos a ≥ 60 fps en reposo (sin recalcular layout por frame).
- *Verificado*:
  - Release, 5000 nodos y 50 000 aristas aleatorias (caso extremo): frame de UI + teselación medio 8–11 ms, **peor 12–15 ms** (`ui::graph_view::tests::graph_frames`). La teselación de egui (círculos con antialiasing, etiquetas) es más de la mitad. El layout se estabiliza en ≈ 520 pasos (≈ 2,6 s, en segundo plano, mostrando el avance).
  - Pruebas sin ventana: filtros del modelo (global, local 1–2 saltos, etiqueta anidada, carpeta, huérfanas, centro conservado), aristas sin duplicados; layout determinista, agrupa lo enlazado, separa nodos superpuestos y respeta nodos fijados.
  - Recorrido en la app: vault de 5 notas (global, local con saltos, hover, arrastrar un nodo con los vecinos siguiéndolo) y vault de 3000 notas en 8 temas, donde se ven los 8 grupos.

**Fase 7 — Producto** ✅ (Linux)
- Configuración; temas Dark/Light/Sistema y TOML; atajos configurables; autoguardado configurable; recuperación tras cierre inesperado; copias de seguridad opcionales; instaladores (MSI, DMG, AppImage/deb).
- Alcance acordado: solo Linux, con paquete `.deb` (`cargo deb`). MSI, DMG y AppImage quedan fuera.
- *Verificado*:
  - Pruebas sin ventana: análisis de atajos y sobrescritura (un atajo reasignado se quita del comando anterior), `keys.toml` con errores, temas TOML (base, colores, errores), copias de seguridad (intervalo y límite de 10), borradores (ida y vuelta, carpeta por vault, borrado).
  - Recorrido en la app: editar con el autoguardado desactivado, `kill -9` → el borrador está en disco y la nota no ha cambiado; al reabrir aparece el diálogo de recuperación, «Recuperar» abre la nota con el texto como cambio sin guardar y el borrador se borra una vez guardado; salida ordenada → carpeta de borradores eliminada. Tema claro y tema propio aplicados al momento (editor, paneles, grafo); `Ctrl+Alt+G` desde `keys.toml` abre el grafo y `Ctrl+G` ya no; errores de `keys.toml` y de un tema roto visibles en Configuración; copia de seguridad con la versión anterior al guardar.
  - Paquete: `cargo deb` y `dpkg -c` (binario, `.desktop`, icono).

**Tras la F7 — pendientes de la especificación** ✅
- Objetivo 9 («insertar imágenes y archivos adjuntos»): `NoteStore::import` + `FileOp::Import` en segundo plano; se activa al soltar archivos sobre la ventana (`dropped_files`) o con el comando `edit.attachment` (selector nativo de varios archivos). Crear vaults: diálogo de ruta que crea la carpeta.
- *Verificado*: prueba de `import` (nombre libre, sin duplicar lo que ya está en el vault, carpetas rechazadas). En la app, bajo Xvfb y con un origen XDND real (GTK): crear un vault nuevo escribiendo la ruta, nueva nota, soltar una imagen con espacios en el nombre y un PDF → copiados al vault, enlaces `![](Foto%20playa.png)` y `[informe.pdf](informe.pdf)` insertados en el cursor y guardados; la vista previa muestra la imagen y el panel derecho los enlaces salientes.

**Tras la F7 — temas completos, paneles e historial** ✅
- §15 temas: `[typography]` en el TOML (tamaño del editor y de la interfaz, escala de espaciado, radio, bordes, fuentes TTF/OTF propias). Las fuentes se validan con `skrifa` (la misma versión que usa egui) antes de entregarlas: egui entra en pánico con una fuente ilegible.
- §5B dividir el área central: `Workspace::split` (dos documentos, el activo es el panel con foco); `ui::center` pinta ambos con `editor::show`.
- §12 historial básico: `NoteStore::backups`/`read_backup`, diálogo «Historial de copias», restauración en segundo plano como edición deshacible. Las copias pasan a estar activadas por defecto.
- *Verificado*: pruebas de tipografía (valores, rangos, fuente real y fuente inválida), de paneles (dividir, abrir en el panel con foco, cerrar un panel, unir) y de listado/lectura de copias. En la app: tema con DejaVu Serif, tamaños y radios aplicados y el error de una fuente inválida en Configuración; dos notas en paneles, escribir en el izquierdo y abrir un archivo en el panel con foco; restaurar una copia de hace 7 días (la versión anterior quedó como copia nueva al autoguardar) y `Ctrl+Z` devuelve el original.

## 8. Seguridad y robustez (transversal)

- Recuperación: los borradores van al directorio de datos del usuario, nunca al vault (no se sincronizan ni ensucian el índice), con escritura atómica. Solo se borran tras guardar, cerrar o descartar; los de una sesión anterior sin decidir se conservan aunque se cierre el vault.
- Una copia de seguridad que falla se registra y no impide guardar.

- `VaultPath` es la única puerta de entrada a rutas: rechaza absolutas, `..`, NUL.
- No se siguen enlaces simbólicos durante el escaneo (ni ciclos ni escape del vault).
- Abrir un vault no escribe nada en él; `.rust-notes/` se crea solo al necesitarse.
- Escrituras: temporal oculto + `fsync` + `rename`. Conflictos por longitud + hash del contenido (el mtime solo es informativo: hay sistemas de archivos con resolución de 1–2 s).
- Eliminar nunca borra: mueve a `.rust-notes/trash/<milisegundos>/` conservando la ruta relativa.
- Nombres validados de forma portable (caracteres y nombres reservados de Windows) aunque se ejecute en Linux, para que el vault siga siendo sincronizable.
- Salir, cerrar o cambiar de vault guarda antes todos los documentos; lo que no se pueda guardar se muestra en un diálogo y solo se descarta con confirmación explícita.
- Sin `unwrap()` en código de producción; los `unwrap` quedan en pruebas.

## 9. Registro de decisiones

| # | Decisión | Motivo |
|---|---|---|
| 1 | UI emite `Action`s; no muta estado | Testabilidad, paleta de comandos y plugins sobre la misma API. |
| 2 | Servicios con canal + `Notifier` genérico | Sin bloqueo del hilo UI; servicios independientes de egui. |
| 3 | Backend glow | Arranque y binario menores; suficiente para 2D. |
| 4 | Iconos vectoriales propios | Las fuentes por defecto de egui no cubren los símbolos; consistencia y escalado. |
| 5 | Sesión en el almacenamiento de eframe, no en el vault | Abrir una carpeta no debe modificarla. |
| 6 | Crate único hasta la Fase 5 (antes: Fase 3) | Evitar crates vacíos; separación por módulos mientras tanto. Ver §2.3 para el aplazamiento. |
| 7 | Diálogo de carpeta síncrono en el hilo principal | Es modal y macOS exige hilo principal para diálogos nativos. |
| 8 | MSRV 1.95 | Lo exige eframe 0.38 (notify 9 pide 1.91). |
| 9 | Comandos como datos (`Command { action }`), no como trait con `run` | Un solo camino de ejecución (`App::apply`); paleta, atajos y menús comparten la definición. |
| 10 | Huella = longitud + hash del contenido | El mtime no basta (resolución gruesa, relojes, copias que lo conservan); además permite reconocer nuestras propias escrituras en eventos del watcher. |
| 11 | Papelera dentro del vault | Funciona igual en todos los SO, se puede recuperar a mano y viaja con el vault; la papelera del sistema exigiría otra dependencia con comportamiento distinto por plataforma. |
| 12 | Editor provisional con `TextEdit` (F2, **retirado en F3**) | Permitió cerrar el ciclo abrir/editar/guardar en F2. Se sustituyó entero en F3 sin cambiar el resto de la aplicación salvo `Document`. |
| 13 | Una sola tarea de guardado en vuelo por documento, con revisiones | Los guardados nunca se adelantan entre sí; una edición durante el guardado deja el documento sucio y se guarda en la siguiente pasada. |
| 14 | Comandos del editor como funciones puras que devuelven un `Plan` | Cada comando se prueba con texto de entrada y salida, sin estado; una sola función (`Editor::replace`) muta el rope y mantiene todo lo derivado (palabras, resaltado, búsqueda, registro de líneas). |
| 15 | Resaltado del editor con analizador propio, no con pulldown-cmark | El editor necesita resultados **por línea e incrementales** (reanalizar 5 MB por tecla es inviable) y debe resaltar Markdown incompleto mientras se escribe. pulldown-cmark analiza documentos completos; se usa para la vista previa, donde sí hace falta la semántica exacta de CommonMark. Ambos pueden discrepar en casos límite (p. ej. énfasis que cruza líneas). |
| 16 | syntect aplazado | Coste de binario y de arranque sin requisito que lo exija ahora; los bloques de código ya se distinguen visualmente. |
| 17 | Negrita mediante color más brillante | Las fuentes por defecto de egui no incluyen variante negrita y egui no la sintetiza. Se empaquetarán fuentes (con negrita) en la Fase 7. |
| 18 | Selección única | La selección múltiple afecta a todos los comandos; el `Plan` ya admite varias ediciones, así que se podrá añadir sin rehacer el diseño. |
| 19 | Recargar desde disco vacía el historial de deshacer | Deshacer no debe mezclar el texto anterior con el que llegó de disco; el cursor se conserva. |
| 20 | `Inicio`/`Fin` lógicos (línea del texto, no fila visual) | Comportamiento predecible con líneas ajustadas; `Inicio` es «inteligente»: alterna entre el comienzo del contenido (tras la sangría o el marcador de lista) y la columna 0. |
| 21 | Atrás/adelante en `Ctrl+Alt+←/→` | `Alt+←/→` mueve por palabras en macOS; usarlo para navegar chocaba con el editor. |
| 22 | Preparar el texto (rope + palabras) en el hilo de carga | Construir el rope de 5 MB y contar palabras cuesta ≈ 30 ms; hacerlo en la UI provocaba un frame de 50 ms al abrir. |
| 23 | Búsqueda incremental tras editar | Recalcular sobre 5 MB en cada tecla con la búsqueda abierta superaba los 16 ms. Con patrones que se solapan consigo mismos («aa» en «aaaa»), el reparto sin solapes cerca de la edición puede diferir del de una búsqueda completa; ambos marcan apariciones reales. |
| 24 | Vista previa analizada en segundo plano y guardada por revisión | 5 MB tardan ≈ 150 ms en analizarse; la UI muestra la versión anterior mientras tanto y nunca espera. |
| 25 | Matemáticas: se muestra la fuente LaTeX | No hay un motor de composición matemática ligero en Rust puro para egui; el requisito dice «cuando sea viable». |
| 26 | Imágenes remotas no se descargan | Privacidad (abrir una nota no debe avisar a terceros) y la aplicación no necesita red. |
| 27 | Analizador YAML propio (subconjunto) para el front matter | Editar una propiedad reescribe solo sus líneas: se conservan comentarios, comillas y orden. Las estructuras que no entiende (mapas anidados) se muestran como texto y no son editables, en lugar de arriesgar el contenido. |
| 28 | SQLite como caché de análisis + grafo en memoria | Markdown es la fuente de verdad; la base solo evita reanalizar al reabrir y se puede borrar en cualquier momento. Las consultas (backlinks, etiquetas, similares) se hacen sobre un `Arc<KnowledgeGraph>` inmutable que la UI lee sin bloqueos; 5000 notas caben de sobra en memoria. |
| 29 | Índice dañado o de una versión futura → se borra y se reconstruye; si no se puede abrir, en memoria | Nunca impide abrir el vault. `quick_check` al abrir, WAL, cada lote en una transacción; un cambio en el analizador (`meta.analyzer`) fuerza reindexar. |
| 30 | Un hilo indexador que agrupa peticiones | Las ráfagas del watcher o de guardados se procesan juntas; el diff por tamaño+mtime y luego hash evita reanalizar archivos tocados sin cambios. Sin paralelismo: las medidas no lo justifican. |
| 31 | `LinkResolver` construido en el escáner | El árbol nuevo llega con su resolutor listo; la UI no recorre el vault para resolver enlaces. |
| 32 | Al renombrar solo se reescriben enlaces cuya resolución cambia | Evita tocar notas que no lo necesitan (p. ej. un `[[Plan]]` que ya apuntaba a otra nota homónima). Se conserva el estilo: los enlaces con ruta siguen con ruta; el resto usa el nombre más corto no ambiguo. |
| 33 | Renombrado con enlaces todo o nada | Se preparan todas las ediciones antes de escribir; un fallo restaura los archivos escritos y deshace el movimiento. Las notas abiertas se editan en el buffer (un paso de deshacer) para no competir con cambios sin guardar. |
| 34 | `Derived<T>` en el documento | Vista previa y análisis comparten la regla «un trabajo en vuelo por documento, se descarta si la revisión cambió». |
| 35 | Favoritos y recientes en la sesión del usuario | Igual que la decisión 5: abrir o usar un vault no debe modificarlo. |
| 36 | Fragmentos propios en lugar de `SnippetGenerator` de tantivy | El generador de tantivy no resalta coincidencias de prefijo y no da la línea; el propio reutiliza el analizador del índice y devuelve la línea para abrir la nota allí. |
| 37 | Fechas en UTC | La zona horaria local exige una dependencia con comportamiento distinto por plataforma; un desfase de horas en filtros por día es aceptable. |
| 38 | Sin trait `SearchEngine` ni workspace de crates en F5 | Solo hay un motor y la regla «sin egui» se comprueba con grep; ambas cosas añadirían código sin cambiar el comportamiento. Se harán si aparece un segundo motor o los tiempos de compilación lo justifican. |
| 39 | Escribir primero en la búsqueda y después en SQLite | Un cierre entre ambos hace que SQLite vuelva a leer esas notas y la búsqueda las sustituya (idempotente); al revés quedarían notas sin indexar. Un fallo de escritura deja la marca `REBUILD`. |
| 40 | Se busca lo guardado en disco | Indexar buffers sin guardar mezclaría versiones; el autoguardado (1,5 s) deja la diferencia en segundos. |
| 41 | Barnes–Hut con alcance limitado en vez de repulsión por rejilla | Con recorte corto los grafos muy enlazados se comprimen hasta ser O(n²) (31 ms/paso con 50 000 aristas); Barnes–Hut lo deja en ≈ 5 ms. Sin límite de alcance, los nodos sueltos acaban tan lejos que el encuadre encoge el resto. |
| 42 | El grafo ocupa el área central en lugar de ser una pestaña | Las pestañas son documentos con guardado y recarga; el grafo no tiene nada de eso. Abrir una nota o cambiar de pestaña lo cierra. |
| 43 | Sin grafo local en el panel derecho ni posiciones persistentes | El grafo local del área central cubre el caso; las posiciones se recuerdan mientras el vault está abierto. Se añadirán si hacen falta. |
| 44 | Preferencias en el almacenamiento de eframe, no en `settings.toml` | Ya se persistían ahí con la sesión y se editan desde el diálogo. Solo lo que se edita a mano (atajos, temas) va en archivos TOML. |
| 45 | `keys.toml` y `themes/` se leen al arrancar | Recargarlos en caliente exige vigilar otro directorio; reiniciar basta para algo que se cambia rara vez. |
| 46 | Borradores cada 5 s en un hilo, hash FNV-1a estable | Escribir con `fsync` en el hilo de UI bloquea; `DefaultHasher` puede cambiar entre versiones de Rust y perdería los borradores tras actualizar. |
| 47 | El texto recuperado sustituye al cargado como una edición | Queda como cambio sin guardar y se puede deshacer para volver a la versión en disco. |
| 48 | Copias de seguridad dentro del vault (`.rust-notes/backups`) | Viajan con el vault y se ven con cualquier explorador; el límite (10 por nota, una cada 10 min) acota el espacio. |
| 49 | Solo `.deb` con `cargo-deb` | Alcance acordado (solo Linux); `cargo-deb` calcula las dependencias con `dpkg-shlibdeps` sin escribir `debian/` a mano. |
| 50 | Los adjuntos se copian junto a la nota y se enlazan con Markdown relativo | Es lo que entiende cualquier editor Markdown; `![[…]]` depende de resolver nombres y puede ser ambiguo. La carpeta de adjuntos configurable se añadirá si se pide. |
| 51 | Crear un vault es «abrir una ruta que no existe» | Un único diálogo cubre crear, abrir sin portal de escritorio y rutas escritas a mano; abrir un vault reciente borrado no lo recrea. |
| 52 | Dos paneles con una sola tira de pestañas, no grupos de pestañas | Mantiene «el documento activo» como único destino de atajos y comandos; cada panel con sus pestañas exigiría duplicar ese modelo. La división no se guarda entre sesiones. |
| 53 | Restaurar una copia es una edición, no sobrescribir el archivo | Se puede revisar antes de guardar y deshacer; el autoguardado guarda primero la versión actual como copia. |
| 54 | Copias de seguridad activadas por defecto | La especificación pide un historial básico; el espacio está acotado (10 por nota, una cada 10 min). Quien ya tenía preferencias guardadas conserva su valor. |
| 55 | Grafo coloreado por la raíz de la primera etiqueta | Una nota puede tener varias etiquetas pero un nodo solo un color: la primera (frontmatter y luego texto) es la más estable. Los grupos se calculan en `graph::model` sobre los nodos visibles y se limitan a 8, porque más tonos no se distinguen; el resto queda gris. |
| 56 | PKGBUILD que compila el repositorio local | El repositorio es privado: clonarlo ya exige credenciales, y el PKGBUILD toma `git+file://` de esa copia en vez de volver a pedirlas a GitHub. Las bibliotecas que winit y glutin cargan con `dlopen` se declaran a mano, como en el `.deb`. |
