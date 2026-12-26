//! Ayrıntılar görünümü

use super::*;

/// Ayrıntılar görünümünde bir satır: grup başlığı ya da `view` içindeki öğe
pub(super) enum Line {
    Head(usize),
    Item(usize),
}

impl App {
    pub(super) fn details_view(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let App { tabs, active, images, renaming, type_names, show_ext, accent, clipboard, dir_sizes, sort, asc, item_rects, shell_menu, shell_wanted, hidden_shell, .. } = self;
        let shell_items = shell_menu.as_ref().and_then(|(_, m)| m.as_ref());
        let (sort, asc, show_ext, accent) = (*sort, *asc, *show_ext, *accent);
        let t = &mut tabs[*active];
        let in_search = t.search.is_some();
        let dir_sizes = dir_sizes.lock().unwrap().clone();
        let cut_set: std::collections::HashSet<PathBuf> = match clipboard {
            Some((v, true)) => v.iter().cloned().collect(),
            _ => Default::default(),
        };
        let mut commit: Option<(PathBuf, String)> = None;
        let mut cancel_rename = false;
        let focus_line = pal_of(ui).line;
        let _ = accent;

        let row_h = 28.0;
        // Sütunlar pencereye göre hesaplanır: ad esner, diğerleri sabit; dar pencerede "Tür" gizlenir
        let avail = ui.available_width();
        let show_type = avail > 620.0;
        let w_date = 140.0;
        let w_size = 86.0;
        let w_type = (avail * 0.17).clamp(110.0, 190.0);
        let w_loc = (avail * 0.22).clamp(120.0, 300.0);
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
        let lines: Vec<Line> = if t.groups.is_empty() {
            (0..t.view.len()).map(Line::Item).collect()
        } else {
            let mut v = Vec::with_capacity(t.view.len() + t.groups.len());
            for (gi, g) in t.groups.iter().enumerate() {
                v.push(Line::Head(gi));
                v.extend((g.start..g.start + g.len).map(Line::Item));
            }
            v
        };
        if t.scroll_to_cursor {
            if let Some(r) = t.cursor_row() {
                if let Some(li) = lines.iter().position(|l| matches!(l, Line::Item(x) if *x == r)) {
                    table = table.scroll_to_row(li, None);
                }
            }
            t.scroll_to_cursor = false;
        }
        let mut toggle_group: Option<String> = None;

        let arrow = |k: SortKey| if sort == k { if asc { "  ⏶" } else { "  ⏷" } } else { "" };
        table
            .header(28.0, |mut h| {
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
                let heights: Vec<f32> = lines.iter().map(|l| if matches!(l, Line::Head(_)) { 34.0 } else { row_h }).collect();
                body.heterogeneous_rows(heights.into_iter(), |mut row| {
                    let r = match lines[row.index()] {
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
                    let dim = e.hidden || cut_set.contains(&e.path);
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
                        ui.label(RichText::new(fsutil::format_time(e.modified)).color(weak));
                    });
                    if show_type {
                        row.col(|ui| {
                            ui.add(egui::Label::new(RichText::new(type_name_cached(type_names, &e)).color(weak)).truncate());
                        });
                    }
                    row.col(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let s = if e.is_dir { dir_sizes.get(&e.path).map(|s| fsutil::format_size(*s)).unwrap_or_default() } else { fsutil::format_size(e.size) };
                            ui.label(RichText::new(s).color(weak));
                        });
                    });

                    let resp = row.response();
                    item_rects.push((idx, resp.rect));
                    if t.cursor == Some(idx) && !selected && t.selection.is_empty() {
                        painter.rect_stroke(resp.rect.shrink(1.0), 4.0, Stroke::new(1.0_f32, focus_line), egui::StrokeKind::Inside);
                    }
                    handle_item_click(t, &resp, r, idx, selected, &e, actions);
                    if e.is_dir {
                        drop_target_p(&painter, &resp, &e.path, accent, actions);
                    }
                    if !(NATIVE_MENU && resp.secondary_clicked() && resp.ctx.input(|i| i.modifiers.shift)) {
                        let (p, d) = (e.path.clone(), e.is_dir);
                        resp.context_menu(|ui| item_menu(ui, &p, d, in_search, shell_items, hidden_shell, shell_wanted, actions));
                    }
                });
            });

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
    }
}
