//! Aplicación de acciones de la UI y de eventos de los servicios.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{self, ViewportCommand};

use super::{A, RustNotesApp, now};
use crate::core::analysis::LinkKind;
use crate::core::links::{self, Resolution};
use crate::core::text::{TextEdit, to_char_ranges};
use crate::core::{
    EntryKind, StoreError, Vault, VaultPath,
    vault::{is_image_name, is_note_name},
};
use crate::core::{frontmatter, tags};
use crate::editor::{EditorCommand, Selection};
use crate::services::{
    FileEntry, FileOp, FileOpOutcome, FsChangeKind, IndexRequest, LayoutRequest, LinkPlan,
    OpenNote, RecoveryDir, ServiceEvent,
};
use crate::session::{Bookmarks, SidebarTab, TabsSession};
use crate::state::{
    IndexStatus, Notice, Overlay, OverlayKind, PaletteState, ScanStatus, SettingsState, Transition,
    VaultState,
};
use crate::workspace::{
    DiskOutcome, DiskState, DocId, DocKind, Document, SaveFailure, ViewMode, is_within,
};

impl RustNotesApp {
    // ================================================================ acciones

    pub(super) fn apply(&mut self, action: A, ctx: &egui::Context) {
        tracing::debug!(?action, "acción");
        let active_before = self.workspace.active_id();
        match action {
            A::OpenVaultDialog => {
                if let Some(path) = self.pick_folder() {
                    self.request_transition(Transition::OpenVault(path), ctx);
                }
            }
            A::OpenVault(path) => self.request_transition(Transition::OpenVault(path), ctx),
            A::OpenVaultPathDialog => {
                let start = self
                    .session
                    .last_vault
                    .as_deref()
                    .and_then(Path::parent)
                    .map(|p| format!("{}/", p.display()))
                    .unwrap_or_default();
                self.overlay = Some(Overlay::new(OverlayKind::OpenPath(start)));
            }
            A::CreateOrOpenVault(path) => {
                let path = match path.strip_prefix("~") {
                    Ok(rest) => std::env::home_dir().map_or(path.clone(), |h| h.join(rest)),
                    Err(_) => path,
                };
                if !path.is_absolute() {
                    self.notice = Some(Notice::error(
                        "Escribe una ruta absoluta (o que empiece por ~)",
                    ));
                } else if let Err(err) = std::fs::create_dir_all(&path) {
                    self.notice = Some(Notice::error(format!(
                        "No se pudo crear «{}»: {err}",
                        path.display()
                    )));
                } else {
                    self.request_transition(Transition::OpenVault(path), ctx);
                }
            }
            A::CloseVault => self.request_transition(Transition::CloseVault, ctx),
            A::RescanVault => self.rescan(),
            A::ForgetRecentVault(path) => self.session.forget_vault(&path),

            A::ToggleFolder(path) => {
                if let Some(state) = &mut self.vault
                    && !state.expanded.remove(&path)
                {
                    state.expanded.insert(path);
                }
            }
            A::ExpandAll => {
                if let Some(state) = &mut self.vault
                    && let Some(tree) = &state.tree
                {
                    state.expanded = tree.folder_paths().into_iter().collect();
                }
            }
            A::CollapseAll => {
                if let Some(state) = &mut self.vault {
                    state.expanded.clear();
                }
            }

            A::NewNote { parent, name } => {
                let parent = parent.unwrap_or_else(|| self.default_parent());
                self.file_op(FileOp::CreateNote { parent, name });
            }
            A::NewFolderDialog(parent) => {
                if self.vault.is_some() {
                    let parent = parent.unwrap_or_else(|| self.default_parent());
                    self.overlay = Some(Overlay::new(OverlayKind::NewFolder {
                        parent,
                        name: "Nueva carpeta".to_owned(),
                    }));
                }
            }
            A::CreateFolder { parent, name } => self.file_op(FileOp::CreateFolder { parent, name }),
            A::RenameDialog(path) => {
                if let Some(path) = self.target(path) {
                    let name = if is_note_name(path.file_name()) {
                        path.file_stem().to_owned()
                    } else {
                        path.file_name().to_owned()
                    };
                    self.overlay = Some(Overlay::new(OverlayKind::Rename { path, name }));
                }
            }
            A::Rename { path, new_name } => {
                if self.ready_to_relocate(&path) {
                    self.relocate(FileOp::Rename { path, new_name });
                }
            }
            A::MoveDialog(path) => {
                if let Some(path) = self.target(path) {
                    self.overlay = Some(Overlay::new(OverlayKind::Move {
                        path,
                        filter: String::new(),
                    }));
                }
            }
            A::Move { path, to_folder } => {
                if self.ready_to_relocate(&path) {
                    self.relocate(FileOp::Move { path, to_folder });
                }
            }
            A::DeleteDialog(path) => {
                if let Some(path) = self.target(path) {
                    let is_folder = self
                        .vault
                        .as_ref()
                        .and_then(|v| v.tree.as_ref())
                        .and_then(|t| t.find(&path))
                        .is_some_and(|n| n.is_folder());
                    let unsaved = self
                        .workspace
                        .docs()
                        .iter()
                        .filter(|d| is_within(&d.path, &path) && d.is_dirty())
                        .count();
                    self.overlay = Some(Overlay::new(OverlayKind::ConfirmDelete {
                        path,
                        is_folder,
                        unsaved,
                    }));
                }
            }
            A::Delete(path) => {
                for doc in self.workspace.close_within(&path) {
                    self.pending_close.remove(&doc.id);
                }
                self.file_op(FileOp::Delete { path });
            }

            A::Open(path) => self.open_path(path, true),
            A::Save => {
                if let Some(id) = self.workspace.active_id() {
                    self.start_save(id);
                }
            }
            A::SaveAll => self.save_all(),
            A::CloseTab(id) => {
                if let Some(id) = id.or(self.workspace.active_id()) {
                    self.request_close_tab(id);
                }
            }
            A::ForceCloseTab(id) => {
                self.pending_close.remove(&id);
                self.workspace.close(id);
            }
            A::ActivateTab(id) => {
                self.workspace.activate(id);
                self.close_graph();
            }
            A::NextTab => self.workspace.cycle(1),
            A::PrevTab => self.workspace.cycle(-1),
            A::GoBack => {
                let current = self.workspace.active_path().cloned();
                if let Some(path) = self.workspace.history.go_back(current.as_ref()) {
                    self.open_path(path, false);
                }
            }
            A::GoForward => {
                let current = self.workspace.active_path().cloned();
                if let Some(path) = self.workspace.history.go_forward(current.as_ref()) {
                    self.open_path(path, false);
                }
            }
            A::ReloadFromDisk(id) => {
                if let (Some(state), Some(doc)) = (&self.vault, self.workspace.get(id)) {
                    self.tasks
                        .load_note(state.store.clone(), id, doc.path.clone());
                }
            }
            A::KeepMine(id) => {
                if let Some(doc) = self.workspace.get_mut(id) {
                    doc.keep_mine();
                }
                self.start_save(id);
            }

            A::OpenCommandPalette => {
                self.overlay = Some(Overlay::new(OverlayKind::Palette(PaletteState::default())));
            }
            A::CloseOverlay => self.overlay = None,
            A::ShowBackups => {
                let Some(state) = &self.vault else { return };
                let Some(doc) = self.workspace.active().filter(|d| d.kind == DocKind::Note) else {
                    self.notice = Some(Notice::info("Abre una nota para ver sus copias"));
                    return;
                };
                // shortcut: listar es un read_dir de ≤ 10 entradas en el hilo de UI;
                // pasar a un trabajo de fondo si el límite de copias crece.
                self.overlay = Some(Overlay::new(OverlayKind::Backups {
                    doc: doc.id,
                    title: doc.title().to_owned(),
                    entries: state.store.backups(&doc.path),
                    enabled: self.session.preferences.backups,
                }));
            }
            A::RestoreBackup { doc, stamp } => {
                self.overlay = None;
                if let (Some(state), Some(d)) = (&self.vault, self.workspace.get(doc)) {
                    self.tasks
                        .read_backup(state.store.clone(), doc, d.path.clone(), stamp);
                }
            }
            A::InsertAttachments => {
                if self.vault.is_some() {
                    let picked = rfd::FileDialog::new()
                        .set_title("Insertar imágenes o adjuntos")
                        .pick_files()
                        .unwrap_or_default();
                    self.import_files(picked);
                }
            }
            A::ImportFiles(paths) => self.import_files(paths),
            A::OpenSettings => {
                self.overlay = Some(Overlay::new(OverlayKind::Settings(SettingsState {
                    prefs: self.session.preferences.clone(),
                    themes: self.themes.iter().map(|(n, _)| n.clone()).collect(),
                    errors: self.config_errors.clone(),
                    keys_path: super::config::keys_path(),
                    themes_dir: super::config::themes_dir(),
                })));
            }
            A::SetPreferences(prefs) => {
                let theme_changed = prefs.theme != self.session.preferences.theme;
                self.session.preferences = prefs;
                if theme_changed {
                    self.apply_theme(ctx);
                }
            }
            A::Recover(restore) => {
                self.overlay = None;
                let drafts = std::mem::take(&mut self.stale_drafts);
                if !restore {
                    if let Some(recovery) = &self.recovery {
                        for (path, _) in &drafts {
                            recovery.remove(path);
                        }
                    }
                    return;
                }
                for (path, text) in drafts {
                    self.open_path(path.clone(), true);
                    let Some(id) = self
                        .workspace
                        .docs()
                        .iter()
                        .find(|d| d.path == path)
                        .map(|d| d.id)
                    else {
                        continue;
                    };
                    self.pending_restore.insert(id, text);
                    self.restore_draft(id, "recuperado sin guardar");
                }
            }
            A::ToggleLeftPanel => self.session.show_left_panel = !self.session.show_left_panel,
            A::ToggleSplit => {
                self.close_graph();
                if !self.workspace.toggle_split() {
                    self.notice = Some(Notice::info("Abre al menos dos notas para dividir"));
                }
            }
            A::ToggleRightPanel => self.session.show_right_panel = !self.session.show_right_panel,
            A::ToggleAutosave => {
                let prefs = &mut self.session.preferences;
                prefs.autosave = !prefs.autosave;
                self.notice = Some(Notice::info(if prefs.autosave {
                    "Autoguardado activado"
                } else {
                    "Autoguardado desactivado: guarda con Ctrl+S"
                }));
            }
            A::DiscardAndContinue => {
                if let Some(transition) = self.blocked_transition.take() {
                    self.workspace.close_all();
                    self.pending_close.clear();
                    self.finish_transition(transition, ctx);
                }
            }
            A::Quit => self.request_transition(Transition::Quit, ctx),

            A::Edit(command) => {
                if let Some(doc) = self.editable_active() {
                    doc.editor_mut().apply(command, now());
                    self.editor_views.request_focus();
                }
            }
            A::ToggleTaskInPreview { doc, line, version } => {
                // Solo si el texto no cambió desde que se pintó la casilla.
                if let Some(doc) = self.workspace.get_mut(doc)
                    && doc.revision() == version
                {
                    doc.editor_mut()
                        .apply(EditorCommand::ToggleTaskAt(line), now());
                }
            }
            A::OpenFind { replace } => {
                if let Some(doc) = self.editable_doc_for_mode() {
                    let selected = doc.editor().selected_text();
                    let find = &mut doc.editor_mut().find;
                    if !selected.is_empty() && !selected.contains('\n') {
                        find.query = selected;
                    }
                    find.open = true;
                    find.show_replace |= replace;
                    find.focus_request = true;
                }
            }
            A::CloseFind => {
                if let Some(doc) = self.workspace.active_mut() {
                    doc.editor_mut().find.open = false;
                }
                self.editor_views.request_focus();
            }
            A::ToggleViewMode => {
                if let Some(doc) = self.workspace.active_mut()
                    && doc.kind == DocKind::Note
                {
                    doc.mode = match doc.mode {
                        ViewMode::Edit => ViewMode::Preview,
                        ViewMode::Preview => ViewMode::Edit,
                    };
                    if doc.mode == ViewMode::Edit {
                        self.editor_views.request_focus();
                    }
                }
            }
            A::ToggleLineNumbers => {
                let prefs = &mut self.session.preferences;
                prefs.line_numbers = !prefs.line_numbers;
            }
            A::OpenLink { from, target, wiki } => self.open_link(from, &target, wiki, ctx),
            A::LoadImage(path) => {
                if let Some(state) = &self.vault
                    && self.images.start_loading(path.clone())
                {
                    self.tasks.decode_image(state.store.clone(), path);
                }
            }

            A::OpenAt { path, line } => {
                self.open_path(path.clone(), true);
                if let Some(id) = self.workspace.find(&path).map(|d| d.id) {
                    self.reveal_line(id, line);
                }
            }
            A::GoToHeading { doc, line } => self.reveal_line(doc, line),
            A::SetProperty {
                doc,
                old_key,
                key,
                value,
            } => self.edit_properties(doc, |text| {
                frontmatter::set_property(text, old_key.as_deref(), &key, &value)
                    .map_err(|e| e.to_string())
            }),
            A::RemoveProperty { doc, key } => self.edit_properties(doc, |text| {
                frontmatter::remove_property(text, &key)
                    .ok_or_else(|| format!("La propiedad «{key}» ya no existe"))
            }),
            A::SetSidebarTab(tab) => {
                self.session.sidebar_tab = tab;
                self.session.show_left_panel = true;
            }
            A::FilterByTag(tag) => {
                if let Some(state) = &mut self.vault {
                    state.tag_filter = tag.map(|t| tags::tag_key(&t));
                    self.session.sidebar_tab = SidebarTab::Tags;
                    self.session.show_left_panel = true;
                }
            }
            A::ShowSearch => {
                if let Some(state) = &mut self.vault {
                    state.search.focus += 1;
                    self.session.sidebar_tab = SidebarTab::Search;
                    self.session.show_left_panel = true;
                }
            }
            A::Search(text) => {
                if let Some(state) = &mut self.vault {
                    let search = &mut state.search;
                    search.text = text.clone();
                    search.sent += 1;
                    match &self.indexer {
                        Some(indexer) => {
                            search.pending = true;
                            indexer.search(search.sent, text);
                        }
                        None => search.failure = Some("La búsqueda no está disponible".into()),
                    }
                }
            }
            A::RebuildIndex => {
                if let Some(indexer) = &self.indexer {
                    indexer.send(IndexRequest::Rebuild);
                    if let Some(state) = &mut self.vault {
                        state.index = IndexStatus::Starting;
                    }
                    self.notice = Some(Notice::info("Reconstruyendo los índices…"));
                }
            }
            A::ToggleGraph => {
                if let Some(state) = &mut self.vault {
                    state.graph_view.open = !state.graph_view.open;
                }
            }
            A::SetGraphFilter(filter) => {
                if let Some(state) = &mut self.vault {
                    state.graph_view.filter = filter;
                }
            }
            A::PinGraphNode {
                generation,
                node,
                at,
            } => {
                if let Some(layouter) = &self.layouter {
                    layouter.send(LayoutRequest::Pin {
                        generation,
                        node,
                        at,
                    });
                }
            }
            A::ToggleFavorite(path) => {
                if let Some(path) = self.target(path)
                    && let Some(bookmarks) = self.bookmarks_mut()
                {
                    let name = path.file_stem().to_owned();
                    self.notice = Some(Notice::info(if bookmarks.toggle_favorite(&path) {
                        format!("«{name}» añadida a favoritos")
                    } else {
                        format!("«{name}» quitada de favoritos")
                    }));
                }
            }
        }
        if self.workspace.active_id() != active_before {
            self.editor_views.request_focus();
        }
        self.sync_selection();
    }

