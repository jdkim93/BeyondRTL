use super::import_ui::{action_ink, primary};
// Source-control style review of a fixed import against the editable project.
use super::*;
use crate::rtl_changes::Change;

#[derive(Default)]
pub(super) struct List {
    pub focus: Option<usize>,
    kept: bool,
    query: String,
    diagnostics: bool,
    pub(super) summary: crate::rtl::ImportSummary,
}

#[derive(Default, PartialEq, Debug)]
pub(super) enum Command {
    #[default]
    None,
    Close,
    Save,
    View,
    Choose(bool, bool),
}

fn pane(ui: &mut Ui, title: &str, heading: &str, text: &str) {
    let ink = action_ink(ui, heading);
    Frame::NONE
        .fill(ink.gamma_multiply(0.09))
        .inner_margin(9.)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.colored_label(ink, RichText::new(title).strong());
            ui.separator();
            ui.add(
                Label::new(RichText::new(text).monospace())
                    .wrap()
                    .selectable(true),
            );
        });
}
fn detail(ui: &mut Ui, c: &Change, rtl: &Project) {
    ui.strong(c.label().replace('\0', "ID "));
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(action_ink(ui, c.action()), c.action());
        ui.weak(c.category().replace('_', " "));
        ui.separator();
        ui.label(c.status());
    });
    let [old, new] = c.sides();
    ui.add_space(6.);
    ui.columns(2, |cols| {
        pane(
            &mut cols[0],
            "Project",
            "Remove",
            old.as_deref().unwrap_or("Not in project"),
        );
        pane(
            &mut cols[1],
            "Imported RTL",
            "Add",
            new.as_deref().unwrap_or("Not in RTL"),
        );
    });
    if let Some(previous) = c.prior() {
        ui.add_space(5.);
        ui.weak(format!("Previous RTL   {previous}"));
    }
    if let Some([id, _]) = c.locations[1] {
        if let Some(source) = c
            .scope()
            .map_or(Some(rtl), |key| rtl.modules.get(key))
            .and_then(|p| p.instances.get(&id))
            .and_then(|i| i.rtl_source.as_deref())
        {
            ui.label(format!("Source   {source}"));
        }
    }
    ui.add_space(8.);
    ui.separator();
    if c.ambiguous {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            "Multiple objects match. Resolve their identities before applying this change.",
        );
    } else if c.reviewed {
        ui.label("The project value was kept. Select this item to use the imported value instead.");
    } else {
        ui.weak(match c.action() {
            "Remove" => "Applying this change removes the item from the project.",
            "Add" => "Applying this change adds the RTL item to the project.",
            _ => "Applying this change replaces the project value with the RTL value.",
        });
        if c.status() == "Conflict" {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "Both sides changed since the last comparison.",
            );
        }
    }
}

