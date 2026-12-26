//! Gezinmeden önce yolun türünü ve şifrelerini arka planda öğrenme.
//! Erişilemeyen bir ağ yolunda tek bir dosya sistemi çağrısı 20 saniyeyi bulabiliyor.

use super::*;
use std::sync::mpsc::{channel, Receiver};

/// Bir yolun diskteki hâli
pub(super) struct Found {
    /// Yol yoksa ya da ona ulaşılamadıysa None
    is_file: Option<bool>,
    locks: std::io::Result<Vec<FolderLock>>,
}

/// `own`: üst klasörlerin değil, yalnızca klasörün kendi şifresi
fn look(path: &Path, own: bool) -> Found {
    match std::fs::metadata(path) {
        Ok(md) => Found {
            is_file: Some(!md.is_dir()),
            locks: if own { folder_lock::own_lock(path).map(|l| l.into_iter().collect()) } else { folder_lock::required(path) },
        },
        Err(e) => Found { is_file: None, locks: Err(e) },
    }
}

/// Eylemi durduran ilk şifre. Kullanıcının içinde bulunduğu kilitli klasördeki dosya
/// yeniden sormadan açılır, klasöre her girişte ise sorulur.
fn missing_lock<'a>(locks: &'a [FolderLock], verified: &[FolderLock], access: &[FolderLock], is_file: bool) -> Option<&'a FolderLock> {
    locks.iter().find(|lock| !(verified.contains(lock) || is_file && access.contains(lock)))
}

/// Sekmeyi başka bir yere götüren eylemler; yenisi istenince eskisinin sonucu beklenmez
fn navigates(action: &Action) -> bool {
    matches!(action, Action::Navigate(_) | Action::OpenEntry(_, true) | Action::Up | Action::Back | Action::Forward | Action::LoadTab | Action::StartSearch | Action::ExitSearch)
}

/// Yolu arka planda sorulan ve cevabını bekleyen eylem
pub(super) struct Lookup {
    /// Sekmenin sırası değişebilir, kimliği değişmez
    tab: u64,
    action: Action,
    path: PathBuf,
    verified: Vec<FolderLock>,
    since: Instant,
    /// Vazgeçilen isteğin alıcısı da düşer, geç gelen cevap hiçbir yere ulaşmaz
    rx: Receiver<Found>,
    found: Option<Found>,
}

impl Lookup {
    fn new(tab: u64, action: Action, path: PathBuf, verified: Vec<FolderLock>, ctx: &egui::Context) -> Lookup {
        let rx = Self::spawn(&action, &path, ctx);
        Lookup { tab, action, path, verified, since: Instant::now(), rx, found: None }
    }

    fn spawn(action: &Action, path: &Path, ctx: &egui::Context) -> Receiver<Found> {
        let (tx, rx) = channel();
        let (path, own, ctx) = (path.to_path_buf(), matches!(action, Action::FolderPassword(_)), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(look(&path, own));
            ctx.request_repaint();
        });
        rx
    }

    fn same_request(&self, other: &Lookup) -> bool {
        self.tab == other.tab && self.path == other.path && self.verified == other.verified && std::mem::discriminant(&self.action) == std::mem::discriminant(&other.action)
    }

    /// Cevap geldiyse sorulması gereken şifre
    fn prompt(&self, access: &[FolderLock]) -> Option<&FolderLock> {
        if matches!(self.action, Action::FolderPassword(_)) {
            return None;
        }
        let found = self.found.as_ref()?;
        // Dosya yolu verilen sekme dosyayı değil klasörünü açar
        let is_file = found.is_file == Some(true) && !matches!(self.action, Action::LoadTab);
        missing_lock(found.locks.as_ref().ok()?, &self.verified, access, is_file)
    }

    /// Sonuç şimdi uygulanabilir mi. `free`: açık pencere yok, `visible`: sekme ekranda.
    /// Şifre, sekmesi görünürken sorulur; başka bir pencerenin yerine de geçmez.
    fn ready(&self, access: &[FolderLock], free: bool, visible: bool) -> bool {
        if matches!(self.action, Action::FolderPassword(_)) {
            return free;
        }
        self.prompt(access).is_none() || free && visible
    }
}

#[derive(Default)]
pub(super) struct Lookups(Vec<Lookup>);

impl Lookups {
    fn add(&mut self, new: Lookup) {
        // Aynı yere ikinci tıklama beklemeyi baştan başlatmasın
        if self.0.iter().any(|l| l.same_request(&new)) {
            return;
        }
        if navigates(&new.action) {
            self.0.retain(|l| l.tab != new.tab || !navigates(&l.action));
        }
        self.0.push(new);
    }

