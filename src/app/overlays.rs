//! İlerleme kartları, bildirimler ve sürükleme etiketi

use super::*;

impl App {
    /// Sağ altta ilerleme kartları ve bildirimler
    pub(super) fn overlays(&mut self, ctx: &egui::Context) {
        self.toasts.retain(|(_, t, _)| t.elapsed() < Duration::from_secs(4));
        if !self.toasts.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        if self.jobs.is_empty() && self.toasts.is_empty() {
            return;
        }
        let accent = self.accent;
        egui::Area::new(egui::Id::new("overlays")).anchor(Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -40.0)).order(egui::Order::Foreground).show(ctx, |ui| {
            ui.set_max_width(380.0);
            for job in &self.jobs {
                egui::Frame::popup(ui.style()).inner_margin(12).show(ui, |ui| {
                    ui.set_width(360.0);
                    let total = job.total.load(Relaxed);
                    let done = job.done.load(Relaxed);
                    let frac = if total > 0 { (done as f32 / total as f32).min(1.0) } else { 0.0 };
                    let syncing = job.syncing.load(Relaxed);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&job.label).strong());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            // Diske yazma yarıda kesilemez; iptal edilmiş gibi görünmesin
                            if !syncing && ui.add(egui::Button::new(icon_rt("✕")).frame(false)).on_hover_text(crate::i18n::t("İptal")).clicked() {
                                job.cancel.store(true, Relaxed);
                            }
                        });
                    });
                    let cur = job.current.lock().unwrap().clone();
                    if syncing {
                        ui.add(egui::Label::new(RichText::new(crate::i18n::t("Diske yazılıyor, bitene kadar sürücüyü çıkarmayın")).small().weak()).wrap());
                    } else if !cur.is_empty() {
                        ui.add(egui::Label::new(RichText::new(cur).small().weak()).truncate());
                    }
                    ui.add(egui::ProgressBar::new(frac).desired_height(6.0).fill(accent).corner_radius(3.0));
                    if job.kind == JobKind::Transfer && total > 0 && !syncing {
                        let el = job.started.elapsed().as_secs_f64().max(0.001);
                        let speed = done as f64 / el;
                        let left = if speed > 0.0 { (total - done.min(total)) as f64 / speed } else { 0.0 };
                        ui.label(RichText::new(crate::i18n::tf("%{}  ·  {}/sn  ·  yaklaşık {} kaldı", &[&format!("{:.0}", frac * 100.0), &crate::format::size(speed as u64), &crate::format::duration(left)])).small().weak());
                    }
                });
                ui.add_space(6.0);
            }
            for (msg, _, err) in &self.toasts {
                egui::Frame::popup(ui.style()).inner_margin(10).show(ui, |ui| {
                    ui.set_max_width(360.0);
                    let (icon, c) = if *err { ("⚠", Color32::from_rgb(209, 52, 56)) } else { ("✔", accent) };
                    ui.horizontal(|ui| {
                        ui.label(icon_rt(icon).color(c));
                        ui.add(egui::Label::new(msg).wrap());
                    });
                });
                ui.add_space(6.0);
            }
        });
    }

    pub(super) fn drag_overlay(&mut self, ctx: &egui::Context) {
        // Uygulama içi sürükleme etiketi
        if let Some(p) = DragAndDrop::payload::<DragPaths>(ctx) {
            if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
                let (ctrl, shift) = ctx.input(|i| (i.modifiers.ctrl, i.modifiers.shift));
                let hint = if ctrl { "Kopyala" } else if shift { crate::i18n::t("Taşı") } else { crate::i18n::t("Taşı / kopyala (Ctrl: kopyala, Shift: taşı)") };
                egui::Area::new(egui::Id::new("drag_label")).fixed_pos(pos + egui::vec2(18.0, 18.0)).order(egui::Order::Tooltip).interactable(false).show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        let name = if p.0.len() == 1 { p.0[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { crate::i18n::tf("{} öğe", &[&p.0.len()]) };
                        ui.label(RichText::new(name).strong());
                        ui.label(RichText::new(hint).small().weak());
                    });
                });
            }
        }
        // Dışarıdan dosya sürükleniyor
        let hovering_files = ctx.input(|i| !i.raw.hovered_files.is_empty());
        let t = &self.tabs[self.active];
        if hovering_files && !t.is_home() && t.search.is_none() {
            let rect = ctx.screen_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("os_drop")));
            painter.rect(rect.shrink(6.0), 10.0, self.accent.gamma_multiply(0.08), Stroke::new(2.0_f32, self.accent), egui::StrokeKind::Inside);
            painter.text(rect.center(), Align2::CENTER_CENTER, crate::i18n::tf("\"{}\" klasörüne kopyalamak için bırakın", &[&path_label(&t.path)]), egui::FontId::proportional(20.0), self.accent);
        }
    }
}
