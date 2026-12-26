//! Ayrıntılar görünümü

use super::*;

/// Sütun başlıkları, öğe satırları ve grup başlıklarının yüksekliği
const HEADER_H: f32 = 28.0;
const ROW_H: f32 = 28.0;
const HEAD_H: f32 = 34.0;

/// Ad dışındaki sütunlar. Ad kalan yeri kaplar.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Col {
    Folder,
    Modified,
    Type,
    Size,
}

const NAME_MIN: f32 = 120.0;

impl Col {
    fn min(self) -> f32 {
        if self == Col::Size { 60.0 } else { 80.0 }
    }

    fn auto(self, avail: f32) -> f32 {
        match self {
            Col::Folder => (avail * 0.22).clamp(120.0, 300.0),
            Col::Modified => 156.0,
            Col::Type => (avail * 0.17).clamp(110.0, 190.0),
            Col::Size => 86.0,
        }
    }
}

/// Bu karedeki sütunlar ve genişlikleri. Sınırlar soldan numaralanır: 0 adın sağı,
/// `n` ise `n`. sütunun sağıdır.
#[derive(Clone, PartialEq, Debug)]
struct Columns {
    name: f32,
    cols: Vec<(Col, f32)>,
}

impl Columns {
    /// `avail` sütun aralıkları düşülmüş genişliktir. Kayıtlı genişlikler sığmazsa ada en az
    /// `NAME_MIN` kalana dek hepsi en küçük genişliklerine doğru daralır.
    fn new(saved: &[f32], cols: &[Col], avail: f32) -> Columns {
        let mut cols: Vec<(Col, f32)> = cols
            .iter()
            .map(|&c| (c, saved.get(c as usize).copied().filter(|w| *w > 0.0).unwrap_or(c.auto(avail)).clamp(c.min(), 4000.0)))
            .collect();
        let slack: f32 = cols.iter().map(|(c, w)| w - c.min()).sum();
        let over = cols.iter().map(|(_, w)| w).sum::<f32>() + NAME_MIN - avail;
        if over > 0.0 && slack > 0.0 {
            let keep = 1.0 - (over / slack).min(1.0);
            for (c, w) in &mut cols {
                *w = c.min() + (*w - c.min()) * keep;
            }
        }
        let name = (avail - cols.iter().map(|(_, w)| w).sum::<f32>()).max(NAME_MIN);
        Columns { name, cols }
    }

    /// Sınırı `d` kadar sağa kaydırır: soldaki sütun büyür, sağdaki küçülür
    fn drag(&mut self, boundary: usize, d: f32) {
        let left_room = if boundary == 0 { self.name - NAME_MIN } else { self.cols[boundary - 1].1 - self.cols[boundary - 1].0.min() };
        let right = &mut self.cols[boundary];
        let d = d.clamp(-left_room.max(0.0), right.1 - right.0.min());
        right.1 -= d;
        if boundary == 0 {
            self.name += d;
        } else {
            self.cols[boundary - 1].1 += d;
        }
    }

    /// Sınırın solundaki sütunu `want` genişliğine getirir. Ad yalnız büyür, yeri sağındaki
    /// sütunlardan sırayla alır; öbür sütunlar farkı addan alır ya da ada bırakır.
    fn fit(&mut self, boundary: usize, want: f32) {
        if boundary == 0 {
            for (c, w) in &mut self.cols {
                let d = (want - self.name).clamp(0.0, *w - c.min());
                *w -= d;
                self.name += d;
            }
        } else {
            let (c, w) = &mut self.cols[boundary - 1];
            let to = want.clamp(c.min(), (*w + self.name - NAME_MIN).max(c.min()));
            self.name -= to - *w;
            *w = to;
        }
    }

    fn save(&self, saved: &mut Vec<f32>) {
        for (c, w) in &self.cols {
            let i = *c as usize;
            if saved.len() <= i {
                saved.resize(i + 1, 0.0);
            }
            saved[i] = w.round();
        }
    }
}

