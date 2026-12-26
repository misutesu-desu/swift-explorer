//! Dosya işleri: yapıştırma, oluşturma, yeniden adlandırma ve geri alma

use std::collections::VecDeque;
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
    /// Süren geri alma ve yineleme işleri, `Job` adresiyle
    steps: Vec<(usize, Step)>,
    /// Öncekiler bitmeden istenen geri alma (`false`) ve yinelemeler (`true`)
    queue: VecDeque<bool>,
    /// Başka bir pencere açıkken bulunan çakışmalar sırasını bekler
    conflicts: VecDeque<ConflictDialog>,
}

type Done = Box<dyn FnOnce(&mut App) + Send>;

impl Ops {
    pub(super) fn new() -> Ops {
        let (worker, work) = channel::<Box<dyn FnOnce() + Send>>();
        std::thread::spawn(move || work.into_iter().for_each(|f| f()));
        let (done_tx, done_rx) = channel();
        Ops { worker, done_tx, done_rx, running: 0, steps: Vec::new(), queue: VecDeque::new(), conflicts: VecDeque::new() }
    }
}

/// Geri alınabilecek ve yinelenebilecek işler
#[derive(Default)]
pub(super) struct History {
    undo: Vec<UndoOp>,
    redo: Vec<UndoOp>,
    /// Her yeni işte artar
    epoch: u64,
}

/// Süren bir geri alma ya da yineleme
struct Step {
    op: UndoOp,
    redo: bool,
    epoch: u64,
}

impl History {
    /// Yeni bir iş yapıldı; önceden geri alınanlar artık yinelenemez
    pub(super) fn push(&mut self, op: UndoOp) {
        self.undo.push(op);
        self.redo.clear();
        self.epoch += 1;
    }

