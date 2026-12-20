//! Orquestador de la aplicación: posee el estado, aplica las [`Action`]s que
//! emite la UI, consume los eventos de los servicios de fondo y compone la
//! distribución de paneles de la ventana.
//!
//! * `mod.rs`: estado, ciclo de vida de eframe y composición de paneles.
//! * `handlers.rs`: aplicación de acciones y eventos de servicio.

mod config;
mod handlers;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{self, CentralPanel, Frame, Margin, Panel, ViewportCommand};

use crate::commands::{Action, CommandRegistry};
use crate::keymap::Keymap;
use crate::services::{
    BackgroundTasks, GraphLayouter, Indexer, LayoutRequest, RecoveryDir, VaultWatcher,
};
use crate::session::{STORAGE_KEY, SessionState};
use crate::state::{GraphRequestKey, Notice, Overlay, Transition, VaultState};
use crate::ui::center::CenterView;
use crate::ui::editor::{DocOptions, EditorViews, editor_id};
use crate::ui::image_cache::ImageCache;
use crate::ui::theme::{self, Palette};
use crate::ui::{PanelVisibility, View, center, dialogs, inspector, sidebar, statusbar, topbar};
use crate::workspace::{DocId, DocKind, LoadState, ViewMode, Workspace};

/// Por debajo de este ancho de ventana se oculta el panel derecho.
const RIGHT_PANEL_MIN_WINDOW: f32 = 960.0;
/// Por debajo de este ancho de ventana se oculta también la barra lateral.
const LEFT_PANEL_MIN_WINDOW: f32 = 620.0;

pub struct RustNotesApp {
    palette: Palette,
    registry: CommandRegistry,
    keymap: Keymap,
    session: SessionState,
    vault: Option<VaultState>,
    workspace: Workspace,
    tasks: BackgroundTasks,
    /// Mantiene viva la observación del vault abierto.
    watcher: Option<VaultWatcher>,
    notice: Option<Notice>,
    overlay: Option<Overlay>,
    /// Pestañas que se cerrarán en cuanto termine su guardado.
    pending_close: HashSet<DocId>,
    /// Transición (salir, cambiar de vault…) esperando a que terminen los guardados.
    pending_transition: Option<Transition>,
    /// Transición bloqueada por cambios que no se pudieron guardar; el diálogo
    /// de confirmación decide si se descartan.
    blocked_transition: Option<Transition>,
    /// La ventana puede cerrarse (todo guardado o descartado).
    allow_close: bool,
    /// Estado de presentación de los editores (alturas, cachés de maquetación).
    editor_views: EditorViews,
    images: ImageCache,
    /// Hilo del índice del vault abierto (se detiene al soltarlo).
    indexer: Option<Indexer>,
    /// Línea a mostrar cuando termine de cargarse un documento (backlinks).
    pending_reveal: Option<(DocId, usize)>,
    /// Hilo del layout del grafo (se arranca al abrir el grafo por primera vez).
    layouter: Option<GraphLayouter>,
    /// Temas TOML propios (`themes/`).
    themes: Vec<(String, Palette)>,
    /// Errores de `keys.toml` y `themes/`, para el diálogo de configuración.
    config_errors: Vec<String>,
    /// Borradores de recuperación del vault abierto.
    recovery: Option<RecoveryDir>,
    /// Documentos con borrador escrito y la revisión copiada.
    drafted: HashMap<DocId, (crate::core::VaultPath, u64)>,
    last_draft: Instant,
    /// Borradores de una sesión anterior aún sin decidir (diálogo abierto).
    stale_drafts: Vec<(crate::core::VaultPath, String)>,
    /// Texto recuperado que sustituirá al del documento cuando cargue.
    pending_restore: HashMap<DocId, String>,
}

/// Cada cuánto se copian los documentos sin guardar a los borradores.
const DRAFT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

/// Construye la [`View`] a partir de campos sueltos para que el préstamo sea
/// disjunto del resto (`workspace` mutable para el editor, `overlay` mutable
/// para las ventanas modales).
macro_rules! view {
    ($app:expr, $panels:expr) => {
        View {
            palette: &$app.palette,
            keymap: &$app.keymap,
            registry: &$app.registry,
            session: &$app.session,
            vault: $app.vault.as_ref(),
            workspace: &$app.workspace,
            notice: $app.notice.as_ref(),
            panels: $panels,
        }
    };
}

