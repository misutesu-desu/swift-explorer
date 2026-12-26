//! Gezinme düğmeleri, adres çubuğu ve arama kutusu

use super::*;

impl App {
    pub(super) fn nav_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let p = pal_of(ui);
        ui.horizontal(|ui| {
            ui.set_min_height(32.0);
            ui.spacing_mut().item_spacing.x = 8.0;
            let t = &self.tabs[self.active];
            let (can_back, can_fwd, can_up) = (!t.back.is_empty(), !t.forward.is_empty(), !t.path.as_os_str().is_empty());
            let size = egui::vec2(40.0, 32.0);
            if flat_icon(ui, g::BACK, crate::i18n::t("Geri (Alt+Sol ok)"), size, 16.0, can_back).on_hover_text(crate::i18n::t("Geri (Alt+Sol ok)")).clicked() {
                actions.push(Action::Back);
            }
            if flat_icon(ui, g::FORWARD, crate::i18n::t("İleri (Alt+Sağ ok)"), size, 16.0, can_fwd).on_hover_text(crate::i18n::t("İleri (Alt+Sağ ok)")).clicked() {
                actions.push(Action::Forward);
            }
            if flat_icon(ui, g::UP, crate::i18n::t("Üst klasör (Alt+Yukarı ok)"), size, 16.0, can_up).on_hover_text(crate::i18n::t("Üst klasör (Alt+Yukarı ok)")).clicked() {
                actions.push(Action::Up);
            }
            if flat_icon(ui, g::REFRESH, crate::i18n::t("Yenile (F5)"), size, 16.0, true).on_hover_text(crate::i18n::t("Yenile (F5)")).clicked() {
                actions.push(Action::Refresh);
            }
            ui.add_space(2.0);

            // Explorer: arama kutusu pencere genişliğinin dörtte biri
            let search_w = (ui.ctx().screen_rect().width() * 0.25).clamp(180.0, 480.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // Arama kutusu (Explorer'daki gibi sağda)
                let place = {
                    let t = &self.tabs[self.active];
                    self.loc_name(&t.path)
                };
                let t = &mut self.tabs[self.active];
                let hint = if t.search.is_some() { crate::i18n::t("Sonuçlarda filtrele").to_string() } else { crate::i18n::tf("{} klasöründe ara", &[&place]) };
                let frame = egui::Frame::new().fill(p.field).stroke(p.field_stroke).corner_radius(4.0).inner_margin(egui::Margin { left: 11, right: 10, top: 0, bottom: 0 });
                let mut submit = false;
                let mut clear = false;
                frame.show(ui, |ui| {
                    ui.set_width(search_w - 21.0);
                    ui.set_height(32.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(fl(g::SEARCH, 14.0).color(p.text));
                        if !t.filter.is_empty() && flat_icon(ui, g::CANCEL, crate::i18n::t("Temizle (Esc)"), egui::vec2(24.0, 24.0), 10.0, true).on_hover_text(crate::i18n::t("Temizle (Esc)")).clicked() {
                            clear = true;
                        }
                        let hint = RichText::new(hint).color(p.weak);
                        let resp = ui.add(egui::TextEdit::singleline(&mut t.filter).hint_text(hint).frame(false).desired_width(ui.available_width()).id(egui::Id::new("search")));
                        if self.focus_search {
                            resp.request_focus();
                            self.focus_search = false;
                        }
                        if resp.changed() {
                            t.view_dirty = true;
                        }
                        if resp.has_focus() && ui.input(|i| i.key_pressed(Key::ArrowDown)) {
                            resp.surrender_focus();
                        }
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !t.filter.trim().is_empty() {
                            submit = true;
                        }
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                            clear = true;
                        }
                        resp.on_hover_text(crate::i18n::t("Yazdıkça bu klasörü anında filtreler.\nEnter: tüm alt klasörlerde ara.\n* ve ? joker karakterleri desteklenir (ör. *.pdf)."));
                    });
                });
                if clear {
                    t.filter.clear();
                    t.view_dirty = true;
                }
                if submit {
                    let p = expand_path(t.filter.trim());
                    // Giriş'te aranacak klasör yok, Bu bilgisayar'da ise yalnızca tam yol gidilecek yerdir
                    if t.is_home() && (!t.is_pc() || p.is_absolute()) {
                        t.filter.clear();
                        actions.push(Action::Navigate(p));
                    } else if t.search.is_none() {
                        actions.push(Action::StartSearch);
                    }
                }
                ui.allocate_ui_with_layout(ui.available_size(), Layout::left_to_right(Align::Center), |ui| {
                    self.address_bar(ui, actions);
                });
            });
        });
    }

    /// Adres çubuğundaki parçalar: (gidilecek yer, görünen ad). Explorer gibi bilinen klasörler
    /// ("İndirilenler") doğrudan, diğerleri "Bu bilgisayar > C: > …" olarak gösterilir.
    pub(super) fn crumbs(&self, path: &Path) -> Vec<(PathBuf, String)> {
        if crate::tab::is_virtual(path) {
            return vec![(path.to_path_buf(), self.loc_name(path))];
        }
        let home = dirs::home_dir();
        let base = self
            .known
            .iter()
            .filter(|(_, _, k)| Some(k) != home.as_ref() && path.starts_with(k))
            .max_by_key(|(_, _, k)| k.as_os_str().len())
            .map(|(_, _, k)| k.clone());
        let mut out = Vec::new();
        let mut cur = Some(path);
        while let Some(c) = cur {
            out.push((c.to_path_buf(), self.loc_name(c)));
            if Some(c) == base.as_deref() {
                break;
            }
            cur = c.parent();
        }
        if base.is_none() {
            out.push((PathBuf::from(THIS_PC), crate::i18n::t("Bu bilgisayar").into()));
        }
        out.reverse();
        out
    }

    /// Bir parçanın yanındaki ok menüsünde gösterilecek alt öğeler
    pub(super) fn crumb_children(&mut self, p: &Path) -> Vec<(PathBuf, String)> {
        if p.as_os_str().is_empty() {
            let mut v = vec![(PathBuf::from(THIS_PC), crate::i18n::t("Bu bilgisayar").to_string())];
            v.extend(self.known.iter().map(|(_, n, k)| (k.clone(), n.to_string())));
            return v;
        }
        if p.as_os_str() == THIS_PC {
            return self.drives.lock().unwrap().iter().map(|d| (d.root.clone(), d.label.clone())).collect();
        }
        self.subdirs_cached(p).iter().map(|s| (s.clone(), path_label(s))).collect()
    }

    pub(super) fn address_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let accent = self.accent;
        let p = pal_of(ui);
        let frame = egui::Frame::new().fill(p.field).stroke(p.field_stroke).corner_radius(4.0).inner_margin(egui::Margin::symmetric(6, 0));

        if self.address_edit.is_some() {
            let mut navigate_to: Option<PathBuf> = None;
            let mut entered: Option<String> = None;
            let mut close = false;
            let out = frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_height(32.0);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let text = self.address_edit.as_mut().unwrap();
                    let out = egui::TextEdit::singleline(text).frame(false).desired_width(f32::INFINITY).id(egui::Id::new("address")).show(ui);
                    if self.address_focus {
                        out.response.request_focus();
                        let mut st = out.state.clone();
                        let n = text.chars().count();
                        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n))));
                        st.store(ui.ctx(), out.response.id);
                        self.address_focus = false;
                    }
                    if out.response.lost_focus() {
                        if ui.input(|i| i.key_pressed(Key::Enter)) {
                            entered = Some(text.trim().trim_matches('"').to_string());
                        }
                        close = true;
                    }
                    out.response
                })
                .inner
            });
            let field = out.inner;
            if let Some(s) = entered {
                // "cmd", "powershell", "terminal"…: aynı adda bir alt klasör yoksa o klasörde terminal aç
                let dir = if self.tab().is_home() { dirs::home_dir().unwrap_or_default() } else { self.tab().path.clone() };
                let (name, args) = s.split_once(char::is_whitespace).map_or((s.as_str(), ""), |(n, a)| (n, a.trim()));
                if win::is_terminal(name) && !self.tab().entries.iter().any(|e| e.is_dir && e.name.eq_ignore_ascii_case(&s)) {
                    actions.push(Action::RunTerminal { name: name.to_string(), args: args.to_string(), dir });
                } else {
                    navigate_to = Some(expand_path(&s));
                }
            }

            // Otomatik tamamlama: yazılan yolun alt klasörleri
            let text = self.address_edit.clone().unwrap_or_default();
            let (dir, prefix) = if text.ends_with('\\') || text.ends_with('/') {
                (PathBuf::from(&text), String::new())
            } else {
                let p = PathBuf::from(&text);
                (p.parent().map(Path::to_path_buf).unwrap_or_default(), p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default())
            };
            // Klasör değilse arka plandaki okuma boş liste döner; burada diske sorulmaz, ağ yolunda takılmasın
            if field.has_focus() && !dir.as_os_str().is_empty() {
                let subs = self.subdirs_cached(&dir);
                let matches: Vec<PathBuf> = subs.iter().filter(|p| path_label(p).to_lowercase().starts_with(&prefix)).take(12).cloned().collect();
                if !matches.is_empty() && !(matches.len() == 1 && path_label(&matches[0]).to_lowercase() == prefix) {
                    if ui.input_mut(|i| shortcut(i, Modifiers::NONE, Key::Tab)) {
                        let full = format!("{}{}", matches[0].display(), std::path::MAIN_SEPARATOR);
                        self.address_edit = Some(full.clone());
                        if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), field.id) {
                            let n = full.chars().count();
                            st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(n))));
                            st.store(ui.ctx(), field.id);
                        }
                        field.request_focus();
                    }
                    egui::Area::new(egui::Id::new("addr_suggest")).fixed_pos(field.rect.left_bottom() + egui::vec2(-6.0, 6.0)).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.set_min_width(field.rect.width().min(500.0));
                            for m in &matches {
                                let r = ui.add(egui::Button::new(icon_label(ui, "📁", Some(Color32::from_rgb(232, 184, 74)), &m.display().to_string())).frame(false));
                                if r.is_pointer_button_down_on() || r.clicked() {
                                    navigate_to = Some(m.clone());
                                    close = true;
                                }
                            }
                            ui.label(RichText::new(crate::i18n::t("Tab: tamamla · Enter: git")).small().weak());
                        });
                    });
                }
            }
            if let Some(p) = navigate_to {
                actions.push(Action::Navigate(p));
            }
            if close {
                self.address_edit = None;
            }
            return;
        }

        // Kırıntılar (breadcrumb): her parçanın sağındaki ok, alt klasör menüsünü açar; sığmayanlar « menüsüne
        let path = self.tabs[self.active].path.clone();
        let crumbs = self.crumbs(&path);
        let mut open_menu: Option<(PathBuf, Pos2)> = None;
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(32.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(4.0);
                if flat_icon(ui, g::PC, crate::i18n::t("Bu bilgisayar"), egui::vec2(30.0, 26.0), 16.0, true).on_hover_text(crate::i18n::t("Bu bilgisayar")).clicked() {
                    actions.push(Action::Navigate(PathBuf::from(THIS_PC)));
                }
                let chev = |ui: &mut egui::Ui, id: &Path| -> egui::Response {
                    let r = flat_icon(ui, g::CHEVRON_RIGHT, crate::i18n::t("Alt klasörler"), egui::vec2(24.0, 26.0), 10.0, true);
                    let _ = id;
                    r
                };
                let r = chev(ui, Path::new(""));
                if r.clicked() {
                    open_menu = Some((PathBuf::new(), r.rect.left_bottom()));
                }
                // Sığanları sondan say
                let font = egui::FontId::proportional(14.0);
                let avail = ui.available_width() - 40.0;
                let mut used = 0.0;
                let mut first_visible = crumbs.len();
                for (k, (_, label)) in crumbs.iter().enumerate().rev() {
                    let w = ui.fonts(|f| f.layout_no_wrap(label.clone(), font.clone(), Color32::WHITE).size().x) + 16.0 + 24.0;
                    if used + w > avail && k + 1 < crumbs.len() {
                        break;
                    }
                    used += w;
                    first_visible = k;
                }
                if first_visible > 0 {
                    ui.menu_button(RichText::new(" « "), |ui| {
                        for (c, label) in crumbs[..first_visible].iter().rev() {
                            if ui.button(label).clicked() {
                                actions.push(Action::Navigate(c.clone()));
                                ui.close_menu();
                            }
                        }
                    });
                }
                for (c, label) in crumbs.iter().skip(first_visible) {
                    let galley = ui.fonts(|f| f.layout_no_wrap(label.clone(), font.clone(), p.text));
                    let (rect, r) = ui.allocate_exact_size(egui::vec2(galley.size().x + 16.0, 26.0), Sense::click());
                    if r.hovered() {
                        ui.painter().rect_filled(rect, 4.0, p.hover);
                    }
                    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, p.text);
                    if r.clicked() {
                        actions.push(Action::Navigate(c.clone()));
                    }
                    if r.middle_clicked() {
                        actions.push(Action::NewTab(c.clone()));
                    }
                    if !crate::tab::is_virtual(c) {
                        drop_target(ui, &r, c, accent, actions);
                    }
                    let cr = chev(ui, c);
                    if cr.clicked() {
                        open_menu = Some((c.clone(), cr.rect.left_bottom()));
                    }
                }
                let rest = ui.allocate_response(egui::vec2(ui.available_width(), 26.0), Sense::click());
                if rest.clicked() {
                    self.address_edit = Some(if crate::tab::is_virtual(&path) { String::new() } else { path.to_string_lossy().into_owned() });
                    self.address_focus = true;
                }
                rest.on_hover_text(crate::i18n::t("Yolu yazmak için tıklayın (Ctrl+L)"));
            });
        });

        // Ok menüsü: alt klasörler
        let menu_id = egui::Id::new("crumb_menu");
        let menu_just_opened = open_menu.is_some();
        if let Some((target, pos)) = open_menu {
            ui.ctx().data_mut(|d| d.insert_temp(menu_id, (target, pos)));
        }
        if let Some((target, pos)) = ui.ctx().data(|d| d.get_temp::<(PathBuf, Pos2)>(menu_id)) {
            let items = self.crumb_children(&target);
            let mut close = false;
            let area = egui::Area::new(menu_id).fixed_pos(pos + egui::vec2(0.0, 4.0)).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(200.0);
                    egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                        for (s, label) in items.iter().take(500) {
                            let r = ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                paint_icon(ui, &mut self.images, &Self::loc_icon(s), true, "", false, 16.0, "📁");
                                ui.add(egui::Button::new(label.as_str()).frame(false))
                            }).inner;
                            if r.clicked() {
                                actions.push(Action::Navigate(s.clone()));
                                close = true;
                            }
                        }
                        if items.is_empty() {
                            ui.label(RichText::new(crate::i18n::t("Alt klasör yok")).weak());
                        }
                    });
                });
            });
            let clicked_outside = ui.input(|i| i.pointer.any_pressed()) && !area.response.contains_pointer() && !menu_just_opened;
            if close || clicked_outside || ui.input(|i| i.key_pressed(Key::Escape)) {
                ui.ctx().data_mut(|d| d.remove::<(PathBuf, Pos2)>(menu_id));
            }
        }
    }
}
