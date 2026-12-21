//! Flatten dense, stationary wire geometry once for WARP. The vector paths
//! remain the authority for pointer hits, including the curved crossings.
use super::wire_bridges::WirePath;
use eframe::egui::*;

// A single active layer per editor. 4K plus the drag margin fits in
// 36 MiB of RGBA pixels. Larger views still use the vector path.
pub(super) struct Tiles(Vec<(Rect, TextureHandle)>);

impl Tiles {
    pub fn fits(size: Vec2) -> bool {
        size.min_elem() > 0. && size.max_elem() <= 16384. && size.x * size.y <= 9_437_184.
    }

    pub fn upload(ctx: &Context, image: ColorImage) -> Self {
        let limit = ctx.input(|i| i.max_texture_side).clamp(1, 2048);
        let [width, height] = image.size;
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        let load = |pixels| ctx.load_texture("wire layer", pixels, TextureOptions::NEAREST);
        if width.max(height) <= limit {
            return Self(vec![(uv, load(image))]);
        }
        let size = vec2(width as f32, height as f32);
        let mut tiles = vec![];
        for y in (0..height).step_by(limit) {
            for x in (0..width).step_by(limit) {
                let rect = Rect::from_min_max(
                    pos2(x as f32, y as f32),
                    pos2(
                        (x + limit).min(width) as f32,
                        (y + limit).min(height) as f32,
                    ),
                );
                let part = Rect::from_min_max(
                    (rect.min.to_vec2() / size).to_pos2(),
                    (rect.max.to_vec2() / size).to_pos2(),
                );
                tiles.push((part, load(image.region(&rect, None))));
            }
        }
        Self(tiles)
    }
    pub fn draw(&self, painter: &Painter, area: Rect) {
        for (part, handle) in &self.0 {
            let dst = Rect::from_min_max(
                area.min + area.size() * part.min.to_vec2(),
                area.min + area.size() * part.max.to_vec2(),
            );
            if dst.intersects(painter.clip_rect()) {
                painter.image(
                    handle.id(),
                    dst,
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    Color32::WHITE,
                );
            }
        }
    }
    #[cfg(test)]
    pub fn first_id(&self) -> TextureId {
        self.0[0].1.id()
    }
}

#[test]
fn odd_tile_edges_and_budget() {
    assert!(Tiles::fits(vec2(3968., 2288.)));
    assert!(!Tiles::fits(vec2(7680., 4320.)));
    let ctx = Context::default();
    let _ = ctx.run(
        RawInput {
            max_texture_side: Some(2048),
            ..Default::default()
        },
        |ctx| {
            let tiles = Tiles::upload(ctx, ColorImage::new([2051, 3], Color32::RED));
            assert_eq!(tiles.0.len(), 2);
            assert_eq!(tiles.0[1].1.size(), [3, 3]);
            assert_eq!(tiles.0[0].0.right(), tiles.0[1].0.left());
            assert_eq!(tiles.0[1].0.right(), 1.);
        },
    );
}

