//! World-space wire geometry shared by painting and pointer hit testing.
use super::Line;
use eframe::egui::*;

#[derive(Clone, PartialEq)]
pub(super) struct WirePath {
    pub line: Line,
    pub points: Vec<Pos2>,
    pub stroke: Stroke,
}

// Cache a single sheet in world coordinates. Comparing the actual routed
// polylines also handles undo, folding, recoloring and rerouted obstacles.
#[derive(Default)]
pub(super) struct Cache {
    routes: Vec<WirePath>,
    detail: Option<Detail>,
    junctions: Vec<(Color32, Pos2)>,
    restore_at: Option<f64>,
    #[cfg(feature = "software")]
    layer: Option<super::wire_raster::Layer>,
    #[cfg(feature = "software")]
    preview: Option<Preview>,
}

// WARP pays for every overlapping segment. During a middle drag, flatten
// opaque orthogonal wires once into a bounded, overscanned texture.
#[cfg(feature = "software")]
struct Preview {
    zoom: f32,
    area: Rect,
    texture: super::wire_raster::Tiles,
}

#[cfg(feature = "software")]
impl Preview {
    fn make(
        ctx: &Context,
        view: Rect,
        zoom: f32,
        wires: &[WirePath],
        junctions: &[(Color32, Pos2)],
    ) -> Option<Self> {
        let size = view.size().ceil() + Vec2::splat(128.);
        if !view.is_positive() || !super::wire_raster::Tiles::fits(size) {
            return None;
        }
        let area = Rect::from_min_size(view.min - Vec2::splat(64.), size);
        let [width, height] = [size.x as usize, size.y as usize];
        let mut image = ColorImage::new([width, height], Color32::TRANSPARENT);
        let pixel = |p: Pos2| (p.to_vec2() * zoom - area.min.to_vec2()).to_pos2();
        for wire in wires {
            if wire.stroke.color.a() != 255 {
                return None;
            }
            for pair in wire.points.windows(2) {
                let (a, b) = (pixel(pair[0]), pixel(pair[1]));
                if a.x != b.x && a.y != b.y {
                    return None;
                }
                let r = Rect::from_two_pos(a, b).expand(wire.stroke.width * 0.5);
                let left = (r.left().round() as usize).min(width);
                let right = (r.right().round() as usize).min(width);
                if left >= right {
                    continue;
                }
                for row in r.top().round() as usize..(r.bottom().round() as usize).min(height) {
                    image.pixels[row * width + left..row * width + right].fill(wire.stroke.color);
                }
            }
        }
        let r = (3.2 * zoom).clamp(2., 6.);
        for &(color, p) in junctions {
            let rect = Rect::from_center_size(pixel(p), Vec2::splat(2. * r));
            let left = (rect.left().round() as usize).min(width);
            let right = (rect.right().round() as usize).min(width);
            for y in rect.top().round() as usize..(rect.bottom().round() as usize).min(height) {
                image.pixels[y * width + left..y * width + right].fill(color);
            }
        }
        let texture = super::wire_raster::Tiles::upload(ctx, image);
        Some(Self {
            zoom,
            area,
            texture,
        })
    }
}
struct Detail {
    area: Rect,
    bridges: bool,
    wires: Vec<WirePath>,
    arcs: Vec<(Vec<Pos2>, Stroke)>,
}

impl Cache {
    pub fn update(&mut self, routes: Vec<WirePath>) {
        if self.routes == routes {
            return;
        }
        self.detail = None;
        #[cfg(feature = "software")]
        {
            self.preview = None;
            if routes.len() < 200 {
                self.layer = None;
            } else if let Some(l) = &mut self.layer {
                l.invalidate();
            }
        }
        self.junctions.clear();
        let mut branches = std::collections::BTreeMap::new();
        for wire in &routes {
            if let Line::Signal(src) = wire.line {
                branches
                    .entry((src.instance, src.port))
                    .or_insert_with(Vec::new)
                    .push(wire);
            }
        }
        for mut paths in branches.into_values() {
            paths.sort_unstable_by(|a, b| {
                let key = |p: &Pos2| (p.x.to_bits(), p.y.to_bits());
                a.points.iter().map(key).cmp(b.points.iter().map(key))
            });
            for pair in paths.windows(2) {
                if let Some(p) = super::branch_point(&pair[0].points, &pair[1].points) {
                    self.junctions.push((pair[0].stroke.color, p));
                }
            }
        }
        self.routes = routes;
    }

