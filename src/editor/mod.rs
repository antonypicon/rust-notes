//! Editor de texto independiente de egui.
//!
//! [`Editor`] posee el buffer, la selección, el historial, la búsqueda y las
//! cachés derivadas (estados de resaltado, recuento de palabras). Todo cambio
//! de texto pasa por [`Editor::apply`] con un [`EditorCommand`], que:
//!
//! 1. se traduce en un [`commands::Plan`] (función pura del texto y la selección),
//! 2. se aplica al rope de atrás hacia delante,
//! 3. se registra en el historial (agrupando escritura continua),
//! 4. actualiza de forma incremental palabras, estados de bloque y el
//!    registro de [`LineSplice`] que usan las vistas para sus cachés por línea.
//!
//! La vista (egui) solo traduce eventos a comandos y pinta; ver `ui/editor`.

pub mod buffer;
pub mod commands;
pub mod find;
pub mod history;
pub mod selection;
pub mod syntax;

use std::collections::VecDeque;
use std::ops::Range;
use std::time::Instant;

use ropey::Rope;

pub use buffer::{Buffer, LineSplice};
pub use commands::{EditorCommand, InlineFormat, Motion};
pub use find::{FindOptions, FindState};

pub use selection::Selection;
pub use syntax::{BlockState, Run, Style};

use crate::core::{TextStats, count_words, is_counted_word_char};
use history::{Edit, EditKind, History, Transaction};

/// Entradas máximas del registro de sustituciones de línea; si una vista se
/// queda más atrás, reconstruye su caché entera.
const SPLICE_LOG: usize = 1024;

/// Resultado de aplicar un comando.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Applied {
    pub text_changed: bool,
    pub selection_changed: bool,
}

#[derive(Debug)]
pub struct Editor {
    buffer: Buffer,
    selection: Selection,
    history: History,
    syntax: syntax::SyntaxCache,
    words: usize,
    /// Aumenta con cada cambio de texto (incluidas recargas).
    version: u64,
    last_change: Option<Instant>,
    splices: VecDeque<(u64, LineSplice)>,
    /// Todas las sustituciones de versiones posteriores a esta están en `splices`.
    splice_floor: u64,
    pub find: FindState,
}

/// Texto listo para el editor: el rope construido y las palabras contadas.
/// Es la parte O(n) de abrir un documento, así que se prepara en un hilo de
/// fondo y el hilo de UI solo la instala.
#[derive(Debug)]
pub struct PreparedText {
    buffer: Buffer,
    words: usize,
}

impl PreparedText {
    pub fn new(text: &str) -> Self {
        let buffer = Buffer::new(text);
        let words = count_words(buffer.rope().chars());
        Self { buffer, words }
    }
}

impl Editor {
    pub fn new(text: &str) -> Self {
        let PreparedText { buffer, words } = PreparedText::new(text);
        Self {
            buffer,
            selection: Selection::default(),
            history: History::default(),
            syntax: syntax::SyntaxCache::default(),
            words,
            version: 0,
            last_change: None,
            splices: VecDeque::new(),
            splice_floor: 0,
            find: FindState::default(),
        }
    }