/// Metinlerin en genişi. En çok harfli olanları ölçmek yeterli, büyük klasörde hepsi ölçülmez.
fn widest(ui: &egui::Ui, texts: impl Iterator<Item = String>) -> f32 {
    let mut texts: Vec<String> = texts.collect();
    texts.sort_by_cached_key(|s| std::cmp::Reverse(s.chars().count()));
    texts.truncate(200);
    let font = egui::TextStyle::Body.resolve(ui.style());
    texts.into_iter().map(|s| ui.painter().layout_no_wrap(s, font.clone(), Color32::WHITE).size().x).fold(0.0, f32::max)
}

fn folder_text(e: &Entry, root: &Path) -> String {
    let rel = e.path.parent().and_then(|p| p.strip_prefix(root).ok());
    rel.map(|p| if p.as_os_str().is_empty() { ".".into() } else { p.to_string_lossy().into_owned() }).unwrap_or_default()
}

fn size_text(e: &Entry, dir_sizes: &Mutex<HashMap<PathBuf, u64>>) -> String {
    if e.is_dir {
        dir_sizes.lock().unwrap().get(&e.path).map(|s| crate::format::size(*s)).unwrap_or_default()
    } else {
        crate::format::size(e.size)
    }
}

/// Ayrıntılar görünümünde bir satır: grup başlığı ya da `view` içindeki öğe
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Line {
    Head(usize),
    Item(usize),
}

/// Satır sırası ile öğeler arasındaki eşleme. Yüz binlerce satırlık bir liste her karede kurulmaz.
pub(super) struct Lines {
    /// Her grubun başlık satırı, ilk öğesi ve öğe sayısı
    groups: Vec<(usize, usize, usize)>,
    pub(super) len: usize,
}

impl Lines {
    pub(super) fn new(items: usize, groups: impl Iterator<Item = (usize, usize)>) -> Lines {
        let groups: Vec<_> = groups.enumerate().map(|(gi, (start, len))| (start + gi, start, len)).collect();
        Lines { len: items + groups.len(), groups }
    }

    pub(super) fn at(&self, line: usize) -> Line {
        let Some(gi) = self.groups.partition_point(|g| g.0 <= line).checked_sub(1) else { return Line::Item(line) };
        let (head, start, _) = self.groups[gi];
        if head == line { Line::Head(gi) } else { Line::Item(start + line - head - 1) }
    }

    pub(super) fn of_item(&self, row: usize) -> usize {
        self.groups.iter().find(|g| g.1 <= row && row < g.1 + g.2).map_or(row, |g| g.0 + 1 + row - g.1)
    }

    /// İçerik koordinatında verilen dikey aralığa değen öğeler
    pub(super) fn between(&self, y: egui::Rangef, row_h: f32, head_h: f32) -> Vec<usize> {
        let whole = [(0, 0, self.len)];
        let (groups, head_h) = if self.groups.is_empty() { (&whole[..], 0.0) } else { (&self.groups[..], head_h) };
        let mut top = 0.0;
        let mut out = Vec::new();
        for &(_, start, len) in groups {
            top += head_h;
            let line = |v: f32| (v.max(0.0) as usize).min(len);
            out.extend(start + line((y.min - top) / row_h)..start + line(((y.max - top) / row_h).ceil()));
            top += len as f32 * row_h;
        }
        out
    }
}

