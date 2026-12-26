//! Ayrıntılar görünümü

use super::*;

/// Sütun başlıkları, öğe satırları ve grup başlıklarının yüksekliği
const HEADER_H: f32 = 28.0;
const ROW_H: f32 = 28.0;
const HEAD_H: f32 = 34.0;

/// Ayrıntılar görünümünde bir satır: grup başlığı ya da `view` içindeki öğe
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Line {
    Head(usize),
    Item(usize),
}

/// Satır sırası ile öğeler arasındaki eşleme. Yüz binlerce satırlık bir liste her karede kurulmaz.
pub(super) struct Lines {
    /// Her grubun başlık satırı, ilk öğesi ve öğe sayısı
    groups: Vec<(usize, usize, usize)>,
    pub(super) len: usize,
}

impl Lines {
    pub(super) fn new(items: usize, groups: impl Iterator<Item = (usize, usize)>) -> Lines {
        let groups: Vec<_> = groups.enumerate().map(|(gi, (start, len))| (start + gi, start, len)).collect();
        Lines { len: items + groups.len(), groups }
    }

    pub(super) fn at(&self, line: usize) -> Line {
        let Some(gi) = self.groups.partition_point(|g| g.0 <= line).checked_sub(1) else { return Line::Item(line) };
        let (head, start, _) = self.groups[gi];
        if head == line { Line::Head(gi) } else { Line::Item(start + line - head - 1) }
    }

    pub(super) fn of_item(&self, row: usize) -> usize {
        self.groups.iter().find(|g| g.1 <= row && row < g.1 + g.2).map_or(row, |g| g.0 + 1 + row - g.1)
    }

    /// İçerik koordinatında verilen dikey aralığa değen öğeler
    pub(super) fn between(&self, y: egui::Rangef, row_h: f32, head_h: f32) -> Vec<usize> {
        let whole = [(0, 0, self.len)];
        let (groups, head_h) = if self.groups.is_empty() { (&whole[..], 0.0) } else { (&self.groups[..], head_h) };
        let mut top = 0.0;
        let mut out = Vec::new();
        for &(_, start, len) in groups {
            top += head_h;
            let line = |v: f32| (v.max(0.0) as usize).min(len);
            out.extend(start + line((y.min - top) / row_h)..start + line(((y.max - top) / row_h).ceil()));
            top += len as f32 * row_h;
        }
        out
    }
}

impl App {
    pub(super) fn details_view(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) -> Shown {
        let App { tabs, active, images, renaming, type_names, show_ext, accent, clipboard, cut_paths, dir_sizes, sort, asc, shell_menu, shell_wanted, hidden_shell, .. } = self;
        let (sort, asc, show_ext, accent) = (*sort, *asc, *show_ext, *accent);
        let t = &mut tabs[*active];
        let in_search = t.search.is_some();
        let cutting = matches!(clipboard, Some((_, true)));
        let mut commit: Option<(PathBuf, String)> = None;
        let mut cancel_rename = false;
        let focus_line = pal_of(ui).line;
        let _ = accent;

        let row_h = ROW_H;
        // Sütunlar pencereye göre hesaplanır: ad esner, diğerleri sabit; dar pencerede "Tür" gizlenir
        let avail = ui.available_width();
        let show_type = avail > 620.0;
        let w_date = 156.0;
        let w_size = 86.0;
        let w_type = (avail * 0.17).clamp(110.0, 190.0);
        let w_loc = (avail * 0.22).clamp(120.0, 300.0);
        let gap = ui.spacing().item_spacing.y;
        let view_h = ui.available_height() - HEADER_H - gap;
        let mut table = TableBuilder::new(ui)
            .striped(false)
            .resizable(false)
            .sense(Sense::click_and_drag())
            .drag_to_scroll(false)
            .auto_shrink(false)
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::remainder().at_least(120.0).clip(true));
        if in_search {
            table = table.column(Column::exact(w_loc).clip(true));
        }
        table = table.column(Column::exact(w_date).clip(true));
        if show_type {
            table = table.column(Column::exact(w_type).clip(true));
        }
        table = table.column(Column::exact(w_size).clip(true));
        // Satırlar: grup başlıkları + öğeler (gruplama yoksa yalnızca öğeler)
        let lines = Lines::new(t.view.len(), t.groups.iter().map(|g| (g.start, g.len)));
        // Satır yüksekliklerine tablonun satır aralığı eklenir
        let content_h = lines.len as f32 * (row_h + gap) + t.groups.len() as f32 * (HEAD_H - row_h) - gap;
        if let Some(y) = t.take_restore_scroll(content_h, view_h) {
            table = table.vertical_scroll_offset(y);
        }
        if t.scroll_to_cursor {
            if let Some(r) = t.cursor_row() {
                table = table.scroll_to_row(lines.of_item(r), None);
            }
            t.scroll_to_cursor = false;
        }
        let mut toggle_group: Option<String> = None;

