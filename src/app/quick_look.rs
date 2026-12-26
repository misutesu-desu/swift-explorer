//! Boşluk tuşuyla açılan büyük önizleme

use super::*;

/// Basılı tutulan Boşluk pencereyi açıp kapatmasın diye tuş tekrarı yutulur ama sayılmaz
fn space_pressed(i: &mut egui::InputState) -> bool {
    let mut hit = false;
    i.events.retain(|ev| match ev {
        egui::Event::Key { key: Key::Space, pressed: true, repeat, modifiers, .. } if modifiers.is_none() => {
            hit |= !repeat;
            false
        }
        _ => true,
    });
    hit
}

/// Kabuktan istenecek görüntünün kenarı; bölme boyutu değiştikçe yeniden üretilmesin diye basamaklı
fn image_px(side: f32) -> i32 {
    ((side / 512.0).ceil() as i32 * 512).clamp(512, 2048)
}

/// Resim alana sığdırılır ama kendi boyundan fazla büyütülmez
fn image_rect(natural: Vec2, area: Rect) -> Rect {
    if natural.x <= area.width() && natural.y <= area.height() {
        Rect::from_center_size(area.center(), natural)
    } else {
        fit_rect(natural, area)
    }
}

fn notice(ui: &mut egui::Ui, text: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.4);
        ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
    });
}

fn loading(ui: &mut egui::Ui, since: Instant) {
    if waited_long(ui.ctx(), since) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.4);
            ui.spinner();
            ui.label(RichText::new(crate::i18n::t("Yükleniyor…")).weak());
        });
    }
}

impl App {
    /// Çoklu seçimde imlecin olduğu öğe, imleç seçimin dışındaysa seçimin ilki
    fn quick_look_entry(&self) -> Option<&Entry> {
        let t = &self.tabs[self.active];
        let first = t.first_selected()?;
        let cursor = t.cursor.filter(|c| t.selection.contains(c) && t.view.contains(c));
        Some(cursor.map_or(first, |c| &t.entries[c]))
    }

    /// Listede basılan Boşluk ve Esc. `searching`: yazarak arama sürüyor, Boşluk aranan adın parçası.
    pub(super) fn quick_look_keys(&mut self, ctx: &egui::Context, searching: bool) {
        // Tab ile bir düğmeye gelindiyse Boşluk o düğmenindir
        let free = ctx.memory(|m| m.focused().is_none()) && !ctx.input(|i| i.pointer.any_down());
        if free && !searching && ctx.input_mut(space_pressed) {
            self.quick_look = !self.quick_look && self.quick_look_entry().is_some();
        }
        if self.quick_look && ctx.input_mut(|i| shortcut(i, Modifiers::NONE, Key::Escape)) {
            self.quick_look = false;
        }
    }

    /// Klavye başka bir yere geçtiyse önizleme kapanır, yoksa arkasındaki kutuyu örter
    pub(super) fn close_covered_quick_look(&mut self) {
        if !matches!(self.dialog, Dialog::None) || self.renaming.is_some() || self.address_focus || self.focus_search {
            self.quick_look = false;
        }
    }

