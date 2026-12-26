//! Dosya alanı: bölmeler, seçim ve tıklama

use super::*;

const ERROR: Color32 = Color32::from_rgb(209, 52, 56);

/// Çizilen listenin yerleşimi
pub(super) struct Shown {
    /// Listenin ekranda görünen bölümü
    rect: Rect,
    scroll: f32,
    max_scroll: f32,
    rows: Rows,
}

pub(super) enum Rows {
    Lines { lines: Lines, row_h: f32, head_h: f32 },
    Tiles { lines: Vec<(f32, f32, GLine)>, tile: Vec2, gap: f32 },
}

impl Shown {
    pub(super) fn new(out: &egui::scroll_area::ScrollAreaOutput<()>, rows: Rows) -> Shown {
        Shown { rect: out.inner_rect, scroll: out.state.offset.y, max_scroll: (out.content_size.y - out.inner_rect.height()).max(0.0), rows }
    }

    /// İçeriğin başlangıcının ekrandaki yeri
    fn origin(&self) -> Vec2 {
        self.rect.min.to_vec2() - egui::vec2(0.0, self.scroll)
    }

    /// İçerik koordinatındaki dikdörtgene değen öğelerin `view` sıraları, ekranda olmayanlar da dahil
    fn hits(&self, r: Rect) -> Vec<usize> {
        match &self.rows {
            Rows::Lines { lines, row_h, head_h } => lines.between(r.y_range(), *row_h, *head_h),
            Rows::Tiles { lines, tile, gap } => tiles_in(lines, *tile, *gap, r),
        }
    }
}

/// Bir sekmenin listesinin en son çizildiği kaydırma alanı
#[derive(Clone, Copy, PartialEq, Debug)]
struct Place {
    area: egui::Id,
    grid: bool,
    /// Kaydırma konumu, en alt 1
    part: f32,
}

/// Çizimden önce kaydırma konumunun nereden geri geleceği
#[derive(Clone, Copy, PartialEq, Debug)]
enum Rejoin {
    /// Alan zaten bu sekmenin konumunda
    Stay,
    Offset,
    /// Ayrıntılar ile simgelerin yükseklikleri farklı, piksel yerine oran taşınır
    Part(f32),
}

/// Kaydırma alanını sekmeler paylaşıyor, bir sekme de bölme ve görünüm değiştikçe alan değiştiriyor.
/// `area` alanını `tab` sekmesine verir.
fn rejoin(data: &mut egui::util::IdTypeMap, area: egui::Id, grid: bool, tab: u64) -> Rejoin {
    let owner = data.get_temp_mut_or(area.with("list_tab"), None).replace(tab);
    match data.get_temp::<Place>(egui::Id::new(("list_place", tab))) {
        Some(p) if p.grid != grid => Rejoin::Part(p.part),
        Some(p) if p.area == area && owner == Some(tab) => Rejoin::Stay,
        _ => Rejoin::Offset,
    }
}

/// Seçim dikdörtgeni
pub(super) struct Marquee {
    tab: usize,
    /// İçerik koordinatında, liste kayınca yerinde kalır
    start: Pos2,
    /// Son uygulanan öğeler ve ardından seçimin damgası
    hits: Vec<usize>,
    stamp: u64,
}

/// İmleç liste kenarına yaklaşınca saniyedeki kaydırma, yukarısı eksi. Kenardan uzaklaştıkça hızlanır.
pub(super) fn edge_speed(y: f32, list: egui::Rangef, zone: f32) -> f32 {
    let zone = zone.min(list.span() / 4.0);
    let up = (list.min + zone - y).max(0.0);
    let down = (y - (list.max - zone)).max(0.0);
    (down - up).clamp(-120.0, 120.0) * 14.0
}

/// Ekran okuyucuya öğenin adını, liste öğesi olduğunu ve seçili durumunu bildirir
pub(super) fn describe_item(resp: &egui::Response, name: &str, selected: bool) {
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, name));
    // egui seçilebilir öğeyi aç/kapa düğmesi olarak tanıtıyor
    resp.ctx.accesskit_node_builder(resp.id, |node| {
        node.set_role(egui::accesskit::Role::ListBoxOption);
        node.clear_toggled();
        node.set_selected(selected);
    });
}