        let arrow = |k: SortKey| if sort == k { if asc { "  ⏶" } else { "  ⏷" } } else { "" };
        let out = table
            .header(HEADER_H, |mut h| {
                let mut head = |h: &mut egui_extras::TableRow, label: &str, key: Option<SortKey>, right: bool| {
                    h.col(|ui| {
                        let text = format!("{label}{}", key.map(arrow).unwrap_or(""));
                        let layout = if right { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) };
                        ui.with_layout(layout, |ui| {
                            let r = ui.add(egui::Button::new(RichText::new(text).color(ui.visuals().weak_text_color())).frame(false));
                            if r.clicked() {
                                if let Some(k) = key {
                                    actions.push(Action::Sort(k));
                                }
                            }
                        });
                    });
                };
                head(&mut h, crate::i18n::t("Ad"), Some(SortKey::Name), false);
                if in_search {
                    head(&mut h, crate::i18n::t("Klasör"), None, false);
                }
                head(&mut h, crate::i18n::t("Değiştirme tarihi"), Some(SortKey::Modified), false);
                if show_type {
                    head(&mut h, crate::i18n::t("Tür"), Some(SortKey::Type), false);
                }
                head(&mut h, crate::i18n::t("Boyut"), Some(SortKey::Size), true);
            })
            .body(|mut body| {
                let weak = body.ui_mut().visuals().weak_text_color();
                let painter = body.ui_mut().painter().clone();
                let grouped = !t.groups.is_empty();
                let draw = |mut row: egui_extras::TableRow<'_, '_>| {
                    let r = match lines.at(row.index()) {
                        Line::Head(gi) => {
                            let g = &t.groups[gi];
                            row.col(|ui| {
                                let rect = ui.max_rect().with_max_x(ui.max_rect().left() + 260.0);
                                if group_header(ui, rect, crate::i18n::t(&g.label), !g.collapsed, ui.id().with(("ghead", &g.label))).clicked() {
                                    toggle_group = Some(g.label.clone());
                                }
                            });
                            return;
                        }
                        Line::Item(r) => r,
                    };
                    let idx = t.view[r];
                    let e = t.entries[idx].clone();
                    let selected = t.selection.contains(&idx);
                    row.set_selected(selected);
                    let dim = e.hidden || cutting && cut_paths.contains(&e.path);
                    let txt = |s: String| {
                        let rt = RichText::new(s);
                        if dim { rt.color(weak) } else { rt }
                    };
                    row.col(|ui| {
                        ui.add_space(4.0);
                        let resp = paint_icon(ui, images, &e.path, e.is_dir, &e.ext, e.plain_dir, 18.0, fsutil::icon(&e));
                        if dim {
                            ui.painter().rect_filled(resp.rect, 0.0, ui.visuals().extreme_bg_color.gamma_multiply(0.5));
                        }
                        ui.add_space(4.0);
                        match renaming.as_mut().filter(|rn| rn.path == e.path) {
                            Some(rn) => {
                                let out = egui::TextEdit::singleline(&mut rn.text).id(egui::Id::new("inline_rename")).desired_width(f32::INFINITY).show(ui);
                                if rn.first {
                                    out.response.request_focus();
                                    let stem = if e.is_dir { rn.text.chars().count() } else { rn.text.rfind('.').filter(|&d| d > 0).map(|d| rn.text[..d].chars().count()).unwrap_or(rn.text.chars().count()) };
                                    let mut st = out.state.clone();
                                    st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(stem))));
                                    st.store(ui.ctx(), out.response.id);
                                    rn.first = false;
                                } else if out.response.lost_focus() {
                                    if ui.input(|i| i.key_pressed(Key::Escape)) {
                                        cancel_rename = true;
                                    } else {
                                        commit = Some((rn.path.clone(), rn.text.clone()));
                                    }
                                }
                            }
                            None => {
                                ui.add(egui::Label::new(txt(display_name(&e, show_ext))).truncate());
                            }
                        }
                    });
                    if in_search {
                        row.col(|ui| {
                            let loc = e
                                .path
                                .parent()
                                .and_then(|p| p.strip_prefix(&t.path).ok())
                                .map(|p| if p.as_os_str().is_empty() { ".".into() } else { p.to_string_lossy().into_owned() })
                                .unwrap_or_default();
                            ui.add(egui::Label::new(RichText::new(loc).color(weak)).truncate());
                        });
                    }
                    row.col(|ui| {
                        ui.label(RichText::new(crate::format::time(e.modified)).color(weak));
                    });
                    if show_type {
                        row.col(|ui| {
                            ui.add(egui::Label::new(RichText::new(type_name_cached(type_names, &e)).color(weak)).truncate());
                        });
                    }
                    row.col(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let s = if e.is_dir { dir_sizes.lock().unwrap().get(&e.path).map(|s| crate::format::size(*s)).unwrap_or_default() } else { crate::format::size(e.size) };
                            ui.label(RichText::new(s).color(weak));
                        });
                    });

                    let resp = row.response();
                    if t.cursor == Some(idx) && !selected && t.selection.is_empty() {
                        painter.rect_stroke(resp.rect.shrink(1.0), 4.0, Stroke::new(1.0_f32, focus_line), egui::StrokeKind::Inside);
                    }
                    handle_item_click(t, &resp, r, idx, selected, &e, actions);
                    if e.is_dir {
                        drop_target_p(&painter, &resp, &e.path, accent, actions);
                    }
                    if !(NATIVE_MENU && resp.secondary_clicked() && resp.ctx.input(|i| i.modifiers.shift)) {
                        let (p, d) = (e.path.clone(), e.is_dir);
                        resp.context_menu(|ui| item_menu(ui, &p, d, in_search, shell_menu.items(&p), hidden_shell, shell_wanted, actions));
                    }
                };
                if grouped {
                    body.heterogeneous_rows((0..lines.len).map(|l| if matches!(lines.at(l), Line::Head(_)) { HEAD_H } else { row_h }), draw);
                } else {
                    body.rows(row_h, lines.len, draw);
                }
            });

        t.scrolled(out.state.offset.y);
        let shown = Shown::new(&out, Rows::Lines { lines, row_h: row_h + gap, head_h: HEAD_H + gap });
        if let Some(label) = toggle_group {
            if !t.collapsed_groups.remove(&label) {
                t.collapsed_groups.insert(label);
            }
            t.view_dirty = true;
        }
        if cancel_rename {
            *renaming = None;
        }
        if let Some((p, text)) = commit {
            *renaming = None;
            self.commit_rename(p, text);
        }
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_map_rows_around_group_headers() {
        let plain = Lines::new(3, std::iter::empty());
        assert_eq!((plain.len, plain.at(2), plain.of_item(2)), (3, Line::Item(2), 2));

        // İkinci grup kapalı
        let l = Lines::new(5, [(0, 2), (2, 0), (2, 3)].into_iter());
        let all: Vec<Line> = (0..l.len).map(|i| l.at(i)).collect();
        assert_eq!(all, [Line::Head(0), Line::Item(0), Line::Item(1), Line::Head(1), Line::Head(2), Line::Item(2), Line::Item(3), Line::Item(4)]);
        for r in 0..5 {
            assert_eq!(l.at(l.of_item(r)), Line::Item(r));
        }
    }

    #[test]
    fn vertical_range_finds_rows_that_are_not_drawn() {
        let r = egui::Rangef::new;
        let plain = Lines::new(1000, std::iter::empty());
        assert_eq!(plain.between(r(25.0, 41.0), 10.0, 0.0), [2, 3, 4]);
        assert_eq!(plain.between(r(-50.0, 5.0), 10.0, 0.0), [0]);
        assert_eq!(plain.between(r(9985.0, 20000.0), 10.0, 0.0), [998, 999]);
        // Başlık 0-20, öğeler 20-40, başlık 40-60, öğeler 60-90
        let l = Lines::new(5, [(0, 2), (2, 3)].into_iter());
        assert_eq!(l.between(r(35.0, 65.0), 10.0, 20.0), [1, 2]);
        assert_eq!(l.between(r(42.0, 55.0), 10.0, 20.0), [] as [usize; 0]);
    }
}
