//! Vista de grafo del área central.
//!
//! Solo pinta: el modelo y las posiciones llegan calculados de
//! `services::layout`, así que en reposo un frame no recalcula nada. Las
//! aristas se acumulan en una única malla (un cuadrilátero fino por arista)
//! para no teselar miles de líneas por separado; los nodos son círculos y
//! las etiquetas aparecen al acercarse o al pasar el ratón.

use std::collections::HashSet;

use eframe::egui::{
    self, Align2, Color32, FontId, Mesh, Pos2, Rect, RichText, Sense, Shape, Ui, Vec2,
    epaint::Vertex,
};

use super::icons::Icon;
use super::theme::Palette;
use super::widgets::icon_button;
use super::{Actions, format};
use crate::commands::Action;
use crate::graph::{GraphFilter, GraphModel, Point};
use crate::state::VaultState;

/// Con este zoom o más se muestran las etiquetas de los nodos visibles.
const LABEL_ZOOM: f32 = 0.9;
const MAX_LABELS: usize = 300;
/// Un color por grupo de etiqueta ([`crate::graph::MAX_GROUPS`]); tonos medios
/// que se leen en temas claros y oscuros y no se confunden con el acento.
const GROUP_COLORS: [Color32; crate::graph::MAX_GROUPS] = [
    Color32::from_rgb(0x4e, 0x79, 0xa7),
    Color32::from_rgb(0x59, 0xa1, 0x4f),
    Color32::from_rgb(0xe1, 0x57, 0x59),
    Color32::from_rgb(0xb0, 0x7a, 0xa1),
    Color32::from_rgb(0x76, 0xb7, 0xb2),
    Color32::from_rgb(0xed, 0xc9, 0x48),
    Color32::from_rgb(0xff, 0x9d, 0xa7),
    Color32::from_rgb(0x9c, 0x75, 0x5f),
];

/// Cámara y arrastre; estado de presentación guardado en la memoria de egui.
#[derive(Debug, Clone, Copy)]
struct Camera {
    center: Vec2,
    zoom: f32,
    /// Encuadrar todo en cada frame hasta que el usuario mueva la vista.
    auto_fit: bool,
    dragging: Option<usize>,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            center: Vec2::ZERO,
            zoom: 1.0,
            auto_fit: true,
            dragging: None,
        }
    }
}

pub fn show(ui: &mut Ui, p: &Palette, state: &VaultState, actions: &mut Actions) {
    let view = &state.graph_view;
    let id = egui::Id::unique("graph-camera");
    let mut cam: Camera = ui.data(|d| d.get_temp(id)).unwrap_or_default();

    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            if toolbar(ui, p, state, actions) {
                cam.auto_fit = true;
            }
        });

    let rect = ui.available_rect_before_wrap();
    let (Some(model), Some(positions)) = (&view.model, &view.positions) else {
        ui.allocate_rect(rect, Sense::hover());
        let message = if state.graph.is_none() {
            "Indexando…"
        } else {
            "Calculando el grafo…"
        };
        ui.put(rect, egui::Spinner::new());
        ui.painter().text(
            rect.center() + Vec2::new(0.0, 24.0),
            Align2::CENTER_TOP,
            message,
            FontId::proportional(12.0),
            p.text_faint,
        );
        return;
    };
    if model.nodes.is_empty() {
        ui.allocate_rect(rect, Sense::hover());
        let message = if view.filter.local.is_some() && model.center.is_none() {
            "Abre una nota para ver su grafo local"
        } else {
            "Ninguna nota cumple los filtros"
        };
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            message,
            FontId::proportional(13.0),
            p.text_faint,
        );
        return;
    }
    canvas(
        ui,
        p,
        rect,
        model,
        positions,
        view.generation,
        &mut cam,
        actions,
    );
    ui.data_mut(|d| d.insert_temp(id, cam));
    let moving = if view.settled {
        ""
    } else {
        " · calculando…"
    };
    ui.painter().text(
        rect.left_bottom() + Vec2::new(12.0, -10.0),
        Align2::LEFT_BOTTOM,
        format!(
            "{} notas · {} enlaces{moving}",
            format::count(model.nodes.len()),
            format::count(model.edges.len())
        ),
        FontId::proportional(11.0),
        p.text_faint,
    );
}

