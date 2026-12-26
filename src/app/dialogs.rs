//! Pencereler

use super::*;
use crate::fsutil::{Clash, Decisions, Side};

/// Hedefte aynı adlı öğeler bulunan bir aktarım
pub(super) struct ConflictDialog {
    files: Vec<PathBuf>,
    dest: PathBuf,
    cut: bool,
    items: Vec<Clash>,
    /// `items` ile aynı sırada
    choices: Vec<Conflict>,
}

impl ConflictDialog {
    pub(super) fn new(files: Vec<PathBuf>, dest: PathBuf, cut: bool, items: Vec<Clash>) -> Self {
        // Seçim yapmadan devam eden kimse dosya kaybetmesin
        let choices = vec![Conflict::KeepBoth; items.len()];
        Self { files, dest, cut, items, choices }
    }

    fn row(&mut self, ui: &mut egui::Ui, i: usize) {
        let (clash, choice) = (&self.items[i], &mut self.choices[i]);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.selectable_value(choice, Conflict::KeepBoth, crate::i18n::t("İkisini de sakla"));
            ui.selectable_value(choice, Conflict::Skip, crate::i18n::t("Hedefi tut"));
            ui.add_enabled_ui(clash.replaceable, |ui| ui.selectable_value(choice, Conflict::Replace, crate::i18n::t("Kaynağı al")))
                .response
                .on_disabled_hover_text(crate::i18n::t("Biri dosya, öbürü klasör olduğu için üzerine yazılamaz"));
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let inner = clash.dst.strip_prefix(&self.dest).ok().filter(|p| !p.as_os_str().is_empty());
                let name = inner.map_or_else(|| path_label(&clash.dst), |p| p.display().to_string());
                ui.add(egui::Label::new(RichText::new(name).strong()).truncate()).on_hover_text(clash.dst.display().to_string());
                let Some((from, to)) = &clash.sides else {
                    ui.add(egui::Label::new(RichText::new(crate::i18n::t("Şifreyle korunduğu için ayrıntılar gösterilmiyor")).small().weak()).truncate());
                    return;
                };
                let mut line = |key: &str, side: &Side, newer: bool| {
                    let size = side.size.map_or_else(|| crate::i18n::t("Dosya klasörü").to_string(), crate::format::size);
                    let text = RichText::new(crate::i18n::tf(key, &[&size, &crate::format::time(side.modified)])).small();
                    ui.add(egui::Label::new(if newer { text } else { text.weak() }).truncate());
                };
                line("Kaynak: {}  ·  {}", from, from.modified > to.modified);
                line("Hedef: {}  ·  {}", to, to.modified > from.modified);
            });
        });
    }
}

const CONFLICT_ROW: f32 = 54.0;

