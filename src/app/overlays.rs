//! İlerleme kartları, bildirimler ve sürükleme etiketi

use super::*;

const MAX_TOASTS: usize = 4;
/// Daha kısa süren iş kart göstermez, yoksa her yapıştırmada bir kart yanıp söner
const CARD_DELAY: Duration = Duration::from_millis(300);

pub(super) struct Toast {
    text: String,
    error: bool,
    /// Kalan süre; hata bildirimi kullanıcı kapatana dek durur
    left: Option<Duration>,
    counted: Instant,
    /// Bildirimin silmesi: geri al yığınındaki yeri ve silinenler
    undo: Option<(usize, Vec<PathBuf>)>,
}

impl Toast {
    pub(super) fn new(text: String, error: bool) -> Self {
        Toast { text, error, left: (!error).then_some(Duration::from_secs(4)), counted: Instant::now(), undo: None }
    }

    /// Geçen süreyi düşer, `paused` ise düşmeden atlar. Süre dolduysa false döner.
    fn tick(&mut self, now: Instant, paused: bool) -> bool {
        let passed = now.duration_since(std::mem::replace(&mut self.counted, now));
        match &mut self.left {
            Some(left) if !paused => {
                *left = left.saturating_sub(passed);
                !left.is_zero()
            }
            _ => true,
        }
    }

    /// Ctrl+Z şu an tam bu bildirimin silmesini mi geri alır
    fn undoes_top(&self, stack: &[UndoOp]) -> bool {
        self.undo.as_ref().is_some_and(|(depth, paths)| stack.len() == *depth && matches!(stack.last(), Some(UndoOp::Trashed(top)) if top == paths))
    }
}

/// Bırakılınca ne olacağı, `Action::DropPaths` ile aynı kural: taşımaysa true, hiçbir şey olmayacaksa ya da
/// sürücüler henüz bilinmiyorsa `None`
fn drop_moves(paths: &[PathBuf], target: &Path, ctrl: bool, shift: bool, same_volume: impl FnOnce(&Path) -> Option<bool>) -> Option<bool> {
    let first = paths.iter().find(|p| p.parent() != Some(target) && !target.starts_with(p))?;
    if target.as_os_str().is_empty() {
        None
    } else if ctrl || shift {
        Some(!ctrl)
    } else {
        same_volume(first)
    }
}

/// Görev çubuğunda tek çubukla gösterilen işler. Biten iş listede kalır ki öteki sürerken yüzde
/// geri düşmesin; hepsi bitince liste boşalır.
#[derive(Default)]
pub(super) struct TaskbarJobs {
    batch: Vec<Arc<Job>>,
    shown: Option<(u32, bool)>,
}

impl TaskbarJobs {
    /// Süren işlere göre yüzde ve hata durumu, son gösterilenden farklıysa
    fn update(&mut self, running: &[Arc<Job>]) -> Option<Option<(u32, bool)>> {
        if running.is_empty() {
            self.batch.clear();
        }
        for job in running {
            if !self.batch.iter().any(|b| Arc::ptr_eq(b, job)) {
                self.batch.push(job.clone());
            }
        }
        let now = (!self.batch.is_empty()).then(|| {
            let sum: f64 = self.batch.iter().map(|j| {
                let (done, total) = (j.done.load(Relaxed), j.total.load(Relaxed));
                if j.finished.load(Relaxed) { 1.0 } else if total > 0 { (done as f64 / total as f64).min(1.0) } else { 0.0 }
            }).sum();
            let failed = self.batch.iter().any(|j| !j.errors.lock().unwrap().is_empty());
            ((sum / self.batch.len() as f64 * 100.0) as u32, failed)
        });
        (std::mem::replace(&mut self.shown, now) != now).then_some(now)
    }
}

impl App {
    pub(super) fn push_toast(&mut self, toast: Toast) {
        self.toasts.push(toast);
        let extra = self.toasts.len().saturating_sub(MAX_TOASTS);
        self.toasts.drain(..extra);
    }

    /// `undoable`: bu silme geri al yığınının tepesine yazıldı
    pub(super) fn trashed_toast(&mut self, count: usize, undoable: bool) {
        let mut toast = Toast::new(crate::i18n::tf("{} öğe geri dönüşüm kutusuna taşındı", &[&count]), false);
        if let (true, Some(UndoOp::Trashed(paths))) = (undoable, self.undo.ops().last()) {
            toast.undo = Some((self.undo.ops().len(), paths.clone()));
            // Düğmeye yetişilebilsin
            toast.left = Some(Duration::from_secs(8));
        }
        self.push_toast(toast);
    }

