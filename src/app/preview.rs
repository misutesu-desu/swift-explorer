//! Ayrıntılar bölmesi

use super::*;

impl App {
    pub(super) fn preview_panel(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let (sel, cur_path, count, home) = {
            let t = &self.tabs[self.active];
            let sel: Vec<Entry> = t.selected_entries().into_iter().cloned().collect();
            (sel, t.path.clone(), t.view.len(), !t.lists_files() || t.is_lazy())
        };
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.add_space(8.0);
            if home {
                ui.vertical_centered(|ui| ui.label(RichText::new(crate::i18n::t("Ayrıntılarını görmek için bir öğe seçin.")).weak()));
                return;
            }
            if sel.len() > 1 {
                let total: u64 = sel.iter().map(|e| e.size).sum();
                ui.vertical_centered(|ui| {
                    ui.label(icon_rt("📚").size(64.0));
                    ui.heading(crate::i18n::tf("{} öğe seçildi", &[&sel.len()]));
                    ui.label(RichText::new(crate::i18n::tf("Dosyaların toplam boyutu: {}", &[&fsutil::format_size(total)])).weak());
                });
                return;
            }
            let (path, entry) = match sel.first() {
                Some(e) => (e.path.clone(), Some(e.clone())),
                None => (cur_path.clone(), None),
            };
            let ctx = ui.ctx().clone();
            let px = icon_px(&ctx, 200.0);
            let (is_dir, ext, plain) = entry.as_ref().map(|e| (e.is_dir, e.ext.clone(), e.plain_dir)).unwrap_or((true, String::new(), false));
            let thumb = entry.as_ref().is_some_and(|e| e.thumbnail);
            let key = if thumb { format!("t{px}:{}", path.display()) } else { icon_key(&path, is_dir, &ext, px, plain) };
            ui.vertical_centered(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width().min(260.0), 200.0), Sense::hover());
                if let Img::Ready(tex) = self.images.get(&key, &path, px, !thumb) {
                    let r = fit_rect(tex.size_vec2(), rect);
                    ui.painter().image(tex.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
                ui.add_space(6.0);
                ui.add(egui::Label::new(RichText::new(path_label(&path)).size(17.0).strong()).wrap());
                if entry.is_none() {
                    ui.label(RichText::new(crate::i18n::tf("{} öğe", &[&count])).weak());
                }
            });
            let Some(e) = entry else { return };
            ui.add_space(10.0);
            if !e.is_dir && ui.add_sized([ui.available_width(), 30.0], egui::Button::new(crate::i18n::t("Aç"))).clicked() {
                actions.push(Action::OpenEntry(e.path.clone(), false));
            }
            ui.add_space(8.0);
            ui.label(RichText::new(crate::i18n::t("Özellikler")).strong());
            ui.separator();
            let tn = type_name_cached(&mut self.type_names, &e);
            egui::Grid::new("info").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                let mut row = |k: &str, v: String| {
                    ui.label(RichText::new(k).weak());
                    ui.add(egui::Label::new(v).wrap());
                    ui.end_row();
                };
                row(crate::i18n::t("Tür"), tn);
                if !e.is_dir {
                    row(crate::i18n::t("Boyut"), crate::i18n::tf("{}  ({} bayt)", &[&fsutil::format_size(e.size), &e.size]));
                } else if let Some(s) = self.dir_sizes.lock().unwrap().get(&e.path) {
                    row(crate::i18n::t("Boyut"), fsutil::format_size(*s));
                }
                row(crate::i18n::t("Değiştirme"), fsutil::format_time(e.modified));
                if e.created.is_some() {
                    row(crate::i18n::t("Oluşturma"), fsutil::format_time(e.created));
                }
                row(crate::i18n::t("Konum"), e.path.parent().map(|p| p.display().to_string()).unwrap_or_default());
            });
            if thumb || (!e.is_dir && e.size == 0) {
                return;
            }
            // Metin ya da klasör önizlemesi (arka planda okunur)
            if self.preview.path.as_ref() != Some(&e.path) {
                self.preview.path = Some(e.path.clone());
                *self.preview.data.lock().unwrap() = None;
                let store = self.preview.data.clone();
                let p = e.path.clone();
                let show_hidden = self.show_hidden;
                let access = self.tabs[self.active].folder_access.clone();
                std::thread::spawn(move || {
                    let d = if !folder_lock::required(&p).is_ok_and(|locks| locks.iter().all(|lock| access.contains(lock))) {
                        PreviewData::Error(crate::i18n::t("Bu klasör şifreyle kilitli.").into())
                    } else if e.is_dir {
                        fsutil::read_folder_preview(&p, show_hidden, 200)
                    } else {
                        fsutil::read_preview(&p)
                    };
                    *store.lock().unwrap() = Some((p, d));
                    ctx.request_repaint();
                });
            }
            let data = self.preview.data.lock().unwrap();
            if let Some((p, PreviewData::Error(err))) = data.as_ref() {
                if p == &e.path {
                    ui.add_space(10.0);
                    ui.label(RichText::new(crate::i18n::tf("Önizleme yapılamadı: {}", &[&err])).weak());
                }
            }
            if let Some((p, PreviewData::Text(s))) = data.as_ref() {
                if p == &e.path {
                    ui.add_space(10.0);
                    ui.label(RichText::new(crate::i18n::t("Önizleme")).strong());
                    ui.separator();
                    egui::Frame::new().fill(ui.visuals().extreme_bg_color).corner_radius(6.0).inner_margin(8).show(ui, |ui| {
                        egui::ScrollArea::both().max_height(420.0).auto_shrink([false, true]).show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(s.as_str()).monospace()).extend());
                        });
                    });
                }
            }
            if let Some((p, PreviewData::Folder(items, total))) = data.as_ref() {
                if p == &e.path {
                    ui.add_space(10.0);
                    ui.label(RichText::new(crate::i18n::t("İçindekiler")).strong());
                    ui.separator();
                    if items.is_empty() {
                        ui.label(RichText::new(crate::i18n::t("Bu klasör boş.")).weak());
                    }
                    for it in items {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), Sense::hover());
                        let icon = Rect::from_center_size(Pos2::new(rect.left() + 10.0, rect.center().y), egui::vec2(16.0, 16.0));
                        draw_icon(ui.painter(), &mut self.images, &it.path, it.is_dir, &it.ext, icon);
                        let font = egui::FontId::proportional(14.0);
                        let galley = ui.painter().layout_no_wrap(it.name.clone(), font, ui.visuals().text_color());
                        ui.painter().with_clip_rect(rect).galley(Pos2::new(rect.left() + 26.0, rect.center().y - galley.size().y / 2.0), galley, ui.visuals().text_color());
                    }
                    if *total > items.len() {
                        ui.label(RichText::new(crate::i18n::tf("… ve {} öğe daha", &[&(total - items.len())])).weak());
                    }
                }
            }
        });
    }
}
