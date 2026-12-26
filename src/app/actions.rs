//! Eylemlerin uygulanması, dosya işleri ve geri alma

use super::*;

pub(crate) fn valid_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty() && !n.chars().any(|c| "\\/:*?\"<>|".contains(c)) && n != "." && n != ".."
}

/// %ORTAM% değişkenleri, ~ ve kabuk kısayolları (shell:downloads vb.)
pub(super) fn expand_path(s: &str) -> PathBuf {
    let lower = s.to_lowercase();
    let shortcut = match lower.as_str() {
        "shell:desktop" | "masaüstü" | "desktop" => dirs::desktop_dir(),
        "shell:downloads" | "indirilenler" | "downloads" => dirs::download_dir(),
        "shell:personal" | "belgeler" | "documents" => dirs::document_dir(),
        "shell:my pictures" | "resimler" | "pictures" => dirs::picture_dir(),
        "shell:appdata" => dirs::config_dir(),
        "shell:local appdata" => dirs::data_local_dir(),
        "shell:profile" => dirs::home_dir(),
        "giriş" | "home" | "" => Some(PathBuf::new()),
        _ => None,
    };
    if let Some(p) = shortcut {
        return p;
    }
    let mut out = String::new();
    let mut rest = s;
    while let Some(a) = rest.find('%') {
        out.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        match after.find('%') {
            Some(b) => {
                let var = &after[..b];
                out.push_str(&std::env::var(var).unwrap_or_else(|_| format!("%{var}%")));
                rest = &after[b + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    if let Some(r) = out.strip_prefix('~') {
        if let Some(h) = dirs::home_dir() {
            return normalize(&PathBuf::from(format!("{}{}", h.display(), r)));
        }
    }
    normalize(Path::new(&out))
}

impl App {
    pub(super) fn toast(&mut self, msg: impl Into<String>, error: bool) {
        self.push_toast(Toast::new(msg.into(), error));
    }

    pub(super) fn mark_views_dirty(&mut self) {
        for t in &mut self.tabs {
            t.view_dirty = true;
        }
    }

    fn saved_look(&self, path: &Path) -> Look {
        self.folder_looks.get(path).unwrap_or(self.default_look)
    }

    /// Etkin sekmenin gittiği yerin görünümü, komutlar bunu değiştirir
    pub(super) fn look(&self) -> Look {
        self.tabs[self.active].look(|p| self.saved_look(p))
    }

    /// Etkin sekmede çizilen listenin görünümü
    pub(super) fn shown_look(&self) -> Look {
        self.tabs[self.active].shown_look(|p| self.saved_look(p))
    }

    /// Klasörde seçilen görünüm klasöre kaydedilir. Giriş ve Bu bilgisayar'da seçilen, kaydı
    /// olmayan bütün klasörlerin varsayılanı olur.
    pub(super) fn set_look(&mut self, look: Look) {
        let old = self.look();
        let t = &mut self.tabs[self.active];
        // Okunmamış sekmenin klasörü şifreli olabilir, henüz bilinmiyor
        if t.is_lazy() {
            return;
        }
        if let Some(s) = &mut t.search {
            s.look = Some(look);
        } else if t.is_home() {
            self.default_look = look;
        } else if !t.folder_access.is_empty() {
            t.look = Some(look);
        } else {
            self.folder_looks.set(&t.path, look, self.default_look, unix_now());
        }
        if (old.sort, old.asc) != (look.sort, look.asc) {
            self.mark_views_dirty();
        }
    }

    pub(super) fn reload_active(&mut self, select: Option<PathBuf>) {
        let ctx = self.ctx.clone();
        let t = self.tab();
        if select.is_some() {
            t.select_after_load = select;
        }
        t.load(false, &ctx);
    }

    pub(super) fn apply(&mut self, action: Action) {
        if matches!(self.dialog, Dialog::FolderPassword(_)) {
            return;
        }
        let tab = self.tab().id;
        self.request(tab, action, Vec::new());
    }

    /// Yolu sorulmuş eylemi etkin sekmede uygular. `access`: gidilen yerin doğrulanmış şifreleri,
    /// `is_file`: yol bir dosya
    pub(super) fn perform(&mut self, action: Action, access: Vec<FolderLock>, is_file: bool) {
        let ctx = self.ctx.clone();
        let t = &self.tabs[self.active];
        let busy_here = t.is_home() || t.search.is_some() || t.is_lazy();
        match action {
            Action::Navigate(p) if is_file => {
                let _ = open::that_detached(&p);
            }
            Action::Navigate(p) | Action::OpenEntry(p, true) => {
                self.renaming = None;
                self.images.drop_pending();
                self.tab().navigate(p, true, &ctx);
                self.tab().folder_access = access;
            }
            Action::OpenEntry(p, false) => {
                if let Err(e) = open::that_detached(&p) {
                    self.toast(crate::i18n::tf("Açılamadı: {}", &[&e]), true);
                }
            }
            Action::OpenSelected => {
                let sel: Vec<(PathBuf, bool)> = self.tab().selected_entries().iter().map(|e| (e.path.clone(), e.is_dir)).collect();
                if let [(p, is_dir)] = sel.as_slice() {
                    self.apply(Action::OpenEntry(p.clone(), *is_dir));
                } else {
                    for (p, is_dir) in sel.into_iter().take(32) {
                        if is_dir {
                            self.tabs.push(Tab::new_lazy(p));
                        } else {
                            self.apply(Action::OpenEntry(p, false));
                        }
                    }
                }
            }
            Action::Up => {
                self.renaming = None;
                let navigates = self.tab().up_target().is_some();
                self.tab().go_up(&ctx);
                if navigates {
                    self.tab().folder_access = access;
                }
            }
            Action::Back => {
                if !self.tab().back.is_empty() {
                    self.renaming = None;
                    self.tab().go_back(&ctx);
                    self.tab().folder_access = access;
                }
            }
            Action::Forward => {
                if !self.tab().forward.is_empty() {
                    self.renaming = None;
                    self.tab().go_forward(&ctx);
                    self.tab().folder_access = access;
                }
            }
            Action::Refresh => {
                self.subdirs.clear();
                self.git_branch = (PathBuf::new(), None);
                let t = self.tab();
                if t.is_lazy() {
                    self.apply(Action::LoadTab);
                } else if t.search.is_none() {
                    t.refresh(&ctx);
                }
                self.refresh_drives();
            }
            Action::NewTab(p) => {
                if folder_lock::is_marker(&p) {
                    return;
                }
                self.tabs.push(Tab::new_lazy(p));
                self.active = self.tabs.len() - 1;
                self.apply(Action::LoadTab);
            }
            Action::LoadTab => {
                if self.tab().is_lazy() {
                    self.tab().ensure_loaded(&ctx);
                    self.tab().folder_access = access;
                }
            }
            Action::NewWindow => {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).arg(&self.tabs[self.active].path).spawn();
                }
            }
            Action::CloseTab(i) => {
                if self.tabs.len() > 1 {
                    self.tabs[i].cancel_search();
                    let closed = self.tabs.remove(i);
                    remember_closed(&mut self.closed_tabs, closed.path, i);
                    if let Some(p) = &mut self.split {
                        if p.contains(&i) {
                            self.split = None;
                        } else {
                            p.iter_mut().filter(|x| **x > i).for_each(|x| *x -= 1);
                        }
                    }
                    if self.active >= self.tabs.len() || self.active > i {
                        self.active = self.active.saturating_sub(1).min(self.tabs.len() - 1);
                    }
                } else {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Action::ReopenTab => {
                if let Some((path, i)) = self.closed_tabs.pop() {
                    // Şifre denetimi yükleme sırasında yapılır; o zamana dek sekme boş durur
                    let i = insert_tab(&mut self.tabs, &mut self.split, i, Tab::new_lazy(path));
                    self.active = i;
                    self.renaming = None;
                    self.apply(Action::LoadTab);
                }
            }
            Action::Copy | Action::Cut => {
                let cut = matches!(action, Action::Cut);
                let paths = self.tab().selected_paths();
                if paths.is_empty() {
                    return;
                }
                win::clipboard_set_files(&paths, cut);
                #[cfg(not(windows))]
                self.ctx.copy_text(win::files_as_text(&paths));
                let n = paths.len();
                self.cut_paths = if cut { paths.iter().cloned().collect() } else { Default::default() };
                self.clipboard = Some((paths, cut));
                self.toast(crate::i18n::tf("{} öğe {} — yapıştırmak için Ctrl+V", &[&n, &if cut { crate::i18n::t("kesildi") } else { crate::i18n::t("kopyalandı") }]), false);
            }
            Action::Paste => {
                if busy_here {
                    return;
                }
                let dest = self.tab().path.clone();
                self.apply(Action::PasteInto(dest));
            }
            Action::PasteInto(dest) => {
                let (files, cut) = match (win::clipboard_get_files(), &self.clipboard) {
                    (Some((os, os_cut)), Some((mine, my_cut))) if &os == mine => (os, *my_cut || os_cut),
                    (Some((os, os_cut)), _) => (os, os_cut),
                    (None, Some((mine, my_cut))) if !cfg!(windows) => (mine.clone(), *my_cut),
                    (None, _) => {
                        self.toast(crate::i18n::t("Panoda yapıştırılacak dosya yok"), false);
                        return;
                    }
                };
                self.start_transfer(files, dest, cut);
                if cut {
                    self.clipboard = None;
                }
            }
            Action::DropPaths { paths, target, ctrl, shift } => {
                let paths: Vec<PathBuf> =
                    paths.into_iter().filter(|p| p.parent() != Some(target.as_path()) && *p != target && !target.starts_with(p)).collect();
                if paths.is_empty() || target.as_os_str().is_empty() {
                    return;
                }
                // Explorer kuralı: aynı sürücüde taşı, farklı sürücüde kopyala; Ctrl kopyala, Shift taşı
                let cut = if ctrl { Some(false) } else if shift { Some(true) } else { None };
                self.check_transfer(paths, target, cut);
            }
            Action::Delete { permanent } => {
                if self.tab().is_home() {
                    return;
                }
                let paths = self.tab().selected_paths();
                if paths.is_empty() {
                    return;
                }
                if permanent {
                    self.dialog = Dialog::ConfirmDelete { paths };
                } else {
                    self.push_job(fsutil::spawn_delete(paths, false, ctx), true);
                }
            }
            Action::Rename => {
                let sel = self.tab().selected_entries();
                if sel.len() > 1 {
                    let items = sel.iter().map(|e| crate::rename::Item { path: e.path.clone(), is_dir: e.is_dir, modified: e.modified }).collect();
                    self.dialog = Dialog::BatchRename { items, rule: crate::rename::Rule { start: 1, digits: 1, ..Default::default() }, names: None };
                } else if let Some(e) = sel.first() {
                    self.renaming = Some(Renaming { path: e.path.clone(), text: e.name.clone(), first: true });
                }
            }
            Action::Extract(p) => {
                let job = crate::archive::spawn_extract(p, ctx.clone());
                self.push_job(job, true);
            }
            Action::Compress => {
                let paths = self.tab().selected_paths();
                if !paths.is_empty() && !busy_here {
                    let job = crate::archive::spawn_compress(paths, ctx.clone());
                    self.push_job(job, true);
                }
            }
            Action::ShellInvoke(id) => {
                if let Some(hwnd) = self.hwnd {
                    self.shell_menu.invoke(hwnd, id);
                }
            }
            Action::EditShellMenu => {
                let items = self.shell_menu.entries().iter().map(|e| (e.key.clone(), e.text.clone())).collect();
                self.dialog = Dialog::ShellItems(items);
            }
            Action::ToggleSplit => {
                if self.split.take().is_none() {
                    let p = self.tabs[self.active].path.clone();
                    let t = Tab::new_lazy(p);
                    let id = t.id;
                    self.tabs.push(t);
                    self.split = Some([self.active, self.tabs.len() - 1]);
                    self.focus = 0;
                    self.request(id, Action::LoadTab, Vec::new());
                }
            }
            Action::ToOtherPane { cut } => {
                if let Some(p) = self.split {
                    let dest = self.tabs[p[1 - self.focus]].path.clone();
                    let files = self.tab().selected_paths();
                    if !files.is_empty() && !crate::tab::is_virtual(&dest) {
                        self.start_transfer(files, dest, cut);
                    }
                }
            }
            Action::NewFolder => self.create_new(true),
            Action::NewFile => self.create_new(false),
            Action::SelectAll => {
                let t = self.tab();
                t.selection = t.view.iter().copied().collect();
            }
            Action::SelectNone => self.tab().selection.clear(),
            Action::InvertSelection => {
                let t = self.tab();
                t.selection = t.view.iter().copied().filter(|i| !t.selection.contains(i)).collect();
            }
            Action::CopyPath => {
                let paths = self.tab().selected_paths();
                let text = if paths.is_empty() {
                    self.tab().path.to_string_lossy().into_owned()
                } else {
                    paths.iter().map(|p| format!("\"{}\"", p.display())).collect::<Vec<_>>().join("\r\n")
                };
                ctx.copy_text(text);
                self.toast(crate::i18n::t("Yol panoya kopyalandı"), false);
            }
            Action::Terminal(p) => {
                win::open_terminal(&p);
            }
            Action::RunTerminal { name, args, dir } => {
                if !win::run_terminal(&name, &args, &dir) {
                    self.toast(crate::i18n::tf("{} başlatılamadı", &[&name]), true);
                }
            }
            // Windows'un kendi penceresi: Güvenlik, Uyumluluk, Önceki Sürümler gibi sekmeler orada
            #[cfg(windows)]
            Action::Properties(p) => win::show_properties(&p),
            #[cfg(not(windows))]
            Action::Properties(p) => {
                // Seçili öğelerden biri için istendiyse hepsinin toplamı gösterilir
                let mut paths = self.tab().selected_paths();
                if !paths.contains(&p) {
                    paths = vec![p];
                }
                let entry = self.tab().entries.iter().find(|e| paths.len() == 1 && e.path == paths[0]).cloned();
                let tn = match entry {
                    Some(e) => type_name_cached(&mut self.type_names, &e),
                    None => crate::i18n::t(if paths.first().is_some_and(|p| p.is_dir()) { "Dosya klasörü" } else { "Dosya" }).into(),
                };
                match crate::properties::Properties::new(paths, tn, &ctx) {
                    Some(pr) => self.dialog = Dialog::Properties(Box::new(pr)),
                    None => self.toast(crate::i18n::t("Özellikler gösterilemedi"), true),
                }
            }
            Action::ShowInExplorer(p) => win::show_in_explorer(&p),
            Action::OpenWith(p) => win::open_with(&p),
            Action::ShellMenu { extended } => {
                let mut paths = self.tab().selected_paths();
                if paths.is_empty() && !self.tab().is_home() {
                    paths = vec![self.tab().path.clone()];
                }
                if let (Some(hwnd), false) = (self.hwnd, paths.is_empty()) {
                    if let MenuResult::Rename = shell::context_menu(hwnd, &paths, extended) {
                        self.apply(Action::Rename);
                    }
                    // Menü kendi mesaj döngüsünü çalıştırdı; egui'deki basılı fare durumunu sıfırla
                    self.inject_release = ctx.input(|i| i.pointer.latest_pos());
                }
            }
            Action::NativeMenu { path, extended } => {
                if let Some(hwnd) = self.hwnd {
                    shell::context_menu(hwnd, &[path], extended);
                    self.inject_release = ctx.input(|i| i.pointer.latest_pos());
                }
            }
            #[cfg(windows)]
            Action::System(tool) => match tool {
                SysTool::Manage => win::shell_open("compmgmt.msc"),
                SysTool::MapDrive => win::network_drive_dialog(false),
                SysTool::DisconnectDrive => win::network_drive_dialog(true),
                // Windows 11'de Bu bilgisayar > Özellikler de Ayarlar'daki Hakkında sayfasını açıyor
                SysTool::About => win::shell_open("ms-settings:about"),
            },
            #[cfg(not(windows))]
            Action::System(_) => {}
            Action::CalcSize => {
                let mut dirs: Vec<PathBuf> = self.tab().selected_entries().iter().filter(|e| e.is_dir).map(|e| e.path.clone()).collect();
                if dirs.is_empty() && !self.tab().is_leaving() {
                    let t = self.tab();
                    dirs = t.view.iter().map(|&i| &t.entries[i]).filter(|e| e.is_dir).map(|e| e.path.clone()).collect();
                }
                if !dirs.is_empty() {
                    let sizes = self.dir_sizes.clone();
                    self.push_job(fsutil::spawn_sizes(dirs, sizes, ctx), false);
                }
            }
            Action::FolderPassword(p) => {
                let p = normalize(&p);
                if !crate::tab::is_virtual(&p) && !is_file {
                    let mode = access.into_iter().next().map_or(FolderPasswordMode::Set, FolderPasswordMode::Remove);
                    self.dialog = Dialog::FolderPassword(Box::new(FolderPasswordDialog::new(p, mode)));
                }
            }
            Action::AddBookmark(p) => {
                if !p.as_os_str().is_empty() && !self.bookmarks.contains(&p) {
                    self.bookmarks.push(p);
                    self.save_config();
                    self.toast(crate::i18n::t("Hızlı erişime sabitlendi"), false);
                }
            }
            Action::RemoveBookmark(p) => {
                self.bookmarks.retain(|b| b != &p);
                self.save_config();
            }
            Action::StartSearch => {
                self.renaming = None;
                let roots = if self.tab().is_pc() { self.drives.lock().unwrap().iter().map(|d| d.root.clone()).collect() } else { vec![self.tab().path.clone()] };
                self.tab().start_search(roots, &ctx);
            }
            Action::ExitSearch => self.tab().exit_search(&ctx),
            Action::Sort(k) => {
                let old = self.look();
                let asc = if old.sort == k { !old.asc } else { k == SortKey::Name || k == SortKey::Type };
                self.set_look(Look { sort: k, asc, ..old });
            }
            Action::SetView(l) => {
                self.set_look(Look { view: l.min(VIEW_LEVELS.len() - 1), ..self.look() });
                self.tab().scroll_to_cursor = true;
            }
            Action::Undo => self.run_history(false),
            Action::Redo => self.run_history(true),
        }
    }
}