    /// Sağ altta ilerleme kartları ve bildirimler
    pub(super) fn overlays(&mut self, ctx: &egui::Context) {
        // Kartlar alta dayalı: biri kapanınca ötekiler kayar, bu yüzden biri üzerindeyken hepsi bekler
        let hover_id = egui::Id::new("toast_hover");
        let paused = ctx.data_mut(|d| d.remove_temp::<bool>(hover_id)).is_some();
        let now = Instant::now();
        self.toasts.retain_mut(|t| t.tick(now, paused));
        if self.toasts.iter().any(|t| t.left.is_some()) {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        let jobs: Vec<Arc<Job>> = self.jobs.iter().filter(|j| j.started.elapsed() >= CARD_DELAY).cloned().collect();
        if let Some(hwnd) = self.hwnd {
            if let Some(progress) = self.taskbar.update(&jobs) {
                win::taskbar_progress(hwnd, progress);
            }
        }
        if jobs.is_empty() && self.toasts.is_empty() {
            return;
        }
        let accent = self.accent;
        let (mut closed, mut undo) = (None, false);
        egui::Area::new(egui::Id::new("overlays")).anchor(Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -40.0)).order(egui::Order::Foreground).show(ctx, |ui| {
            ui.set_max_width(380.0);
            for job in &jobs {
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
            for (i, toast) in self.toasts.iter().enumerate() {
                let card = egui::Frame::popup(ui.style()).inner_margin(10).show(ui, |ui| {
                    ui.set_max_width(360.0);
                    let (icon, c) = if toast.error { ("⚠", Color32::from_rgb(209, 52, 56)) } else { ("✔", accent) };
                    ui.horizontal(|ui| {
                        ui.label(icon_rt(icon).color(c));
                        // Metin sarılırken sağdaki düğmelere yer kalsın
                        let (name, keys) = crate::palette::split_shortcut(crate::i18n::t("Geri al                   Ctrl+Z"));
                        let can_undo = toast.undoes_top(self.undo.ops());
                        let gap = ui.spacing().item_spacing.x;
                        let mut text_w = ui.available_width() - 22.0 - gap;
                        if can_undo {
                            let galley = egui::WidgetText::from(name).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button);
                            text_w -= galley.size().x + ui.spacing().button_padding.x * 2.0 + gap;
                        }
                        ui.scope(|ui| {
                            ui.set_max_width(text_w);
                            ui.add(egui::Label::new(&toast.text).wrap());
                        });
                        if can_undo && ui.button(name).on_hover_text(keys).clicked() {
                            (closed, undo) = (Some(i), true);
                        }
                        if flat_icon(ui, g::CLOSE, crate::i18n::t("Kapat"), Vec2::splat(22.0), 9.0, true).on_hover_text(crate::i18n::t("Kapat")).clicked() {
                            closed = Some(i);
                        }
                    });
                });
                if card.response.contains_pointer() {
                    ui.data_mut(|d| d.insert_temp(hover_id, true));
                }
                ui.add_space(6.0);
            }
        });
        if let Some(i) = closed {
            self.toasts.remove(i);
        }
        if undo {
            self.apply(Action::Undo);
        }
    }

    /// Linux'ta sürücüyü öğrenmek diske bakar; yanıt arka planda bulunup sonraki karelere kalır
    fn drag_same_volume(&self, src: &Path, target: &Path) -> Option<bool> {
        if cfg!(windows) {
            return Some(same_volume(src, target));
        }
        let mut known = self.drag_volume.lock().unwrap();
        if known.0 != src || known.1 != target {
            *known = (src.to_path_buf(), target.to_path_buf(), None);
            let (store, ctx) = (self.drag_volume.clone(), self.ctx.clone());
            let (src, target) = (src.to_path_buf(), target.to_path_buf());
            std::thread::spawn(move || {
                let same = same_volume(&src, &target);
                let mut known = store.lock().unwrap();
                if known.0 == src && known.1 == target {
                    known.2 = Some(same);
                    ctx.request_repaint();
                }
            });
        }
        known.2
    }