    fn prepare(&mut self, view: Rect, bridges: bool) -> &Detail {
        if !self
            .detail
            .as_ref()
            .is_some_and(|d| d.bridges == bridges && d.area.contains_rect(view))
        {
            // Include neighboring crossings so a small pan cannot change arc spacing.
            let area = view.expand(128.);
            let mut wires: Vec<_> = self
                .routes
                .iter()
                .filter(|w| visible(&w.points, area.expand(20.)))
                .map(|w| WirePath {
                    points: super::rounded_route(&w.points, 5.),
                    ..*w
                })
                .collect();
            let arcs = if bridges {
                add_bridges(&mut wires, 5., area.expand(10.))
            } else {
                vec![]
            };
            #[cfg(feature = "software")]
            {
                if let Some(l) = &mut self.layer {
                    l.invalidate();
                }
            }
            self.detail = Some(Detail {
                area,
                bridges,
                wires,
                arcs,
            });
        }
        self.detail.as_ref().unwrap()
    }

    fn settling(&mut self, ctx: &Context, moving: bool) -> bool {
        let now = ctx.input(|i| i.time);
        if moving {
            self.restore_at = Some(now + 0.12);
            return false;
        }
        if let Some(deadline) = self.restore_at.take() {
            if now < deadline {
                self.restore_at = Some(deadline);
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(deadline - now));
                return true;
            }
        }
        false
    }

    // True if the layer also painted its junctions.
    pub fn paint(
        &mut self,
        painter: &Painter,
        origin: Pos2,
        zoom: f32,
        moving: bool,
        panning: bool,
        sheet: Color32,
        pointer: Option<Pos2>,
        hits: &mut Vec<(f32, Line)>,
    ) -> bool {
        let settling = self.settling(painter.ctx(), moving);
        #[cfg(feature = "software")]
        if moving {
            if let Some(l) = &mut self.layer {
                l.cancel();
            }
        }
        #[cfg(feature = "software")]
        if (panning || (settling && self.preview.is_some())) && self.routes.len() >= 200 {
            let view = painter.clip_rect().translate(-origin.to_vec2());
            if !self
                .preview
                .as_ref()
                .is_some_and(|p| p.zoom == zoom && p.area.contains_rect(view))
            {
                self.preview =
                    Preview::make(painter.ctx(), view, zoom, &self.routes, &self.junctions);
            }
            if let Some(p) = &self.preview {
                p.texture.draw(painter, p.area.translate(origin.to_vec2()));
                Self::hit_test(&self.routes, pointer, origin, zoom, hits);
                return true;
            }
        } else if moving {
            self.preview = None;
        }
        #[cfg(not(feature = "software"))]
        let _ = panning;
        let clip = painter.clip_rect().expand(super::WIRE_HIT_RADIUS + 6.);
        let world = |p: Pos2| ((p - origin) / zoom).to_pos2();
        let view = Rect::from_min_max(world(clip.min), world(clip.max)).expand(6.);
        let screen = |p: Pos2| origin + p.to_vec2() * zoom;
        let pixels = zoom * painter.ctx().pixels_per_point();
        let detailed = !moving && !settling && pixels >= 0.20;
        if detailed {
            #[cfg(feature = "software")]
            let view = super::wire_raster::Layer::coverage(view, pixels);
            self.prepare(view, pixels >= 0.40);
        }
        let (wires, arcs) = match self.detail.as_ref().filter(|_| detailed) {
            Some(d) => (d.wires.as_slice(), d.arcs.as_slice()),
            None => (self.routes.as_slice(), &[][..]),
        };
        #[cfg(feature = "software")]
        if !moving && !settling && (self.routes.len() >= 200 || arcs.len() >= 48) {
            let region = painter.clip_rect().translate(-origin.to_vec2());
            let layer = self.layer.get_or_insert_with(Default::default);
            if layer.sync(painter, region, zoom, sheet, wires, arcs, &self.junctions) {
                if layer.draw(painter, origin) {
                    self.preview = None;
                    Self::hit_test(wires, pointer, origin, zoom, hits);
                    return true;
                }
                if layer.building() {
                    if !self
                        .preview
                        .as_ref()
                        .is_some_and(|p| p.zoom == zoom && p.area.contains_rect(region))
                    {
                        self.preview = Preview::make(
                            painter.ctx(),
                            region,
                            zoom,
                            &self.routes,
                            &self.junctions,
                        );
                    }
                    if let Some(p) = &self.preview {
                        p.texture.draw(painter, p.area.translate(origin.to_vec2()));
                        Self::hit_test(&self.routes, pointer, origin, zoom, hits);
                        return true;
                    }
                }
            }
        }
        #[cfg(feature = "software")]
        if !moving {
            self.preview = None;
        }
        let mut preview = Mesh::default();
        for wire in wires {
            if !visible(&wire.points, view) {
                continue;
            }
            let points: Vec<_> = wire.points.iter().copied().map(screen).collect();
            if let Some(mouse) = pointer {
                let d = super::wire_distance(&points, mouse);
                if d <= super::WIRE_HIT_RADIUS {
                    hits.push((d, wire.line));
                }
            }
            // Orthogonal preview segments need only two triangles each.
            // Keep stroke widths and drawing order, including selected nets.
            if (moving || settling)
                && points
                    .windows(2)
                    .all(|p| p[0].x == p[1].x || p[0].y == p[1].y)
            {
                for p in points.windows(2) {
                    let r = Rect::from_two_pos(p[0], p[1])
                        .expand(wire.stroke.width * 0.5)
                        .intersect(clip);
                    if r.is_positive() {
                        preview.add_colored_rect(r, wire.stroke.color);
                    }
                }
            } else {
                if !preview.is_empty() {
                    painter.add(Shape::mesh(std::mem::take(&mut preview)));
                }
                painter.add(Shape::line(points, wire.stroke));
            }
        }
        if !preview.is_empty() {
            painter.add(Shape::mesh(preview));
        }
        for (arc, stroke) in arcs {
            if !view.contains(arc[0]) {
                continue;
            }
            let pts: Vec<_> = arc.iter().copied().map(screen).collect();
            painter.add(Shape::line(
                pts.clone(),
                Stroke::new(stroke.width + 2., sheet),
            ));
            painter.add(Shape::line(pts, *stroke));
        }
        false
    }

    #[cfg(feature = "software")]
    fn hit_test(
        wires: &[WirePath],
        pointer: Option<Pos2>,
        origin: Pos2,
        zoom: f32,
        hits: &mut Vec<(f32, Line)>,
    ) {
        if let Some(mouse) = pointer {
            let m = ((mouse - origin) / zoom).to_pos2();
            let area = Rect::from_center_size(m, Vec2::splat(2. * super::WIRE_HIT_RADIUS / zoom));
            for wire in wires {
                if visible(&wire.points, area) {
                    let d = super::wire_distance(&wire.points, m) * zoom;
                    if d <= super::WIRE_HIT_RADIUS {
                        hits.push((d, wire.line));
                    }
                }
            }
        }
    }

    pub fn junctions(&self) -> &[(Color32, Pos2)] {
        &self.junctions
    }
}

