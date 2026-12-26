//! Simge görünümü

use super::*;

/// Simge görünümünde bir satır: grup başlığı ya da `view[a..b]`
pub(super) enum GLine {
    Head(usize),
    Row(usize, usize),
}

impl App {
    pub(super) fn grid_view(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let size = VIEW_LEVELS[self.view_level].0 as f32;
        // Explorer ölçüleri: 96 px simgede öğe aralığı ~122 px, ad en fazla 3 satır
        let tile_w = (size + 22.0).max(80.0);
        let tile_h = size + 76.0;
        let gap = 4.0;
        let avail = ui.available_width() - 8.0;
        let cols = ((avail + gap) / (tile_w + gap)).floor().max(1.0) as usize;
        self.grid_cols = cols;
        let ctx = ui.ctx().clone();
        let px = icon_px(&ctx, size);

        let App { tabs, active, images, renaming, show_ext, accent, clipboard, cut_paths, item_rects, type_names, .. } = self;
        let (show_ext, accent) = (*show_ext, *accent);
        let t = &mut tabs[*active];
        let in_search = t.search.is_some();
        let n = t.view.len();
        let rows = n.div_ceil(cols);
        let cutting = matches!(clipboard, Some((_, true)));
        let mut commit: Option<(PathBuf, String)> = None;
        let mut cancel_rename = false;

        let pl = pal_of(ui);
        // Satırlar: (y, yükseklik, tür). Gruplama yoksa yalnızca öğe satırları.
        let head_h = 34.0;
        let mut glines: Vec<(f32, f32, GLine)> = Vec::new();
        let mut y = 4.0;
        let push_rows = |glines: &mut Vec<(f32, f32, GLine)>, y: &mut f32, start: usize, len: usize| {
            for k in 0..len.div_ceil(cols) {
                let a = start + k * cols;
                glines.push((*y, tile_h + gap, GLine::Row(a, (a + cols).min(start + len))));
                *y += tile_h + gap;
            }
        };
        if t.groups.is_empty() {
            push_rows(&mut glines, &mut y, 0, n);
        } else {
            for (gi, g) in t.groups.iter().enumerate() {
                glines.push((y, head_h, GLine::Head(gi)));
                y += head_h;
                push_rows(&mut glines, &mut y, g.start, g.len);
            }
        }
        let total_h = y + 8.0;
        let _ = rows;

        let mut area = egui::ScrollArea::vertical().auto_shrink(false).drag_to_scroll(false);
        let view_h = ui.available_height();
        let mut off = t.scroll;
        if let Some(y) = t.take_restore_scroll(total_h, view_h) {
            off = y;
            area = area.vertical_scroll_offset(off);
        }
        if t.scroll_to_cursor {
            if let Some(r) = t.cursor_row() {
                let top = glines.iter().find(|(_, _, l)| matches!(l, GLine::Row(a, b) if r >= *a && r < *b)).map(|(y, _, _)| *y).unwrap_or(0.0);
                if top < off {
                    area = area.vertical_scroll_offset(top);
                } else if top + tile_h > off + view_h {
                    area = area.vertical_scroll_offset(top + tile_h - view_h + gap);
                }
            }
            t.scroll_to_cursor = false;
        }
        let mut toggle_group: Option<String> = None;
        let out = area.show_viewport(ui, |ui, viewport| {
            let origin = ui.max_rect().min;
            let width = ui.available_width();
            ui.set_min_height(total_h);
            ui.set_min_width(width);
            let weak = ui.visuals().weak_text_color();
            let text_color = ui.visuals().text_color();
            for (ly, lh, line) in glines.iter() {
                if ly + lh < viewport.min.y || *ly > viewport.max.y {
                    continue;
                }
                let line_rect = Rect::from_min_size(origin + egui::vec2(0.0, *ly), egui::vec2(width, *lh));
                let (row_start, row_end) = match line {
                    GLine::Head(gi) => {
                        let g = &t.groups[*gi];
                        if group_header(ui, line_rect.with_max_x(line_rect.left() + 260.0).shrink2(egui::vec2(0.0, 3.0)), crate::i18n::t(&g.label), !g.collapsed, ui.id().with(("ghead", &g.label))).clicked() {
                            toggle_group = Some(g.label.clone());
                        }
                        continue;
                    }
                    GLine::Row(a, b) => (*a, *b),
                };
                let mut row_ui = ui.new_child(egui::UiBuilder::new().max_rect(line_rect).layout(Layout::left_to_right(Align::Min)));
                let ui = &mut row_ui;
                ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
                {
                    ui.add_space(4.0);
                    for r in row_start..row_end {
                        let idx = t.view[r];
                        let e = t.entries[idx].clone();
                        let selected = t.selection.contains(&idx);
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(tile_w, tile_h), Sense::click_and_drag());
                        item_rects.push((idx, rect));
                        let painter = ui.painter().clone();
                        if selected {
                            painter.rect_filled(rect, 4.0, if resp.hovered() { pl.sel_hover } else { pl.sel });
                        } else if resp.hovered() {
                            painter.rect_filled(rect, 4.0, pl.hover);
                        }
                        if t.cursor == Some(idx) && !selected && t.selection.is_empty() {
                            painter.rect_stroke(rect, 4.0, Stroke::new(1.0_f32, pl.line), egui::StrokeKind::Inside);
                        }
                        // Görsel
                        let img_rect = Rect::from_min_size(rect.min + egui::vec2((tile_w - size) / 2.0, 8.0), Vec2::splat(size));
                        let thumb = e.thumbnail;
                        let (key, icon_only) = if thumb { (format!("t{px}:{}", e.path.display()), false) } else { (icon_key(&e.path, e.is_dir, &e.ext, px, e.plain_dir), true) };
                        let dim = e.hidden || cutting && cut_paths.contains(&e.path);
                        let tint = if dim { Color32::from_white_alpha(130) } else { Color32::WHITE };
                        match images.get(&key, &e.path, px, icon_only) {
                            Img::Ready(tex) => {
                                let r = fit_rect(tex.size_vec2(), img_rect);
                                painter.image(tex.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), tint);
                                if thumb && !icon_only {
                                    painter.rect_stroke(r, 0.0, Stroke::new(1.0_f32, Color32::from_black_alpha(40)), egui::StrokeKind::Outside);
                                }
                            }
                            Img::Failed => paint_fallback(&painter, img_rect, e.is_dir),
                            // Küçük resim gecikirse dosyanın türünün simgesi gösterilir
                            Img::Pending(since) if thumb => {
                                if waited_long(&ctx, since) {
                                    match images.get(&icon_key(&e.path, false, &e.ext, px, false), &e.path, px, true) {
                                        Img::Ready(tex) => {
                                            painter.image(tex.id(), fit_rect(tex.size_vec2(), img_rect), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), tint);
                                        }
                                        _ => paint_waiting(&painter, img_rect, false, since),
                                    }
                                }
                            }
                            Img::Pending(since) => paint_waiting(&painter, img_rect, e.is_dir, since),
                        }
                        // Ad (en fazla 2 satır, ortalı) ya da yeniden adlandırma kutusu
                        let name_rect = Rect::from_min_max(egui::pos2(rect.left() + 4.0, img_rect.bottom() + 6.0), egui::pos2(rect.right() - 4.0, rect.bottom() - 2.0));
                        match renaming.as_mut().filter(|rn| rn.path == e.path) {
                            Some(rn) => {
                                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(name_rect.expand2(egui::vec2(18.0, 0.0))));
                                let out = egui::TextEdit::singleline(&mut rn.text).id(egui::Id::new("inline_rename")).horizontal_align(Align::Center).desired_width(f32::INFINITY).show(&mut child);
                                if rn.first {
                                    out.response.request_focus();
                                    let stem = if e.is_dir { rn.text.chars().count() } else { rn.text.rfind('.').filter(|&d| d > 0).map(|d| rn.text[..d].chars().count()).unwrap_or(rn.text.chars().count()) };
                                    let mut st = out.state.clone();
                                    st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(stem))));
                                    st.store(&ctx, out.response.id);
                                    rn.first = false;
                                } else if out.response.lost_focus() {
                                    if ctx.input(|i| i.key_pressed(Key::Escape)) {
                                        cancel_rename = true;
                                    } else {
                                        commit = Some((rn.path.clone(), rn.text.clone()));
                                    }
                                }
                            }
                            None => {
                                let mut job = egui::text::LayoutJob::simple(display_name(&e, show_ext), egui::TextStyle::Body.resolve(ui.style()), if dim { weak } else { text_color }, name_rect.width());
                                job.wrap.max_rows = 3;
                                job.wrap.break_anywhere = false;
                                job.halign = Align::Center;
                                let galley = painter.layout_job(job);
                                painter.galley(egui::pos2(name_rect.center().x, name_rect.top()), galley, text_color);
                            }
                        }

                        handle_item_click(t, &resp, r, idx, selected, &e, actions);
                        if e.is_dir {
                            drop_target_p(&painter, &resp, &e.path, accent, actions);
                        }
                        let tn = type_name_cached(type_names, &e);
                        let resp = resp.on_hover_ui(|ui| {
                            ui.label(RichText::new(&e.name).strong());
                            ui.label(crate::i18n::tf("Tür: {}", &[&tn]));
                            if !e.is_dir {
                                ui.label(crate::i18n::tf("Boyut: {}", &[&crate::format::size(e.size)]));
                            }
                            ui.label(crate::i18n::tf("Değiştirme: {}", &[&crate::format::time(e.modified)]));
                        });
                        if !(NATIVE_MENU && resp.secondary_clicked() && resp.ctx.input(|i| i.modifiers.shift)) {
                            let (p, d) = (e.path.clone(), e.is_dir);
                            resp.context_menu(|ui| item_menu(ui, &p, d, in_search, self.shell_menu.items(&p), &self.hidden_shell, &mut self.shell_wanted, actions));
                        }
                    }
                }
            }
        });
        t.scrolled(out.state.offset.y);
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
