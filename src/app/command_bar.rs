//! Komut çubuğu ve menüleri

use super::*;

impl App {
    pub(super) fn command_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let (home, in_search, has_sel, cur) = {
            let t = &self.tabs[self.active];
            (t.is_home(), t.search.is_some(), !t.selected_entries().is_empty(), t.path.clone())
        };
        let can_paste = !home && !in_search;
        let p = pal_of(ui);
        ui.horizontal(|ui| {
            ui.set_min_height(32.0);
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.spacing_mut().button_padding = egui::vec2(10.0, 6.0);
            ui.spacing_mut().interact_size.y = 32.0;
            let sep = |ui: &mut egui::Ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(1.0, 24.0), Sense::hover());
                ui.painter().vline(r.center().x, r.y_range(), Stroke::new(1.0_f32, p.line));
            };
            let tool = |ui: &mut egui::Ui, glyph: &str, enabled: bool, tip: &str| flat_icon(ui, glyph, tip, egui::vec2(40.0, 32.0), 16.0, enabled).on_hover_text(tip).clicked();
            // Metinli menü düğmesi (Yeni ⌄, Sırala ⌄, Görünüm ⌄)
            let menu_btn = |ui: &mut egui::Ui, glyph: &str, text: &str, chevron: bool, enabled: bool| {
                let job = glyph_job(ui, glyph, None, text, chevron);
                egui::Button::new(job).frame(false).min_size(egui::vec2(0.0, 32.0)).sense(if enabled { Sense::click() } else { Sense::hover() })
            };

            ui.add_enabled_ui(can_paste, |ui| {
                let b = menu_btn(ui, g::NEW, crate::i18n::t("Yeni"), true, can_paste);
                egui::menu::menu_custom_button(ui, b, |ui| {
                    if ui.button(icon_label(ui, "📁", Some(Color32::from_rgb(232, 184, 74)), crate::i18n::t("Klasör          Ctrl+Shift+N"))).clicked() {
                        actions.push(Action::NewFolder);
                        ui.close_menu();
                    }
                    if ui.button(icon_label(ui, "📝", None, crate::i18n::t("Metin Belgesi"))).clicked() {
                        actions.push(Action::NewFile);
                        ui.close_menu();
                    }
                });
            });
            sep(ui);
            if tool(ui, g::CUT, has_sel, crate::i18n::t("Kes (Ctrl+X)")) {
                actions.push(Action::Cut);
            }
            if tool(ui, g::COPY, has_sel, crate::i18n::t("Kopyala (Ctrl+C)")) {
                actions.push(Action::Copy);
            }
            if tool(ui, g::PASTE, can_paste, crate::i18n::t("Yapıştır (Ctrl+V)")) {
                actions.push(Action::Paste);
            }
            if tool(ui, g::RENAME, has_sel, crate::i18n::t("Yeniden adlandır (F2)")) {
                actions.push(Action::Rename);
            }
            if tool(ui, g::LINK, !home, crate::i18n::t("Yolu kopyala (Ctrl+Shift+C)")) {
                actions.push(Action::CopyPath);
            }
            if tool(ui, g::DELETE, has_sel, crate::i18n::t("Sil (Del)  ·  Kalıcı sil: Shift+Del")) {
                actions.push(Action::Delete { permanent: false });
            }
            sep(ui);

