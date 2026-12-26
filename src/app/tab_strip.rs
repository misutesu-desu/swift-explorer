//! Başlık çubuğundaki sekmeler ve pencere düğmeleri

use super::*;

/// Sekmelerin durduğu, pencere başlık çubuğu yerine geçen şeridin yüksekliği
pub(super) const TITLE_H: f32 = 34.0;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Caption {
    Minimize,
    Maximize,
    Restore,
    Close,
}

/// Windows 11 pencere düğmesi (46 px genişlik, kapatta kırmızı vurgu)
pub(super) fn caption_button(ui: &mut egui::Ui, kind: Caption, name: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(46.0, TITLE_H - 4.0), Sense::click());
    button_info(&resp, true, name);
    let dark = ui.visuals().dark_mode;
    let mut fg = pal_of(ui).text;
    if resp.hovered() || resp.is_pointer_button_down_on() {
        let bg = if kind == Caption::Close {
            fg = Color32::WHITE;
            if resp.is_pointer_button_down_on() { Color32::from_rgb(148, 22, 16) } else { Color32::from_rgb(196, 43, 28) }
        } else if resp.is_pointer_button_down_on() {
            if dark { Color32::from_white_alpha(14) } else { Color32::from_black_alpha(10) }
        } else if dark {
            Color32::from_white_alpha(20)
        } else {
            Color32::from_black_alpha(15)
        };
        ui.painter().rect_filled(rect, 0.0, bg);
    }
    let glyph = match kind {
        Caption::Minimize => g::MIN,
        Caption::Maximize => g::MAX,
        Caption::Restore => g::RESTORE,
        Caption::Close => g::CLOSE,
    };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, fluent_font(10.0), fg);
    resp
}

/// Sekmeyi `from` sırasından `to` sırasına taşır; etkin sekme ve bölmeler aynı sekmeleri göstermeyi sürdürür
fn move_tab<T>(tabs: &mut Vec<T>, active: &mut usize, split: &mut Option<[usize; 2]>, from: usize, to: usize) {
    let tab = tabs.remove(from);
    tabs.insert(to, tab);
    for i in std::iter::once(active).chain(split.iter_mut().flatten()) {
        if *i == from {
            *i = to;
        } else if from < *i && *i <= to {
            *i -= 1;
        } else if to <= *i && *i < from {
            *i += 1;
        }
    }
}

/// Sürüklenen sekmenin sırası; sürüklerken kapatıldıysa None
fn dragged_tab(id: Option<u64>, mut tabs: impl Iterator<Item = u64>) -> Option<usize> {
    let id = id?;
    tabs.position(|t| t == id)
}

/// Yeniden açılabilecek kapalı sekme sayısı
const CLOSED_TABS: usize = 20;

pub(super) fn remember_closed(closed: &mut Vec<(PathBuf, usize)>, path: PathBuf, i: usize) {
    if closed.len() == CLOSED_TABS {
        closed.remove(0);
    }
    closed.push((path, i));
}

/// Sekmeyi `i` sırasına, o kadar sekme yoksa sona koyar; yerleştiği sırayı döndürür
pub(super) fn insert_tab<T>(tabs: &mut Vec<T>, split: &mut Option<[usize; 2]>, i: usize, tab: T) -> usize {
    let i = i.min(tabs.len());
    tabs.insert(i, tab);
    split.iter_mut().flatten().filter(|x| **x >= i).for_each(|x| *x += 1);
    i
}

