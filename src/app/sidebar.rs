//! Gezinti bölmesi ve klasör ağacı

use super::*;

pub(super) fn list_subdirs(dir: &Path, show_hidden: bool) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut v: Vec<(String, PathBuf)> = rd
        .flatten()
        .filter_map(|de| {
            let md = de.metadata().ok()?;
            let a = fsutil::attributes(&de.path(), &md);
            let is_dir = a & fsutil::ATTR_DIR != 0;
            let hidden = fsutil::is_hidden_attr(a);
            (is_dir && (show_hidden || !hidden)).then(|| (de.file_name().to_string_lossy().to_lowercase(), de.path()))
        })
        .collect();
    v.sort_by(|a, b| fsutil::natural_cmp(&a.0, &b.0));
    v.into_iter().map(|(_, p)| p).collect()
}

/// Bir klasörün arka planda okunan alt klasörleri
pub(super) struct Subdirs {
    dir: PathBuf,
    /// Okunurken gizli öğeler gösteriliyor muydu
    hidden: bool,
    /// Şifre istiyor; `dirs` boştur
    locked: bool,
    dirs: Vec<PathBuf>,
}

fn read_subdirs(dir: PathBuf, hidden: bool) -> Subdirs {
    let locks = folder_lock::required(&dir);
    let open = locks.as_ref().is_ok_and(|l| l.is_empty());
    let dirs = if open { list_subdirs(&dir, hidden) } else { vec![] };
    Subdirs { locked: locks.is_ok_and(|l| !l.is_empty()), dir, hidden, dirs }
}

/// Sürüklenen dosya kapalı düğümün üzerinde bu kadar durunca düğüm açılır
const SPRING_DELAY: Duration = Duration::from_millis(700);

/// Dosya sürüklenirken ağaçta beklenen ve açılan düğümler
#[derive(Default)]
pub(super) struct TreeDrag {
    /// Bu karede imlecin altında çizilen kapalı düğüm
    under: Option<PathBuf>,
    over: Option<(PathBuf, Instant)>,
    /// Süresi dolan düğüm. Alt klasörleri okunana kadar açılmaz, imleç ayrılana kadar yeniden sorulmaz.
    asked: Option<PathBuf>,
    opened: Vec<PathBuf>,
}

impl TreeDrag {
    /// Süresi yeni dolan düğüm
    fn hover(&mut self, node: Option<PathBuf>, now: Instant) -> Option<PathBuf> {
        if self.over.as_ref().map(|(p, _)| p) != node.as_ref() {
            self.over = node.map(|p| (p, now));
            self.asked = None;
        }
        let (p, since) = self.over.as_ref()?;
        if self.asked.is_some() || now.duration_since(*since) < SPRING_DELAY {
            return None;
        }
        self.asked = Some(p.clone());
        self.asked.clone()
    }

    /// Düğümün okuması bitti: beklenen oysa ve içi gösterilebiliyorsa açılır
    fn answer(&mut self, dir: &Path, has_children: bool) -> bool {
        let open = has_children && self.asked.as_deref() == Some(dir);
        if open {
            self.opened.push(dir.to_path_buf());
        }
        open
    }

    /// Sürükleme bitti. Dönüş: geri kapanacak düğümler, dosyalar bir yere bırakıldıysa boş
    fn end(&mut self, dropped: bool) -> Vec<PathBuf> {
        let opened = std::mem::take(self).opened;
        if dropped { vec![] } else { opened }
    }
}

impl App {
    fn note_tree_hover(&mut self, r: &egui::Response, path: &Path, open: bool) {
        if !open && r.dnd_hover_payload::<DragPaths>().is_some() {
            self.tree_drag.under = Some(path.to_path_buf());
        }
    }

