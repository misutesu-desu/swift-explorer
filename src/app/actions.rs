//! Eylemlerin uygulanması, dosya işleri ve geri alma

use super::*;

pub(crate) fn valid_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty() && !n.chars().any(|c| "\\/:*?\"<>|".contains(c)) && n != "." && n != ".."
}

#[cfg(not(windows))]
pub(super) fn same_volume(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let dev = |p: &Path| p.ancestors().find_map(|x| std::fs::metadata(x).ok()).map(|m| m.dev());
    dev(a) == dev(b)
}

#[cfg(windows)]
pub(super) fn same_volume(a: &Path, b: &Path) -> bool {
    let root = |p: &Path| p.components().next().map(|c| c.as_os_str().to_string_lossy().to_uppercase());
    root(a) == root(b)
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
        self.toasts.push((msg.into(), Instant::now(), error));
    }

    pub(super) fn mark_views_dirty(&mut self) {
        for t in &mut self.tabs {
            t.view_dirty = true;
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

    /// Yapıştırma/bırakma: çakışma varsa sor, yoksa başlat.
    pub(super) fn start_transfer(&mut self, files: Vec<PathBuf>, dest: PathBuf, cut: bool) {
        if dest.as_os_str().is_empty() {
            return;
        }
        let names = fsutil::conflicts(&files, &dest);
        if names.is_empty() {
            let ctx = self.ctx.clone();
            self.push_job(fsutil::spawn_transfer(files, dest, cut, Conflict::KeepBoth, ctx), true);
        } else {
            self.dialog = Dialog::Conflict { files, dest, cut, names };
        }
    }

    /// Kilidi kalkan öğeleri ilk hangi iş için seçildilerse onunla yeniden dener
    pub(super) fn retry_locked(&mut self, items: Vec<(PathBuf, Retry)>) {
        let mut kinds: Vec<Retry> = Vec::new();
        for (_, r) in &items {
            if !kinds.contains(r) {
                kinds.push(r.clone());
            }
        }
        for kind in kinds {
            let paths: Vec<PathBuf> = items.iter().filter(|(_, r)| *r == kind).map(|(p, _)| p.clone()).collect();
            let ctx = self.ctx.clone();
            match kind {
                Retry::Delete { permanent } => self.push_job(fsutil::spawn_delete(paths, permanent, ctx), false),
                Retry::RemoveSource => self.push_job(fsutil::spawn_delete(paths, true, ctx), false),
                Retry::Transfer { dest, cut } => self.start_transfer(paths, dest, cut),
            }
        }
    }

    pub(super) fn create_new(&mut self, folder: bool) {
        let t = &self.tabs[self.active];
        if t.is_home() || t.search.is_some() {
            return;
        }
        let dir = t.path.clone();
        let base = if folder { crate::i18n::t("Yeni klasör") } else { crate::i18n::t("Yeni Metin Belgesi.txt") };
        let target = fsutil::unique_destination(&dir, base, folder);
        let r = if folder {
            std::fs::create_dir(&target)
        } else {
            std::fs::OpenOptions::new().write(true).create_new(true).open(&target).map(|_| ())
        };
        match r {
            Ok(()) => {
                self.undo.push(UndoOp::Created(target.clone()));
                self.tab().rename_after_load = Some(target.clone());
                self.reload_active(Some(target));
            }
            Err(e) => self.toast(crate::i18n::tf("Oluşturulamadı: {}", &[&e]), true),
        }
    }

    pub(super) fn commit_rename(&mut self, path: PathBuf, text: String) {
        let text = text.trim().to_string();
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else { return };
        if text == name || text.is_empty() {
            return;
        }
        if !valid_name(&text) {
            self.toast(crate::i18n::t("Ad şu karakterleri içeremez: \\ / : * ? \" < > |"), true);
            return;
        }
        let target = path.with_file_name(&text);
        // Yalnızca büyük/küçük harf farkı Windows'ta da çalışsın diye ayrı kontrol
        if target.exists() && !text.eq_ignore_ascii_case(&name) {
            self.toast(crate::i18n::tf("\"{}\" adında bir öğe zaten var", &[&text]), true);
            return;
        }
        match std::fs::rename(&path, &target) {
            Ok(()) => {
                self.undo.push(UndoOp::Rename { from: path, to: target.clone() });
                self.reload_active(Some(target));
            }
            Err(e) => self.toast(crate::i18n::tf("Yeniden adlandırılamadı: {}", &[&e]), true),
        }
    }

    pub(super) fn do_undo(&mut self) {
        let Some(op) = self.undo.pop() else {
            self.toast(crate::i18n::t("Geri alınacak bir işlem yok"), false);
            return;
        };
        let ctx = self.ctx.clone();
        match op {
            UndoOp::Rename { from, to } => match std::fs::rename(&to, &from) {
                Ok(()) => {
                    self.toast(crate::i18n::t("Yeniden adlandırma geri alındı"), false);
                    self.reload_active(Some(from));
                }
                Err(e) => self.toast(crate::i18n::tf("Geri alınamadı: {}", &[&e]), true),
            },
            UndoOp::Created(p) => {
                self.push_job(fsutil::spawn_delete(vec![p], false, ctx), false);
                self.toast(crate::i18n::t("Oluşturma geri alındı"), false);
            }
            UndoOp::Moved(pairs) => {
                let mut failed: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
                for (src, dst) in pairs {
                    // Birleştirilerek taşınmışsa kaynak klasör silinmiştir
                    if let Some(parent) = src.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    if std::fs::rename(&dst, &src).is_err() {
                        if let Some(parent) = src.parent() {
                            failed.entry(parent.to_path_buf()).or_default().push(dst);
                        }
                    }
                }
                for (parent, files) in failed {
                    self.push_job(fsutil::spawn_transfer(files, parent, true, Conflict::KeepBoth, ctx.clone()), false);
                }
                self.toast(crate::i18n::t("Taşıma geri alındı"), false);
            }
            UndoOp::Copied(dsts) => {
                self.push_job(fsutil::spawn_delete(dsts, false, ctx), false);
                self.toast(crate::i18n::t("Kopyalama geri alındı (kopyalar geri dönüşüm kutusuna)"), false);
            }
            UndoOp::Trashed(paths) => {
                self.push_job(fsutil::spawn_restore(paths, ctx), false);
            }
            UndoOp::Renamed(pairs) => {
                let back: Vec<(PathBuf, PathBuf)> = pairs.into_iter().map(|(from, to)| (to, from)).collect();
                match crate::rename::apply(&back) {
                    Ok(()) => {
                        self.toast(crate::i18n::t("Yeniden adlandırma geri alındı"), false);
                        self.reload_active(None);
                    }
                    Err(e) => self.toast(crate::i18n::tf("Geri alınamadı: {}", &[&e]), true),
                }
            }
        }
    }

    /// `undoable`: bittiğinde geri-al yığınına kaydedilsin mi (geri alma işlerinin kendisi kaydedilmez)
    pub(super) fn push_job(&mut self, job: Arc<Job>, undoable: bool) {
        if !undoable {
            self.silent_jobs.push(Arc::as_ptr(&job) as usize);
        }
        self.jobs.push(job);
    }

    pub(super) fn apply(&mut self, action: Action) {
        if matches!(self.dialog, Dialog::FolderPassword(_)) {
            return;
        }
        self.apply_with_folder_access(action, Vec::new());
    }

    pub(super) fn apply_with_folder_access(&mut self, action: Action, verified: Vec<FolderLock>) {
        let ctx = self.ctx.clone();
        if matches!(action, Action::LoadTab) {
            self.tab().request_load();
        }
        let t = &self.tabs[self.active];
        let busy_here = t.is_home() || t.search.is_some() || t.is_lazy();
        let destination = match &action {
            Action::Navigate(p) if crate::tab::is_virtual(p) || p.is_dir() => Some((p.clone(), false)),
            Action::Navigate(p) if p.is_file() => Some((p.clone(), true)),
            Action::OpenEntry(p, is_dir) => Some((p.clone(), !is_dir)),
            Action::OpenWith(p) => Some((p.clone(), p.is_file())),
            Action::NewTab(p) => Some((p.clone(), false)),
            Action::LoadTab if t.is_lazy() => Some((t.path.clone(), false)),
            Action::ToggleSplit if self.split.is_none() => Some((t.path.clone(), false)),
            Action::Up => t.up_target().map(|p| (p, false)),
            Action::Back => t.back.last().cloned().map(|p| (p, false)),
            Action::Forward => t.forward.last().cloned().map(|p| (p, false)),
            _ => None,
        };
        let access = if let Some((path, file)) = destination {
            if folder_lock::is_marker(&path) {
                return;
            }
            let locks = match folder_lock::required(&path) {
                Ok(locks) => locks,
                Err(e) => {
                    self.toast(crate::i18n::tf("Klasör şifresi denetlenemedi: {}", &[&e]), true);
                    return;
                }
            };
            if let Some(lock) = locks.iter().find(|lock| !(verified.contains(lock) || file && t.folder_access.contains(lock))) {
                let mode = FolderPasswordMode::Open { action, tab: self.active, verified, lock: lock.clone() };
                self.dialog = Dialog::FolderPassword(Box::new(FolderPasswordDialog::new(lock.folder.clone(), mode)));
                return;
            }
            locks
        } else {
            Vec::new()
        };
        match action {
            Action::Navigate(p) => {
                self.address_edit = None;
                self.renaming = None;
                self.images.drop_pending();
                if crate::tab::is_virtual(&p) || p.is_dir() {
                    self.tab().navigate(p, true, &ctx);
                    self.tab().folder_access = access;
                } else if p.is_file() {
                    let _ = open::that_detached(&p);
                } else {
                    self.toast(crate::i18n::tf("Windows \"{}\" öğesini bulamıyor. Adı doğru yazdığınızdan emin olun.", &[&p.display()]), true);
                }
            }
            Action::OpenEntry(p, is_dir) => {
                if is_dir {
                    self.renaming = None;
                    self.images.drop_pending();
                    self.tab().navigate(p, true, &ctx);
                    self.tab().folder_access = access;
                } else if let Err(e) = open::that_detached(&p) {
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
                    self.tab().go_back(&ctx);
                    self.tab().folder_access = access;
                }
            }
            Action::Forward => {
                if !self.tab().forward.is_empty() {
                    self.tab().go_forward(&ctx);
                    self.tab().folder_access = access;
                }
            }
            Action::Refresh => {
                self.subdirs.clear();
                self.git_branch.0 = PathBuf::new();
                let t = self.tab();
                if t.search.is_none() {
                    t.refresh_free_space(&ctx);
                    t.load(false, &ctx);
                }
                self.refresh_drives();
            }
            Action::NewTab(p) => {
                let mut t = Tab::new(p, &ctx);
                t.folder_access = access;
                self.tabs.push(t);
                self.active = self.tabs.len() - 1;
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
                    self.tabs.remove(i);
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
                let cut = if ctrl { false } else if shift { true } else { same_volume(&paths[0], &target) };
                self.start_transfer(paths, target, cut);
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
                    self.dialog = Dialog::BatchRename { items, rule: crate::rename::Rule { start: 1, digits: 1, ..Default::default() } };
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
                let menu = self.shell_menu.as_ref().and_then(|(_, m)| m.as_ref());
                if let (Some(m), Some(hwnd)) = (menu, self.hwnd) {
                    if let MenuResult::Rename = m.invoke(hwnd, id) {
                        self.apply(Action::Rename);
                    }
                }
            }
            Action::EditShellMenu => {
                if let Some((_, Some(m))) = &self.shell_menu {
                    let items = m.items.iter().map(|e| (e.key.clone(), e.text.clone())).collect();
                    self.dialog = Dialog::ShellItems(items);
                }
            }
            Action::ToggleSplit => {
                if self.split.take().is_none() {
                    let p = self.tabs[self.active].path.clone();
                    let mut t = Tab::new(p, &ctx);
                    t.folder_access = access;
                    self.tabs.push(t);
                    self.split = Some([self.active, self.tabs.len() - 1]);
                    self.focus = 0;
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
                if dirs.is_empty() {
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
                if !crate::tab::is_virtual(&p) && p.is_dir() {
                    match folder_lock::own_lock(&p) {
                        Ok(lock) => {
                            let mode = lock.map_or(FolderPasswordMode::Set, FolderPasswordMode::Remove);
                            self.dialog = Dialog::FolderPassword(Box::new(FolderPasswordDialog::new(p, mode)));
                        }
                        Err(e) => self.toast(crate::i18n::tf("Klasör şifresi denetlenemedi: {}", &[&e]), true),
                    }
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
                if self.sort == k {
                    self.asc = !self.asc;
                } else {
                    self.sort = k;
                    self.asc = k == SortKey::Name || k == SortKey::Type;
                }
                self.mark_views_dirty();
            }
            Action::SetView(l) => {
                self.view_level = l.min(VIEW_LEVELS.len() - 1);
                self.tab().scroll_to_cursor = true;
            }
            Action::Undo => self.do_undo(),
        }
    }
}