    /// Sustituye todo el texto (recarga desde disco). Conserva la posición
    /// del cursor en lo posible y vacía el historial: deshacer no debe
    /// mezclar el texto anterior con el nuevo de disco.
    pub fn reset(&mut self, text: PreparedText) {
        self.buffer = text.buffer;
        self.words = text.words;
        self.selection = self.selection.clamped(self.buffer.len_chars());
        self.history.clear();
        self.syntax.clear();
        self.version += 1;
        self.splices.clear();
        self.splice_floor = self.version;
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    /// Copia barata (el rope comparte sus nodos) para hilos de fondo.
    pub fn rope(&self) -> Rope {
        self.buffer.rope().clone()
    }

    /// Texto completo. O(n): no usar en cada frame.
    pub fn text(&self) -> String {
        self.buffer.rope().to_string()
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    pub fn selected_text(&self) -> String {
        self.buffer.slice(self.selection.range())
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn last_change(&self) -> Option<Instant> {
        self.last_change
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn stats(&self) -> TextStats {
        let rope = self.buffer.rope();
        let chars = rope.len_chars();
        let ends_with_newline = chars > 0 && rope.char(chars - 1) == '\n';
        TextStats {
            words: self.words,
            chars,
            lines: if chars == 0 {
                0
            } else {
                rope.len_lines() - usize::from(ends_with_newline)
            },
        }
    }

    /// Sustituciones de línea posteriores a `version`, o `None` si el
    /// registro ya no las contiene todas (la vista debe reconstruir).
    pub fn splices_since(&self, version: u64) -> Option<impl Iterator<Item = &LineSplice>> {
        (version >= self.splice_floor && version <= self.version).then(|| {
            self.splices
                .iter()
                .filter(move |(v, _)| *v > version)
                .map(|(_, s)| s)
        })
    }

    /// Estado de bloque al empezar `line` (calcula lo que falte).
    pub fn block_state(&mut self, line: usize) -> BlockState {
        self.syntax.state_at(&self.buffer, line)
    }

    /// Recalcula las coincidencias de búsqueda si hace falta.
    pub fn refresh_find(&mut self) {
        let caret = self.selection.start();
        self.find.refresh(self.buffer.rope(), self.version, caret);
    }

    pub fn apply(&mut self, command: EditorCommand, now: Instant) -> Applied {
        use EditorCommand as C;
        let buf = &self.buffer;
        let sel = self.selection.clamped(buf.len_chars());
        let plan = match command {
            C::Insert(text) => commands::insert(buf, sel, &text, EditKind::Typing),
            C::Paste(text) => commands::insert(buf, sel, &text, EditKind::Other),
            C::Newline => Some(commands::newline(buf, sel)),
            C::Backspace => commands::backspace(buf, sel),
            C::Delete => commands::delete_forward(buf, sel),
            C::DeleteWordBackward => commands::delete_word(buf, sel, false),
            C::DeleteWordForward => commands::delete_word(buf, sel, true),
            C::Cut => (!sel.is_empty()).then(|| commands::Plan {
                edits: vec![(sel.range(), String::new())],
                selection: Selection::caret(sel.start()),
                kind: EditKind::Other,
            }),
            C::Indent => commands::indent(buf, sel, false),
            C::Outdent => commands::indent(buf, sel, true),
            C::ToggleFormat(format) => Some(commands::toggle_format(buf, sel, format)),
            C::InsertLink => Some(commands::insert_link(buf, sel)),
            C::ToggleTask => commands::toggle_task(buf, sel),
            C::ToggleTaskAt(line) => commands::toggle_task_at(buf, sel, line),
            C::ReplaceRanges(edits) => commands::replace_ranges(buf, sel, edits),
            C::ReplaceCurrent => self.replace_current_plan(),
            C::ReplaceAll => self.replace_all_plan(),
            C::Undo => return self.undo_redo(true, now),
            C::Redo => return self.undo_redo(false, now),
            C::FindNext | C::FindPrevious => {
                self.refresh_find();
                let caret = if command == C::FindNext {
                    sel.end()
                } else {
                    sel.start()
                };
                return match self.find.step(caret, command == C::FindNext) {
                    Some(m) => self.set_selection(Selection::new(m.start, m.end)),
                    None => Applied::default(),
                };
            }
            C::Move { motion, extend } => {
                let target = commands::motion_target(buf, sel, motion, extend);
                return self.set_selection(sel.moved_to(target, extend));
            }
            C::Select(s) => return self.set_selection(s.clamped(buf.len_chars())),
            C::SelectAll => return self.set_selection(Selection::new(0, buf.len_chars())),
            C::SelectWordAt(pos) => return self.set_selection(commands::select_word(buf, pos)),
            C::SelectLineAt(pos) => return self.set_selection(commands::select_line(buf, pos)),
        };
        match plan {
            Some(plan) => self.commit(plan, now),
            None => Applied::default(),
        }
    }

    fn set_selection(&mut self, selection: Selection) -> Applied {
        self.history.break_group();
        let changed = selection != self.selection;
        self.selection = selection;
        Applied {
            text_changed: false,
            selection_changed: changed,
        }
    }

    fn replace_current_plan(&mut self) -> Option<commands::Plan> {
        self.refresh_find();
        let current = self.find.current_match()?;
        let text = self.find.replacement.clone();
        let caret = current.start + text.chars().count();
        Some(commands::Plan {
            edits: vec![(current, text)],
            selection: Selection::caret(caret),
            kind: EditKind::Other,
        })
    }

    fn replace_all_plan(&mut self) -> Option<commands::Plan> {
        self.refresh_find();
        let text = self.find.replacement.clone();
        let edits: Vec<_> = self
            .find
            .matches()
            .iter()
            .map(|m| (m.clone(), text.clone()))
            .collect();
        if edits.is_empty() {
            return None;
        }
        let caret = commands::map_pos(self.selection.head, &edits);
        Some(commands::Plan {
            edits,
            selection: Selection::caret(caret),
            kind: EditKind::Other,
        })
    }

    /// Aplica un plan (ediciones en coordenadas originales) de atrás hacia
    /// delante y lo registra como una transacción.
    fn commit(&mut self, plan: commands::Plan, now: Instant) -> Applied {
        let before = self.selection;
        let mut edits = Vec::with_capacity(plan.edits.len());
        for (range, text) in plan.edits.into_iter().rev() {
            if range.is_empty() && text.is_empty() {
                continue;
            }
            edits.push(self.replace(range, &text));
        }
        if edits.is_empty() {
            return self.set_selection(plan.selection);
        }
        self.selection = plan.selection.clamped(self.buffer.len_chars());
        self.history.record(
            Transaction {
                edits,
                before,
                after: self.selection,
            },
            plan.kind,
            now,
        );
        self.touch(now)
    }

    fn undo_redo(&mut self, undo: bool, now: Instant) -> Applied {
        let tx = if undo {
            self.history.undo()
        } else {
            self.history.redo()
        };
        let Some(tx) = tx else {
            return Applied::default();
        };
        if undo {
            for edit in tx.edits.iter().rev() {
                self.replace(edit.start..edit.inserted_end(), &edit.removed);
            }
            self.selection = tx.before;
        } else {
            for edit in &tx.edits {
                self.replace(edit.start..edit.removed_end(), &edit.inserted);
            }
            self.selection = tx.after;
        }
        self.selection = self.selection.clamped(self.buffer.len_chars());
        self.touch(now)
    }

    fn touch(&mut self, now: Instant) -> Applied {
        self.last_change = Some(now);
        Applied {
            text_changed: true,
            selection_changed: true,
        }
    }

    /// Única vía de modificación del rope: mantiene palabras, cachés y
    /// registro de sustituciones coherentes.
    fn replace(&mut self, range: Range<usize>, text: &str) -> Edit {
        let range = self.buffer.clamp(range);
        let region = self.word_region(range.clone());
        let old_words = count_words(self.buffer.rope().slice(region.clone()).chars());

        let (removed, splice) = self.buffer.replace(range.clone(), text);

        let inserted_len = text.chars().count();
        let new_end = region.end - range.len() + inserted_len;
        let new_words = count_words(self.buffer.rope().slice(region.start..new_end).chars());
        self.words = (self.words + new_words).saturating_sub(old_words);

        self.syntax.invalidate_from(splice.line);
        self.version += 1;
        self.find.on_edit(
            self.buffer.rope(),
            (range.start, range.len(), inserted_len),
            (self.version - 1, self.version),
        );
        self.splices.push_back((self.version, splice));
        while self.splices.len() > SPLICE_LOG {
            if let Some((v, _)) = self.splices.pop_front() {
                self.splice_floor = self.splice_floor.max(v);
            }
        }
        Edit {
            start: range.start,
            removed,
            inserted: text.to_owned(),
        }
    }

    /// Amplía `range` hasta límites de palabra, para recontar solo la zona
    /// afectada por una edición.
    fn word_region(&self, range: Range<usize>) -> Range<usize> {
        let buf = &self.buffer;
        let mut start = range.start;
        while start > 0 && buf.char(start - 1).is_some_and(is_counted_word_char) {
            start -= 1;
        }
        let mut end = range.end;
        while buf.char(end).is_some_and(is_counted_word_char) {
            end += 1;
        }
        start..end
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn type_text(e: &mut Editor, text: &str, now: Instant) {
        for c in text.chars() {
            e.apply(EditorCommand::Insert(c.to_string()), now);
        }
    }

    #[test]
    fn typing_undo_redo_restores_text_and_selection() {
        let mut e = Editor::new("");
        let t = Instant::now();
        type_text(&mut e, "hola mundo", t);
        assert_eq!(e.text(), "hola mundo");
        e.apply(EditorCommand::Undo, t);
        assert_eq!(e.text(), "hola ");
        assert_eq!(e.selection(), Selection::caret(5));
        e.apply(EditorCommand::Undo, t);
        assert_eq!(e.text(), "");
        e.apply(EditorCommand::Redo, t);
        e.apply(EditorCommand::Redo, t);
        assert_eq!(e.text(), "hola mundo");
        assert_eq!(e.selection(), Selection::caret(10));
    }

    #[test]
    fn multi_edit_commands_are_one_undo_step() {
        let mut e = Editor::new("- a\n- b");
        let t = Instant::now();
        e.apply(EditorCommand::SelectAll, t);
        e.apply(EditorCommand::ToggleTask, t);
        assert_eq!(e.text(), "- [ ] a\n- [ ] b");
        e.apply(EditorCommand::Undo, t);
        assert_eq!(e.text(), "- a\n- b");
        assert_eq!(e.selection(), Selection::new(0, 7));
    }

    #[test]
    fn version_and_splices_track_changes() {
        let mut e = Editor::new("a\nb");
        let t = Instant::now();
        assert_eq!(e.version(), 0);
        e.apply(
            EditorCommand::Move {
                motion: Motion::DocEnd,
                extend: false,
            },
            t,
        );
        assert_eq!(e.version(), 0, "mover el cursor no cambia el texto");
        e.apply(EditorCommand::Newline, t);
        assert_eq!(e.version(), 1);
        let splices: Vec<_> = e.splices_since(0).unwrap().copied().collect();
        assert_eq!(
            splices,
            [LineSplice {
                line: 1,
                removed: 1,
                inserted: 2
            }]
        );
        assert_eq!(e.splices_since(1).unwrap().count(), 0);
        e.reset(PreparedText::new("nuevo"));
        assert!(e.splices_since(1).is_none(), "tras recargar, reconstruir");
        assert_eq!(e.last_change(), Some(t));
    }

    #[test]
    fn find_and_replace() {
        let mut e = Editor::new("gato, Gato y gatos");
        let t = Instant::now();
        e.find.query = "gato".into();
        e.apply(EditorCommand::FindNext, t);
        assert_eq!(e.selection(), Selection::new(0, 4));
        e.apply(EditorCommand::FindNext, t);
        assert_eq!(e.selection(), Selection::new(6, 10));
        e.find.replacement = "perro".into();
        e.find.options.whole_word = true;
        e.apply(EditorCommand::ReplaceAll, t);
        assert_eq!(e.text(), "perro, perro y gatos");
        e.apply(EditorCommand::Undo, t);
        assert_eq!(
            e.text(),
            "gato, Gato y gatos",
            "reemplazar todo es un solo paso"
        );
    }

    /// Las palabras incrementales coinciden siempre con un recuento completo.
    #[test]
    fn incremental_word_count_matches_full_count() {
        let mut e = Editor::new("uno dos\ntres");
        let mut t = Instant::now();
        let script: &[EditorCommand] = &[
            EditorCommand::Move {
                motion: Motion::Right,
                extend: false,
            },
            EditorCommand::Insert(" ".into()),
            EditorCommand::Move {
                motion: Motion::DocEnd,
                extend: false,
            },
            EditorCommand::Paste(" cuatro-cinco l'aigua\n\nseis".into()),
            EditorCommand::Move {
                motion: Motion::WordLeft,
                extend: true,
            },
            EditorCommand::Backspace,
            EditorCommand::Move {
                motion: Motion::DocStart,
                extend: false,
            },
            EditorCommand::Delete,
            EditorCommand::Delete,
            EditorCommand::Move {
                motion: Motion::DocEnd,
                extend: false,
            },
            EditorCommand::DeleteWordBackward,
            EditorCommand::Undo,
            EditorCommand::Undo,
            EditorCommand::Redo,
            EditorCommand::SelectAll,
            EditorCommand::Insert("x".into()),
        ];
        for cmd in script {
            t += Duration::from_secs(2);
            e.apply(cmd.clone(), t);
            assert_eq!(
                e.stats(),
                TextStats::of(&e.text()),
                "tras {cmd:?}: «{}»",
                e.text()
            );
        }
    }

    /// Secuencias pseudoaleatorias (reproducibles) de comandos: deshacer todo
    /// devuelve el texto original y rehacer todo el final; las estadísticas
    /// incrementales nunca divergen del recuento completo.
    #[test]
    fn random_sessions_round_trip_through_history() {
        let mut seed: u64 = 0x5eed_1234_abcd;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let pieces = [
            "a", "b ", "ñ", "\n", "- ", "**", "`x`", " ", "日本", "\t", "\n```\n", "$$\n",
        ];
        for round in 0..40 {
            let original = "# Título\n\n- uno\n- [ ] dos\n> cita\n";
            let mut e = Editor::new(original);
            // Búsqueda activa: se actualiza de forma incremental con cada
            // edición y debe coincidir con una búsqueda completa (patrón que
            // no se solapa consigo mismo, y con palabra completa en rondas
            // alternas).
            e.find.query = "a b".into();
            e.find.options.whole_word = round % 2 == 0;
            e.refresh_find();
            let mut t = Instant::now();
            for _ in 0..60 {
                // Saltos de tiempo variados: unas veces agrupa, otras no.
                t += Duration::from_millis([10, 400, 1500][next(3)] as u64);
                let len = e.buffer().len_chars();
                let cmd = match next(14) {
                    0 | 1 => EditorCommand::Insert(pieces[next(pieces.len())].into()),
                    2 => EditorCommand::Paste(pieces[next(pieces.len())].repeat(3)),
                    3 => EditorCommand::Newline,
                    4 => EditorCommand::Backspace,
                    5 => EditorCommand::Delete,
                    6 => EditorCommand::DeleteWordBackward,
                    7 => EditorCommand::Select(Selection::new(next(len + 1), next(len + 1))),
                    8 => EditorCommand::ToggleFormat(
                        [InlineFormat::Bold, InlineFormat::Italic, InlineFormat::Code][next(3)],
                    ),
                    9 => EditorCommand::ToggleTask,
                    10 => [EditorCommand::Indent, EditorCommand::Outdent][next(2)].clone(),
                    11 => EditorCommand::InsertLink,
                    12 => EditorCommand::Move {
                        motion: [Motion::WordLeft, Motion::LineDown, Motion::LineStart][next(3)],
                        extend: next(2) == 0,
                    },
                    _ => EditorCommand::Cut,
                };
                e.apply(cmd.clone(), t);
                assert_eq!(
                    e.stats(),
                    TextStats::of(&e.text()),
                    "ronda {round}, tras {cmd:?}"
                );
                assert!(e.selection().end() <= e.buffer().len_chars());
                let incremental = e.find.matches().to_vec();
                assert_eq!(
                    incremental,
                    find::find_all(e.buffer().rope(), "a b", e.find.options),
                    "ronda {round}: coincidencias tras {cmd:?}"
                );
                let line = next(e.buffer().len_lines());
                let fresh = syntax::SyntaxCache::default().state_at(e.buffer(), line);
                assert_eq!(
                    e.block_state(line),
                    fresh,
                    "ronda {round}: estado de bloque de la línea {line}"
                );
            }
            let finished = e.text();
            while e.can_undo() {
                e.apply(EditorCommand::Undo, t);
            }
            assert_eq!(e.text(), original, "ronda {round}: deshacer todo");
            while e.can_redo() {
                e.apply(EditorCommand::Redo, t);
            }
            assert_eq!(e.text(), finished, "ronda {round}: rehacer todo");
            assert_eq!(e.stats(), TextStats::of(&finished));
        }
    }

    #[test]
    fn reset_keeps_caret_and_clears_history() {
        let mut e = Editor::new("abcdef");
        let t = Instant::now();
        e.apply(
            EditorCommand::Move {
                motion: Motion::DocEnd,
                extend: false,
            },
            t,
        );
        type_text(&mut e, "!", t);
        e.reset(PreparedText::new("abc"));
        assert_eq!(e.selection(), Selection::caret(3));
        assert!(!e.can_undo());
    }

    #[test]
    fn external_edits_apply_as_one_undo_step() {
        let mut e = Editor::new("año [[Vieja]] y [x](Vieja.md)");
        e.apply(EditorCommand::Select(Selection::caret(28)), Instant::now());
        let edits = vec![(6..11, "Nueva".to_owned()), (20..25, "Nueva".to_owned())];
        let applied = e.apply(EditorCommand::ReplaceRanges(edits), Instant::now());
        assert!(applied.text_changed);
        assert_eq!(e.text(), "año [[Nueva]] y [x](Nueva.md)");
        assert_eq!(e.selection(), Selection::caret(28), "el cursor se traslada");
        e.apply(EditorCommand::Undo, Instant::now());
        assert_eq!(e.text(), "año [[Vieja]] y [x](Vieja.md)");
        // Rangos inválidos (desordenados o fuera del texto) no se aplican.
        let bad = vec![(20..25, "x".to_owned()), (6..11, "y".to_owned())];
        assert!(
            !e.apply(EditorCommand::ReplaceRanges(bad), Instant::now())
                .text_changed
        );
        let out = vec![(0..500, String::new())];
        assert!(
            !e.apply(EditorCommand::ReplaceRanges(out), Instant::now())
                .text_changed
        );
    }
}