    /// Documento activo si es una nota cargada en modo edición.
    fn editable_active(&mut self) -> Option<&mut Document> {
        self.workspace
            .active_mut()
            .filter(|d| d.kind == DocKind::Note && d.is_ready() && d.mode == ViewMode::Edit)
    }

    /// Como [`Self::editable_active`], pero pasa a modo edición si hace falta.
    fn editable_doc_for_mode(&mut self) -> Option<&mut Document> {
        let doc = self
            .workspace
            .active_mut()
            .filter(|d| d.kind == DocKind::Note && d.is_ready())?;
        doc.mode = ViewMode::Edit;
        Some(doc)
    }

    /// Sigue un enlace pulsado en la vista previa. Si apunta a una nota que
    /// no existe, la crea (como en Obsidian) y la abre.
    fn open_link(&mut self, from: DocId, target: &str, wiki: bool, ctx: &egui::Context) {
        if !wiki && links::is_external(target) {
            ctx.open_url(egui::OpenUrl::new_tab(target));
            return;
        }
        let Some(from) = self.workspace.get(from).map(|d| d.path.clone()) else {
            return;
        };
        let Some(state) = &self.vault else { return };
        let (kind, name) = if wiki {
            let (name, _heading) = links::split_wikilink(target);
            if name.is_empty() {
                // `[[#Sección]]`: enlace a la propia nota.
                return;
            }
            (LinkKind::Wiki, name)
        } else {
            (LinkKind::Markdown, target)
        };
        match state.resolver.resolve(&from, kind, name) {
            Resolution::Unique(path) => self.open_path(path, true),
            Resolution::Ambiguous(paths) => {
                self.notice = Some(Notice::info(format!(
                    "«{name}» es ambiguo ({} notas): se abre {}",
                    paths.len(),
                    paths[0]
                )));
                self.open_path(paths[0].clone(), true);
            }
            Resolution::Missing => match missing_note_path(&from, kind, name) {
                Some(path) => {
                    self.notice = Some(Notice::info(format!("Nota «{}» creada", path.file_stem())));
                    self.file_op(FileOp::CreateNoteAt(path));
                }
                None => {
                    self.notice = Some(Notice::error(format!(
                        "No se encontró «{target}» en el vault"
                    )));
                }
            },
        }
    }