// An entire segment can cross the viewport with both endpoints off screen.
fn visible(path: &[Pos2], area: Rect) -> bool {
    path.windows(2)
        .any(|p| area.intersects(Rect::from_two_pos(p[0], p[1])))
}

fn add_bridges(wires: &mut [WirePath], radius: f32, area: Rect) -> Vec<(Vec<Pos2>, Stroke)> {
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
                if !area.contains(pos2(x, a.y)) {
                    continue;
                }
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
    fn motion_postpones_crossings_and_restores_hit_geometry() {
        let ctx = Context::default();
        let mut cache = Cache::default();
        cache.update(vec![
            WirePath {
                line: Line::Group(1),
                points: vec![pos2(5., 40.), pos2(85., 40.)],
                stroke: Stroke::new(2., Color32::RED),
            },
            WirePath {
                line: Line::Group(2),
                points: vec![pos2(40., 5.), pos2(40., 85.)],
                stroke: Stroke::new(2., Color32::BLUE),
            },
        ]);
        for (t, drag, restored) in [
            (0., true, false),
            (0.05, false, false),
            (0.08, true, false),
            (0.15, false, false),
            (0.25, false, true),
        ] {
            let mut hits = Vec::new();
            let _ = ctx.run(
                RawInput {
                    time: Some(t),
                    ..Default::default()
                },
                |ctx| {
                    cache.paint(
                        &ctx.debug_painter(),
                        Pos2::ZERO,
                        1.,
                        drag,
                        drag,
                        Color32::WHITE,
                        Some(pos2(40., 35.)),
                        &mut hits,
                    );
                },
            );
            assert_eq!(cache.detail.is_some(), restored);
            let distance = hits.iter().find(|(_, l)| *l == Line::Group(1)).unwrap().0;
            assert!((distance - if restored { 0. } else { 5. }).abs() < 0.01);
        }
    }
    #[cfg(feature = "software")]
    #[test]
    fn preview_is_selectable_during_restore_and_released_afterwards() {
        let mut cache = Cache::default();
        let ctx = Context::default();
        let routes = |y| {
            (0..200)
                .map(|id| WirePath {
                    line: Line::Group(id),
                    points: vec![pos2(-400., y), pos2(600., y)],
                    stroke: Stroke::new(2., Color32::RED),
                })
                .collect()
        };
        cache.update(routes(10.));
        let mut first = None;
        for (step, dx) in [0., 10., 200., 205., 210., 210.].into_iter().enumerate() {
            let mut hits = vec![];
            let _ = ctx.run(
                RawInput {
                    time: Some(if step == 5 { 1. } else { step as f64 * 0.02 }),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320., 240.))),
                    ..Default::default()
                },
                |ctx| {
                    let pan = step < 4;
                    cache.paint(
                        &ctx.debug_painter(),
                        pos2(dx, 0.),
                        1.,
                        pan,
                        pan,
                        Color32::WHITE,
                        (!pan).then_some(pos2(20., 12.)),
                        &mut hits,
                    );
                },
            );
            let id = cache.preview.as_ref().map(|p| p.texture.first_id());
            match step {
                0 => {
                    assert!(id.is_some());
                    first = id;
                }
                1 => assert_eq!(first, id),
                2 => {
                    assert_ne!(first, id);
                    cache.update(routes(12.));
                    assert!(cache.preview.is_none());
                }
                3 => assert!(id.is_some()),
                4 => {
                    assert!(id.is_some());
                    assert_eq!(hits.len(), 200);
                }
                _ => {
                    assert!(cache.layer.is_some());
                    assert_eq!(id.is_some(), cache.layer.as_ref().unwrap().building());
                    assert_eq!(hits.len(), 200);
                }
            }
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while cache.preview.is_some() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320., 240.))),
                    ..Default::default()
                },
                |ctx| {
                    assert!(cache.paint(
                        &ctx.debug_painter(),
                        pos2(210., 0.),
                        1.,
                        false,
                        false,
                        Color32::WHITE,
                        None,
                        &mut vec![]
                    ));
                },
            );
        }
        assert!(!cache.layer.as_ref().unwrap().building());
        cache.update(routes(15.));
        assert!(!cache.layer.as_ref().is_some_and(|l| l.building()));
    }
    #[test]
    fn pan_reuses_geometry_until_route_or_detail_changes() {
        let routes = |x| {
            vec![
                WirePath {
                    line: Line::Group(1),
                    points: vec![pos2(-500., 10.), pos2(500., 10.)],
                    stroke: Stroke::NONE,
                },
                WirePath {
                    line: Line::Group(2),
                    points: vec![pos2(x, -500.), pos2(x, 500.)],
                    stroke: Stroke::NONE,
                },
            ]
        };
        let view = Rect::from_min_size(Pos2::ZERO, vec2(20., 20.));
        let mut cache = Cache::default();
        cache.update(routes(10.));
        let first = cache.prepare(view, true);
        assert_eq!(first.arcs.len(), 1);
        let area = first.area;
        cache.update(routes(10.));
        assert_eq!(cache.prepare(view.translate(vec2(5., 0.)), true).area, area);
        assert!(cache.prepare(view, false).arcs.is_empty());
        assert_eq!(cache.prepare(view, true).arcs.len(), 1);
        cache.update(routes(400.));
        assert!(cache.prepare(view, true).arcs.is_empty());
        assert_eq!(
            cache
                .prepare(view.translate(vec2(390., 0.)), true)
                .arcs
                .len(),
            1
        );
    }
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
            let arcs = add_bridges(&mut wires, 5., Rect::EVERYTHING);
            assert_eq!(arcs.len(), 2);
            assert!(arcs.iter().all(|(arc, _)| (arc[5].y - 15.).abs() < 0.001));
            assert!(wires[0]
                .points
                .windows(2)
                .all(|p| (p[1].x - p[0].x) * (b - a) >= 0.));
        }
    }
}