impl RustNotesApp {
    /// `initial_vault` (argumento de línea de órdenes) tiene prioridad sobre
    /// el último vault de la sesión anterior.
    pub fn new(cc: &eframe::CreationContext<'_>, initial_vault: Option<PathBuf>) -> Self {
        let session: SessionState = cc
            .storage
            .and_then(|s| eframe::get_value(s, STORAGE_KEY))
            .unwrap_or_default();

        let (mut registry, errors) = CommandRegistry::with_builtins();
        for err in errors {
            tracing::error!(%err, "conflicto en el registro de comandos");
        }
        let mut config_errors = config::load_keys(&mut registry);
        let keymap = Keymap::from_registry(&registry);
        let (themes, theme_errors) = config::load_themes();
        config_errors.extend(theme_errors);
        for err in &config_errors {
            tracing::warn!(%err, "configuración");
        }

        let repaint_ctx = cc.egui_ctx.clone();
        let tasks = BackgroundTasks::new(Arc::new(move || repaint_ctx.request_repaint()));

        let mut app = Self {
            palette: Palette::dark(),
            registry,
            keymap,
            session,
            vault: None,
            workspace: Workspace::default(),
            tasks,
            watcher: None,
            notice: None,
            overlay: None,
            pending_close: HashSet::new(),
            pending_transition: None,
            blocked_transition: None,
            allow_close: false,
            editor_views: EditorViews::default(),
            images: ImageCache::default(),
            indexer: None,
            pending_reveal: None,
            layouter: None,
            themes,
            config_errors,
            recovery: None,
            drafted: HashMap::new(),
            last_draft: Instant::now(),
            stale_drafts: Vec::new(),
            pending_restore: HashMap::new(),
        };
        app.apply_theme(&cc.egui_ctx);

        let startup =
            initial_vault.or_else(|| app.session.last_vault.clone().filter(|p| p.is_dir()));
        if let Some(path) = startup {
            app.open_vault(&path, &cc.egui_ctx);
        }
        if !app.config_errors.is_empty() {
            app.notice = Some(Notice::error(
                "Hay errores en la configuración (ver Configuración, Ctrl+,)",
            ));
        }
        app
    }
}