            let sort_names = [(SortKey::Name, crate::i18n::t("Ad")), (SortKey::Modified, crate::i18n::t("Değiştirme tarihi")), (SortKey::Type, crate::i18n::t("Tür")), (SortKey::Size, crate::i18n::t("Boyut"))];
            let b = menu_btn(ui, g::SORT, crate::i18n::t("Sırala"), true, true);
            egui::menu::menu_custom_button(ui, b, |ui| {
                for (k, n) in sort_names {
                    if ui.radio(self.sort == k, n).clicked() {
                        if self.sort != k {
                            actions.push(Action::Sort(k));
                        }
                        ui.close_menu();
                    }
                }
                ui.separator();
                if ui.radio(self.asc, crate::i18n::t("Artan")).clicked() {
                    self.asc = true;
                    self.mark_views_dirty();
                    ui.close_menu();
                }
                if ui.radio(!self.asc, crate::i18n::t("Azalan")).clicked() {
                    self.asc = false;
                    self.mark_views_dirty();
                    ui.close_menu();
                }
                ui.separator();
                ui.add_enabled_ui(!home, |ui| {
                    ui.menu_button(crate::i18n::t("Grupla"), |ui| {
                        let on = self.grouped.contains(&cur);
                        if ui.radio(on, crate::i18n::t("Değiştirme tarihi")).clicked() {
                            if !on {
                                self.grouped.push(cur.clone());
                            }
                            self.mark_views_dirty();
                            ui.close_menu();
                        }
                        if ui.radio(!on, crate::i18n::t("(Yok)")).clicked() {
                            self.grouped.retain(|g| g != &cur);
                            self.mark_views_dirty();
                            ui.close_menu();
                        }
                    });
                });
            });
            let view_glyph = if self.view_level == 0 { g::LIST } else { g::TILES };
            let b = menu_btn(ui, view_glyph, crate::i18n::t("Görünüm"), true, true);
            egui::menu::menu_custom_button(ui, b, |ui| {
                for (i, (_, n)) in VIEW_LEVELS.iter().enumerate() {
                    let sc = ["Ctrl+Shift+6", "Ctrl+Shift+4", "Ctrl+Shift+3", "Ctrl+Shift+2", "Ctrl+Shift+1"][i];
                    if ui.radio(self.view_level == i, format!("{}    {sc}", crate::i18n::t(n))).clicked() {
                        actions.push(Action::SetView(i));
                        ui.close_menu();
                    }
                }
                ui.separator();
                ui.checkbox(&mut self.show_preview, crate::i18n::t("Ayrıntılar bölmesi (Alt+P)"));
                let mut split = self.split.is_some();
                if ui.checkbox(&mut split, crate::i18n::t("Çift bölme (Ctrl+Shift+S)")).changed() {
                    actions.push(Action::ToggleSplit);
                }
                if ui.checkbox(&mut self.show_hidden, crate::i18n::t("Gizli öğeler (Ctrl+H)")).changed() {
                    self.subdirs.clear();
                    self.mark_views_dirty();
                }
                ui.checkbox(&mut self.show_ext, crate::i18n::t("Dosya adı uzantıları"));
                let mut on = *self.default_fm.get_or_insert_with(win::is_default_file_manager);
                let tip = if cfg!(windows) {
                    "Klasörler, sürücüler ve Win+E bu uygulamada açılır. Uygulamayı silmeden ya da taşımadan önce bunu kapatın."
                } else {
                    "Klasörler bu uygulamada açılır."
                };
                if ui.checkbox(&mut on, crate::i18n::t("Varsayılan dosya gezgini olarak kullan")).on_hover_text(crate::i18n::t(tip)).changed() {
                    let before = win::set_default_file_manager(on, self.previous_folder_app.as_deref());
                    self.previous_folder_app = before;
                    self.default_fm = Some(win::is_default_file_manager());
                }
                if cfg!(windows) {
                    let r = ui
                        .checkbox(&mut self.background, crate::i18n::t("Anında açılış için arka planda bekle"))
                        .on_hover_text(crate::i18n::t("Pencere kapanınca uygulama gizlenip bekler. Yeni sürümü kurmadan önce bunu kapatıp pencereyi kapatın."));
                    if r.changed() && !self.background && self.autostart {
                        win::set_autostart(false);
                        self.autostart = win::autostart();
                    }
                    ui.add_enabled_ui(self.background, |ui| {
                        let mut on = self.autostart;
                        if ui.checkbox(&mut on, crate::i18n::t("Oturum açılınca arka planda başlat")).changed() {
                            win::set_autostart(on);
                            self.autostart = win::autostart();
                        }
                    });
                }
                if crate::update::enabled() {
                    let mut on = self.auto_update.load(Relaxed);
                    if ui.checkbox(&mut on, crate::i18n::t("Güncellemeleri otomatik yükle")).changed() {
                        self.auto_update.store(on, Relaxed);
                    }
                }
                if self.update_installed {
                    // Kopyalama sürerken kapanırsa iş yarıda kalır
                    let r = ui.add_enabled(!fsutil::jobs_running(), egui::Button::new(crate::i18n::t("Yeni sürüme geçmek için yeniden başlat")));
                    if r.clicked() {
                        self.restart_on_close = true;
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        ui.close_menu();
                    }
                } else if self.checks_updates {
                    let label = if self.update_checking { "Güncellemeler denetleniyor…" } else { "Güncellemeleri şimdi denetle" };
                    if ui.add_enabled(!self.update_checking, egui::Button::new(crate::i18n::t(label))).clicked() {
                        self.update_checking = self.update_wake.send(true).is_ok();
                    }
                }
                ui.separator();
                ui.label(RichText::new(crate::i18n::t("Tema")).weak());
                let names = [crate::i18n::t("Sistem"), crate::i18n::t("Açık"), crate::i18n::t("Koyu")].into_iter().chain(scheme::SCHEMES.iter().map(|c| c.name));
                ui.horizontal_wrapped(|ui| {
                    for (v, n) in names.enumerate() {
                        let v = v as u8;
                        if v == scheme::FIRST {
                            ui.end_row();
                        }
                        if ui.selectable_label(self.theme == v, n).clicked() && self.theme != v {
                            self.set_theme(v);
                        }
                    }
                });
                ui.label(RichText::new(crate::i18n::t("Dil")).weak());
                ui.horizontal_wrapped(|ui| {
                    let langs = crate::i18n::LANGS.iter().enumerate().map(|(i, (_, name))| (i as u8 + 1, *name));
                    for (v, n) in std::iter::once((0u8, crate::i18n::t("Sistem"))).chain(langs) {
                        if ui.selectable_label(self.lang == v, n).clicked() && self.lang != v {
                            self.lang = v;
                            apply_lang(v);
                            // Dile bağlı önbellekler: bilinen klasör adları, sürücü etiketleri, tür adları
                            self.known = known_folders();
                            self.type_names.clear();
                            self.refresh_drives();
                            self.mark_views_dirty();
                            // Klasörlerin sağ tık menüsündeki "Swift Explorer ile aç" yeni dilde görünsün
                            if !crate::update::dev_build() {
                                std::thread::spawn(win::refresh_default_file_manager);
                            }
                        }
                    }
                });
            });
            sep(ui);
            let more = egui::Button::new(fl(g::MORE, 16.0)).frame(false).min_size(egui::vec2(40.0, 32.0));
            let more = egui::menu::menu_custom_button(ui, more, |ui| {
                ui.add_enabled_ui(!home, |ui| {
                    if ui.button(crate::i18n::t("Tümünü seç            Ctrl+A")).clicked() {
                        actions.push(Action::SelectAll);
                        ui.close_menu();
                    }
                    if ui.button(crate::i18n::t("Hiçbirini seçme        Esc")).clicked() {
                        actions.push(Action::SelectNone);
                        ui.close_menu();
                    }
                    if ui.button(crate::i18n::t("Seçimi tersine çevir")).clicked() {
                        actions.push(Action::InvertSelection);
                        ui.close_menu();
                    }
                });
                ui.separator();
                if ui.add_enabled(!self.undo.is_empty(), egui::Button::new(crate::i18n::t("Geri al                   Ctrl+Z"))).clicked() {
                    actions.push(Action::Undo);
                    ui.close_menu();
                }
                ui.add_enabled_ui(!home, |ui| {
                    if ui.button(crate::i18n::t("Terminalde aç")).clicked() {
                        actions.push(Action::Terminal(cur.clone()));
                        ui.close_menu();
                    }
                    if ui.button(crate::i18n::t("Klasör boyutlarını hesapla")).clicked() {
                        actions.push(Action::CalcSize);
                        ui.close_menu();
                    }
                    if ui.button(crate::i18n::t("Hızlı erişime sabitle   Ctrl+D")).clicked() {
                        actions.push(Action::AddBookmark(cur.clone()));
                        ui.close_menu();
                    }
                    let open_label = if cfg!(windows) { "Explorer'da aç" } else { "Dosya yöneticisinde aç" };
                    if ui.button(crate::i18n::t(open_label)).clicked() {
                        #[cfg(windows)]
                        let _ = std::process::Command::new("explorer.exe").arg(&cur).spawn();
                        #[cfg(not(windows))]
                        let _ = open::that_detached(&cur);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button(crate::i18n::t("Özellikler              Alt+Enter")).clicked() {
                        let target = self.tabs[self.active].selected_paths().into_iter().next().unwrap_or(cur.clone());
                        actions.push(Action::Properties(target));
                        ui.close_menu();
                    }
                });
                if ui.button(crate::i18n::t("Klavye kısayolları      F1")).clicked() {
                    self.dialog = Dialog::Help;
                    ui.close_menu();
                }
            });
            button_info(&more.response, true, crate::i18n::t("Daha fazla seçenek göster"));

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut b = menu_btn(ui, g::PANE, crate::i18n::t("Ayrıntılar"), false, true);
                if self.show_preview {
                    b = b.fill(p.nav_sel);
                }
                let details = ui.add(b);
                if details.on_hover_text(crate::i18n::t("Ayrıntılar bölmesi (Alt+P)")).clicked() {
                    self.show_preview = !self.show_preview;
                }
                if in_search {
                    sep(ui);
                    let b = menu_btn(ui, g::CANCEL, crate::i18n::t("Aramayı kapat"), false, true);
                    if ui.add(b).clicked() {
                        actions.push(Action::ExitSearch);
                    }
                }
            });
        });
    }
}
