//! Dominio de Rust Notes: vault, rutas seguras y modelo del árbol de archivos.
//!
//! Este módulo **no depende de egui**. Toda la lógica que vive aquí debe poder
//! probarse sin abrir una ventana.

pub mod analysis;
pub mod date;
pub mod error;
pub mod frontmatter;
pub mod fuzzy;
pub mod graph;
pub mod links;
pub mod path;
pub mod refactor;
pub mod store;
pub mod tags;
pub mod text;
pub mod text_stats;
pub mod tree;
pub mod vault;

pub use error::{PathError, VaultError};
pub use path::VaultPath;
pub use store::{DiskCheck, Fingerprint, LoadedNote, NoteStore, SaveMode, StoreError, TextFormat};
pub use text_stats::{TextStats, count_words, is_counted_word_char};
pub use tree::{EntryKind, FileTree, TreeNode, TreeStats};
pub use vault::Vault;
