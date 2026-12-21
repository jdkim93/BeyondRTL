#[path = "trace_display.rs"]
mod display;
use super::*;
use crate::trace::{Graph, Path, Pin, Relation, ResultSet};
use display::DisplayMap;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{mpsc, Arc},
    time::Duration,
};
fn trace_palette(ui: &Ui) -> crate::theme::Palette {
    if ui.visuals().dark_mode {
        CanvasTheme::Midnight
    } else {
        CanvasTheme::Porcelain
    }
    .palette()
}
type Address = (Path, Id);
pub(super) struct Bookmark {
    graph: Option<std::sync::Weak<Graph>>,
    ends: [Option<Address>; 2],
    zoom: f32,
    pan: Vec2,
    extra: BTreeSet<usize>,
    selected: Option<Pin>,
}
impl TraceView {
    pub(super) fn bookmark(&self) -> Bookmark {
        Bookmark {
            graph: self.graph.as_ref().map(Arc::downgrade),
            ends: self.endpoints.clone(),
            zoom: self.zoom,
            pan: self.pan,
            extra: self.extra.clone(),
            selected: self.selected_pin,
        }
    }
    pub(super) fn restore_mark(&mut self, b: Bookmark) {
        let same = b
            .graph
            .and_then(|v| v.upgrade())
            .is_some_and(|g| self.graph.as_ref().is_some_and(|v| Arc::ptr_eq(&g, v)));
        if self.endpoints != b.ends {
            self.endpoints = b.ends;
            self.refresh();
        }
        if same {
            self.zoom = b.zoom;
            self.pan = b.pan;
            self.selected_pin = b.selected;
            self.extra = b.extra;
        }
    }
}
#[derive(Default)]
pub(super) struct TraceView {
    pub open: bool,
    pub stale: bool,
    graph: Option<Arc<Graph>>,
    display: Option<Arc<DisplayMap>>,
    index_job: Option<mpsc::Receiver<Graph>>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
    candidates_for: Option<(Address, BTreeSet<Pin>)>,
    job: Option<mpsc::Receiver<ResultSet>>,
    endpoints: [Option<Address>; 2],
    result: ResultSet,
    extra: BTreeSet<usize>,
    selected_pin: Option<Pin>,
    search: [String; 2],
    candidates: String,
    pub(super) zoom: f32,
    pan: Vec2,
    middle_panning: bool,
    pub(super) fit_requested: bool,
    reveal: Option<Path>,
    display_order: BTreeMap<Path, usize>,
    layout: Option<TraceLayout>,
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
        v.display = None;
        v.layout = None;
        v.candidates_for = None;
        v.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        v.job = None;
        v.extra.clear();
        v.selected_pin = None;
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
        let keys = self.workspace_shortcuts_available(ctx);
        self.trace_view
            .show(ctx, &mut self.message, keys, &self.log);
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
    fn display(&mut self, g: &Graph) -> Arc<DisplayMap> {
        self.display
            .get_or_insert_with(|| Arc::new(DisplayMap::new(g)))
            .clone()
    }
    fn endpoint_pins(&self, g: &Graph) -> BTreeSet<Pin> {
        self.endpoints.iter().flatten().map(|a| g.ids[a]).collect()
    }
    fn refresh(&mut self) {
        self.pan = Vec2::ZERO;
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
        self.selected_pin = None;
        self.display_order.clear();
        self.layout = None;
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
    fn expansion_controls(&mut self, ui: &mut Ui, display: &DisplayMap, keys: bool) {
        let selected = self.selected_pin;
        let shortcuts = keys
            && !super::shortcuts::editing_text(ui.ctx())
            && !ui
                .ctx()
                .memory(|m| m.any_popup_open() || m.top_modal_layer().is_some());
        for (driver, label, key, tip) in [
            (
                true,
                "Driver",
                Key::D,
                "Show the sources driving the selected port",
            ),
            (
                false,
                "Load",
                Key::L,
                "Show the receivers driven by the selected port",
            ),
        ] {
            let enabled = selected.is_some_and(|n| display.adjacent(n, driver).next().is_some());
            let response = ui
                .add_enabled(enabled, Button::new(label).shortcut_text(key.name()))
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(tip)
                .on_disabled_hover_text(if selected.is_some() {
                    "No neighbor in this direction"
                } else {
                    "Select a port in Trace first"
                });
            if enabled
                && (response.clicked()
                    || (shortcuts && super::shortcuts::function_pressed(ui.ctx(), key)))
            {
                self.extra
                    .extend(display.adjacent(selected.unwrap(), driver));
            }
        }
        if ui
            .add_enabled(!self.extra.is_empty(), Button::new("Reset expansion"))
            .clicked()
        {
            self.extra.clear();
            self.selected_pin = None;
        }
    }
    fn show(
        &mut self,
        ctx: &Context,
        message: &mut String,
        keys: bool,
        log: &crate::session_log::Log,
    ) {
        if let Some(g) = self.index_job.as_ref().and_then(|j| j.try_recv().ok()) {
            self.index_job = None;
            self.graph = Some(Arc::new(g));
            self.refresh();
        }
        if let Some(r) = self.job.as_ref().and_then(|j| j.try_recv().ok()) {
            if self.endpoints[1].is_none() {
                if let Some(from) = self.endpoints[0].clone() {
                    if let Some(g) = self.graph.clone() {
                        let pins = self.display(&g).result(&r, &self.endpoint_pins(&g)).pins;
                        self.candidates_for = Some((from, pins));
                    }
                }
            }
            if let Some(g) = &self.graph {
                let label = |i: usize| {
                    self.endpoints[i]
                        .as_ref()
                        .and_then(|k| g.ids.get(k))
                        .map_or("*", |&n| g.labels[n].as_str())
                };
                log.info(
                    "TRACE",
                    format!("{} -> {} · {} pins", label(0), label(1), r.pins.len()),
                );
                for path in r
                    .pins
                    .iter()
                    .map(|&i| &g.pins[i].block)
                    .filter(|p| g.stopped.contains(*p))
                    .chain(r.blocked.iter())
                    .collect::<BTreeSet<_>>()
                {
                    log.write(
                        "WARN",
                        "TRACE",
                        format!(
                            "Stopped at {} · black box limit or unresolved boundary",
                            g.path_name(path)
                        ),
                    );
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
        let display = self.display(&g);
        TopBottomPanel::top("trace_query")
            .frame(
                Frame::NONE
                    .fill(ctx.style().visuals.window_fill)
                    .inner_margin(Margin::symmetric(12, 7)),
            )
            .show(ctx, |ui| {
                inspector_style::apply(ui);
                ui.horizontal_wrapped(|ui| {
                    for (i, label) in ["From", "To"].into_iter().enumerate() {
                        ui.strong(label);
                        let caption = self.endpoints[i]
                            .as_ref()
                            .map(|a| display.endpoint(&g, g.ids[a]))
                            .unwrap_or_else(|| "Choose port".into());
                        ComboBox::from_id_salt(("trace-end", i))
                            .width(230.)
                            .selected_text(caption)
                            .show_ui(ui, |ui| {
                                ui.add(
                                    super::inspector_style::singleline(&mut self.search[i])
                                        .hint_text("Filter instance or port"),
                                );
                                let q = self.search[i].trim().to_lowercase();
                                let matches: Vec<_> = display
                                    .labels
                                    .iter()
                                    .enumerate()
                                    .filter(|(n, s)| {
                                        display.selectable(*n)
                                            && (q.is_empty() || s.to_lowercase().contains(&q))
                                    })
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
                                .button("×")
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
                inspector_style::apply(ui);
                ui.strong(
                    if self.endpoints[1].is_some() && self.candidates_for.is_none() {
                        "Path ports"
                    } else {
                        "Reachable ports"
                    },
                );
                ui.separator();
                if self.job.is_some() {
                    ui.spinner();
                }
                if self.endpoints[0].is_none() {
                    ui.label("Choose From to start tracing.");
                    return;
                }
                inspector_style::search_field(
                    ui,
                    &mut self.candidates,
                    "Filter ports",
                    ui.available_width(),
                );
                let q = self.candidates.to_lowercase();
                let current = if self.candidates_for.is_none() {
                    display.result(&self.result, &self.endpoint_pins(&g)).pins
                } else {
                    BTreeSet::new()
                };
                let pins: Vec<_> = self
                    .candidates_for
                    .as_ref()
                    .map_or(&current, |(_, pins)| pins)
                    .iter()
                    .copied()
                    .filter(|&n| q.is_empty() || display.labels[n].to_lowercase().contains(&q))
                    .collect();
                ui.small(format!("{} ports", pins.len()));
                ScrollArea::vertical().show_rows(ui, 20., pins.len(), |ui, r| {
                    for &n in &pins[r] {
                        let label = &display.labels[n];
                        let relative = label
                            .split_once('/')
                            .map_or(label.as_str(), |(_, rest)| rest);
                        if ui
                            .selectable_label(
                                self.endpoints[1].as_ref().and_then(|a| g.ids.get(a)) == Some(&n),
                                relative,
                            )
                            .on_hover_text(format!("{label}\nSet as To"))
                            .clicked()
                        {
                            self.endpoints[1] = Some((g.pins[n].block.clone(), g.pins[n].id));
                            self.refresh();
                        }
                    }
                });
            });
        CentralPanel::default().show(ctx, |ui| {
            inspector_style::apply(ui);
            let colors = trace_palette(ui);
            ui.horizontal_wrapped(|ui| {
                for (label, color, dashed) in [
                    (
                        if g.audit { "Audit influence" } else { "Route" },
                        colors.group,
                        false,
                    ),
                    ("Neighbor", colors.muted, false),
                    ("Possible influence", colors.trace, true),
                ] {
                    let (r, _) = ui.allocate_exact_size(vec2(16., 10.), Sense::hover());
                    let stroke = Stroke::new(2., color);
                    if dashed {
                        ui.painter()
                            .hline(r.left()..=r.center().x - 2., r.center().y, stroke);
                        ui.painter()
                            .hline(r.center().x + 2. ..=r.right(), r.center().y, stroke);
                    } else {
                        ui.painter().hline(r.x_range(), r.center().y, stroke);
                    }
                    ui.label(label);
                }
                ui.separator();
                self.expansion_controls(ui, &display, keys);
                if self.endpoints.iter().all(Option::is_some) && self.job.is_none() {
                    ui.label(g.outcome(&self.result));
                }
                if !self.result.blocked.is_empty() {
                    let failed = self.result.blocked.iter().any(|b| g.failed.contains(b));
                    let paths = self
                        .result
                        .blocked
                        .iter()
                        .map(|b| g.path_name(b))
                        .collect::<Vec<_>>();
                    ui.colored_label(
                        problems::tint(
                            if failed {
                                crate::diagnostics::Severity::Error
                            } else {
                                crate::diagnostics::Severity::Info
                            },
                            ui.visuals().dark_mode,
                        ),
                        format!(
                            "Stopped · {}{}",
                            paths[0],
                            if paths.len() > 1 {
                                format!(" +{}", paths.len() - 1)
                            } else {
                                String::new()
                            }
                        ),
                    )
                    .on_hover_text(paths.join("\n"));
                }
            });
            ui.separator();
            self.diagram(ui, &g);
        });
    }
    fn report(&self, g: &Graph) -> String {
        let display = self.display.as_ref().expect("trace index displayed");
        let projected = display.result(self.result.prefix.as_deref().unwrap_or(&self.result), &self.endpoint_pins(g));
        let mut text = String::new();
        for (i, k) in ["From", "To"].iter().enumerate() {
            if let Some(a) = &self.endpoints[i] {
                text.push_str(&format!("{k}: {}\n", display.endpoint(g, g.ids[a])));
            }
        }
        if self.endpoints.iter().all(Option::is_some) {
            text.push_str(g.outcome(&self.result));
            text.push('\n');
        }
        for b in &self.result.blocked {
            text.push_str(&format!("Stopped · {}\n", g.path_name(b)));
        }
        text.push_str("\nPorts\n");
        for &n in &projected.pins {
            text.push_str(&format!(
                "{}{}\n",
                display.labels[n],
                if g.uncertain_fanin.contains(&n) {
                    " [incomplete fan-in]"
                } else {
                    ""
                }
            ));
        }
        text.push_str("\nPropagation\n");
        for &i in &projected.edges {
            let e = &display.links[i];
            text.push_str(&format!(
                "{} -> {} [{:?}{}]\n",
                display.link_label(g, e, 0),
                display.link_label(g, e, 1),
                e.kind,
                e.stage
                    .map(|s| format!(" · {}", s.label()))
                    .unwrap_or_default()
            ));
        }
        text
    }
}
// Each occurrence owns one enclosing rectangle. New neighbors append to their
// parent's ordering, preserving the relative order of already visible siblings.
struct TraceLayout {
    visible: BTreeSet<Pin>,
    projected: BTreeSet<Pin>,
    shown: BTreeMap<Path, Vec<Pin>>,
    children: BTreeMap<Path, Vec<Path>>,
    layout: BoxLayout,
}

struct BoxLayout {
    path: Path,
    size: Vec2,
    children: Vec<(Vec2, BoxLayout)>,
}
impl BoxLayout {
    fn make(
        path: Path,
        ports: &BTreeMap<Path, Vec<Pin>>,
        children: &BTreeMap<Path, Vec<Path>>,
    ) -> Self {
        let rows = ports.get(&path).map_or(0, |v| v.len());
        let mut size = vec2(228., block_symbols::HEADER_HEIGHT + 12. + rows as f32 * 19.);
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
                let child = Self::make(p.clone(), ports, children);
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
/// Horizontal legs meet the port rims; the final leg also sets the arrow direction.
fn trace_route(
    a: Pos2,
    b: Pos2,
    from_side: f32,
    to_side: f32,
    zoom: f32,
    bounds: (Rect, Rect),
    moving: bool,
) -> Vec<Pos2> {
    let rim = block_symbols::port_radius(zoom) + 0.75;
    let a = a + vec2(from_side * rim, 0.);
    let b = b + vec2(to_side * rim, 0.);
    let gap = (b.x - a.x) * from_side;
    let corners = if from_side != to_side && gap > 0. {
        if a.y == b.y {
            vec![a, b]
        } else {
            let x = (a.x + b.x) * 0.5;
            vec![a, pos2(x, a.y), pos2(x, b.y), b]
        }
    } else if from_side == to_side && a.y != b.y {
        let outer = if from_side > 0. {
            a.x.max(b.x)
        } else {
            a.x.min(b.x)
        };
        let x = outer + from_side * 14. * zoom;
        vec![a, pos2(x, a.y), pos2(x, b.y), b]
    } else if from_side == to_side {
        let lead = 14. * zoom * from_side;
        let y = bounds.0.bottom().max(bounds.1.bottom()) + 12. * zoom;
        vec![
            a,
            a + vec2(lead, 0.),
            pos2(a.x + lead, y),
            pos2(b.x + lead, y),
            b + vec2(lead, 0.),
            b,
        ]
    } else if from_side > 0. {
        crate::canvas::route(a, b, zoom, None, Some(bounds))
    } else {
        let mut points = crate::canvas::route(b, a, zoom, None, Some((bounds.1, bounds.0)));
        points.reverse();
        points
    };
    if moving { corners } else { rounded_route(&corners, 5. * zoom) }
}

impl TraceView {
    fn diagram(&mut self, ui: &mut Ui, g: &Graph) {
        let display = self.display(g);
        let endpoints = self.endpoint_pins(g);
        let projected = display.result(
            self.result.prefix.as_deref().unwrap_or(&self.result),
            &endpoints,
        );
        let mut visible = projected.pins.clone();
        for n in endpoints {
            visible.extend(display.pins(n));
        }
        for &id in &self.extra {
            visible.extend(display.links[id].pins);
        }
        if visible.is_empty() {
            return;
        }
        // Geometry depends on the visible pins and their traversal order,
        // never on the camera. Refresh clears the cache with display_order.
        if !self.layout.as_ref().is_some_and(|c| {
            c.visible == visible && c.projected == projected.pins
        }) {
            let mut children = BTreeMap::<Path, Vec<Path>>::new();
            let mut known = BTreeSet::new();
            for n in projected.pins.iter().chain(visible.iter()) {
                let path = display::owner(g, *n);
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
            let mut shown = BTreeMap::<Path, Vec<Pin>>::new();
            for &n in &visible {
                shown
                    .entry(display::owner(g, n).to_vec())
                    .or_default()
                    .push(n);
            }
            let layout = BoxLayout::make(vec![], &shown, &children);
            self.layout = Some(TraceLayout {
                visible, projected: projected.pins.clone(), shown, children, layout,
            });
        }
        let TraceLayout { shown, children, layout, .. } = self.layout.as_ref().unwrap();
        let area = ui.available_rect_before_wrap();
        ui.allocate_rect(area, Sense::hover());
        let clip = area.intersect(ui.clip_rect());
        ui.set_clip_rect(clip);
        if self.fit_requested {
            let space = (area.size() - Vec2::splat(48.)).max(Vec2::splat(1.));
            self.zoom = (space.x / layout.size.x)
                .min(space.y / layout.size.y)
                .clamp(0.02, 4.);
            self.pan = (area.size() - layout.size * self.zoom) / 2. - vec2(28., 24.) * self.zoom;
            self.fit_requested = false;
        }
        let moving = canvas_gestures(
            ui,
            area,
            ui.rect_contains_pointer(clip),
            &mut self.pan,
            &mut self.zoom,
            &mut self.middle_panning,
        );
        let z = self.zoom;
        let colors = trace_palette(ui);
        let mut boxes = vec![];
        layout.place(area.min + self.pan + vec2(28., 24.) * z, z, &mut boxes);
        let painter = ui.painter_at(clip);
        painter.rect_filled(area, 0., colors.sheet);
        let mut ends = BTreeMap::new();
        let container_fill = colors.sheet.lerp_to_gamma(colors.body, 0.45);
        for (path, r) in &boxes {
            if r.intersects(clip) {
                let fill = if children.contains_key(path) {
                    container_fill
                } else {
                    colors.body
                };
                if moving {
                    block_symbols::moving_block(&painter, *r, z, fill, colors.frame, colors.text,
                        || g.names[path].clone());
                } else {
                    block_symbols::body(&painter,
                        *r,
                        (5. * z).round() as u8,
                        fill,
                        colors.frame,
                    );
                    block_symbols::header(
                        &painter,
                        *r,
                        z,
                        &colors,
                        g.roles[path],
                        &g.names[path],
                        None,
                    );
                }
                if let Some(&rgb) = g.borders.get(path) {
                    wire_palette::border(&painter, *r, z, rgb);
                }
            }
            if let Some(ports) = shown.get(path) {
                for (row, &n) in ports.iter().enumerate() {
                    let sign = if display::output(g, n) { 1. } else { -1. };
                    let x = if sign > 0. { r.right() } else { r.left() };
                    let center = pos2(
                        x,
                        r.top() + (block_symbols::HEADER_HEIGHT + 13. + 19. * row as f32) * z,
                    );
                    ends.insert(n, (center, sign, *r));
                }
            }
        }
        let mut connected = BTreeSet::new();
        let mut ranges = BTreeMap::<Pin, BTreeSet<String>>::new();
        for &i in self.extra.union(&projected.edges) {
            let e = &display.links[i];
            let [src, dst] = e.pins;
            if let Some(spans) = e.ranges {
                for (side, n) in e.pins.into_iter().enumerate() {
                    let [lsb, width] = spans[side];
                    if width < g.pins[n].width as u32 || g.pins[n].rtl_range.is_some() {
                        ranges
                            .entry(n)
                            .or_default()
                            .insert(display.range(g, n, lsb, width));
                    }
                }
            }
            let (Some(&(a, asign, src_box)), Some(&(b, bsign, dst_box))) =
                (ends.get(&src), ends.get(&dst))
            else {
                continue;
            };
            let highlighted = projected.edges.contains(&i);
            let col = if !highlighted {
                colors.muted
            } else if e.kind.uncertain() {
                colors.trace
            } else {
                colors.group
            };
            let [a_inside, b_inside] = e.inside;
            connected.insert((src, a_inside));
            connected.insert((dst, b_inside));
            let a_dir = if a_inside { -asign } else { asign };
            let b_dir = if b_inside { -bsign } else { bsign };
            let path = trace_route(a, b, a_dir, b_dir, z, (src_box, dst_box), moving);
            if !Rect::from_points(&path).intersects(clip.expand(8. * z.max(1.))) {
                continue;
            }
            let tip = *path.last().unwrap();
            let direction = vec2(-b_dir, 0.);
            let stroke = Stroke::new(if highlighted { 1.8 } else { 1. }, col);
            if e.kind.uncertain() {
                painter.extend(Shape::dashed_line(
                    &path,
                    stroke,
                    (6. * z).max(2.),
                    (4. * z).max(1.),
                ));
            } else {
                painter.add(Shape::line(path, stroke));
            }
            if (moving && z < 0.5) || g.shared_io.contains(&src) || g.shared_io.contains(&dst) {
                continue;
            }
            painter.add(Shape::convex_polygon(
                vec![
                    tip,
                    tip - direction * 6. * z + direction.rot90() * 3. * z,
                    tip - direction * 6. * z - direction.rot90() * 3. * z,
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
            let title = ui.interact(r, ui.id().with(("trace_box", &path)), Sense::click());
            if title.clicked() {
                for (n, _) in g
                    .pins
                    .iter()
                    .enumerate()
                    .filter(|(n, _)| display.selectable(*n) && display::owner(g, *n) == path)
                {
                    expand.extend([(n, true), (n, false)]);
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
            let Some(ports) = shown.get(&path) else {
                continue;
            };
            for &n in ports {
                let (c, sign, _) = ends[&n];
                if !clip.expand(24.).contains(c) {
                    continue;
                }
                let col = if projected.pins.contains(&n) {
                    colors.group
                } else {
                    colors.muted
                };
                if self.middle_panning && self.selected_pin != Some(n) && !g.stopped.contains(&g.pins[n].block) {
                    let fill = if children.contains_key(&path) {container_fill} else {colors.body};
                    if g.shared_io.contains(&n) {
                        block_symbols::inout(ui.painter(), c, z, col, fill);
                    } else {
                        block_symbols::moving_port(ui.painter(), c, z, display::output(g,n), col, fill);
                    }
                    continue;
                }
                for inside in [false, true] {
                    let dir = if inside { -sign } else { sign };
                    let end = c + vec2(dir * 15. * z, 0.);
                    let drawn = connected.contains(&(n, inside));
                    let expandable = !display.neighbors[n][usize::from(inside)].is_empty();
                    if !drawn && !expandable {
                        continue;
                    }
                    let hit = Rect::from_two_pos(c, end).expand2(vec2(0., 6. * z));
                    let response =
                        ui.interact(hit, ui.id().with(("stub", n, inside)), Sense::click());
                    if !drawn && response.hovered() {
                        ui.painter().line_segment([c, end], Stroke::new(1., col));
                    }
                    if response.clicked() {
                        self.selected_pin = Some(n);
                    }
                    let response = response.on_hover_cursor(CursorIcon::PointingHand);
                    if !expandable {
                        continue;
                    }
                    if response.double_clicked() {
                        expand.push((n, inside));
                    }
                    response.on_hover_text(if inside {
                        "Double-click: inside neighbors"
                    } else {
                        "Double-click: outside neighbors"
                    });
                }
                let fill = if children.contains_key(&path) {
                    container_fill
                } else {
                    colors.body
                };
                if g.shared_io.contains(&n) {
                    block_symbols::inout(ui.painter(), c, z, col, fill);
                } else {
                    block_symbols::port(ui.painter(), c, z, display::output(g, n), col, fill);
                }
                if g.stopped.contains(&g.pins[n].block) {
                    let severity = if g.failed.contains(&g.pins[n].block) {
                        crate::diagnostics::Severity::Error
                    } else {
                        crate::diagnostics::Severity::Info
                    };
                    problems::symbol(
                        ui.painter(),
                        c - vec2(sign * 12. * z, 0.),
                        (5.5 * z).max(3.),
                        severity,
                        true,
                        ui.visuals().dark_mode,
                    );
                }
                if self.selected_pin == Some(n) {
                    ui.painter()
                        .circle_stroke(c, (8. * z).max(5.), Stroke::new(2., colors.trace));
                }
                let painter = ui.painter().with_clip_rect(r.intersect(clip));
                let name = ranges
                    .get(&n)
                    .filter(|r| r.len() == 1)
                    .and_then(|r| r.first())
                    .unwrap_or(&g.pins[n].name);
                let galley = painter.layout_no_wrap(
                    g.pins[n]
                        .real_type
                        .map_or_else(|| name.clone(), |t| format!("{name} · {}", t.label())),
                    FontId::monospace(inspector_style::DATA_TEXT_SIZE * z),
                    col,
                );
                let anchor = if sign > 0. {
                    Align2::RIGHT_CENTER
                } else {
                    Align2::LEFT_CENTER
                };
                let label = anchor.anchor_size(c - vec2(sign * 20. * z, 0.), galley.size());
                painter.rect_filled(label.expand2(vec2(2. * z, 0.)), 0., fill);
                painter.galley(label.min, galley, col);
                let hit = ui
                    .interact(
                        label.intersect(r),
                        ui.id().with(("range", n)),
                        Sense::click(),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_ui(|ui| {
                        let mut tips = ranges
                            .get(&n)
                            .map(|s| s.iter().cloned().collect::<Vec<_>>())
                            .unwrap_or_default();
                        if let Some(role) = g.input_roles.get(&n) {
                            tips.push(format!("Input · {role}"));
                        }
                        for &i in g.up[n].iter().chain(&g.down[n]) {
                            let edge = &g.edges[i];
                            if edge.kind.uncertain() || edge.kind == Relation::Logic {
                                tips.push(format!(
                                    "{} → {} · {}{}",
                                    g.pins[edge.a].name,
                                    g.pins[edge.b].name,
                                    edge.kind.evidence(),
                                    g.stages
                                        .get(&i)
                                        .map(|s| format!(" · {}", s.label()))
                                        .unwrap_or_default()
                                ));
                            }
                        }
                        tips.sort();
                        tips.dedup();
                        if g.uncertain_fanin.contains(&n) {
                            tips.push("Incomplete or conservative upstream dependencies".into());
                        }
                        if g.stopped.contains(&g.pins[n].block) {
                            tips.push(
                                if g.failed.contains(&g.pins[n].block) {
                                    "Analysis failed · internal Trace disabled"
                                } else {
                                    "Port limit · internal Trace disabled"
                                }
                                .into(),
                            );
                        }
                        tips.push("Click to select · D Driver · L Load".into());
                        ui.label(tips.join("\n"));
                    });
                let dot = ui
                    .interact(
                        Rect::from_center_size(c, Vec2::splat(8. * z)),
                        ui.id().with(("pin", n)),
                        Sense::click(),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand);
                if hit.clicked() || dot.clicked() {
                    self.selected_pin = Some(n);
                }
            }
        }
        for (n, inside) in expand {
            self.extra
                .extend(&display.neighbors[n][usize::from(inside)]);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires Slang and Yosys"]
    fn guide_example_reaches_editor_and_trace() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("control.sv");
        let guide = include_str!("../project_guides/rtl.instructions.md");
        let code = guide
            .split_once("```systemverilog")
            .unwrap()
            .1
            .split_once("```")
            .unwrap()
            .0;
        std::fs::write(&f, code).unwrap();
        let import = crate::rtl::TopImport::open(&f).unwrap();
        let super::super::RtlImportStep::Ready(p, _, warnings) =
            super::super::RtlImportStep::compile(import, "control".into()).unwrap()
        else {
            panic!()
        };
        assert_eq!(p.logic_blocks.len(), 1, "{warnings:?}");
        assert_eq!(p.groups.len(), 1);
        assert_eq!(p.groups.values().next().unwrap().siw_id.as_deref(), Some("g_ctrl_01"));
        assert_eq!(p.logic_blocks.values().next().unwrap().siw_id.as_deref(), Some("b_decode_01"));
        let g = Graph::build(&p);
        let pin = |s: &str| g.labels.iter().position(|n| n == s).unwrap();
        for (input, role) in [("clk", "FF clock"), ("valid", "FF data")] {
            let from = pin(&format!("control/$inputs.{input}"));
            let to = pin("control/$outputs.grant");
            let trace = TraceView {
                result: g.query(from, Some(to)),
                endpoints: [from, to].map(|n| Some((g.pins[n].block.clone(), g.pins[n].id))),
                display: Some(Arc::new(DisplayMap::new(&g))),
                ..Default::default()
            };
            let report = trace.report(&g);
            assert!(
                report.contains("$decode") && report.contains(role),
                "{report}"
            );
        }
        let mut editor = Editor::with_project(*p);
        let ctx = Context::default();
        let output = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280., 800.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| editor.canvas(ui));
            },
        );
        assert!(output.shapes.len() > editor.project.instances.len());
    }

    #[test]
    fn nested_wire_stays_between_ports_and_ends_at_input_rim() {
        for z in [0.5, 1., 2.] {
            let a = pos2(100., 100.);
            let b = a + vec2(34., 94.) * z;
            let bounds = (
                Rect::from_min_size(a, Vec2::splat(200.) * z),
                Rect::from_min_size(b, Vec2::splat(90.) * z),
            );
            let path = trace_route(a, b, 1., -1., z, bounds, false);
            assert!(path
                .windows(2)
                .all(|p| p[0].x <= p[1].x + 0.001 && p[0].y <= p[1].y + 0.001));
            let tip = *path.last().unwrap();
            assert_eq!(tip, b - vec2(block_symbols::port_radius(z) + 0.75, 0.));
            let leg = tip - path[path.len() - 2];
            assert!(leg.x > 0. && leg.y == 0.);
        }
    }
    #[test]
    fn uart_boundary_ports_fold_in_diagram_neighbors_and_export() {
        let project = crate::project_files::load(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/uart16550"),
        )
        .unwrap();
        let g = Graph::build(&project);
        let map = Arc::new(DisplayMap::new(&g));
        let pin = |name: &str| g.labels.iter().position(|s| s == name).unwrap();
        let trace = |a: Pin, b: Pin| TraceView {
            result: g.query(a, Some(b)),
            endpoints: [a, b].map(|n| Some((g.pins[n].block.clone(), g.pins[n].id))),
            display: Some(map.clone()),
            ..Default::default()
        };
        let tx = pin("uart_top/regs/transmitter.tf_push");
        let fifo = pin("uart_top/regs/transmitter/fifo_tx.push");
        let ram = pin("uart_top/regs/transmitter/fifo_tx/tfifo.we");
        let view = trace(tx, ram);
        let projected = map.result(&view.result, &view.endpoint_pins(&g));
        assert_eq!(projected.pins, BTreeSet::from([tx, fifo, ram]));
        assert_eq!(projected.edges.len(), 2);
        assert!(map.neighbors[fifo][1]
            .iter()
            .any(|&i| map.links[i].pins == [fifo, ram]));
        assert!(map.neighbors[fifo][0]
            .iter()
            .any(|&i| map.links[i].pins == [tx, fifo]));
        assert!(map.neighbors[fifo][1].len() > 1);
        let rx = pin("uart_top/regs/receiver/fifo_rx.data_in");
        let data = pin("uart_top/regs/receiver/fifo_rx/rfifo.di");
        let report = trace(rx, data).report(&g);
        assert!(report.contains("fifo_rx.data_in[10:3] -> uart_top/regs/receiver/fifo_rx/rfifo.di"));
        let input = pin("uart_top/$inputs.srx_pad_i");
        let output = pin("uart_top/$outputs.stx_pad_o");
        assert!(display::owner(&g, input).is_empty() && !display::output(&g, input));
        assert!(display::owner(&g, output).is_empty() && display::output(&g, output));
        let report = trace(input, pin("uart_top/regs/receiver.srx_pad_i")).report(&g);
        assert!(report.starts_with("From: uart_top.srx_pad_i\n"));
        assert!(!report.contains("$inputs") && !report.contains("$outputs"));
    }
    #[test]
    fn direct_trace_ends_at_sink_and_omits_unrelated_port_stubs() {
        let project = Project::starter_design();
        let wire = &project.connections[0];
        let g = Graph::build(&project);
        let source = (vec![wire.from.instance], wire.from.port);
        let sink = (vec![wire.to.instance], wire.to.port);
        let (a, b) = (g.ids[&source], g.ids[&sink]);
        assert!(g.query(a, None).pins.len() > 2);
        let result = g.query(a, Some(b));
        assert_eq!(result.pins, BTreeSet::from([a, b]));
        assert_eq!(result.edges.len(), 1);
        let edge = &g.edges[*result.edges.first().unwrap()];
        assert_eq!((edge.a, edge.b, edge.kind), (a, b, Relation::Wire));
        let mut view = TraceView {
            result,
            endpoints: [Some(source), Some(sink)],
            zoom: 1.,
            ..Default::default()
        };
        let ctx = Context::default();
        let _ = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                view.diagram(ui, &g);
                for n in 0..g.pins.len() {
                    let stub = |side| ctx.read_response(ui.id().with(("stub", n, side))).is_some();
                    if n == a || n == b {
                        assert!(stub(false));
                    } else {
                        assert!(!stub(true) && !stub(false));
                    }
                }
            });
        });
    }
    #[test]
    fn graph_zoom_anchors_cursor_and_middle_drag_moves_only_viewport() {
        let project = Project::example();
        let graph = Graph::build(&project);
        let ctx = Context::default();
        let address = graph.ids.keys().next().unwrap().clone();
        let mut view = TraceView {
            zoom: 1.,
            endpoints: [Some(address.clone()), None],
            ..Default::default()
        };
        let cursor = pos2(280., 120.);
        let delta = vec2(-24., 32.);
        let frames = [
            vec![Event::PointerMoved(cursor)],
            vec![Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0., 1.),
                modifiers: Modifiers::NONE,
            }],
            vec![Event::PointerButton {
                pos: cursor,
                button: PointerButton::Middle,
                pressed: true,
                modifiers: Modifiers::NONE,
            }],
            vec![Event::PointerMoved(cursor + delta)],
        ];
        let mut anchored_pan = Vec2::ZERO;
        let mut initial_layout = None;
        for (step, events) in frames.into_iter().enumerate() {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default()
                        .frame(Frame::NONE)
                        .show(ctx, |ui| view.diagram(ui, &graph));
                },
            );
            let boxes = &view.layout.as_ref().unwrap().layout.children;
            assert!(!boxes.is_empty());
            assert_eq!(*initial_layout.get_or_insert(boxes.as_ptr()), boxes.as_ptr());
            if step == 1 {
                assert!(view.zoom > 1.);
                assert!(
                    (((cursor.to_vec2() - view.pan) / view.zoom) - cursor.to_vec2()).length()
                        < 0.01
                );
                anchored_pan = view.pan;
            }
        }
        assert!((view.pan - anchored_pan - delta).length() < 0.01);
        assert_eq!(view.endpoints[0], Some(address));
        assert!(view.extra.is_empty());
        view.refresh();
        assert!(view.layout.is_none());
    }
    #[test]
    fn driver_and_load_follow_uart_signal_and_ignore_search_typing() {
        let project = crate::project_files::load(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/uart16550"),
        )
        .unwrap();
        let g = Graph::build(&project);
        let map = DisplayMap::new(&g);
        let pin = g
            .labels
            .iter()
            .position(|s| s == "uart_top/regs/transmitter/fifo_tx.push")
            .unwrap();
        for (key, side) in [(Key::D, 0), (Key::L, 1)] {
            let expected: BTreeSet<_> = map.neighbors[pin][side].iter().copied().collect();
            assert!(!expected.is_empty());
            for typing in [true, false] {
                let ctx = Context::default();
                let mut view = TraceView {
                    selected_pin: Some(pin),
                    ..Default::default()
                };
                let _ = ctx.run(
                    RawInput {
                        events: vec![Event::Key {
                            key,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: Modifiers::NONE,
                        }],
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| {
                            if typing {
                                ui.text_edit_singleline(&mut String::new()).request_focus();
                            }
                            view.expansion_controls(ui, &map, true);
                        });
                    },
                );
                if typing {
                    assert!(view.extra.is_empty());
                } else {
                    assert_eq!(view.extra, expected);
                }
            }
        }
    }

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
                    assert_eq!(view.selected_pin, Some(pin));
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
