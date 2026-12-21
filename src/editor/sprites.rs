//! Software renderer: one shared sheet of reusable rounded backgrounds
//! and monochrome labels. Flush new rows together at the end of a pass.
use eframe::egui::*;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
const SIDE: usize = 1024;
#[derive(Hash, Eq, PartialEq)]
enum Key {
    Label(String, u32, bool),
    Panel(usize, Color32, Option<Color32>),
}
#[derive(Clone, Copy)]
struct Sprite {
    uv: Rect,
    size: Vec2,
    shift: Vec2,
}
struct Atlas {
    texture: TextureHandle,
    pixels: ColorImage,
    entries: HashMap<Key, Sprite>,
    next: [usize; 2],
    height: usize,
    dirty: usize,
    dpi: f32,
    last: u64,
    full: bool,
}
type Shared = Arc<Mutex<Option<Atlas>>>;
fn atlas(ctx: &Context) -> Shared {
    let id = Id::new("diagram sprites");
    if let Some(a) = ctx.data(|d| d.get_temp::<Shared>(id)) {
        return a;
    }
    let cache = Shared::default();
    ctx.data_mut(|d| d.insert_temp(id, cache.clone()));
    let shared = cache.clone();
    ctx.on_end_pass(
        "diagram sprites",
        Arc::new(move |ctx| {
            let now = ctx.cumulative_pass_nr();
            let mut slot = shared.lock().unwrap();
            if let Some(a) = slot.as_mut() {
                if now.saturating_sub(a.last) > 120 {
                    *slot = None;
                    return;
                }
                if a.dirty < a.height {
                    let rows = ColorImage {
                        size: [SIDE, a.height - a.dirty],
                        pixels: a.pixels.pixels[a.dirty * SIDE..a.height * SIDE].to_vec(),
                    };
                    a.texture
                        .set_partial([0, a.dirty], rows, TextureOptions::NEAREST);
                    a.dirty = SIDE;
                }
            }
        }),
    );
    cache
}
fn sprite(
    ctx: &Context,
    key: Key,
    make: impl FnOnce(f32) -> Option<(ColorImage, Vec2)>,
) -> Option<(TextureId, Sprite)> {
    let d = ctx.pixels_per_point();
    let now = ctx.cumulative_pass_nr();
    let cache = atlas(ctx);
    let mut slot = cache.lock().unwrap();
    // Recycle a full sheet only after a pause in use, never while drawing it.
    if slot
        .as_ref()
        .is_some_and(|a| a.dpi != d || (a.full && now.saturating_sub(a.last) > 1))
    {
        *slot = None;
    }
    if slot.is_none() && ctx.input(|i| i.max_texture_side) < SIDE {
        return None;
    }
    let a = slot.get_or_insert_with(|| {
        let pixels = ColorImage::new([SIDE, SIDE], Color32::TRANSPARENT);
        Atlas {
            texture: ctx.load_texture("diagram sprites", pixels.clone(), TextureOptions::NEAREST),
            pixels,
            entries: HashMap::new(),
            next: [0, 0],
            height: 0,
            dirty: SIDE,
            dpi: d,
            last: now,
            full: false,
        }
    });
    a.last = now;
    if let Some(s) = a.entries.get(&key) {
        return Some((a.texture.id(), *s));
    }
    if a.full || a.entries.len() >= 4096 {
        return None;
    }
    let (image, shift) = make(d)?;
    let [w, h] = image.size;
    let [mut x, mut y] = a.next;
    if x + w > SIDE {
        x = 0;
        y = a.height;
    }
    if y + h > SIDE || w > SIDE {
        a.full = true;
        return None;
    }
    for j in 0..h {
        let i = (y + j) * SIDE + x;
        a.pixels.pixels[i..i + w].copy_from_slice(&image.pixels[j * w..(j + 1) * w]);
    }
    a.dirty = a.dirty.min(y);
    a.height = a.height.max(y + h);
    a.next = [x + w, y];
    let size = vec2(w as f32, h as f32);
    let uv = Rect::from_min_size(pos2(x as f32, y as f32) / SIDE as f32, size / SIDE as f32);
    let s = Sprite {
        uv,
        size: size / d,
        shift,
    };
    a.entries.insert(key, s);
    Some((a.texture.id(), s))
}