    /// Her karenin sonunda çağrılır; bırakmanın eylemi liste ve ağaç çizildikten sonra belli olur
    pub(super) fn follow_tree_drag(&mut self, ctx: &egui::Context, actions: &[Action]) {
        let under = self.tree_drag.under.take();
        let dropped = actions.iter().any(|a| matches!(a, Action::DropPaths { .. }));
        if dropped || !DragAndDrop::has_payload_of_type::<DragPaths>(ctx) {
            for p in self.tree_drag.end(dropped) {
                self.tree_open.remove(&p);
            }
            return;
        }
        let Some(p) = self.tree_drag.hover(under, Instant::now()) else { return };
        if crate::tab::is_virtual(&p) {
            self.tree_drag.answer(&p, true);
            self.tree_open.insert(p);
        } else {
            // Önbellek kilitli klasörü boş klasörden ayırmaz, şifresi okurken denetlensin
            self.subdirs.remove(&p);
            self.subdirs_cached(&p);
        }
    }

    /// Alt klasörler; henüz okunmadıysa okumayı başlatır ve şimdilik boş döner
    pub(super) fn subdirs_cached(&mut self, dir: &Path) -> Arc<[PathBuf]> {
        if let Some(v) = self.subdirs.get(dir) {
            return v.clone();
        }
        if self.subdirs_pending.insert(dir.to_path_buf()) {
            let (dir, hidden, tx, ctx) = (dir.to_path_buf(), self.show_hidden, self.subdirs_tx.clone(), self.ctx.clone());
            std::thread::spawn(move || {
                let _ = tx.send(read_subdirs(dir, hidden));
                ctx.request_repaint();
            });
        }
        Arc::from([])
    }

    pub(super) fn poll_subdirs(&mut self) {
        while let Ok(read) = self.subdirs_rx.try_recv() {
            self.subdirs_pending.remove(&read.dir);
            let expanded = self.tree_expanded.take_if(|(_, p)| *p == read.dir).map(|(tab, _)| tab);
            if read.locked {
                self.tree_open.remove(&read.dir);
                if expanded == Some(self.tab().id) && matches!(self.dialog, Dialog::None) {
                    self.apply(Action::Navigate(read.dir.clone()));
                }
            }
            // Kilitli, boş ya da okunamayan klasörün listesi boş gelir, düğüm kapalı kalır
            if self.tree_drag.answer(&read.dir, !read.dirs.is_empty()) {
                self.tree_open.insert(read.dir.clone());
            }
            // Gizli öğe ayarı bu arada değiştiyse sonuç eskidir; bir sonraki istekte yeniden okunur
            if read.hidden == self.show_hidden {
                self.subdirs.insert(read.dir, read.dirs.into());
            }
        }
    }

    /// Klasör şifreleri değişti: süren okumalar eski kilitlere göre yapıldığından kanal da yenilenir
    pub(super) fn reset_subdirs(&mut self) {
        self.subdirs.clear();
        self.subdirs_pending.clear();
        (self.subdirs_tx, self.subdirs_rx) = std::sync::mpsc::channel();
    }

