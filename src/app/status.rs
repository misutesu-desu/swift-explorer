//! Durum çubuğu

use super::*;

fn spawn_git_branch(dir: PathBuf, ctx: egui::Context) -> std::sync::mpsc::Receiver<Option<String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(fsutil::git_branch(&dir));
        ctx.request_repaint();
    });
    rx
}

impl App {
    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let p = pal_of(ui);
        ui.horizontal(|ui| {
            ui.set_min_height(23.0);
            ui.spacing_mut().item_spacing.x = 8.0;
            let bar = |ui: &mut egui::Ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(1.0, 14.0), Sense::hover());
                ui.painter().vline(r.center().x, r.y_range(), Stroke::new(1.0_f32, p.text));
            };
            let t = &self.tabs[self.active];
            let repo = if t.lists_files() && t.search.is_none() && !t.is_lazy() { t.path.as_path() } else { Path::new("") };
            if self.git_branch.0 != repo {
                self.git_branch = (repo.to_path_buf(), None);
                self.git_rx = (!repo.as_os_str().is_empty()).then(|| spawn_git_branch(repo.to_path_buf(), self.ctx.clone()));
            }
            if let Some(Ok(branch)) = self.git_rx.as_ref().map(|rx| rx.try_recv()) {
                self.git_branch.1 = branch;
                self.git_rx = None;
            }
            let count = if t.lists_files() { t.view.len() } else if t.is_pc() { self.drives.lock().unwrap().len() } else { 0 };
            if t.lists_files() || t.is_pc() {
                ui.label(crate::i18n::tf("{} öğe", &[&crate::format::count(count)]));
                bar(ui);
            }
            if t.lists_files() {
                let sel = t.selection_totals();
                if !t.filter.is_empty() && t.search.is_none() {
                    ui.label(RichText::new(crate::i18n::tf("(filtre: {} / {})", &[&crate::format::count(t.view.len()), &crate::format::count(t.entries.len())])).color(p.weak));
                }
                if sel.count > 0 {
                    let s = if sel.size > 0 { crate::i18n::tf("{} öğe seçildi  {}", &[&crate::format::count(sel.count), &crate::format::size(sel.size)]) } else { crate::i18n::tf("{} öğe seçildi", &[&crate::format::count(sel.count)]) };
                    ui.label(s);
                    bar(ui);
                }
                if let Some(srch) = &t.search {
                    let scanned = crate::format::count(srch.handle.scanned.load(Relaxed) as usize);
                    if srch.done {
                        ui.label(RichText::new(crate::i18n::tf("Arama tamamlandı · {} klasör · {} sn", &[&scanned, &format!("{:.2}", srch.elapsed.as_secs_f32())])).color(p.weak));
                    } else {
                        ui.spinner();
                        ui.label(RichText::new(crate::i18n::tf("Aranıyor… {} klasör tarandı", &[&scanned])).color(p.weak));
                    }
                }
            }
            if t.waits_visibly() {
                ui.spinner();
                ui.label(RichText::new(crate::i18n::t("Yükleniyor…")).color(p.weak));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.add_space(4.0);
                let view = self.look().view;
                let grid = view > 0;
                let toggle = |ui: &mut egui::Ui, glyph: &str, on: bool| {
                    let (rect, r) = ui.allocate_exact_size(egui::vec2(26.0, 20.0), Sense::click());
                    if on {
                        ui.painter().rect(rect, 3.0, p.nav_sel, Stroke::new(1.0_f32, p.line), egui::StrokeKind::Inside);
                    } else if r.hovered() {
                        ui.painter().rect_filled(rect, 3.0, p.hover);
                    }
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, fluent_font(14.0), p.text);
                    r
                };
                if toggle(ui, g::ICONS_VIEW, grid).on_hover_text(crate::i18n::t("Büyük simgeler (Ctrl+Shift+2)")).clicked() {
                    actions.push(Action::SetView(if grid { view } else { 3 }));
                }
                if toggle(ui, g::LIST, !grid).on_hover_text(crate::i18n::t("Ayrıntılar (Ctrl+Shift+6)")).clicked() {
                    actions.push(Action::SetView(0));
                }
                if let Some(b) = &self.git_branch.1 {
                    ui.add_space(8.0);
                    ui.label(RichText::new(format!("git: {b}")).color(p.weak)).on_hover_text(crate::i18n::t("Bu klasörün bulunduğu git deposunun etkin dalı"));
                }
            });
        });
    }
}