use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
};
const SIDE: usize = 384;
const EDGE: f32 = SIDE as f32;
const UPLOADS: usize = 2;
type Id = (i32, i32);
type Bounds = (Id, Id);
fn bounds(r: Rect) -> Bounds {
    let p = r.min.to_vec2() / EDGE;
    let q = r.max.to_vec2() / EDGE;
    (
        (p.x.floor() as i32, p.y.floor() as i32),
        (q.x.ceil() as i32, q.y.ceil() as i32),
    )
}
fn ids(((x, y), (u, v)): Bounds) -> impl Iterator<Item = Id> {
    (y..v).flat_map(move |j| (x..u).map(move |i| (i, j)))
}
fn offset((x, y): Id) -> Vec2 {
    vec2(x as f32, y as f32) * EDGE
}
#[derive(Clone, Copy, PartialEq)]
struct Mark(Pos2, Pos2, f32, Color32);
struct Tile {
    marks: Vec<Mark>,
    texture: Option<TextureHandle>,
}
struct Work {
    rx: mpsc::Receiver<(Id, ColorImage)>,
    cancel: Arc<AtomicBool>,
    left: usize,
}
impl Drop for Work {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
#[derive(Default)]
pub(super) struct Layer {
    key: Option<(Bounds, f32, f32, Color32)>,
    tiles: BTreeMap<Id, Tile>,
    work: Option<Work>,
}
impl Layer {
    pub fn invalidate(&mut self) {
        self.key = None;
        self.work = None;
    }
    pub fn building(&self) -> bool {
        self.work.is_some()
    }
    pub fn cancel(&mut self) {
        if self.building() {
            self.invalidate()
        }
    }
    pub fn coverage(view: Rect, scale: f32) -> Rect {
        let (a, b) = bounds(Rect::from_min_max(
            (view.min.to_vec2() * scale).to_pos2(),
            (view.max.to_vec2() * scale).to_pos2(),
        ));
        Rect::from_min_max((offset(a) / scale).to_pos2(), (offset(b) / scale).to_pos2())
    }
    // Positions are absolute physical pixels. The camera only changes which
    // tiles are required. Compare ordered draw commands, including bridge masks.
    pub fn sync(
        &mut self,
        painter: &Painter,
        view: Rect,
        zoom: f32,
        sheet: Color32,
        wires: &[WirePath],
        arcs: &[(Vec<Pos2>, Stroke)],
        junctions: &[(Color32, Pos2)],
    ) -> bool {
        let ctx = painter.ctx();
        let d = ctx.pixels_per_point();
        let rect = Rect::from_min_max(
            (view.min.to_vec2() * d).to_pos2(),
            (view.max.to_vec2() * d).to_pos2(),
        );
        let range = bounds(rect);
        let ((x, y), (u, v)) = range;
        let key = (range, zoom, d, sheet);
        if self.key == Some(key) {
            return true;
        }
        self.invalidate();
        if !Tiles::fits(rect.size())
            || ctx.input(|i| i.max_texture_side) < SIDE
            || (u - x) as i64 * (v - y) as i64 > 88
        {
            return false;
        }
        let mut jobs: BTreeMap<_, Vec<Mark>> = ids(range).map(|id| (id, vec![])).collect();
        let clip = Rect::from_min_max(offset(range.0).to_pos2(), offset(range.1).to_pos2());
        let pixel = |p: Pos2| (p.to_vec2() * (zoom * d)).to_pos2();
        let mut count = 0;
        let mut add = |a, b, r: f32, c| {
            let area = Rect::from_two_pos(a, b).expand(r + 0.5).intersect(clip);
            if area.is_positive() {
                for id in ids(bounds(area)) {
                    count += 1;
                    if count > 524288 {
                        return false;
                    }
                    jobs.get_mut(&id).unwrap().push(Mark(a, b, r, c));
                }
            }
            true
        };
        let mut path = |points: &[Pos2], stroke: Stroke| {
            points.windows(2).all(|p| {
                add(
                    pixel(p[0]),
                    pixel(p[1]),
                    stroke.width * d * 0.5,
                    stroke.color,
                )
            })
        };
        for w in wires {
            if !path(&w.points, w.stroke) {
                return false;
            }
        }
        for (arc, s) in arcs {
            if !path(arc, Stroke::new(s.width + 2., sheet)) || !path(arc, *s) {
                return false;
            }
        }
        for &(color, p) in junctions {
            if !add(pixel(p), pixel(p), (3.2 * zoom).clamp(2., 6.) * d, color) {
                return false;
            }
        }
        let mut pending = vec![];
        self.tiles = jobs
            .into_iter()
            .map(|(id, marks)| {
                let texture = self
                    .tiles
                    .remove(&id)
                    .filter(|t| t.marks == marks)
                    .and_then(|t| t.texture);
                if texture.is_none() && !marks.is_empty() {
                    pending.push((id, marks.clone()));
                }
                (id, Tile { marks, texture })
            })
            .collect();
        let left = pending.len();
        if left > 0 {
            let (tx, rx) = mpsc::sync_channel(2);
            let cancel = Arc::new(AtomicBool::new(false));
            let stop = cancel.clone();
            let ctx = ctx.clone();
            if std::thread::Builder::new()
                .name("wire tiles".into())
                .spawn(move || {
                    for (id, marks) in pending {
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        let mut image = ColorImage::new([SIDE, SIDE], Color32::TRANSPARENT);
                        let delta = offset(id);
                        for Mark(a, b, r, c) in marks {
                            if stop.load(Ordering::Relaxed) {
                                return;
                            }
                            segment(&mut image, a - delta, b - delta, r, c);
                        }
                        if tx.send((id, image)).is_err() {
                            return;
                        }
                        ctx.request_repaint();
                    }
                })
                .is_err()
            {
                return false;
            }
            self.work = Some(Work { rx, cancel, left });
        }
        self.key = Some(key);
        true
    }
    pub fn draw(&mut self, painter: &Painter, origin: Pos2) -> bool {
        if let Some(work) = &mut self.work {
            for _ in 0..UPLOADS {
                match work.rx.try_recv() {
                    Ok((id, image)) => {
                        self.tiles.get_mut(&id).unwrap().texture = Some(
                            painter
                                .ctx()
                                .load_texture("wire tile", image, TextureOptions::NEAREST),
                        );
                        work.left -= 1;
                        if work.left == 0 {
                            break;
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => return false,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.invalidate();
                        return false;
                    }
                }
            }
            if work.left > 0 {
                painter.ctx().request_repaint();
                return false;
            }
            self.work = None;
        }
        let d = painter.ctx().pixels_per_point();
        let base = (origin.to_vec2() * d).round();
        for (&id, t) in &self.tiles {
            if let Some(tex) = &t.texture {
                let r =
                    Rect::from_min_size(((base + offset(id)) / d).to_pos2(), Vec2::splat(EDGE / d));
                painter.image(
                    tex.id(),
                    r,
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    Color32::WHITE,
                );
            }
        }
        true
    }
}
// Only corners and bridge arcs are diagonal, and each is a few pixels long.
// Clip before iteration even for a wire that spans the entire design.
fn segment(image: &mut ColorImage, a: Pos2, b: Pos2, radius: f32, color: Color32) {
    let bounds = Rect::from_two_pos(a, b).expand(radius + 0.5);
    let [width, height] = image.size;
    let left = bounds.left() as usize;
    let right = (bounds.right().ceil() as usize).min(width);
    if left >= right {
        return;
    }
    let v = b - a;
    let length = v.length_sq();
    for y in bounds.top() as usize..(bounds.bottom().ceil() as usize).min(height) {
        for x in left..right {
            let p = pos2(x as f32 + 0.5, y as f32 + 0.5);
            let t = if length > 0. {
                ((p - a).dot(v) / length).clamp(0., 1.)
            } else {
                0.
            };
            let coverage = radius + 0.5 - p.distance(a + t * v);
            if coverage > 0. {
                let dst = &mut image.pixels[y * width + x];
                *dst = dst.blend(color.gamma_multiply(coverage.min(1.)));
            }
        }
    }
}

#[test]
fn clipped_crossing_and_join() {
    let mut im = ColorImage::new([9, 9], Color32::TRANSPARENT);
    segment(&mut im, pos2(-1e6, 4.5), pos2(1e6, 4.5), 1., Color32::RED);
    assert!((0..9).all(|x| im[(x, 4)] == Color32::RED));
    let p = pos2(4.5, 4.5);
    segment(&mut im, p, p, 2., Color32::BLUE);
    assert_eq!(im[(4, 4)], Color32::BLUE);
    assert_eq!(im[(0, 0)], Color32::TRANSPARENT);
}

#[test]
fn pan_edit_and_cancel_preserve_only_matching_tiles() {
    let ctx = Context::default();
    let mut layer = Layer::default();
    let mut dots = vec![
        (Color32::RED, pos2(-10., 20.)),
        (Color32::GREEN, pos2(12., 30.)),
        (Color32::BLUE, pos2(400., 20.)),
        (Color32::RED, pos2(800., 40.)),
    ];
    let view = Rect::from_min_size(pos2(-EDGE, 0.), vec2(3. * EDGE, EDGE));
    let _ = ctx.run(Default::default(), |ctx| {
        let painter = ctx.debug_painter();
        let sync = |layer: &mut Layer, r, points: &[(Color32, Pos2)]| {
            assert!(layer.sync(&painter, r, 1., Color32::WHITE, &[], &[], points))
        };
        sync(&mut layer, view, &dots);
        assert_eq!(layer.work.as_ref().unwrap().left, 3);
        layer.cancel();
        assert!(!layer.building());
        sync(&mut layer, view, &dots);
        let finish = |layer: &mut Layer| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                let before = layer.work.as_ref().unwrap().left;
                let ready = layer.draw(&painter, Pos2::ZERO);
                assert!(before - layer.work.as_ref().map_or(0, |w| w.left) <= UPLOADS);
                if ready {
                    break;
                }
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        finish(&mut layer);
        let green = layer.tiles[&(0, 0)].texture.as_ref().unwrap().id();
        let shifted = view.translate(vec2(EDGE, 0.));
        sync(&mut layer, shifted, &dots);
        assert_eq!(layer.work.as_ref().unwrap().left, 1);
        assert!(!layer.tiles.contains_key(&(-1, 0)));
        finish(&mut layer);
        dots[2].0 = Color32::YELLOW;
        layer.invalidate();
        sync(&mut layer, shifted, &dots);
        assert_eq!(layer.work.as_ref().unwrap().left, 1);
        assert!(layer.tiles[&(1, 0)].texture.is_none());
        assert_eq!(layer.tiles[&(0, 0)].texture.as_ref().unwrap().id(), green);
        finish(&mut layer);
        layer.invalidate();
        sync(&mut layer, shifted, &dots);
        assert!(!layer.building());
    });
}
