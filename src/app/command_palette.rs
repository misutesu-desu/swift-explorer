//! Komut paleti

use super::*;

impl App {
    /// Komut paletinin satırları: ad, kısayol, iş. Yalnız şu an yapılabilecekler listelenir.
    pub(super) fn palette_items(&self) -> Vec<(String, String, Cmd)> {
        let t = &self.tabs[self.active];
        let (home, files, in_search, cur) = (t.is_home(), t.lists_files(), t.search.is_some(), t.path.clone());
        let has_sel = t.first_selected().is_some();
        let mut out = Vec::new();
        let mut add = |key: &str, keys: &str, cmd: Cmd| {
            let (name, sc) = crate::palette::split_shortcut(crate::i18n::t(key));
            out.push((name.to_string(), if sc.is_empty() { keys } else { sc }.to_string(), cmd));
        };
        add("Yeni sekme (Ctrl+T)", "", Cmd::Do(Action::NewTab(PathBuf::new())));
        add("Sekmeyi kapat (Ctrl+W)", "", Cmd::Do(Action::CloseTab(self.active)));
        if !self.closed_tabs.is_empty() {
            add("Kapatılan sekmeyi yeniden aç", "Ctrl+Shift+T", Cmd::Do(Action::ReopenTab));
        }
        add("Yeni pencere", "Ctrl+N", Cmd::Do(Action::NewWindow));
        add("Geri (Alt+Sol ok)", "", Cmd::Do(Action::Back));
        add("İleri (Alt+Sağ ok)", "", Cmd::Do(Action::Forward));
        add("Üst klasör (Alt+Yukarı ok)", "", Cmd::Do(Action::Up));
        add("Yenile (F5)", "", Cmd::Do(Action::Refresh));
        add("Adres çubuğu", "Ctrl+L", Cmd::Address);
        add("Ara", "Ctrl+F", Cmd::Search);
        if files && !in_search {
            add("Yeni klasör", "Ctrl+Shift+N", Cmd::Do(Action::NewFolder));
            add("Yeni metin belgesi", "", Cmd::Do(Action::NewFile));
            add("Yapıştır (Ctrl+V)", "", Cmd::Do(Action::Paste));
        }
        if has_sel {
            add("Kes (Ctrl+X)", "", Cmd::Do(Action::Cut));
            add("Kopyala (Ctrl+C)", "", Cmd::Do(Action::Copy));
            add("Yeniden adlandır (F2)", "", Cmd::Do(Action::Rename));
            if t.selection_totals().count > 1 {
                add("Toplu yeniden adlandır", "F2", Cmd::Do(Action::Rename));
            }
            if !in_search {
                add("Zip dosyasına sıkıştır", "", Cmd::Do(Action::Compress));
            }
            if let Some(e) = t.first_selected().filter(|_| t.selection_totals().count < 2) {
                if crate::archive::is_zip(&e.path) {
                    add("Buraya çıkart", "", Cmd::Do(Action::Extract(e.path.clone())));
                }
            }
            add("Sil                               Del", "", Cmd::Do(Action::Delete { permanent: false }));
            add("Kalıcı olarak sil", "Shift+Del", Cmd::Do(Action::Delete { permanent: true }));
        }
        if files {
            add("Tümünü seç            Ctrl+A", "", Cmd::Do(Action::SelectAll));
            add("Hiçbirini seçme        Esc", "", Cmd::Do(Action::SelectNone));
            add("Seçimi tersine çevir", "", Cmd::Do(Action::InvertSelection));
        }
        if !self.undo.is_empty() {
            add("Geri al                   Ctrl+Z", "", Cmd::Do(Action::Undo));
        }
        if self.undo.can_redo() {
            add("Yinele", "Ctrl+Y", Cmd::Do(Action::Redo));
        }
        if !home {
            let target = t.first_selected().map_or(cur.clone(), |e| e.path.clone());
            add("Yolu kopyala (Ctrl+Shift+C)", "", Cmd::Do(Action::CopyPath));
            add("Terminalde aç", "", Cmd::Do(Action::Terminal(cur.clone())));
            add("Klasör boyutlarını hesapla", "", Cmd::Do(Action::CalcSize));
            add("Hızlı erişime sabitle   Ctrl+D", "", Cmd::Do(Action::AddBookmark(cur)));
            add("Özellikler              Alt+Enter", "", Cmd::Do(Action::Properties(target)));
        }
        add("Ayrıntılar bölmesi (Alt+P)", "", Cmd::Preview);
        add("Çift bölme (Ctrl+Shift+S)", "", Cmd::Do(Action::ToggleSplit));
        if self.split.is_some() && has_sel && files && !in_search {
            add("Öbür bölmeye kopyala", "", Cmd::Do(Action::ToOtherPane { cut: false }));
            add("Öbür bölmeye taşı", "", Cmd::Do(Action::ToOtherPane { cut: true }));
        }
        add("Gizli öğeler (Ctrl+H)", "", Cmd::Hidden);
        add("Dosya adı uzantıları", "", Cmd::Extensions);
        add("Tam ekran", "F11", Cmd::Fullscreen);
        add("Klavye kısayolları      F1", "", Cmd::Help);

        let sort = crate::i18n::t("Sırala");
        for (k, n) in [(SortKey::Name, "Ad"), (SortKey::Modified, "Değiştirme tarihi"), (SortKey::Type, "Tür"), (SortKey::Size, "Boyut")] {
            out.push((format!("{sort}: {}", crate::i18n::t(n)), String::new(), Cmd::Do(Action::Sort(k))));
        }
        let view = crate::i18n::t("Görünüm");
        for (i, (_, n)) in VIEW_LEVELS.iter().enumerate() {
            let sc = ["Ctrl+Shift+6", "Ctrl+Shift+4", "Ctrl+Shift+3", "Ctrl+Shift+2", "Ctrl+Shift+1"][i];
            out.push((format!("{view}: {}", crate::i18n::t(n)), sc.to_string(), Cmd::Do(Action::SetView(i))));
        }
        let theme = crate::i18n::t("Tema");
        let names = [crate::i18n::t("Sistem"), crate::i18n::t("Açık"), crate::i18n::t("Koyu")].into_iter().chain(scheme::SCHEMES.iter().map(|c| c.name));
        for (v, n) in names.enumerate() {
            out.push((format!("{theme}: {n}"), String::new(), Cmd::Theme(v as u8)));
        }
        // Sabitlenen, bilinen, sürücüler ve son gidilen klasörler
        let go = crate::i18n::t("Klasöre git");
        let drives: Vec<PathBuf> = self.drives.lock().unwrap().iter().map(|d| d.root.clone()).collect();
        let places = self.bookmarks.iter().chain(self.known.iter().map(|(_, _, p)| p)).chain(&drives).chain(self.recent.iter().take(20));
        let mut seen = std::collections::HashSet::new();
        for p in places {
            if !crate::tab::is_virtual(p) && seen.insert(p) {
                out.push((format!("{go}: {}", self.loc_name(p)), short(&p.display().to_string(), 44), Cmd::Do(Action::Navigate(p.clone()))));
            }
        }
        out
    }