    pub(super) fn is_empty(&self) -> bool {
        self.undo.is_empty()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Geri alınabilecekler, sonuncusu en sonda
    pub(super) fn ops(&self) -> &[UndoOp] {
        &self.undo
    }

    fn take(&mut self, redo: bool) -> Option<Step> {
        let op = if redo { self.redo.pop() } else { self.undo.pop() }?;
        Some(Step { op, redo, epoch: self.epoch })
    }

    fn settle(&mut self, step: Step) {
        if step.redo {
            self.undo.push(step.op);
        } else if step.epoch == self.epoch {
            // Geri alma sürerken yeni bir iş yapıldıysa yineleme onun üzerine gelemez
            self.redo.push(step.op);
        }
    }
}

/// Ters yöndeki taşımalar. Sıra da tersine döner: bir klasörün içine sonradan taşınan öğe, klasör
/// yerine dönmeden önce oradan çıkmalı.
fn swapped(pairs: Vec<(PathBuf, PathBuf)>) -> Vec<(PathBuf, PathBuf)> {
    pairs.into_iter().rev().map(|(a, b)| (b, a)).collect()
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
    pub(super) fn start_transfer(&mut self, files: Vec<PathBuf>, dest: PathBuf, cut: bool) {
        self.check_transfer(files, dest, Some(cut));
    }

    /// Yapıştırma/bırakma: çakışma varsa sor, yoksa başlat. Çakışmalar arka planda aranır.
    /// `cut` yoksa aynı sürücüde taşınır, farklı sürücüde kopyalanır.
    pub(super) fn check_transfer(&mut self, files: Vec<PathBuf>, dest: PathBuf, cut: Option<bool>) {
        if dest.as_os_str().is_empty() || files.is_empty() {
            return;
        }
        let granted: Vec<FolderLock> = self.tabs.iter().flat_map(|t| t.folder_access.iter().cloned()).collect();
        let job = Job::new(crate::i18n::t("Aynı adlı öğeler aranıyor").into(), JobKind::Size);
        self.push_job(job.clone(), false);
        // Aktarım başlayana dek iş sürüyor sayılsın, süreç arada güncelleme için kapanmasın
        let (tx, ctx, busy) = (self.ops.done_tx.clone(), self.ctx.clone(), fsutil::Running::start());
        std::thread::spawn(move || {
            let cut = cut.unwrap_or_else(|| same_volume(&files[0], &dest));
            let items = fsutil::conflicts(&files, &dest, &granted, &job.cancel);
            if !job.cancel.load(Relaxed) {
                let _ = tx.send(Box::new(move |app| {
                    if items.is_empty() {
                        let job = fsutil::spawn_transfer(files, dest, cut, Conflict::KeepBoth, app.ctx.clone());
                        app.push_job(job, true);
                    } else {
                        app.ops.conflicts.push_back(ConflictDialog::new(files, dest, cut, items));
                    }
                    drop(busy);
                }));
            }
            job.finish();
            ctx.request_repaint();
        });
    }

    /// Kilidi kalkan öğeleri ilk hangi iş için seçildilerse onunla yeniden dener
    pub(super) fn retry_locked(&mut self, items: Vec<(PathBuf, Retry)>) {
        let mut kinds: Vec<Retry> = Vec::new();
        let mut sources = Vec::new();
        for (p, r) in &items {
            if let Retry::RemoveSource(left) = r {
                sources.push((p.clone(), left.clone()));
            } else if !kinds.contains(r) {
                kinds.push(r.clone());
            }
        }
        if !sources.is_empty() {
            self.push_job(fsutil::spawn_remove_sources(sources, self.ctx.clone()), false);
        }
        for kind in kinds {
            let paths: Vec<PathBuf> = items.iter().filter(|(_, r)| *r == kind).map(|(p, _)| p.clone()).collect();
            let ctx = self.ctx.clone();
            match kind {
                Retry::Delete { permanent } => self.push_job(fsutil::spawn_delete(paths, permanent, ctx), false),
                Retry::RemoveSource(_) => {}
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
        if matches!(self.dialog, Dialog::None) {
            if let Some(c) = self.ops.conflicts.pop_front() {
                self.dialog = Dialog::Conflict(Box::new(c));
            }
        }
        if !self.history_busy() {
            if let Some(redo) = self.ops.queue.pop_front() {
                self.run_history(redo);
                self.ctx.request_repaint();
            }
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

    fn history_busy(&self) -> bool {
        self.ops.running > 0 || !self.ops.steps.is_empty()
    }

    /// Son işi geri alır ya da son geri alınanı yineler
    pub(super) fn run_history(&mut self, redo: bool) {
        // Yığın ancak süren işler bitince doğrudur
        if self.history_busy() {
            self.ops.queue.push_back(redo);
            return;
        }
        let Some(step) = self.undo.take(redo) else {
            self.toast(crate::i18n::t(if redo { "Yinelenecek bir işlem yok" } else { "Geri alınacak bir işlem yok" }), false);
            return;
        };
        let ctx = self.ctx.clone();
        let job = match &step.op {
            UndoOp::Rename { from, to } => {
                let (from, to) = if redo { (from.clone(), to.clone()) } else { (to.clone(), from.clone()) };
                let work = move || match fsutil::rename_new(&from, &to) {
                    Ok(()) => Ok((fsutil::read_entry(&to).into_iter().collect(), vec![(from, to)])),
                    Err(e) => Err(e.to_string()),
                };
                self.background(work, |app, r| app.history_renamed(step, r));
                return;
            }
            UndoOp::Renamed(pairs) => {
                let pairs = if redo { pairs.clone() } else { swapped(pairs.clone()) };
                self.background(move || rename_all(&pairs).map(|e| (e, pairs)), |app, r| app.history_renamed(step, r));
                return;
            }
            UndoOp::Moved(pairs) => fsutil::spawn_moves(if redo { pairs.clone() } else { swapped(pairs.clone()) }, ctx),
            UndoOp::Created(p) if redo => fsutil::spawn_restore(vec![p.clone()], ctx),
            UndoOp::Created(p) => fsutil::spawn_delete(vec![p.clone()], false, ctx),
            UndoOp::Copied(paths) if redo => fsutil::spawn_restore(paths.clone(), ctx),
            UndoOp::Trashed(paths) if !redo => fsutil::spawn_restore(paths.clone(), ctx),
            UndoOp::Copied(paths) | UndoOp::Trashed(paths) => fsutil::spawn_delete(paths.clone(), false, ctx),
        };
        self.ops.steps.push((Arc::as_ptr(&job) as usize, step));
        self.push_job(job, false);
    }

    fn history_renamed(&mut self, step: Step, r: Result<(Vec<Entry>, Vec<(PathBuf, PathBuf)>), String>) {
        match r {
            Ok((entries, pairs)) => {
                let select = if let [(_, to)] = pairs.as_slice() { Some(to.clone()) } else { None };
                self.show_renamed(&pairs, entries, select);
                self.toast(crate::i18n::t(if step.redo { "İşlem yinelendi" } else { "Yeniden adlandırma geri alındı" }), false);
                self.undo.settle(step);
            }
            Err(e) => self.toast(crate::i18n::tf(if step.redo { "Yinelenemedi: {}" } else { "Geri alınamadı: {}" }, &[&e]), true),
        }
    }

    /// Biten iş bir geri alma ya da yinelemeyse karşı yığına geçirir. Dönen metin, hatasız
    /// bittiyse gösterilecek bildirimdir.
    pub(super) fn settle_history(&mut self, key: usize, job: &Job) -> Option<&'static str> {
        let i = self.ops.steps.iter().position(|(k, _)| *k == key)?;
        let (_, mut step) = self.ops.steps.remove(i);
        let text = match (&step.op, step.redo) {
            (_, true) => "İşlem yinelendi",
            (UndoOp::Moved(_), _) => "Taşıma geri alındı",
            (UndoOp::Copied(_), _) => "Kopyalama geri alındı (kopyalar geri dönüşüm kutusuna)",
            (UndoOp::Trashed(_), _) => "Geri dönüşüm kutusundan geri yüklendi",
            _ => "Oluşturma geri alındı",
        };
        let done = if let UndoOp::Moved(pairs) = &mut step.op {
            // Bir kısmı taşınamadıysa ya da başka ad aldıysa karşı yönde yalnızca gerçekten taşınanlar var
            let moved = job.pairs.lock().unwrap().clone();
            *pairs = if step.redo { moved } else { swapped(moved) };
            !pairs.is_empty()
        } else {
            job.errors.lock().unwrap().is_empty()
        };
        if done {
            self.undo.settle(step);
        }
        self.ctx.request_repaint();
        Some(crate::i18n::t(text))
    }

    /// `undoable`: bittiğinde geri-al yığınına kaydedilsin mi (geri alma işlerinin kendisi kaydedilmez)
    pub(super) fn push_job(&mut self, job: Arc<Job>, undoable: bool) {
        if !undoable {
            self.silent_jobs.push(Arc::as_ptr(&job) as usize);
        }
        self.jobs.push(job);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn created(n: &str) -> UndoOp {
        UndoOp::Created(PathBuf::from(n))
    }

    fn name(step: Option<Step>) -> Option<String> {
        match step?.op {
            UndoOp::Created(p) => Some(p.display().to_string()),
            _ => None,
        }
    }

    #[test]
    fn undone_steps_come_back_in_order_and_a_new_one_clears_them() {
        let mut h = History::default();
        h.push(created("a"));
        h.push(created("b"));
        for _ in 0..2 {
            let step = h.take(false).unwrap();
            h.settle(step);
        }
        assert!(h.is_empty());
        let step = h.take(true).unwrap();
        h.settle(step);
        // Yinelenen iş yeniden geri alınabilir, sıradaki yineleme yerinde durur
        assert_eq!(name(h.take(false)).as_deref(), Some("a"));
        assert_eq!(name(h.take(true)).as_deref(), Some("b"));

        h.push(created("c"));
        let step = h.take(false).unwrap();
        h.settle(step);
        h.push(created("d"));
        assert!(h.take(true).is_none());
    }

    #[test]
    fn merged_folders_go_back_to_their_own_places() {
        let root = std::env::temp_dir().join(format!("swift-explorer-unmerge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (p, text) in [("a/foo/x", "a"), ("b/foo/x", "b"), ("b/foo/y", "y")] {
            std::fs::create_dir_all(root.join(p).parent().unwrap()).unwrap();
            std::fs::write(root.join(p), text).unwrap();
        }
        std::fs::create_dir_all(root.join("to")).unwrap();
        let wait = |job: Arc<Job>| {
            while !job.finished.load(Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(*job.errors.lock().unwrap(), Vec::<String>::new());
            let pairs = job.pairs.lock().unwrap().clone();
            pairs
        };
        let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap_or_default();
        let ctx = egui::Context::default();
        let mut pairs = wait(fsutil::spawn_transfer(vec![root.join("a/foo"), root.join("b/foo")], root.join("to"), true, Conflict::KeepBoth, ctx.clone()));
        for _ in 0..2 {
            assert_eq!(std::fs::read_dir(root.join("to/foo")).unwrap().count(), 3);
            pairs = swapped(wait(fsutil::spawn_moves(swapped(pairs), ctx.clone())));
            assert_eq!([read("a/foo/x"), read("b/foo/x"), read("b/foo/y")], ["a", "b", "y"]);
            assert_eq!(std::fs::read_dir(root.join("a/foo")).unwrap().count(), 1);
            assert!(!root.join("to/foo").exists());
            pairs = wait(fsutil::spawn_moves(pairs, ctx.clone()));
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_undo_that_ends_after_a_new_step_cannot_be_repeated() {
        let mut h = History::default();
        h.push(created("a"));
        let running = h.take(false).unwrap();
        h.push(created("b"));
        h.settle(running);
        assert!(h.take(true).is_none());
        assert_eq!(name(h.take(false)).as_deref(), Some("b"));
    }
}