impl List {
    fn visible(&self, changes: &[Change]) -> Vec<usize> {
        let query = self.query.trim().to_lowercase();
        changes
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                (self.kept == c.reviewed
                    && (query.is_empty()
                        || c.label().to_lowercase().contains(&query)
                        || c.status().to_lowercase().contains(&query)
                        || c.category().contains(&query)
                        || c.action().to_lowercase().contains(&query)))
                .then_some(i)
            })
            .collect()
    }
    fn rows(&mut self, ui: &mut Ui, changes: &mut [Change], visible: &[usize]) {
        let all = visible
            .iter()
            .filter(|&&i| !changes[i].ambiguous)
            .all(|&i| changes[i].selected);
        ui.horizontal(|ui| {
            let mut checked = all;
            if ui
                .add_enabled(
                    visible.iter().any(|&i| !changes[i].ambiguous),
                    Checkbox::new(&mut checked, "Select shown"),
                )
                .changed()
            {
                for &i in visible {
                    changes[i].selected = checked && !changes[i].ambiguous;
                }
            }
            ui.weak(format!("{} items", visible.len()));
        });
        ui.separator();
        ui.spacing_mut().item_spacing.y = 0.;
        ScrollArea::vertical()
            .id_salt(("changes", self.kept, &self.query))
            .auto_shrink([false, false])
            .show_rows(ui, 44., visible.len(), |ui, range| {
                for &i in &visible[range] {
                    let c = &mut changes[i];
                    let (rect, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 44.), Sense::hover());
                    let hit = ui.interact(
                        Rect::from_min_max(rect.min + vec2(32., 0.), rect.max),
                        ui.id().with(("review", i)),
                        Sense::click(),
                    );
                    if hit.clicked() {
                        self.focus = Some(i);
                    }
                    if self.focus == Some(i) || hit.hovered() {
                        let bg = if self.focus == Some(i) {
                            ui.visuals().selection.bg_fill
                        } else {
                            ui.visuals().widgets.hovered.bg_fill
                        };
                        ui.painter().rect_filled(rect, 2., bg);
                    }
                    let mut box_ui = ui.new_child(UiBuilder::new().id_salt(("check", i)).max_rect(
                        Rect::from_center_size(rect.left_center() + vec2(16., 0.), vec2(24., 26.)),
                    ));
                    if box_ui
                        .add_enabled(!c.ambiguous, Checkbox::without_text(&mut c.selected))
                        .changed()
                    {
                        self.focus = Some(i);
                    }
                    let ink = action_ink(
                        ui,
                        if c.status() == "Conflict" {
                            "Conflict"
                        } else {
                            c.action()
                        },
                    );
                    let label = c.label().replace('\0', "ID ");
                    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                    painter.text(
                        rect.min + vec2(35., 13.),
                        Align2::LEFT_CENTER,
                        &label,
                        FontId::monospace(14.),
                        ui.visuals().text_color(),
                    );
                    painter.text(
                        rect.min + vec2(35., 31.),
                        Align2::LEFT_CENTER,
                        format!(
                            "{}   ·   {}   ·   {}",
                            c.action(),
                            c.category().replace('_', " "),
                            c.status()
                        ),
                        FontId::proportional(12.5),
                        ink,
                    );
                    painter.hline(
                        rect.x_range(),
                        rect.bottom() - 0.5,
                        ui.visuals().widgets.noninteractive.bg_stroke,
                    );
                    hit.on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(label);
                }
            });
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn show(
        &mut self,
        ctx: &Context,
        title: &str,
        rtl: &Project,
        source: &str,
        changes: &mut [Change],
        message: &str,
        dirty: bool,
        saved: bool,
        can_view: bool,
    ) -> Command {
        let mut cmd = Command::None;
        let kept = changes.iter().filter(|c| c.reviewed).count();
        let pending = changes.len() - kept;
        let response=Modal::new("rtl_changes".into()).show(ctx,|ui|{
            let width=(ctx.screen_rect().width()-68.).clamp(600.,1100.);
            ui.set_width(width);
            ui.spacing_mut().interact_size.y=Icon::BUTTON_HEIGHT;
            ui.horizontal(|ui|{
                ui.heading("RTL Changes");
                ui.separator();
                ui.add_sized([ui.available_width().min(175.),Icon::BUTTON_HEIGHT], Label::new(title).truncate()).on_hover_text(title);
                if dirty{ui.colored_label(ui.visuals().warn_fg_color,"● Unsaved");}
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    if ui.button("Close").on_hover_text("Close without applying checked items (Esc)").clicked(){cmd=Command::Close;}
                    if can_view && ui.button("View RTL diagram").clicked(){cmd=Command::View;}
                    if !rtl.import_diagnostics.is_empty() && ui.selectable_label(self.diagnostics,format!("Import messages ({})",rtl.import_diagnostics.len())).clicked(){self.diagnostics=!self.diagnostics;}
                });
            });
            if let Ok((path,top))=serde_json::from_str::<(PathBuf,String)>(source){
                ui.add(Label::new(RichText::new(format!("{}   /   {top}",path.display())).weak()).truncate());
            }
            ui.separator();
            if self.summary.trace_blocked > 0 {
                ui.colored_label(ui.visuals().warn_fg_color,format!("Imported with restrictions · {}",self.summary));
            }
            if self.diagnostics{
                ScrollArea::vertical().id_salt("import-details").max_height(98.).show(ui,|ui|{
                    for item in &rtl.import_diagnostics{ui.label(item);}
                });
                ui.separator();
            }
            ui.horizontal(|ui|{
                let before=self.kept;
                ui.selectable_value(&mut self.kept,false,format!("Changes  {pending}"));
                ui.selectable_value(&mut self.kept,true,format!("Kept  {kept}")).on_hover_text("Differences you chose to keep in the project");
                if before!=self.kept{self.query.clear();self.focus=None;}
                ui.separator();
                ui.add(TextEdit::singleline(&mut self.query).hint_text("Filter by name, type or status").desired_width(244.));
                if !self.query.is_empty()&&ui.button("Clear").clicked(){self.query.clear();}
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    ui.menu_button("More",|ui|{
                        if ui.button("Remember identical values").on_hover_text("Record matching values for future conflict detection. No design edits.").clicked(){cmd=Command::Choose(true,true);ui.close_menu();}
                    });
                });
            });
            let visible=self.visible(changes);
            if !self.focus.is_some_and(|i|visible.contains(&i)){self.focus=visible.first().copied();}
            let h=(ctx.screen_rect().height()-if self.diagnostics{367.}else{260.}).clamp(140.,474.);
            if visible.is_empty(){
                ui.vertical_centered(|ui|{
                    ui.add_space(28.);
                    ui.strong(if !self.query.is_empty(){"No matches"}else if self.kept{"No kept differences"}else if kept>0{"All changes reviewed"}else{"Project and RTL match"});
                    if self.query.is_empty()&&!self.kept{
                        if kept>0{ui.label(format!("{kept} differences kept in the project."));}
                        ui.weak(if dirty{"Save the project to write your decisions to project.json."}else{"No pending changes."});
                    }
                    ui.add_space(28.);
                });
            }else{
                let (outer,_)=ui.allocate_exact_size(vec2(width,h),Sense::hover());
                let split=outer.left()+width*0.38;
                let left=Rect::from_min_max(outer.min,pos2(split-9.,outer.bottom()));
                let right=Rect::from_min_max(pos2(split+13.,outer.top()),outer.max);
                ui.painter().vline(split,outer.y_range(),ui.visuals().widgets.noninteractive.bg_stroke);
                let mut list=ui.new_child(UiBuilder::new().max_rect(left));
                self.rows(&mut list,changes,&visible);
                if let Some(i)=self.focus{
                    let mut view=ui.new_child(UiBuilder::new().max_rect(right));
                    ScrollArea::vertical().id_salt(("detail",i)).show(&mut view,|ui|detail(ui,&changes[i],rtl));
                }
            }
            let n=visible.iter().filter(|&&i|changes[i].selected&&!changes[i].ambiguous).count();
            ui.separator();
            ui.horizontal_wrapped(|ui|{
                if !visible.is_empty(){
                    if ui.add_enabled(n>0,primary(format!("Apply RTL to project ({n})"))).on_hover_text("Apply checked changes immediately. Ctrl+Z to undo, Ctrl+S to save.").clicked(){cmd=Command::Choose(false,false);}
                    if !self.kept && ui.add_enabled(n>0,Button::new("Keep project values")).on_hover_text("Leave selected values unchanged. Move these differences to Kept until either side changes.").clicked(){cmd=Command::Choose(true,false);}
                }
                if saved&&ui.add_enabled(dirty,Button::new("Save project   Ctrl+S")).on_hover_text("Write applied changes to project.json. Checked items are not applied automatically.").clicked(){cmd=Command::Save;}
            });
            if n>0{ui.weak(if self.kept{"Save writes applied changes only."}else{"Save writes applied changes only. Keep moves checked items to Kept."});}
            if !message.is_empty(){
                ui.add(Label::new(message).truncate()).on_hover_text(message);
            }
        });
        if response.should_close() {
            return Command::Close;
        }
        if matches!(cmd, Command::Choose(_, false)) {
            let visible = self.visible(changes);
            for (i, c) in changes.iter_mut().enumerate() {
                if visible.binary_search(&i).is_err() {
                    c.selected = false;
                }
            }
        }
        cmd
    }
}