/// Satır/kutu tıklama mantığı (Explorer ile aynı)
pub(super) fn handle_item_click(t: &mut Tab, resp: &egui::Response, row: usize, idx: usize, selected: bool, e: &Entry, actions: &mut Vec<Action>) {
    let (ctrl, shift) = resp.ctx.input(|i| (i.modifiers.ctrl, i.modifiers.shift));
    if resp.clicked() {
        if ctrl {
            if !t.selection.remove(&idx) {
                t.selection.insert(idx);
            }
            t.cursor = Some(idx);
            t.anchor = Some(idx);
        } else if shift {
            t.select_range_to(row);
        } else {
            t.select_only(idx);
        }
    }
    if resp.double_clicked() {
        actions.push(Action::OpenEntry(e.path.clone(), e.is_dir));
    }
    if resp.middle_clicked() && e.is_dir {
        actions.push(Action::NewTab(e.path.clone()));
    }
    if (resp.secondary_clicked() || resp.drag_started()) && !selected {
        t.select_only(idx);
    }
    if resp.drag_started() {
        let paths = t.selected_paths();
        if !paths.is_empty() {
            DragAndDrop::set_payload(&resp.ctx, DragPaths(paths));
        }
    }
    if NATIVE_MENU && resp.secondary_clicked() && shift {
        actions.push(Action::ShellMenu { extended: true });
    }
}

