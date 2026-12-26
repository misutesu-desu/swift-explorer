//! Ayrıntılar bölmesi ve önizleme yükleyicisi

use super::*;
use std::sync::mpsc::{channel, Receiver, Sender};

/// Sonucu belirleyen her şey; biri değişirse önizleme baştan okunur
#[derive(PartialEq)]
struct Wanted {
    path: PathBuf,
    show_hidden: bool,
    access: Vec<FolderLock>,
}

/// En son istenen önizleme. Yenisi istenince eskisinin alıcısı düşer, geç gelen sonuç hiçbir yere ulaşmaz.
#[derive(Default)]
pub(super) struct Preview {
    wanted: Option<(Wanted, Instant)>,
    rx: Option<Receiver<PreviewData>>,
    data: Option<PreviewData>,
}

impl Preview {
    /// Bu önizleme zaten istendiyse None, değilse sonucun yollanacağı kanal
    fn want(&mut self, wanted: Wanted) -> Option<Sender<PreviewData>> {
        if self.wanted.as_ref().is_some_and(|(w, _)| *w == wanted) {
            return None;
        }
        let (tx, rx) = channel();
        *self = Preview { wanted: Some((wanted, Instant::now())), rx: Some(rx), data: None };
        Some(tx)
    }

    /// Sonuç; okuma sürüyorsa None
    pub(super) fn data(&mut self) -> Option<&PreviewData> {
        if let Some(Ok(d)) = self.rx.as_ref().map(|rx| rx.try_recv()) {
            self.data = Some(d);
            self.rx = None;
        }
        self.data.as_ref()
    }

    /// Şu anki önizlemenin istendiği an
    pub(super) fn since(&self) -> Option<Instant> {
        self.wanted.as_ref().map(|(_, at)| *at)
    }
}

pub(super) fn text_preview(ui: &mut egui::Ui, text: &str, height: f32) {
    egui::Frame::new().fill(ui.visuals().extreme_bg_color).corner_radius(6.0).inner_margin(8).show(ui, |ui| {
        egui::ScrollArea::both().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text).monospace()).extend());
        });
    });
}

pub(super) fn folder_preview(ui: &mut egui::Ui, images: &mut ImageCache, items: &[Entry], total: usize) {
    if items.is_empty() {
        ui.label(RichText::new(crate::i18n::t("Bu klasör boş.")).weak());
    }
    for it in items {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), Sense::hover());
        let icon = Rect::from_center_size(Pos2::new(rect.left() + 10.0, rect.center().y), egui::vec2(16.0, 16.0));
        draw_icon(ui.painter(), images, &it.path, it.is_dir, &it.ext, icon);
        let font = egui::FontId::proportional(14.0);
        let galley = ui.painter().layout_no_wrap(it.name.clone(), font, ui.visuals().text_color());
        ui.painter().with_clip_rect(rect).galley(Pos2::new(rect.left() + 26.0, rect.center().y - galley.size().y / 2.0), galley, ui.visuals().text_color());
    }
    if total > items.len() {
        ui.label(RichText::new(crate::i18n::tf("… ve {} öğe daha", &[&crate::format::count(total - items.len())])).weak());
    }
}

impl App {
    /// Metin ya da klasör önizlemesini arka planda okutur
    pub(super) fn load_preview(&mut self, e: &Entry) {
        let access = self.tabs[self.active].folder_access.clone();
        let show_hidden = self.show_hidden;
        let Some(tx) = self.preview.want(Wanted { path: e.path.clone(), show_hidden, access: access.clone() }) else { return };
        let (p, is_dir, thumbnail, ctx) = (e.path.clone(), e.is_dir, e.thumbnail, self.ctx.clone());
        std::thread::spawn(move || {
            let d = if !folder_lock::required(&p).is_ok_and(|locks| locks.iter().all(|lock| access.contains(lock))) {
                PreviewData::Error(crate::i18n::t("Bu klasör şifreyle kilitli.").into())
            } else if is_dir {
                fsutil::read_folder_preview(&p, show_hidden, 200)
            } else if thumbnail {
                PreviewData::Binary
            } else {
                fsutil::read_preview(&p)
            };
            let _ = tx.send(d);
            ctx.request_repaint();
        });
    }