impl App {
    pub(super) fn tab_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let accent = self.accent;
        let p = pal_of(ui);
        // Başlık çubuğu: boş yerden sürükleyince pencere taşınır, çift tıklayınca büyür/küçülür.
        // Önce kaydedilir ki üstüne gelen sekmeler ve düğmeler tıklamayı alsın.
        let bar = Rect::from_min_size(ui.max_rect().min, egui::vec2(ui.available_width(), TITLE_H));
        let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        let drag = ui.interact(bar, egui::Id::new("title_drag"), Sense::click_and_drag());
        if drag.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }
        let n = self.tabs.len();
        // Explorer'da sekme en fazla ~236 px; sığmazsa daralır
        let tab_w = ((bar.width() - 46.0 * 3.0 - 60.0) / n as f32).clamp(60.0, 236.0);
        let tab_h = TITLE_H - 2.0;
        ui.with_layout(Layout::left_to_right(Align::Max), |ui| {
            ui.set_min_height(TITLE_H);
            ui.spacing_mut().item_spacing.x = 0.0;
            let pointer = ui.input(|i| if i.pointer.primary_down() { i.pointer.latest_pos() } else { None });
            let dragged = dragged_tab(self.tab_drag, self.tabs.iter().map(|t| t.id));
            match (dragged, pointer) {
                // Bekleyen eylemler sekmeyi sırasıyla tanır; sıra onlar uygulandıktan sonra değişsin
                (Some(from), Some(pos)) if actions.is_empty() && matches!(self.dialog, Dialog::None) => {
                    let to = (((pos.x - ui.cursor().left()) / tab_w).max(0.0) as usize).min(n - 1);
                    if to != from {
                        move_tab(&mut self.tabs, &mut self.active, &mut self.split, from, to);
                    }
                }
                (_, None) => self.tab_drag = None,
                _ => {}
            }
            // Tek sekme sıralanamaz, sürüklenince pencereyi taşır
            let sense = if n > 1 { Sense::click_and_drag() } else { Sense::click() };
            for i in 0..n {
                let active = i == self.active;
                let (title, path) = {
                    let t = &self.tabs[i];
                    let title = if t.search.is_some() { t.title() } else { self.loc_name(&t.path) };
                    (title, t.path.clone())
                };
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(tab_w, tab_h), sense);
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    self.active = i;
                    self.tab_drag = Some(self.tabs[i].id);
                }
                resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, active, &title));
                ui.ctx().accesskit_node_builder(resp.id, |node| {
                    node.set_role(egui::accesskit::Role::Tab);
                    node.set_selected(active);
                });
                let painter = ui.painter().clone();
                let radius = CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 };
                if active {
                    painter.rect_filled(rect, radius, p.nav);
                } else if resp.hovered() {
                    painter.rect_filled(rect.shrink2(egui::vec2(2.0, 0.0)).with_max_y(rect.bottom() - 4.0), 6.0, p.hover);
                } else if i + 1 < n && i + 1 != self.active {
                    // Etkin olmayan sekmeler arasında ince ayraç
                    let x = rect.right() - 0.5;
                    painter.vline(x, rect.center().y - 8.0..=rect.center().y + 6.0, Stroke::new(1.0_f32, p.line));
                }
                let icon = Rect::from_center_size(egui::pos2(rect.left() + 20.0, rect.center().y), Vec2::splat(16.0));
                if path.as_os_str() == THIS_PC || path.as_os_str().is_empty() || path.is_absolute() {
                    draw_icon(&painter, &mut self.images, &Self::loc_icon(&path), true, "", icon);
                }
                // Kapat düğmesi
                let close_rect = Rect::from_center_size(egui::pos2(rect.right() - 20.0, rect.center().y), egui::vec2(28.0, 24.0));
                let close = ui.interact(close_rect, egui::Id::new(("tab_close", i)), Sense::click()).on_hover_text(crate::i18n::t("Sekmeyi kapat (Ctrl+W)"));
                button_info(&close, true, crate::i18n::t("Sekmeyi kapat"));
                if close.hovered() {
                    painter.rect_filled(close_rect, 4.0, p.nav_sel);
                }
                painter.text(close_rect.center(), Align2::CENTER_CENTER, g::CLOSE, fluent_font(10.0), p.text);
                if close.clicked() {
                    actions.push(Action::CloseTab(i));
                }
                let text_w = (close_rect.left() - 4.0) - (icon.right() + 10.0);
                let mut job = egui::text::LayoutJob::simple_singleline(title, egui::FontId::proportional(14.0), p.text);
                job.wrap = egui::text::TextWrapping::truncate_at_width(text_w.max(10.0));
                let galley = painter.layout_job(job);
                painter.galley(egui::pos2(icon.right() + 10.0, rect.center().y - galley.size().y / 2.0), galley, p.text);

                if resp.clicked() {
                    self.active = i;
                }
                if resp.middle_clicked() {
                    actions.push(Action::CloseTab(i));
                }
                // Sürüklerken sekmenin üzerine gelince o sekmeye geç (Explorer gibi)
                if resp.dnd_hover_payload::<DragPaths>().is_some() && !active {
                    self.active = i;
                }
                if !crate::tab::is_virtual(&path) {
                    drop_target(ui, &resp, &path, accent, actions);
                }
                let tip = if path.as_os_str().is_empty() || path.as_os_str() == THIS_PC { self.loc_name(&path) } else { path.display().to_string() };
                resp.on_hover_text(tip).context_menu(|ui| {
                    if ui.button(crate::i18n::t("Sekmeyi çoğalt")).clicked() {
                        actions.push(Action::NewTab(path.clone()));
                        ui.close_menu();
                    }
                    if ui.button(crate::i18n::t("Yeni pencerede aç")).clicked() {
                        let _ = std::env::current_exe().map(|exe| std::process::Command::new(exe).arg(&path).spawn());
                        ui.close_menu();
                    }
                    if ui.add_enabled(!self.closed_tabs.is_empty(), egui::Button::new(crate::i18n::t("Kapatılan sekmeyi yeniden aç")).shortcut_text("Ctrl+Shift+T")).clicked() {
                        actions.push(Action::ReopenTab);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button(crate::i18n::t("Sekmeyi kapat")).clicked() {
                        actions.push(Action::CloseTab(i));
                        ui.close_menu();
                    }
                    if ui.add_enabled(n > 1, egui::Button::new(crate::i18n::t("Diğer sekmeleri kapat"))).clicked() {
                        for k in (0..n).rev().filter(|&k| k != i) {
                            actions.push(Action::CloseTab(k));
                        }
                        ui.close_menu();
                    }
                });
            }
            ui.add_space(6.0);
            let plus = ui.allocate_ui_with_layout(egui::vec2(40.0, tab_h), Layout::left_to_right(Align::Center), |ui| flat_icon(ui, g::ADD, crate::i18n::t("Yeni sekme (Ctrl+T)"), egui::vec2(40.0, 30.0), 12.0, true)).inner;
            if plus.on_hover_text(crate::i18n::t("Yeni sekme (Ctrl+T)")).clicked() {
                actions.push(Action::NewTab(PathBuf::new()));
            }
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                if caption_button(ui, Caption::Close, crate::i18n::t("Kapat")).clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
                let (kind, tip) = if maximized { (Caption::Restore, crate::i18n::t("Geri getir")) } else { (Caption::Maximize, crate::i18n::t("Ekranı kapla")) };
                if caption_button(ui, kind, tip).on_hover_text(tip).clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                }
                let tip = crate::i18n::t("Simge durumuna küçült");
                if caption_button(ui, Caption::Minimize, tip).on_hover_text(tip).clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_closed_tabs_are_remembered() {
        let mut closed = Vec::new();
        for i in 0..CLOSED_TABS + 5 {
            remember_closed(&mut closed, PathBuf::from(i.to_string()), i);
        }
        assert_eq!(closed.len(), CLOSED_TABS);
        assert_eq!(closed[0], (PathBuf::from("5"), 5));
        assert_eq!(closed.pop().unwrap().1, CLOSED_TABS + 4);
    }

    #[test]
    fn closing_the_dragged_tab_does_not_grab_its_neighbour() {
        let mut tabs = vec![10, 11, 12];
        let at = |tabs: &[u64]| dragged_tab(Some(11), tabs.iter().copied());
        assert_eq!(at(&tabs), Some(1));
        insert_tab(&mut tabs, &mut None, 0, 13);
        assert_eq!(at(&tabs), Some(2));
        tabs.remove(2);
        assert_eq!(at(&tabs), None);
    }

    #[test]
    fn a_reopened_tab_returns_to_its_place() {
        let (mut tabs, mut split) = (vec!["a", "c"], Some([0, 1]));
        assert_eq!(insert_tab(&mut tabs, &mut split, 1, "b"), 1);
        assert_eq!((tabs.as_slice(), split), (&["a", "b", "c"][..], Some([0, 2])));
        assert_eq!(insert_tab(&mut tabs, &mut split, 9, "d"), 3);
        assert_eq!((tabs[3], split), ("d", Some([0, 2])));
    }

    #[test]
    fn moving_a_tab_keeps_active_and_split_on_the_same_tabs() {
        let names = ["a", "b", "c", "d", "e"];
        for from in 0..names.len() {
            for to in 0..names.len() {
                for active in 0..names.len() {
                    let (mut tabs, mut now, mut split) = (names.to_vec(), active, Some([active, (active + 2) % names.len()]));
                    move_tab(&mut tabs, &mut now, &mut split, from, to);
                    assert_eq!(tabs[to], names[from]);
                    assert_eq!(tabs[now], names[active]);
                    assert_eq!(split.unwrap().map(|i| tabs[i]), [names[active], names[(active + 2) % names.len()]]);
                    tabs.retain(|t| *t != names[from]);
                    assert!(tabs.is_sorted());
                }
            }
        }
    }
}