/// Controles de filtro. Devuelve `true` si se pidió encuadrar.
fn toolbar(ui: &mut Ui, p: &Palette, state: &VaultState, actions: &mut Actions) -> bool {
    let view = &state.graph_view;
    let filter = &view.filter;
    let mut fit = false;
    let set = |actions: &mut Actions, f: GraphFilter| actions.push(Action::SetGraphFilter(f));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if icon_button(ui, p, Icon::Close, "Cerrar el grafo (Ctrl+G)", false).clicked() {
            actions.push(Action::ToggleGraph);
        }
        for (local, label) in [(None, "Global"), (Some(1), "Local")] {
            let selected = filter.local.is_some() == local.is_some();
            if ui.selectable_label(selected, label).clicked() && !selected {
                set(
                    actions,
                    GraphFilter {
                        local,
                        ..filter.clone()
                    },
                );
            }
        }
        if let Some(depth) = filter.local {
            ui.label(RichText::new("Saltos").small().color(p.text_faint));
            for d in 1..=3 {
                if ui.selectable_label(depth == d, d.to_string()).clicked() {
                    set(
                        actions,
                        GraphFilter {
                            local: Some(d),
                            ..filter.clone()
                        },
                    );
                }
            }
        }
        ui.separator();
        let tags = state.graph.as_ref().map_or(&[][..], |g| g.tags());
        let current = filter
            .tag
            .as_deref()
            .map_or("Todas las etiquetas".to_owned(), |t| format!("#{t}"));
        egui::ComboBox::from_id_salt("graph-tag")
            .selected_text(current)
            .width(150.0)
            .height(320.0)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(filter.tag.is_none(), "Todas las etiquetas")
                    .clicked()
                {
                    set(
                        actions,
                        GraphFilter {
                            tag: None,
                            ..filter.clone()
                        },
                    );
                }
                for tag in tags {
                    let selected = filter.tag.as_deref() == Some(tag.key.as_str());
                    if ui
                        .selectable_label(selected, format!("#{}", tag.name))
                        .clicked()
                    {
                        set(
                            actions,
                            GraphFilter {
                                tag: Some(tag.key.clone()),
                                ..filter.clone()
                            },
                        );
                    }
                }
            });
        let mut folder = filter.folder.clone();
        let edit = ui.add(
            egui::TextEdit::singleline(&mut folder)
                .id_salt("graph-folder")
                .hint_text("Carpeta…")
                .desired_width(110.0),
        );
        if edit.changed() {
            set(
                actions,
                GraphFilter {
                    folder,
                    ..filter.clone()
                },
            );
        }
        let mut orphans = filter.orphans;
        if ui.checkbox(&mut orphans, "Huérfanas").changed() {
            set(
                actions,
                GraphFilter {
                    orphans,
                    ..filter.clone()
                },
            );
        }
        fit = ui
            .button("Centrar")
            .on_hover_text("Encuadrar todo el grafo")
            .clicked();
    });
    fit
}