impl App {
    pub(super) fn details_view(&mut self, ui: &mut egui::Ui, part: Option<f32>, actions: &mut Vec<Action>) -> Shown {
        let Look { sort, asc, .. } = self.shown_look();
        let App { tabs, active, images, renaming, type_names, show_ext, accent, clipboard, cut_paths, dir_sizes, shell_menu, shell_wanted, hidden_shell, col_widths, .. } = self;
        let (show_ext, accent) = (*show_ext, *accent);
        let t = &mut tabs[*active];
        let in_search = t.search.is_some();
        let cutting = matches!(clipboard, Some((_, true)));
        let mut commit: Option<(PathBuf, String)> = None;
        let mut cancel_rename = false;
        let focus_line = pal_of(ui).line;
        let _ = accent;

        let row_h = ROW_H;
        // Ad esner, diğerleri ayarlanan genişlikte kalır; dar pencerede Tür gizlenir
        let avail = ui.available_width();
        let show_type = avail > 620.0;
        let mut cols = vec![Col::Modified, Col::Size];
        if show_type {
            cols.insert(1, Col::Type);
        }
        if in_search {
            cols.insert(0, Col::Folder);
        }
        let egui::Vec2 { x: gap_x, y: gap } = ui.spacing().item_spacing;
        let mut columns = Columns::new(col_widths, &cols, avail - ui.spacing().scroll.allocated_width() - gap_x * cols.len() as f32);
        let header_pos = ui.cursor().min;
        let view_h = ui.available_height() - HEADER_H - gap;
        let mut table = TableBuilder::new(ui)
            .striped(false)
            .resizable(false)
            .sense(Sense::click_and_drag())
            .drag_to_scroll(false)
            .auto_shrink(false)
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::remainder().at_least(NAME_MIN).clip(true));
        for (_, w) in &columns.cols {
            table = table.column(Column::exact(*w).clip(true));
        }
        // Satırlar: grup başlıkları + öğeler (gruplama yoksa yalnızca öğeler)
        let lines = Lines::new(t.view.len(), t.groups.iter().map(|g| (g.start, g.len)));
        // Satır yüksekliklerine tablonun satır aralığı eklenir
        let content_h = lines.len as f32 * (row_h + gap) + t.groups.len() as f32 * (HEAD_H - row_h) - gap;
        if let Some(part) = part {
            t.restore_scroll.get_or_insert(part * (content_h - view_h).max(0.0));
        }
        if let Some(y) = t.take_restore_scroll(content_h, view_h) {
            table = table.vertical_scroll_offset(y);
        }
        if t.scroll_to_cursor {
            if let Some(r) = t.cursor_row() {
                table = table.scroll_to_row(lines.of_item(r), None);
            }
            t.scroll_to_cursor = false;
        }
        let mut toggle_group: Option<String> = None;