    pub(super) fn drag_overlay(&mut self, ctx: &egui::Context) {
        let target = ctx.data_mut(|d| d.remove_temp::<PathBuf>(egui::Id::new(DROP_TARGET)));
        // Uygulama içi sürükleme etiketi
        if let Some(p) = DragAndDrop::payload::<DragPaths>(ctx) {
            if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
                let (ctrl, shift) = ctx.input(|i| (i.modifiers.ctrl, i.modifiers.shift));
                let hint = match target {
                    Some(target) => drop_moves(&p.0, &target, ctrl, shift, |src| self.drag_same_volume(src, &target)).map(|cut| if cut { "Taşı" } else { "Kopyala" }),
                    None => Some("Taşı / kopyala (Ctrl: kopyala, Shift: taşı)"),
                };
                egui::Area::new(egui::Id::new("drag_label")).fixed_pos(pos + egui::vec2(18.0, 18.0)).order(egui::Order::Tooltip).interactable(false).show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        let name = if p.0.len() == 1 { p.0[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { crate::i18n::tf("{} öğe", &[&p.0.len()]) };
                        ui.label(RichText::new(name).strong());
                        if let Some(hint) = hint {
                            ui.label(RichText::new(crate::i18n::t(hint)).small().weak());
                        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_time_stops_while_hovered_and_errors_stay() {
        let mut info = Toast::new("x".into(), false);
        let t0 = info.counted;
        let at = |s| t0 + Duration::from_secs(s);
        assert!(info.tick(at(3), false));
        assert!(info.tick(at(60), true));
        assert!(info.tick(at(60), false));
        assert!(!info.tick(at(62), false));

        let mut error = Toast::new("x".into(), true);
        assert!(error.tick(at(100_000), false));
    }

    #[test]
    fn taskbar_shows_all_jobs_until_the_last_one_ends() {
        let job = || Job::new("x".into(), JobKind::Size);
        let (a, b) = (job(), job());
        a.total.store(10, Relaxed);
        a.done.store(5, Relaxed);
        let mut bar = TaskbarJobs::default();
        assert_eq!(bar.update(&[]), None);
        assert_eq!(bar.update(&[a.clone()]), Some(Some((50, false))));
        assert_eq!(bar.update(&[a.clone()]), None);
        assert_eq!(bar.update(&[a.clone(), b.clone()]), Some(Some((25, false))));
        a.errors.lock().unwrap().push("x".into());
        a.finish();
        assert_eq!(bar.update(&[b.clone()]), Some(Some((50, true))));
        b.finish();
        assert_eq!(bar.update(&[]), Some(None));
        assert_eq!(bar.update(&[job()]), Some(Some((0, false))));
    }

    #[test]
    fn drag_label_tells_what_a_drop_does() {
        let root = std::env::temp_dir();
        let (dir, other) = (root.join("dir"), root.join("other"));
        let paths = [dir.join("a"), dir.join("sub")];
        let same = |_: &Path| Some(true);
        let differs = |_: &Path| Some(false);
        assert_eq!(drop_moves(&paths, &other, false, false, same), Some(true));
        assert_eq!(drop_moves(&paths, &other, false, false, differs), Some(false));
        assert_eq!(drop_moves(&paths, &other, true, false, same), Some(false));
        assert_eq!(drop_moves(&paths, &other, false, true, differs), Some(true));
        assert_eq!(drop_moves(&paths, &other, false, false, |_| None), None);
        // Zaten orada, kendi üstüne ve kendi içine
        assert_eq!(drop_moves(&paths, &dir, false, false, same), None);
        assert_eq!(drop_moves(&paths[1..], &paths[1], true, false, same), None);
        assert_eq!(drop_moves(&paths[1..], &paths[1].join("in"), false, true, same), None);
        assert_eq!(drop_moves(&paths, Path::new(""), true, false, same), None);
    }

    #[test]
    fn undo_button_only_for_the_last_deletion() {
        let paths = vec![PathBuf::from("a")];
        let mut toast = Toast::new("x".into(), false);
        let mut stack = vec![UndoOp::Trashed(paths.clone())];
        assert!(!toast.undoes_top(&stack));
        toast.undo = Some((1, paths.clone()));
        assert!(toast.undoes_top(&stack));
        // Aynı adla yeniden oluşturulup silinen dosyanın bildirimi ayrı
        stack.push(UndoOp::Trashed(paths));
        assert!(!toast.undoes_top(&stack));
        stack.pop();
        assert!(toast.undoes_top(&stack));
        stack[0] = UndoOp::Created(PathBuf::from("a"));
        assert!(!toast.undoes_top(&stack));
    }
}