pub(super) fn label(
    p: &Painter,
    pos: Pos2,
    align: Align2,
    text: &str,
    font: FontId,
    color: Color32,
) -> bool {
    if text.is_empty() || text.len() > 256 || text.contains('\n') {
        return false;
    }
    let ctx = p.ctx();
    let d = ctx.pixels_per_point();
    let galley = p.layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE);
    let start = align.anchor_size(pos, galley.size()).min;
    if !galley
        .mesh_bounds
        .translate(start.to_vec2())
        .intersects(p.clip_rect())
    {
        return true;
    }
    let key = Key::Label(
        text.to_owned(),
        font.size.to_bits(),
        font.family == FontFamily::Monospace,
    );
    let Some((id, s)) = sprite(ctx, key, |d| {
        let bounds = galley.mesh_bounds;
        let size = (bounds.size() * d).round();
        if size.min_elem() < 1. || size.x > 512. || size.y > 96. {
            return None;
        }
        let mut im = ColorImage::new([size.x as usize, size.y as usize], Color32::TRANSPARENT);
        let source = ctx.fonts(|f| f.texture_atlas());
        let source = source.lock();
        let atlas = source.image();
        for g in &galley.rows.first()?.glyphs {
            let uv = g.uv_rect;
            let delta = ((g.pos + uv.offset - bounds.min) * d).round();
            for y in uv.min[1]..uv.max[1] {
                for x in uv.min[0]..uv.max[0] {
                    let i = delta.x as usize + (x - uv.min[0]) as usize;
                    let j = delta.y as usize + (y - uv.min[1]) as usize;
                    if i >= im.width() || j >= im.height() {
                        return None;
                    }
                    let alpha = (atlas.pixels[y as usize * atlas.width() + x as usize].powf(0.55)
                        * 255.)
                        .round() as u8;
                    im[(i, j)] = im[(i, j)].blend(Color32::from_white_alpha(alpha));
                }
            }
        }
        Some((im, bounds.min.to_vec2()))
    }) else {
        return false;
    };
    let dest = Rect::from_min_size(
        ((start.to_vec2() * d).round() / d + s.shift).to_pos2(),
        s.size,
    );
    p.image(id, dest, s.uv, color);
    true
}

// Stretch only the straight portions. The rounded corners stay at 1:1.
pub(super) fn panel(
    p: &Painter,
    r: Rect,
    radius: u8,
    fill: Color32,
    edge: Option<Color32>,
) -> bool {
    let d = p.ctx().pixels_per_point();
    let rad = (radius as f32 * d).round() as usize;
    let m = rad + (d.ceil() as usize);
    let side = 2 * m + 1;
    if side > 128 || r.size().min_elem() * d < side as f32 {
        return false;
    }
    let Some((id, s)) = sprite(p.ctx(), Key::Panel(rad, fill, edge), |_| {
        let mut im = ColorImage::new([side, side], Color32::TRANSPARENT);
        for y in 0..side {
            for x in 0..side {
                let corner = if edge.is_none() && y >= m {
                    0.
                } else {
                    rad as f32
                };
                let q =
                    vec2(x.min(side - 1 - x) as f32, y.min(side - 1 - y) as f32) + Vec2::splat(0.5);
                let v = Vec2::splat(corner) - q;
                let dist = corner - v.max(Vec2::ZERO).length() - v.max_elem().min(0.);
                let c = if let Some(line) = edge {
                    fill.blend(line.gamma_multiply((d + 0.5 - dist).clamp(0., 1.)))
                } else {
                    fill
                };
                im[(x, y)] = c.gamma_multiply((dist + 0.5).clamp(0., 1.));
            }
        }
        Some((im, Vec2::ZERO))
    }) else {
        return false;
    };
    let knots = |a: f32, b: f32, k: f32| [a, a + k, b - k, b];
    let xs = knots(r.left(), r.right(), m as f32 / d);
    let ys = knots(r.top(), r.bottom(), m as f32 / d);
    let us = knots(s.uv.left(), s.uv.right(), m as f32 / SIDE as f32);
    let vs = knots(s.uv.top(), s.uv.bottom(), m as f32 / SIDE as f32);
    let mut mesh = Mesh::with_texture(id);
    for j in 0..3 {
        for i in 0..3 {
            mesh.add_rect_with_uv(
                Rect::from_min_max(pos2(xs[i], ys[j]), pos2(xs[i + 1], ys[j + 1])),
                Rect::from_min_max(pos2(us[i], vs[j]), pos2(us[i + 1], vs[j + 1])),
                Color32::WHITE,
            );
        }
    }
    p.add(Shape::mesh(mesh));
    true
}
#[test]
fn sprites_reuse_text_with_new_tint_and_keep_corners() {
    let ctx = Context::default();
    let frame = |color| {
        ctx.run(Default::default(), |ctx| {
            let p = ctx.debug_painter();
            assert!(panel(
                &p,
                Rect::from_min_size(Pos2::ZERO, vec2(150., 90.)),
                5,
                Color32::WHITE,
                Some(Color32::BLACK)
            ));
            assert!(label(
                &p,
                pos2(20., 20.),
                Align2::LEFT_TOP,
                "AINS [23:0]",
                FontId::monospace(16.),
                color
            ));
        })
    };
    let _ = frame(Color32::WHITE);
    let shared = atlas(&ctx);
    let id = {
        let lock = shared.lock().unwrap();
        let a = lock.as_ref().unwrap();
        assert_eq!(a.entries.len(), 2);
        assert_eq!(a.pixels[(0, 0)], Color32::TRANSPARENT);
        assert_eq!(a.pixels[(6, 6)], Color32::WHITE);
        assert!(a
            .pixels
            .pixels
            .chunks(SIDE)
            .any(|row| row[14..].iter().any(|c| c.a() > 0)));
        a.texture.id()
    };
    let out = frame(Color32::RED);
    assert!(!out.textures_delta.set.iter().any(|(t, _)| *t == id));
    ctx.set_pixels_per_point(2.);
    let _ = frame(Color32::BLUE);
    assert_ne!(shared.lock().unwrap().as_ref().unwrap().texture.id(), id);
}
