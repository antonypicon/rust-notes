//! Atajos de teclado, derivados del [`CommandRegistry`].
//! En la Fase 7 se podrán sobrescribir desde la configuración.

use eframe::egui::{self, KeyboardShortcut, Modifiers};

use crate::commands::{Action, CommandRegistry, Scope};

struct Binding {
    shortcut: KeyboardShortcut,
    action: Action,
    scope: Scope,
    /// El atajo que se muestra (el primero declarado del comando).
    primary: bool,
}

pub struct Keymap {
    /// Ordenados de más a menos modificadores: `Ctrl+Shift+Tab` se evalúa
    /// antes que `Ctrl+Tab`, que de otro modo lo capturaría.
    bindings: Vec<Binding>,
}

impl Keymap {
    pub fn from_registry(registry: &CommandRegistry) -> Self {
        let mut bindings: Vec<_> = registry
            .commands()
            .iter()
            .flat_map(|c| {
                c.shortcuts.iter().enumerate().map(|(i, s)| Binding {
                    shortcut: *s,
                    action: c.action.clone(),
                    scope: c.scope,
                    primary: i == 0,
                })
            })
            .collect();
        bindings.sort_by_key(|b| std::cmp::Reverse(modifier_count(b.shortcut.modifiers)));
        Self { bindings }
    }

    /// Consume los atajos pulsados en este frame y devuelve sus acciones.
    /// Los de ámbito [`Scope::Editor`] solo si `editor_active`.
    pub fn collect(&self, ctx: &egui::Context, editor_active: bool) -> Vec<Action> {
        ctx.input_mut(|input| {
            self.bindings
                .iter()
                .filter(|b| editor_active || b.scope == Scope::Global)
                .filter(|b| input.consume_shortcut(&b.shortcut))
                .map(|b| b.action.clone())
                .collect()
        })
    }

    /// Texto del primer atajo de una acción (p. ej. "Ctrl+O" o "⌘O").
    pub fn shortcut_text(&self, ctx: &egui::Context, action: &Action) -> Option<String> {
        self.bindings
            .iter()
            .find(|b| b.primary && b.action == *action)
            .map(|b| ctx.format_shortcut(&b.shortcut))
    }
}

fn modifier_count(m: Modifiers) -> u8 {
    u8::from(m.alt)
        + u8::from(m.ctrl)
        + u8::from(m.shift)
        + u8::from(m.mac_cmd)
        + u8::from(m.command)
}
