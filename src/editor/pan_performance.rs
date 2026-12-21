//! CPU canvas and tessellation benchmark (excludes presentation and GPU/WARP).
use super::*;
use std::time::Instant;

#[test]
#[ignore = "run with cargo test --release pan_frame_cost -- --ignored --nocapture"]
fn pan_frame_cost() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/uart16550/siliconworks");
    let mut editor = Editor::with_project(Project::load(&path).unwrap());
    let ctx = Context::default();
    for sheet in ["top", "regs"] {
        if sheet != "top" {
            let id = *editor
                .project
                .instances
                .iter()
                .find(|(_, i)| i.name == sheet)
                .unwrap()
                .0;
            editor.enter_module(id, None);
        }
        for fit in [true, false] {
            editor.navigation = fit.then_some(Navigate::Fit);
            editor.zoom = 1.;
            editor.pan = Vec2::ZERO;
            let mut samples = vec![];
            for n in 0..=24 {
                let pos = pos2(700. + (n % 12) as f32 * 5., 400.);
                let mut events = vec![Event::PointerMoved(pos)];
                if n == 0 || n == 24 {
                    events.push(Event::PointerButton {
                        pos,
                        button: PointerButton::Middle,
                        pressed: n == 0,
                        modifiers: Modifiers::NONE,
                    });
                }
                let start = Instant::now();
                let frame = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1920., 1080.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| editor.canvas(ui));
                    },
                );
                let meshes = ctx.tessellate(frame.shapes, frame.pixels_per_point);
                let elapsed = start.elapsed();
                assert_eq!(editor.middle_panning, n != 24);
                if (4..24).contains(&n) {
                    let triangles: usize = meshes
                        .iter()
                        .map(|p| match &p.primitive {
                            epaint::Primitive::Mesh(m) => m.indices.len() / 3,
                            _ => 0,
                        })
                        .sum();
                    samples.push((elapsed, triangles));
                }
            }
            samples.sort_unstable();
            let (time, triangles) = samples[samples.len() / 2];
            println!(
                "{sheet} zoom {:.3} wires {} median {time:?}, {triangles} triangles",
                editor.zoom,
                editor.project.connections.len()
            );
        }
    }
}