impl App {
    pub(super) fn file_area(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let (in_search, current, can_undo) = {
            let t = &self.tabs[self.active];
            (t.search.is_some(), t.path.clone(), !self.undo.is_empty())
        };

        // Boş alan: tık seçimi temizler, sürükleme seçim dikdörtgeni çizer, sağ tık klasör menüsü
        let bg = ui.interact(ui.max_rect(), ui.id().with("list_bg"), Sense::click_and_drag());
        if bg.is_pointer_button_down_on() {
            self.tab().touch();
        }
        if bg.clicked() {
            self.tab().selection.clear();
        }
        if bg.drag_started() {
            if !ui.input(|i| i.modifiers.ctrl) {
                self.tab().selection.clear();
            }
        }
        let shift_rclick = NATIVE_MENU && bg.secondary_clicked() && ui.input(|i| i.modifiers.shift);
        if shift_rclick {
            actions.push(Action::ShellMenu { extended: true });
        } else {
            let lvl = self.shown_look().view;
            bg.context_menu(|ui| background_menu(ui, &current, in_search, can_undo, lvl, actions));
        }

        {
            let t = &self.tabs[self.active];
            if let Some(err) = &t.error {
                ui.add_space(8.0);
                ui.colored_label(ERROR, crate::i18n::tf("⚠  Bu klasöre erişilemiyor: {}", &[&err]));
                if ui.add_enabled(!t.is_loading(), egui::Button::new(crate::i18n::t("Tekrar dene"))).clicked() {
                    actions.push(Action::Refresh);
                }
            }
            if t.view.is_empty() && !t.is_loading() && t.error.is_none() {
                let msg = if t.search.as_ref().is_some_and(|s| !s.done) {
                    crate::i18n::t("Aranıyor…")
                } else if t.search.is_some() {
                    crate::i18n::t("Aramanızla eşleşen öğe yok.")
                } else if !t.filter.is_empty() {
                    crate::i18n::t("Filtreyle eşleşen öğe yok — tüm alt klasörlerde aramak için Enter'a basın.")
                } else {
                    crate::i18n::t("Bu klasör boş.")
                };
                ui.add_space(40.0);
                ui.vertical_centered(|ui| ui.label(RichText::new(msg).weak()));
            }
        }

        if in_search {
            self.extension_filter(ui);
        }
        let (tab, grid) = (self.tabs[self.active].id, self.shown_look().view > 0);
        let area = ui.id().with(("list_area", grid));
        let part = match ui.data_mut(|d| rejoin(d, area, grid, tab)) {
            Rejoin::Stay => None,
            Rejoin::Offset => {
                let t = self.tab();
                t.restore_scroll.get_or_insert(t.scroll);
                None
            }
            Rejoin::Part(part) => Some(part),
        };
        let shown = if grid { self.grid_view(ui, part, actions) } else { self.details_view(ui, part, actions) };
        let part = if shown.max_scroll > 0.0 { shown.scroll / shown.max_scroll } else { 0.0 };
        ui.data_mut(|d| d.insert_temp(egui::Id::new(("list_place", tab)), Place { area, grid, part }));

        // Boş alana bırakma: bu klasöre
        if !in_search {
            note_drop_target(&bg, &current);
            if let Some(p) = bg.dnd_release_payload::<DragPaths>() {
                let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl, i.modifiers.shift));
                actions.push(Action::DropPaths { paths: p.0.clone(), target: current.clone(), ctrl, shift });
            }
        }

        let pointer = ui.input(|i| i.pointer.latest_pos());
        if bg.drag_started() {
            let stamp = self.tab().selection.stamp();
            let press = ui.input(|i| i.pointer.press_origin()).or(pointer);
            self.marquee = press.map(|p| Marquee { tab: self.active, start: p - shown.origin(), hits: vec![], stamp });
        }
        if self.marquee.as_ref().is_some_and(|m| m.tab == self.active) {
            match pointer.filter(|_| bg.dragged()) {
                Some(now) => self.drag_marquee(ui, &shown, now),
                None => self.marquee = None,
            }
        } else if let Some(p) = pointer.filter(|&p| shown.rect.contains(p) && DragAndDrop::has_payload_of_type::<DragPaths>(ui.ctx())) {
            self.edge_scroll(ui, &shown, p.y, 36.0);
        }
    }

    fn drag_marquee(&mut self, ui: &egui::Ui, shown: &Shown, now: Pos2) {
        let Some(m) = &mut self.marquee else { return };
        let r = Rect::from_two_pos(m.start, now - shown.origin());
        let accent = self.accent;
        ui.painter_at(shown.rect).rect(r.translate(shown.origin()), 2.0, accent.gamma_multiply(0.15), Stroke::new(1.0_f32, accent), egui::StrokeKind::Inside);
        let t = &mut self.tabs[m.tab];
        let hits: Vec<usize> = shown.hits(r).into_iter().map(|row| t.view[row]).collect();
        // Liste yenilenip seçim kurulduysa damga da değişmiştir
        if hits != m.hits || t.selection.stamp() != m.stamp {
            if !ui.input(|i| i.modifiers.ctrl) {
                t.selection.clear();
            }
            t.selection.extend(hits.iter().copied());
            if let Some(&last) = hits.last() {
                t.cursor = Some(last);
            }
            m.hits = hits;
            m.stamp = t.selection.stamp();
        }
        self.edge_scroll(ui, shown, now.y, 12.0);
    }

    /// Sürüklerken liste kenarında kendiliğinden kaydırır
    fn edge_scroll(&mut self, ui: &egui::Ui, shown: &Shown, y: f32, zone: f32) {
        let dt = ui.input(|i| i.stable_dt).min(0.05);
        let to = (shown.scroll + edge_speed(y, shown.rect.y_range(), zone) * dt).clamp(0.0, shown.max_scroll);
        if to != shown.scroll {
            self.tab().restore_scroll = Some(to);
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn pane(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        if !self.tabs[self.active].is_leaving() {
            self.pane_content(ui, actions);
            self.show_item_menu(ui, actions);
            return;
        }
        // Ekrandaki liste bir önceki klasörün: çizilir ama ondan gelen eylem, sürükleme ve menü
        // düşer. Üstüne konan katman da basılan düğmenin yeni listede bırakılmasını tıklama saymaz.
        let wanted = self.shell_wanted;
        self.pane_content(ui, &mut Vec::new());
        self.shell_wanted = wanted;
        self.marquee = None;
        self.show_item_menu(ui, &mut Vec::new());
        ui.interact(ui.max_rect(), ui.id().with("leaving"), Sense::click_and_drag());
    }

    fn pane_content(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let t = &self.tabs[self.active];
        if t.is_lazy() {
            ui.vertical_centered(|ui| {
                ui.add_space(24.0);
                if t.waiting.is_some() {
                    if t.waits_visibly() {
                        ui.spinner();
                    }
                    return;
                }
                if let Some(err) = &t.error {
                    ui.colored_label(ERROR, crate::i18n::tf("⚠  Bu klasöre erişilemiyor: {}", &[&err]));
                    ui.add_space(8.0);
                }
                let label = if t.error.is_some() { "Tekrar dene" } else { "Klasörü aç" };
                if ui.button(crate::i18n::t(label)).clicked() {
                    actions.push(Action::LoadTab);
                }
            });
        } else if t.shows_files() {
            self.file_area(ui, actions);
        } else if t.shows_pc() {
            self.pc_page(ui, actions);
        } else {
            self.home_page(ui, actions);
        }
    }

    /// Sekme şeridinden ya da kısayolla seçilen sekme odaktaki bölmeye geçer
    pub(super) fn sync_split(&mut self) {
        let Some(p) = &mut self.split else { return };
        if p[self.focus] != self.active {
            if p[1 - self.focus] == self.active {
                self.focus = 1 - self.focus;
            } else {
                p[self.focus] = self.active;
            }
        }
    }

    pub(super) fn split_panes(&mut self, ui: &mut egui::Ui, panes: [usize; 2], actions: &mut Vec<Action>) {
        let full = ui.max_rect();
        let mid = full.center().x;
        let rects = [full.with_max_x(mid - 4.0), full.with_min_x(mid + 4.0)];
        let p = pal_of(ui);
        ui.painter().vline(mid, full.y_range(), Stroke::new(1.0, p.line));
        // Bir bölmeye tıklayınca odak oraya geçer; menü ve pencereler bu katmanda değil
        let press = ui.input(|i| if i.pointer.any_pressed() { i.pointer.interact_pos() } else { None });
        if let Some(pos) = press.filter(|&pos| ui.ctx().layer_id_at(pos) == Some(ui.layer_id())) {
            if let Some(side) = rects.iter().position(|r| r.contains(pos)) {
                self.focus = side;
            }
        }
        // Odaktaki bölme en son çizilir: ızgara sütunu ve kaydırma gibi paylaşılan durum onun olur
        for side in [1 - self.focus, self.focus] {
            self.active = panes[side];
            let renaming = if side == self.focus { None } else { self.renaming.take() };
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rects[side]).id_salt(("pane", side)));
            child.set_clip_rect(rects[side].intersect(ui.clip_rect()));
            self.pane(&mut child, actions);
            if renaming.is_some() {
                self.renaming = renaming;
            }
        }
        self.active = panes[self.focus];
        let r = rects[self.focus];
        ui.painter().hline(r.x_range(), r.top() + 1.0, Stroke::new(2.0, self.accent));
    }

    /// Arama sonuçlarının üstünde uzantı seçimi: "Tümü  .pdf 12  .txt 3"
    pub(super) fn extension_filter(&mut self, ui: &mut egui::Ui) {
        let t = self.tab();
        t.count_search_extensions();
        let Some(s) = &t.search else { return };
        if s.ext_counts.is_empty() {
            return;
        }
        let cur = s.ext.clone();
        let mut pick = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if ui.selectable_label(cur.is_none(), crate::i18n::t("Tümü")).clicked() {
                pick = Some(None);
            }
            for (x, n) in &s.ext_counts {
                let on = cur.as_deref() == Some(x.as_str());
                if ui.selectable_label(on, format!(".{x}  {n}")).clicked() {
                    pick = Some(if on { None } else { Some(x.clone()) });
                }
            }
        });
        ui.add_space(4.0);
        if let Some(ext) = pick {
            if let Some(s) = &mut t.search {
                s.ext = ext;
            }
            t.selection.clear();
            t.cursor = None;
            t.view_dirty = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_scroll_speeds_up_towards_the_edge() {
        let list = egui::Rangef::new(100.0, 500.0);
        let v = |y| edge_speed(y, list, 36.0);
        assert_eq!(v(300.0), 0.0);
        assert!(v(110.0) < v(130.0) && v(130.0) < 0.0);
        assert!(v(490.0) > v(470.0) && v(470.0) > 0.0);
        assert_eq!(v(-5000.0), -v(5000.0));
        // Çok kısa listede iki kenar birbirine karışmaz
        assert_eq!(edge_speed(110.0, egui::Rangef::new(100.0, 120.0), 36.0), 0.0);
    }

    #[test]
    fn a_tab_keeps_its_position_across_panes_and_views() {
        let mut data = egui::util::IdTypeMap::default();
        let [whole, pane, icons] = ["whole", "pane", "icons"].map(egui::Id::new);
        let mut draw = |area, grid, tab, part| {
            let r = rejoin(&mut data, area, grid, tab);
            data.insert_temp(egui::Id::new(("list_place", tab)), Place { area, grid, part });
            r
        };
        assert_eq!(draw(whole, false, 1, 0.0), Rejoin::Offset);
        assert_eq!(draw(whole, false, 1, 0.0), Rejoin::Stay);
        // Bölünüp bölmede kaydırılır, sonra bölme kapanır
        assert_eq!(draw(pane, false, 1, 0.5), Rejoin::Offset);
        assert_eq!(draw(whole, false, 1, 0.5), Rejoin::Offset);
        assert_eq!(draw(whole, false, 1, 0.5), Rejoin::Stay);
        // Görünüm değişince oran taşınır
        assert_eq!(draw(icons, true, 1, 0.0), Rejoin::Part(0.5));
        assert_eq!(draw(whole, false, 1, 0.0), Rejoin::Part(0.0));
        // Aynı alanda başka sekme
        assert_eq!(draw(whole, false, 2, 0.9), Rejoin::Offset);
        assert_eq!(draw(whole, false, 1, 0.0), Rejoin::Offset);
    }

    #[test]
    fn items_are_described_to_screen_readers() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let out = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for (name, selected) in [("a.txt", true), ("b.txt", false)] {
                    let (_, resp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click_and_drag());
                    describe_item(&resp, name, selected);
                }
            });
        });
        let nodes = out.platform_output.accesskit_update.unwrap().nodes;
        for (name, selected) in [("a.txt", true), ("b.txt", false)] {
            let node = &nodes.iter().find(|(_, n)| n.label() == Some(name)).unwrap().1;
            assert_eq!(node.role(), egui::accesskit::Role::ListBoxOption);
            assert_eq!((node.is_selected(), node.toggled()), (Some(selected), None));
        }
    }
}