    /// Lleva el documento a una línea: en edición coloca el cursor; en la
    /// vista previa se desplaza al encabezado de primer nivel más cercano.
    /// Si aún se está cargando, se hace al terminar.
    fn reveal_line(&mut self, id: DocId, line: usize) {
        let Some(doc) = self.workspace.get_mut(id) else {
            return;
        };
        if doc.kind != DocKind::Note {
            return;
        }
        if !doc.is_ready() {
            self.pending_reveal = Some((id, line));
            return;
        }
        match doc.mode {
            ViewMode::Edit => {
                let buffer = doc.editor().buffer();
                let pos = buffer.line_to_char(line.min(buffer.len_lines().saturating_sub(1)));
                doc.editor_mut()
                    .apply(EditorCommand::Select(Selection::caret(pos)), now());
                self.editor_views.request_focus();
            }
            ViewMode::Preview => {
                let ordinal = doc.analysis().map_or(0, |(_, a)| {
                    a.headings
                        .iter()
                        .filter(|h| h.top_level && h.line <= line)
                        .count()
                });
                self.editor_views
                    .reveal_in_preview(id, ordinal.checked_sub(1));
            }
        }
    }

    /// Modifica el frontmatter del documento como una edición más (se puede
    /// deshacer y la guarda el autoguardado).
    fn edit_properties(&mut self, id: DocId, edit: impl FnOnce(&str) -> Result<TextEdit, String>) {
        let Some(doc) = self.workspace.get_mut(id).filter(|d| d.is_editable()) else {
            return;
        };
        let text = doc.text();
        match edit(&text) {
            Ok(edit) => {
                let edits = to_char_ranges(&text, std::slice::from_ref(&edit));
                doc.editor_mut()
                    .apply(EditorCommand::ReplaceRanges(edits), now());
            }
            Err(err) => self.notice = Some(Notice::error(err)),
        }
    }

