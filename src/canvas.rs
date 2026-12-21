use crate::theme::Palette;
use eframe::egui::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Grid {
    Dots,
    Lines,
    Crosses,
}

#[derive(Clone)]
struct GridCell {
    key: (usize, u32, u32, Grid, Color32),
    texture: TextureHandle,
}

pub fn draw_grid(
    painter: &Painter,
    rect: Rect,
    pan: Vec2,
    zoom: f32,
    pattern: Grid,
    colors: &Palette,
) {
    let mut spacing = 24. * zoom;
    // Keep major lines aligned. Bound point/cross density on large displays.
    let minimum = if pattern == Grid::Lines { 12. } else { 18. };
    while spacing < minimum {
        spacing *= 2.;
    }
    if pattern != Grid::Lines {
        // One repeating cell, anchored in schematic coordinates. Replacing
        // the sole entry on zoom/theme changes bounds texture memory.
        let ctx = painter.ctx();
        let side = (spacing * ctx.pixels_per_point()).round().clamp(8., 512.) as usize;
        let scale = side as f32 / spacing;
        let radius = zoom.sqrt().clamp(0.7, 1.6) * scale;
        let key = (
            side,
            radius.to_bits(),
            scale.to_bits(),
            pattern,
            colors.dots,
        );
        let id = Id::new("diagram_grid_texture");
        let texture = ctx
            .data(|data| data.get_temp::<GridCell>(id))
            .filter(|c| c.key == key)
            .unwrap_or_else(|| {
                let mut image = ColorImage::new([side, side], Color32::TRANSPARENT);
                for y in 0..side {
                    for x in 0..side {
                        let p =
                            (vec2(x as f32, y as f32) + Vec2::splat(0.5 - side as f32 * 0.5)).abs();
                        let distance = if pattern == Grid::Dots {
                            p.length() - radius
                        } else {
                            (p.min_elem() - scale * 0.5).max(p.max_elem() - radius * 2.5)
                        };
                        image[(x, y)] = colors.dots.gamma_multiply((0.5 - distance).clamp(0., 1.));
                    }
                }
                let cell = GridCell {
                    key,
                    texture: ctx.load_texture("diagram grid", image, TextureOptions::LINEAR_REPEAT),
                };
                ctx.data_mut(|data| data.insert_temp(id, cell.clone()));
                cell
            });
        let start = pos2(
            0.5 - pan.x.rem_euclid(spacing) / spacing,
            0.5 - pan.y.rem_euclid(spacing) / spacing,
        );
        painter.image(
            texture.texture.id(),
            rect,
            Rect::from_min_size(start, rect.size() / spacing),
            Color32::WHITE,
        );
    } else {
        for (step, color) in [(spacing, colors.grid), (spacing * 4., colors.major)] {
            let stroke = Stroke::new(1., color);
            let mut x = rect.left() + pan.x.rem_euclid(step);
            while x < rect.right() {
                painter.vline(x, rect.y_range(), stroke);
                x += step;
            }
            let mut y = rect.top() + pan.y.rem_euclid(step);
            while y < rect.bottom() {
                painter.hline(rect.x_range(), y, stroke);
                y += step;
            }
        }
    }
}
/// Walk coincident segments, allowing one path to have extra collinear vertices.
pub fn branch_point(a: &[Pos2], b: &[Pos2]) -> Option<Pos2> {
    let mut pos = *a.first()?;
    if Some(&pos) != b.first() {
        return None;
    }
    let start = pos;
    let (mut i, mut j) = (1, 1);
    while i < a.len() && j < b.len() {
        let (da, db) = (a[i] - pos, b[j] - pos);
        if da.length_sq() < 0.000001 {
            i += 1;
            continue;
        }
        if db.length_sq() < 0.000001 {
            j += 1;
            continue;
        }
        if da.normalized().dot(db.normalized()) < 0.99999 {
            return (pos != start).then_some(pos);
        }
        if da.length_sq() < db.length_sq() {
            pos = a[i];
            i += 1;
        } else {
            pos = b[j];
            j += 1;
        }
    }
    None
}
pub fn rounded_route(corners: &[Pos2], radius: f32) -> Vec<Pos2> {
    let mut points = corners.to_vec();
    points.dedup();
    let mut out = vec![points[0]];
    for triplet in points.windows(3) {
        let [a, b, c] = [triplet[0], triplet[1], triplet[2]];
        let cut = radius.min(a.distance(b) * 0.5).min(b.distance(c) * 0.5);
        let start = b + (a - b).normalized() * cut;
        let end = b + (c - b).normalized() * cut;
        out.push(start);
        for n in 1..=4 {
            let t = n as f32 / 4.;
            out.push(start.lerp(b, t).lerp(b.lerp(end, t), t));
        }
    }
    out.push(*points.last().unwrap());
    out
}

/// The return path exits right and enters left. When the blocks are vertically
/// separated, the horizontal leg fits in the gap between them.
pub fn route(
    a: Pos2,
    b: Pos2,
    zoom: f32,
    lane: Option<f32>,
    blocks: Option<(Rect, Rect)>,
) -> Vec<Pos2> {
    let dx = 12. * zoom;
    let mut path = if b.x >= a.x + 2. * dx {
        let mid = lane.unwrap_or((a.x + b.x) * 0.5);
        vec![a, pos2(mid, a.y), pos2(mid, b.y), b]
    } else {
        let (src, dst) = blocks.unwrap_or((Rect::from_min_max(a, a), Rect::from_min_max(b, b)));
        let top = src.top().min(dst.top()) - 2. * dx;
        let bottom = src.bottom().max(dst.bottom()) + 2. * dx;
        let y = if src.bottom() + dx < dst.top() {
            (src.bottom() + dst.top()) * 0.5
        } else if dst.bottom() + dx < src.top() {
            (dst.bottom() + src.top()) * 0.5
        } else if a.y + b.y < top + bottom {
            top
        } else {
            bottom
        };
        vec![
            a,
            a + vec2(dx, 0.),
            pos2(a.x + dx, y),
            pos2(b.x - dx, y),
            b - vec2(dx, 0.),
            b,
        ]
    };
    path.dedup();
    let mut simplified: Vec<Pos2> = Vec::new();
    for p in path {
        while let [.., a, b] = simplified.as_slice() {
            let (ab, bp) = (*b - *a, p - *b);
            if (ab.x == 0. && bp.x == 0. || ab.y == 0. && bp.y == 0.) && ab.dot(bp) >= 0. {
                simplified.pop();
            } else {
                break;
            }
        }
        simplified.push(p);
    }
    simplified
}

