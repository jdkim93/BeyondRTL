//! Word-oriented SFR detail. Positions are register-relative, including in narrow registers.
use super::*;

fn range(field: &Item) -> Option<(u32, u32)> {
    let (a, b) = (field.msb?, field.lsb?);
    Some((a.min(b), a.max(b)))
}
fn width(row: &Row<'_>) -> u32 {
    row.reg
        .width
        .or_else(|| {
            row.fields
                .iter()
                .filter_map(|(_, f)| range(f))
                .map(|(_, hi)| hi.saturating_add(1))
                .max()
        })
        .unwrap_or(32)
        .max(1)
}
fn field_at<'a>(row: &Row<'a>, bit: u32) -> Option<(Id, &'a Item)> {
    row.fields
        .iter()
        .copied()
        .find(|(_, f)| range(f).is_some_and(|(lo, hi)| (lo..=hi).contains(&bit)))
}
// The importer emits hex constants or RDL reference paths. Missing and symbolic
// values stay unknown; a short numeric constant is zero-extended.
pub(super) fn value_bit(value: &str, bit: u32) -> Option<bool> {
    if let Some(hex) = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let nibble = hex
            .bytes()
            .rev()
            .nth((bit / 4) as usize)
            .map_or(0, |b| (b as char).to_digit(16).unwrap());
        Some(nibble & (1 << (bit % 4)) != 0)
    } else {
        Some(value.parse::<u128>().ok()?.checked_shr(bit).unwrap_or(0) & 1 != 0)
    }
}
fn reset_bit(row: &Row<'_>, field: Option<&Item>, bit: u32) -> Option<bool> {
    if let Some(f) = field {
        if let Some(s) = &f.reset {
            return value_bit(s, bit - range(f)?.0);
        }
    }
    value_bit(row.reg.reset.as_deref()?, bit)
}
pub(super) fn reset_summary(row: &Row<'_>) -> String {
    let width = width(row);
    if width > 32 {
        return row.reg.reset.clone().unwrap_or_else(|| "See words".into());
    }
    let mut text = String::from("0x");
    let mut known = false;
    for n in (0..width.div_ceil(4)).rev() {
        let mut value = 0;
        let mut unknown = false;
        for j in 0..4 {
            let bit = n * 4 + j;
            if bit >= width {
                break;
            }
            match reset_bit(row, field_at(row, bit).map(|(_, f)| f), bit) {
                Some(set) => {
                    known = true;
                    if set {
                        value |= 1 << j;
                    }
                }
                None => unknown = true,
            }
        }
        text.push(if unknown {
            '?'
        } else {
            char::from_digit(value, 16).unwrap().to_ascii_uppercase()
        });
    }
    if known {
        text
    } else {
        row.reg.reset.clone().unwrap_or_else(|| "—".into())
    }
}
pub(super) fn detail(
    ui: &mut Ui,
    row: &Row<'_>,
    selected: &mut Option<Id>,
    reveal: bool,
    picking: bool,
    insert: &mut Option<Id>,
    refs: &mut Option<Id>,
) {
    let width = width(row);
    let pages = width.div_ceil(32);
    let key = ui.make_persistent_id(("register_word", &row.reg.path));
    let mut word = ui
        .data(|d| d.get_temp::<u32>(key))
        .unwrap_or(0)
        .min(pages - 1);
    if reveal {
        word = row
            .fields
            .iter()
            .find(|(id, _)| Some(*id) == *selected)
            .and_then(|(_, f)| range(f))
            .map_or(0, |(lo, _)| lo / 32)
            .min(pages - 1);
    }
    ui.horizontal_wrapped(|ui| {
        ui.strong(&row.reg.path);
        ui.weak(format!("0x{:X}  ·  {} bits", row.reg.address, width));
        if pages > 1 {
            if ui.add_enabled(word > 0, Button::new("‹")).clicked() {
                word -= 1;
            }
            ui.label(format!("Word {} / {pages}", word + 1));
            if ui.add_enabled(word + 1 < pages, Button::new("›")).clicked() {
                word += 1;
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(key, word));
    let base = word * 32;
    let count = (width - base).min(32);
    const TICKS: f32 = 22.;
    const FIELD: f32 = 88.;
    const META: f32 = 22.;
    let access_lines = row.fields.iter().map(|(_, f)| 1 + f.effects().count()).max().unwrap_or(1);
    let height = TICKS + FIELD + META * (1 + access_lines) as f32;
    ui.add_space(4.);
    let font = FontId::monospace(inspector_style::DATA_TEXT_SIZE);
    let divider = Stroke::new(1., ui.visuals().widgets.noninteractive.bg_stroke.color);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.;
        let (labels, _) = ui.allocate_exact_size(vec2(62., height), Sense::hover());
        let band = |rect: Rect, top, bottom| {
            Rect::from_min_max(
                pos2(rect.left(), rect.top() + top),
                pos2(rect.right(), rect.top() + bottom),
            )
        };
        ui.painter()
            .rect_filled(band(labels, 0., TICKS), 0., ui.visuals().window_fill);
        ui.painter().rect_filled(
            band(labels, TICKS + FIELD, height),
            0.,
            ui.visuals().window_fill,
        );
        ui.painter()
            .hline(labels.x_range(), labels.top() + TICKS + FIELD, divider);
        for (name, y) in [
            ("Bit", TICKS / 2.),
            ("Field", TICKS + FIELD / 2.),
            ("Reset", TICKS + FIELD + META / 2.),
            ("Access", TICKS + FIELD + 1.5 * META),
        ] {
            ui.painter().text(
                labels.left_top() + vec2(5., y),
                Align2::LEFT_CENTER,
                name,
                font.clone(),
                ui.visuals().text_color(),
            );
        }
        let min_unit = if row.fields.iter().any(|(_, f)| matches!(f.access.as_deref(), Some("w1" | "rw1")) || f.effects().any(|e| e.contains("user"))) { 68. } else { 36. };
        let unit = (ui.available_width() / count as f32).clamp(min_unit, 100.);
        ScrollArea::horizontal()
            .id_salt(("bit_word", row.id))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let (map, _) =
                    ui.allocate_exact_size(vec2(unit * count as f32, height), Sense::hover());
                ui.painter()
                    .rect_filled(band(map, 0., TICKS), 0., ui.visuals().window_fill);
                ui.painter().rect_filled(
                    band(map, TICKS + FIELD, height),
                    0.,
                    ui.visuals().window_fill,
                );
                let ink = ui.visuals().text_color();
                let mut offset = 0;
                while offset < count {
                    let hi = base + (count - 1 - offset);
                    let field = field_at(row, hi);
                    let id = field.map(|(id, _)| id);
                    let first = offset;
                    offset += 1;
                    while offset < count
                        && field_at(row, base + (count - 1 - offset)).map(|(id, _)| id) == id
                    {
                        offset += 1;
                    }
                    let lo = base + (count - offset);
                    let left = map.left() + first as f32 * unit;
                    for bit in lo..=hi {
                        let x = left + (hi - bit) as f32 * unit + unit / 2.;
                        ui.painter().text(
                            pos2(x, map.top() + TICKS / 2.),
                            Align2::CENTER_CENTER,
                            bit,
                            font.clone(),
                            ui.visuals().text_color(),
                        );
                    }
                    let rect = Rect::from_min_max(
                        pos2(left, map.top() + TICKS),
                        pos2(map.left() + offset as f32 * unit, map.bottom()),
                    );
                    let resp = ui.interact(
                        rect,
                        ui.id().with((row.id, hi)),
                        if id.is_some() {
                            Sense::click()
                        } else {
                            Sense::hover()
                        },
                    );
                    let active = id.is_some() && id == *selected;
                    let fill = match (id, active, resp.hovered()) {
                        (None, _, _) => Some(Color32::from_black_alpha(30)),
                        (_, true, _) => Some(Color32::from_rgba_unmultiplied(64, 139, 190, 68)),
                        (_, _, true) => Some(ui.visuals().widgets.hovered.weak_bg_fill),
                        _ => None,
                    };
                    if let Some(fill) = fill {
                        ui.painter().rect_filled(rect, 0., fill);
                    }
                    ui.painter().vline(left, rect.y_range(), divider);
                    ui.painter()
                        .hline(rect.x_range(), rect.top() + FIELD, divider);
                    if active {
                        ui.painter().hline(
                            rect.x_range(),
                            rect.top() + 1.,
                            Stroke::new(2., ui.visuals().hyperlink_color),
                        );
                    }
                    let name = field.map_or("Reserved", |(_, f)| {
                        f.path.rsplit('.').next().unwrap_or(&f.path)
                    });
                    let mut job = eframe::egui::text::LayoutJob::simple(
                        name.replace('_', "_\u{200b}"),
                        font.clone(),
                        ink,
                        rect.width() - 6.,
                    );
                    job.wrap.max_rows = 3;
                    let galley = ui.fonts(|fonts| fonts.layout_job(job));
                    let pos = pos2(rect.center().x, rect.top() + FIELD / 2.) - galley.size() / 2.;
                    ui.painter().galley(pos, galley, ink);
                    let reset = match field {
                        None => "—".into(),
                        Some((_, f)) => {
                            let value: Option<u32> = (lo..=hi).rev().try_fold(0, |v, bit| {
                                Some((v << 1) | u32::from(reset_bit(row, Some(f), bit)?))
                            });
                            match value {
                                None => "?".into(),
                                Some(v) if lo == hi => v.to_string(),
                                Some(v) if hi - lo < 4 => {
                                    format!("0b{v:0width$b}", width = (hi - lo + 1) as usize)
                                }
                                Some(v) => format!("0x{v:X}"),
                            }
                        }
                    };
                    let mode = field.map_or("—", |(_, f)| f.sw_mode());
                    let values = [reset.as_str(), mode].into_iter()
                        .chain(field.into_iter().flat_map(|(_, f)| f.effects()));
                    for (i, value) in values.enumerate() {
                        let y = rect.top() + FIELD + META * i as f32;
                        ui.painter().text(
                            pos2(rect.center().x, y + META / 2.),
                            Align2::CENTER_CENTER,
                            value,
                            font.clone(),
                            ink,
                        );
                    }
                    if let Some((id, f)) = field {
                        if reveal && active {
                            resp.scroll_to_me(Some(Align::Center));
                        }
                        if !picking {
                            super::super::search::reference_menu(&resp, id, refs);
                        }
                        if resp
                            .on_hover_text(format!("{}  [{hi}:{lo}]", f.path))
                            .clicked()
                        {
                            *selected = Some(id);
                            if picking {
                                *insert = Some(id);
                            }
                        }
                    }
                }
            });
    });
}