    fn bookmarks_mut(&mut self) -> Option<&mut Bookmarks> {
        let root = self.vault.as_ref()?.vault.root().to_path_buf();
        Some(self.session.bookmarks.entry(root).or_default())
    }

    /// Renombra o mueve actualizando los enlaces (si el índice está listo).
    fn relocate(&mut self, op: FileOp) {
        let Some(state) = &self.vault else {
            self.notice = Some(Notice::info("Abre un vault primero"));
            return;
        };
        let Some(graph) = state.graph.clone() else {
            self.notice = Some(Notice::info(
                "El índice aún no está listo: los enlaces no se actualizarán",
            ));
            self.file_op(op);
            return;
        };
        let open = self
            .workspace
            .docs()
            .iter()
            .filter(|d| d.is_editable())
            .map(|d| OpenNote {
                doc: d.id,
                path: d.path.clone(),
                version: d.revision(),
                text: d.editor().rope(),
            })
            .collect();
        self.tasks
            .relocate(state.store.clone(), op, LinkPlan { graph, open });
    }

    /// Ruta explícita o, si no, la del documento activo.
    fn target(&mut self, path: Option<VaultPath>) -> Option<VaultPath> {
        let path = path.or_else(|| self.workspace.active_path().cloned());
        if path.is_none() {
            self.notice = Some(Notice::info("No hay ninguna nota activa"));
        }
        path
    }

    /// Carpeta por defecto para crear: la de la nota activa o la raíz.
    fn default_parent(&self) -> VaultPath {
        self.workspace
            .active_path()
            .and_then(VaultPath::parent)
            .unwrap_or_else(VaultPath::root)
    }

    /// Un guardado en curso escribiría en la ruta antigua: se espera.
    fn ready_to_relocate(&mut self, path: &VaultPath) -> bool {
        let busy = self
            .workspace
            .docs()
            .iter()
            .any(|d| is_within(&d.path, path) && d.is_saving());
        if busy {
            self.notice = Some(Notice::error(
                "Hay un guardado en curso; inténtalo de nuevo en un momento",
            ));
        }
        !busy
    }

    /// La selección del explorador sigue a la pestaña activa.
    fn sync_selection(&mut self) {
        let Some(state) = &mut self.vault else { return };
        let active = self.workspace.active_path();
        if state.selected.as_ref() != active {
            match active {
                Some(path) => state.select(path.clone()),
                None => state.selected = None,
            }
        }
    }

