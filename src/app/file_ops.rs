//! Dosya işleri: yapıştırma, oluşturma, yeniden adlandırma ve geri alma

use std::sync::mpsc::{channel, Receiver, Sender};

use super::*;

/// Kısa dosya işleri sırayla tek iş parçacığında yürür: birbirine dayanan iki yeniden
/// adlandırma yer değiştiremez, art arda oluşturulan iki klasör aynı adı seçemez.
pub(super) struct Ops {
    worker: Sender<Box<dyn FnOnce() + Send>>,
    done_tx: Sender<Done>,
    done_rx: Receiver<Done>,
    /// Sonucu henüz işlenmemiş kısa işler
    running: usize,
}

type Done = Box<dyn FnOnce(&mut App) + Send>;

impl Ops {
    pub(super) fn new() -> Ops {
        let (worker, work) = channel::<Box<dyn FnOnce() + Send>>();
        std::thread::spawn(move || work.into_iter().for_each(|f| f()));
        let (done_tx, done_rx) = channel();
        Ops { worker, done_tx, done_rx, running: 0 }
    }
}

/// Toplu yeniden adlandırır ve yeni girdileri okur
pub(super) fn rename_all(pairs: &[(PathBuf, PathBuf)]) -> Result<Vec<Entry>, String> {
    crate::rename::apply(pairs)?;
    Ok(pairs.iter().filter_map(|(_, to)| fsutil::read_entry(to)).collect())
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

    /// `work` arka planda çalışır, sonucu `done` ile arayüz iş parçacığında işlenir
    pub(super) fn background<T: Send + 'static>(&mut self, work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(&mut App, T) + Send + 'static) {
        self.ops.running += 1;
        let (tx, ctx, busy) = (self.ops.done_tx.clone(), self.ctx.clone(), fsutil::Running::start());
        let _ = self.ops.worker.send(Box::new(move || {
            let r = work();
            let _ = tx.send(Box::new(move |app| {
                app.ops.running -= 1;
                done(app, r);
            }));
            drop(busy);
            ctx.request_repaint();
        }));
    }

    pub(super) fn poll_ops(&mut self) {
        while let Ok(done) = self.ops.done_rx.try_recv() {
            done(self);
        }
    }

    /// Çıkarken başlamış kısa işleri bekler: toplu yeniden adlandırma yarıda kalırsa dosyalar
    /// geçici adlarıyla kalır. Yanıt vermeyen ağ sürücüsü çıkışı engellemesin diye süre sınırlı.
    pub(super) fn finish_ops(&mut self) {
        let end = Instant::now() + Duration::from_secs(10);
        while self.ops.running > 0 {
            let Ok(done) = self.ops.done_rx.recv_timeout(end.saturating_duration_since(Instant::now())) else { return };
            done(self);
        }
    }

    /// `dir` klasörünü gösteren sekmeleri yeniler. Öğe yalnızca birinde seçilir, varsa etkin
    /// sekmede; kullanıcı bu arada başka klasöre geçtiyse oraya dokunulmaz.
    fn reload_dir(&mut self, dir: &Path, mut select: Option<PathBuf>) {
        let shows = |t: &Tab| t.path == dir && t.search.is_none() && !t.is_lazy();
        if shows(&self.tabs[self.active]) {
            self.reload_active(select.take());
        }
        let ctx = self.ctx.clone();
        for (i, t) in self.tabs.iter_mut().enumerate() {
            if i != self.active && shows(t) {
                if let Some(p) = select.take() {
                    t.select_after_load = Some(p);
                }
                t.load(false, &ctx);
            }
        }
    }

    /// Yeniden adlandırılan öğeleri sekmelerde gösterir. Arama sonuçları klasörden yeniden
    /// okunamadığı için oradaki girdiler yerinde değişir.
    pub(super) fn show_renamed(&mut self, pairs: &[(PathBuf, PathBuf)], entries: Vec<Entry>, select: Option<PathBuf>) {
        let old: HashMap<&Path, &Path> = pairs.iter().map(|(from, to)| (from.as_path(), to.as_path())).collect();
        let new: HashMap<&Path, &Entry> = entries.iter().map(|e| (e.path.as_path(), e)).collect();
        for t in self.tabs.iter_mut().filter(|t| t.search.is_some()) {
            for e in &mut t.entries {
                if let Some(n) = old.get(e.path.as_path()).and_then(|to| new.get(to)) {
                    *e = (*n).clone();
                    t.view_dirty = true;
                }
            }
        }
        let dirs: std::collections::HashSet<&Path> = pairs.iter().filter_map(|(from, _)| from.parent()).collect();
        for dir in dirs {
            self.reload_dir(dir, select.clone());
        }
        self.ctx.request_repaint();
    }

    pub(super) fn create_new(&mut self, folder: bool) {
        let t = &self.tabs[self.active];
        if t.is_home() || t.search.is_some() {
            return;
        }
        let dir = t.path.clone();
        let base = if folder { crate::i18n::t("Yeni klasör") } else { crate::i18n::t("Yeni Metin Belgesi.txt") };
        let work = move || {
            let target = fsutil::unique_destination(&dir, base, folder);
            let r = if folder {
                std::fs::create_dir(&target)
            } else {
                std::fs::OpenOptions::new().write(true).create_new(true).open(&target).map(|_| ())
            };
            r.map(|_| (dir, target))
        };
        self.background(work, |app, r| match r {
            Ok((dir, target)) => {
                app.undo.push(UndoOp::Created(target.clone()));
                if app.tab().path == dir && app.renaming.is_none() {
                    app.tab().rename_after_load = Some(target.clone());
                }
                app.reload_dir(&dir, Some(target));
            }
            Err(e) => app.toast(crate::i18n::tf("Oluşturulamadı: {}", &[&e]), true),
        });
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
        let work = move || fsutil::rename_new(&path, &target).map(|_| (fsutil::read_entry(&target), path, target));
        self.background(work, |app, r| match r {
            Ok((entry, from, to)) => {
                app.show_renamed(&[(from.clone(), to.clone())], entry.into_iter().collect(), Some(to.clone()));
                app.undo.push(UndoOp::Rename { from, to });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => app.toast(e.to_string(), true),
            Err(e) => app.toast(crate::i18n::tf("Yeniden adlandırılamadı: {}", &[&e]), true),
        });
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