    pub(super) fn preview_panel(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let (sel, entry, cur_path, count, home) = {
            let t = &self.tabs[self.active];
            (t.selection_totals(), t.first_selected().cloned(), t.path.clone(), t.view.len(), !t.lists_files() || t.is_lazy())
        };
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.add_space(8.0);
            if home {
                ui.vertical_centered(|ui| ui.label(RichText::new(crate::i18n::t("Ayrıntılarını görmek için bir öğe seçin.")).weak()));
                return;
            }
            if sel.count > 1 {
                ui.vertical_centered(|ui| {
                    ui.label(icon_rt("📚").size(64.0));
                    ui.heading(crate::i18n::tf("{} öğe seçildi", &[&crate::format::count(sel.count)]));
                    ui.label(RichText::new(crate::i18n::tf("Dosyaların toplam boyutu: {}", &[&crate::format::size(sel.size)])).weak());
                });
                return;
            }
            let path = entry.as_ref().map_or(cur_path, |e| e.path.clone());
            let px = icon_px(ui.ctx(), 200.0);
            let (is_dir, ext, plain) = entry.as_ref().map(|e| (e.is_dir, e.ext.clone(), e.plain_dir)).unwrap_or((true, String::new(), false));
            let thumb = entry.as_ref().filter(|e| e.thumbnail).map(|e| (e.modified, e.size));
            let key = if thumb.is_some() { format!("t{px}:{}", path.display()) } else { icon_key(&path, is_dir, &ext, px, plain) };
            ui.vertical_centered(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width().min(260.0), 200.0), Sense::hover());
                if let Img::Ready(tex) = self.images.get(&key, &path, px, thumb) {
                    let r = fit_rect(tex.size_vec2(), rect);
                    ui.painter().image(tex.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
                ui.add_space(6.0);
                ui.add(egui::Label::new(RichText::new(path_label(&path)).size(17.0).strong()).wrap());
                if entry.is_none() {
                    ui.label(RichText::new(crate::i18n::tf("{} öğe", &[&crate::format::count(count)])).weak());
                }
            });
            let Some(e) = entry else { return };
            ui.add_space(10.0);
            if !e.is_dir && ui.add_sized([ui.available_width(), 30.0], egui::Button::new(crate::i18n::t("Aç"))).clicked() {
                actions.push(Action::OpenEntry(e.path.clone(), false));
            }
            ui.add_space(8.0);
            ui.label(RichText::new(crate::i18n::t("Özellikler")).strong());
            ui.separator();
            let tn = type_name_cached(&mut self.type_names, &e);
            egui::Grid::new("info").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                let mut row = |k: &str, v: String| {
                    ui.label(RichText::new(k).weak());
                    ui.add(egui::Label::new(v).wrap());
                    ui.end_row();
                };
                row(crate::i18n::t("Tür"), tn);
                if !e.is_dir {
                    row(crate::i18n::t("Boyut"), crate::i18n::tf("{}  ({} bayt)", &[&crate::format::size(e.size), &crate::format::count(e.size as usize)]));
                } else if let Some(s) = self.dir_sizes.lock().unwrap().get(&e.path) {
                    row(crate::i18n::t("Boyut"), crate::format::size(*s));
                }
                row(crate::i18n::t("Değiştirme"), crate::format::time(e.modified));
                if e.created.is_some() {
                    row(crate::i18n::t("Oluşturma"), crate::format::time(e.created));
                }
                row(crate::i18n::t("Konum"), e.path.parent().map(|p| p.display().to_string()).unwrap_or_default());
            });
            if thumb.is_some() || (!e.is_dir && e.size == 0) {
                return;
            }
            self.load_preview(&e);
            match self.preview.data() {
                Some(PreviewData::Error(err)) => {
                    ui.add_space(10.0);
                    ui.label(RichText::new(crate::i18n::tf("Önizleme yapılamadı: {}", &[&err])).weak());
                }
                Some(PreviewData::Text(s)) => {
                    ui.add_space(10.0);
                    ui.label(RichText::new(crate::i18n::t("Önizleme")).strong());
                    ui.separator();
                    text_preview(ui, s, 420.0);
                }
                Some(PreviewData::Folder(items, total)) => {
                    ui.add_space(10.0);
                    ui.label(RichText::new(crate::i18n::t("İçindekiler")).strong());
                    ui.separator();
                    folder_preview(ui, &mut self.images, items, *total);
                }
                Some(PreviewData::Binary) | None => {}
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_result_of_an_older_preview_is_dropped() {
        let ask = |path: &str| Wanted { path: path.into(), show_hidden: false, access: vec![] };
        let text = |p: &mut Preview| match p.data() {
            Some(PreviewData::Text(s)) => Some(s.clone()),
            _ => None,
        };
        let mut p = Preview::default();
        let old = p.want(ask("a")).unwrap();
        old.send(PreviewData::Text("a".into())).unwrap();
        assert_eq!(text(&mut p).as_deref(), Some("a"));
        assert!(p.want(ask("a")).is_none());

        // Yeni öğe istenince eskisinin yazısı da ekrandan kalkar
        let new = p.want(ask("b")).unwrap();
        assert_eq!(text(&mut p), None);
        new.send(PreviewData::Text("b".into())).unwrap();
        assert!(old.send(PreviewData::Text("a".into())).is_err());
        assert_eq!(text(&mut p).as_deref(), Some("b"));

        // Aynı yola yeniden dönünce ilk istek değil ikincisi geçerlidir
        let first = p.want(ask("a")).unwrap();
        p.want(ask("b")).unwrap();
        let again = p.want(ask("a")).unwrap();
        assert!(first.send(PreviewData::Text("eski".into())).is_err());
        again.send(PreviewData::Text("yeni".into())).unwrap();
        assert_eq!(text(&mut p).as_deref(), Some("yeni"));
    }
}