    /// Diálogo nativo de selección de carpeta.
    ///
    /// Se invoca de forma síncrona en el hilo principal a propósito: es modal y
    /// en macOS los diálogos nativos *deben* ejecutarse en el hilo principal.
    fn pick_folder(&self) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new().set_title("Abrir carpeta como vault");
        if let Some(parent) = self.session.last_vault.as_deref().and_then(Path::parent) {
            dialog = dialog.set_directory(parent);
        }
        dialog.pick_folder()
    }

    /// Copia archivos externos al vault: junto a la nota activa (y enlazados
    /// en ella, en el cursor) o, sin nota, en la carpeta actual.
    fn import_files(&mut self, sources: Vec<PathBuf>) {
        if sources.is_empty() {
            return;
        }
        let target = self
            .workspace
            .active()
            .filter(|d| d.kind == DocKind::Note && d.is_ready());
        let op = match target {
            Some(doc) => FileOp::Import {
                sources,
                folder: doc.path.parent().unwrap_or_else(VaultPath::root),
                into: Some(doc.id),
            },
            None => FileOp::Import {
                sources,
                folder: self.default_parent(),
                into: None,
            },
        };
        self.file_op(op);
    }

    fn file_op(&mut self, op: FileOp) {
        match &self.vault {
            Some(state) => self.tasks.file_op(state.store.clone(), op),
            None => self.notice = Some(Notice::info("Abre un vault primero")),
        }
    }

    // ================================================================ documentos

    /// Abre una entrada del vault. Las carpetas se expanden en el explorador.
    fn close_graph(&mut self) {
        if let Some(state) = &mut self.vault {
            state.graph_view.open = false;
        }
    }

    fn open_path(&mut self, path: VaultPath, record_history: bool) {
        let Some(state) = &mut self.vault else { return };
        state.graph_view.open = false;
        let kind = state
            .tree
            .as_ref()
            .and_then(|t| t.find(&path))
            .map(|n| n.kind);
        let kind = match kind {
            Some(EntryKind::Folder) => {
                state.expanded.extend(path.ancestors());
                state.expanded.insert(path);
                return;
            }
            Some(EntryKind::Note) => DocKind::Note,
            Some(EntryKind::Attachment) => DocKind::Attachment,
            // Aún no está en el árbol (recién creada): decidir por extensión.
            None if is_note_name(path.file_name()) => DocKind::Note,
            None => DocKind::Attachment,
        };
        let opened = if record_history {
            self.workspace.open(path.clone(), kind)
        } else {
            self.workspace.open_without_history(path.clone(), kind)
        };
        if opened.created && kind == DocKind::Note {
            self.tasks
                .load_note(state.store.clone(), opened.id, path.clone());
        }
        if let Some(bookmarks) = self.bookmarks_mut() {
            bookmarks.visit(&path);
        }
        // También si ya estaba abierta: abrir una nota es para escribir en ella.
        self.editor_views.request_focus();
    }

    fn start_save(&mut self, id: DocId) {
        let Some(state) = &self.vault else { return };
        let Some(doc) = self.workspace.get_mut(id) else {
            return;
        };
        if let Some(request) = doc.begin_save() {
            let backup = self.session.preferences.backups;
            self.tasks
                .save_note(state.store.clone(), id, doc.path.clone(), request, backup);
        }
    }

    fn save_all(&mut self) {
        let ids: Vec<_> = self.workspace.docs().iter().map(|d| d.id).collect();
        for id in ids {
            self.start_save(id);
        }
    }

    /// Cerrar una pestaña con cambios: se guarda y se cierra al terminar. Si
    /// no se puede guardar (conflicto, error), se pregunta.
    fn request_close_tab(&mut self, id: DocId) {
        let Some(doc) = self.workspace.get(id) else {
            return;
        };
        if !doc.is_dirty() && !doc.is_saving() {
            self.workspace.close(id);
            return;
        }
        self.pending_close.insert(id);
        self.start_save(id);
        self.confirm_close_if_stuck(id);
    }

    fn confirm_close_if_stuck(&mut self, id: DocId) {
        let Some(doc) = self.workspace.get(id) else {
            return;
        };
        if doc.is_dirty() && !doc.is_saving() {
            self.pending_close.remove(&id);
            self.overlay = Some(Overlay::new(OverlayKind::ConfirmCloseTab {
                doc: id,
                title: doc.title().to_owned(),
                reason: unsaved_reason(doc),
            }));
        }
    }

    pub(super) fn run_autosave(&mut self, ctx: &egui::Context) {
        let prefs = &self.session.preferences;
        if !prefs.autosave || self.vault.is_none() {
            return;
        }
        let delay = prefs.autosave_delay();
        let now = now();
        let due: Vec<_> = self
            .workspace
            .docs()
            .iter()
            .filter(|d| d.needs_autosave(now, delay))
            .map(|d| d.id)
            .collect();
        for id in due {
            self.start_save(id);
        }
        // Despertar cuando venza el próximo autoguardado.
        if let Some(next) = self
            .workspace
            .docs()
            .iter()
            .filter(|d| d.save_error().is_none() && d.disk == DiskState::InSync)
            .filter_map(|d| d.autosave_due_in(now, delay))
            .min()
        {
            ctx.request_repaint_after(next.max(Duration::from_millis(50)));
        }
    }

    // ================================================================ transiciones

    /// Salir o cambiar de vault exige guardar antes. Se lanzan los guardados y
    /// la transición continúa cuando terminan ([`Self::advance_transition`]).
    pub(super) fn request_transition(&mut self, transition: Transition, ctx: &egui::Context) {
        if !self.workspace.has_unsaved() {
            self.finish_transition(transition, ctx);
            return;
        }
        self.save_all();
        self.pending_transition = Some(transition);
        self.advance_transition(ctx);
    }

    fn advance_transition(&mut self, ctx: &egui::Context) {
        let Some(transition) = self.pending_transition.clone() else {
            return;
        };
        if !self.workspace.has_unsaved() {
            self.pending_transition = None;
            self.finish_transition(transition, ctx);
        } else if !self.workspace.docs().iter().any(Document::is_saving) {
            // Quedan cambios que no se pudieron guardar: preguntar.
            self.pending_transition = None;
            let problems = self
                .workspace
                .docs()
                .iter()
                .filter(|d| d.is_dirty())
                .map(|d| format!("{} — {}", d.title(), unsaved_reason(d)))
                .collect();
            self.blocked_transition = Some(transition.clone());
            self.overlay = Some(Overlay::new(OverlayKind::UnsavedChanges {
                transition,
                problems,
            }));
        }
    }

    fn finish_transition(&mut self, transition: Transition, ctx: &egui::Context) {
        match transition {
            Transition::Quit => {
                self.allow_close = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            Transition::CloseVault => self.close_vault(ctx),
            Transition::OpenVault(path) => self.open_vault(&path, ctx),
        }
    }

    // ================================================================ vault

    pub(super) fn open_vault(&mut self, path: &Path, ctx: &egui::Context) {
        let vault = match Vault::open(path) {
            Ok(v) => v,
            Err(err) => {
                tracing::warn!(%err, "no se pudo abrir el vault");
                self.notice = Some(Notice::error(err.to_string()));
                return;
            }
        };
        self.close_vault(ctx);
        let root = vault.root().to_path_buf();
        let expanded = self
            .session
            .expanded
            .get(&root)
            .cloned()
            .unwrap_or_default();
        self.session.remember_vault(&root);
        ctx.send_viewport_cmd(ViewportCommand::Title(format!(
            "{} — Rust Notes",
            vault.name()
        )));
        self.notice = Some(Notice::info(format!("Vault «{}» abierto", vault.name())));
        self.watcher = match self.tasks.watch(root.clone()) {
            Ok(w) => Some(w),
            Err(err) => {
                tracing::warn!(%err, "sin observación de cambios");
                self.notice = Some(Notice::error(format!(
                    "No se detectarán cambios externos automáticamente: {err}"
                )));
                None
            }
        };
        let state = VaultState::new(vault, expanded);
        self.indexer = match self.tasks.start_indexer(state.store.clone()) {
            Ok(indexer) => Some(indexer),
            Err(err) => {
                tracing::error!(%err, "no se pudo iniciar el indexador");
                self.notice = Some(Notice::error(format!(
                    "Sin índice de enlaces y etiquetas: {err}"
                )));
                None
            }
        };
        self.vault = Some(state);
        self.rescan();
        self.restore_tabs(&root);

        self.recovery = super::config::dir().map(|d| RecoveryDir::new(&d, &root));
        self.stale_drafts = self
            .recovery
            .as_ref()
            .map(RecoveryDir::list)
            .unwrap_or_default();
        if !self.stale_drafts.is_empty() {
            let paths = self.stale_drafts.iter().map(|(p, _)| p.clone()).collect();
            self.overlay = Some(Overlay::new(OverlayKind::Recovery(paths)));
        }
    }

    /// Sustituye el texto de un documento ya cargado por su borrador
    /// recuperado; queda con cambios sin guardar (se puede deshacer).
    fn restore_draft(&mut self, id: DocId, what: &str) {
        let Some(doc) = self.workspace.get_mut(id).filter(|d| d.is_ready()) else {
            return;
        };
        let Some(text) = self.pending_restore.remove(&id) else {
            return;
        };
        // El borrador antiguo se borra (o reescribe) en el próximo ciclo.
        self.drafted.insert(id, (doc.path.clone(), u64::MAX));
        if doc.text() != text {
            let len = doc.editor().buffer().len_chars();
            doc.editor_mut()
                .apply(EditorCommand::ReplaceRanges(vec![(0..len, text)]), now());
        }
        self.notice = Some(Notice::info(format!("«{}» {what}", doc.title())));
    }

    fn close_vault(&mut self, ctx: &egui::Context) {
        self.remember_vault_session();
        self.discard_drafts();
        self.recovery = None;
        self.stale_drafts.clear();
        if self.vault.take().is_some() {
            ctx.send_viewport_cmd(ViewportCommand::Title("Rust Notes".to_owned()));
        }
        self.watcher = None;
        self.indexer = None;
        self.layouter = None;
        self.pending_reveal = None;
        self.workspace.close_all();
        self.workspace.history = Default::default();
        self.pending_close.clear();
        self.images.clear();
    }

    fn rescan(&mut self) {
        let Some(state) = &mut self.vault else { return };
        let generation = self.tasks.scan_vault(state.vault.root().to_path_buf());
        state.scan = ScanStatus::Scanning {
            generation,
            started: std::time::Instant::now(),
        };
    }

    /// Guarda en la sesión las carpetas expandidas y las pestañas del vault.
    pub(super) fn remember_vault_session(&mut self) {
        let Some(state) = &self.vault else { return };
        let root = state.vault.root().to_path_buf();
        let mut expanded: Vec<_> = state.expanded.iter().cloned().collect();
        expanded.sort();
        self.session.expanded.insert(root.clone(), expanded);
        let tabs = TabsSession {
            open: self
                .workspace
                .docs()
                .iter()
                .map(|d| d.path.clone())
                .collect(),
            active: self.workspace.active_path().cloned(),
        };
        self.session.tabs.insert(root, tabs);
    }

    fn restore_tabs(&mut self, root: &Path) {
        let Some(tabs) = self.session.tabs.get(root).cloned() else {
            return;
        };
        for path in tabs.open {
            if path.to_fs(root).exists() {
                self.open_path(path, false);
            }
        }
        if let Some(active) = tabs.active
            && self.workspace.find(&active).is_some()
        {
            self.open_path(active, false);
        }
        self.sync_selection();
    }

    fn current_root(&self) -> Option<&Path> {
        self.vault.as_ref().map(|v| v.vault.root())
    }

    // ================================================================ eventos

    pub(super) fn handle_event(&mut self, event: ServiceEvent, ctx: &egui::Context) {
        match event {
            ServiceEvent::VaultScanned {
                generation,
                root,
                result,
                resolver,
                elapsed,
            } => {
                let Some(state) = &mut self.vault else { return };
                let current = matches!(
                    state.scan,
                    ScanStatus::Scanning { generation: g, .. } if g == generation
                );
                if !current || state.vault.root() != root {
                    tracing::debug!(generation, "resultado de escaneo obsoleto descartado");
                    return;
                }
                match result {
                    Ok(tree) => {
                        if let Some(indexer) = &self.indexer {
                            indexer.send(IndexRequest::Sync(FileEntry::from_tree(&tree)));
                        }
                        state.resolver = resolver;
                        state.tree = Some(tree);
                        state.scan = ScanStatus::Ready { elapsed };
                        state.prune_missing();
                    }
                    Err(err) => {
                        self.notice = Some(Notice::error(err.to_string()));
                        state.scan = ScanStatus::Failed(err.to_string());
                    }
                }
                self.sync_selection();
            }

            ServiceEvent::NoteLoaded { doc, result } => {
                let Some(d) = self.workspace.get_mut(doc) else {
                    return;
                };
                match result {
                    Ok(loaded) => {
                        let reloaded = d.is_ready();
                        d.finish_load(Ok(loaded));
                        if self.pending_restore.contains_key(&doc) {
                            self.restore_draft(doc, "recuperado sin guardar");
                            return;
                        }
                        if let Some((id, line)) = self.pending_reveal
                            && id == doc
                        {
                            self.pending_reveal = None;
                            self.reveal_line(id, line);
                            return;
                        }
                        if reloaded {
                            self.notice = Some(Notice::info(format!(
                                "«{}» recargado desde disco",
                                d.title()
                            )));
                        }
                    }
                    Err(err) if d.is_ready() => self.notice = Some(Notice::error(err.to_string())),
                    Err(err) => d.finish_load(Err(err.to_string())),
                }
            }

            ServiceEvent::NoteSaved {
                doc,
                revision,
                result,
            } => {
                let Some(d) = self.workspace.get_mut(doc) else {
                    return;
                };
                let result = result.map_err(|err| match err {
                    StoreError::Conflict(_) => SaveFailure::Conflict,
                    other => SaveFailure::Other(other.to_string()),
                });
                match &result {
                    Err(SaveFailure::Conflict) => {
                        self.notice = Some(Notice::error(format!(
                            "«{}» cambió fuera de la aplicación; no se ha sobrescrito",
                            d.title()
                        )));
                    }
                    Err(SaveFailure::Other(err)) => {
                        self.notice = Some(Notice::error(format!(
                            "No se pudo guardar «{}»: {err}",
                            d.title()
                        )));
                    }
                    Ok(_) => {
                        if let Some(indexer) = &self.indexer {
                            indexer.send(IndexRequest::Refresh(vec![d.path.clone()]));
                        }
                    }
                }
                d.finish_save(revision, result);
                if self.pending_close.contains(&doc) {
                    if !d.is_dirty() {
                        self.pending_close.remove(&doc);
                        self.workspace.close(doc);
                    } else {
                        // Se siguió escribiendo durante el guardado: otra vuelta.
                        self.start_save(doc);
                        self.confirm_close_if_stuck(doc);
                    }
                }
                self.advance_transition(ctx);
            }

            ServiceEvent::NotesChecked { results } => {
                for (id, result) in results {
                    let Some(doc) = self.workspace.get_mut(id) else {
                        continue;
                    };
                    let check = match result {
                        Ok(check) => check,
                        Err(err) => {
                            tracing::warn!(%err, "no se pudo comprobar la nota en disco");
                            continue;
                        }
                    };
                    let title = doc.title().to_owned();
                    self.notice = match doc.apply_disk_check(check) {
                        DiskOutcome::Nothing => continue,
                        DiskOutcome::Reloaded => Some(Notice::info(format!(
                            "«{title}» se actualizó con cambios externos"
                        ))),
                        DiskOutcome::Conflict => Some(Notice::error(format!(
                            "«{title}» cambió fuera de la aplicación"
                        ))),
                        DiskOutcome::Deleted => {
                            Some(Notice::error(format!("«{title}» ya no existe en disco")))
                        }
                    };
                }
            }

            ServiceEvent::BackupRead { doc, result } => match result {
                Ok(text) => {
                    self.pending_restore.insert(doc, text);
                    self.restore_draft(
                        doc,
                        "restaurado desde la copia (sin guardar; Ctrl+Z deshace)",
                    );
                }
                Err(err) => self.notice = Some(Notice::error(err.to_string())),
            },
            ServiceEvent::FileOpFinished { root, op, result } => {
                if self.current_root() != Some(root.as_path()) {
                    return;
                }
                match result {
                    Ok(outcome) => self.file_op_done(op, outcome),
                    Err(err) => self.notice = Some(Notice::error(err.to_string())),
                }
                self.rescan();
            }

            ServiceEvent::FsChanged { root, changes } => {
                let Some(state) = &self.vault else { return };
                if state.vault.root() != root {
                    return;
                }
                let tree = state.tree.as_ref();
                let structural = changes.iter().any(|c| match c.kind {
                    FsChangeKind::Removed | FsChangeKind::Rescan => true,
                    FsChangeKind::Created | FsChangeKind::Modified => {
                        tree.is_none_or(|t| t.find(&c.path).is_none())
                    }
                });
                if structural {
                    self.rescan();
                }
                let modified: Vec<_> = changes
                    .iter()
                    .filter(|c| matches!(c.kind, FsChangeKind::Created | FsChangeKind::Modified))
                    .filter(|c| is_note_name(c.path.file_name()))
                    .map(|c| c.path.clone())
                    .collect();
                if !modified.is_empty()
                    && let Some(indexer) = &self.indexer
                {
                    indexer.send(IndexRequest::Refresh(modified));
                }
                for change in &changes {
                    match change.kind {
                        FsChangeKind::Rescan => self.images.clear(),
                        _ => self.images.invalidate(&change.path),
                    }
                }
                let notes = self
                    .workspace
                    .docs()
                    .iter()
                    .filter(|d| structural || changes.iter().any(|c| c.path == d.path))
                    .filter(|d| d.kind == DocKind::Note && d.is_ready() && !d.is_saving())
                    .filter_map(|d| d.fingerprint().map(|fp| (d.id, d.path.clone(), *fp)))
                    .collect();
                if let Some(state) = &self.vault {
                    self.tasks.check_notes(state.store.clone(), notes);
                }
            }

            ServiceEvent::PreviewParsed {
                doc,
                version,
                markdown,
            } => {
                if let Some(doc) = self.workspace.get_mut(doc) {
                    doc.finish_preview(version, markdown);
                }
            }
            ServiceEvent::ImageDecoded { root, path, result } => {
                if self.current_root() == Some(root.as_path()) {
                    if let Err(err) = &result {
                        tracing::warn!(%path, %err, "no se pudo decodificar la imagen");
                    }
                    self.images.finish(ctx, path, result);
                }
            }

            ServiceEvent::IndexUpdated {
                root,
                graph,
                report,
            } => {
                let Some(state) = &mut self.vault else { return };
                if state.vault.root() != root {
                    return;
                }
                if let Some(warning) = &report.warning {
                    self.notice = Some(Notice::error(format!("Índice: {warning}")));
                }
                state.graph = Some(graph);
                state.index = IndexStatus::Ready(report);
            }
            ServiceEvent::SearchFinished {
                root,
                id,
                text,
                errors,
                result,
            } => {
                let Some(state) = &mut self.vault else { return };
                let search = &mut state.search;
                // Solo interesa la última consulta (las anteriores ya no
                // corresponden al texto del campo).
                if state.vault.root() != root || id != search.sent {
                    return;
                }
                debug_assert_eq!(text, search.text);
                search.pending = false;
                search.errors = errors;
                match result {
                    Ok(results) => {
                        search.results = Some(Arc::new(results));
                        search.failure = None;
                    }
                    Err(err) => search.failure = Some(err),
                }
            }
            ServiceEvent::GraphLayout {
                generation,
                model,
                positions,
                settled,
            } => {
                if let Some(state) = &mut self.vault {
                    let view = &mut state.graph_view;
                    view.generation = generation;
                    view.model = Some(model);
                    view.positions = Some(positions);
                    view.settled = settled;
                }
            }
            ServiceEvent::IndexFailed { root, error } => {
                if let Some(state) = &mut self.vault
                    && state.vault.root() == root
                {
                    self.notice = Some(Notice::error(format!("Índice no disponible: {error}")));
                    state.index = IndexStatus::Failed(error);
                }
            }
            ServiceEvent::NoteAnalyzed {
                doc,
                version,
                analysis,
            } => {
                if let Some(doc) = self.workspace.get_mut(doc) {
                    doc.finish_analysis(version, analysis);
                }
            }

            ServiceEvent::WatcherFailed { root, error } => {
                if self.current_root() == Some(root.as_path()) {
                    self.notice = Some(Notice::error(format!(
                        "Observación de cambios detenida: {error}"
                    )));
                }
            }
        }
    }

    fn file_op_done(&mut self, op: FileOp, outcome: FileOpOutcome) {
        match outcome {
            FileOpOutcome::Created(path) => match op {
                FileOp::CreateNoteAt(_) => self.open_path(path, true),
                FileOp::CreateNote { name, .. } => {
                    self.open_path(path.clone(), true);
                    // Nota sin nombre: proponer uno de inmediato.
                    if name.is_none() {
                        self.overlay = Some(Overlay::new(OverlayKind::Rename {
                            name: path.file_stem().to_owned(),
                            path,
                        }));
                    }
                }
                _ => {
                    if let Some(state) = &mut self.vault {
                        state.expanded.extend(path.ancestors());
                        state.expanded.insert(path.clone());
                    }
                    self.notice = Some(Notice::info(format!(
                        "Carpeta «{}» creada",
                        path.file_name()
                    )));
                }
            },
            FileOpOutcome::Imported { paths, failed } => {
                let into = match op {
                    FileOp::Import { into, .. } => into,
                    _ => None,
                };
                let doc = into
                    .and_then(|id| self.workspace.get_mut(id))
                    .filter(|d| d.is_ready());
                let mut message = match (&doc, paths.len()) {
                    (_, 0) => String::new(),
                    (Some(doc), n) => format!("{n} adjunto(s) insertado(s) en «{}»", doc.title()),
                    (None, n) => format!("{n} archivo(s) copiados al vault"),
                };
                if let Some(doc) = doc
                    && !paths.is_empty()
                {
                    let links: Vec<String> = paths
                        .iter()
                        .map(|p| {
                            let target = links::relative_link(&doc.path, p);
                            if is_image_name(p.file_name()) {
                                format!("![]({target})")
                            } else {
                                format!("[{}]({target})", p.file_name())
                            }
                        })
                        .collect();
                    doc.editor_mut()
                        .apply(EditorCommand::Insert(links.join("\n")), now());
                }
                if let Some(state) = &mut self.vault {
                    for path in &paths {
                        state.expanded.extend(path.ancestors());
                    }
                }
                if !failed.is_empty() {
                    if !message.is_empty() {
                        message.push_str(". ");
                    }
                    message.push_str(&format!("No se pudo copiar: {}", failed.join("; ")));
                    self.notice = Some(Notice::error(message));
                } else {
                    self.notice = Some(Notice::info(message));
                }
            }
            FileOpOutcome::Renamed {
                from,
                to,
                updated,
                open_edits,
            } => {
                self.workspace.rename(&from, &to);
                if let Some(state) = &mut self.vault {
                    state.rename(&from, &to);
                }
                if let Some(bookmarks) = self.bookmarks_mut() {
                    bookmarks.rename(&from, &to);
                }
                // Notas abiertas: las ediciones se calcularon sobre una
                // versión; si el usuario siguió escribiendo, no se aplican.
                let mut touched = updated.len();
                let mut stale = Vec::new();
                for edits in open_edits {
                    let Some(doc) = self.workspace.get_mut(edits.doc) else {
                        continue;
                    };
                    if doc.revision() == edits.version {
                        doc.editor_mut()
                            .apply(EditorCommand::ReplaceRanges(edits.edits), now());
                        touched += 1;
                    } else {
                        stale.push(doc.title().to_owned());
                    }
                }
                let verb = if from.parent() == to.parent() {
                    "Renombrado"
                } else {
                    "Movido"
                };
                let mut text = format!("{verb}: «{}» › «{to}»", from.file_name());
                if touched > 0 {
                    text.push_str(&format!(
                        " · enlaces actualizados en {touched} nota{}",
                        if touched == 1 { "" } else { "s" }
                    ));
                }
                self.notice = Some(if stale.is_empty() {
                    Notice::info(text)
                } else {
                    Notice::error(format!(
                        "{text}. Revisa los enlaces de {} (cambió mientras se renombraba)",
                        stale.join(", ")
                    ))
                });
            }
            FileOpOutcome::Deleted(path) => {
                if let Some(bookmarks) = self.bookmarks_mut() {
                    bookmarks.remove(&path);
                }
                self.notice = Some(Notice::info(format!(
                    "«{}» movido a la papelera del vault",
                    path.file_name()
                )));
            }
        }
        self.sync_selection();
    }
}