        let arrow = |k: SortKey| if sort == k { if asc { "  ⏶" } else { "  ⏷" } } else { "" };
        let out = table
            .header(HEADER_H, |mut h| {
                let mut head = |h: &mut egui_extras::TableRow, label: &str, key: Option<SortKey>, right: bool| {
                    h.col(|ui| {
                        let text = format!("{label}{}", key.map(arrow).unwrap_or(""));
                        let layout = if right { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) };
                        ui.with_layout(layout, |ui| {
                            let r = ui.add(egui::Button::new(RichText::new(text).color(ui.visuals().weak_text_color())).frame(false));
                            if r.clicked() {
                                if let Some(k) = key {
                                    actions.push(Action::Sort(k));
                                }
                            }
                        });
                    });
                };
                head(&mut h, crate::i18n::t("Ad"), Some(SortKey::Name), false);
                if in_search {
                    head(&mut h, crate::i18n::t("Klasör"), None, false);
                }
                head(&mut h, crate::i18n::t("Değiştirme tarihi"), Some(SortKey::Modified), false);
                if show_type {
                    head(&mut h, crate::i18n::t("Tür"), Some(SortKey::Type), false);
                }
                head(&mut h, crate::i18n::t("Boyut"), Some(SortKey::Size), true);
            })
            .body(|mut body| {
                let weak = body.ui_mut().visuals().weak_text_color();
                let painter = body.ui_mut().painter().clone();
                let grouped = !t.groups.is_empty();
                let draw = |mut row: egui_extras::TableRow<'_, '_>| {
                    let r = match lines.at(row.index()) {
                        Line::Head(gi) => {
                            let g = &t.groups[gi];
                            row.col(|ui| {
                                let rect = ui.max_rect().with_max_x(ui.max_rect().left() + 260.0);
                                if group_header(ui, rect, crate::i18n::t(&g.label), !g.collapsed, ui.id().with(("ghead", &g.label))).clicked() {
                                    toggle_group = Some(g.label.clone());
                                }
                            });
                            return;
                        }
                        Line::Item(r) => r,
                    };
                    let idx = t.view[r];
                    let e = t.entries[idx].clone();
                    let selected = t.selection.contains(&idx);
                    row.set_selected(selected);
                    let dim = e.hidden || cutting && cut_paths.contains(&e.path);
                    let txt = |s: String| {
                        let rt = RichText::new(s);
                        if dim { rt.color(weak) } else { rt }
                    };
                    row.col(|ui| {
                        ui.add_space(4.0);
                        let resp = paint_icon(ui, images, &e.path, e.is_dir, &e.ext, e.plain_dir, 18.0, fsutil::icon(&e));
                        if dim {
                            ui.painter().rect_filled(resp.rect, 0.0, ui.visuals().extreme_bg_color.gamma_multiply(0.5));
                        }
                        ui.add_space(4.0);
                        match renaming.as_mut().filter(|rn| rn.path == e.path) {
                            Some(rn) => {
                                let out = egui::TextEdit::singleline(&mut rn.text).id(egui::Id::new("inline_rename")).desired_width(f32::INFINITY).show(ui);
                                if rn.first {
                                    out.response.request_focus();
                                    let stem = if e.is_dir { rn.text.chars().count() } else { rn.text.rfind('.').filter(|&d| d > 0).map(|d| rn.text[..d].chars().count()).unwrap_or(rn.text.chars().count()) };
                                    let mut st = out.state.clone();
                                    st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(stem))));
                                    st.store(ui.ctx(), out.response.id);
                                    rn.first = false;
                                } else if out.response.lost_focus() {
                                    if ui.input(|i| i.key_pressed(Key::Escape)) {
                                        cancel_rename = true;
                                    } else {
                                        commit = Some((rn.path.clone(), rn.text.clone()));
                                    }
                                }
                            }
                            None => {
                                ui.add(egui::Label::new(txt(display_name(&e, show_ext))).truncate());
                            }
                        }
                    });
                    if in_search {
                        row.col(|ui| {
                            ui.add(egui::Label::new(RichText::new(folder_text(&e, &t.path)).color(weak)).truncate());
                        });
                    }
                    row.col(|ui| {
                        ui.label(RichText::new(crate::format::time(e.modified)).color(weak));
                    });
                    if show_type {
                        row.col(|ui| {
                            ui.add(egui::Label::new(RichText::new(type_name_cached(type_names, &e)).color(weak)).truncate());
                        });
                    }
                    row.col(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(size_text(&e, dir_sizes)).color(weak));
                        });
                    });

                    let resp = row.response();
                    if t.cursor == Some(idx) && !selected && t.selection.is_empty() {
                        painter.rect_stroke(resp.rect.shrink(1.0), 4.0, Stroke::new(1.0_f32, focus_line), egui::StrokeKind::Inside);
                    }
                    describe_item(&resp, &display_name(&e, show_ext), selected);
                    handle_item_click(t, &resp, r, idx, selected, &e, actions);
                    if e.is_dir {
                        drop_target_p(&painter, &resp, &e.path, accent, actions);
                    }
                    if !(NATIVE_MENU && resp.secondary_clicked() && resp.ctx.input(|i| i.modifiers.shift)) {
                        let (p, d) = (e.path.clone(), e.is_dir);
                        resp.context_menu(|ui| item_menu(ui, &p, d, in_search, shell_menu.items(&p), hidden_shell, shell_wanted, actions));
                    }
                };
                if grouped {
                    body.heterogeneous_rows((0..lines.len).map(|l| if matches!(lines.at(l), Line::Head(_)) { HEAD_H } else { row_h }), draw);
                } else {
                    body.rows(row_h, lines.len, draw);
                }
            });

        // Sütun sınırları: sürükleyince genişlik değişir, çift tık soldaki sütunu içeriğe sığdırır
        let mut x = header_pos.x + columns.name + gap_x / 2.0;
        for b in 0..=cols.len() {
            let rect = Rect::from_min_size(egui::pos2(x - 4.0, header_pos.y), egui::vec2(8.0, HEADER_H));
            let last = b == cols.len();
            let handle = ui.interact(rect, ui.id().with(("col_edge", b)), if last { Sense::click() } else { Sense::click_and_drag() });
            if !last {
                x += columns.cols[b].1 + gap_x;
                ui.painter().vline(rect.center().x, rect.shrink(6.0).y_range(), Stroke::new(1.0_f32, focus_line));
            }
            if handle.hovered() || handle.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
            }
            if handle.double_clicked() {
                let shown = t.view.iter().map(|&i| &t.entries[i]);
                let label = |s| format!("{}{}", crate::i18n::t(s), "  ⏷");
                let want = match b.checked_sub(1).map(|i| cols[i]) {
                    // Simge ve çevresindeki boşluk
                    None => 36.0 + widest(ui, shown.map(|e| display_name(e, show_ext))),
                    Some(Col::Folder) => widest(ui, shown.map(|e| folder_text(e, &t.path)).chain([label("Klasör")])),
                    // Tarih biçiminin uzunluğu hep aynı
                    Some(Col::Modified) => widest(ui, shown.take(200).map(|e| crate::format::time(e.modified)).chain([label("Değiştirme tarihi")])),
                    Some(Col::Type) => {
                        let exts: std::collections::HashSet<&String> = shown.map(|e| &e.ext).collect();
                        let names = exts.into_iter().filter_map(|x| type_names.get(x).cloned());
                        widest(ui, names.chain([crate::i18n::t("Dosya klasörü").into(), label("Tür")]))
                    }
                    Some(Col::Size) => widest(ui, shown.map(|e| size_text(e, dir_sizes)).chain([label("Boyut")])),
                };
                columns.fit(b, want.ceil() + 8.0);
            } else if let Some(p) = handle.interact_pointer_pos().filter(|_| handle.dragged()) {
                columns.drag(b, p.x - rect.center().x);
            } else {
                continue;
            }
            columns.save(col_widths);
            ui.ctx().request_repaint();
            break;
        }
        t.scrolled(out.state.offset.y);
        let shown = Shown::new(&out, Rows::Lines { lines, row_h: row_h + gap, head_h: HEAD_H + gap });
        if let Some(label) = toggle_group {
            if !t.collapsed_groups.remove(&label) {
                t.collapsed_groups.insert(label);
            }
            t.view_dirty = true;
        }
        if cancel_rename {
            *renaming = None;
        }
        if let Some((p, text)) = commit {
            *renaming = None;
            self.commit_rename(p, text);
        }
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_map_rows_around_group_headers() {
        let plain = Lines::new(3, std::iter::empty());
        assert_eq!((plain.len, plain.at(2), plain.of_item(2)), (3, Line::Item(2), 2));

        // İkinci grup kapalı
        let l = Lines::new(5, [(0, 2), (2, 0), (2, 3)].into_iter());
        let all: Vec<Line> = (0..l.len).map(|i| l.at(i)).collect();
        assert_eq!(all, [Line::Head(0), Line::Item(0), Line::Item(1), Line::Head(1), Line::Head(2), Line::Item(2), Line::Item(3), Line::Item(4)]);
        for r in 0..5 {
            assert_eq!(l.at(l.of_item(r)), Line::Item(r));
        }
    }

    fn widths(c: &Columns) -> Vec<f32> {
        std::iter::once(c.name).chain(c.cols.iter().map(|c| c.1)).collect()
    }

    const COLS: [Col; 3] = [Col::Modified, Col::Type, Col::Size];

    #[test]
    fn column_widths_fit_the_window() {
        // Kayıt yoksa otomatik
        assert_eq!(widths(&Columns::new(&[], &COLS, 1000.0)), [588.0, 156.0, 170.0, 86.0]);
        let saved = [0.0, 200.0, 300.0, 100.0];
        assert_eq!(widths(&Columns::new(&saved, &COLS, 1000.0)), [400.0, 200.0, 300.0, 100.0]);
        // Sığmayınca daralır, en küçük genişliğin altına inmez
        let tight = Columns::new(&saved, &COLS, 500.0);
        assert!((widths(&tight).iter().sum::<f32>() - 500.0).abs() < 0.01);
        assert_eq!(tight.name, NAME_MIN);
        assert_eq!(widths(&Columns::new(&saved, &COLS, 100.0)), [120.0, 80.0, 80.0, 60.0]);
        // Bozuk kayıt
        assert_eq!(widths(&Columns::new(&[0.0, 1.0, -5.0, 1e9], &COLS[..2], 1000.0)), [750.0, 80.0, 170.0]);
    }

    #[test]
    fn dragging_a_column_edge_stops_at_the_limits() {
        let start = Columns::new(&[0.0, 200.0, 300.0, 100.0], &COLS, 1000.0);
        let dragged = |b, d| {
            let mut c = start.clone();
            c.drag(b, d);
            widths(&c)
        };
        assert_eq!(dragged(0, 50.0), [450.0, 150.0, 300.0, 100.0]);
        assert_eq!(dragged(1, -30.0), [400.0, 170.0, 330.0, 100.0]);
        assert_eq!(dragged(0, 5000.0), [520.0, 80.0, 300.0, 100.0]);
        assert_eq!(dragged(0, -5000.0), [120.0, 480.0, 300.0, 100.0]);
        assert_eq!(dragged(2, 5000.0), [400.0, 200.0, 340.0, 60.0]);
    }

    #[test]
    fn fitting_a_column_leaves_room_for_the_name() {
        let start = Columns::new(&[0.0, 200.0, 300.0, 100.0], &COLS, 1000.0);
        let fitted = |b, want| {
            let mut c = start.clone();
            c.fit(b, want);
            widths(&c)
        };
        assert_eq!(fitted(1, 130.0), [470.0, 130.0, 300.0, 100.0]);
        assert_eq!(fitted(3, 9000.0), [120.0, 200.0, 300.0, 380.0]);
        assert_eq!(fitted(0, 300.0), [400.0, 200.0, 300.0, 100.0]);
        assert_eq!(fitted(0, 560.0), [560.0, 80.0, 260.0, 100.0]);
        let mut saved = vec![];
        start.save(&mut saved);
        assert_eq!(saved, [0.0, 200.0, 300.0, 100.0]);
    }

    #[test]
    fn vertical_range_finds_rows_that_are_not_drawn() {
        let r = egui::Rangef::new;
        let plain = Lines::new(1000, std::iter::empty());
        assert_eq!(plain.between(r(25.0, 41.0), 10.0, 0.0), [2, 3, 4]);
        assert_eq!(plain.between(r(-50.0, 5.0), 10.0, 0.0), [0]);
        assert_eq!(plain.between(r(9985.0, 20000.0), 10.0, 0.0), [998, 999]);
        // Başlık 0-20, öğeler 20-40, başlık 40-60, öğeler 60-90
        let l = Lines::new(5, [(0, 2), (2, 3)].into_iter());
        assert_eq!(l.between(r(35.0, 65.0), 10.0, 20.0), [1, 2]);
        assert_eq!(l.between(r(42.0, 55.0), 10.0, 20.0), [] as [usize; 0]);
    }
}
