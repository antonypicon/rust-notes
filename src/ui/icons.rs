//! Iconos vectoriales pintados con el `Painter` de egui.
//!
//! No dependen de fuentes con emoji/símbolos (las fuentes por defecto de egui
//! no los cubren de forma fiable), escalan a cualquier DPI y comparten un trazo
//! uniforme, lo que da una iconografía consistente. Cada icono se diseña en una
//! rejilla de 16×16 unidades que se escala al rectángulo destino.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2, epaint::PathStroke};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    SidebarLeft,
    SidebarRight,
    ChevronDown,
    ChevronRight,
    Refresh,
    ExpandAll,
    CollapseAll,
    Folder,
    FolderOpen,
    Note,
    File,
    Image,
    Close,
    Dot,
    ArrowLeft,
    ArrowRight,
    NotePlus,
    FolderPlus,
    Search,
    Warning,
    ChevronUp,
    Pencil,
    Eye,
    Replace,
}

/// Pinta `icon` centrado en `rect` (se usa el mayor cuadrado que cabe).
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let side = rect.width().min(rect.height());
    let origin = rect.center() - Vec2::splat(side / 2.0);
    let k = side / 16.0;
    let at = |x: f32, y: f32| origin + Vec2::new(x * k, y * k);
    let stroke = Stroke::new((1.3 * k).max(1.0), color);
    let line = |pts: &[(f32, f32)]| {
        let points: Vec<Pos2> = pts.iter().map(|&(x, y)| at(x, y)).collect();
        painter.add(Shape::line(points, PathStroke::from(stroke)));
    };
    let closed = |pts: &[(f32, f32)], fill: Color32| {
        let points: Vec<Pos2> = pts.iter().map(|&(x, y)| at(x, y)).collect();
        painter.add(Shape::convex_polygon(points, fill, stroke));
    };
    let frame = |painter: &Painter| {
        painter.rect_stroke(
            Rect::from_min_max(at(1.5, 2.5), at(14.5, 13.5)),
            2.0 * k,
            stroke,
            eframe::egui::StrokeKind::Middle,
        );
    };

    match icon {
        Icon::SidebarLeft => {
            frame(painter);
            line(&[(6.0, 2.5), (6.0, 13.5)]);
        }
        Icon::SidebarRight => {
            frame(painter);
            line(&[(10.0, 2.5), (10.0, 13.5)]);
        }
        Icon::ChevronDown => line(&[(4.5, 6.5), (8.0, 10.0), (11.5, 6.5)]),
        Icon::ChevronUp => line(&[(4.5, 9.5), (8.0, 6.0), (11.5, 9.5)]),
        Icon::ChevronRight => line(&[(6.5, 4.5), (10.0, 8.0), (6.5, 11.5)]),
        Icon::ExpandAll => {
            line(&[(4.5, 6.0), (8.0, 2.5), (11.5, 6.0)]);
            line(&[(4.5, 10.0), (8.0, 13.5), (11.5, 10.0)]);
        }
        Icon::CollapseAll => {
            line(&[(4.5, 2.5), (8.0, 6.0), (11.5, 2.5)]);
            line(&[(4.5, 13.5), (8.0, 10.0), (11.5, 13.5)]);
        }
        Icon::Refresh => {
            // Arco de ~290° más punta de flecha.
            let c = at(8.0, 8.0);
            let r = 5.0 * k;
            let (start, end) = (-0.35_f32, 4.7_f32);
            let n = 24;
            let pts: Vec<Pos2> = (0..=n)
                .map(|i| {
                    let a = start + (end - start) * i as f32 / n as f32;
                    c + Vec2::new(a.cos(), a.sin()) * r
                })
                .collect();
            let tip = pts[0];
            painter.add(Shape::line(pts, PathStroke::from(stroke)));
            painter.add(Shape::line(
                vec![
                    tip + Vec2::new(-3.0 * k, -0.6 * k),
                    tip,
                    tip + Vec2::new(0.6 * k, -3.0 * k),
                ],
                PathStroke::from(stroke),
            ));
        }
        Icon::Folder | Icon::FolderOpen => {
            let fill = if icon == Icon::FolderOpen {
                color.gamma_multiply(0.35)
            } else {
                Color32::TRANSPARENT
            };
            // La pestaña se dibuja aparte para que el cuerpo sea convexo.
            line(&[(1.5, 5.0), (1.5, 3.5), (6.0, 3.5), (7.5, 5.0)]);
            closed(&[(1.5, 5.0), (14.5, 5.0), (14.5, 13.0), (1.5, 13.0)], fill);
        }
        Icon::Note | Icon::File | Icon::Image => {
            closed(
                &[
                    (3.5, 1.5),
                    (9.5, 1.5),
                    (12.5, 4.5),
                    (12.5, 14.5),
                    (3.5, 14.5),
                ],
                Color32::TRANSPARENT,
            );
            match icon {
                Icon::Note => {
                    line(&[(5.5, 7.5), (10.5, 7.5)]);
                    line(&[(5.5, 10.0), (10.5, 10.0)]);
                    line(&[(5.5, 12.5), (8.5, 12.5)]);
                }
                Icon::Image => {
                    line(&[
                        (5.0, 13.0),
                        (7.0, 10.0),
                        (8.5, 11.5),
                        (9.5, 10.5),
                        (11.0, 13.0),
                    ]);
                    painter.circle_filled(at(6.5, 6.5), 1.0 * k, color);
                }
                _ => {}
            }
        }
        Icon::Close => {
            line(&[(4.5, 4.5), (11.5, 11.5)]);
            line(&[(11.5, 4.5), (4.5, 11.5)]);
        }
        Icon::Dot => {
            painter.circle_filled(at(8.0, 8.0), 3.0 * k, color);
        }
        Icon::ArrowLeft => {
            line(&[(13.0, 8.0), (3.5, 8.0)]);
            line(&[(7.5, 4.0), (3.5, 8.0), (7.5, 12.0)]);
        }
        Icon::ArrowRight => {
            line(&[(3.0, 8.0), (12.5, 8.0)]);
            line(&[(8.5, 4.0), (12.5, 8.0), (8.5, 12.0)]);
        }
        Icon::NotePlus => {
            line(&[
                (9.0, 14.5),
                (3.5, 14.5),
                (3.5, 1.5),
                (9.5, 1.5),
                (12.5, 4.5),
                (12.5, 8.5),
            ]);
            line(&[(12.5, 10.5), (12.5, 15.5)]);
            line(&[(10.0, 13.0), (15.0, 13.0)]);
        }
        Icon::FolderPlus => {
            line(&[(1.5, 5.0), (1.5, 3.5), (6.0, 3.5), (7.5, 5.0)]);
            line(&[
                (9.0, 13.0),
                (1.5, 13.0),
                (1.5, 5.0),
                (14.5, 5.0),
                (14.5, 8.5),
            ]);
            line(&[(12.5, 10.0), (12.5, 15.5)]);
            line(&[(9.75, 12.75), (15.25, 12.75)]);
        }
        Icon::Search => {
            painter.circle_stroke(at(7.0, 7.0), 4.5 * k, stroke);
            line(&[(10.5, 10.5), (14.0, 14.0)]);
        }
        Icon::Warning => {
            closed(
                &[(8.0, 2.0), (14.5, 13.5), (1.5, 13.5)],
                Color32::TRANSPARENT,
            );
            line(&[(8.0, 6.5), (8.0, 9.5)]);
            painter.circle_filled(at(8.0, 11.6), 0.9 * k, color);
        }
        Icon::Pencil => {
            closed(
                &[
                    (10.5, 2.5),
                    (13.5, 5.5),
                    (5.5, 13.5),
                    (2.5, 13.5),
                    (2.5, 10.5),
                ],
                Color32::TRANSPARENT,
            );
            line(&[(8.5, 4.5), (11.5, 7.5)]);
        }
        Icon::Eye => {
            let pts: Vec<(f32, f32)> = (0..=16)
                .map(|i| {
                    let t = i as f32 / 16.0 * std::f32::consts::TAU;
                    (8.0 + 6.5 * t.cos(), 8.0 + 4.0 * t.sin())
                })
                .collect();
            line(&pts);
            painter.circle_stroke(at(8.0, 8.0), 2.0 * k, stroke);
        }
        Icon::Replace => {
            line(&[(2.5, 5.5), (12.5, 5.5)]);
            line(&[(9.5, 2.5), (12.5, 5.5), (9.5, 8.5)]);
            line(&[(13.5, 10.5), (3.5, 10.5)]);
            line(&[(6.5, 7.5), (3.5, 10.5), (6.5, 13.5)]);
        }
    }
}