/// Explicación breve de por qué un documento sigue sin guardar.
fn unsaved_reason(doc: &Document) -> String {
    match (doc.disk, doc.save_error()) {
        (DiskState::Conflict, _) => "cambió en disco (conflicto sin resolver)".to_owned(),
        (DiskState::Deleted, _) => "el archivo ya no existe en disco".to_owned(),
        (_, Some(err)) => err.to_owned(),
        _ if !doc.is_ready() => "todavía se está cargando".to_owned(),
        _ => "no se pudo iniciar el guardado".to_owned(),
    }
}

/// Ruta de la nota a crear para un enlace que no resuelve: un wikilink sin
/// carpetas va junto a la nota que enlaza; con carpetas, relativo a la raíz;
/// un enlace Markdown, relativo a la nota. `None` si no es una nota válida.
fn missing_note_path(from: &VaultPath, kind: LinkKind, target: &str) -> Option<VaultPath> {
    let path = match kind {
        LinkKind::Wiki if target.contains('/') => VaultPath::parse(target.trim()).ok()?,
        LinkKind::Wiki => from
            .parent()
            .unwrap_or_else(VaultPath::root)
            .join(target.trim())
            .ok()?,
        LinkKind::Markdown => links::resolve_relative(from, target)?,
    };
    let name = path.file_name();
    let is_note = is_note_name(name) || !name.contains('.');
    (is_note && !path.is_root()).then_some(path)
}
