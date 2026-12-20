//! Grafo de conocimiento (Fase 6): modelo filtrado y distribución de
//! fuerzas. Sin egui: el pintado está en `ui::graph_view` y el cálculo del
//! layout corre en un hilo (`services::layout`).

pub mod layout;
pub mod model;

pub use layout::{Layout, Point};
pub use model::{GraphFilter, GraphModel, GraphNode, MAX_GROUPS};