pub fn label_anchor(path: &[Pos2]) -> Pos2 {
    path.windows(2)
        .max_by(|a, b| a[0].distance_sq(a[1]).total_cmp(&b[0].distance_sq(b[1])))
        .map_or(path[0], |s| s[0].lerp(s[1], 0.5))
}

/// Screen-space hit area, independent of stroke width and viewport zoom.
pub const WIRE_HIT_RADIUS: f32 = 10.;
pub fn wire_distance(path: &[Pos2], mouse: Pos2) -> f32 {
    path.windows(2)
        .map(|s| {
            let delta = s[1] - s[0];
            let t = ((mouse - s[0]).dot(delta) / delta.length_sq().max(0.0001)).clamp(0., 1.);
            (s[0] + delta * t).distance(mouse)
        })
        .fold(f32::INFINITY, f32::min)
}

/// Keep the horizontal position of existing trunks when another block moves.
/// Keys and distances are in schematic coordinates, independent of pan and zoom.
#[derive(Default)]
pub struct Lanes {
    columns: std::collections::BTreeMap<u32, LaneColumn>,
}
#[derive(Default)]
struct LaneColumn {
    left: f32,
    drivers: std::collections::BTreeMap<crate::model::End, f32>,
}

impl Lanes {
    pub fn update(&mut self, wires: impl Iterator<Item = (crate::model::End, f32, f32)>) {
        use std::collections::{BTreeMap, BTreeSet};
        let mut channels = BTreeMap::new();
        for (driver, start, right) in wires {
            if right - start < 24. {
                continue;
            }
            let (left, drivers) = channels
                .entry(right.to_bits())
                .or_insert_with(|| (start, BTreeSet::new()));
            *left = left.max(start);
            drivers.insert(driver);
        }
        self.columns.retain(|key, _| channels.contains_key(key));
        for (key, (left, drivers)) in channels {
            let column = self.columns.entry(key).or_default();
            if left == column.left && column.drivers.keys().eq(drivers.iter()) {
                continue;
            }
            column.left = left;
            let right = f32::from_bits(key);
            column
                .drivers
                .retain(|id, x| drivers.contains(id) && *x > left && *x < right);
            if column.drivers.is_empty() {
                let spacing = (right - left) / (drivers.len() + 1) as f32;
                for (n, driver) in drivers.into_iter().enumerate() {
                    column
                        .drivers
                        .insert(driver, left + (n + 1) as f32 * spacing);
                }
                continue;
            }
            let mut used: Vec<_> = column.drivers.values().copied().collect();
            used.extend([left, right]);
            used.sort_by(f32::total_cmp);
            for id in drivers {
                if column.drivers.contains_key(&id) {
                    continue;
                }
                let (i, gap) = used
                    .windows(2)
                    .enumerate()
                    .max_by(|(_, a), (_, b)| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))
                    .unwrap();
                let x = (gap[0] + gap[1]) * 0.5;
                used.insert(i + 1, x);
                column.drivers.insert(id, x);
            }
        }
    }
    pub fn get(&self, right: f32, driver: crate::model::End) -> Option<f32> {
        self.columns
            .get(&right.to_bits())?
            .drivers
            .get(&driver)
            .copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::End;

    #[test]
    fn moving_one_receiver_preserves_other_trunks() {
        let a = End {
            instance: 1,
            port: 2,
        };
        let b = End {
            instance: 1,
            port: 3,
        };
        let c = End {
            instance: 1,
            port: 4,
        };
        let mut lanes = Lanes::default();
        lanes.update([(a, 0., 100.), (b, 0., 100.)].into_iter());
        let before = lanes.get(100., b).unwrap();
        lanes.update([(a, 0., 110.), (b, 0., 100.), (c, 0., 100.)].into_iter());
        assert_eq!(lanes.get(100., b), Some(before));
        assert_ne!(lanes.get(100., c), Some(before));
        assert!(lanes.get(100., a).is_none());
    }

    #[test]
    fn feedback_uses_gap_and_label_follows_longest_segment() {
        let src = Rect::from_min_size(pos2(175., 0.), vec2(50., 50.));
        let dst = Rect::from_min_size(pos2(0., 100.), vec2(50., 50.));
        let path = route(
            src.right_center(),
            dst.left_center(),
            1.,
            None,
            Some((src, dst)),
        );
        let label = label_anchor(&path);
        assert_eq!(label.y, 75.);
        assert!(wire_distance(&path, label + vec2(0., 9.)) < WIRE_HIT_RADIUS);
        assert!(wire_distance(&path, label + vec2(0., 11.)) > WIRE_HIT_RADIUS);
        let straight = route(pos2(0., 0.), pos2(90., 0.), 1., Some(20.), None);
        assert_eq!(straight, [pos2(0., 0.), pos2(90., 0.)]);
    }
}
