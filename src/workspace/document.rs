//! Documento abierto: contenido en memoria, estado de guardado y relación con
//! la versión en disco. Sin egui: todas las transiciones se prueban aquí.
//!
//! Control de versiones en memoria: la *revisión* es la versión del
//! [`Editor`], que aumenta con cada cambio de texto venga de donde venga
//! (teclado, deshacer, vista previa, recarga). Un guardado lleva la revisión
//! que guardó; si el usuario sigue escribiendo mientras se guarda, al
//! terminar el documento sigue «modificado».

use std::sync::Arc;
use std::time::{Duration, Instant};

use ropey::Rope;

use crate::core::analysis::NoteAnalysis;
use crate::core::{DiskCheck, Fingerprint, LoadedNote, SaveMode, TextFormat, TextStats, VaultPath};
use crate::editor::{Editor, PreparedText};
use crate::markdown::Markdown;

/// Modo de visualización de una nota.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewMode {
    #[default]
    Edit,
    Preview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DocId(pub(crate) u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocKind {
    Note,
    /// Archivo no editable (imagen, PDF…): la pestaña muestra su ficha.
    Attachment,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadState {
    Loading,
    Ready,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskState {
    InSync,
    /// El archivo cambió en disco mientras había cambios locales sin guardar.
    Conflict,
    /// El archivo ya no existe en disco.
    Deleted,
}

/// Qué ocurrió al reconciliar con el disco.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskOutcome {
    Nothing,
    /// Sin cambios locales: se recargó el contenido de disco.
    Reloaded,
    /// Con cambios locales: hay que preguntar al usuario.
    Conflict,
    Deleted,
}

/// Petición de guardado preparada por [`Document::begin_save`].
#[derive(Debug, Clone)]
pub struct SaveRequest {
    pub revision: u64,
    /// Copia barata del rope: el hilo de guardado lo convierte en bytes.
    pub text: Rope,
    pub format: TextFormat,
    pub mode: SaveMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveFailure {
    Conflict,
    Other(String),
}

/// Nota leída de disco con el texto ya preparado para el editor (se
/// construye en el hilo de fondo que la lee).
#[derive(Debug)]
pub struct LoadedDoc {
    pub text: PreparedText,
    pub format: TextFormat,
    pub fingerprint: Fingerprint,
}

impl From<LoadedNote> for LoadedDoc {
    fn from(note: LoadedNote) -> Self {
        Self {
            text: PreparedText::new(&note.text),
            format: note.format,
            fingerprint: note.fingerprint,
        }
    }
}

#[derive(Debug)]
pub struct Document {
    pub id: DocId,
    pub path: VaultPath,
    pub kind: DocKind,
    pub load: LoadState,
    pub disk: DiskState,
    pub mode: ViewMode,
    editor: Editor,
    format: TextFormat,
    fingerprint: Option<Fingerprint>,
    saved_revision: u64,
    saving: Option<u64>,
    /// Error del último guardado y revisión a la que se refiere: editar de
    /// nuevo lo descarta (y permite reintentar el autoguardado).
    save_error: Option<(String, u64)>,
    force_overwrite: bool,
    /// Documento para la vista previa.
    preview: Derived<Markdown>,
    /// Enlaces, etiquetas, encabezados y propiedades (panel derecho).
    analysis: Derived<NoteAnalysis>,
}

/// Resultado derivado del texto que se calcula en segundo plano, con la
/// revisión que refleja. Como mucho hay un cálculo en curso: al terminar,
/// si el texto cambió entretanto, se lanza otro con la revisión más nueva
/// (al escribir rápido en una nota grande no se acumulan trabajos).
#[derive(Debug)]
struct Derived<T> {
    value: Option<(u64, Arc<T>)>,
    pending: Option<u64>,
}

impl<T> Default for Derived<T> {
    fn default() -> Self {
        Self {
            value: None,
            pending: None,
        }
    }
}

impl<T> Derived<T> {
    fn get(&self) -> Option<(u64, &Arc<T>)> {
        self.value.as_ref().map(|(v, x)| (*v, x))
    }

    /// ¿Hay que lanzar el cálculo para `revision`? Si es así, queda en curso.
    fn begin(&mut self, revision: u64) -> bool {
        let fresh = self.value.as_ref().is_some_and(|(v, _)| *v == revision);
        if fresh || self.pending.is_some() {
            return false;
        }
        self.pending = Some(revision);
        true
    }

    fn finish(&mut self, revision: u64, value: Arc<T>) {
        if self.pending == Some(revision) {
            self.pending = None;
        }
        // Un resultado antiguo que llega tarde no sustituye a uno más nuevo.
        if self.value.as_ref().is_none_or(|(v, _)| *v < revision) {
            self.value = Some((revision, value));
        }
    }
}

impl Document {
    pub fn new(id: DocId, path: VaultPath, kind: DocKind) -> Self {
        Self {
            id,
            path,
            kind,
            load: match kind {
                DocKind::Note => LoadState::Loading,
                DocKind::Attachment => LoadState::Ready,
            },
            disk: DiskState::InSync,
            mode: ViewMode::default(),
            editor: Editor::new(""),
            format: TextFormat::default(),
            fingerprint: None,
            saved_revision: 0,
            saving: None,
            save_error: None,
            force_overwrite: false,
            preview: Derived::default(),
            analysis: Derived::default(),
        }
    }

    pub fn title(&self) -> &str {
        match self.kind {
            DocKind::Note => self.path.file_stem(),
            DocKind::Attachment => self.path.file_name(),
        }
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    /// Acceso de edición. Cualquier cambio de texto hecho por el editor
    /// aumenta su versión, que es la revisión del documento: no hace falta
    /// (ni existe) un «marcar como editado» aparte.
    pub fn editor_mut(&mut self) -> &mut Editor {
        &mut self.editor
    }

    /// Texto completo (O(n)); para pruebas y operaciones puntuales.
    pub fn text(&self) -> String {
        self.editor.text()
    }

    pub fn stats(&self) -> TextStats {
        self.editor.stats()
    }

    pub fn revision(&self) -> u64 {
        self.editor.version()
    }

    pub fn format(&self) -> TextFormat {
        self.format
    }

    pub fn fingerprint(&self) -> Option<&Fingerprint> {
        self.fingerprint.as_ref()
    }

    pub fn is_ready(&self) -> bool {
        self.load == LoadState::Ready
    }

    pub fn is_editable(&self) -> bool {
        self.kind == DocKind::Note && self.is_ready()
    }

    pub fn is_dirty(&self) -> bool {
        self.revision() != self.saved_revision
    }

    pub fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    pub fn save_error(&self) -> Option<&str> {
        self.save_error
            .as_ref()
            .filter(|(_, rev)| *rev == self.revision())
            .map(|(err, _)| err.as_str())
    }

    /// Análisis más reciente para la vista previa (puede ir una revisión por
    /// detrás mientras se analiza la actual): (revisión analizada, documento).
    pub fn preview(&self) -> Option<(u64, &Arc<Markdown>)> {
        self.preview.get()
    }

    /// Si la vista previa está desfasada y no hay un análisis en curso, lo
    /// marca como en curso y devuelve lo necesario para lanzarlo.
    pub fn begin_preview(&mut self) -> Option<(u64, Rope)> {
        let revision = self.revision();
        (self.is_editable() && self.preview.begin(revision)).then(|| (revision, self.editor.rope()))
    }

    pub fn finish_preview(&mut self, revision: u64, markdown: Arc<Markdown>) {
        self.preview.finish(revision, markdown);
    }

    /// Análisis de conocimiento más reciente: (revisión analizada, análisis).
    pub fn analysis(&self) -> Option<(u64, &Arc<NoteAnalysis>)> {
        self.analysis.get()
    }

    /// Como [`Self::begin_preview`], para el análisis de conocimiento.
    pub fn begin_analysis(&mut self) -> Option<(u64, Rope)> {
        let revision = self.revision();
        (self.is_editable() && self.analysis.begin(revision))
            .then(|| (revision, self.editor.rope()))
    }

    pub fn finish_analysis(&mut self, revision: u64, analysis: Arc<NoteAnalysis>) {
        self.analysis.finish(revision, analysis);
    }

    pub fn finish_load(&mut self, result: Result<LoadedDoc, String>) {
        match result {
            Ok(loaded) => self.replace_with(loaded),
            Err(err) => self.load = LoadState::Failed(err),
        }
    }

    /// Sustituye el contenido por el de disco y queda sincronizado.
    pub fn replace_with(&mut self, loaded: LoadedDoc) {
        self.editor.reset(loaded.text);
        self.format = loaded.format;
        self.fingerprint = Some(loaded.fingerprint);
        self.saved_revision = self.revision();
        self.load = LoadState::Ready;
        self.disk = DiskState::InSync;
        self.force_overwrite = false;
        self.save_error = None;
    }

    /// Prepara un guardado, o `None` si no procede (no cargado, ya guardando,
    /// sin cambios, o conflicto pendiente de resolver).
    pub fn begin_save(&mut self) -> Option<SaveRequest> {
        if !self.is_editable() || self.is_saving() || !self.is_dirty() {
            return None;
        }
        let mode = match (self.disk, self.force_overwrite, self.fingerprint) {
            (DiskState::Conflict, false, _) => return None,
            (DiskState::Deleted, _, _) | (_, true, _) => SaveMode::Overwrite,
            (DiskState::InSync, false, Some(fp)) => SaveMode::IfUnchanged(fp),
            (DiskState::InSync, false, None) => SaveMode::CreateNew,
        };
        let revision = self.revision();
        self.saving = Some(revision);
        Some(SaveRequest {
            revision,
            text: self.editor.rope(),
            format: self.format,
            mode,
        })
    }

    pub fn finish_save(&mut self, revision: u64, result: Result<Fingerprint, SaveFailure>) {
        if self.saving == Some(revision) {
            self.saving = None;
        }
        match result {
            Ok(fp) => {
                self.fingerprint = Some(fp);
                self.saved_revision = self.saved_revision.max(revision);
                self.disk = DiskState::InSync;
                self.force_overwrite = false;
                self.save_error = None;
            }
            Err(SaveFailure::Conflict) => self.disk = DiskState::Conflict,
            Err(SaveFailure::Other(err)) => self.save_error = Some((err, revision)),
        }
    }

    /// Reconciliación tras un cambio detectado en disco.
    pub fn apply_disk_check(&mut self, check: DiskCheck<LoadedDoc>) -> DiskOutcome {
        if self.kind != DocKind::Note || !self.is_ready() {
            return DiskOutcome::Nothing;
        }
        match check {
            DiskCheck::Unchanged => DiskOutcome::Nothing,
            DiskCheck::Deleted => {
                self.disk = DiskState::Deleted;
                DiskOutcome::Deleted
            }
            // El disco tiene exactamente lo que ya conocemos (p. ej. una
            // comprobación lanzada antes de que terminara nuestro guardado).
            DiskCheck::Modified(loaded)
                if self
                    .fingerprint
                    .is_some_and(|fp| fp.same_content(&loaded.fingerprint)) =>
            {
                DiskOutcome::Nothing
            }
            DiskCheck::Modified(loaded) => {
                // Nuestro propio guardado aún en vuelo: la huella aún no está
                // actualizada; el resultado del guardado lo resolverá.
                if self.is_saving() {
                    return DiskOutcome::Nothing;
                }
                if self.is_dirty() {
                    self.disk = DiskState::Conflict;
                    DiskOutcome::Conflict
                } else {
                    self.replace_with(loaded);
                    DiskOutcome::Reloaded
                }
            }
        }
    }

    /// El usuario decide conservar su versión: el próximo guardado sobrescribe.
    pub fn keep_mine(&mut self) {
        self.force_overwrite = true;
        self.disk = DiskState::InSync;
    }

    /// ¿Toca autoguardar? (cambios, listo, sin conflicto y sin teclear desde `delay`).
    pub fn needs_autosave(&self, now: Instant, delay: Duration) -> bool {
        self.is_editable()
            && self.is_dirty()
            && !self.is_saving()
            && self.save_error().is_none()
            && (self.disk == DiskState::InSync || self.force_overwrite)
            && self
                .editor
                .last_change()
                .is_none_or(|t| now.duration_since(t) >= delay)
    }

    /// Tiempo hasta que el autoguardado deba comprobarse de nuevo.
    pub fn autosave_due_in(&self, now: Instant, delay: Duration) -> Option<Duration> {
        if !self.is_dirty() || self.is_saving() {
            return None;
        }
        let since = self
            .editor
            .last_change()
            .map_or(delay, |t| now.duration_since(t));
        Some(delay.saturating_sub(since))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Fingerprint, LoadedNote};
    use crate::editor::EditorCommand;

    fn loaded(text: &str) -> LoadedDoc {
        LoadedNote {
            text: text.to_owned(),
            format: TextFormat::default(),
            fingerprint: Fingerprint::of(text.as_bytes(), None),
        }
        .into()
    }

    fn ready_doc(text: &str) -> Document {
        let mut d = Document::new(DocId(1), VaultPath::parse("a.md").unwrap(), DocKind::Note);
        d.finish_load(Ok(loaded(text)));
        d
    }

    /// Sustituye todo el texto como lo haría el usuario (seleccionar todo y escribir).
    fn edit(d: &mut Document, text: &str) {
        let now = Instant::now();
        d.editor_mut().apply(EditorCommand::SelectAll, now);
        d.editor_mut()
            .apply(EditorCommand::Paste(text.to_owned()), now);
    }

    #[test]
    fn save_cycle_tracks_revisions() {
        let mut d = ready_doc("a");
        assert!(!d.is_dirty());
        assert!(d.begin_save().is_none(), "sin cambios no se guarda");
        edit(&mut d, "ab");
        let req = d.begin_save().unwrap();
        assert!(matches!(req.mode, SaveMode::IfUnchanged(_)));
        assert!(d.begin_save().is_none(), "no se solapan guardados");
        edit(&mut d, "abc"); // se sigue escribiendo durante el guardado
        d.finish_save(req.revision, Ok(Fingerprint::of(b"ab", None)));
        assert!(d.is_dirty(), "la edición posterior sigue pendiente");
        let req2 = d.begin_save().unwrap();
        assert_eq!(req2.text.to_string(), "abc");
        d.finish_save(req2.revision, Ok(Fingerprint::of(b"abc", None)));
        assert!(!d.is_dirty());
    }

    #[test]
    fn external_change_reloads_clean_document() {
        let mut d = ready_doc("a");
        assert_eq!(
            d.apply_disk_check(DiskCheck::Modified(loaded("externo"))),
            DiskOutcome::Reloaded
        );
        assert_eq!(d.text(), "externo");
        assert!(!d.is_dirty());
    }

    #[test]
    fn external_change_with_local_edits_is_a_conflict() {
        let mut d = ready_doc("a");
        edit(&mut d, "mío");
        assert_eq!(
            d.apply_disk_check(DiskCheck::Modified(loaded("externo"))),
            DiskOutcome::Conflict
        );
        assert_eq!(d.text(), "mío", "nunca se pierden cambios locales");
        assert!(d.begin_save().is_none(), "no se guarda hasta resolver");
        assert!(!d.needs_autosave(Instant::now(), Duration::ZERO));
        d.keep_mine();
        assert_eq!(d.begin_save().unwrap().mode, SaveMode::Overwrite);
    }

    #[test]
    fn stale_check_reporting_our_own_save_is_ignored() {
        let mut d = ready_doc("a");
        edit(&mut d, "b");
        let req = d.begin_save().unwrap();
        d.finish_save(req.revision, Ok(Fingerprint::of(b"b", None)));
        edit(&mut d, "bc");
        // Una comprobación antigua ve "b" en disco: es nuestra propia escritura.
        assert_eq!(
            d.apply_disk_check(DiskCheck::Modified(loaded("b"))),
            DiskOutcome::Nothing
        );
        assert_eq!(d.disk, DiskState::InSync);
        assert_eq!(d.text(), "bc");
    }

    #[test]
    fn save_conflict_and_errors() {
        let mut d = ready_doc("a");
        edit(&mut d, "b");
        let req = d.begin_save().unwrap();
        d.finish_save(req.revision, Err(SaveFailure::Conflict));
        assert_eq!(d.disk, DiskState::Conflict);
        d.replace_with(loaded("disco"));
        assert_eq!(d.disk, DiskState::InSync);
        edit(&mut d, "c");
        let req = d.begin_save().unwrap();
        d.finish_save(req.revision, Err(SaveFailure::Other("disco lleno".into())));
        assert_eq!(d.save_error(), Some("disco lleno"));
        assert!(
            !d.needs_autosave(Instant::now(), Duration::ZERO),
            "sin reintentos en bucle"
        );
        edit(&mut d, "d");
        assert!(d.save_error().is_none(), "editar descarta el error");
        d.editor_mut().apply(EditorCommand::Undo, Instant::now());
        assert!(d.is_dirty());
    }

    #[test]
    fn deleted_on_disk_saves_by_recreating() {
        let mut d = ready_doc("a");
        assert_eq!(d.apply_disk_check(DiskCheck::Deleted), DiskOutcome::Deleted);
        edit(&mut d, "b");
        assert_eq!(d.begin_save().unwrap().mode, SaveMode::Overwrite);
    }

    #[test]
    fn autosave_waits_for_quiet_period() {
        let mut d = ready_doc("a");
        edit(&mut d, "b");
        let now = Instant::now();
        assert!(!d.needs_autosave(now, Duration::from_secs(60)));
        assert!(d.needs_autosave(now + Duration::from_secs(61), Duration::from_secs(60)));
    }

    #[test]
    fn attachments_are_not_editable() {
        let mut d = Document::new(
            DocId(2),
            VaultPath::parse("i.png").unwrap(),
            DocKind::Attachment,
        );
        assert!(d.is_ready());
        assert!(!d.is_editable());
        assert!(d.begin_save().is_none());
        assert_eq!(d.title(), "i.png");
    }
}