impl App {
    fn conflict_dialog(&mut self, ctx: &egui::Context, c: &mut ConflictDialog) -> bool {
        let screen = ctx.screen_rect().size();
        let mut go = false;
        let resp = egui::Modal::new(egui::Id::new("conflict")).show(ctx, |ui| {
            ui.set_width((screen.x - 60.0).min(720.0));
            ui.heading(crate::i18n::t("Dosyaları değiştir veya atla"));
            ui.add_space(4.0);
            ui.label(crate::i18n::tf("Hedef \"{}\" klasöründe aynı adlı {} öğe var:", &[&path_label(&c.dest), &c.items.len()]));
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(crate::i18n::t("Hepsi için"));
                for (choice, name, hint) in [
                    (Conflict::Replace, "Kaynağı al", "Klasörler birleştirilir, aynı adlı dosyaların üzerine yazılır"),
                    (Conflict::Skip, "Hedefi tut", "Aynı adlı öğeler kopyalanmaz"),
                    (Conflict::KeepBoth, "İkisini de sakla", "Yeni öğeler \"- Kopya\" ekiyle adlandırılır"),
                ] {
                    if ui.button(crate::i18n::t(name)).on_hover_text(crate::i18n::t(hint)).clicked() {
                        c.choices = c.items.iter().map(|i| i.all(choice)).collect();
                    }
                }
                if ui.button(crate::i18n::t("Yeniyi tut")).on_hover_text(crate::i18n::t("Değiştirme tarihi daha yeni olan kalır")).clicked() {
                    c.choices = c.items.iter().map(Clash::newer).collect();
                }
            });
            ui.add_space(8.0);
            egui::Frame::new().fill(ui.visuals().extreme_bg_color).corner_radius(6.0).inner_margin(8).show(ui, |ui| {
                let height = (screen.y - 280.0).clamp(CONFLICT_ROW, 6.0 * CONFLICT_ROW);
                egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show_rows(ui, CONFLICT_ROW, c.items.len(), |ui, rows| {
                    for i in rows {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), CONFLICT_ROW), Sense::hover());
                        c.row(&mut ui.new_child(egui::UiBuilder::new().id_salt(i).max_rect(rect)), i);
                    }
                });
            });
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let ok = ui.add(egui::Button::new(RichText::new(crate::i18n::t("Devam")).color(Color32::WHITE)).fill(self.accent).min_size(egui::vec2(110.0, 30.0)));
                // Odaktaki düğme Enter'ı kendisi kullanır
                go = ok.clicked() || ui.memory(|m| m.focused().is_none()) && ui.input(|i| i.key_pressed(Key::Enter));
                ui.add(egui::Button::new(crate::i18n::t("İptal")).min_size(egui::vec2(90.0, 30.0))).clicked()
            })
            .inner
        });
        if go {
            let each = std::mem::take(&mut c.items).into_iter().map(|i| i.src).zip(c.choices.iter().copied()).collect();
            let decisions = Decisions { each, other: Conflict::KeepBoth };
            let job = fsutil::spawn_transfer(std::mem::take(&mut c.files), c.dest.clone(), c.cut, decisions, ctx.clone());
            self.push_job(job, true);
            return false;
        }
        !(resp.inner || resp.should_close())
    }

    pub(super) fn batch_rename(&mut self, ctx: &egui::Context, items: &[crate::rename::Item], rule: &mut crate::rename::Rule, names: &mut Option<Arc<OnceLock<crate::rename::Names>>>) -> bool {
        use crate::rename::{Case, Problem};
        let names = names.get_or_insert_with(|| {
            let names = Arc::new(OnceLock::new());
            let (out, ctx) = (names.clone(), ctx.clone());
            let paths: Vec<PathBuf> = items.iter().map(|it| it.path.clone()).collect();
            std::thread::spawn(move || {
                let _ = out.set(crate::rename::names_beside(&paths));
                ctx.request_repaint();
            });
            names
        });
        let plan = crate::rename::plan(rule, items, names.get().unwrap_or(&Default::default()));
        let changed = items.iter().zip(&plan).filter(|(it, (n, _))| path_label(&it.path) != *n).count();
        let problems = plan.iter().filter(|(_, p)| p.is_some()).count();
        let mut apply = false;
        let resp = egui::Modal::new(egui::Id::new("batch_rename")).show(ctx, |ui| {
            ui.set_width(640.0);
            ui.heading(crate::i18n::t("Toplu yeniden adlandır"));
            ui.label(RichText::new(crate::i18n::tf("{} öğe seçildi", &[&items.len()])).weak());
            ui.add_space(8.0);
            egui::Grid::new("rename_rule").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label(crate::i18n::t("Bul"));
                ui.add(egui::TextEdit::singleline(&mut rule.find).desired_width(f32::INFINITY));
                ui.end_row();
                ui.label(crate::i18n::t("Şununla değiştir"));
                ui.add(egui::TextEdit::singleline(&mut rule.replace).desired_width(f32::INFINITY));
                ui.end_row();
                ui.label(crate::i18n::t("Ad şablonu"));
                ui.add(egui::TextEdit::singleline(&mut rule.template).hint_text("{name} {n}").desired_width(f32::INFINITY));
                ui.end_row();
                ui.label("");
                ui.label(RichText::new(crate::i18n::t("{name}: eski ad · {n}: numara · {date}: değiştirme tarihi")).weak().small());
                ui.end_row();
                ui.label(crate::i18n::t("Numara"));
                ui.horizontal(|ui| {
                    ui.label(crate::i18n::t("başlangıç"));
                    ui.add(egui::DragValue::new(&mut rule.start).range(0..=999_999));
                    ui.add_space(12.0);
                    ui.label(crate::i18n::t("basamak"));
                    ui.add(egui::DragValue::new(&mut rule.digits).range(1..=8));
                });
                ui.end_row();
                ui.label(crate::i18n::t("Harfler"));
                ui.horizontal_wrapped(|ui| {
                    for (c, n) in [(Case::Keep, "Olduğu gibi"), (Case::Lower, "küçük harf"), (Case::Upper, "BÜYÜK HARF"), (Case::Title, "Baş Harfler Büyük")] {
                        ui.radio_value(&mut rule.case, c, crate::i18n::t(n));
                    }
                });
                ui.end_row();
            });
            ui.add_space(8.0);
            let err = if ui.visuals().dark_mode { Color32::from_rgb(255, 153, 164) } else { Color32::from_rgb(196, 43, 28) };
            egui::Frame::new().fill(ui.visuals().extreme_bg_color).corner_radius(6.0).inner_margin(8).show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
                    egui::Grid::new("rename_preview").num_columns(3).spacing([10.0, 4.0]).show(ui, |ui| {
                        for (it, (n, p)) in items.iter().zip(&plan) {
                            let old = path_label(&it.path);
                            ui.label(RichText::new(&old).weak());
                            ui.label(RichText::new("→").weak());
                            let why = match p {
                                Some(Problem::Invalid) => crate::i18n::t("geçersiz ad"),
                                Some(Problem::Duplicate) => crate::i18n::t("aynı ad iki kez"),
                                Some(Problem::Exists) => crate::i18n::t("bu adda bir öğe zaten var"),
                                None => "",
                            };
                            if p.is_some() {
                                ui.label(RichText::new(format!("{n}   ({why})")).color(err));
                            } else if old == *n {
                                ui.label(RichText::new(n).weak());
                            } else {
                                ui.label(n);
                            }
                            ui.end_row();
                        }
                    });
                });
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if problems > 0 {
                    ui.label(RichText::new(crate::i18n::tf("{} adda sorun var", &[&problems])).color(err));
                } else {
                    ui.label(RichText::new(crate::i18n::tf("{} öğenin adı değişecek", &[&changed])).weak());
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let ok = problems == 0 && changed > 0 && names.get().is_some();
                    let b = ui.add_enabled(ok, egui::Button::new(RichText::new(crate::i18n::t("Yeniden adlandır")).color(Color32::WHITE)).fill(self.accent).min_size(egui::vec2(140.0, 30.0)));
                    apply = b.clicked();
                    ui.button(crate::i18n::t("Vazgeç")).clicked()
                })
                .inner
            })
            .inner
        });
        if apply {
            let pairs: Vec<(PathBuf, PathBuf)> = items.iter().zip(plan).map(|(it, (n, _))| (it.path.clone(), it.path.with_file_name(n))).filter(|(a, b)| a != b).collect();
            self.background(
                move || rename_all(&pairs).map(|entries| (pairs, entries)),
                |app, r| match r {
                    Ok((pairs, entries)) => {
                        app.toast(crate::i18n::tf("{} öğe yeniden adlandırıldı", &[&pairs.len()]), false);
                        app.show_renamed(&pairs, entries, None);
                        app.undo.push(UndoOp::Renamed(pairs));
                    }
                    Err(e) => app.toast(crate::i18n::tf("Yeniden adlandırılamadı: {}", &[&e]), true),
                },
            );
            return false;
        }
        !(resp.inner || resp.should_close())
    }

    pub(super) fn dialogs(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let mut dialog = std::mem::replace(&mut self.dialog, Dialog::None);
        if let Dialog::FolderPassword(prompt) = dialog {
            self.folder_password_dialog(ctx, *prompt);
            return;
        }
        let mut keep = true;
        match &mut dialog {
            Dialog::None => keep = false,
            Dialog::FolderPassword(_) => unreachable!(),
            Dialog::ConfirmDelete { paths } => {
                let resp = egui::Modal::new(egui::Id::new("confirm")).show(ctx, |ui| {
                    ui.set_width(440.0);
                    ui.heading(crate::i18n::t("Kalıcı olarak silinsin mi?"));
                    ui.add_space(4.0);
                    let what = if paths.len() == 1 { format!("\"{}\"", path_label(&paths[0])) } else { crate::i18n::tf("Bu {} öğe", &[&paths.len()]) };
                    ui.label(crate::i18n::tf("{} geri dönüşüm kutusuna gitmeden silinecek. Bu işlem geri alınamaz.", &[&what]));
                    for p in paths.iter().take(5) {
                        ui.label(RichText::new(format!("•  {}", path_label(p))).weak());
                    }
                    if paths.len() > 5 {
                        ui.label(RichText::new(crate::i18n::tf("… ve {} öğe daha", &[&(paths.len() - 5)])).weak());
                    }
                    ui.add_space(10.0);
                    let mut done = false;
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(egui::Button::new(crate::i18n::t("Vazgeç")).min_size(egui::vec2(90.0, 30.0))).clicked() {
                            done = true;
                        }
                        let del = ui.add(egui::Button::new(RichText::new(crate::i18n::t("Kalıcı olarak sil")).color(Color32::WHITE)).fill(Color32::from_rgb(196, 43, 28)).min_size(egui::vec2(140.0, 30.0)));
                        if del.clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                            self.push_job(fsutil::spawn_delete(std::mem::take(paths), true, ctx.clone()), false);
                            done = true;
                        }
                    });
                    done
                });
                if resp.inner || resp.should_close() {
                    keep = false;
                }
            }
            Dialog::Conflict(c) => keep = self.conflict_dialog(ctx, c),
            #[cfg(not(windows))]
            Dialog::Properties(pr) => {
                let images = &mut self.images;
                let out = pr.show(ctx, &mut |ui, path, is_dir, ext, size| {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
                    draw_icon(ui.painter(), images, path, is_dir, ext, rect);
                });
                if out.close {
                    keep = false;
                }
                if let Some((from, to)) = out.renamed {
                    self.undo.push(UndoOp::Rename { from, to: to.clone() });
                    self.reload_active(Some(to));
                } else if out.refresh {
                    self.reload_active(None);
                }
                if let Some(e) = out.error {
                    self.toast(e, true);
                }
            }
            Dialog::Locked(d) => {
                if d.checked.elapsed() > Duration::from_secs(1) && !d.busy.swap(true, Relaxed) {
                    d.checked = Instant::now();
                    let paths: Vec<PathBuf> = d.items.iter().map(|(p, _)| p.clone()).collect();
                    let (fresh, busy, ctx) = (d.fresh.clone(), d.busy.clone(), ctx.clone());
                    std::thread::spawn(move || {
                        *fresh.lock().unwrap() = Some(win::lockers(&paths));
                        busy.store(false, Relaxed);
                        ctx.request_repaint();
                    });
                }
                ctx.request_repaint_after(Duration::from_secs(1));
                let mut retry = false;
                if let Some(l) = d.fresh.lock().unwrap().take() {
                    retry = l.is_empty();
                    d.lockers = l;
                }
                let resp = egui::Modal::new(egui::Id::new("locked")).show(ctx, |ui| {
                    ui.set_width(480.0);
                    ui.heading(crate::i18n::t("Dosya başka bir programda açık"));
                    ui.add_space(4.0);
                    let what = if d.items.len() == 1 { format!("\"{}\"", path_label(&d.items[0].0)) } else { crate::i18n::tf("{} öğe", &[&d.items.len()]) };
                    ui.label(crate::i18n::tf("{} şu programlarda açık olduğu için işlem tamamlanamadı. Program kapanınca işlem kendiliğinden yeniden denenir.", &[&what]));
                    ui.add_space(8.0);
                    for l in &d.lockers {
                        ui.horizontal(|ui| {
                            let (rect, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                            let icon = l.exe.clone().unwrap_or_else(|| PathBuf::from(&l.name));
                            draw_icon(ui.painter(), &mut self.images, &icon, false, "exe", rect);
                            ui.label(&l.name);
                            ui.label(RichText::new(format!("PID {}", l.pid)).weak());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if l.is_self {
                                    ui.label(RichText::new(crate::i18n::t("Bu uygulama")).weak());
                                } else if l.service {
                                    ui.label(RichText::new(crate::i18n::t("Windows hizmeti")).weak());
                                } else {
                                    let kill = ui.button(crate::i18n::t("Sonlandır")).on_hover_text(crate::i18n::t("Program hemen kapanır, kaydedilmemiş değişiklikler kaybolur"));
                                    if kill.clicked() && !win::kill_locker(l) {
                                        self.toast(crate::i18n::tf("{} kapatılamadı, yönetici olarak çalışıyor olabilir", &[&l.name]), true);
                                    }
                                    if l.has_window {
                                        let close = ui.button(crate::i18n::t("Kapat")).on_hover_text(crate::i18n::t("Program kaydedilmemiş iş için soru sorabilir"));
                                        if close.clicked() && !win::close_locker(l) {
                                            self.toast(crate::i18n::tf("{} kapatılamadı, yönetici olarak çalışıyor olabilir", &[&l.name]), true);
                                        }
                                    }
                                }
                            });
                        });
                    }
                    ui.add_space(10.0);
                    let mut cancel = false;
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(egui::Button::new(crate::i18n::t("Vazgeç")).min_size(egui::vec2(90.0, 30.0))).clicked() {
                            cancel = true;
                        }
                        if ui.add(egui::Button::new(crate::i18n::t("Tekrar dene")).min_size(egui::vec2(110.0, 30.0))).clicked() {
                            retry = true;
                        }
                    });
                    cancel
                });
                if retry {
                    let items = std::mem::take(&mut d.items);
                    self.retry_locked(items);
                    keep = false;
                } else if resp.inner || resp.should_close() {
                    keep = false;
                }
            }
            Dialog::Palette { query, sel } => keep = self.palette(ctx, query, sel, actions),
            Dialog::ShellItems(items) => {
                let resp = egui::Modal::new(egui::Id::new("shell_items")).show(ctx, |ui| {
                    ui.set_width(440.0);
                    ui.heading(crate::i18n::t("Sağ tık menüsündeki uygulamalar"));
                    ui.label(RichText::new(crate::i18n::t("İşaretli olanlar menüde görünür. Windows'un tam menüsü Shift + sağ tıkta her zaman açılır.")).weak());
                    ui.add_space(8.0);
                    egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                        for (key, text) in items.iter() {
                            let mut on = !self.hidden_shell.contains(key);
                            if ui.checkbox(&mut on, text.as_str()).changed() {
                                if on {
                                    self.hidden_shell.retain(|k| k != key);
                                } else {
                                    self.hidden_shell.push(key.clone());
                                }
                            }
                        }
                    });
                    ui.add_space(8.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.button(crate::i18n::t("Kapat")).clicked()).inner
                });
                if resp.inner || resp.should_close() {
                    keep = false;
                }
            }
            Dialog::BatchRename { items, rule, names } => keep = self.batch_rename(ctx, items, rule, names),
            Dialog::Help => {
                let resp = egui::Modal::new(egui::Id::new("help")).show(ctx, |ui| {
                    ui.set_width(560.0);
                    ui.heading(crate::i18n::t("Klavye kısayolları"));
                    ui.label(RichText::new(crate::i18n::t("Dosya Gezgini'ndeki kısayolların hepsi aynı; ekstralar ★ ile işaretli.")).weak());
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().max_height(480.0).show(ui, |ui| {
                        egui::Grid::new("keys").num_columns(2).striped(true).spacing([16.0, 6.0]).show(ui, |ui| {
                            for (k, d) in HELP.iter().filter(|(k, _)| NATIVE_MENU || !k.contains("F10")) {
                                ui.label(RichText::new(crate::i18n::t(k)).monospace().strong());
                                ui.label(crate::i18n::t(d));
                                ui.end_row();
                            }
                        });
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        // Sürüm ve hata bildirmek, güncelleme bakmak için proje sayfası
                        ui.label(RichText::new(format!("{} {}", crate::APP_NAME, env!("CARGO_PKG_VERSION"))).weak());
                        ui.hyperlink_to("GitHub", env!("CARGO_PKG_REPOSITORY"));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.button(crate::i18n::t("Kapat")).clicked()).inner
                    })
                    .inner
                });
                if resp.inner || resp.should_close() {
                    keep = false;
                }
            }
        }
        if keep {
            self.dialog = dialog;
        }
    }
}