#[allow(clippy::too_many_arguments)]
fn canvas(
    ui: &mut Ui,
    p: &Palette,
    rect: Rect,
    model: &GraphModel,
    positions: &[Point],
    generation: u64,
    cam: &mut Camera,
    actions: &mut Actions,
) {
    let response = ui.allocate_rect(rect, Sense::click_and_drag());
    let world = |q: Point| Vec2::new(q[0], q[1]);
    if cam.auto_fit {
        fit(cam, rect, positions);
    }
    let to_screen = |cam: &Camera, q: Point| rect.center() + (world(q) - cam.center) * cam.zoom;

    // ---- Entrada: zoom con la rueda alrededor del puntero.
    if let Some(pointer) = response.hover_pos() {
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
        let factor = (scroll * 0.0015).exp() * pinch;
        if (factor - 1.0).abs() > 1e-4 {
            let before = cam.center + (pointer - rect.center()) / cam.zoom;
            cam.zoom = (cam.zoom * factor).clamp(0.02, 8.0);
            cam.center = before - (pointer - rect.center()) / cam.zoom;
            cam.auto_fit = false;
        }
    }
    let radius = |degree: u32| ((3.0 + (degree as f32).sqrt() * 1.5).min(14.0) * cam.zoom).max(1.5);
    let node_at = |cam: &Camera, pointer: Pos2| {
        let mut best = None;
        let mut best_d = f32::INFINITY;
        for (i, (node, &q)) in model.nodes.iter().zip(positions).enumerate() {
            let d = to_screen(cam, q).distance(pointer);
            if d < radius(node.degree) + 4.0 && d < best_d {
                best = Some(i);
                best_d = d;
            }
        }
        best
    };
    let hovered = response
        .hover_pos()
        .and_then(|pointer| node_at(cam, pointer));

    if response.drag_started() {
        // El arrastre empieza cuando el puntero ya se movió: cuenta dónde se pulsó.
        let origin = ui.input(|i| i.pointer.press_origin());
        cam.dragging = origin.and_then(|o| node_at(cam, o));
        cam.auto_fit = false;
    }
    if response.dragged() {
        match cam.dragging {
            Some(node) => {
                if let Some(pointer) = response.interact_pointer_pos() {
                    let w = cam.center + (pointer - rect.center()) / cam.zoom;
                    actions.push(Action::PinGraphNode {
                        generation,
                        node,
                        at: Some([w.x, w.y]),
                    });
                }
            }
            None => {
                cam.center -= response.drag_delta() / cam.zoom;
                cam.auto_fit = false;
            }
        }
    }
    if response.drag_stopped()
        && let Some(node) = cam.dragging.take()
    {
        actions.push(Action::PinGraphNode {
            generation,
            node,
            at: None,
        });
    }
    if response.clicked()
        && let Some(node) = hovered
    {
        actions.push(Action::Open(model.nodes[node].path.clone()));
    }
    if response.double_clicked() && hovered.is_none() {
        cam.auto_fit = true;
    }
    if hovered.is_some() || cam.dragging.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    // ---- Pintado.
    let painter = ui.painter_at(rect);
    let focus = hovered
        .or(cam.dragging)
        .or(model.center.map(|c| c as usize));
    let neighbors: HashSet<usize> = focus
        .map(|f| model.neighbors(f as u32).map(|n| n as usize).collect())
        .unwrap_or_default();
    let dim = hovered.is_some();
    let edge_color = p.text_faint.gamma_multiply(if dim { 0.15 } else { 0.35 });
    let edge_focus = p.accent.gamma_multiply(0.8);

    let screen: Vec<Pos2> = positions.iter().map(|&q| to_screen(cam, q)).collect();
    let visible = rect.expand(20.0);
    let mut mesh = Mesh::default();
    for &(a, b) in &model.edges {
        let (a, b) = (a as usize, b as usize);
        let (sa, sb) = (screen[a], screen[b]);
        if !visible.intersects(Rect::from_two_pos(sa, sb)) {
            continue;
        }
        let touches = focus.is_some_and(|f| f == a || f == b);
        let color = if touches { edge_focus } else { edge_color };
        segment(&mut mesh, sa, sb, if touches { 1.4 } else { 0.8 }, color);
    }
    painter.add(Shape::mesh(mesh));

    let mut labels = Vec::new();
    for (i, node) in model.nodes.iter().enumerate() {
        let s = screen[i];
        let r = radius(node.degree);
        if !visible.contains(s) {
            continue;
        }
        let is_focus = Some(i) == focus;
        let near = neighbors.contains(&i);
        let group = node
            .group
            .map(|g| GROUP_COLORS[g as usize % GROUP_COLORS.len()]);
        let color = if is_focus {
            p.accent
        } else if near {
            group.unwrap_or(p.text)
        } else if dim {
            group.unwrap_or(p.text_muted).gamma_multiply(0.35)
        } else {
            group.unwrap_or(p.text_muted)
        };
        painter.circle_filled(s, r, color);
        if is_focus || near {
            labels.push((i, true));
        } else if cam.zoom >= LABEL_ZOOM {
            labels.push((i, false));
        }
    }
    // Las de foco primero; si hay demasiadas, solo esas.
    labels.sort_by_key(|&(_, important)| !important);
    for &(i, important) in labels.iter().take(MAX_LABELS) {
        if !important && labels.len() > MAX_LABELS {
            break;
        }
        let node = &model.nodes[i];
        let color = if important || !dim {
            p.text
        } else {
            p.text_faint
        };
        painter.text(
            screen[i] + Vec2::new(0.0, radius(node.degree) + 3.0),
            Align2::CENTER_TOP,
            &node.title,
            FontId::proportional(11.0),
            color,
        );
    }
    legend(&painter, p, rect, &model.groups);
    if let Some(node) = hovered {
        response.on_hover_text(model.nodes[node].path.as_str());
    }
}

/// Leyenda de los grupos de etiqueta en la esquina superior derecha.
fn legend(painter: &egui::Painter, p: &Palette, rect: Rect, groups: &[String]) {
    let font = FontId::proportional(11.0);
    let mut y = rect.top() + 12.0;
    for (name, color) in groups.iter().zip(GROUP_COLORS) {
        let text = painter.layout_no_wrap(format!("#{name}"), font.clone(), p.text_muted);
        let x = rect.right() - 12.0 - text.size().x;
        painter.circle_filled(Pos2::new(x - 9.0, y + text.size().y / 2.0), 4.0, color);
        y += text.size().y + 4.0;
        painter.galley(Pos2::new(x, y - text.size().y - 4.0), text, p.text_muted);
    }
}

