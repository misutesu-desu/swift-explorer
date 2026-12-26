//! Giriş ve Bu bilgisayar sayfaları

use super::*;

impl App {
    /// Açılıp kapanabilen grup başlığı (Giriş/Bu bilgisayar sayfaları için)
    pub(super) fn page_group(&mut self, ui: &mut egui::Ui, key: &str, label: &str) -> bool {
        let id = egui::Id::new(("page_group", key));
        let open = !ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), Sense::hover());
        if group_header(ui, rect.with_max_x(rect.left() + 260.0), label, open, ui.id().with(("page_group", key))).clicked() {
            ui.ctx().data_mut(|d| d.insert_temp(id, open));
        }
        open
    }

    pub(super) fn home_page(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let accent = self.accent;
        let p = pal_of(ui);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(6.0);
            if self.page_group(ui, "quick", crate::i18n::t("Hızlı erişim")) {
                let mut tiles: Vec<(PathBuf, String, bool)> = self.known.iter().map(|(_, n, p)| (p.clone(), n.to_string(), false)).collect();
                tiles.extend(self.bookmarks.iter().map(|b| (b.clone(), path_label(b), true)));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                    ui.add_space(10.0);
                    for (path, name, pinned) in tiles {
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(250.0, 62.0), Sense::click());
                        button_info(&resp, true, &name);
                        if resp.hovered() {
                            ui.painter().rect_filled(rect, 4.0, p.hover);
                        }
                        let icon = Rect::from_min_size(rect.left_top() + egui::vec2(8.0, 7.0), Vec2::splat(48.0));
                        draw_icon(ui.painter(), &mut self.images, &path, true, "", icon);
                        let x = icon.right() + 10.0;
                        ui.painter().text(egui::pos2(x, rect.center().y - 9.0), Align2::LEFT_CENTER, short(&name, 26), egui::FontId::proportional(14.0), p.text);
                        let sub = if pinned { crate::i18n::t("Sabitlendi").to_string() } else { crate::i18n::t("Bu bilgisayar").to_string() };
                        ui.painter().text(egui::pos2(x, rect.center().y + 10.0), Align2::LEFT_CENTER, sub, egui::FontId::proportional(12.0), p.weak);
                        if resp.clicked() || resp.double_clicked() {
                            actions.push(Action::Navigate(path.clone()));
                        }
                        if resp.middle_clicked() {
                            actions.push(Action::NewTab(path.clone()));
                        }
                        drop_target(ui, &resp, &path, accent, actions);
                        resp.on_hover_text(path.display().to_string()).context_menu(|ui| {
                            if ui.button(crate::i18n::t("Yeni sekmede aç")).clicked() {
                                actions.push(Action::NewTab(path.clone()));
                                ui.close_menu();
                            }
                            if pinned && ui.button(crate::i18n::t("Hızlı erişimden kaldır")).clicked() {
                                actions.push(Action::RemoveBookmark(path.clone()));
                                ui.close_menu();
                            }
                        });
                    }
                });
                ui.add_space(10.0);
            }

            let recent: Vec<PathBuf> = self.recent.iter().filter(|p| !crate::tab::is_virtual(p)).take(20).cloned().collect();
            if !recent.is_empty() && self.page_group(ui, "recent", crate::i18n::t("Son")) {
                for path in &recent {
                    let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), Sense::click());
                    button_info(&r, true, &self.loc_name(path));
                    if r.hovered() {
                        ui.painter().rect_filled(rect.shrink2(egui::vec2(4.0, 0.0)), 4.0, p.hover);
                    }
                    let icon = Rect::from_center_size(egui::pos2(rect.left() + 30.0, rect.center().y), Vec2::splat(20.0));
                    draw_icon(ui.painter(), &mut self.images, path, true, "", icon);
                    ui.painter().text(egui::pos2(rect.left() + 50.0, rect.center().y), Align2::LEFT_CENTER, self.loc_name(path), egui::FontId::proportional(14.0), p.text);
                    let parent = path.parent().map(|x| x.display().to_string()).unwrap_or_default();
                    ui.painter().text(egui::pos2(rect.left() + 50.0 + (rect.width() * 0.4).max(260.0), rect.center().y), Align2::LEFT_CENTER, parent, egui::FontId::proportional(14.0), p.weak);
                    if r.clicked() || r.double_clicked() {
                        actions.push(Action::Navigate(path.clone()));
                    }
                    if r.middle_clicked() {
                        actions.push(Action::NewTab(path.clone()));
                    }
                    let pp = path.clone();
                    r.context_menu(|ui| {
                        if ui.button(crate::i18n::t("Yeni sekmede aç")).clicked() {
                            actions.push(Action::NewTab(pp.clone()));
                            ui.close_menu();
                        }
                        if ui.button(crate::i18n::t("Son listesini temizle")).clicked() {
                            self.recent.clear();
                            ui.close_menu();
                        }
                    });
                }
            }
            ui.add_space(20.0);
        });
    }

    /// "Bu bilgisayar": Cihazlar ve sürücüler
    pub(super) fn pc_page(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let accent = self.accent;
        let p = pal_of(ui);
        // Sürücülerin arasındaki boşluğa sağ tık; sürücü kutuları bunun üstünde kendi menüsünü açar
        let bg = ui.interact(ui.max_rect(), ui.id().with("pc_bg"), Sense::click());
        if NATIVE_MENU && bg.secondary_clicked() && ui.input(|i| i.modifiers.shift) {
            actions.push(Action::NativeMenu { path: PathBuf::from(THIS_PC), extended: true });
        } else {
            bg.context_menu(|ui| {
                pc_menu(ui, None, actions);
            });
        }
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(6.0);
            if self.page_group(ui, "drives", crate::i18n::t("Cihazlar ve sürücüler")) {
                // Yazarken sürücüleri süz; Enter tüm sürücülerde arar
                let pat = fsutil::Pattern::new(&self.tabs[self.active].filter);
                let drives: Vec<DriveInfo> = self.drives.lock().unwrap().iter().filter(|d| pat.matches(&d.label.to_lowercase())).cloned().collect();
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                    ui.add_space(10.0);
                    for d in drives {
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(262.0, 54.0), Sense::click());
                        let sel = self.tabs[self.active].cursor_path.as_ref() == Some(&d.root);
                        let info = if d.total > 0 { crate::i18n::tf("{} boş, {} toplam", &[&crate::format::size(d.free), &crate::format::size(d.total)]) } else { String::new() };
                        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, sel, format!("{} {info}", d.label).trim_end()));
                        if sel {
                            ui.painter().rect_filled(rect, 4.0, p.sel);
                        } else if resp.hovered() {
                            ui.painter().rect_filled(rect, 4.0, p.hover);
                        }
                        let icon = Rect::from_min_size(rect.left_top() + egui::vec2(4.0, 3.0), Vec2::splat(48.0));
                        draw_icon(ui.painter(), &mut self.images, &d.root, true, "", icon);
                        let x = icon.right() + 8.0;
                        ui.painter().text(egui::pos2(x, rect.top() + 11.0), Align2::LEFT_CENTER, &d.label, egui::FontId::proportional(13.0), p.text);
                        if d.total > 0 {
                            let used = 1.0 - d.free as f32 / d.total as f32;
                            let bar = Rect::from_min_size(egui::pos2(x, rect.top() + 21.0), egui::vec2(190.0, 14.0));
                            let track = if ui.visuals().dark_mode { Color32::from_rgb(230, 230, 230) } else { Color32::from_rgb(230, 230, 230) };
                            ui.painter().rect_filled(bar, 0.0, track);
                            // Explorer: %90 dolu olunca kırmızı
                            let fill = if used > 0.9 { Color32::from_rgb(196, 43, 28) } else { accent };
                            ui.painter().rect_filled(Rect::from_min_size(bar.min, egui::vec2(bar.width() * used.clamp(0.0, 1.0), bar.height())), 0.0, fill);
                            ui.painter().rect_stroke(bar, 0.0, Stroke::new(1.0_f32, Color32::from_rgb(188, 188, 188)), egui::StrokeKind::Inside);
                            ui.painter().text(egui::pos2(x, rect.top() + 45.0), Align2::LEFT_CENTER, &info, egui::FontId::proportional(13.0), p.weak);
                        }
                        if resp.clicked() {
                            self.tabs[self.active].cursor_path = Some(d.root.clone());
                        }
                        if resp.double_clicked() {
                            actions.push(Action::Navigate(d.root.clone()));
                        }
                        if resp.middle_clicked() {
                            actions.push(Action::NewTab(d.root.clone()));
                        }
                        drop_target(ui, &resp, &d.root, accent, actions);
                        let root = d.root.clone();
                        resp.context_menu(|ui| {
                            if ui.button(crate::i18n::t("Aç")).clicked() {
                                actions.push(Action::Navigate(root.clone()));
                                ui.close_menu();
                            }
                            if ui.button(crate::i18n::t("Yeni sekmede aç")).clicked() {
                                actions.push(Action::NewTab(root.clone()));
                                ui.close_menu();
                            }
                            if ui.button(crate::i18n::t("Özellikler")).clicked() {
                                actions.push(Action::Properties(root.clone()));
                                ui.close_menu();
                            }
                        });
                    }
                });
            }
            ui.add_space(20.0);
        });
    }
}
