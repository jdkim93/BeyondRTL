mod hierarchy;
mod inspector;
mod inspector_style;
use crate::canvas::{
    branch_point, draw_grid, label_anchor, rounded_route, wire_distance, Grid, WIRE_HIT_RADIUS,
};
use crate::connection_index::ConnectionIndex;
use crate::icons::Icon;
use crate::model::{End, Id, Kind, Project};
use crate::theme::CanvasTheme;
use eframe::egui::*;
use std::path::PathBuf;

const SURFACE: Color32 = Color32::from_rgb(46, 50, 55);
const CHROME: Color32 = Color32::from_rgb(36, 39, 43);
const BLUE: Color32 = Color32::from_rgb(63, 86, 107);

const FIRST_PIN: f32 = 73.;
const ROW: f32 = 24.;
#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Select,
    Place(Kind),
    Port,
    Wire,
    Group,
}
const TOOLS: [(Tool, Icon, &str); 7] = [
    (Tool::Select, Icon::Cursor, "Select"),
    (Tool::Place(Kind::Module), Icon::Chip, "Module"),
    (Tool::Place(Kind::Combi), Icon::Gate, "Combi"),
    (Tool::Place(Kind::Sequential), Icon::Register, "Sequential"),
    (Tool::Port, Icon::Port, "Port"),
    (Tool::Wire, Icon::Wire, "Connect"),
    (Tool::Group, Icon::Bundle, "Group"),
];
impl Tool {
    fn hint(self) -> &'static str {
        match self {
            Self::Select => "Drag blocks to move  ·  Middle-drag to pan",
            Self::Place(_) => "Click the canvas to place a block",
            Self::Port => "Click the left side of a block for input, right side for output",
            Self::Group => "Click the first block, then the second block",
            Self::Wire => "Click an output and an input to connect them",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Line {
    Signal(End),
    Group(Id),
}
#[derive(Clone, Copy)]
enum Navigate {
    Fit,
    Instance(Id),
}

struct History {
    current: Project,
    saved: Project,
    undo: Vec<Project>,
    redo: Vec<Project>,
    dragging: bool,
}
impl History {
    fn new(project: &Project) -> Self {
        Self {
            current: project.clone(),
            saved: project.clone(),
            undo: vec![],
            redo: vec![],
            dragging: false,
        }
    }
    fn record(&mut self, p: &Project, dragging: bool) {
        if self.current != *p {
            if !self.dragging {
                if self.undo.len() == 100 {
                    self.undo.remove(0);
                }
                self.undo.push(self.current.clone());
            }
            self.redo.clear();
            self.current = p.clone();
        }
        self.dragging = dragging;
    }
    fn step(&mut self, redo: bool) -> Option<Project> {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let next = from.pop()?;
        to.push(std::mem::replace(&mut self.current, next));
        self.dragging = false;
        Some(self.current.clone())
    }
}

pub struct Editor {
    descend: Option<(Id, Option<End>)>,
    ascend: bool,
    section: inspector::Section,
    focus_port: Option<End>,
    child_focus: Option<Id>,
    parent: Option<(Box<Editor>, String, String, Id)>,
    router: crate::router::Router,
    search: String,
    theme: CanvasTheme,
    properties: bool,
    rtl: Option<crate::rtl::Netlist>,
    import_job: Option<std::thread::JoinHandle<Result<crate::rtl::Netlist, String>>>,
    properties_manual: bool,
    grid: bool,
    grid_pattern: Grid,
    index: ConnectionIndex,
    lanes: crate::canvas::Lanes,
    project: Project,
    directory: Option<PathBuf>,
    selected: Option<Id>,
    tool: Tool,
    first: Option<End>,
    pan: Vec2,
    zoom: f32,
    navigation: Option<Navigate>,
    line: Option<Line>,
    group_start: Option<Id>,
    member_name: String,
    member_reverse: bool,
    member_width: u16,
    history: History,
    dirty: bool,
    message: String,
    allow_close: bool,
}
impl Editor {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut fonts = FontDefinitions::default();
        if let Ok(data) = std::fs::read("C:/Windows/Fonts/malgun.ttf") {
            fonts
                .font_data
                .insert("Korean".into(), FontData::from_owned(data).into());
            for family in [FontFamily::Proportional, FontFamily::Monospace] {
                fonts
                    .families
                    .entry(family)
                    .or_default()
                    .push("Korean".into());
            }
        }
        cc.egui_ctx.set_fonts(fonts);
        let mut style = (*cc.egui_ctx.style()).clone();
        style.visuals = Visuals::dark();
        style.visuals.panel_fill = SURFACE;
        style.visuals.selection.bg_fill = BLUE;
        style.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(56, 61, 67);
        style.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(74, 84, 93);
        style.visuals.override_text_color = Some(Color32::from_rgb(220, 225, 228));
        style.visuals.extreme_bg_color = CHROME;
        style.spacing.item_spacing = vec2(8., 7.);
        cc.egui_ctx.set_theme(Theme::Dark);
        cc.egui_ctx.set_style_of(Theme::Light, style.clone());
        cc.egui_ctx.set_style_of(Theme::Dark, style);
        let mut editor = Self::with_project(Project::starter_design());
        if let Some(path) = CanvasTheme::settings_path() {
            editor.theme = CanvasTheme::load(&path);
        }
        editor.line = editor
            .project
            .connections
            .iter()
            .find(|w| w.width > 1)
            .map(|w| Line::Signal(w.from));
        editor.navigation = Some(Navigate::Fit);
        editor
    }
    fn with_project(project: Project) -> Self {
        let selected = project.instances.keys().next().copied();
        Self {
            search: String::new(),
            descend: None,
            ascend: false,
            parent: None,
            section: inspector::Section::Ports,
            focus_port: None,
            child_focus: None,
            router: Default::default(),
            theme: CanvasTheme::default(),
            properties: false,
            rtl: None,
            import_job: None,
            properties_manual: false,
            grid: true,
            grid_pattern: Grid::Dots,
            index: ConnectionIndex::default(),
            lanes: Default::default(),
            history: History::new(&project),
            zoom: 1.,
            navigation: None,
            line: None,
            group_start: None,
            member_name: String::new(),
            member_reverse: false,
            member_width: 1,
            project,
            directory: None,
            selected,
            tool: Tool::Select,
            first: None,
            pan: Vec2::ZERO,
            dirty: false,
            message: String::new(),
            allow_close: false,
        }
    }
    fn has_changes(&self) -> bool {
        self.dirty
            || self
                .parent
                .as_ref()
                .is_some_and(|(p, _, _, _)| p.has_changes())
    }
    fn discard(&self) -> bool {
        !self.has_changes()
            || rfd::MessageDialog::new()
                .set_title("Unsaved design")
                .set_description("Discard unsaved changes?")
                .set_buttons(rfd::MessageButtons::YesNo)
                .show()
                == rfd::MessageDialogResult::Yes
    }
    fn reset(&mut self, p: Project, dir: Option<PathBuf>) {
        let preferences = (
            self.theme,
            self.properties,
            self.properties_manual,
            self.grid,
            self.grid_pattern,
        );
        *self = Self::with_project(p);
        (
            self.theme,
            self.properties,
            self.properties_manual,
            self.grid,
            self.grid_pattern,
        ) = preferences;
        self.directory = dir;
        self.navigation = Some(Navigate::Fit);
    }
    fn open(&mut self) {
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            self.open_project(dir);
        }
    }
    pub fn open_project(&mut self, dir: PathBuf) {
        match Project::load(&dir) {
            Ok(p) if self.discard() => self.reset(p, Some(dir)),
            Ok(_) => {}
            Err(e) => self.message = e,
        }
    }
    fn import_dialog(&mut self, ctx: &Context) {
        let Some(netlist) = &self.rtl else { return };
        let mut open = true;
        let mut choice = None;
        Window::new("Import RTL module")
            .open(&mut open)
            .show(ctx, |ui| {
                ScrollArea::vertical().max_height(360.).show(ui, |ui| {
                    for (key, title) in netlist.choices() {
                        if ui.button(&title).on_hover_text(&key).clicked() {
                            choice = Some(key)
                        }
                    }
                });
            });
        if let Some(key) = choice {
            match netlist.project(&key) {
                Ok(project) if self.discard() => {
                    self.reset(project, None);
                    self.dirty = true;
                    self.message = "RTL view imported · Save to a new folder".into();
                }
                Ok(_) => {}
                Err(e) => {
                    self.message = e;
                    self.rtl = None;
                }
            }
        } else if !open {
            self.rtl = None;
        }
    }
    fn save(&mut self) {
        while self.parent.is_some() {
            self.leave_module();
        }
        let Some(dir) = self.directory.clone().or_else(|| {
            rfd::FileDialog::new()
                .set_title("Choose a project folder")
                .pick_folder()
        }) else {
            return;
        };
        if self.directory.is_none() && dir.join("project.json").exists() {
            self.message =
                "That folder already contains a project. Choose an empty project folder.".into();
            return;
        }
        match self.project.save(&dir) {
            Ok(()) => {
                self.directory = Some(dir);
                self.history.saved = self.project.clone();
                self.message = "Project saved".into();
                self.dirty = false
            }
            Err(e) => self.message = e,
        }
    }
    fn choose(&mut self, tool: Tool) {
        self.tool = tool;
        self.group_start = None;
        self.first = None;
        self.message.clear()
    }
    fn header(&mut self, ctx: &Context) {
        TopBottomPanel::top("commands")
            .frame(
                Frame::NONE
                    .fill(CHROME)
                    .inner_margin(Margin::symmetric(10, 4)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    Icon::Chip.mark(ui, 21.);
                    ui.label(RichText::new("SiliconWorks").size(16.).strong());
                    ui.separator();
                    ui.menu_button("File", |ui| {
                        if ui.button("New project").clicked() {
                            ui.close_menu();
                            if self.discard() {
                                self.reset(Project::empty(), None)
                            }
                        }
                        if ui.button("Open UART16550 example").clicked() {
                            ui.close_menu();
                            let relative=std::path::Path::new("examples/uart16550/view");
                            let mut roots=Vec::new();
                            if let Ok(exe)=std::env::current_exe(){
                                roots.extend(exe.ancestors().skip(1).take(2).map(std::path::Path::to_owned));
                            }
                            if let Ok(cwd)=std::env::current_dir(){roots.push(cwd);}
                            if let Some(dir)=roots.into_iter().map(|r|r.join(relative)).find(|d|d.join("project.json").is_file()){
                                self.open_project(dir);
                            }else{self.message="Could not locate examples/uart16550/view beside the application or in the project folder".into();}
                        }
                        if ui.button("Open folder…").clicked() {
                            ui.close_menu();
                            self.open()
                        }
                        if ui
                            .add_enabled(
                                self.import_job.is_none(),
                                Button::new("Import Verilog files…"),
                            )
                            .clicked()
                        {
                            ui.close_menu();
                            if let Some(files) = rfd::FileDialog::new()
                                .add_filter("Verilog", &["v", "sv"])
                                .pick_files()
                            {
                                self.message = "Reading Verilog with Yosys…".into();
                                self.import_job = Some(std::thread::spawn(move || {
                                    crate::rtl::Netlist::verilog(&files)
                                }));
                            }
                        }
                        if ui.button("Import RTL netlist…").clicked() {
                            ui.close_menu();
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("Yosys JSON", &["json"])
                                .pick_file()
                            {
                                match crate::rtl::Netlist::read(&path) {
                                    Ok(netlist) => self.rtl = Some(netlist),
                                    Err(e) => self.message = e,
                                }
                            }
                        }
                        if ui.button("Save     Ctrl+S").clicked() {
                            ui.close_menu();
                            self.save()
                        }
                    });
                    ui.menu_button("Edit", |ui| {
                        if ui
                            .add_enabled(
                                !self.history.undo.is_empty(),
                                Button::new("Undo     Ctrl+Z"),
                            )
                            .clicked()
                        {
                            self.history_step(false);
                            ui.close_menu()
                        }
                        if ui
                            .add_enabled(
                                !self.history.redo.is_empty(),
                                Button::new("Redo     Ctrl+Y"),
                            )
                            .clicked()
                        {
                            self.history_step(true);
                            ui.close_menu()
                        }
                    });
                    ui.menu_button("View", |ui| {
                        if ui
                            .checkbox(&mut self.properties, "Properties panel")
                            .changed()
                        {
                            self.properties_manual = true;
                        }
                        ui.menu_button("Canvas theme", |ui| {
                            for (theme, name) in [
                                (CanvasTheme::Porcelain, "Porcelain · Light"),
                                (CanvasTheme::Midnight, "Midnight · Dark"),
                            ] {
                                if ui.radio(self.theme == theme, name).clicked() {
                                    self.theme = theme;
                                    let saved = CanvasTheme::settings_path()
                                        .ok_or_else(|| "Settings directory unavailable".to_string())
                                        .and_then(|path| {
                                            theme.save(&path).map_err(|e| e.to_string())
                                        });
                                    if let Err(e) = saved {
                                        self.message =
                                            format!("Theme applied for this session. {e}");
                                    }
                                    ui.close_menu();
                                }
                            }
                        });
                        if ui
                            .add_enabled(
                                !self.project.review.hidden_blocks.is_empty()
                                    || !self.project.review.hidden_signals.is_empty(),
                                Button::new("Show all hidden items"),
                            )
                            .clicked()
                        {
                            self.project.review.hidden_blocks.clear();
                            self.project.review.hidden_signals.clear();
                            self.dirty = true;
                            self.history.record(&self.project, false);
                            ui.close_menu();
                        }
                        ui.checkbox(&mut self.grid, "Drawing grid");
                        ui.menu_button("Grid pattern", |ui| {
                            for (pattern, name) in [
                                (Grid::Dots, "Dots"),
                                (Grid::Lines, "Lines"),
                                (Grid::Crosses, "Crosses"),
                            ] {
                                if ui
                                    .selectable_value(&mut self.grid_pattern, pattern, name)
                                    .clicked()
                                {
                                    self.grid = true;
                                    ui.close_menu();
                                }
                            }
                        });
                        if ui.button("Fit drawing").clicked() {
                            self.navigation = Some(Navigate::Fit);
                            ui.close_menu()
                        }
                    });
                    ui.menu_button("Place", |ui| {
                        for (t, icon, name) in TOOLS.iter().skip(1) {
                            ui.horizontal(|ui| {
                                icon.mark(ui, 16.);
                                if ui.selectable_label(self.tool == *t, *name).clicked() {
                                    self.choose(*t);
                                    ui.close_menu()
                                }
                            });
                        }
                    });
                    ui.separator();
                    ui.spacing_mut().item_spacing.x = 3.;
                    if Icon::Folder
                        .button(ui, "Open project folder", false, true)
                        .clicked()
                    {
                        self.open()
                    }
                    if Icon::Save
                        .button(ui, "Save project (Ctrl+S)", false, true)
                        .clicked()
                    {
                        self.save()
                    }
                    if Icon::Undo
                        .button(ui, "Undo (Ctrl+Z)", false, !self.history.undo.is_empty())
                        .clicked()
                    {
                        self.history_step(false)
                    }
                    if Icon::Redo
                        .button(ui, "Redo (Ctrl+Y)", false, !self.history.redo.is_empty())
                        .clicked()
                    {
                        self.history_step(true)
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if Icon::Properties
                            .button(ui, "Show or hide properties", self.properties, true)
                            .clicked()
                        {
                            self.properties = !self.properties;
                            self.properties_manual = true;
                        }
                        if Icon::Fit.button(ui, "Fit drawing", false, true).clicked() {
                            self.navigation = Some(Navigate::Fit)
                        }
                        ui.small(format!("{:.0}%", self.zoom * 100.));
                    });
                });
            });
    }
    fn panel_heading(ui: &mut Ui, title: &str) {
        Frame::NONE
            .fill(BLUE)
            .inner_margin(Margin::symmetric(9, 5))
            .show(ui, |ui| {
                ui.set_min_width((ui.available_width() - 1.).max(0.));
                ui.strong(title);
            });
    }
    fn sidebar(&mut self, ctx: &Context) {
        SidePanel::left("projects")
            .default_width(209.)
            .width_range(170.0..=320.0)
            .show(ctx, |ui| {
                Self::panel_heading(ui, "Projects");
                ui.add_space(5.);
                ui.horizontal(|ui| {
                    Icon::Search.mark(ui, 15.);
                    ui.add(
                        TextEdit::singleline(&mut self.search)
                            .hint_text("Find instance or group")
                            .desired_width(ui.available_width() - 2.),
                    );
                });
                ui.separator();
                let query = self.search.to_lowercase();
                ScrollArea::vertical().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        Icon::Folder.mark(ui, 19.);
                        ui.strong(&self.project.name);
                    });
                    ui.indent("project_sheet", |ui| {
                        ui.horizontal(|ui| {
                            Icon::Sheet.mark(ui, 15.);
                            ui.label("top");
                        });
                        // Keep hierarchy navigation reachable even in modules with hundreds of cells.
                        for (&id, inst) in &self.project.instances {
                            let def = &self.project.definitions[&inst.definition];
                            if def
                                .rtl_type
                                .as_ref()
                                .is_some_and(|key| self.project.modules.contains_key(key))
                                && inst.name.to_lowercase().contains(&query)
                                && ui
                                    .link(format!("↳ {}", inst.name))
                                    .on_hover_text(format!("Open {}", def.name))
                                    .clicked()
                            {
                                self.descend = Some((id, None));
                            }
                        }
                        ui.indent("instances", |ui| {
                            for (&id, i) in &self.project.instances {
                                if !i.name.to_lowercase().contains(&query) {
                                    continue;
                                }
                                ui.horizontal(|ui| {
                                    let icon = match self.project.definitions[&i.definition].kind {
                                        Kind::Combi => Icon::Gate,
                                        Kind::Sequential => Icon::Register,
                                        Kind::Module => Icon::Chip,
                                    };
                                    icon.mark(ui, 15.);
                                    let row =
                                        ui.selectable_label(self.selected == Some(id), &i.name);
                                    if row.clicked() {
                                        self.selected = Some(id);
                                        self.line = None;
                                        if !self.properties_manual {
                                            self.properties = true;
                                        }
                                    }
                                    if row.double_clicked() {
                                        self.navigation = Some(Navigate::Instance(id))
                                    }
                                });
                            }
                        });
                        if !self.project.groups.is_empty() {
                            ui.separator();
                            ui.label("Signal groups");
                        }
                        for (&id, g) in &self.project.groups {
                            if !g.name.to_lowercase().contains(&query) {
                                continue;
                            }
                            ui.horizontal(|ui| {
                                Icon::Bundle.mark(ui, 15.);
                                if ui
                                    .selectable_label(self.line == Some(Line::Group(id)), &g.name)
                                    .clicked()
                                {
                                    self.line = Some(Line::Group(id));
                                    self.selected = None;
                                    if !self.properties_manual {
                                        self.properties = true;
                                    }
                                }
                            });
                        }
                    });
                });
            });
    }
    fn palette(&mut self, parent: &mut Ui, rect: Rect) {
        let anchor = pos2(rect.center().x - 128., rect.top() + 12.);
        let mut palette = parent.new_child(
            UiBuilder::new()
                .id_salt("palette")
                .max_rect(Rect::from_min_size(anchor, vec2(256., 37.)))
                .layout(Layout::top_down(Align::Min)),
        );
        let ui = &mut palette;
        Frame::NONE
            .fill(CHROME)
            .corner_radius(5)
            .inner_margin(Margin::symmetric(6, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.;
                    for (t, icon, name) in TOOLS {
                        if t == Tool::Place(Kind::Module) || t == Tool::Wire {
                            ui.separator();
                        }
                        if icon.button(ui, name, self.tool == t, true).clicked() {
                            self.choose(t);
                        }
                    }
                });
            });
    }
    fn history_step(&mut self, redo: bool) {
        if let Some(p) = self.history.step(redo) {
            self.project = p;
            self.dirty = self.project != self.history.saved;
            self.selected = self
                .selected
                .filter(|id| self.project.instances.contains_key(id));
            self.line = None;
            self.choose(Tool::Select);
        }
    }
    fn end_label(&self, e: End) -> String {
        format!(
            "{}.{}",
            self.project.instances[&e.instance].name,
            self.project.port(e).unwrap().name
        )
    }
    fn line_inspector(&mut self, ui: &mut Ui, line: Line) {
        match line {
            Line::Signal(source) => {
                ui.strong("Direct signal trace");
                if ui.button("Hide signal").clicked() {
                    self.project.review.hidden_signals.insert(source);
                    self.line = None;
                    self.dirty = true;
                    return;
                }
                let mut rgb = self.project.review.color(source).unwrap_or_else(|| {
                    let [r, g, b, _] = self.theme.palette().wire.to_array();
                    [r, g, b]
                });
                if ui.color_edit_button_srgb(&mut rgb).changed() {
                    self.project.review.set_color(source, rgb);
                    self.dirty = true;
                }
                ui.label("Driver");
                if ui.link(self.end_label(source)).clicked() {
                    self.navigation = Some(Navigate::Instance(source.instance));
                }
                ui.separator();
                ui.label("Receivers");
                self.index.sync(&self.project.connections);
                let mut descend = None;
                for &i in self.index.receivers(source) {
                    let w = &self.project.connections[i];
                    if ui
                        .link(format!("{}  [{}:0]", self.end_label(w.to), w.width - 1))
                        .clicked()
                    {
                        self.navigation = Some(Navigate::Instance(w.to.instance));
                    }
                    let d = &self.project.definitions
                        [&self.project.instances[&w.to.instance].definition];
                    ui.small(crate::review::role(&self.project, w.to));
                    if let Some(child) = d
                        .rtl_type
                        .as_ref()
                        .and_then(|key| self.project.modules.get(key))
                    {
                        for pin in crate::review::boundary(&self.project, w.to, child) {
                            if ui
                                .small_button(format!("Inside · {}", child.port(pin).unwrap().name))
                                .clicked()
                            {
                                descend = Some((w.to.instance, pin));
                            }
                        }
                    } else if d.kind != Kind::Module && d.rtl_type.is_some() {
                        ui.collapsing(
                            if d.kind == Kind::Sequential {
                                "Cross sequential boundary"
                            } else {
                                "Possible dependent outputs"
                            },
                            |ui| {
                                for q in d.ports.iter().filter(|q| q.output) {
                                    let end = End {
                                        instance: w.to.instance,
                                        port: q.id,
                                    };
                                    if ui.link(&q.name).clicked() {
                                        self.line = Some(Line::Signal(end));
                                    }
                                }
                            },
                        );
                    }
                    if let Some(id) = w.group {
                        if ui
                            .small_button(format!("Group · {}", self.project.groups[&id].name))
                            .clicked()
                        {
                            self.line = Some(Line::Group(id));
                        }
                    }
                }
                if let Some((id, pin)) = descend {
                    self.descend = Some((id, Some(pin)));
                }
            }
            Line::Group(id) => {
                let g = self.project.groups.get_mut(&id).unwrap();
                ui.label("Signal group");
                self.dirty |= inspector_style::name_field(ui, &mut g.name, f32::INFINITY).changed();
                self.dirty |= ui.checkbox(&mut g.collapsed, "Collapse members").changed();
                let blocks = g.blocks;
                ui.separator();
                ui.label("Members");
                for w in &self.project.connections {
                    if w.group == Some(id)
                        && ui
                            .link(format!(
                                "{} → {}",
                                self.end_label(w.from),
                                self.end_label(w.to)
                            ))
                            .clicked()
                    {
                        self.line = Some(Line::Signal(w.from));
                    }
                }
                ui.separator();
                ui.label("New member");
                inspector_style::name_field(ui, &mut self.member_name, f32::INFINITY);
                ui.horizontal(|ui| {
                    ui.label("Width");
                    inspector_style::bit_width(ui, &mut self.member_width);
                });
                let (a, b) = if self.member_reverse {
                    (blocks[1], blocks[0])
                } else {
                    (blocks[0], blocks[1])
                };
                ui.label(format!(
                    "{} → {}",
                    self.project.instances[&a].name, self.project.instances[&b].name
                ));
                ui.checkbox(&mut self.member_reverse, "Reverse direction");
                if ui.button("Add member").clicked() {
                    match self.project.new_member(
                        id,
                        self.member_reverse,
                        &self.member_name,
                        self.member_width,
                    ) {
                        Ok(()) => {
                            self.dirty = true;
                            self.member_name.clear();
                            self.message.clear();
                        }
                        Err(e) => self.message = e,
                    }
                }
                for w in &mut self.project.connections {
                    if w.group.is_none()
                        && w.from.instance != w.to.instance
                        && blocks.contains(&w.from.instance)
                        && blocks.contains(&w.to.instance)
                    {
                        let inst = &self.project.instances[&w.from.instance];
                        let port = self.project.definitions[&inst.definition]
                            .ports
                            .iter()
                            .find(|p| p.id == w.from.port)
                            .unwrap();
                        if ui
                            .small_button(format!("Include {}.{}", inst.name, port.name))
                            .clicked()
                        {
                            w.group = Some(id);
                            self.dirty = true;
                        }
                    }
                }
            }
        }
    }
    fn block_rect(&self, id: Id) -> Rect {
        let [x, y] = self.project.layout[&id];
        let d = &self.project.definitions[&self.project.instances[&id].definition];
        let outputs = d.ports.iter().filter(|p| p.output).count();
        let rows = outputs.max(d.ports.len() - outputs).max(1);
        Rect::from_min_size(
            pos2(x, y),
            vec2(d.diagram_width(), FIRST_PIN + 18. + ROW * (rows - 1) as f32),
        )
    }
    fn navigate(&mut self, rect: Rect) {
        match self.navigation.take() {
            Some(Navigate::Instance(id)) if self.project.instances.contains_key(&id) => {
                self.pan = rect.size() * 0.5 - self.block_rect(id).center().to_vec2() * self.zoom;
            }
            Some(Navigate::Fit) => {
                let bounds = self
                    .project
                    .instances
                    .keys()
                    .fold(Rect::NOTHING, |r, id| r.union(self.block_rect(*id)));
                if bounds.is_positive() {
                    let size = bounds.expand(50.).size();
                    self.zoom = (rect.width() / size.x)
                        .min(rect.height() / size.y)
                        .min(1.5)
                        .max(0.001);
                    self.pan = rect.size() * 0.5 - bounds.center().to_vec2() * self.zoom;
                } else {
                    self.zoom = 1.;
                    self.pan = Vec2::ZERO;
                }
            }
            _ => {}
        }
    }
    fn world_pin(&self, e: End) -> Pos2 {
        let [x, y] = self.project.layout[&e.instance];
        let definition = &self.project.definitions[&self.project.instances[&e.instance].definition];
        let ports = &definition.ports;
        let row = ports.iter().position(|p| p.id == e.port).unwrap();
        let output = ports[row].output;
        let column_row = ports[..row].iter().filter(|p| p.output == output).count();
        pos2(
            x + if output {
                definition.diagram_width()
            } else {
                0.
            },
            y + FIRST_PIN + column_row as f32 * ROW,
        )
    }
    fn pin(&self, e: End, origin: Pos2) -> Pos2 {
        origin + self.world_pin(e).to_vec2() * self.zoom
    }
    fn screen_block(&self, id: Id, origin: Pos2) -> Rect {
        let r = self.block_rect(id);
        Rect::from_min_size(origin + r.min.to_vec2() * self.zoom, r.size() * self.zoom)
    }

    fn snap_target(&self, start: End, mouse: Pos2, origin: Pos2) -> Option<End> {
        let source = self.project.port(start)?;
        let mut nearest = None;
        let mut radius = 16.;
        for (&instance, block) in &self.project.instances {
            if self.project.review.hidden_blocks.contains(&instance) {
                continue;
            }
            if !self
                .screen_block(instance, origin)
                .expand(radius)
                .contains(mouse)
            {
                continue;
            }
            for p in &self.project.definitions[&block.definition].ports {
                let end = End {
                    instance,
                    port: p.id,
                };
                if p.output == source.output || p.width != source.width {
                    continue;
                }
                let input = if p.output { start } else { end };
                if self.index.driver(input).is_some() {
                    continue;
                }
                let distance = self.pin(end, origin).distance(mouse);
                if distance < radius {
                    nearest = Some(end);
                    radius = distance;
                }
            }
        }
        nearest
    }

    fn canvas(&mut self, ui: &mut Ui) {
        self.index.sync(&self.project.connections);
        let rect = ui.max_rect();
        let bg = ui.allocate_rect(rect, Sense::click_and_drag());
        if bg.dragged_by(PointerButton::Middle) {
            self.pan += ui.input(|i| i.pointer.delta())
        }
        self.navigate(rect);
        if let Some(cursor) = ui.ctx().pointer_hover_pos().filter(|p| rect.contains(*p)) {
            let wheel = ui.input(|i| i.smooth_scroll_delta.y);
            if wheel != 0. {
                let old = self.zoom;
                self.zoom = (old * (wheel * 0.004).exp()).clamp(0.02, 4.);
                let offset = cursor - rect.min;
                self.pan = offset - (offset - self.pan) * (self.zoom / old);
            }
        }
        let origin = rect.min + self.pan;
        let colors = self.theme.palette();
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0., colors.sheet);
        if self.grid {
            draw_grid(
                &painter,
                rect,
                self.pan,
                self.zoom,
                self.grid_pattern,
                &colors,
            );
        }
        painter.rect_stroke(
            rect.shrink(1.),
            0.,
            Stroke::new(1., colors.frame),
            StrokeKind::Inside,
        );
        // Printed-sheet furniture is outside the instances and follows the world transform.
        let content = self
            .project
            .instances
            .keys()
            .fold(Rect::NOTHING, |r, id| r.union(self.block_rect(*id)));
        let sheet = if content.is_positive() {
            content.expand2(vec2(48., 86.))
        } else {
            Rect::from_min_max(pos2(-28., 48.), pos2(915., 430.))
        };
        let page = Rect::from_min_max(
            origin + sheet.min.to_vec2() * self.zoom,
            origin + sheet.max.to_vec2() * self.zoom,
        );
        let ruling = Stroke::new(1., colors.ruling);
        painter.rect_stroke(page, 0., ruling, StrokeKind::Inside);
        for n in 1..8 {
            let x = page.left() + page.width() * (n as f32 / 8.);
            for (y, dy) in [(page.top(), 5.), (page.bottom(), -5.)] {
                painter.line_segment([pos2(x, y), pos2(x, y + dy * self.zoom)], ruling);
            }
        }
        let stamp = Rect::from_min_max(page.max - vec2(215., 45.) * self.zoom, page.max);
        painter.rect_filled(stamp, 0., colors.sheet);
        painter.rect_stroke(stamp, 0., ruling, StrokeKind::Inside);
        painter.text(
            stamp.min + vec2(8., 5.) * self.zoom,
            Align2::LEFT_TOP,
            "SCHEMATIC   /   TOP",
            FontId::monospace(9. * self.zoom),
            colors.muted,
        );
        painter.text(
            stamp.min + vec2(8., 21.) * self.zoom,
            Align2::LEFT_TOP,
            &self.project.name,
            FontId::proportional(14. * self.zoom),
            colors.text,
        );
        let mut hits: Vec<(f32, Line)> = Vec::new();
        let pointer = bg.interact_pointer_pos().or(ui.ctx().pointer_hover_pos());
        // Keep the visible paths grouped by their actual driver. Crossings between
        // unrelated nets never participate in junction detection.
        let mut branches = std::collections::BTreeMap::<(Id, Id), Vec<Vec<Pos2>>>::new();
        let mut lanes = std::mem::take(&mut self.lanes);
        lanes.update(self.project.connections.iter().map(|w| {
            (
                w.from,
                self.world_pin(w.from).x,
                self.project.layout[&w.to.instance][0],
            )
        }));
        self.lanes = lanes;
        let mut router = std::mem::take(&mut self.router);
        router.update(
            self.project
                .instances
                .keys()
                .filter(|id| !self.project.review.hidden_blocks.contains(id))
                .map(|&id| (id, self.block_rect(id)))
                .collect(),
        );
        let mut blocked = 0;
        let mut draw = |a: Pos2,
                        b: Pos2,
                        line: Line,
                        label: Option<String>,
                        marked: bool,
                        blocks: (Id, Id)| {
            let lane = match line {
                Line::Signal(src) => self.lanes.get(b.x, src),
                Line::Group(_) => None,
            };
            let Some(path) = router.path(blocks, a, b, lane) else {
                blocked += 1;
                return;
            };
            let bends: Vec<_> = path
                .iter()
                .map(|p| origin + p.to_vec2() * self.zoom)
                .collect();
            let center = label_anchor(&bends);
            let pts = rounded_route(&bends, 5. * self.zoom);
            let thick = if marked {
                3.5
            } else if label.is_some() {
                3.
            } else {
                1.8
            };
            let color = if marked {
                colors.trace
            } else if label.is_some() {
                colors.group
            } else {
                match line {
                    Line::Signal(src) => self
                        .project
                        .review
                        .color(src)
                        .map(|[r, g, b]| Color32::from_rgb(r, g, b))
                        .unwrap_or(colors.wire),
                    _ => colors.wire,
                }
            };
            let mut distance = pointer.map_or(f32::INFINITY, |p| wire_distance(&pts, p));
            if let Some(name) = label {
                let text = painter.text(
                    center,
                    Align2::CENTER_BOTTOM,
                    name,
                    FontId::proportional(13.),
                    color,
                );
                if pointer.is_some_and(|p| text.contains(p)) {
                    distance = 0.;
                }
            }
            if distance <= WIRE_HIT_RADIUS {
                hits.push((distance, line));
            }
            if let Line::Signal(src) = line {
                branches
                    .entry((src.instance, src.port))
                    .or_default()
                    .push(pts.clone());
            }
            painter.add(Shape::line(pts, Stroke::new(thick, color)));
        };
        for (&id, g) in &self.project.groups {
            let count = self
                .project
                .connections
                .iter()
                .filter(|w| {
                    w.group == Some(id) && !self.project.review.hidden_signals.contains(&w.from)
                })
                .count();
            if count == 0 && self.project.connections.iter().any(|w| w.group == Some(id)) {
                continue;
            }
            if g.blocks
                .iter()
                .any(|id| self.project.review.hidden_blocks.contains(id))
            {
                continue;
            }
            if g.collapsed || count == 0 {
                let a = self.block_rect(g.blocks[0]);
                let b = self.block_rect(g.blocks[1]);
                let (a, b, ids) = if a.center().x <= b.center().x {
                    (a, b, (g.blocks[0], g.blocks[1]))
                } else {
                    (b, a, (g.blocks[1], g.blocks[0]))
                };
                let a = pos2(a.right(), a.top() + 34.);
                let b = pos2(b.left(), b.top() + 34.);
                draw(
                    a,
                    b,
                    Line::Group(id),
                    Some(format!("{} · {}", g.name, count)),
                    self.line == Some(Line::Group(id)),
                    ids,
                );
            }
        }
        for w in self
            .project
            .connections
            .iter()
            .filter(|w| self.line != Some(Line::Signal(w.from)))
            .chain(
                self.project
                    .connections
                    .iter()
                    .filter(|w| self.line == Some(Line::Signal(w.from))),
            )
        {
            if self.project.review.hidden_blocks.contains(&w.from.instance)
                || self.project.review.hidden_blocks.contains(&w.to.instance)
                || self.project.review.hidden_signals.contains(&w.from)
            {
                continue;
            }
            let marked = self.line == Some(Line::Signal(w.from));
            if !marked && w.group.is_some_and(|id| self.project.groups[&id].collapsed) {
                continue;
            }
            draw(
                self.world_pin(w.from),
                self.world_pin(w.to),
                Line::Signal(w.from),
                None,
                marked,
                (w.from.instance, w.to.instance),
            );
        }
        for (src, dst) in crate::review::bypasses(&self.project) {
            draw(
                self.world_pin(src),
                self.world_pin(dst),
                Line::Signal(src),
                Some("Via hidden block".into()),
                self.line == Some(Line::Signal(src)),
                (src.instance, dst.instance),
            );
        }
        self.router = router;
        if blocked > 0 {
            painter.text(
                rect.left_bottom() + vec2(12., -12.),
                Align2::LEFT_BOTTOM,
                format!("{blocked} routes blocked · separate overlapping blocks"),
                FontId::proportional(13.),
                colors.trace,
            );
        }
        for ((instance, port), mut paths) in branches {
            if paths.len() < 2 {
                continue;
            }
            // Adjacent lexicographically ordered paths suffice to visit every common prefix.
            paths.sort_by(|a, b| {
                a.iter()
                    .map(|p| (p.x.to_bits(), p.y.to_bits()))
                    .cmp(b.iter().map(|p| (p.x.to_bits(), p.y.to_bits())))
            });
            let color = if self.line == Some(Line::Signal(End { instance, port })) {
                colors.trace
            } else {
                colors.wire
            };
            for pair in paths.windows(2) {
                if let Some(at) = branch_point(&pair[0], &pair[1]) {
                    painter.circle_filled(at, (3.2 * self.zoom).clamp(2., 6.), color);
                }
            }
        }
        let mut add = None;
        let mut group_pair = None;
        let mut clicked_pin = None;
        let snapped = self.first.and_then(|a| {
            pointer
                .filter(|p| rect.contains(*p))
                .and_then(|mouse| self.snap_target(a, mouse, origin))
        });
        let mut direct_target = None;
        let mut finished_drag = false;
        for (&id, inst) in &self.project.instances {
            if self.project.review.hidden_blocks.contains(&id) {
                continue;
            }
            let def = &self.project.definitions[&inst.definition];
            let [x, y] = self.project.layout[&id];
            let top = origin + vec2(x, y) * self.zoom;
            let r = Rect::from_min_size(top, self.block_rect(id).size() * self.zoom);
            let response = ui.interact(r, ui.id().with(("node", id)), Sense::click_and_drag());
            if response.clicked() || response.drag_started() {
                self.selected = Some(id);
                if !self.properties_manual {
                    self.properties = true;
                }
                self.line = None;
            }
            if response.clicked() && self.tool == Tool::Group {
                if let Some(first) = self.group_start.take() {
                    group_pair = Some((first, id));
                } else {
                    self.group_start = Some(id);
                    self.message = "Choose the second block".into();
                }
            }
            if response.clicked() && self.tool == Tool::Port {
                add = Some((
                    id,
                    response.interact_pointer_pos().unwrap().x >= r.center().x,
                ))
            }
            if response.dragged() && self.tool == Tool::Select {
                let d = ui.input(|i| i.pointer.delta());
                let xy = self.project.layout.get_mut(&id).unwrap();
                xy[0] += d.x / self.zoom;
                xy[1] += d.y / self.zoom;
                self.dirty = true;
            }
            let selected = self.selected == Some(id);
            let (symbol, kind, kind_ink, tint) = match def.kind {
                Kind::Module => (Icon::Chip, "MODULE", colors.module.0, colors.module.1),
                Kind::Combi => (Icon::Gate, "COMBI", colors.combi.0, colors.combi.1),
                Kind::Sequential => (Icon::Register, "SEQUENTIAL", colors.seq.0, colors.seq.1),
            };
            let radius = (5. * self.zoom).round() as u8;
            painter.rect(
                r,
                radius,
                colors.body,
                Stroke::new(1., colors.wire),
                StrokeKind::Inside,
            );
            let head = Rect::from_min_max(
                top + Vec2::splat(1.),
                pos2(r.right() - 1., top.y + 51. * self.zoom),
            );
            painter.rect_filled(
                head,
                CornerRadius {
                    nw: radius,
                    ne: radius,
                    sw: 0,
                    se: 0,
                },
                tint,
            );
            if selected {
                painter.rect_stroke(
                    r.expand(2.),
                    radius.saturating_add(2),
                    Stroke::new(2., colors.trace),
                    StrokeKind::Outside,
                );
            }
            symbol.paint(
                &painter,
                Rect::from_min_size(
                    top + vec2(12., 6.) * self.zoom,
                    Vec2::splat(15. * self.zoom),
                ),
                kind_ink,
            );
            painter.text(
                top + vec2(33., 7.) * self.zoom,
                Align2::LEFT_TOP,
                kind,
                FontId::proportional(10.5 * self.zoom),
                kind_ink,
            );
            painter.with_clip_rect(r.intersect(rect)).text(
                top + vec2(12., 24.) * self.zoom,
                Align2::LEFT_TOP,
                &inst.name,
                FontId::monospace(17. * self.zoom),
                colors.text,
            );
            for p in &def.ports {
                let e = End {
                    instance: id,
                    port: p.id,
                };
                let pos = self.pin(e, origin);
                let traced = (self.focus_port == Some(e) && self.selected == Some(e.instance))
                    || matches!(self.line,Some(Line::Signal(src)) if src==e || self.index.driver(e)==Some(src));
                let color = if traced || self.first == Some(e) {
                    colors.trace
                } else {
                    colors.wire
                };
                let radius = (3.8 * self.zoom).clamp(1.5, 10.);
                painter.circle(
                    pos,
                    radius,
                    if p.output { color } else { colors.body },
                    Stroke::new(1.5, color),
                );
                let candidate = self
                    .first
                    .filter(|a| {
                        *a != e
                            && (snapped == Some(e)
                                || pointer.is_some_and(|mouse| mouse.distance(pos) <= 16.))
                    })
                    .map(|a| self.project.connection_candidate(a, e));
                if snapped == Some(e) {
                    painter.circle_stroke(pos, radius + 3., Stroke::new(1.5, colors.combi.0));
                }
                let name = if p.width > 1 && !p.name.ends_with(']') {
                    format!("{} [{}:0]", p.name, p.width - 1)
                } else {
                    p.name.clone()
                };
                if self.zoom >= 0.55 || traced {
                    let (x, align, clip) = if p.output {
                        (
                            -10.,
                            Align2::RIGHT_CENTER,
                            Rect::from_min_max(pos2(r.center().x + 1., r.top()), r.max),
                        )
                    } else {
                        (
                            10.,
                            Align2::LEFT_CENTER,
                            Rect::from_min_max(r.min, pos2(r.center().x - 1., r.bottom())),
                        )
                    };
                    let column_row = def
                        .ports
                        .iter()
                        .filter(|other| other.output == p.output)
                        .position(|other| other.id == p.id)
                        .unwrap();
                    let shared_row = def
                        .ports
                        .iter()
                        .filter(|other| other.output != p.output)
                        .nth(column_row)
                        .is_some();
                    let clip = if shared_row { clip } else { r };
                    painter.with_clip_rect(clip.intersect(rect)).text(
                        pos + vec2(x, 0.) * self.zoom,
                        align,
                        &name,
                        FontId::monospace(12. * self.zoom),
                        if traced { colors.trace } else { colors.text },
                    );
                }
                let hit = ui.interact(
                    Rect::from_center_size(pos, vec2(18., 18.) * self.zoom),
                    ui.id().with(("pin", id, p.id)),
                    Sense::click_and_drag(),
                );
                let hint = match candidate {
                    Some(Ok(w)) => format!("{}  ·  Connect [{}:0]", name, w.width - 1),
                    Some(Err(reason)) => format!("{}  ·  {}", name, reason),
                    None => name,
                };
                if hit.contains_pointer() && self.first.is_some() {
                    hit.clone().show_tooltip_ui(|ui| {
                        ui.label(&hint);
                    });
                } else {
                    hit.clone().on_hover_text(hint);
                }
                if hit.drag_started() {
                    self.first = Some(e);
                    self.selected = Some(id);
                }
                if hit.drag_stopped() {
                    finished_drag = true;
                }
                if ui
                    .ctx()
                    .pointer_hover_pos()
                    .is_some_and(|mouse| hit.rect.contains(mouse))
                {
                    direct_target = Some(e);
                }
                if hit.clicked() {
                    clicked_pin = Some(e)
                }
            }
        }
        if let Some((a, b)) = group_pair {
            match self.project.create_group(a, b) {
                Ok(id) => {
                    self.dirty = true;
                    self.choose(Tool::Select);
                    self.line = Some(Line::Group(id));
                    if !self.properties_manual {
                        self.properties = true;
                    }
                    self.selected = None;
                }
                Err(e) => self.message = e,
            }
        }
        let snap_click = snapped.is_some()
            && ui.input(|i| i.pointer.button_clicked(PointerButton::Primary))
            && ui.rect_contains_pointer(rect);
        if snap_click {
            clicked_pin = snapped;
        }
        let release_target = snapped.or(direct_target);
        if finished_drag {
            clicked_pin = release_target.filter(|target| Some(*target) != self.first);
            if clicked_pin.is_none() {
                self.first = None;
            }
        }
        if let Some((id, out)) = add {
            self.project.add_port(id, out);
            self.dirty = true;
            self.choose(Tool::Select)
        }
        if let Some(e) = clicked_pin {
            if !self.properties_manual {
                self.properties = true;
            }
            self.selected = Some(e.instance);
            self.line = None;
            if let Some(a) = self.first.take() {
                match self.project.connect(a, e) {
                    Ok(()) => {
                        self.dirty = true;
                        self.message = "Connected".into()
                    }
                    Err(err) => self.message = err,
                }
            } else {
                self.first = Some(e);
                self.message = "Choose the other port · Esc cancels".into()
            }
        }
        if let Some(a) = self.first {
            if let Some(mouse) = ui.ctx().pointer_hover_pos() {
                let target = release_target.filter(|e| *e != a);
                let start = self.world_pin(a);
                let end = target.map_or_else(
                    || ((mouse - origin) / self.zoom).to_pos2(),
                    |e| self.world_pin(e),
                );
                let other = target.map_or(0, |e| e.instance);
                let (src, dst, ids) = if self.project.port(a).unwrap().output {
                    (start, end, (a.instance, other))
                } else {
                    (end, start, (other, a.instance))
                };
                if let Some(path) = self.router.preview(ids, src, dst) {
                    let screen: Vec<_> = path
                        .iter()
                        .map(|p| origin + p.to_vec2() * self.zoom)
                        .collect();
                    let valid =
                        target.is_some_and(|e| self.project.connection_candidate(a, e).is_ok());
                    painter.add(Shape::line(
                        rounded_route(&screen, 5. * self.zoom),
                        Stroke::new(1.8, if valid { colors.combi.0 } else { colors.wire }),
                    ));
                }
            }
        }
        if bg.clicked() && !snap_click {
            if let Some(pos) = bg.interact_pointer_pos() {
                match self.tool {
                    Tool::Place(kind) => {
                        let local = (pos - origin) / self.zoom;
                        self.line = None;
                        self.selected = Some(self.project.place(kind, [local.x, local.y]));
                        if !self.properties_manual {
                            self.properties = true;
                        }
                        self.dirty = true;
                        self.choose(Tool::Select)
                    }
                    Tool::Select => {
                        self.selected = None;
                        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
                        let mut tied = Vec::new();
                        for &(distance, line) in &hits {
                            if distance > hits[0].0 + 0.75 {
                                break;
                            }
                            if !tied.contains(&line) {
                                tied.push(line);
                            }
                        }
                        self.line = if tied.is_empty() {
                            None
                        } else {
                            let next = tied
                                .iter()
                                .position(|line| Some(*line) == self.line)
                                .map_or(0, |n| (n + 1) % tied.len());
                            {
                                if !self.properties_manual {
                                    self.properties = true;
                                }
                                Some(tied[next])
                            }
                        };
                        self.first = None
                    }
                    _ => {}
                }
            }
        }
    }
}
impl eframe::App for Editor {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            if self.discard() {
                self.allow_close = true
            } else {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose)
            }
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.choose(Tool::Select)
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::S)) {
            self.save()
        }
        if ctx.input_mut(|i| {
            i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Z)
                || i.consume_key(Modifiers::CTRL, Key::Y)
        }) {
            self.history_step(true)
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Z)) {
            self.history_step(false)
        }
        self.header(ctx);
        if self.import_job.as_ref().is_some_and(|j| j.is_finished()) {
            match self.import_job.take().unwrap().join() {
                Ok(Ok(netlist)) => {
                    self.message.clear();
                    self.rtl = Some(netlist);
                }
                Ok(Err(e)) => self.message = e,
                Err(_) => self.message = "Import worker stopped".into(),
            }
        } else if self.import_job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        self.import_dialog(ctx);
        TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(if self.message.is_empty() {
                    self.tool.hint()
                } else {
                    &self.message
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.small(format!(
                        "{} blocks   ·   {} connections",
                        self.project.instances.len(),
                        self.project.connections.len()
                    ));
                });
            });
        });
        let was_dirty = self.dirty;
        self.dirty = false;
        self.sidebar(ctx);
        TopBottomPanel::top("sheet_tab")
            .frame(
                Frame::NONE
                    .fill(CHROME)
                    .inner_margin(Margin::symmetric(6, 2)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    Frame::NONE
                        .fill(SURFACE)
                        .inner_margin(Margin::symmetric(9, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if self.parent.is_some() && ui.button("← Parent").clicked() {
                                    self.ascend = true;
                                }
                                Icon::Sheet.mark(ui, 16.);
                                ui.label(format!(
                                    "{}{}",
                                    self.instance_path(),
                                    if was_dirty { "  •" } else { "" }
                                ));
                            })
                        });
                });
            });
        self.inspector(ctx);
        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
            let rect = ui.max_rect();
            self.canvas(ui);
            self.palette(ui, rect);
        });
        if self.dirty {
            self.history
                .record(&self.project, ctx.input(|i| i.pointer.primary_down()));
            self.dirty = self.project != self.history.saved;
        } else {
            self.dirty = was_dirty;
        }
        if !ctx.input(|i| i.pointer.primary_down()) {
            self.history.dragging = false;
        }
        if self.ascend {
            self.ascend = false;
            self.leave_module();
        } else if let Some((id, pin)) = self.descend.take() {
            let focus = self.child_focus.take();
            self.enter_module(id, pin);
            if let Some(child) = focus.filter(|id| self.project.instances.contains_key(id)) {
                self.selected = Some(child);
                self.navigation = Some(Navigate::Instance(child));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uart_fanout_index_and_snap_follow_disconnect() {
        let project: Project =
            serde_json::from_str(include_str!("../examples/uart/views/uart/project.json")).unwrap();
        let mut editor = Editor::with_project(project);
        let w = editor
            .project
            .connections
            .iter()
            .find(|w| editor.project.port(w.from).unwrap().name == "prescale")
            .unwrap()
            .clone();
        editor.index.sync(&editor.project.connections);
        assert_eq!(editor.index.receivers(w.from).len(), 2);
        assert_eq!(editor.index.driver(w.to), Some(w.from));
        let mouse = editor.pin(w.to, Pos2::ZERO) - vec2(14., 0.);
        assert_eq!(editor.snap_target(w.from, mouse, Pos2::ZERO), None);
        editor.project.connections.retain(|wire| wire.to != w.to);
        editor.index.sync(&editor.project.connections);
        assert_eq!(editor.index.receivers(w.from).len(), 1);
        assert_eq!(editor.index.driver(w.to), None);
        assert_eq!(editor.snap_target(w.from, mouse, Pos2::ZERO), Some(w.to));
        let def = editor.project.instances[&w.to.instance].definition;
        editor
            .project
            .definitions
            .get_mut(&def)
            .unwrap()
            .ports
            .iter_mut()
            .find(|p| p.id == w.to.port)
            .unwrap()
            .width = 8;
        assert_eq!(editor.snap_target(w.from, mouse, Pos2::ZERO), None);
    }
    #[test]
    fn uart_routes_clear_all_intermediate_blocks_and_preserve_selection() {
        let netlist = crate::rtl::Netlist::read(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/uart/netlist.json"),
        )
        .unwrap();
        let mut root = Editor::with_project(netlist.project("uart").unwrap());
        let w = root
            .project
            .connections
            .iter()
            .find(|w| root.project.port(w.from).unwrap().name == "prescale")
            .unwrap()
            .clone();
        root.line = Some(Line::Signal(w.from));
        let key = root.project.definitions[&root.project.instances[&w.to.instance].definition]
            .rtl_type
            .clone()
            .unwrap();
        let pin = crate::review::boundary(&root.project, w.to, &root.project.modules[&key])[0];
        root.enter_module(w.to.instance, Some(pin));
        assert_eq!(root.line, Some(Line::Signal(pin)));
        root.project.review.set_color(pin, [1, 2, 3]);
        root.leave_module();
        assert_eq!(root.line, Some(Line::Signal(w.from)));
        assert_eq!(
            root.project.modules[&key].review.color(pin),
            Some([1, 2, 3])
        );
        let dir = tempfile::tempdir().unwrap();
        root.project.save(dir.path()).unwrap();
        assert!(Project::load(dir.path()).unwrap() == root.project);
        let mut total = 0;
        for module in ["uart", "uart_rx", "uart_tx"] {
            let e = Editor::with_project(netlist.project(module).unwrap());
            let mut router = crate::router::Router::default();
            let boxes: std::collections::BTreeMap<_, _> = e
                .project
                .instances
                .keys()
                .map(|&id| (id, e.block_rect(id)))
                .collect();
            router.update(boxes.clone());
            let mut lanes = crate::canvas::Lanes::default();
            lanes.update(
                e.project
                    .connections
                    .iter()
                    .map(|w| (w.from, e.world_pin(w.from).x, e.world_pin(w.to).x)),
            );
            for wire in &e.project.connections {
                let path = router
                    .path(
                        (wire.from.instance, wire.to.instance),
                        e.world_pin(wire.from),
                        e.world_pin(wire.to),
                        lanes.get(e.world_pin(wire.to).x, wire.from),
                    )
                    .expect("unroutable UART connection");
                let rounded = rounded_route(path, 5.);
                for (&id, r) in &boxes {
                    if id == wire.from.instance || id == wire.to.instance {
                        continue;
                    }
                    for pair in rounded.windows(2) {
                        assert!(
                            !r.intersects(Rect::from_two_pos(pair[0], pair[1])),
                            "wire crosses intermediate block in {module}"
                        );
                    }
                }
                total += 1;
            }
        }
        assert_eq!(total, 1101);
    }
    #[test]
    fn junction_marks_shared_departure_only() {
        let a = [pos2(0., 0.), pos2(20., 0.), pos2(20., 10.)];
        let b = [pos2(0., 0.), pos2(40., 0.), pos2(40., 10.)];
        assert_eq!(branch_point(&a, &b), Some(pos2(20., 0.)));
        assert_eq!(branch_point(&a, &a), None);
        assert_eq!(branch_point(&a, &[pos2(10., -10.), pos2(10., 10.)]), None);
    }
    #[test]
    fn workspace_preferences_survive_project_switch_and_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs/theme.json");
        assert_eq!(CanvasTheme::load(&path), CanvasTheme::Porcelain);
        CanvasTheme::Midnight.save(&path).unwrap();
        let mut e = Editor::with_project(Project::example());
        e.theme = CanvasTheme::load(&path);
        e.properties_manual = true;
        e.grid_pattern = Grid::Lines;
        e.reset(Project::empty(), None);
        assert_eq!(e.theme, CanvasTheme::Midnight);
        assert!(e.properties_manual && e.grid_pattern == Grid::Lines && !e.dirty);
        CanvasTheme::Porcelain.save(&path).unwrap();
        assert_eq!(CanvasTheme::load(&path), CanvasTheme::Porcelain);
    }
    #[test]
    fn independent_port_columns_and_connection_preview() {
        let mut p = Project::example();
        let w = p.connections[0].clone();
        let out = p.add_port(w.to.instance, true);
        let source = End {
            instance: w.to.instance,
            port: out,
        };
        assert!(p.connection_candidate(source, w.to).is_err());
        let input = p.add_port(w.from.instance, false);
        let sink = End {
            instance: w.from.instance,
            port: input,
        };
        let new_wire = p.connection_candidate(source, sink).unwrap();
        assert_eq!(p.connections.len(), 1);
        p.connect(source, sink).unwrap();
        assert!(p.connections[1] == new_wire);
        let e = Editor::with_project(p);
        assert_eq!(e.pin(source, Pos2::ZERO).y, e.pin(w.to, Pos2::ZERO).y);
        assert!(e.pin(source, Pos2::ZERO).x > e.pin(w.to, Pos2::ZERO).x);
    }
    #[test]
    fn undo_width_edit_restores_every_receiver() {
        let mut p = Project::example();
        let w = p.connections[0].clone();
        let copy = p.instantiate(p.instances[&w.to.instance].definition, [20., 20.]);
        p.connect(
            w.from,
            End {
                instance: copy,
                port: w.to.port,
            },
        )
        .unwrap();
        for d in p.definitions.values_mut() {
            for port in &mut d.ports {
                port.width = 16;
            }
        }
        for wire in &mut p.connections {
            wire.width = 16;
        }
        let mut editor = Editor::with_project(p.clone());
        let def = p.instances[&copy].definition;
        editor.project.definitions.get_mut(&def).unwrap().ports[0].width = 8;
        editor.project.trim_connections();
        editor.history.record(&editor.project, false);
        editor.history_step(false);
        assert!(editor.project == p);
        assert!(!editor.dirty);
        editor.history_step(true);
        assert!(editor.project.connections.iter().all(|w| w.width == 8));
        assert!(editor.dirty);
    }
    #[test]
    fn canvas_places_block_and_connects_pins() {
        let ctx = Context::default();
        let mut editor = Editor::with_project(Project::example());
        editor.project.connections.clear();
        fn frame(ctx: &Context, editor: &mut Editor, events: Vec<Event>) {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 600.))),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ctx, |ui| editor.canvas(ui));
            });
        }
        fn click(ctx: &Context, editor: &mut Editor, pos: Pos2) {
            for pressed in [true, false] {
                frame(
                    ctx,
                    editor,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
        }
        frame(&ctx, &mut editor, vec![]);
        let pins: Vec<_> = editor
            .project
            .instances
            .iter()
            .map(|(&instance, i)| {
                let port = editor.project.definitions[&i.definition].ports[0].id;
                editor.pin(End { instance, port }, Pos2::ZERO)
            })
            .collect();
        click(&ctx, &mut editor, pins[0]);
        click(&ctx, &mut editor, pins[1] - vec2(13., 0.));
        assert_eq!(editor.project.connections.len(), 1);
        editor.choose(Tool::Place(Kind::Module));
        click(&ctx, &mut editor, pos2(600., 200.));
        assert_eq!(editor.project.instances.len(), 3);
        let wire = editor.project.connections[0].clone();
        click(
            &ctx,
            &mut editor,
            pos2((pins[0].x + pins[1].x) * 0.5, (pins[0].y + pins[1].y) * 0.5),
        );
        assert_eq!(editor.line, Some(Line::Signal(wire.from)));
        editor.choose(Tool::Group);
        click(&ctx, &mut editor, pos2(120., 125.));
        click(&ctx, &mut editor, pos2(360., 228.));
        let group = *editor.project.groups.keys().next().unwrap();
        assert_eq!(editor.line, Some(Line::Group(group)));
        editor.project.new_member(group, true, "done", 4).unwrap();
        editor.navigation = Some(Navigate::Instance(wire.to.instance));
        frame(&ctx, &mut editor, vec![]);
        let center =
            editor.block_rect(wire.to.instance).center().to_vec2() * editor.zoom + editor.pan;
        assert!((center - vec2(450., 300.)).length() < 0.01);
        editor.navigation = Some(Navigate::Fit);
        frame(&ctx, &mut editor, vec![]);
        let view = Rect::from_min_size(Pos2::ZERO, vec2(900., 600.));
        for id in editor.project.instances.keys() {
            let r = editor.block_rect(*id);
            assert!(view.contains(Pos2::ZERO + editor.pan + r.min.to_vec2() * editor.zoom));
            assert!(view.contains(Pos2::ZERO + editor.pan + r.max.to_vec2() * editor.zoom));
        }
    }
}