    /// Gezinti bölmesi satırı (Explorer ölçüleri: 24 px yükseklik; açma oku, ikon, ad, sağda iğne).
    /// Dönüş: (satır yanıtı, ok tıklandı mı)
    #[allow(clippy::too_many_arguments)]
    pub(super) fn nav_row(&mut self, ui: &mut egui::Ui, depth: usize, expand: Option<bool>, icon: &Path, label: &str, selected: bool, pinned: bool) -> (egui::Response, bool) {
        let p = pal_of(ui);
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::click());
        let painter = ui.painter().clone();
        let bg = rect.shrink2(egui::vec2(3.0, 0.0));
        if selected {
            painter.rect_filled(bg, 4.0, p.nav_sel);
        } else if resp.hovered() {
            painter.rect_filled(bg, 4.0, p.hover);
        }
        let x0 = rect.left() + 16.0 * depth as f32;
        let mut toggled = false;
        if let Some(open) = expand {
            let cr = Rect::from_center_size(egui::pos2(x0 + 13.0, rect.center().y), egui::vec2(18.0, 24.0));
            let r = ui.interact(cr, ui.id().with(("nav_tog", icon, depth)), Sense::click());
            toggled = r.clicked();
            let c = if r.hovered() { p.text } else { p.weak };
            painter.text(cr.center(), Align2::CENTER_CENTER, if open { g::CHEVRON_DOWN } else { g::CHEVRON_RIGHT }, fluent_font(9.0), c);
        }
        let icon_rect = Rect::from_center_size(egui::pos2(x0 + 34.0, rect.center().y), Vec2::splat(16.0));
        draw_icon(&painter, &mut self.images, icon, true, "", icon_rect);
        let right = if pinned { rect.right() - 24.0 } else { rect.right() - 6.0 };
        let mut job = egui::text::LayoutJob::simple_singleline(label.to_string(), egui::FontId::proportional(14.0), p.text);
        job.wrap = egui::text::TextWrapping::truncate_at_width((right - (x0 + 46.0)).max(10.0));
        let galley = painter.layout_job(job);
        painter.galley(egui::pos2(x0 + 46.0, rect.center().y - galley.size().y / 2.0), galley, p.text);
        if pinned {
            painter.text(egui::pos2(rect.right() - 14.0, rect.center().y), Align2::CENTER_CENTER, g::PIN, fluent_font(12.0), p.weak);
        }
        (resp, toggled)
    }

    pub(super) fn tree_node(&mut self, ui: &mut egui::Ui, depth: usize, path: &Path, label: &str, actions: &mut Vec<Action>) {
        let current = self.tabs[self.active].path.clone();
        let accent = self.accent;
        let open = self.tree_open.contains(path);
        let (r, toggled) = self.nav_row(ui, depth, Some(open), path, label, current == path, false);
        if toggled || r.double_clicked() {
            if open {
                self.tree_open.remove(path);
            } else {
                // Kilitli klasörün listesi de boş saklanır; şifre kalkmış olabilir, yeniden okunsun
                if self.subdirs.get(path).is_some_and(|v| v.is_empty()) {
                    self.subdirs.remove(path);
                }
                // Satıra tıklandıysa gezinme zaten isteniyor
                self.tree_expanded = (!r.clicked() && !self.subdirs.contains_key(path)).then(|| (self.tabs[self.active].id, path.to_path_buf()));
                self.tree_open.insert(path.to_path_buf());
            }
        }
        if r.clicked() {
            actions.push(Action::Navigate(path.to_path_buf()));
        }
        if r.middle_clicked() {
            actions.push(Action::NewTab(path.to_path_buf()));
        }
        drop_target(ui, &r, path, accent, actions);
        self.note_tree_hover(&r, path, open);
        let p = path.to_path_buf();
        r.on_hover_text(path.display().to_string()).context_menu(|ui| {
            if ui.button(crate::i18n::t("Aç")).clicked() {
                actions.push(Action::Navigate(p.clone()));
                ui.close_menu();
            }
            if ui.button(crate::i18n::t("Yeni sekmede aç")).clicked() {
                actions.push(Action::NewTab(p.clone()));
                ui.close_menu();
            }
            if ui.button(crate::i18n::t("Hızlı erişime sabitle")).clicked() {
                actions.push(Action::AddBookmark(p.clone()));
                ui.close_menu();
            }
            menu_action(ui, actions, "", "Klasör şifresi…", Action::FolderPassword(p.clone()));
            if ui.button(crate::i18n::t("Özellikler")).clicked() {
                actions.push(Action::Properties(p.clone()));
                ui.close_menu();
            }
        });
        if open {
            let children = self.subdirs_cached(path);
            for c in children.iter().take(2000) {
                let l = path_label(c);
                self.tree_node(ui, depth + 1, c, &l, actions);
            }
        }
    }

    pub(super) fn sidebar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let accent = self.accent;
        let current = self.tabs[self.active].path.clone();
        let line = pal_of(ui).line;
        let separator = |ui: &mut egui::Ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 23.0), Sense::hover());
            ui.painter().hline(r.left() + 12.0..=r.right() - 12.0, r.center().y, Stroke::new(1.0_f32, line));
        };
        let mut out = egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(4.0);
            let (r, _) = self.nav_row(ui, 0, None, Path::new(HOME_SHELL), crate::i18n::t("Giriş"), current.as_os_str().is_empty(), false);
            if r.clicked() {
                actions.push(Action::Navigate(PathBuf::new()));
            }
            separator(ui);

            // Hızlı erişim: sabitlenmiş klasörler (iğneli) + sık kullanılanlar
            let mut items: Vec<(PathBuf, String, bool)> = self.known.iter().map(|(_, n, p)| (p.clone(), n.to_string(), true)).collect();
            for b in &self.bookmarks {
                items.push((b.clone(), path_label(b), true));
            }
            let frequent: Vec<PathBuf> = self
                .recent
                .iter()
                .filter(|p| !crate::tab::is_virtual(p) && p.parent().is_some() && !items.iter().any(|(q, _, _)| q == *p) && Some(*p) != dirs::home_dir().as_ref())
                .take(4)
                .cloned()
                .collect();
            items.extend(frequent.into_iter().map(|p| {
                let n = path_label(&p);
                (p, n, false)
            }));
            let pinned_bookmarks = self.bookmarks.clone();
            for (p, name, pinned) in items {
                let (r, _) = self.nav_row(ui, 0, None, &p, &name, current == p, pinned);
                if r.clicked() {
                    actions.push(Action::Navigate(p.clone()));
                }
                if r.middle_clicked() {
                    actions.push(Action::NewTab(p.clone()));
                }
                drop_target(ui, &r, &p, accent, actions);
                let is_bookmark = pinned_bookmarks.contains(&p);
                r.on_hover_text(p.display().to_string()).context_menu(|ui| {
                    if ui.button(crate::i18n::t("Yeni sekmede aç")).clicked() {
                        actions.push(Action::NewTab(p.clone()));
                        ui.close_menu();
                    }
                    if is_bookmark {
                        if ui.button(crate::i18n::t("Hızlı erişimden kaldır")).clicked() {
                            actions.push(Action::RemoveBookmark(p.clone()));
                            ui.close_menu();
                        }
                    } else if !pinned {
                        if ui.button(crate::i18n::t("Hızlı erişime sabitle")).clicked() {
                            actions.push(Action::AddBookmark(p.clone()));
                            ui.close_menu();
                        }
                    }
                    if ui.button(crate::i18n::t("Özellikler")).clicked() {
                        actions.push(Action::Properties(p.clone()));
                        ui.close_menu();
                    }
                });
            }
            separator(ui);

            let pc = PathBuf::from(THIS_PC);
            let open = self.tree_open.contains(&pc);
            let (r, toggled) = self.nav_row(ui, 0, Some(open), &pc, crate::i18n::t("Bu bilgisayar"), current == pc, false);
            self.note_tree_hover(&r, &pc, open);
            if toggled || r.double_clicked() {
                if open {
                    self.tree_open.remove(&pc);
                } else {
                    self.tree_open.insert(pc.clone());
                }
            }
            if r.clicked() {
                actions.push(Action::Navigate(pc.clone()));
            }
            if r.middle_clicked() {
                actions.push(Action::NewTab(pc.clone()));
            }
            if NATIVE_MENU && r.secondary_clicked() && ui.input(|i| i.modifiers.shift) {
                actions.push(Action::NativeMenu { path: pc.clone(), extended: true });
            } else {
                let mut toggle = false;
                r.context_menu(|ui| toggle = pc_menu(ui, Some(open), actions));
                if toggle {
                    if open {
                        self.tree_open.remove(&pc);
                    } else {
                        self.tree_open.insert(pc.clone());
                    }
                }
            }
            if open {
                let drives = self.drives.lock().unwrap().clone();
                for d in drives {
                    self.tree_node(ui, 1, &d.root, &d.label, actions);
                }
            }
            if cfg!(windows) {
                let (r, toggled) = self.nav_row(ui, 0, Some(false), Path::new(NETWORK_SHELL), crate::i18n::t("Ağ"), false, false);
                if r.clicked() || toggled {
                    let _ = std::process::Command::new("explorer.exe").arg(format!("shell:{NETWORK_SHELL}")).spawn();
                }
                r.on_hover_text(crate::i18n::t("Ağ, Windows Dosya Gezgini'nde açılır"));
            }
            ui.add_space(8.0);
        });
        // Dosya sürüklenirken kenarda kendiliğinden kayar
        let shown = out.inner_rect;
        let pointer = ui.input(|i| i.pointer.latest_pos()).filter(|&p| shown.contains(p));
        if let Some(p) = pointer.filter(|_| DragAndDrop::has_payload_of_type::<DragPaths>(ui.ctx())) {
            let dt = ui.input(|i| i.stable_dt).min(0.05);
            let max = (out.content_size.y - shown.height()).max(0.0);
            out.state.offset.y = (out.state.offset.y + edge_speed(p.y, shown.y_range(), 36.0) * dt).clamp(0.0, max);
            out.state.store(ui.ctx(), out.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_opens_a_tree_node_after_a_pause() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let (a, b) = (PathBuf::from("a"), PathBuf::from("b"));
        let mut d = TreeDrag::default();
        assert_eq!(d.hover(Some(a.clone()), at(0)), None);
        assert_eq!(d.hover(Some(a.clone()), at(699)), None);
        // Başka düğüme geçince ya da ağaçtan çıkınca süre baştan başlar
        assert_eq!(d.hover(Some(b.clone()), at(700)), None);
        assert_eq!(d.hover(None, at(1300)), None);
        assert_eq!(d.hover(Some(b.clone()), at(1400)), None);
        assert_eq!(d.hover(Some(b.clone()), at(2099)), None);
        assert_eq!(d.hover(Some(b.clone()), at(2100)), Some(b.clone()));
        assert_eq!(d.hover(Some(b.clone()), at(9000)), None);
        assert!(!d.answer(&a, true));
        assert!(d.answer(&b, true));
        assert_eq!(d.end(false), [b.clone()]);
        assert!(d.end(false).is_empty());
    }

    #[test]
    fn dragging_keeps_locked_nodes_closed_and_dropped_ones_open() {
        let t0 = Instant::now();
        let later = t0 + SPRING_DELAY;
        let a = PathBuf::from("a");
        let mut d = TreeDrag::default();
        d.hover(Some(a.clone()), t0);
        assert_eq!(d.hover(Some(a.clone()), later), Some(a.clone()));
        assert!(!d.answer(&a, false));
        assert!(d.hover(Some(a.clone()), later + SPRING_DELAY).is_none());
        assert!(d.end(false).is_empty());

        d.hover(Some(a.clone()), t0);
        d.hover(Some(a.clone()), later);
        assert!(d.answer(&a, true));
        assert!(d.end(true).is_empty());
        // Okuma sürükleme bittikten sonra gelirse düğüm açılmaz
        d.hover(Some(a.clone()), t0);
        d.hover(Some(a.clone()), later);
        d.end(false);
        assert!(!d.answer(&a, true));
    }

    #[test]
    fn locked_folder_lists_no_subdirs() {
        let root = std::env::temp_dir().join(format!("swift-explorer-subdirs-{}", std::process::id()));
        std::fs::create_dir_all(root.join("gizli/alt")).unwrap();
        let read = read_subdirs(root.join("gizli"), true);
        assert_eq!((read.locked, read.dirs), (false, vec![root.join("gizli/alt")]));
        folder_lock::create(&root.join("gizli"), "parola").unwrap();
        for dir in ["gizli", "gizli/alt"] {
            let read = read_subdirs(root.join(dir), true);
            assert!(read.locked && read.dirs.is_empty(), "{dir}");
        }
        let missing = read_subdirs(root.join("yok"), true);
        assert!(!missing.locked && missing.dirs.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }
}
