mod block_symbols;
#[cfg(feature = "software")]
mod sprites;
mod external;
mod group_ports;
mod hierarchy;
mod hierarchy_tree;
mod hover;
mod hsr;
mod import_review;
mod import_ui;
mod rdl_compare;
mod inspector;
mod inspector_style;
mod logic;
mod navigation;
mod note_pick;
mod note_view;
mod problems;
mod projects;
mod rtl_options;
mod rtl_compare;
mod registers;
mod search;
mod shortcuts;
mod tool_settings;
mod welcome;
mod trace_view;
mod wire_bridges;
#[cfg(feature = "software")]
mod wire_raster;
#[cfg(test)]
mod pan_performance;
mod wire_palette;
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
    LogicBlock,
    Hsr,
    Port,
    Wire,
    Group,
}
const TOOLS: [(Tool, Icon, &str); 9] = [
    (Tool::Select, Icon::Cursor, "Select"),
    (Tool::Place(Kind::Module), Icon::Chip, "Module"),
    (Tool::LogicBlock, Icon::LogicBlock, "Logic Block"),
    (Tool::Place(Kind::Combi), Icon::Gate, "Combi"),
    (Tool::Place(Kind::Sequential), Icon::Register, "Sequential"),
    (Tool::Port, Icon::Port, "Port"),
    (Tool::Wire, Icon::Wire, "Connect"),
    (Tool::Group, Icon::Bundle, "Signal Group"),
    (Tool::Hsr, Icon::Sheet, "HSR"),
];
impl Tool {
    fn hint(self) -> &'static str {
        match self {
            Self::Select => "Drag blocks to move  ·  Middle-drag to pan",
            Self::Hsr | Self::LogicBlock | Self::Place(_) => "Click the canvas to place a block",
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
    Hsr(Id),
    Fit,
    Instance(Id),
    Reveal(Id),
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
    trail: navigation::Trail,
    log: crate::session_log::Log,
    hsr_selection: Option<Id>,
    hsr_filter: String,
    trace_view: trace_view::TraceView,
    logic_dialog: logic::LogicDialog,
    menu_open: bool,
    note_pick: Option<note_pick::Pick>,
    note_view: Option<note_view::NoteView>,
    descend: Option<(Id, Option<End>)>,
    ascend: bool,
    section: inspector::Section,
    focus_port: Option<End>,
    child_focus: Option<Id>,
    parent: Option<(Box<Editor>, String, String, Id)>,
    group_layout: group_ports::Layout,
    router: crate::router::Router,
    wire_cache: wire_bridges::Cache,
    tree: hierarchy_tree::HierarchyTree,
    welcome: Option<welcome::Start>,
    settings_dialog: Option<crate::trace_settings::Settings>,
    theme: CanvasTheme,
    properties: bool,
    rtl: Option<crate::rtl::Netlist>,
    rdl_job: Option<projects::RdlJob>,
    registers: registers::RegisterView,
    scroll_note: bool,
    changes: Vec<crate::rtl_changes::Change>,
    compare_open: bool,
    import_review: import_review::State,

    review_source: Option<Box<Editor>>,
    import_job: Option<crate::rtl::progress::Job<RtlImportStep>>,
    discovery_elapsed: std::time::Duration,
    import_messages: Vec<String>,
    rtl_top: Option<crate::rtl::TopImport>,
    pub(crate) launch_defines: Vec<String>,
    rtl_options: Option<rtl_options::Dialog>,
    properties_manual: bool,
    grid: bool,
    grid_pattern: Grid,
    index: ConnectionIndex,
    lanes: crate::canvas::Lanes,
    project: Project,
    search: search::Search,
    problems: problems::Panel,
    disk: Option<crate::disk::Watch>,
    directory: Option<PathBuf>,
    selected: Option<Id>,
    tool: Tool,
    first: Option<End>,
    pan: Vec2,
    middle_panning: bool,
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
enum RtlImportStep {
    Choose(crate::rtl::TopImport),
    Ready(Box<Project>, String, Vec<String>),
}
impl RtlImportStep {
    fn compile(input: crate::rtl::TopImport, name: String) -> Result<Self, String> {
        let (project, messages) = input.design(&name)?;
        Ok(Self::Ready(Box::new(project), name, messages))
    }
}
impl Editor {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut fonts = FontDefinitions::default();
        const FACE: &str = "D2Coding";
        fonts.font_data.insert(
            FACE.into(),
            FontData::from_static(include_bytes!("../assets/fonts/D2Coding-Regular.ttf")).into(),
        );
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.entry(family).or_default().insert(0, FACE.into());
        }
        cc.egui_ctx.set_fonts(fonts);
        let mut style = (*cc.egui_ctx.style()).clone();
        for role in [TextStyle::Body, TextStyle::Button, TextStyle::Monospace] {
            style.text_styles.get_mut(&role).unwrap().size = inspector_style::DATA_TEXT_SIZE;
        }
        style.text_styles.get_mut(&TextStyle::Small).unwrap().size = 11.;
        style.visuals = Visuals::dark();
        style.visuals.interact_cursor = Some(CursorIcon::PointingHand);
        style.visuals.panel_fill = SURFACE;
        style.visuals.selection.bg_fill = BLUE;
        style.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(56, 61, 67);
        style.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(74, 84, 93);
        style.visuals.override_text_color = Some(Color32::from_rgb(220, 225, 228));
        style.visuals.extreme_bg_color = CHROME;
        style.spacing.interact_size.y = Icon::BUTTON_HEIGHT;
        style.spacing.button_padding = vec2(8., 3.);
        style.spacing.item_spacing = vec2(8., 7.);
        cc.egui_ctx.set_theme(Theme::Dark);
        let mut light = style.clone();
        light.visuals = Visuals::light();
        light.visuals.interact_cursor = Some(CursorIcon::PointingHand);
        light.visuals.panel_fill = Color32::from_rgb(244, 246, 248);
        light.visuals.extreme_bg_color = Color32::WHITE;
        light.visuals.selection.bg_fill = Color32::from_rgb(202, 225, 245);
        light.visuals.selection.stroke.color = Color32::from_rgb(31, 72, 108);
        light.visuals.hyperlink_color = Color32::from_rgb(17, 91, 158);
        cc.egui_ctx.set_style_of(Theme::Light, light);
        cc.egui_ctx.set_style_of(Theme::Dark, style);
        let mut editor = Self::with_project(Project::empty());
        editor.welcome = Some(welcome::Start::load());
        if let Some(path) = CanvasTheme::settings_path() {
            editor.theme = CanvasTheme::load(&path);
        }
        editor
    }
    fn with_project(project: Project) -> Self {
        let selected = project.instances.keys().next().copied();
        Self {
            trail: Default::default(),
            log: Default::default(),
            tree: Default::default(),
            trace_view: Default::default(),
            logic_dialog: Default::default(),
            menu_open: false,
            note_pick: None,
            note_view: None,
            descend: None,
            ascend: false,
            parent: None,
            section: inspector::Section::Ports,
            focus_port: None,
            child_focus: None,
            group_layout: Default::default(),
            router: Default::default(),
            wire_cache: Default::default(),
            welcome: None,
            settings_dialog: None,
            theme: CanvasTheme::default(),
            properties: false,
            rtl: None,
            rdl_job: None,
            registers: Default::default(),
            scroll_note: false,
            changes: Vec::new(),
            compare_open: false,
            import_review: Default::default(),

            review_source: None,
            import_job: None,
            discovery_elapsed: std::time::Duration::ZERO,
            import_messages:vec![],
            rtl_top: None,
            launch_defines: Vec::new(),
            rtl_options: None,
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
            search: Default::default(),
            hsr_selection: None,
            hsr_filter: String::new(),
            problems: Default::default(),
            disk: None,
            directory: None,
            selected,
            tool: Tool::Select,
            first: None,
            pan: Vec2::ZERO,
            middle_panning: false,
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
            std::mem::take(&mut self.launch_defines),
        );
        *self = Self::with_project(p);
        (
            self.theme,
            self.properties,
            self.properties_manual,
            self.grid,
            self.grid_pattern,
            self.launch_defines,
        ) = preferences;
        self.directory = dir;
        if let Some(dir) = &self.directory { welcome::remember(dir); }
        self.navigation = Some(Navigate::Fit);
    }
    fn open(&mut self) {
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            self.open_project(dir);
        }
    }
    pub fn open_project(&mut self, dir: PathBuf) {
        if let Err(e) = self.open_disk(dir) {
            self.log.error("APP", &e);
            self.message = e;
        }
    }
    fn import_top(&mut self, input: crate::rtl::TopImport, name: String) {
        self.log.info("RTL", format!("Top: {name}"));
        self.message = format!("Resolving RTL dependencies for {name}…");
        self.import_job = Some(crate::rtl::progress::Job::logged(
            self.log.clone(),
            true,
            move || RtlImportStep::compile(input, name),
        ));
    }
    fn poll_rtl(&mut self, ctx: &Context) {
        if self
            .root()
            .import_job
            .as_ref()
            .is_some_and(|j| j.is_finished())
        {
            self.return_to_root();
            let job = self.import_job.take().unwrap();
            let elapsed = job.elapsed();
            match job.join() {
                Ok(Ok(RtlImportStep::Choose(input))) => {
                    self.discovery_elapsed = elapsed;
                    if let [name] = input.choices.as_slice() {
                        let name = name.clone();
                        self.import_top(input, name);
                        ctx.request_repaint();
                    } else {
                        self.message.clear();
                        self.rtl_top = Some(input);
                    }
                }
                Ok(Ok(RtlImportStep::Ready(project, name, warnings))) => {
                    let path = self.import_review.pending_source.take().unwrap_or_default();
                    self.log.info(
                        "RTL",
                        format!(
                            "Import result · {} · {} messages · {:.2}s",
                            crate::rtl::ImportSummary::new(&project),
                            warnings.len(),
                            self.log.elapsed()
                        ),
                    );
                    self.receive_rtl(*project, path, name, warnings);
                }
                Ok(Err(e)) => {
                    if e == "RTL import cancelled" {
                        self.log.info("RTL", &e)
                    } else {
                        let source = if e.starts_with("Slang:") {
                            "SLANG"
                        } else if e.starts_with("RTL elaboration") || e.starts_with("RTL check") {
                            "YOSYS"
                        } else {
                            "RTL"
                        };
                        for (i, line) in e.lines().enumerate() {
                            if i == 0
                                || line.contains("error:")
                                || line.contains("ERROR:")
                                || line.contains("Warning:")
                            {
                                self.log.error(source, line);
                            }
                        }
                        self.log.error(
                            "RTL",
                            format!("Import stopped after {:.2}s", self.log.elapsed()),
                        );
                    }
                    if e != "RTL import cancelled" {
                        self.import_messages = vec![format!("Error · {e}")];
                    }
                    self.message = e;
                }
                Err(_) => {
                    self.log.error("RTL", "Import worker stopped");
                    self.message = "Import worker stopped".into()
                }
            }
        } else if let Some(job) = &self.root().import_job {
            Window::new("Importing RTL")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.set_width(435.);
                    let (current, percent) = job.overall();
                    let elapsed = (self.root().discovery_elapsed + job.elapsed()).as_secs();
                    let phases = crate::rtl::progress::PHASES;
                    ui.strong(format!("Stage {} / {}   ·   {}", current + 1, phases.len(), phases[current]));
                    ui.add(ProgressBar::new(percent as f32 / 100.)
                        .text(format!("Estimated {percent}%   ·   Elapsed {}:{:02}", elapsed / 60, elapsed % 60)));
                    ui.separator();
                    for (i, name) in crate::rtl::progress::PHASES.iter().enumerate() {
                        let label = format!("{}. {name}", i + 1);
                        if i == current {
                            ui.strong(format!("> {label}"));
                        } else if i < current {
                            ui.label(format!("✓ {label}"));
                        } else {
                            ui.weak(label);
                        }
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.add(Label::new(job.status()).wrap());
                    });
                    if ui.button("Cancel").clicked() {
                        job.cancel();
                    }
                });
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        self.import_dialog(ctx);
    }
    fn import_dialog(&mut self, ctx: &Context) {
        if self.rtl_options.is_some() {
            self.show_rtl_options(ctx);
            return;
        }
        if let Some(input) = &self.rtl_top {
            let mut open = true;
            let mut choice = None;
            Window::new("Choose top RTL module").open(&mut open).show(ctx, |ui| {
                for name in &input.choices {
                    if ui.button(name).clicked() {
                        choice = Some(name.clone());
                    }
                }
            });
            if let Some(name) = choice {
                let input = self.rtl_top.take().unwrap();
                self.import_top(input, name);
            } else if !open {
                self.log.info("RTL", "Top selection cancelled");
                self.rtl_top = None;
                self.message.clear();
            }
            return;
        }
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
            let mut warnings = netlist.warnings.clone();
            match netlist.outline(&key, &mut warnings) {
                Ok(project) => {
                    let path = self.import_review.pending_source.take().unwrap_or_default();
                    self.receive_rtl(project,path,key,warnings);
                }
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
        if self.import_review.preview_open(){
            self.message="Confirm or cancel the pending changes before saving".into();
            return;
        }
        if self.root().review_source.as_ref().is_some_and(|s|s.directory.is_some()) && (self.root().directory.is_none() || self.compare_open && self.reviewing_source()){
            self.return_to_root();
            if self.has_changes() && !self.compare_open {
                self.message="Temporary RTL edits · Use Save As Project to keep a separate copy".into();
                return;
            }
            let source=self.review_source.as_mut().unwrap();
            source.save_project(false);
            self.message=format!("Original project · {}",source.message);
        }else{
            self.save_project(false);
        }
    }
    fn choose(&mut self, tool: Tool) {
        self.note_pick = None;
        self.tool = tool;
        self.group_start = None;
        self.first = None;
        self.message.clear()
    }
    fn header(&mut self, ctx: &Context) {
        self.menu_open = false;
        self.show_tool_settings(ctx);
        TopBottomPanel::top("commands")
            .frame(
                Frame::NONE
                    .fill(ctx.style().visuals.window_fill)
                    .inner_margin(Margin::symmetric(10, 4)),
            )
            .show(ctx, |ui| {
                ui.spacing_mut().interact_size.y = Icon::BUTTON_HEIGHT;
                ui.spacing_mut().button_padding = vec2(8., 3.);
                ui.horizontal(|ui| {
                    crate::icons::app_mark(ui, 23.);
                    ui.label(RichText::new("BeyondRTL").size(16.).strong());
                    if self.root().has_comparison() {
                        if ui.button("RTL Changes").on_hover_text("Compare the project with the last RTL import").clicked(){
                            self.open_comparison();
                        }
                    }
                    if self.root().review_source.is_some() && ui.button(self.root().back_label()).clicked(){
                        self.leave_rtl_review();
                    }
                    ui.separator();
                    if Icon::Search
                        .button(ui, "Search design (Ctrl+P)", self.search.open, true)
                        .clicked()
                    {
                        self.start_search(None);
                    }
                    ui.menu_button("File", |ui| {
                        self.menu_open = true;
                        self.project_menu(ui);
                    });
                    ui.menu_button("Edit", |ui| {
                        self.menu_open = true;
                        if ui
                            .add_enabled(
                                !self.command_history().undo.is_empty(),
                                Button::new("Undo     Ctrl+Z"),
                            )
                            .clicked()
                        {
                            self.history_step(false);
                            ui.close_menu()
                        }
                        if ui
                            .add_enabled(
                                !self.command_history().redo.is_empty(),
                                Button::new("Redo     Ctrl+Y"),
                            )
                            .clicked()
                        {
                            self.history_step(true);
                            ui.close_menu()
                        }
                    });
                    let drawing = !self.registers.open && !self.trace_view.open;
                    ui.menu_button("View", |ui| {
                        self.menu_open = true;
                        if drawing && ui
                            .checkbox(&mut self.properties, "Properties panel")
                            .changed()
                        {
                            self.properties_manual = true;
                        }
                        ui.checkbox(&mut self.tree.show_removed,"Show optimized-out RTL");
                        if ui.button("Tool settings…").clicked() {
                            self.settings_dialog = Some(crate::trace_settings::Settings::load());
                            ui.close_menu();
                        }
                        ui.menu_button("Workspace theme", |ui| {
                            for (theme, name) in [
                                (CanvasTheme::Porcelain, "Porcelain · Light"),
                                (CanvasTheme::Midnight, "Midnight · Dark"),
                            ] {
                                if ui.radio(self.theme == theme, name).clicked() {
                                    self.theme = theme;
                                    let saved = CanvasTheme::settings_path()
                                        .ok_or_else(|| {
                                            "Settings directory unavailable".to_string()
                                        })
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
                        if !drawing {
                            if self.trace_view.open && ui.button("Fit trace").clicked() {
                                self.trace_view.fit_requested = true;
                                ui.close_menu();
                            }
                            return;
                        }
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
                    if drawing {
                        ui.menu_button("Place", |ui| {
                            self.menu_open = true;
                            if ui.button("Group existing logic…").clicked() {
                                self.edit_logic(None);
                                ui.close_menu();
                            }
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
                    }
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
                        .button(
                            ui,
                            "Undo (Ctrl+Z)",
                            false,
                            !self.command_history().undo.is_empty(),
                        )
                        .clicked()
                    {
                        self.history_step(false)
                    }
                    if Icon::Redo
                        .button(
                            ui,
                            "Redo (Ctrl+Y)",
                            false,
                            !self.command_history().redo.is_empty(),
                        )
                        .clicked()
                    {
                        self.history_step(true)
                    }
                    if ui
                        .button(format!("Follow-ups  {}", self.note_links(None).len()))
                        .clicked()
                    {
                        self.problems.open = Some(problems::Tab::Follow);
                    }
                    if self.registers.open {
                        return;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if self.trace_view.open {
                            if Icon::Fit.button(ui, "Fit trace", false, true).clicked() {
                                self.trace_view.fit_requested = true;
                            }
                            ui.small(format!("{:.0}%", self.trace_view.zoom * 100.));
                            return;
                        }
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
            .fill(ui.visuals().selection.bg_fill)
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
                Self::panel_heading(ui, "Hierarchy");
                let query = self.hierarchy_controls(ui);
                ScrollArea::both()
                    .id_salt("hierarchy_scroll")
                    .show(ui, |ui| {
                        self.hierarchy_rows(ui, &query);
                        self.signal_group_tree(ui, &query);
                    });
            });
    }
    fn palette(&mut self, parent: &mut Ui, rect: Rect) {
        let anchor = pos2(rect.center().x - 165., rect.top() + 12.);
        let mut palette = parent.new_child(
            UiBuilder::new()
                .id_salt("palette")
                .max_rect(Rect::from_min_size(anchor, vec2(330., 37.)))
                .layout(Layout::top_down(Align::Min)),
        );
        let ui = &mut palette;
        let panel = Frame::NONE
            .fill(ui.visuals().window_fill)
            .corner_radius(5)
            .inner_margin(Margin::symmetric(6, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.;
                    for (index, (t, icon, name)) in TOOLS.into_iter().enumerate() {
                        if t == Tool::Place(Kind::Module) || t == Tool::Wire {
                            ui.separator();
                        }
                        let response = icon.button(ui, name, self.tool == t, true);
                        ui.painter().text(
                            response.rect.right_bottom() - vec2(1., 0.),
                            Align2::RIGHT_BOTTOM,
                            (index + 1).to_string(),
                            FontId::monospace(9.),
                            ui.visuals().text_color(),
                        );
                        if response.clicked() {
                            self.choose(t);
                        }
                    }
                });
            });
        parent.data_mut(|d| {
            d.insert_temp(parent.id().with("tool_palette_bounds"), panel.response.rect)
        });
    }
    fn command_history(&self) -> &History {
        if self.compare_open { &self.comparison_target().history } else {&self.history}
    }
    fn history_step(&mut self, redo: bool) {
        if self.compare_open && self.reviewing_source() {
            if let Some(source) = self.review_source.as_mut() {
                source.history_step(redo);
                self.refresh_comparison();
                return;
            }
        }
        self.note_pick = None;
        if let Some(p) = self.history.step(redo) {
            self.problems.refresh = true;
            self.note_view = None;
            self.trace_view.stale = true;
            self.project = p;
            self.dirty = self.project != self.history.saved;
            self.selected = self
                .selected
                .filter(|id| self.project.instances.contains_key(id));
            self.line = None;
            self.choose(Tool::Select);
            if self.compare_open {self.refresh_comparison();}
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
                let picker_id = ui.make_persistent_id((
                    "wire-color",
                    self.module_path(),
                    source.instance,
                    source.port,
                ));
                if wire_palette::picker(ui, picker_id, &mut rgb) {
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
                let mut range_edit = None;
                for &i in self.index.receivers(source) {
                    let w = &self.project.connections[i];
                    if ui
                        .link(format!(
                            "{}  {}",
                            self.end_label(w.to),
                            self.project.port(w.to).and_then(|p| p.real_type).map_or_else(
                                || format!("[{}:0]", w.width - 1),
                                |t| t.label().to_owned()
                            )
                        ))
                        .clicked()
                    {
                        self.navigation = Some(Navigate::Instance(w.to.instance));
                    }
                    if self.project.port(w.from).unwrap().width > 1 {
                        ui.push_id((self.module_path(), w.from, w.to), |ui| {
                            if let Some((msb, lsb)) = source_range_menu(
                                ui,
                                w,
                                self.project.port(w.from).unwrap(),
                                self.project.port(w.to).unwrap(),
                            ) {
                                range_edit = Some((w.to, msb, lsb));
                            }
                        });
                    }
                    let d = &self.project.definitions
                        [&self.project.instances[&w.to.instance].definition];
                    ui.label(crate::review::role(&self.project, w.to));
                    if let Some(child) = d
                        .rtl_type
                        .as_ref()
                        .and_then(|key| self.project.modules.get(key))
                    {
                        for pin in crate::review::boundary(&self.project, w.to, child) {
                            if ui
                                .button(format!("Inside · {}", child.port(pin).unwrap().name))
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
                            .button(format!("Group · {}", self.project.groups[&id].name))
                            .clicked()
                        {
                            self.line = Some(Line::Group(id));
                        }
                    }
                }
                if let Some((to, msb, lsb)) = range_edit {
                    match self.project.set_source_range(to, msb, lsb) {
                        Ok(()) => self.dirty = true,
                        Err(e) => self.message = e,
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
                            .button(format!("Include {}.{}", inst.name, port.name))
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
        let (rows, width) = if let Some(cols) = self.group_layout.blocks.get(&id) {
            (cols.rows[0].max(cols.rows[1]).max(1), cols.width)
        } else {
            let outputs = d.ports.iter().filter(|p| p.output).count();
            (
                outputs.max(d.ports.len() - outputs).max(1),
                d.diagram_width(),
            )
        };
        let mut r = Rect::from_min_size(
            pos2(x, y),
            vec2(width, FIRST_PIN + 18. + ROW * (rows - 1) as f32),
        );
        if let Some(g) = self
            .project
            .logic_owner(id)
            .and_then(|owner| self.project.logic_blocks.get(&owner))
            .filter(|g| g.expanded)
        {
            r = r.translate(vec2(g.member_offset[0], g.member_offset[1]));
        }
        if let Some(g) = self.project.logic_blocks.get(&id).filter(|g| g.expanded) {
            for m in &g.members {
                r = r.union(self.block_rect(*m).expand2(vec2(36., 18.)));
            }
        }
        r
    }
    fn navigate(&mut self, rect: Rect) {
        match self.navigation.take() {
            Some(Navigate::Hsr(id)) => {
                if let Some(b) = self.project.hsr.get(&id) {
                    self.pan = rect.size() * 0.5
                        - (vec2(b.position[0], b.position[1]) + vec2(117., 32.)) * self.zoom;
                }
            }
            Some(Navigate::Reveal(id))
                if self.project.instances.contains_key(&id)
                    && rect.intersects(self.screen_block(id, rect.min + self.pan)) => {}
            Some(Navigate::Instance(id) | Navigate::Reveal(id))
                if self.project.instances.contains_key(&id) =>
            {
                self.pan = rect.size() * 0.5 - self.block_rect(id).center().to_vec2() * self.zoom;
            }
            Some(Navigate::Fit) => {
                let bounds = self
                    .project
                    .instances
                    .keys()
                    .fold(self.hsr_bounds(), |r, id| r.union(self.block_rect(*id)));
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
        let bounds = self.block_rect(e.instance);
        let definition = &self.project.definitions[&self.project.instances[&e.instance].definition];
        let ports = &definition.ports;
        let mut row = ports.iter().position(|p| p.id == e.port).unwrap();
        if ports[row].output {
            if let Some(peer) = definition.io_peer(&ports[row]) {
                row = ports.iter().position(|p| p.id == peer.id).unwrap();
            }
        }
        let output = ports[row].output;
        if let Some(group) = self.group_layout.hidden.get(&e) {
            return self.group_socket(e.instance, *group);
        }
        let column_row = self
            .group_layout
            .blocks
            .get(&e.instance)
            .and_then(|cols| cols.regular.get(&ports[row].id))
            .copied()
            .unwrap_or_else(|| ports[..row].iter().filter(|p| p.output == output).count());
        pos2(
            if output {
                bounds.right()
            } else {
                bounds.left()
            },
            bounds.top() + FIRST_PIN + column_row as f32 * ROW,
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
            if self.project.review.hidden_blocks.contains(&instance)
                || self.project.folded_member(instance)
            {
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
                if self.group_layout.hidden.contains_key(&end)
                    || p.output == source.output
                    || p.width != source.width
                    || p.real_type.is_some() != source.real_type.is_some()
                {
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

    fn expand_signal_group(&mut self, id: Id) {
        if self.project.connections.iter().any(|w| w.group == Some(id)) {
            self.project.groups.get_mut(&id).unwrap().collapsed = false;
            self.dirty = true;
        }
    }
    fn canvas(&mut self, ui: &mut Ui) {
        self.draw_canvas(ui, false);
    }
    fn draw_canvas(&mut self, ui: &mut Ui, picking: bool) -> Option<note_pick::Hit> {
        self.index.sync(&self.project.connections);
        let diag_path = self.module_path();
        self.group_layout = group_ports::Layout::build(&self.project, self.line);
        let rect = ui.max_rect();
        let bg = ui.allocate_rect(rect, Sense::click_and_drag());
        let palette_bounds = ui.data(|d| d.get_temp::<Rect>(ui.id().with("tool_palette_bounds")));
        let over_canvas = ui.rect_contains_pointer(rect)
            && (picking
                || !ui
                    .ctx()
                    .pointer_hover_pos()
                    .is_some_and(|p| palette_bounds.is_some_and(|r| r.contains(p))));
        self.navigate(rect);
        let moving = canvas_gestures(ui, rect, over_canvas, &mut self.pan, &mut self.zoom, &mut self.middle_panning);
        let origin = rect.min + self.pan;
        let colors = self.theme.palette();
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0., colors.sheet);
        if self.grid && !moving {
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
            .fold(self.hsr_bounds(), |r, id| r.union(self.block_rect(*id)));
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
        for (&id, g) in &self.project.logic_blocks {
            if g.expanded && !self.project.review.hidden_blocks.contains(&id) {
                let r = self.screen_block(id, origin);
                painter.rect(
                    r,
                    5.,
                    colors.logic_group.1.gamma_multiply(0.24),
                    Stroke::new(1., colors.logic_group.0),
                    StrokeKind::Inside,
                );
            }
        }
        let mut hits: Vec<(f32, Line)> = Vec::new();
        let pointer = ui
            .ctx()
            .pointer_hover_pos()
            .filter(|_| over_canvas && !self.middle_panning);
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
                .filter(|id| {
                    !self.project.review.hidden_blocks.contains(id)
                        && !self.project.folded_member(**id)
                        && !self
                            .project
                            .logic_blocks
                            .get(id)
                            .is_some_and(|g| g.expanded)
                })
                .map(|&id| (id, self.block_rect(id)))
                .chain(self.project.hsr.iter().map(|(&id, block)| (id, hsr::bounds(block))))
                .collect(),
        );
        let mut wires = Vec::new();
        let mut labels = Vec::new();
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
            let thick = if marked {
                3.5
            } else if matches!(line, Line::Group(_)) {
                3.
            } else {
                1.8
            };
            let color = if marked {
                colors.trace
            } else if matches!(line, Line::Group(_)) {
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
            if let Some(name) = label.filter(|_| !moving || marked) {
                let center = origin + label_anchor(path).to_vec2() * self.zoom;
                let galley = painter.layout_no_wrap(name, FontId::proportional(13.), color);
                let above_wire = center - vec2(0., 5. * self.zoom + 4.);
                let area = Align2::CENTER_BOTTOM.anchor_size(above_wire, galley.size());
                if pointer.is_some_and(|p| area.contains(p)) {
                    hits.push((0., line));
                }
                labels.push((area, galley, color));
            }
            wires.push(wire_bridges::WirePath {line, points: path.to_vec(), stroke: Stroke::new(thick, color)});
        };
        for (&id, &[a, b]) in &self.group_layout.wires {
            draw(
                self.group_socket(a, id),
                self.group_socket(b, id),
                Line::Group(id),
                None,
                self.line == Some(Line::Group(id)),
                (a, b),
            );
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
            let marked = self.line == Some(Line::Signal(w.from))
                || w.group.is_some_and(|id| {
                    self.line == Some(Line::Group(id)) && !self.project.groups[&id].collapsed
                });
            if !marked
                && w.group.is_some_and(|id| {
                    self.project.groups[&id].collapsed
                        && !self.project.groups[&id]
                            .blocks
                            .iter()
                            .any(|b| self.project.folded_member(*b))
                })
            {
                continue;
            }
            let Some((src, dst)) = self.project.display_wire(w) else {
                continue;
            };
            draw(
                self.world_pin(src),
                self.world_pin(dst),
                Line::Signal(w.from),
                (w.source_lsb > 0).then(|| self.project.port(w.from).unwrap().slice(w.source_lsb,w.width)),
                marked,
                (src.instance, dst.instance),
            );
        }
        for (&host, g) in &self.project.logic_blocks {
            if !g.expanded || self.project.review.hidden_blocks.contains(&host) {
                continue;
            }
            for (&port, ends) in &g.bindings {
                let outer = End {
                    instance: host,
                    port,
                };
                for &inner in ends {
                    if self.project.review.hidden_blocks.contains(&inner.instance) {
                        continue;
                    }
                    let (a, b) = if self.project.port(outer).is_some_and(|p| p.output) {
                        (inner, outer)
                    } else {
                        (outer, inner)
                    };
                    draw(
                        self.world_pin(a),
                        self.world_pin(b),
                        Line::Signal(a),
                        Some("Port binding".into()),
                        false,
                        (a.instance, b.instance),
                    );
                }
            }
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
        self.wire_cache.update(wires);
        let baked = self.wire_cache.paint(&painter, origin, self.zoom, moving, self.middle_panning,
                              colors.sheet, pointer, &mut hits);
        let paint_labels = || {
            for (area, galley, color) in labels {
                painter.rect_filled(area.expand2(vec2(2., 1.)), 2., colors.sheet);
                painter.galley(area.min, galley, color);
            }
        };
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
        let mut dots = Mesh::default();
        let junctions = if baked { &[][..] } else { self.wire_cache.junctions() };
        for &(color, point) in junctions {
            let at = origin + point.to_vec2() * self.zoom;
            if rect.expand(6.).contains(at) {
                let radius = (3.2 * self.zoom).clamp(2., 6.);
                if moving {
                    dots.add_colored_rect(Rect::from_center_size(at, Vec2::splat(radius * 2.)), color);
                } else {
                    painter.circle_filled(at, radius, color);
                }
            }
        }
        if !dots.is_empty() {
            painter.add(Shape::mesh(dots));
        }
        if let Some(mouse) = pointer.filter(|_| bg.hovered()) {
            if picking {
                if !hits.is_empty() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
            } else {
                match self.tool {
                    tool @ (Tool::Place(_) | Tool::LogicBlock | Tool::Hsr) => {
                        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                        hover::placement(&painter, mouse, self.zoom, tool, &colors);
                    }
                    Tool::Port | Tool::Group => ui.ctx().set_cursor_icon(CursorIcon::NotAllowed),
                    Tool::Wire => ui.ctx().set_cursor_icon(CursorIcon::Crosshair),
                    Tool::Select if !hits.is_empty() => {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand)
                    }
                    _ => {}
                }
            }
        }
        let mut add = None;
        let mut group_pair = None;
        let mut trace_pick = None;
        let mut find_refs = None;
        let mut clicked_pin = None;
        let mut picked_block = None;
        let mut group_click = None;
        let mut toggle_group = None;
        let snapped = self.first.and_then(|a| {
            pointer
                .filter(|p| rect.contains(*p))
                .and_then(|mouse| self.snap_target(a, mouse, origin))
        });
        let keep_drag = ui.input(|i| i.pointer.primary_down() || i.pointer.any_released());
        let padded = rect.expand(32. * self.zoom.max(1.));
        let mut direct_target = None;
        let mut finished_drag = false;
        for (&id, inst) in &self.project.instances {
            if self.project.review.hidden_blocks.contains(&id) || self.project.folded_member(id) {
                continue;
            }
            let def = &self.project.definitions[&inst.definition];
            if !self.tree.show_removed && def.removed(){continue;}
            let r = self.screen_block(id, origin);
            // Keep active drags alive even when the pointer leaves the viewport.
            if !r.intersects(padded) && !keep_drag {
                continue;
            }
            let top = r.min;
            let expanded = self
                .project
                .logic_blocks
                .get(&id)
                .is_some_and(|g| g.expanded);
            let body = if expanded {
                Rect::from_min_max(top, pos2(r.right(), top.y + 51. * self.zoom))
            } else {
                r
            };
            let response = ui.interact(body, ui.id().with(("node", id)), Sense::click_and_drag());
            if !picking
                && self.tool == Tool::Select
                && response.double_clicked()
                && self.project.logic_blocks.contains_key(&id)
            {
                toggle_group = Some((id, !expanded));
            } else if !picking
                && self.tool == Tool::Select
                && response.double_clicked()
                && def.kind == Kind::Module
                && def
                    .rtl_type
                    .as_ref()
                    .is_some_and(|key| self.project.modules.contains_key(key))
            {
                self.descend = Some((id, None));
            }
            if picking && response.clicked() {
                picked_block = Some(id);
            }
            if !picking
                && over_canvas
                && !matches!(
                    self.tool,
                    Tool::Place(_) | Tool::LogicBlock | Tool::Hsr | Tool::Wire
                )
                && (response.clicked() || response.drag_started_by(PointerButton::Primary))
            {
                self.selected = Some(id);
                if !self.properties_manual {
                    self.properties = true;
                }
                self.line = None;
            }
            if !picking && over_canvas && response.clicked() && self.tool == Tool::Group {
                if let Some(first) = self.group_start.take() {
                    group_pair = Some((first, id));
                } else {
                    self.group_start = Some(id);
                    self.message = "Choose the second block".into();
                }
            }
            if !def.removed() && !picking && over_canvas && response.clicked() && self.tool == Tool::Port {
                add = Some((
                    id,
                    response.interact_pointer_pos().unwrap().x >= r.center().x,
                ))
            }
            if !picking && response.dragged_by(PointerButton::Primary) && self.tool == Tool::Select
            {
                let d = ui.input(|i| i.pointer.delta());
                let xy = self.project.layout.get_mut(&id).unwrap();
                xy[0] += d.x / self.zoom;
                xy[1] += d.y / self.zoom;
                if expanded {
                    let g = self.project.logic_blocks.get_mut(&id).unwrap();
                    g.member_offset[0] += d.x / self.zoom;
                    g.member_offset[1] += d.y / self.zoom;
                }
                self.dirty = true;
            }
            let selected = self.selected == Some(id);
            let counts = || self.project.logic_blocks.get(&id).map(|g| {
                if let Some(paths) = &g.paths {
                    let seq = paths.iter().any(|p| p.stage != crate::logic_block::Stage::Combi);
                    return if seq {
                        "LOGIC BLOCK  ·  Sequential".to_owned()
                    } else {
                        "LOGIC BLOCK  ·  RTL".to_owned()
                    };
                }
                let ff = g
                    .members
                    .iter()
                    .filter(|id| {
                        self.project.definitions[&self.project.instances[id].definition].kind
                            == Kind::Sequential
                    })
                    .count();
                format!(
                    "LOGIC GROUP  ·  Combi {}  ·  FF {}",
                    g.members.len() - ff,
                    ff
                )
            });
            let radius = (5. * self.zoom).round() as u8;
            if moving && !selected {
                block_symbols::moving_block(&painter, body, self.zoom, colors.body, colors.wire,
                    colors.text, || def.boundary_label().map(str::to_owned)
                        .unwrap_or_else(|| self.project.display_name(id).into_owned()));
            } else {
                block_symbols::body(&painter, body, radius, colors.body, colors.wire);
                block_symbols::header(&painter, r, self.zoom, &colors, self.project.block_role(id),
                    def.boundary_label().unwrap_or(&self.project.display_name(id)), counts().as_deref());
            }
            if let Some(&rgb) = self.project.review.borders.get(&id) {
                wire_palette::border(&painter, r, self.zoom, rgb);
            }
            if selected {
                painter.rect_stroke(
                    r.expand(2.),
                    radius.saturating_add(2),
                    Stroke::new(2., colors.trace),
                    StrokeKind::Outside,
                );
            }
            if let Some(mouse) = pointer.filter(|_| response.hovered()) {
                let cursor = if picking {
                    CursorIcon::PointingHand
                } else {
                    match self.tool {
                        Tool::Select => CursorIcon::Grab,
                        Tool::Port if def.removed()=>CursorIcon::NotAllowed,
                        Tool::Port => {
                            hover::port(&painter, r, mouse, self.zoom, def, &colors);
                            CursorIcon::Crosshair
                        }
                        Tool::Group => CursorIcon::PointingHand,
                        Tool::Wire => CursorIcon::Crosshair,
                        Tool::Hsr | Tool::LogicBlock | Tool::Place(_) => CursorIcon::NotAllowed,
                    }
                };
                ui.ctx().set_cursor_icon(cursor);
            }
            if !picking && self.tool == Tool::Select && response.dragged_by(PointerButton::Primary)
            {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            }
            if r.intersects(rect) {
                let mut path = diag_path.clone();
                path.push(id);
                if let Some(index) = self.problems.mark(
                    ui,
                    &painter,
                    &path,
                    None,
                    pos2(r.right() - 69. * self.zoom, r.top() + 14. * self.zoom),
                    self.zoom,
                    true,
                    !picking && self.tool == Tool::Select,
                ) {
                    self.problems.selected = Some(index);
                    self.selected = Some(id);
                    self.line = None;
                    self.properties = true;
                }
            }
            if !picking && self.tool == Tool::Select && r.intersects(rect) {
                if let Some(notes) = self.project.notes.get(&id) {
                    if let Some(view) = note_view::badges(ui, &painter, r, self.zoom, id, notes) {
                        self.selected = Some(id);
                        self.line = None;
                        self.properties = true;
                        self.section = inspector::Section::Notes;
                        self.note_view = Some(view);
                    }
                }
            }
            if let Some(hit) = self.draw_group_ports(
                ui,
                &painter,
                id,
                origin,
                !picking && self.tool == Tool::Select,
            ) {
                group_click = Some(hit);
            }
            for p in &def.ports {
                let e = End {
                    instance: id,
                    port: p.id,
                };
                if self.group_layout.hidden.contains_key(&e) {
                    continue;
                }
                let pos = self.pin(e, origin);
                // A label can still be visible when its socket is outside the left or right edge.
                if !padded.y_range().contains(pos.y) && !keep_drag {
                    continue;
                }
                let traced = (self.focus_port == Some(e) && self.selected == Some(e.instance))
                    || matches!(self.line,Some(Line::Signal(src)) if src==e || self.index.driver(e)==Some(src));
                if self.middle_panning && self.zoom < 0.45 && !traced && self.first != Some(e) {
                    continue;
                }
                let color = if traced || self.first == Some(e) {
                    colors.trace
                } else {
                    colors.wire
                };
                let pair = def.io_peer(p);
                if p.output && pair.is_some() {
                    continue;
                }
                let simple = moving && !traced && self.first != Some(e);
                let radius = if p.shared_io() || pair.is_some() {
                    block_symbols::inout(&painter, pos, self.zoom, color, colors.body)
                } else if simple {
                    block_symbols::moving_port(&painter, pos, self.zoom, p.output, color, colors.body)
                } else {
                    block_symbols::port(&painter, pos, self.zoom, p.output, color, colors.body)
                };
                if self.middle_panning && simple {
                    continue;
                }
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
                let port_name = || {
                    let name = if let Some(t) = p.real_type {
                        format!("{} · {}", p.name, t.label())
                    } else if p.width > 1 && !p.name.ends_with(']') {
                        format!("{} {}",p.name,p.slice(0,p.width))
                    } else {
                        p.name.clone()
                    };
                    if pair.is_some() {
                        name.replace(" (input)", "")
                    } else {
                        name
                    }
                };
                if (self.zoom >= 0.55 && !simple) || traced {
                    if r.intersects(rect) {
                        let mut path = diag_path.clone();
                        path.push(id);
                        let marker = pos + vec2(if p.output { 17. } else { -17. }, -8.) * self.zoom;
                        if let Some(index) = self.problems.mark(
                            ui,
                            &painter,
                            &path,
                            Some(p.id),
                            marker,
                            self.zoom,
                            false,
                            !picking && self.tool == Tool::Select,
                        ) {
                            self.problems.selected = Some(index);
                            self.selected = Some(id);
                            self.line = None;
                            self.properties = true;
                        }
                    }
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
                    let shared_row = if let Some(cols) = self.group_layout.blocks.get(&id) {
                        cols.regular[&p.id] < cols.rows[usize::from(!p.output)]
                    } else {
                        let column_row = def
                            .ports
                            .iter()
                            .filter(|other| other.output == p.output)
                            .position(|other| other.id == p.id)
                            .unwrap();
                        def.ports
                            .iter()
                            .filter(|other| other.output != p.output)
                            .nth(column_row)
                            .is_some()
                    };
                    let clip = if shared_row { clip } else { r };
                    block_symbols::label(&painter.with_clip_rect(clip.intersect(rect)),
                        pos + vec2(x, 0.) * self.zoom,
                        align,
                        &port_name(),
                        FontId::monospace(inspector_style::DATA_TEXT_SIZE * self.zoom),
                        if traced { colors.trace } else { colors.text },
                    );
                }
                if !picking && !matches!(self.tool, Tool::Select | Tool::Wire) {
                    continue;
                }
                let hit = ui.interact(
                    Rect::from_center_size(pos, vec2(18., 18.) * self.zoom),
                    ui.id().with(("pin", id, p.id)),
                    Sense::click_and_drag(),
                );
                if !picking {
                    hit.context_menu(|ui| {
                        if ui.button("Find referencing notes").clicked() {
                            find_refs = Some(e);
                            ui.close_menu();
                        }
                        for (start, label) in [
                            (true, "Trace from this port"),
                            (false, "Trace to this port"),
                        ] {
                            if ui.button(label).clicked() {
                                let target = if start {
                                    pair.map_or(e, |peer| End {
                                        instance: id,
                                        port: peer.id,
                                    })
                                } else {
                                    e
                                };
                                trace_pick = Some((target, start));
                                ui.close_menu();
                            }
                        }
                    });
                }
                if hit.contains_pointer() {
                    let name = port_name();
                    let hint = match candidate {
                        Some(Ok(w)) => format!("{}  ·  Connect [{}:0]", name, w.width - 1),
                        Some(Err(reason)) => format!("{}  ·  {}", name, reason),
                        None => name,
                    };
                    if self.first.is_some() {
                        hit.clone().show_tooltip_ui(|ui| { ui.label(&hint); });
                    } else {
                        hit.clone().on_hover_text(hint);
                    }
                }
                let available = picking
                    || self
                        .first
                        .map_or(p.output || self.index.driver(e).is_none(), |a| {
                            self.project.connection_candidate(a, e).is_ok()
                        });
                let inspect_only = !available && self.tool == Tool::Select && self.first.is_none();
                if pointer.is_some() && hit.hovered() && snapped.is_none() {
                    ui.ctx().set_cursor_icon(if available || inspect_only {
                        CursorIcon::PointingHand
                    } else {
                        CursorIcon::NotAllowed
                    });
                    painter.circle_stroke(
                        pos,
                        radius + 3.,
                        Stroke::new(
                            2.,
                            if available {
                                colors.combi.0
                            } else {
                                colors.trace
                            },
                        ),
                    );
                }
                if !picking && available && hit.drag_started_by(PointerButton::Primary) {
                    self.first = Some(e);
                    self.selected = Some(id);
                }
                if hit.drag_stopped_by(PointerButton::Primary) {
                    finished_drag = true;
                }
                if pointer.is_some_and(|mouse| hit.rect.contains(mouse)) {
                    direct_target = Some(e);
                }
                if inspect_only && hit.clicked() {
                    self.selected = Some(id);
                    self.focus_port = Some(e);
                    self.line = self.index.driver(e).map(Line::Signal);
                    if !self.properties_manual {
                        self.properties = true;
                    }
                }
                if hit.clicked() && pointer.is_some() && (available || self.first.is_some()) {
                    clicked_pin = Some(e)
                }
            }
        }
        if let Some((id, double)) = group_click {
            self.line = Some(Line::Group(id));
            self.first = None;
            self.selected = None;
            if !self.properties_manual {
                self.properties = true;
            }
            if double {
                self.expand_signal_group(id);
            }
        }
        if let Some((host, open)) = toggle_group {
            self.set_group_open(host, open);
        }
        if let Some(end) = find_refs {
            self.start_search(Some(search::Reference::Port(self.module_path(), end)));
        }
        if let Some(pick) = trace_pick {
            paint_labels();
            self.begin_trace(Some(pick));
            return None;
        }
        if picking {
            paint_labels();
            return clicked_pin
                .map(note_pick::Hit::Pin)
                .or_else(|| picked_block.map(note_pick::Hit::Block))
                .or_else(|| {
                    if bg.clicked() {
                        hits.iter()
                            .filter_map(|(d, line)| match line {
                                Line::Signal(end) => Some((d, *end)),
                                _ => None,
                            })
                            .min_by(|a, b| a.0.total_cmp(b.0))
                            .map(|(_, end)| note_pick::Hit::Pin(end))
                    } else {
                        None
                    }
                });
        }
        self.note_curves(&painter, origin);
        if self.note_view.is_some_and(|v| {
            self.selected != Some(v.owner)
                || self.section != inspector::Section::Notes
                || !self.properties
                || self.line.is_some()
        }) {
            self.note_view = None;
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
            && over_canvas;
        if snapped.is_some() && pointer.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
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
                        let source = self.project.connections.last().unwrap().from;
                        self.line = Some(Line::Signal(source));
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
            if let Some(mouse) = pointer {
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
        if self.selected.is_some() || self.line.is_some() {
            self.hsr_selection = None;
        }
        self.draw_hsrs(ui, &painter, origin, picking);
        paint_labels();
        if bg.clicked() && over_canvas && !snap_click {
            self.hsr_selection = None;
            if let Some(pos) = bg.interact_pointer_pos() {
                match self.tool {
                    Tool::Hsr => {
                        let at = (pos - origin) / self.zoom;
                        self.place_hsr([at.x, at.y]);
                    }
                    tool @ (Tool::Place(_) | Tool::LogicBlock) => {
                        let local = (pos - origin) / self.zoom;
                        self.line = None;
                        let at = [local.x, local.y];
                        self.selected = Some(if let Tool::Place(kind) = tool {
                            self.project.place(kind, at)
                        } else {
                            self.project.place_logic_block(at)
                        });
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
                        if bg.double_clicked() {
                            if let Some(Line::Group(id)) = tied
                                .iter()
                                .find(|line| matches!(line, Line::Group(_)))
                                .copied()
                            {
                                self.expand_signal_group(id);
                                tied = vec![Line::Group(id)];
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
        None
    }
}
fn canvas_gestures(ui: &Ui, rect: Rect, over_canvas: bool, pan: &mut Vec2, zoom: &mut f32, panning: &mut bool) -> bool {
    let before = *zoom;
    let middle = PointerButton::Middle;
    if ui.input(|i| i.pointer.button_pressed(middle)) {
        *panning = over_canvas;
    } else if *panning {
        *pan += ui.input(|i| i.pointer.delta());
    }
    *panning &= ui.input(|i| i.pointer.button_down(middle));
    if *panning {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    }
    if let Some(cursor) = ui.ctx().pointer_hover_pos().filter(|_| over_canvas) {
        let wheel = ui.input(|i| i.smooth_scroll_delta.y);
        if wheel != 0. {
            let old = *zoom;
            *zoom = (old * (wheel * 0.004).exp()).clamp(0.02, 4.);
            let offset = cursor - rect.min;
            *pan = offset - (offset - *pan) * (*zoom / old);
        }
    }
    if *zoom != before {
        ui.ctx().request_repaint();
    }
    *panning || *zoom != before
}

/// Flat workspace navigation with a persistent active indicator, including without hover.
fn workspace_tab(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let font = FontId::proportional(inspector_style::DATA_TEXT_SIZE);
    let color = if selected {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, color);
    let (r, response) = ui.allocate_exact_size(vec2(galley.size().x + 28., 32.), Sense::click());
    if selected || response.hovered() || response.has_focus() {
        ui.painter().rect_filled(
            r,
            0.,
            if selected {
                ui.visuals().panel_fill
            } else {
                ui.visuals().widgets.hovered.weak_bg_fill
            },
        );
    }
    ui.painter()
        .galley(r.center() - galley.size() * 0.5, galley, color);
    if selected || response.has_focus() {
        ui.painter().rect_filled(
            Rect::from_min_max(
                pos2(r.left() + 6., r.bottom() - 2.),
                pos2(r.right() - 6., r.bottom()),
            ),
            0.,
            ui.visuals().hyperlink_color,
        );
    }
    response.widget_info(|| {
        WidgetInfo::selected(
            WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            label,
        )
    });
    response.on_hover_cursor(CursorIcon::PointingHand)
}
fn source_range_menu(
    ui: &mut Ui,
    wire: &crate::model::Wire,
    source: &crate::model::Port,
    sink: &crate::model::Port,
) -> Option<(u16, u16)> {
    let mut result = None;
    let [l, r] = source.bounds();
    let step = if l < r { -1 } else { 1 };
    let key = ui.make_persistent_id(("source_range", l, r, wire.source_lsb, wire.width));
    let response = ui.menu_button(
        format!("Source {}", source.slice(wire.source_lsb, wire.width)),
        |ui| {
            let mut bits = ui.data(|d| d.get_temp::<(i64, i64)>(key)).unwrap_or((
                r + step * i64::from(wire.source_lsb + (wire.width - 1)),
                r + step * i64::from(wire.source_lsb),
            ));
            ui.horizontal(|ui| {
                ui.label("MSB");
                ui.add(DragValue::new(&mut bits.0).range(l.min(r)..=l.max(r)));
                ui.label("LSB");
                ui.add(DragValue::new(&mut bits.1).range(l.min(r)..=l.max(r)));
            });
            ui.data_mut(|d| d.insert_temp(key, bits));
            let bits = (((bits.0 - r) * step) as u16, ((bits.1 - r) * step) as u16);
            let width = bits.0.checked_sub(bits.1).and_then(|n| n.checked_add(1));
            let sink_width = sink.width;
            let valid = width.is_some_and(|n| n <= sink_width);
            if valid {
                ui.label(format!("Input {}", sink.slice(0, width.unwrap())));
            } else {
                ui.weak(format!(
                    "Follow [{l}:{r}] and use at most {sink_width} bits."
                ));
            }
            if ui.add_enabled(valid, Button::new("Apply")).clicked() {
                result = Some(bits);
                ui.close_menu();
            }
        },
    );
    if response.inner.is_none() || result.is_some() {
        ui.data_mut(|d| d.remove::<(i64, i64)>(key));
    }
    result
}
impl Editor {
    fn saved_workspace(&self) -> Option<&std::path::Path> {
        let root = self.root();
        root.directory
            .as_deref()
            .or_else(|| root.review_source.as_deref()?.directory.as_deref())
    }
    fn remember_workspace(&self) {
        use crate::trace_settings::Settings;
        if let Some(file) = Settings::last_path() {
            if let Err(e) = Settings::load().remember(&file, self.saved_workspace()) {
                self.log
                    .error("APP", format!("Could not remember last project: {e}"));
            }
        }
    }
}
impl eframe::App for Editor {
    #[cfg(feature = "opengl")]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.remember_workspace();
    }
    #[cfg(not(feature = "opengl"))]
    fn on_exit(&mut self) {
        self.remember_workspace();
    }
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let theme = if self.theme == CanvasTheme::Midnight { Theme::Dark } else { Theme::Light };
        if ctx.theme() != theme { ctx.set_theme(theme); }
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            if self.discard_workspace() {
                self.allow_close = true
            } else {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose)
            }
        }
        if self.welcome.is_some() {
            self.show_tool_settings(ctx);
            self.poll_rtl(ctx);
            if self.welcome.is_some() {
                self.welcome_page(ctx);
            } else {
                ctx.request_repaint();
            }
            return;
        }
        let before = self.location();
        let traveling = self.workspace_navigation(ctx);
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::P))
            && !self.search.open
            && !ctx.memory(|m| m.top_modal_layer().is_some())
        {
            self.start_search(None);
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) && self.shortcuts_available(ctx) {
            if self.note_pick.is_some() {
                self.cancel_note_pick(ctx);
            } else if self.registers.open {
                self.close_registers();
            } else {
                self.choose(Tool::Select)
            }
        }
        if !self.search.open && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::S)) {
            self.save()
        }
        if !self.search.open && !self.import_review.preview_open() && !((self.compare_open || self.registers.open) && ctx.wants_keyboard_input()) {
            if ctx.input_mut(|i| {
                i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Z)
                    || i.consume_key(Modifiers::CTRL, Key::Y)
            }) {
                self.history_step(true)
            } else if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Z)) {
                self.history_step(false)
            }
        }
        self.poll_external(ctx);
        self.header(ctx);

        self.review_comparison(ctx);
        self.poll_rdl(ctx);
        self.import_preview(ctx);

        self.poll_rtl(ctx);
        if self.welcome.is_some() { ctx.request_repaint(); return; }
        self.refresh_problems(ctx);
        TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                self.problem_status(ui);
                if self.note_pick.is_some() {
                    let prompt = if self.registers.open {
                        "Note reference · Click a register or field to insert · Esc to cancel"
                            .into()
                    } else {
                        format!(
                            "Note reference · {} · Esc to cancel",
                            self.pick_prompt().unwrap_or_default()
                        )
                    };
                    ui.strong(prompt);
                } else if !self.message.is_empty() {
                    ui.label(&self.message);
                } else if self.trace_view.open {
                    ui.label("Select a port · D Driver · L Load · Double-click a stub to expand one side");
                } else if self.registers.open {
                    ui.label("Register map");
                } else {
                    ui.label(self.tool.hint());
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.registers.open {
                        ui.small(format!("{} register maps", self.project.rdl.sources.len()));
                    } else {
                        ui.small(format!(
                            "{} blocks   ·   {} connections",
                            self.project.instances.len(),
                            self.project.connections.len()
                        ));
                    }
                });
            });
        });
        self.problem_panel(ctx);
        let selected_before_draw = self.selected;
        let was_dirty = self.dirty;
        self.dirty = false;
        TopBottomPanel::top("sheet_tab")
            .frame(
                Frame::NONE
                    .fill(ctx.style().visuals.window_fill)
                    .inner_margin(Margin::symmetric(6, 0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.;
                    if workspace_tab(ui, "Diagram", !self.registers.open && !self.trace_view.open)
                        .on_hover_text("Ctrl+1")
                        .clicked()
                    {
                        self.trace_view.open = false;
                        self.close_registers();
                    }
                    if workspace_tab(ui, "Registers", self.registers.open)
                        .on_hover_text("Ctrl+2")
                        .clicked()
                        && !self.registers.open
                    {
                        self.note_pick = None;
                        self.trace_view.open = false;
                        self.registers.open = true;
                    }
                    if workspace_tab(ui, "Trace", self.trace_view.open)
                        .on_hover_text("Ctrl+3")
                        .clicked()
                        && !self.trace_view.open
                    {
                        self.begin_trace(None);
                    }
                    ui.add_space(8.);
                    ui.separator();
                    Frame::NONE
                        .inner_margin(Margin::symmetric(9, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.;
                                if !self.registers.open
                                    && !self.trace_view.open
                                    && self.parent.is_some()
                                    && ui.button("← Parent").clicked()
                                {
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
        self.logic_window(ctx);
        if self.registers.open {
            self.navigation_shortcuts(ctx);
        }
        if self.trace_view.open {
            self.trace_workspace(ctx);
        } else if self.registers.open {
            self.register_workspace(ctx);
        } else {
            self.sidebar(ctx);
            self.inspector(ctx);
            // The active note gets first use of F1–F3.
            self.navigation_shortcuts(ctx);
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                let rect = ui.max_rect();
                if self.registers.open {
                    ctx.request_repaint();
                } else if self.note_pick.is_some() {
                    self.note_pick_canvas(ui);
                } else {
                    self.diagram_shortcuts(ui);
                    self.canvas(ui);
                    self.palette(ui, rect);
                }
            });
        }
        if self.dirty {
            self.problems.refresh = true;
            self.trace_view.stale = true;
            self.history
                .record(&self.project, ctx.input(|i| i.pointer.primary_down()));
            self.dirty = self.project != self.history.saved;
        } else {
            self.dirty = was_dirty;
        }
        if self.selected != selected_before_draw {
            let mut path = self.module_path();
            if let Some(id) = self.selected {
                path.push(id);
            }
            if self.problems.selection_outside(&path) {
                self.problems.selected = None;
            }
        }
        hover::click_cursor(ctx);
        if !ctx.input(|i| i.pointer.primary_down()) {
            self.history.dragging = false;
        }
        if let Some(link) = self.registers.jump.take() {
            self.open_register_note(link);
        }
        if let Some(target) = self.tree.target.take() {
            self.note_pick = None;
            self.open_tree_target(target);
        } else if self.ascend {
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
        self.design_search_window(ctx);
        if !traveling {
            self.record_move(before);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uart_fanout_index_and_snap_follow_disconnect() {
        let project = crate::rtl::Netlist::read(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/axis_uart/netlist.json"),
        )
        .unwrap()
        .project("uart")
        .unwrap();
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
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/axis_uart/netlist.json"),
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
    fn middle_drag_over_blocks_and_pins_only_pans_the_canvas() {
        let mut e = Editor::with_project(Project::starter_design());
        let original = e.project.clone();
        let selected = e.selected;
        let wire = e.project.connections[0].clone();
        e.line = Some(Line::Signal(wire.from));
        let ctx = Context::default();
        let mut starts: Vec<_> = e
            .project
            .instances
            .keys()
            .map(|&id| e.block_rect(id).center())
            .collect();
        starts.push(e.world_pin(wire.to));
        for start in starts {
            let initial_pan = e.pan;
            let pos = start + initial_pan;
            let delta = vec2(15., 12.);
            for events in [
                vec![Event::PointerMoved(pos)],
                vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Middle,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                }],
                vec![Event::PointerMoved(pos + delta)],
                vec![Event::PointerButton {
                    pos: pos + delta,
                    button: PointerButton::Middle,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                }],
            ] {
                let _ = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400., 900.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default()
                            .frame(Frame::NONE)
                            .show(ctx, |ui| e.canvas(ui));
                    },
                );
            }
            assert_eq!(e.pan, initial_pan + delta);
            assert_eq!(e.selected, selected);
            assert_eq!(e.line, Some(Line::Signal(wire.from)));
            assert!(e.first.is_none() && e.project == original);
        }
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
        editor.choose(TOOLS[2].0);
        click(&ctx, &mut editor, pos2(540., 460.));
        let logic = editor.selected.unwrap();
        assert!(editor.project.logic_blocks[&logic].members.is_empty());
        assert_eq!(editor.project.layout[&logic], [540., 460.]);
        assert!(editor.tool == Tool::Select && !editor.logic_dialog.open);
        editor.choose(Tool::Hsr);
        click(&ctx, &mut editor, pos2(40., 470.));
        assert!(editor.hsr_active());
        let hsr = editor.hsr_selection.unwrap();
        assert_eq!(editor.project.hsr[&hsr].position, [40., 470.]);
        click(&ctx, &mut editor, pos2(420., 510.));
        assert!(!editor.hsr_active());
        click(&ctx, &mut editor, pos2(110., 502.));
        assert!(editor.hsr_active() && editor.properties);
        let wire = editor.project.connections[0].clone();
        let route = editor.router.path(
            (wire.from.instance, wire.to.instance), pins[0], pins[1], None,
        ).unwrap();
        let point_on_wire = label_anchor(route);
        click(&ctx, &mut editor, point_on_wire);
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