impl eframe::App for RustNotesApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let events: Vec<_> = self.tasks.poll().collect();
        for event in events {
            self.handle_event(event, ctx);
        }
        self.images.begin_frame();

        // Vista previa visible y desfasada: analizar en segundo plano.
        if let Some(doc) = self.workspace.active_mut()
            && doc.mode == ViewMode::Preview
            && let Some((version, text)) = doc.begin_preview()
        {
            self.tasks.parse_markdown(doc.id, version, text);
        }
        // Panel derecho visible: análisis de conocimiento al día.
        if self.session.show_right_panel
            && let Some(doc) = self.workspace.active_mut()
            && let Some((version, text)) = doc.begin_analysis()
        {
            self.tasks.analyze_note(doc.id, version, text);
        }

        self.request_graph_layout();

        // Archivos soltados desde el sistema sobre la ventana: adjuntos.
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() && self.overlay.is_none() {
            self.apply(Action::ImportFiles(dropped), ctx);
        }
        if self.session.preferences.theme == "sistema"
            && ctx
                .system_theme()
                .is_some_and(|t| (t == egui::Theme::Dark) != self.palette.dark)
        {
            self.apply_theme(ctx);
        }
        self.write_drafts(ctx);

        // Cerrar la ventana con cambios sin guardar: guardar primero.
        if ctx.input(|i| i.viewport().close_requested())
            && !self.allow_close
            && self.workspace.has_unsaved()
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.request_transition(Transition::Quit, ctx);
        }

        self.run_autosave(ctx);

        match &self.notice {
            Some(n) if n.expired() => self.notice = None,
            // Repintar justo cuando caduque el aviso, sin bucles de repintado.
            Some(n) => ctx.request_repaint_after(Notice::TTL.saturating_sub(n.at.elapsed())),
            None => {}
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Con una ventana modal abierta, los atajos globales no se evalúan.
        let mut actions = if self.overlay.is_none() {
            let editor_active = self.editor_accepts_shortcuts(&ctx);
            self.keymap.collect(&ctx, editor_active)
        } else {
            Vec::new()
        };

        let window_width = ui.available_width();
        let left_fits = window_width >= LEFT_PANEL_MIN_WINDOW;
        let right_fits = window_width >= RIGHT_PANEL_MIN_WINDOW;
        let mut show_left = self.session.show_left_panel && left_fits;
        let mut show_right = self.session.show_right_panel && right_fits;
        let panels = PanelVisibility {
            left: show_left,
            right: show_right,
        };

        {
            let view = view!(self, panels);
            let p = view.palette;
            let bar = Frame::new()
                .fill(p.bar_bg)
                .inner_margin(Margin::symmetric(8, 0));
            let side = Frame::new()
                .fill(p.panel_bg)
                .inner_margin(Margin::symmetric(4, 0));

            Panel::top("topbar")
                .resizable(false)
                .exact_size(40.0)
                .frame(bar)
                .show(ui, |ui| topbar::show(ui, &view, &mut actions));

            Panel::bottom("statusbar")
                .resizable(false)
                .exact_size(26.0)
                .frame(bar.inner_margin(Margin::symmetric(12, 0)))
                .show(ui, |ui| statusbar::show(ui, &view));

            Panel::left("sidebar")
                .resizable(true)
                .default_size(260.0)
                .size_range(180.0..=460.0)
                .frame(side)
                .show_collapsible(ui, &mut show_left, |ui| {
                    sidebar::show(ui, &view, &mut actions)
                });

            Panel::right("inspector")
                .resizable(true)
                .default_size(280.0)
                .size_range(220.0..=440.0)
                .frame(side.inner_margin(Margin::symmetric(12, 0)))
                .show_collapsible(ui, &mut show_right, |ui| {
                    inspector::show(ui, &view, &mut actions)
                });
        }

        {
            let workspace = &self.workspace;
            self.editor_views
                .retain(|id| workspace.docs().iter().any(|d| d.id == id));
            let mut center_view = CenterView {
                palette: &self.palette,
                keymap: &self.keymap,
                session: &self.session,
                vault: self.vault.as_ref(),
                workspace: &mut self.workspace,
                editor_views: &mut self.editor_views,
                images: &self.images,
                doc_options: DocOptions {
                    line_numbers: self.session.preferences.line_numbers,
                    active: true,
                },
            };
            CentralPanel::default()
                .frame(Frame::new().fill(self.palette.workspace_bg))
                .show(ui, |ui| center::show(ui, &mut center_view, &mut actions));
        }

        if let Some(overlay) = &mut self.overlay {
            let view = view!(self, panels);
            dialogs::show(&ctx, overlay, &view, &mut actions);
        }

        // El usuario puede cerrar/abrir un panel arrastrando su borde; solo se
        // guarda como preferencia cuando la ventana es lo bastante ancha.
        if left_fits {
            self.session.show_left_panel = show_left;
        }
        if right_fits {
            self.session.show_right_panel = show_right;
        }

        for action in actions {
            self.apply(action, &ctx);
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.remember_vault_session();
        eframe::set_value(storage, STORAGE_KEY, &self.session);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.discard_drafts();
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        self.palette.bar_bg.to_normalized_gamma_f32()
    }
}

impl RustNotesApp {
    /// Los atajos de edición (negrita, deshacer…) solo actúan cuando el
    /// editor del documento activo tiene el foco o nadie lo tiene.
    fn editor_accepts_shortcuts(&self, ctx: &egui::Context) -> bool {
        let Some(doc) = self.workspace.active() else {
            return false;
        };
        let editable = doc.kind == DocKind::Note
            && matches!(doc.load, LoadState::Ready)
            && doc.mode == ViewMode::Edit;
        editable && ctx.memory(|m| m.focused().is_none_or(|f| f == editor_id(doc.id)))
    }
}