    pub(super) fn cancel(&mut self, tab: u64) {
        self.0.retain(|l| l.tab != tab);
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn since(&self, tab: u64) -> Option<Instant> {
        self.0.iter().filter(|l| l.tab == tab).map(|l| l.since).min()
    }

    /// Klasör şifreleri değişti, eski cevaplara güvenilmez
    pub(super) fn restart(&mut self, ctx: &egui::Context) {
        for l in &mut self.0 {
            l.found = None;
            l.rx = Lookup::spawn(&l.action, &l.path, ctx);
        }
    }

    /// Cevabı gelen ve `ready` diyen ilk isteği listeden çıkarır
    fn take(&mut self, ready: impl Fn(&Lookup) -> bool) -> Option<(Lookup, Found)> {
        for l in &mut self.0 {
            if l.found.is_none() {
                l.found = l.rx.try_recv().ok();
            }
        }
        let i = self.0.iter().position(|l| l.found.is_some() && ready(l))?;
        let mut l = self.0.remove(i);
        let found = l.found.take()?;
        Some((l, found))
    }
}

impl App {
    fn tab_index(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    /// Eylemi `tab` sekmesinde uygular. Bir klasöre gidiyor ya da dosya açıyorsa önce yolu
    /// arka planda sorulur, cevap gelene kadar sekme olduğu gibi kalır.
    pub(super) fn request(&mut self, tab: u64, action: Action, verified: Vec<FolderLock>) {
        let Some(i) = self.tab_index(tab) else { return };
        if navigates(&action) {
            self.tree_expanded.take_if(|(t, _)| *t == tab);
        }
        if matches!(action, Action::LoadTab) {
            self.tabs[i].request_load();
            self.tabs[i].error = None;
        }
        let t = &self.tabs[i];
        let path = match &action {
            Action::Navigate(p) | Action::OpenEntry(p, _) | Action::OpenWith(p) | Action::FolderPassword(p) => Some(p.clone()),
            Action::LoadTab if t.is_lazy() => Some(t.path.clone()),
            Action::Up => t.up_target(),
            Action::Back => t.back.last().map(|v| v.path.clone()),
            Action::Forward => t.forward.last().map(|v| v.path.clone()),
            _ => None,
        };
        if matches!(action, Action::Navigate(_)) && i == self.active {
            self.address_edit = None;
        }
        match path {
            Some(p) if folder_lock::is_marker(&p) => return,
            Some(p) if !crate::tab::is_virtual(&p) => {
                let lookup = Lookup::new(tab, action, p, verified, &self.ctx);
                self.lookups.add(lookup);
            }
            _ => self.perform_in(i, action, Vec::new(), false),
        }
        self.sync_waiting();
    }

    fn sync_waiting(&mut self) {
        for t in &mut self.tabs {
            t.waiting = self.lookups.since(t.id);
            if t.waiting.is_some() && !t.waits_visibly() {
                self.ctx.request_repaint_after(crate::tab::QUIET_WAIT);
            }
        }
    }

    /// Cevabı gelen istekleri uygular; Esc bekleyenlerden vazgeçer
    pub(super) fn poll_lookups(&mut self, ctx: &egui::Context) {
        if self.tab().waiting.is_some() && matches!(self.dialog, Dialog::None) && !ctx.wants_keyboard_input() && ctx.input_mut(|i| shortcut(i, Modifiers::NONE, Key::Escape)) {
            let id = self.tab().id;
            self.lookups.cancel(id);
        }
        while !matches!(self.dialog, Dialog::FolderPassword(_)) {
            let (tabs, split, active) = (&self.tabs, self.split, self.active);
            let free = matches!(self.dialog, Dialog::None);
            let next = self.lookups.take(|l| {
                // Kapanan sekmenin isteği aşağıda düşer
                let Some(i) = tabs.iter().position(|t| t.id == l.tab) else { return true };
                l.ready(&tabs[i].folder_access, free, i == active || split.is_some_and(|p| p.contains(&i)))
            });
            let Some((lookup, found)) = next else { break };
            self.finish_lookup(lookup, found);
        }
        self.sync_waiting();
    }

    fn finish_lookup(&mut self, mut lookup: Lookup, found: Found) {
        let Some(i) = self.tab_index(lookup.tab) else { return };
        lookup.found = Some(found);
        if let Some(lock) = lookup.prompt(&self.tabs[i].folder_access).cloned() {
            let folder = lock.folder.clone();
            let mode = FolderPasswordMode::Open { action: lookup.action, tab: lookup.tab, verified: lookup.verified, lock };
            self.dialog = Dialog::FolderPassword(Box::new(FolderPasswordDialog::new(folder, mode)));
            return;
        }
        let Some(Found { is_file, locks }) = lookup.found else { return };
        let load = matches!(lookup.action, Action::LoadTab);
        match (locks, is_file) {
            (Err(e), _) if load => self.tabs[i].error = Some(e.to_string()),
            (Err(e), None) => {
                // Ulaşılamayan ağ klasörü geri gelebilir, geçmişte kalır
                if e.kind() == std::io::ErrorKind::NotFound && matches!(lookup.action, Action::Back | Action::Forward) {
                    self.tabs[i].drop_missing(matches!(lookup.action, Action::Forward));
                }
                self.toast(crate::i18n::tf("Windows \"{}\" öğesini bulamıyor. Adı doğru yazdığınızdan emin olun.", &[&lookup.path.display()]), true)
            }
            (Err(e), Some(_)) => self.toast(crate::i18n::tf("Klasör şifresi denetlenemedi: {}", &[&e]), true),
            (Ok(_), Some(true)) if load => {
                self.tabs[i].show_file_in_folder();
                self.request(lookup.tab, Action::LoadTab, lookup.verified);
            }
            (Ok(access), is_file) => self.perform_in(i, lookup.action, access, is_file == Some(true)),
        }
    }

    /// Eylemler etkin sekmeye uygulanır; `i` başka bir sekmeyse kısa süreliğine o etkin olur
    fn perform_in(&mut self, i: usize, action: Action, access: Vec<FolderLock>, is_file: bool) {
        if navigates(&action) {
            self.lookups.cancel(self.tabs[i].id);
        }
        if i == self.active {
            return self.perform(action, access, is_file);
        }
        let active = std::mem::replace(&mut self.active, i);
        let renaming = self.renaming.take();
        self.perform(action, access, is_file);
        self.renaming = renaming;
        self.active = active;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(tab: u64, action: Action, path: &str) -> (std::sync::mpsc::Sender<Found>, Lookup) {
        let (tx, rx) = channel();
        (tx, Lookup { tab, action, path: path.into(), verified: vec![], since: Instant::now(), rx, found: None })
    }

    fn folder() -> Found {
        Found { is_file: Some(false), locks: Ok(vec![]) }
    }

    #[test]
    fn newer_navigation_drops_the_older_answer() {
        let mut all = Lookups::default();
        let (old, l) = lookup(1, Action::Navigate("a".into()), "a");
        all.add(l);
        let (other, l) = lookup(2, Action::Navigate("a".into()), "a");
        all.add(l);
        let (file, l) = lookup(1, Action::OpenEntry("f".into(), false), "f");
        all.add(l);
        let (new, l) = lookup(1, Action::Back, "b");
        all.add(l);
        assert!(old.send(folder()).is_err());

        // Cevaplar istek sırasıyla gelmeyebilir
        assert!(all.take(|_| true).is_none());
        new.send(folder()).unwrap();
        let (l, _) = all.take(|_| true).unwrap();
        assert_eq!((l.tab, l.path), (1, PathBuf::from("b")));
        // Dosya açma ve öbür sekmenin gezinmesi etkilenmez
        file.send(folder()).unwrap();
        other.send(folder()).unwrap();
        assert_eq!(all.take(|_| true).unwrap().0.tab, 2);
        assert_eq!(all.take(|_| true).unwrap().0.path, PathBuf::from("f"));
        assert!(all.is_empty());
    }

    #[test]
    fn repeated_request_keeps_waiting_for_the_first() {
        let mut all = Lookups::default();
        let (first, l) = lookup(1, Action::Navigate("a".into()), "a");
        all.add(l);
        let (second, l) = lookup(1, Action::Navigate("a".into()), "a");
        all.add(l);
        assert!(second.send(folder()).is_err());
        first.send(folder()).unwrap();
        assert!(all.take(|_| true).is_some());
        assert!(all.is_empty());
    }

    #[test]
    fn cancelled_tab_ignores_its_answers() {
        let mut all = Lookups::default();
        let (tx, l) = lookup(1, Action::Up, "a");
        all.add(l);
        let (file, l) = lookup(1, Action::OpenWith("f".into()), "f");
        all.add(l);
        all.cancel(1);
        assert!(tx.send(folder()).is_err() && file.send(folder()).is_err());
        assert!(all.since(1).is_none());
    }

    #[test]
    fn password_settings_wait_for_the_open_dialog() {
        let answered = |action| {
            let (_tx, mut l) = lookup(1, action, "a");
            l.found = Some(folder());
            l
        };
        let l = answered(Action::FolderPassword("a".into()));
        assert!(!l.ready(&[], false, true));
        assert!(l.ready(&[], true, true));
        assert!(answered(Action::Navigate("a".into())).ready(&[], false, false));
    }

    #[test]
    fn unlocked_tab_opens_files_but_not_folders() {
        let root = std::env::temp_dir().join(format!("swift-explorer-lookup-{}", std::process::id()));
        std::fs::create_dir_all(root.join("alt")).unwrap();
        std::fs::write(root.join("a.txt"), b"x").unwrap();
        folder_lock::create(&root, "parola").unwrap();
        let access = folder_lock::required(&root).unwrap();
        let ask = |action: Action, name: &str| {
            let path = root.join(name);
            let (_tx, mut l) = lookup(1, action, "");
            l.found = Some(look(&path, false));
            (l.prompt(&[]).is_some(), l.prompt(&access).is_some())
        };
        assert_eq!(ask(Action::OpenEntry(root.join("a.txt"), false), "a.txt"), (true, false));
        assert_eq!(ask(Action::OpenEntry(root.join("alt"), true), "alt"), (true, true));
        // Dosya yoluyla açılan sekme klasörü listeler, dosya istisnası ona geçmez
        assert_eq!(ask(Action::LoadTab, "a.txt"), (true, true));
        let gone = look(&root.join("yok"), false);
        assert!(gone.is_file.is_none() && gone.locks.is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