    pub(super) fn run_cmd(&mut self, cmd: Cmd, actions: &mut Vec<Action>) {
        match cmd {
            Cmd::Do(a) => actions.push(a),
            Cmd::Address => {
                self.address_edit = Some(self.tabs[self.active].path.to_string_lossy().into_owned());
                self.address_focus = true;
            }
            Cmd::Search => self.focus_search = true,
            Cmd::Help => self.dialog = Dialog::Help,
            Cmd::Fullscreen => {
                let fs = self.ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
            }
            Cmd::Preview => self.show_preview = !self.show_preview,
            Cmd::Hidden => {
                self.show_hidden = !self.show_hidden;
                self.subdirs.clear();
                self.mark_views_dirty();
            }
            Cmd::Extensions => self.show_ext = !self.show_ext,
            Cmd::Theme(v) => self.set_theme(v),
        }
    }

    pub(super) fn palette(&mut self, ctx: &egui::Context, query: &mut String, sel: &mut usize, actions: &mut Vec<Action>) -> bool {
        let mut items = self.palette_items();
        let mut found: Vec<(i32, usize)> = items.iter().enumerate().filter_map(|(i, (name, _, _))| Some((crate::palette::score(query, name)?, i))).collect();
        found.sort_by_key(|&(s, i)| (std::cmp::Reverse(s), i));

        // Metin kutusundan önce alınır, yoksa imleci oynatırlar
        let (up, down, enter, esc) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        let n = found.len();
        if n > 0 && down {
            *sel = (*sel + 1) % n;
        }
        if n > 0 && up {
            *sel = (*sel + n - 1) % n;
        }
        *sel = (*sel).min(n.saturating_sub(1));
        let mut run = if enter { found.get(*sel).map(|&(_, i)| i) } else { None };

        let p = pal(ctx.style().visuals.dark_mode);
        let accent = self.accent;
        let width = 560.0_f32.min(ctx.screen_rect().width() - 32.0);
        let area = egui::Area::new(egui::Id::new("palette")).anchor(Align2::CENTER_TOP, egui::vec2(0.0, TITLE_H + 8.0)).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).inner_margin(6).show(ui, |ui| {
                ui.set_width(width);
                let edit = ui.add(egui::TextEdit::singleline(query).hint_text(crate::i18n::t("Komut adı yazın")).desired_width(f32::INFINITY).margin(egui::vec2(8.0, 6.0)));
                edit.request_focus();
                if edit.changed() {
                    *sel = 0;
                }
                ui.add_space(4.0);
                if found.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new(crate::i18n::t("Eşleşen komut yok")).weak());
                    ui.add_space(4.0);
                    return;
                }
                egui::ScrollArea::vertical().max_height(28.0 * 12.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (row, &(_, i)) in found.iter().enumerate() {
                        let (name, keys, _) = &items[i];
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), Sense::click());
                        let painter = ui.painter();
                        if row == *sel {
                            painter.rect_filled(rect, 4.0, p.sel);
                            painter.rect_filled(Rect::from_min_size(Pos2::new(rect.left(), rect.center().y - 8.0), egui::vec2(3.0, 16.0)), 1.5, accent);
                            if up || down {
                                resp.scroll_to_me(None);
                            }
                        } else if resp.hovered() {
                            painter.rect_filled(rect, 4.0, p.hover);
                        }
                        let keys_rect = painter.text(rect.right_center() - egui::vec2(10.0, 0.0), Align2::RIGHT_CENTER, keys, egui::FontId::proportional(12.0), p.weak);
                        // Ad uzunsa sağdaki kısayolun ya da yolun üstüne taşmasın
                        let name_clip = rect.with_max_x(if keys.is_empty() { rect.right() } else { keys_rect.left() - 12.0 });
                        painter.with_clip_rect(name_clip).text(rect.left_center() + egui::vec2(12.0, 0.0), Align2::LEFT_CENTER, name, egui::FontId::proportional(14.0), p.text);
                        if resp.clicked() {
                            run = Some(i);
                        }
                    }
                });
            });
        });
        let outside = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|pos| !area.response.rect.contains(pos)));
        if let Some(i) = run {
            let cmd = items.swap_remove(i).2;
            self.run_cmd(cmd, actions);
            return false;
        }
        !(esc || outside)
    }
}
