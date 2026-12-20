//! Texturas de las imágenes del vault que muestra la vista previa.
//!
//! La UI solo lee la caché: si una imagen falta, emite
//! [`Action::LoadImage`](crate::commands::Action::LoadImage) y la aplicación
//! la decodifica en segundo plano y la instala aquí. Las texturas menos
//! usadas recientemente se liberan al superar [`BUDGET_BYTES`].

use std::cell::Cell;
use std::collections::HashMap;

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions, Vec2};

use crate::core::VaultPath;
use crate::services::DecodedImage;

/// Memoria de vídeo aproximada que pueden ocupar las imágenes.
pub const BUDGET_BYTES: usize = 256 * 1024 * 1024;

pub enum ImageEntry {
    Loading,
    Ready { texture: TextureHandle, size: Vec2 },
    Failed(String),
}

struct Slot {
    entry: ImageEntry,
    /// Último frame en que se pidió (para expulsar las menos usadas).
    last_used: Cell<u64>,
}

#[derive(Default)]
pub struct ImageCache {
    slots: HashMap<VaultPath, Slot>,
    frame: u64,
    bytes: usize,
}

impl ImageCache {
    /// Llamar una vez por frame, antes de pintar.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
    }

    pub fn get(&self, path: &VaultPath) -> Option<&ImageEntry> {
        let slot = self.slots.get(path)?;
        slot.last_used.set(self.frame);
        Some(&slot.entry)
    }

    /// Marca la imagen como en carga; `false` si ya estaba en la caché.
    pub fn start_loading(&mut self, path: VaultPath) -> bool {
        if self.slots.contains_key(&path) {
            return false;
        }
        self.slots.insert(
            path,
            Slot {
                entry: ImageEntry::Loading,
                last_used: Cell::new(self.frame),
            },
        );
        true
    }

    pub fn finish(
        &mut self,
        ctx: &egui::Context,
        path: VaultPath,
        result: Result<DecodedImage, String>,
    ) {
        // Se olvidó mientras se decodificaba (vault cerrado, archivo cambiado).
        let Some(slot) = self.slots.get_mut(&path) else {
            return;
        };
        slot.entry = match result {
            Ok(img) => {
                let size = Vec2::new(img.width as f32, img.height as f32);
                let color = ColorImage::from_rgba_unmultiplied([img.width, img.height], &img.rgba);
                self.bytes += img.rgba.len();
                let texture = ctx.load_texture(path.as_str(), color, TextureOptions::LINEAR);
                ImageEntry::Ready { texture, size }
            }
            Err(err) => ImageEntry::Failed(err),
        };
        self.evict();
    }

    /// Olvida una imagen (cambió en disco): se volverá a pedir al mostrarla.
    pub fn invalidate(&mut self, path: &VaultPath) {
        if let Some(slot) = self.slots.remove(path) {
            self.bytes -= slot_bytes(&slot);
        }
    }

    pub fn clear(&mut self) {
        self.slots.clear();
        self.bytes = 0;
    }

    fn evict(&mut self) {
        while self.bytes > BUDGET_BYTES {
            let oldest = self
                .slots
                .iter()
                .filter(|(_, s)| matches!(s.entry, ImageEntry::Ready { .. }))
                .filter(|(_, s)| s.last_used.get() < self.frame)
                .min_by_key(|(_, s)| s.last_used.get())
                .map(|(p, _)| p.clone());
            let Some(path) = oldest else { break };
            self.invalidate(&path);
        }
    }
}

fn slot_bytes(slot: &Slot) -> usize {
    match &slot.entry {
        ImageEntry::Ready { size, .. } => size.x as usize * size.y as usize * 4,
        _ => 0,
    }
}
