//! Dosya işleri: yapıştırma, oluşturma, yeniden adlandırma ve geri alma

use super::*;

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

impl App {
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
}
