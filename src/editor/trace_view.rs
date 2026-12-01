use super::*;
use crate::trace::{Graph, Path, Pin, Relation, ResultSet};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{mpsc, Arc},
    time::Duration,
};
type Address = (Path, Id);
#[derive(Default)]
pub(super) struct TraceView {
    pub open: bool,
    pub stale: bool,
    graph: Option<Arc<Graph>>,
    index_job: Option<mpsc::Receiver<Graph>>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
    candidates_for: Option<(Address, BTreeSet<Pin>)>,
    job: Option<mpsc::Receiver<ResultSet>>,
    endpoints: [Option<Address>; 2],
    result: ResultSet,
    extra: BTreeSet<usize>,
    search: [String; 2],
    candidates: String,
    zoom: f32,
    reveal: Option<Path>,
    display_order: BTreeMap<Path, usize>,
}
impl Editor {
    pub(super) fn design_snapshot(&self) -> Project {
        let mut snapshot = self.root().project.clone();
        let mut current = &*self;
        let mut edits = vec![];
        while let Some((parent, key, ..)) = &current.parent {
            edits.push((key.clone(), &current.project));
            current = parent;
        }
        for (key, project) in edits.into_iter().rev() {
            for (k, p) in &project.modules {
                snapshot.modules.insert(k.clone(), p.clone());
            }
            let mut body = project.clone();
            body.modules.clear();
            snapshot.modules.insert(key, body);
        }
        snapshot
    }
    pub(super) fn begin_trace(&mut self, port: Option<(End, bool)>) {
        if let Some((e, start)) = port {
            let mut path = self.module_path();
            if let Some(owner) = self.project.logic_owner(e.instance) {
                path.push(owner);
            }
            path.push(e.instance);
            self.trace_view.endpoints[usize::from(!start)] = Some((path, e.port));
        }
        self.note_pick = None;
        self.registers.open = false;
        self.trace_view.open = true;
        if !self.trace_view.stale && self.trace_view.graph.is_some() {
            if port.is_some() {
                self.trace_view.refresh();
            }
            return;
        }
        let snapshot = self.design_snapshot();
        let v = &mut self.trace_view;
        v.open = true;
        v.stale = false;
        v.graph = None;
        v.candidates_for = None;
        v.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        v.job = None;
        v.extra.clear();
        v.result = Default::default();
        if v.zoom == 0. {
            v.zoom = 1.;
        }
        let (tx, rx) = mpsc::channel();
        v.index_job = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(Graph::build(&snapshot));
        });
    }
    pub(super) fn trace_workspace(&mut self, ctx: &Context) {
        self.trace_view.show(ctx, &mut self.message);
        if let Some(mut path) = self.trace_view.reveal.take() {
            let block = path.pop();
            if let (Some(id), Some(g)) = (block, self.trace_view.graph.as_ref()) {
                // A virtual owner is on the same editable sheet as its members.
                if let Some(&owner) = path.last() {
                    if g.virtual_groups.contains(&path) {
                        path.pop();
                        self.trace_view.open = false;
                        self.open_tree_target(hierarchy_tree::Target {
                            module: path.clone(),
                            block: Some(owner),
                        });
                        self.set_group_open(owner, true);
                    }
                }
                self.trace_view.open = false;
                self.open_tree_target(hierarchy_tree::Target {
                    module: path,
                    block: Some(id),
                });
            }
        }
    }
}
impl TraceView {
    fn refresh(&mut self) {
        self.cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.cancel = Default::default();
        let cancel = self.cancel.clone();
        if self
            .candidates_for
            .as_ref()
            .is_some_and(|(a, _)| Some(a) != self.endpoints[0].as_ref())
        {
            self.candidates_for = None;
        }
        self.extra.clear();
        self.display_order.clear();
        self.result = Default::default();
        self.job = None;
        let Some(g) = self.graph.clone() else { return };
        for a in &mut self.endpoints {
            if a.as_ref().is_some_and(|key| !g.ids.contains_key(key)) {
                *a = None;
            }
        }
        let Some(from) = self.endpoints[0]
            .as_ref()
            .and_then(|k| g.ids.get(k))
            .copied()
        else {
            return;
        };
        let to = self.endpoints[1].as_ref().map(|k| g.ids[k]);
        let (tx, rx) = mpsc::channel();
        self.job = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(g.query_task(from, to, &cancel));
        });
    }
    fn show(&mut self, ctx: &Context, message: &mut String) {
        if let Some(g) = self.index_job.as_ref().and_then(|j| j.try_recv().ok()) {
            self.index_job = None;
            self.graph = Some(Arc::new(g));
            self.refresh();
        }
        if let Some(r) = self.job.as_ref().and_then(|j| j.try_recv().ok()) {
            if self.endpoints[1].is_none() {
                if let Some(from) = self.endpoints[0].clone() {
                    self.candidates_for = Some((from, r.pins.clone()));
                }
            }
            self.result = r;
            self.job = None;
        }
        if self.index_job.is_some() || self.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
        let Some(g) = self.graph.clone() else {
            CentralPanel::default().show(ctx, |ui| {
                ui.spinner();
                ui.label("Indexing instance ports…");
            });
            return;
        };
        TopBottomPanel::top("trace_query").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (i, label) in ["From", "To"].into_iter().enumerate() {
                    ui.label(label);
                    let caption = self.endpoints[i]
                        .as_ref()
                        .map(|a| g.label(g.ids[a]))
                        .unwrap_or_else(|| "Choose port".into());
                    ComboBox::from_id_salt(("trace-end", i))
                        .width(230.)
                        .selected_text(caption)
                        .show_ui(ui, |ui| {
                            ui.text_edit_singleline(&mut self.search[i]);
                            let q = self.search[i].trim().to_lowercase();
                            let matches: Vec<_> = g
                                .labels
                                .iter()
                                .enumerate()
                                .filter(|(_, s)| q.is_empty() || s.to_lowercase().contains(&q))
                                .collect();
                            ScrollArea::vertical()
                                .id_salt(("picker", i))
                                .max_height(240.)
                                .show_rows(ui, 20., matches.len(), |ui, range| {
                                    for &(n, s) in &matches[range] {
                                        if ui.selectable_label(false, s).clicked() {
                                            self.endpoints[i] =
                                                Some((g.pins[n].block.clone(), g.pins[n].id));
                                            self.refresh();
                                            ui.close_menu();
                                        }
                                    }
                                });
                        });
                    if self.endpoints[i].is_some()
                        && ui
                            .small_button("×")
                            .on_hover_text(format!("Clear {label}"))
                            .clicked()
                    {
                        self.endpoints[i] = None;
                        self.refresh();
                    }
                }
                if ui
                    .add_enabled(
                        self.job.is_none() && self.endpoints[0].is_some(),
                        Button::new("Export .txt"),
                    )
                    .clicked()
                {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Text", &["txt"])
                        .set_file_name("trace.txt")
                        .save_file()
                    {
                        if let Err(e) = std::fs::write(path, self.report(&g)) {
                            *message = e.to_string();
                        }
                    }
                }
            });
        });
        SidePanel::left("trace_targets")
            .default_width(240.)
            .show(ctx, |ui| {
                ui.heading(
                    if self.endpoints[1].is_some() && self.candidates_for.is_none() {
                        "Path ports"
                    } else {
                        "Reachable ports"
                    },
                );
                if self.job.is_some() {
                    ui.spinner();
                }
                if self.endpoints[0].is_none() {
                    ui.label("Choose From to start tracing.");
                    return;
                }
                ui.add(TextEdit::singleline(&mut self.candidates).hint_text("Filter ports"));
                let q = self.candidates.to_lowercase();
                let pins: Vec<_> = self
                    .candidates_for
                    .as_ref()
                    .map_or(&self.result.pins, |(_, pins)| pins)
                    .iter()
                    .copied()
                    .filter(|&n| q.is_empty() || g.labels[n].to_lowercase().contains(&q))
                    .collect();
                ui.small(format!("{} ports", pins.len()));
                ScrollArea::vertical().show_rows(ui, 20., pins.len(), |ui, r| {
                    for &n in &pins[r] {
                        if ui
                            .selectable_label(false, &g.labels[n])
                            .on_hover_text("Set as To")
                            .clicked()
                        {
                            self.endpoints[1] = Some((g.pins[n].block.clone(), g.pins[n].id));
                            self.refresh();
                        }
                    }
                });
            });
        CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.colored_label(Color32::from_rgb(81, 207, 225), "Route");
                ui.weak("Neighbor");
                ui.colored_label(Color32::from_rgb(255, 181, 99), "┄ Incomplete branch");
                ui.add(
                    Slider::new(&mut self.zoom, 0.25..=1.5)
                        .show_value(false)
                        .text("Zoom"),
                );
                if ui.small_button("Reset expansion").clicked() {
                    self.extra.clear();
                }
                if self.endpoints.iter().all(Option::is_some)
                    && self.result.pins.is_empty()
                    && self.job.is_none()
                {
                    ui.label("No connecting path");
                }
            });
            ScrollArea::both()
                .id_salt("trace_drawing")
                .show(ui, |ui| self.diagram(ui, &g));
        });
    }
    fn report(&self, g: &Graph) -> String {
        let mut text = String::new();
        for (i, k) in ["From", "To"].iter().enumerate() {
            if let Some(a) = &self.endpoints[i] {
                text.push_str(&format!("{k}: {}\n", g.labels[g.ids[a]]));
            }
        }
        if self.result.pins.is_empty() {
            text.push_str("No connecting path\n");
        }
        text.push_str("\nPorts\n");
        for &n in &self.result.pins {
            text.push_str(&format!("{}\n", g.labels[n]));
        }
        text.push_str("\nPropagation\n");
        for &i in &self.result.edges {
            let e = &g.edges[i];
            text.push_str(&format!(
                "{} -> {} [{:?}]\n",
                g.labels[e.a], g.labels[e.b], e.kind
            ));
        }
        text
    }
}
// Each occurrence owns one enclosing rectangle. New neighbors append to their
// parent's ordering, preserving the relative order of already visible siblings.
struct BoxLayout {
    path: Path,
    size: Vec2,
    children: Vec<(Vec2, BoxLayout)>,
}
impl BoxLayout {
    fn make(path: Path, g: &Graph, children: &BTreeMap<Path, Vec<Path>>) -> Self {
        let rows = g.ports.get(&path).map_or(0, |v| v.len());
        let mut size = vec2(228., 36. + rows as f32 * 19.);
        let mut items = vec![];
        if let Some(list) = children.get(&path) {
            let mut x = 34.;
            let mut y = size.y + 12.;
            let mut h = 0f32;
            for (index, p) in list.iter().enumerate() {
                if index > 0 && index % 3 == 0 {
                    y += h + 42.;
                    h = 0.;
                    x = 34.;
                }
                let child = Self::make(p.clone(), g, children);
                items.push((vec2(x, y), child));
                let last = &items.last().unwrap().1;
                x += last.size.x + 70.;
                h = h.max(last.size.y);
                size.x = size.x.max(x - 36.);
            }
            size.y = y + h + 28.;
        }
        Self {
            path,
            size,
            children: items,
        }
    }
    fn place(&self, at: Pos2, z: f32, boxes: &mut Vec<(Path, Rect)>) {
        boxes.push((self.path.clone(), Rect::from_min_size(at, self.size * z)));
        for (off, child) in &self.children {
            child.place(at + *off * z, z, boxes);
        }
    }
}
impl TraceView {
    fn diagram(&mut self, ui: &mut Ui, g: &Graph) {
        let mut visible = self.result.pins.clone();
        for key in self.endpoints.iter().flatten() {
            visible.insert(g.ids[key]);
        }
        for &id in &self.extra {
            visible.insert(g.edges[id].a);
            visible.insert(g.edges[id].b);
        }
        if visible.is_empty() {
            return;
        }
        let mut children = BTreeMap::<Path, Vec<Path>>::new();
        let mut known = BTreeSet::new();
        for n in self.result.pins.iter().chain(visible.iter()) {
            let path = &g.pins[*n].block;
            for depth in 1..=path.len() {
                let p = path[..depth].to_vec();
                if known.insert(p.clone()) {
                    children
                        .entry(path[..depth - 1].to_vec())
                        .or_default()
                        .push(p);
                }
            }
        }
        for siblings in children.values_mut() {
            for path in siblings.iter() {
                let order = self.display_order.len();
                self.display_order.entry(path.clone()).or_insert(order);
            }
            siblings.sort_by_key(|p| self.display_order[p]);
        }
        let z = self.zoom;
        let layout = BoxLayout::make(vec![], g, &children);
        let (area, _) = ui.allocate_exact_size(layout.size * z + Vec2::splat(56.), Sense::hover());
        let mut boxes = vec![];
        layout.place(area.min + vec2(28., 24.), z, &mut boxes);
        let painter = ui.painter();
        let clip = ui.clip_rect();
        let mut ends = BTreeMap::new();
        let active: BTreeSet<_> = self.result.pins.iter().map(|&n| &g.pins[n].block).collect();
        for (path, r) in &boxes {
            if r.intersects(clip) {
                let fill = if children.contains_key(path) {
                    Color32::from_rgb(34, 43, 53)
                } else {
                    Color32::from_rgb(44, 54, 66)
                };
                let rim = if active.contains(path) {
                    Color32::from_rgb(70, 156, 173)
                } else {
                    Color32::from_gray(100)
                };
                painter.rect(*r, 4., fill, Stroke::new(1., rim), StrokeKind::Inside);
            }
            if let Some(ports) = g.ports.get(path) {
                for (row, &n) in ports.iter().enumerate() {
                    let sign = if g.pins[n].output { 1. } else { -1. };
                    let x = if sign > 0. { r.right() } else { r.left() };
                    let center = pos2(x, r.top() + (35. + 19. * row as f32) * z);
                    ends.insert(n, (center, sign));
                }
            }
        }
        for &i in self.extra.union(&self.result.edges) {
            let e = &g.edges[i];
            let (Some(&(a, asign)), Some(&(b, bsign))) = (ends.get(&e.a), ends.get(&e.b)) else {
                continue;
            };
            let highlighted = self.result.edges.contains(&i);
            let col = if !highlighted {
                Color32::from_gray(110)
            } else if e.kind == Relation::Incomplete {
                Color32::from_rgb(255, 181, 99)
            } else {
                Color32::from_rgb(81, 207, 225)
            };
            let sign = |n: Pin, m: Pin, s: f32| {
                if g.pins[m].block.starts_with(&g.pins[n].block) {
                    -s
                } else {
                    s
                }
            };
            let a_dir = sign(e.a, e.b, asign);
            let b_dir = sign(e.b, e.a, bsign);
            let a = a + vec2(14. * a_dir * z, 0.);
            let b = b + vec2(14. * b_dir * z, 0.);
            let bend = (a.x - b.x).abs().clamp(30. * z, 100. * z) * 0.5;
            let c = a + vec2(a_dir * bend, 0.);
            let d = b + vec2(b_dir * bend, 0.);
            let stroke = Stroke::new(if highlighted { 1.8 } else { 1. }, col);
            let mut last = a;
            for step in 1..=24 {
                let t = step as f32 / 24.;
                let u = 1. - t;
                let point = (a.to_vec2() * u.powi(3)
                    + c.to_vec2() * (3. * u * u * t)
                    + d.to_vec2() * (3. * u * t * t)
                    + b.to_vec2() * t.powi(3))
                .to_pos2();
                if e.kind != Relation::Incomplete || step % 4 < 2 {
                    painter.line_segment([last, point], stroke);
                }
                last = point;
            }
            let direction = (b - d).normalized();
            painter.add(Shape::convex_polygon(
                vec![
                    b,
                    b - direction * 6. * z + direction.rot90() * 3. * z,
                    b - direction * 6. * z - direction.rot90() * 3. * z,
                ],
                col,
                Stroke::NONE,
            ));
        }
        let mut expand = vec![];
        for (path, r) in boxes {
            if !r.expand(18.).intersects(clip) {
                continue;
            }
            let header = Rect::from_min_max(r.min, pos2(r.right(), r.top() + 24. * z));
            let title = ui.interact(r, ui.id().with(("trace_box", &path)), Sense::click());
            let module_ports = g.ports.get(&path);
            if title.clicked() {
                if let Some(ports) = module_ports {
                    for &n in ports {
                        expand.extend([(n, true), (n, false)]);
                    }
                }
            }
            if !path.is_empty() {
                title.context_menu(|ui| {
                    if ui.button("Show in Diagram").clicked() {
                        self.reveal = Some(path.clone());
                        ui.close_menu();
                    }
                });
            }
            ui.painter().with_clip_rect(header.intersect(clip)).text(
                header.left_center() + vec2(7. * z, 0.),
                Align2::LEFT_CENTER,
                &g.names[&path],
                FontId::proportional(14. * z),
                Color32::WHITE,
            );
            let Some(ports) = module_ports else { continue };
            for &n in ports {
                let (c, sign) = ends[&n];
                if !clip.expand(24.).contains(c) {
                    continue;
                }
                let col = if self.result.pins.contains(&n) {
                    Color32::from_rgb(106, 222, 230)
                } else {
                    Color32::GRAY
                };
                for inside in [false, true] {
                    let dir = if inside { -sign } else { sign };
                    let end = c + vec2(dir * 15. * z, 0.);
                    ui.painter().line_segment([c, end], Stroke::new(2., col));
                    let hit = Rect::from_two_pos(c, end).expand2(vec2(0., 6. * z));
                    let response =
                        ui.interact(hit, ui.id().with(("stub", n, inside)), Sense::click());
                    if response.double_clicked() {
                        expand.push((n, inside));
                    }
                    response.on_hover_text(if inside {
                        "Double-click: inside neighbors"
                    } else {
                        "Double-click: outside neighbors"
                    });
                }
                ui.painter().circle_filled(c, 3.1 * z, col);
                ui.painter().with_clip_rect(r.intersect(clip)).text(
                    c - vec2(sign * 20. * z, 0.),
                    if sign > 0. {
                        Align2::RIGHT_CENTER
                    } else {
                        Align2::LEFT_CENTER
                    },
                    &g.pins[n].name,
                    FontId::monospace(11. * z),
                    col,
                );
            }
        }
        for (n, inside) in expand {
            for edge in g.neighbors(n, inside) {
                self.extra.insert(edge);
                let e = &g.edges[edge];
                let other = if e.a == n { e.b } else { e.a };
                // Imported boundary pseudo-blocks are a connector, not a logic hop.
                if g.interface_pins.contains(&other) {
                    for i in g.down[other].iter().chain(&g.up[other]) {
                        if g.edges[*i].kind == Relation::Wire {
                            self.extra.insert(*i);
                        }
                    }
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn port_stubs_expand_only_one_side_and_body_expands_both() {
        let mut p = Project::example();
        let w = p.connections[0].clone();
        let host = p.place(Kind::Combi, [20., 200.]);
        p.logic_blocks.insert(host, Default::default());
        p.configure_logic(host, BTreeSet::from([w.to.instance]))
            .unwrap();
        let port = p.display_wire(&w).unwrap().1.port;
        let g = Graph::build(&p);
        let a = (vec![host], port);
        let pin = g.ids[&a];
        let inner: BTreeSet<_> = g.neighbors(pin, true).collect();
        let outer: BTreeSet<_> = g.neighbors(pin, false).collect();
        assert!(!inner.is_empty() && !outer.is_empty() && outer.is_disjoint(&inner));
        for side in [Some(false), Some(true), None] {
            let ctx = Context::default();
            let mut view = TraceView {
                zoom: 1.,
                ..Default::default()
            };
            view.endpoints[1] = Some(a.clone());
            let mut position = Pos2::ZERO;
            for step in 0..5 {
                let events = if step == 0 {
                    vec![]
                } else {
                    vec![
                        Event::PointerMoved(position),
                        Event::PointerButton {
                            pos: position,
                            button: PointerButton::Primary,
                            pressed: step % 2 == 1,
                            modifiers: Modifiers::NONE,
                        },
                    ]
                };
                let _ = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 700.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| {
                            view.diagram(ui, &g);
                            if step == 0 {
                                let id = side.map_or_else(
                                    || ui.id().with(("trace_box", vec![host])),
                                    |inside| ui.id().with(("stub", pin, inside)),
                                );
                                let r = ctx.read_response(id).unwrap().rect;
                                position = if side.is_some() {
                                    r.center()
                                } else {
                                    r.left_top() + vec2(16., 12.)
                                };
                            }
                        });
                    },
                );
                if step == 2 && side.is_some() {
                    assert!(
                        view.extra.is_empty(),
                        "A stub click leaked to the module body"
                    );
                }
                if step == 2 && side.is_none() {
                    break;
                }
            }
            match side {
                Some(true) => assert_eq!(view.extra, inner),
                Some(false) => assert_eq!(view.extra, outer),
                None => assert!(view.extra.is_superset(&inner) && view.extra.is_superset(&outer)),
            }
        }
    }

    #[test]
    fn to_first_does_not_start_a_query_and_uart_occurrences_are_distinct() {
        let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/uart16550");
        let graph = Arc::new(Graph::build(&crate::project_files::load(&example).unwrap()));
        let mut view = TraceView {
            graph: Some(graph.clone()),
            ..Default::default()
        };
        let from = graph
            .labels
            .iter()
            .position(|p| p.ends_with("/$inputs.wb_clk_i"))
            .unwrap();
        view.endpoints[1] = Some((graph.pins[from].block.clone(), graph.pins[from].id));
        view.refresh();
        assert!(view.job.is_none() && view.candidates_for.is_none());
        let all = graph.query(from, None);
        assert!(all.pins.len() > 1);
        let to = *all
            .pins
            .iter()
            .find(|&&n| graph.pins[n].block.len() > 1)
            .expect("cross-instance path");
        assert!(graph.query(from, Some(to)).pins.contains(&to));
        assert!(graph.names.keys().any(|p| p.len() >= 4));
    }
}
