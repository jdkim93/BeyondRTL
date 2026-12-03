//! Bridge unrelated nets at interior crossings. Work in screen coordinates so
//! the visible curve and the selectable wire use the same geometry.
use super::Line;
use eframe::egui::*;

pub(super) struct WirePath {
    pub line: Line,
    pub points: Vec<Pos2>,
    pub stroke: Stroke,
}

pub(super) fn add_bridges(wires: &mut [WirePath], radius: f32) -> Vec<(Vec<Pos2>, Stroke)> {
    let mut verticals = Vec::new();
    for wire in wires.iter() {
        for pair in wire.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a.x == b.x && a.y != b.y {
                verticals.push((a.x, a.y.min(b.y), a.y.max(b.y), wire.line));
            }
        }
    }
    verticals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut bridges = Vec::new();
    for wire in wires {
        let mut path = Vec::new();
        for pair in wire.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            path.push(a);
            if a.y != b.y || (a.x - b.x).abs() <= 2. * radius {
                continue;
            }
            let left = a.x.min(b.x);
            let right = a.x.max(b.x);
            let i = verticals.partition_point(|v| v.0 <= left + radius);
            let mut xs = Vec::new();
            for &(x, top, bottom, line) in &verticals[i..] {
                if x >= right - radius {
                    break;
                }
                if wire.line != line && top + radius < a.y && a.y < bottom && xs.last() != Some(&x)
                {
                    xs.push(x);
                }
            }
            if b.x < a.x {
                xs.reverse();
            }
            for (i, &x) in xs.iter().enumerate() {
                let mut r = radius;
                if i > 0 {
                    r = r.min((xs[i - 1] - x).abs() * 0.48);
                }
                if i + 1 < xs.len() {
                    r = r.min((xs[i + 1] - x).abs() * 0.48);
                }
                let direction = (b.x - a.x).signum();
                let arc: Vec<_> = (0..=10)
                    .map(|k| {
                        let theta = k as f32 * std::f32::consts::PI / 10.;
                        pos2(x - direction * r * theta.cos(), a.y - r * theta.sin())
                    })
                    .collect();
                path.extend_from_slice(&arc);
                bridges.push((arc, wire.stroke));
            }
        }
        if let Some(&last) = wire.points.last() {
            path.push(last);
        }
        wire.points = path;
    }
    bridges
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bridges_crossings_in_both_directions_but_not_branches_or_ends() {
        for (a, b) in [(0., 80.), (80., 0.)] {
            let wire = |id, points| WirePath {
                line: Line::Group(id),
                points,
                stroke: Stroke::NONE,
            };
            let mut wires = vec![wire(1, vec![pos2(a, 20.), pos2(b, 20.)])];
            for (id, x, top) in [(2, 20., 0.), (3, 35., 0.), (1, 50., 0.), (4, 65., 20.)] {
                wires.push(wire(id, vec![pos2(x, top), pos2(x, 40.)]));
            }
            let arcs = add_bridges(&mut wires, 5.);
            assert_eq!(arcs.len(), 2);
            assert!(arcs.iter().all(|(arc, _)| (arc[5].y - 15.).abs() < 0.001));
            assert!(wires[0]
                .points
                .windows(2)
                .all(|p| (p[1].x - p[0].x) * (b - a) >= 0.));
        }
    }
}