/// Encuadra todas las posiciones en `rect`.
fn fit(cam: &mut Camera, rect: Rect, positions: &[Point]) {
    let Some(first) = positions.first() else {
        return;
    };
    let (mut min, mut max) = (*first, *first);
    for q in positions {
        min = [min[0].min(q[0]), min[1].min(q[1])];
        max = [max[0].max(q[0]), max[1].max(q[1])];
    }
    let size = Vec2::new(max[0] - min[0], max[1] - min[1]).max(Vec2::splat(1.0));
    cam.center = Vec2::new(min[0] + max[0], min[1] + max[1]) / 2.0;
    cam.zoom = ((rect.width() - 60.0) / size.x)
        .min((rect.height() - 60.0) / size.y)
        .clamp(0.02, 2.0);
}

/// Añade a `mesh` un segmento de `width` píxeles.
fn segment(mesh: &mut Mesh, a: Pos2, b: Pos2, width: f32, color: Color32) {
    let d = b - a;
    let len = d.length();
    if len < 0.5 {
        return;
    }
    let n = Vec2::new(-d.y, d.x) / len * (width / 2.0);
    let base = mesh.vertices.len() as u32;
    for pos in [a + n, a - n, b - n, b + n] {
        mesh.vertices.push(Vertex {
            pos,
            uv: egui::epaint::WHITE_UV,
            color,
        });
    }
    mesh.indices
        .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::VaultPath;
    use crate::graph::GraphNode;
    use std::time::{Duration, Instant};

    /// Aceptación F6: 5000 nodos y 50 000 aristas, frame en reposo (sin
    /// recalcular layout) por debajo de 16 ms incluida la teselación.
    /// En release: `cargo test --release --lib graph_frames -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn graph_frames() {
        const NODES: usize = 5_000;
        let model = GraphModel {
            nodes: (0..NODES)
                .map(|i| GraphNode {
                    path: VaultPath::parse(&format!("n{i}.md")).unwrap(),
                    title: format!("Nota {i}"),
                    degree: 10,
                    group: None,
                })
                .collect(),
            edges: (0..NODES as u32)
                .flat_map(|i| (1..=10).map(move |k| (i, (i * 31 + k * 97) % NODES as u32)))
                .filter(|(a, b)| a != b)
                .collect(),
            center: None,
            groups: Vec::new(),
        };
        let mut layout = crate::graph::Layout::new(&model, |_| None);
        let t = Instant::now();
        let mut steps = 0;
        while !layout.is_settled() {
            layout.step();
            steps += 1;
        }
        let settle = t.elapsed();
        let positions = layout.positions().to_vec();

        let ctx = egui::Context::default();
        let p = Palette::dark();
        let mut warmup = ctx.run_ui(Default::default(), |ui| {
            ui.label("calentar");
        });
        warmup.textures_delta.clear();
        let mut cam = Camera::default();
        let mut worst = Duration::ZERO;
        let mut total = Duration::ZERO;
        let frames = 30;
        for f in 0..frames {
            // Alterna vista completa y zoom cercano (con etiquetas) y un
            // puntero que se mueve sobre el grafo.
            if f == frames / 2 {
                cam.auto_fit = false;
                cam.zoom = 1.5;
            }
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
                events: vec![egui::Event::PointerMoved(Pos2::new(
                    300.0 + f as f32 * 20.0,
                    400.0,
                ))],
                ..Default::default()
            };
            let start = Instant::now();
            let mut actions = Vec::new();
            let mut out = ctx.run_ui(input, |ui| {
                let rect = ui.max_rect();
                canvas(ui, &p, rect, &model, &positions, 1, &mut cam, &mut actions);
            });
            let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
            let elapsed = start.elapsed();
            out.textures_delta.clear();
            assert!(!prims.is_empty());
            if f > 0 {
                worst = worst.max(elapsed);
                total += elapsed;
            }
        }
        println!(
            "{NODES} nodos, {} aristas: layout {steps} pasos en {settle:?}; frame medio {:?}, peor {worst:?}",
            model.edges.len(),
            total / (frames - 1),
        );
        assert!(
            worst < Duration::from_millis(16),
            "criterio de aceptación de la F6"
        );
    }
}