impl RustNotesApp {
    /// Paleta según la preferencia: integrada, del sistema o un tema propio
    /// (si ya no existe, la oscura).
    fn apply_theme(&mut self, ctx: &egui::Context) {
        let name = self.session.preferences.theme.as_str();
        self.palette = match name {
            "claro" => Palette::light(),
            "sistema" if ctx.system_theme() == Some(egui::Theme::Light) => Palette::light(),
            _ => self
                .themes
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, p)| p.clone())
                .unwrap_or_else(Palette::dark),
        };
        theme::apply(ctx, &self.palette);
    }

    /// Cada [`DRAFT_INTERVAL`], copia en segundo plano los documentos con
    /// cambios nuevos y borra los borradores de los ya guardados o cerrados.
    fn write_drafts(&mut self, ctx: &egui::Context) {
        let Some(recovery) = &self.recovery else {
            return;
        };
        let elapsed = self.last_draft.elapsed();
        if elapsed < DRAFT_INTERVAL {
            if self.workspace.has_unsaved() {
                ctx.request_repaint_after(DRAFT_INTERVAL - elapsed);
            }
            return;
        }
        self.last_draft = Instant::now();
        let mut writes = Vec::new();
        let mut removes = Vec::new();
        let docs = self.workspace.docs();
        for doc in docs
            .iter()
            .filter(|d| d.kind == DocKind::Note && d.is_ready())
        {
            let drafted = self.drafted.get(&doc.id);
            if doc.is_dirty() {
                if drafted.is_none_or(|(p, rev)| *rev != doc.revision() || *p != doc.path) {
                    if let Some((old, _)) = drafted.filter(|(p, _)| *p != doc.path) {
                        removes.push(old.clone());
                    }
                    writes.push((doc.path.clone(), doc.editor().rope()));
                    self.drafted
                        .insert(doc.id, (doc.path.clone(), doc.revision()));
                }
            } else if let Some((path, _)) = self.drafted.remove(&doc.id) {
                removes.push(path);
            }
        }
        self.drafted.retain(|id, (path, _)| {
            let open = docs.iter().any(|d| d.id == *id);
            if !open {
                removes.push(path.clone());
            }
            open
        });
        if !writes.is_empty() || !removes.is_empty() {
            recovery.sync_in_background(writes, removes);
        }
    }

    /// Cierre ordenado del vault: los borradores sobran, salvo los de una
    /// sesión anterior que el usuario aún no ha decidido.
    fn discard_drafts(&mut self) {
        if let Some(recovery) = &self.recovery {
            if self.stale_drafts.is_empty() {
                recovery.clear();
            } else {
                for (path, _) in self.drafted.values() {
                    recovery.remove(path);
                }
            }
        }
        self.drafted.clear();
        self.pending_restore.clear();
    }
}

/// Instante actual; separado para leer mejor los manejadores.
fn now() -> Instant {
    Instant::now()
}

/// Acción reexportada para los manejadores.
type A = Action;

impl RustNotesApp {
    /// Grafo visible: pide un layout nuevo si cambió el índice, el filtro o
    /// (en el grafo local) la nota activa.
    fn request_graph_layout(&mut self) {
        let Some(state) = &mut self.vault else { return };
        let view = &mut state.graph_view;
        let Some(graph) = state.graph.clone().filter(|_| view.open) else {
            return;
        };
        let key = GraphRequestKey {
            graph: Arc::as_ptr(&graph) as usize,
            filter: view.filter.clone(),
            active: view
                .filter
                .local
                .and_then(|_| self.workspace.active_path().cloned()),
        };
        if view.requested.as_ref() == Some(&key) {
            return;
        }
        if self.layouter.is_none() {
            match self.tasks.start_graph_layout() {
                Ok(l) => self.layouter = Some(l),
                Err(err) => {
                    self.notice = Some(Notice::error(format!(
                        "No se pudo calcular el grafo: {err}"
                    )));
                    view.open = false;
                    return;
                }
            }
        }
        if let Some(layouter) = &self.layouter {
            layouter.send(LayoutRequest::Build {
                graph,
                filter: key.filter.clone(),
                active: key.active.clone(),
            });
        }
        view.requested = Some(key);
    }
}