    pub(super) fn show_quick_look(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        if !self.quick_look {
            return;
        }
        let Some(e) = self.quick_look_entry().cloned() else {
            self.quick_look = false;
            return;
        };
        self.load_preview(&e);
        let screen = ctx.screen_rect().size();
        let size = egui::vec2((screen.x - 80.0).min(1100.0), (screen.y - 80.0).min(820.0));
        let kind = type_name_cached(&mut self.type_names, &e);
        let resp = egui::Modal::new(egui::Id::new("quick_look")).show(ctx, |ui| {
            ui.set_width(size.x);
            let top = ui.cursor().top();
            let mut close = false;
            ui.allocate_ui_with_layout(egui::vec2(size.x, 30.0), Layout::right_to_left(Align::Center), |ui| {
                close = flat_icon(ui, g::CLOSE, crate::i18n::t("Kapat"), Vec2::splat(28.0), 10.0, true).on_hover_text(crate::i18n::t("Kapat")).clicked();
                if ui.button(crate::i18n::t("Aç")).clicked() {
                    actions.push(Action::OpenEntry(e.path.clone(), e.is_dir));
                    close = true;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(path_label(&e.path)).size(17.0).strong()).truncate());
                });
            });
            let size_text = if e.is_dir { self.dir_sizes.lock().unwrap().get(&e.path).copied() } else { Some(e.size) }.map(crate::format::size);
            let about: Vec<String> = [Some(kind), size_text, e.modified.map(|m| crate::format::time(Some(m)))].into_iter().flatten().collect();
            ui.add(egui::Label::new(RichText::new(about.join("  ·  ")).weak()).truncate());
            ui.add_space(8.0);
            let (body, _) = ui.allocate_exact_size(egui::vec2(size.x, size.y - (ui.cursor().top() - top)), Sense::hover());
            // Kaydırma konumu öğeye bağlı, sıradaki dosya baştan görünsün
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt(&e.path));
            ui.set_clip_rect(body.intersect(ui.clip_rect()));
            self.quick_look_body(&mut ui, &e, body);
            close
        });
        if resp.inner || resp.should_close() {
            self.quick_look = false;
        }
    }

    fn quick_look_body(&mut self, ui: &mut egui::Ui, e: &Entry, body: Rect) {
        let since = self.preview.since().unwrap_or_else(Instant::now);
        match self.preview.data() {
            None => loading(ui, since),
            Some(PreviewData::Error(err)) => notice(ui, &crate::i18n::tf("Önizleme yapılamadı: {}", &[&err])),
            Some(PreviewData::Text(s)) if s.is_empty() => notice(ui, crate::i18n::t("Bu dosya boş.")),
            Some(PreviewData::Text(s)) => text_preview(ui, s, body.height() - 16.0),
            Some(PreviewData::Folder(items, total)) => {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| folder_preview(ui, &mut self.images, items, *total));
            }
            Some(PreviewData::Binary) if e.thumbnail => {
                let ppp = ui.ctx().pixels_per_point();
                let px = image_px(body.size().max_elem() * ppp);
                match self.images.get(&format!("t{px}:{}", e.path.display()), &e.path, px, Some((e.modified, e.size))) {
                    Img::Ready(tex) => {
                        let r = image_rect(tex.size_vec2() / ppp, body);
                        ui.painter().image(tex.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                    }
                    Img::Pending(since) => loading(ui, since),
                    Img::Failed => notice(ui, crate::i18n::t("Bu dosyanın önizlemesi yok.")),
                }
            }
            Some(PreviewData::Binary) => {
                ui.vertical_centered(|ui| {
                    ui.add_space(body.height() * 0.3);
                    paint_icon(ui, &mut self.images, &e.path, false, &e.ext, e.plain_dir, 96.0, "");
                    ui.add_space(12.0);
                    ui.label(RichText::new(crate::i18n::t("Bu dosyanın önizlemesi yok.")).weak());
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_space_counts_once() {
        let press = |repeat, modifiers| egui::Event::Key { key: Key::Space, physical_key: None, pressed: true, repeat, modifiers };
        let mut i = egui::InputState::default();
        i.events = vec![press(false, Modifiers::NONE), press(true, Modifiers::NONE)];
        assert!(space_pressed(&mut i));
        i.events = vec![press(true, Modifiers::NONE), press(false, Modifiers::CTRL)];
        assert!(!space_pressed(&mut i));
        // Ctrl+Boşluk seçim içindir, olduğu gibi kalır
        assert_eq!(i.events.len(), 1);
    }

    #[test]
    fn images_shrink_to_fit_but_never_grow() {
        let area = Rect::from_min_size(Pos2::ZERO, egui::vec2(1000.0, 600.0));
        assert_eq!(image_rect(egui::vec2(16.0, 16.0), area).size(), egui::vec2(16.0, 16.0));
        assert_eq!(image_rect(egui::vec2(2000.0, 600.0), area).size(), egui::vec2(1000.0, 300.0));
        assert_eq!((image_px(100.0), image_px(1100.0), image_px(9000.0)), (512, 1536, 2048));
    }
}
