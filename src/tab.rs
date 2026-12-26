//! Tek bir sekme: konum, geçmiş, girdiler, seçim, canlı izleme ve arama durumu.

use std::cell::Cell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};

use crate::folder_lock::FolderLock;
use crate::fsutil::{self, Entry, LoadMsg, Pattern, SearchHandle, SearchMsg, SortKey};
use crate::selection::{self, Selection, Totals};

/// Explorer'daki "Bu bilgisayar" sanal konumu (Shell ayrıştırma adı; ikonu da bununla alınır)
pub const THIS_PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";

/// Klasör olmayan konumlar: Giriş (boş yol) ve Bu bilgisayar
pub fn is_virtual(p: &Path) -> bool {
    p.as_os_str().is_empty() || p.as_os_str() == THIS_PC
}

/// Görünümdeki bir grup ("Dün", "Geçen hafta"…): `view[start..start + len]`
pub struct Group {
    pub label: String,
    pub start: usize,
    pub len: usize,
    pub collapsed: bool,
}

/// Bir klasörün sıralaması ve görünüm seviyesi
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Look {
    pub sort: SortKey,
    pub asc: bool,
    /// `VIEW_LEVELS` sırası
    pub view: usize,
}

pub struct Search {
    pub query: String,
    /// Sonuçlar için seçilen görünüm, aramayla birlikte unutulur
    pub look: Option<Look>,
    pub handle: SearchHandle,
    pub done: bool,
    pub started: Instant,
    pub elapsed: Duration,
    /// Yalnız bu uzantıdaki sonuçlar gösterilir
    pub ext: Option<String>,
    /// Sonuçlardaki uzantılar; sonuçlar gelirken en fazla yarım saniyede bir sayılır
    pub ext_counts: Vec<(String, usize)>,
    counted: usize,
    counted_at: Instant,
    /// Kullanıcı sonuçlarla ilgilenmeye başladı: satırlar arama bitene dek yer değiştirmez
    touched: bool,
    /// Görünüme henüz girmemiş sonuç var
    unseen: bool,
    built_at: Option<Instant>,
    /// Görünümün kurulduğu öğe sayısı ve sıralama ile süzgeç ayarı
    built: Option<(usize, ViewSettings)>,
}

type ViewSettings = (SortKey, bool, bool, String, Option<String>);

/// Sonuçlar akarken liste en fazla bu sıklıkta yeniden kurulur
const SEARCH_REBUILD: Duration = Duration::from_millis(250);

/// Geçmişteki bir klasör ve kullanıcının onu bıraktığı hâli
#[derive(Clone, Default)]
pub struct Visit {
    pub path: PathBuf,
    scroll: f32,
    /// Seçim ve imleç adla saklanır, geri dönünce liste değişmiş olabilir
    selection: HashSet<String>,
    cursor: Option<String>,
    anchor: Option<String>,
    collapsed_groups: HashSet<String>,
}

impl Visit {
    fn new(path: PathBuf) -> Visit {
        Visit { path, ..Default::default() }
    }
}

/// Bundan kısa beklemeler gösterilmez, yerel klasörde her gezinmede halka yanıp sönerdi
pub const QUIET_WAIT: Duration = Duration::from_millis(150);

/// Yeni liste gelene kadar önceki klasörün listesi en fazla bu kadar ekranda kalır
const LEAVE_TIME: Duration = Duration::from_millis(100);

/// `path` değişti ama ekranda hâlâ önceki yerin içeriği var
struct Leaving {
    from: PathBuf,
    /// Kaydı tutulmayan görünümü; yoksa `from` klasörününki geçerli
    look: Option<Look>,
    until: Instant,
}

/// Klasördeki değişiklikleri bildiren izleyici, bırakılınca durur
struct Watch {
    _watcher: notify::RecommendedWatcher,
    changed: Receiver<()>,
}

pub struct Tab {
    /// Sekmeler kapanıp sıraları değişse de aynı kalır
    pub id: u64,
    pub path: PathBuf,
    /// Gidilecek yolun arka planda sorulmaya başlandığı an
    pub waiting: Option<Instant>,
    pub entries: Vec<Entry>,
    pending: Vec<Entry>,
    /// Filtrelenmiş + sıralanmış `entries` indeksleri
    pub view: Vec<usize>,
    pub view_dirty: bool,
    /// Seçim, imleç ve çapa `entries` indeksleridir (sıralamadan bağımsız).
    pub selection: Selection,
    /// `view` her kurulduğunda yenilenir
    view_stamp: u64,
    /// Son hesaplanan seçim özeti ve hangi seçim ile görünüme ait olduğu
    totals: Cell<((u64, u64), Totals)>,
    pub cursor: Option<usize>,
    pub anchor: Option<usize>,
    pub scroll_to_cursor: bool,
    /// Listenin şu anki kaydırma konumu, görünümler her karede yazar
    pub scroll: f32,
    /// Görünümün bir sonraki çizimde geçeceği kaydırma konumu
    pub restore_scroll: Option<f32>,
    pub back: Vec<Visit>,
    pub forward: Vec<Visit>,
    /// Klasörün yükleme bitince geri gelecek hâli
    restore: Option<Visit>,
    leaving: Option<Leaving>,
    pub filter: String,
    /// Kayıtlı ama henüz okunmamış sekme
    lazy: bool,
    load_requested: bool,
    pub folder_access: Vec<FolderLock>,
    /// Şifreli klasörde seçilen görünüm; yolu diske yazılmasın diye yalnız sekmede durur
    pub look: Option<Look>,
    /// Yeni bir yere gidildi, görünüm kaydının kullanım zamanı henüz işlenmedi
    opened: bool,
    loader: Option<Receiver<LoadMsg>>,
    progressive: bool,
    load_started: Instant,
    pub load_time: Option<Duration>,
    pub error: Option<String>,
    pub select_after_load: Option<PathBuf>,
    /// Yükleme bitince yerinde yeniden adlandırmaya geçilecek öğe (yeni klasör vb.)
    pub rename_after_load: Option<PathBuf>,
    watch: Option<Watch>,
    /// İzleyici arka planda kurulur, ağ klasörünü açmak saniyeler sürebilir
    watch_rx: Option<Receiver<Watch>>,
    refresh_at: Option<Instant>,
    pub search: Option<Search>,
    pub free_space: Option<(u64, u64)>,
    /// Boş alan arka planda sorgulanır (ağ sürücülerinde saniyeler sürebilir)
    free_rx: Option<Receiver<Option<(u64, u64)>>>,
    /// Boşsa gruplama yok
    pub groups: Vec<Group>,
    pub collapsed_groups: HashSet<String>,
    /// Bu bilgisayar sayfasında seçili sürücü
    pub cursor_path: Option<PathBuf>,
}

/// Sondaki "/" işaretlerini kırp, "~" ile başlayan yolu ev klasörüne çevir.
#[cfg(not(windows))]
pub fn normalize(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix('~') {
        if rest.is_empty() || rest.starts_with('/') {
            if let Some(home) = dirs::home_dir() {
                return normalize(&home.join(rest.trim_start_matches('/')));
            }
        }
    }
    let t = s.trim_end_matches('/');
    PathBuf::from(if t.is_empty() && s.starts_with('/') { "/" } else { t })
}

/// "C:" → "C:\", eğik çizgileri düzelt, sondaki ayırıcıyı kırp.
#[cfg(windows)]
pub fn normalize(p: &Path) -> PathBuf {
    let mut s = p.to_string_lossy().replace('/', "\\");
    if s.len() == 2 && s.ends_with(':') {
        s.push('\\');
    }
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    PathBuf::from(s)
}

impl Tab {
    fn blank() -> Tab {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        Tab {
            id: NEXT_ID.fetch_add(1, Relaxed),
            waiting: None,
            path: PathBuf::new(),
            entries: vec![],
            pending: vec![],
            view: vec![],
            view_dirty: false,
            selection: Selection::default(),
            view_stamp: 0,
            totals: Cell::default(),
            cursor: None,
            anchor: None,
            scroll_to_cursor: false,
            scroll: 0.0,
            restore_scroll: None,
            back: vec![],
            forward: vec![],
            restore: None,
            leaving: None,
            filter: String::new(),
            loader: None,
            progressive: true,
            load_started: Instant::now(),
            load_time: None,
            error: None,
            select_after_load: None,
            rename_after_load: None,
            watch: None,
            watch_rx: None,
            refresh_at: None,
            search: None,
            free_space: None,
            free_rx: None,
            groups: vec![],
            collapsed_groups: HashSet::new(),
            cursor_path: None,
            lazy: false,
            load_requested: false,
            folder_access: vec![],
            look: None,
            opened: false,
        }
    }

    /// Henüz yüklenmemiş sekme: klasör ilk görüntülendiğinde okunur (`ensure_loaded`)
    pub fn new_lazy(path: PathBuf) -> Tab {
        Tab { path: normalize(&path), lazy: true, ..Tab::blank() }
    }

    pub fn ensure_loaded(&mut self, ctx: &egui::Context) {
        if self.lazy {
            let v = self.visit();
            self.open(v, ctx);
        }
    }

    pub fn is_lazy(&self) -> bool {
        self.lazy
    }

    pub fn request_load(&mut self) -> bool {
        self.lazy && !std::mem::replace(&mut self.load_requested, true)
    }

    pub fn relock(&mut self) {
        let restore = self.visit();
        self.cancel_search();
        let mut tab = Self::new_lazy(std::mem::take(&mut self.path));
        tab.id = self.id;
        tab.restore = Some(restore);
        tab.back = std::mem::take(&mut self.back);
        tab.forward = std::mem::take(&mut self.forward);
        *self = tab;
    }

    pub fn title(&self) -> String {
        if let Some(s) = &self.search {
            return format!("🔍 {}", s.query);
        }
        if self.is_pc() {
            return crate::i18n::t("Bu bilgisayar").into();
        }
        if self.is_home() {
            return crate::i18n::t("Giriş").into();
        }
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.to_string_lossy().into_owned())
    }

    /// Gerçek bir klasör değil (Giriş ya da Bu bilgisayar)
    pub fn is_home(&self) -> bool {
        is_virtual(&self.path)
    }

    pub fn is_pc(&self) -> bool {
        self.path.as_os_str() == THIS_PC
    }

    /// Dosya listesi gösteriliyor: gerçek klasör ya da arama sonuçları
    pub fn lists_files(&self) -> bool {
        !self.is_home() || self.search.is_some()
    }

    /// Listedeki öğeler `path` klasörünün değil, onlara eylem uygulanamaz
    pub fn is_leaving(&self) -> bool {
        self.leaving.is_some()
    }

    fn shown(&self) -> &Path {
        self.leaving.as_ref().map_or(&self.path, |l| &l.from)
    }

    /// Ekranda dosya listesi var; `lists_files` gidilen yeri, bu görüneni söyler
    pub fn shows_files(&self) -> bool {
        self.search.is_some() || !is_virtual(self.shown())
    }

    pub fn shows_pc(&self) -> bool {
        self.shown().as_os_str() == THIS_PC
    }

    /// Gidilen yerin görünümü. `saved` klasörün kayıtlı, kaydı yoksa varsayılan görünümünü verir.
    pub fn look(&self, saved: impl Fn(&Path) -> Look) -> Look {
        self.search.as_ref().and_then(|s| s.look).or(self.look).unwrap_or_else(|| saved(&self.path))
    }

    /// Ekrandaki listenin görünümü; yeni liste gelene kadar önceki klasörünki
    pub fn shown_look(&self, saved: impl Fn(&Path) -> Look) -> Look {
        match &self.leaving {
            Some(l) => l.look.unwrap_or_else(|| saved(&l.from)),
            None => self.look(saved),
        }
    }

    pub fn take_opened(&mut self) -> bool {
        std::mem::take(&mut self.opened)
    }

    pub fn is_loading(&self) -> bool {
        self.loader.is_some() || self.waiting.is_some()
    }

    /// Durum çubuğunda gösterilecek bir bekleme var
    pub fn waits_visibly(&self) -> bool {
        let started = self.loader.as_ref().map(|_| self.load_started);
        started.into_iter().chain(self.waiting).any(|since| since.elapsed() >= QUIET_WAIT)
    }

    /// Dosya yoluyla açılmış, henüz okunmamış sekme dosyanın klasörünü gösterip dosyayı seçer
    pub fn show_file_in_folder(&mut self) {
        let file = std::path::absolute(&self.path).unwrap_or_else(|_| self.path.clone());
        if let Some(dir) = file.parent() {
            self.path = dir.to_path_buf();
            self.select_after_load = Some(file);
        }
    }

    pub fn navigate(&mut self, path: PathBuf, push_history: bool, ctx: &egui::Context) {
        let path = normalize(&path);
        if push_history && path != self.path && !self.path.as_os_str().is_empty() {
            self.back.push(self.visit());
            self.forward.clear();
        }
        self.open(Visit::new(path), ctx);
    }

    /// Klasörün şu anki hâli
    fn visit(&self) -> Visit {
        // Yükleme bitmediyse listede henüz geri gelecek konum yok
        if let Some(v) = &self.restore {
            return Visit { path: self.path.clone(), ..v.clone() };
        }
        if self.search.is_some() {
            return Visit::new(self.path.clone());
        }
        let name = |i: usize| self.entries.get(i).map(|e| e.name.clone());
        Visit {
            path: self.path.clone(),
            scroll: self.restore_scroll.unwrap_or(self.scroll),
            selection: self.selection.iter().filter_map(|&i| name(i)).collect(),
            cursor: self.cursor.and_then(name),
            anchor: self.anchor.and_then(name),
            collapsed_groups: self.collapsed_groups.clone(),
        }
    }

    /// Kullanıcı yükleme sürerken bir şey seçtiyse ya da kaydırdıysa onunki kalır
    fn restore_visit(&mut self) {
        let Some(v) = self.restore.take() else { return };
        if self.select_after_load.is_some() || !self.selection.is_empty() || self.cursor.is_some() {
            return;
        }
        for (i, e) in self.entries.iter().enumerate() {
            if v.selection.contains(&e.name) {
                self.selection.insert(i);
            }
            if v.cursor.as_ref() == Some(&e.name) {
                self.cursor = Some(i);
            }
            if v.anchor.as_ref() == Some(&e.name) {
                self.anchor = Some(i);
            }
        }
        if v.scroll > 0.0 && self.scroll == 0.0 {
            self.restore_scroll = Some(v.scroll);
        }
    }

    fn open(&mut self, visit: Visit, ctx: &egui::Context) {
        let own = self.look.take();
        let look = self.search.as_ref().and_then(|s| s.look).or(own);
        self.cancel_search();
        // Arka arkaya gezinirken süre uzamaz, ekranda hep ilk ayrılınan klasör kalır
        let leaving = self.leaving.take().or_else(|| {
            (!self.lazy).then(|| Leaving { from: std::mem::take(&mut self.path), look, until: Instant::now() + LEAVE_TIME })
        });
        self.lazy = false;
        self.opened = true;
        self.load_requested = false;
        self.folder_access.clear();
        self.path = visit.path.clone();
        self.filter.clear();
        self.error = None;
        self.restore = Some(visit);
        self.cursor_path = None;
        if self.is_home() {
            self.clear_list();
            self.loader = None;
            self.restore = None;
            self.watch = None;
            self.watch_rx = None;
            self.free_space = None;
            self.load_time = None;
            return;
        }
        self.leaving = leaving;
        if self.leaving.is_none() {
            self.clear_list();
        }
        self.free_space = None;
        self.refresh_free_space(ctx);
        self.load(true, ctx);
        self.start_watch(ctx);
    }

    /// `view` de hemen boşalır: sekme görünüm yeniden kurulmadan ayrılırsa eski sıralar çizilirdi
    fn empty_list(&mut self) {
        self.entries.clear();
        self.view.clear();
        self.groups.clear();
        self.selection.clear();
        self.cursor = None;
        self.anchor = None;
        self.view_dirty = true;
    }

    /// Önceki klasörün listesini bırakır, görünümü yeni klasöre hazırlar
    fn clear_list(&mut self) {
        self.leaving = None;
        self.empty_list();
        self.collapsed_groups = self.restore.as_ref().map(|v| v.collapsed_groups.clone()).unwrap_or_default();
        self.scroll = 0.0;
        self.restore_scroll = Some(0.0);
    }

    pub fn go_back(&mut self, ctx: &egui::Context) {
        if let Some(v) = self.back.pop() {
            self.forward.push(self.visit());
            self.select_after_load = None;
            self.open(v, ctx);
        }
    }

    pub fn go_forward(&mut self, ctx: &egui::Context) {
        if let Some(v) = self.forward.pop() {
            self.back.push(self.visit());
            self.select_after_load = None;
            self.open(v, ctx);
        }
    }

    /// Sıradaki geri ya da ileri klasörü silinmiş, geçmişten düşer. Arada o kaldığı için
    /// art arda gelen aynı klasöre de gidilmez.
    pub fn drop_missing(&mut self, forward: bool) {
        let list = if forward { &mut self.forward } else { &mut self.back };
        list.pop();
        while list.last().is_some_and(|v| v.path == self.path) {
            list.pop();
        }
    }

    pub fn go_up(&mut self, ctx: &egui::Context) {
        if self.search.is_some() {
            self.exit_search(ctx);
            return;
        }
        if let Some(parent) = self.up_target() {
            if !self.is_home() {
                self.select_after_load = Some(self.path.clone());
            }
            self.navigate(parent, true, ctx);
        }
    }

    pub fn up_target(&self) -> Option<PathBuf> {
        if self.search.is_some() || self.path.as_os_str().is_empty() {
            return None;
        }
        if self.is_pc() {
            return Some(PathBuf::new());
        }
        // Sürücü kökünün üstü Explorer'daki gibi "Bu bilgisayar"
        Some(self.path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(THIS_PC)))
    }

    /// `progressive`: girdileri geldikçe göster (ilk açılış). Aksi halde eski liste
    /// yeni liste hazır olana kadar ekranda kalır — yenilemede titreme olmaz.
    pub fn load(&mut self, progressive: bool, ctx: &egui::Context) {
        if self.is_home() || self.lazy {
            return;
        }
        // Önceki klasörün listesi yeni klasörün yenilenmiş hâli sayılmasın
        self.progressive = progressive || self.is_leaving();
        if progressive && !self.is_leaving() {
            self.empty_list();
        }
        self.pending.clear();
        self.load_started = Instant::now();
        self.loader = Some(fsutil::spawn_load(self.path.clone(), ctx.clone()));
        ctx.request_repaint_after(QUIET_WAIT);
    }

    fn start_watch(&mut self, ctx: &egui::Context) {
        self.watch = None;
        let (watch_tx, watch_rx) = channel();
        self.watch_rx = Some(watch_rx);
        let (path, ctx) = (self.path.clone(), ctx.clone());
        std::thread::spawn(move || {
            let (tx, changed) = channel();
            let w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if let Ok(ev) = res {
                    if !matches!(ev.kind, notify::EventKind::Access(_)) {
                        let _ = tx.send(());
                        ctx.request_repaint();
                    }
                }
            });
            if let Ok(mut w) = w {
                if w.watch(&path, RecursiveMode::NonRecursive).is_ok() {
                    let _ = watch_tx.send(Watch { _watcher: w, changed });
                }
            }
        });
    }

    /// Yenile: klasör erişilemezken kurulamayan izleyici de yeniden denenir
    pub fn refresh(&mut self, ctx: &egui::Context) {
        if self.is_home() || self.lazy {
            return;
        }
        self.refresh_free_space(ctx);
        self.load(false, ctx);
        if self.watch.is_none() {
            self.start_watch(ctx);
        }
    }

    /// `roots`: aranacak klasörler. Bu bilgisayar'da bunlar sürücü kökleridir.
    pub fn start_search(&mut self, roots: Vec<PathBuf>, ctx: &egui::Context) {
        let pattern = Pattern::new(&self.filter);
        if pattern.is_empty() || self.lazy {
            return;
        }
        self.cancel_search();
        self.loader = None;
        self.leaving = None;
        self.empty_list();
        self.search = Some(Search {
            query: self.filter.trim().to_string(),
            look: None,
            handle: fsutil::spawn_search(roots, pattern, !self.is_home(), ctx.clone()),
            done: false,
            started: Instant::now(),
            elapsed: Duration::ZERO,
            ext: None,
            ext_counts: Vec::new(),
            counted: 0,
            counted_at: Instant::now(),
            touched: false,
            unseen: false,
            built_at: None,
            built: None,
        });
        // Klasörün kaydırma konumu sonuçlara taşınmasın
        self.scroll = 0.0;
        self.restore_scroll = Some(0.0);
        // Sonuçlar zaten eşleşiyor; liste filtresini temizle
        self.filter.clear();
    }

    pub fn cancel_search(&mut self) {
        if let Some(s) = self.search.take() {
            s.handle.cancel.store(true, Relaxed);
        }
    }

    pub fn exit_search(&mut self, ctx: &egui::Context) {
        if self.search.is_some() {
            self.cancel_search();
            if self.is_home() {
                // Bu bilgisayar'da yüklenecek klasör yok, sonuçları elle temizle
                self.empty_list();
            } else {
                self.load(true, ctx);
            }
        }
    }

    fn swap_in(&mut self, new: Vec<Entry>) {
        let name_of = |i: Option<usize>, es: &Vec<Entry>| i.and_then(|i| es.get(i)).map(|e| e.name.clone());
        let sel: HashSet<String> = self.selection.iter().filter_map(|&i| self.entries.get(i)).map(|e| e.name.clone()).collect();
        let cur = name_of(self.cursor, &self.entries);
        let anc = name_of(self.anchor, &self.entries);
        self.entries = new;
        self.selection.clear();
        self.cursor = None;
        self.anchor = None;
        for (i, e) in self.entries.iter().enumerate() {
            if sel.contains(&e.name) {
                self.selection.insert(i);
            }
            if cur.as_deref() == Some(e.name.as_str()) {
                self.cursor = Some(i);
            }
            if anc.as_deref() == Some(e.name.as_str()) {
                self.anchor = Some(i);
            }
        }
        self.view_dirty = true;
    }

    pub fn refresh_free_space(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let (path, ctx) = (self.path.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(crate::win::disk_space(&path));
            ctx.request_repaint();
        });
        self.free_rx = Some(rx);
    }

    /// Arka plan kanallarını boşaltır. Her karede tüm sekmeler için çağrılır.
    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(Ok(v)) = self.free_rx.as_ref().map(|rx| rx.try_recv()) {
            self.free_space = v;
            self.free_rx = None;
        }
        let mut finished = false;
        if let Some(rx) = self.loader.take() {
            loop {
                match rx.try_recv() {
                    Ok(LoadMsg::Batch(v)) => {
                        if self.progressive {
                            if self.is_leaving() {
                                self.clear_list();
                            }
                            self.entries.extend(v);
                            self.view_dirty = true;
                        } else {
                            self.pending.extend(v);
                        }
                    }
                    Ok(LoadMsg::Done) => {
                        self.error = None;
                        finished = true;
                        break;
                    }
                    Ok(LoadMsg::Error(e)) => {
                        self.error = Some(e);
                        finished = true;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        finished = true;
                        break;
                    }
                }
            }
            if !finished {
                self.loader = Some(rx);
            }
        }
        if let Some(l) = &self.leaving {
            let left = l.until.saturating_duration_since(Instant::now());
            if finished || left.is_zero() {
                self.clear_list();
            } else {
                ctx.request_repaint_after(left);
            }
        }
        if finished {
            self.load_time = Some(self.load_started.elapsed());
            if !self.progressive && self.error.is_none() {
                let new = std::mem::take(&mut self.pending);
                self.swap_in(new);
            }
            if self.error.is_none() {
                self.restore_visit();
            }
            self.view_dirty = true;
        }

        // Canlı izleme: olayları toparla, kısa gecikmeyle sessizce yenile
        if let Some(Ok(w)) = self.watch_rx.as_ref().map(|rx| rx.try_recv()) {
            self.watch = Some(w);
            self.watch_rx = None;
        }
        if let Some(w) = &self.watch {
            let mut got = false;
            while w.changed.try_recv().is_ok() {
                got = true;
            }
            if got && self.search.is_none() && self.refresh_at.is_none() {
                self.refresh_at = Some(Instant::now() + Duration::from_millis(120));
            }
        }
        if let Some(t) = self.refresh_at {
            let now = Instant::now();
            if now >= t && self.loader.is_none() {
                self.refresh_at = None;
                self.refresh_free_space(ctx);
                self.load(false, ctx);
            } else {
                ctx.request_repaint_after(t.saturating_duration_since(now).max(Duration::from_millis(16)));
            }
        }

        if let Some(s) = &mut self.search {
            loop {
                match s.handle.rx.try_recv() {
                    Ok(SearchMsg::Batch(v)) => {
                        self.entries.extend(v);
                        s.unseen = true;
                    }
                    Ok(SearchMsg::Done) | Err(TryRecvError::Disconnected) => {
                        if !s.done {
                            s.done = true;
                            s.elapsed = s.started.elapsed();
                            self.view_dirty = true;
                        }
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            if s.unseen && s.built_at.is_none_or(|t| t.elapsed() >= SEARCH_REBUILD) {
                self.view_dirty = true;
            }
            if !s.done {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
    }

    /// Arama sonuçlarındaki uzantıları gerekirse yeniden sayar
    pub fn count_search_extensions(&mut self) {
        let Some(s) = &mut self.search else { return };
        let n = self.entries.len();
        if s.counted != n && (s.done || s.counted_at.elapsed() > Duration::from_millis(500)) {
            s.ext_counts = fsutil::top_extensions(&self.entries, 8);
            s.counted = n;
            s.counted_at = Instant::now();
        }
    }

    pub fn rebuild_view(&mut self, key: SortKey, asc: bool, show_hidden: bool, group_by_date: bool) {
        if self.is_leaving() {
            return;
        }
        let pat = Pattern::new(&self.filter);
        let ext = self.search.as_ref().and_then(|s| s.ext.as_deref());
        let entries = &self.entries;
        // Kullanıcı sonuçlara dokunduysa eski satırlar yerinde kalır, yeniler sona eklenir.
        // Sıralama ya da süzgeç değiştiyse liste baştan kurulur.
        let settings: ViewSettings = (key, asc, show_hidden, self.filter.clone(), ext.map(String::from));
        let interacted = !self.selection.is_empty() || self.cursor.is_some();
        let kept = match &self.search {
            Some(s) if !s.done && (s.touched || interacted) => s.built.as_ref().filter(|(_, b)| *b == settings).map(|(n, _)| *n),
            _ => None,
        };
        let mut old = if kept.is_some() { std::mem::take(&mut self.view) } else { Vec::new() };
        self.view = (kept.unwrap_or(0)..entries.len())
            .filter(|&i| {
                let e = &entries[i];
                (show_hidden || !e.hidden) && (pat.is_empty() || pat.matches(&e.name_lower)) && ext.is_none_or(|x| !e.is_dir && e.ext == x)
            })
            .collect();
        let cmp = |&a: &usize, &b: &usize| fsutil::compare(&entries[a], &entries[b], key, asc);
        // Büyük klasörlerde (ör. WinSxS) tüm çekirdeklerle sırala; küçüklerde iş parçacığı maliyetine değmez
        if self.view.len() > 4000 {
            use rayon::slice::ParallelSliceMut;
            self.view.par_sort_by(cmp);
        } else {
            self.view.sort_by(cmp);
        }
        if kept.is_some() {
            old.append(&mut self.view);
            self.view = old;
        }
        if let Some(s) = &mut self.search {
            s.touched |= interacted;
            s.unseen = false;
            s.built_at = Some(Instant::now());
            s.built = Some((entries.len(), settings));
        }
        self.groups.clear();
        if group_by_date && self.search.is_none() {
            // Explorer gibi: en yeni grup üstte, grup içinde seçili sıralama korunur (kararlı sıralama)
            let now = chrono::Local::now();
            let bucket = |i: usize| fsutil::date_group(entries[i].modified, now);
            self.view.sort_by_key(|&i| bucket(i));
            let mut all = std::mem::take(&mut self.view);
            let mut k = 0;
            while k < all.len() {
                let b = bucket(all[k]);
                let end = k + all[k..].iter().take_while(|&&i| bucket(i) == b).count();
                let label = fsutil::DATE_GROUPS[b as usize].to_string();
                let collapsed = self.collapsed_groups.contains(&label);
                let start = self.view.len();
                if !collapsed {
                    self.view.extend_from_slice(&all[k..end]);
                }
                self.groups.push(Group { label, start, len: self.view.len() - start, collapsed });
                k = end;
            }
            all.clear();
        }
        self.view_dirty = false;
        self.view_stamp = selection::stamp();

        if let Some(p) = &self.select_after_load {
            if let Some(i) = entries.iter().position(|e| &e.path == p) {
                self.selection.clear();
                self.selection.insert(i);
                self.cursor = Some(i);
                self.anchor = Some(i);
                self.scroll_to_cursor = true;
                self.select_after_load = None;
            } else if self.loader.is_none() {
                self.select_after_load = None;
            }
        }
    }

    /// `restore_scroll` bu karede uygulanabiliyorsa verir. İçerik o konuma yetecek kadar
    /// uzayana ya da yükleme bitene dek bekler.
    pub fn take_restore_scroll(&mut self, content_h: f32, view_h: f32) -> Option<f32> {
        // Ekrandaki hâlâ önceki klasörün listesiyse yerinden oynamasın
        if self.is_leaving() {
            return None;
        }
        let y = self.restore_scroll?;
        if self.is_loading() && content_h - view_h < y {
            return None;
        }
        self.restore_scroll = None;
        Some(y.min((content_h - view_h).max(0.0)))
    }

    /// Görünüm çizilince kaydırma konumunu saklar
    pub fn scrolled(&mut self, y: f32) {
        if self.is_leaving() {
            return;
        }
        self.scroll = y;
        if y > 0.0 {
            self.touch();
        }
    }

    /// Kullanıcı listeyle ilgilendi: süren aramanın sonuçları artık yerinden oynamaz
    pub fn touch(&mut self) {
        if let Some(s) = &mut self.search {
            s.touched = true;
        }
    }

    pub fn cursor_row(&self) -> Option<usize> {
        let c = self.cursor?;
        self.view.iter().position(|&i| i == c)
    }

    /// Görünen seçili öğelerin özeti. Liste ancak seçim ya da görünüm değişince gezilir.
    pub fn selection_totals(&self) -> Totals {
        if self.selection.is_empty() {
            return Totals::default();
        }
        let key = (self.selection.stamp(), self.view_stamp);
        let (cached, totals) = self.totals.get();
        if cached == key {
            return totals;
        }
        let mut totals = Totals::default();
        for &i in self.view.iter().filter(|i| self.selection.contains(i)) {
            totals.count += 1;
            totals.size += self.entries[i].size;
            totals.first.get_or_insert(i);
        }
        self.totals.set((key, totals));
        totals
    }

    /// `selected_entries` listesinin ilk öğesi, listeyi kurmadan
    pub fn first_selected(&self) -> Option<&Entry> {
        if self.is_leaving() {
            return None;
        }
        let i = self.selection_totals().first.or_else(|| self.cursor.filter(|c| self.view.contains(c)))?;
        self.entries.get(i)
    }

    /// Komutların uygulanacağı öğeler: seçim, seçim yoksa imlecin olduğu öğe
    pub fn selected_entries(&self) -> Vec<&Entry> {
        if self.is_leaving() || self.selection_totals().count < 2 {
            return self.first_selected().into_iter().collect();
        }
        self.view.iter().filter(|i| self.selection.contains(i)).map(|&i| &self.entries[i]).collect()
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        self.selected_entries().into_iter().map(|e| e.path.clone()).collect()
    }

    pub fn select_only(&mut self, entry_idx: usize) {
        self.selection.clear();
        self.selection.insert(entry_idx);
        self.cursor = Some(entry_idx);
        self.anchor = Some(entry_idx);
    }

    pub fn select_range_to(&mut self, row: usize) {
        let anchor_row = self.anchor.and_then(|a| self.view.iter().position(|&i| i == a)).unwrap_or(row);
        let (lo, hi) = if anchor_row <= row { (anchor_row, row) } else { (row, anchor_row) };
        self.selection.clear();
        self.selection.extend(self.view[lo..=hi].iter().copied());
        self.cursor = Some(self.view[row]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Yükleme bitene kadar kareleri taklit eder
    fn settle(t: &mut Tab, ctx: &egui::Context) {
        let started = Instant::now();
        while t.is_loading() {
            assert!(started.elapsed() < Duration::from_secs(30));
            t.poll(ctx);
            std::thread::sleep(Duration::from_millis(1));
        }
        t.rebuild_view(SortKey::Name, true, true, false);
    }

    fn index(t: &Tab, name: &str) -> usize {
        t.entries.iter().position(|e| e.name == name).unwrap()
    }

    fn selected(t: &Tab) -> Vec<usize> {
        t.selection.iter().copied().collect()
    }

    #[test]
    fn back_and_forward_restore_the_position() {
        let root = std::env::temp_dir().join(format!("swift-explorer-visit-{}", std::process::id()));
        std::fs::create_dir_all(root.join("alt")).unwrap();
        for n in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(root.join(n), b"x").unwrap();
        }
        let ctx = egui::Context::default();
        let mut t = Tab::new_lazy(root.clone());
        t.ensure_loaded(&ctx);
        settle(&mut t, &ctx);
        t.restore_scroll = None;
        t.scroll = 420.0;
        t.selection = [index(&t, "a.txt"), index(&t, "c.txt")].into_iter().collect();
        t.cursor = Some(index(&t, "c.txt"));
        t.anchor = Some(index(&t, "a.txt"));
        t.collapsed_groups.insert("Dün".into());

        t.navigate(root.join("alt"), true, &ctx);
        settle(&mut t, &ctx);
        assert_eq!(t.restore_scroll, Some(0.0));
        assert!(t.collapsed_groups.is_empty());
        // Araya giren dosya sıraları kaydırsa da aynı adlar seçilir
        std::fs::write(root.join("0.txt"), b"x").unwrap();
        std::fs::remove_file(root.join("a.txt")).unwrap();
        t.go_back(&ctx);
        settle(&mut t, &ctx);
        assert_eq!(t.path, root);
        assert_eq!(t.restore_scroll, Some(420.0));
        assert_eq!(selected(&t), [index(&t, "c.txt")]);
        assert_eq!(t.cursor, Some(index(&t, "c.txt")));
        assert!(t.collapsed_groups.contains("Dün"));

        t.go_forward(&ctx);
        settle(&mut t, &ctx);
        assert_eq!(t.path, root.join("alt"));
        assert!(t.selection.is_empty());

        t.go_up(&ctx);
        settle(&mut t, &ctx);
        assert_eq!(selected(&t), [index(&t, "alt")]);

        // Yükleme bitmeden geçilen klasörün konumu geçmişte korunur
        t.go_back(&ctx);
        t.go_back(&ctx);
        t.go_forward(&ctx);
        t.go_back(&ctx);
        settle(&mut t, &ctx);
        assert_eq!(t.path, root);
        assert_eq!(selected(&t), [index(&t, "c.txt")]);
        drop(t);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn previous_list_stays_visible_but_inert() {
        let root = std::env::temp_dir().join(format!("swift-explorer-leaving-{}", std::process::id()));
        std::fs::create_dir_all(root.join("alt")).unwrap();
        std::fs::write(root.join("a.txt"), b"x").unwrap();
        let ctx = egui::Context::default();
        let mut t = Tab::new_lazy(root.clone());
        t.ensure_loaded(&ctx);
        settle(&mut t, &ctx);
        t.select_only(index(&t, "a.txt"));
        assert_eq!(t.selected_paths(), [root.join("a.txt")]);

        t.navigate(root.join("alt"), true, &ctx);
        // Cevap vermeyen bir ağ klasörü gibi
        let (tx, rx) = channel();
        t.loader = Some(rx);
        t.poll(&ctx);
        t.rebuild_view(SortKey::Size, true, true, false);
        assert!(t.is_leaving());
        assert_eq!(t.view.len(), 2);
        assert!(t.selected_paths().is_empty());

        // İkinci gezinme süreyi baştan başlatmaz
        let until = t.leaving.as_ref().unwrap().until;
        t.navigate(root.join("yok"), true, &ctx);
        assert_eq!(t.leaving.as_ref().unwrap().until, until);
        t.leaving.as_mut().unwrap().until = Instant::now();
        let (_keep, rx) = channel();
        t.loader = Some(rx);
        t.poll(&ctx);
        assert!(!t.is_leaving() && t.is_loading() && t.entries.is_empty() && t.view.is_empty());
        drop((tx, t));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn leaving_right_after_closing_a_search_draws_no_stale_rows() {
        let root = std::env::temp_dir().join(format!("swift-explorer-exit-search-{}", std::process::id()));
        std::fs::create_dir_all(root.join("alt")).unwrap();
        std::fs::write(root.join("a.txt"), b"x").unwrap();
        let ctx = egui::Context::default();
        let mut t = Tab::new_lazy(root.clone());
        t.ensure_loaded(&ctx);
        settle(&mut t, &ctx);
        t.filter = "a".into();
        t.start_search(vec![root.clone()], &ctx);
        while !t.search.as_ref().unwrap().done {
            t.poll(&ctx);
        }
        t.rebuild_view(SortKey::Name, true, true, false);
        assert_eq!(t.view.len(), 2);

        t.exit_search(&ctx);
        t.navigate(root.join("alt"), true, &ctx);
        let (tx, rx) = channel();
        t.loader = Some(rx);
        t.poll(&ctx);
        t.rebuild_view(SortKey::Name, true, true, false);
        assert!(t.is_leaving());
        assert!(t.view.iter().all(|&i| i < t.entries.len()));
        drop((tx, t));
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod look_tests {
    use super::*;

    const fn look(view: usize) -> Look {
        Look { sort: SortKey::Name, asc: true, view }
    }

    fn saved(p: &Path) -> Look {
        look(if p.ends_with("eski") { 1 } else { 2 })
    }

    fn looks(t: &Tab) -> (usize, usize) {
        (t.shown_look(saved).view, t.look(saved).view)
    }

    #[test]
    fn new_look_arrives_with_the_new_list() {
        let root = std::env::temp_dir().join(format!("swift-explorer-look-{}", std::process::id()));
        let (old, new) = (root.join("eski"), root.join("yeni"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        let ctx = egui::Context::default();
        let mut t = Tab::new_lazy(old.clone());
        assert!(!t.take_opened());
        t.ensure_loaded(&ctx);
        assert!(t.take_opened() && !t.take_opened());
        assert_eq!(looks(&t), (1, 1));

        // Cevap vermeyen bir klasöre gidilirken eski liste eski görünümüyle kalır
        let stall = |t: &mut Tab| {
            let (tx, rx) = channel();
            t.loader = Some(rx);
            tx
        };
        let arrive = |t: &mut Tab, tx: std::sync::mpsc::Sender<LoadMsg>| {
            tx.send(LoadMsg::Batch(vec![])).unwrap();
            t.poll(&ctx);
        };
        t.navigate(new.clone(), true, &ctx);
        let tx = stall(&mut t);
        assert_eq!(looks(&t), (1, 2));
        arrive(&mut t, tx);
        assert_eq!(looks(&t), (2, 2));

        // Şifreli klasörde seçilen görünüm sekmeyle gider, sonraki klasöre taşınmaz
        t.look = Some(look(4));
        t.navigate(old, true, &ctx);
        let tx = stall(&mut t);
        assert_eq!(looks(&t), (4, 1));
        arrive(&mut t, tx);
        assert_eq!(looks(&t), (1, 1));

        // Aramada seçilen görünüm aramayla biter
        t.filter = "a".into();
        t.start_search(vec![], &ctx);
        assert_eq!(looks(&t), (1, 1));
        t.search.as_mut().unwrap().look = Some(look(3));
        assert_eq!(looks(&t), (3, 3));
        t.exit_search(&ctx);
        assert_eq!(looks(&t), (1, 1));
        t.filter = "a".into();
        t.start_search(vec![], &ctx);
        t.search.as_mut().unwrap().look = Some(look(3));
        t.navigate(new, true, &ctx);
        assert_eq!(looks(&t), (3, 2));
        drop(t);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;

    fn entry(name: &str, size: u64) -> Entry {
        Entry {
            name: name.into(),
            name_lower: name.to_lowercase(),
            path: PathBuf::from(name),
            is_dir: false,
            size,
            modified: None,
            created: None,
            hidden: false,
            ext: String::new(),
            thumbnail: false,
            plain_dir: false,
        }
    }

    fn tab(names: &[&str]) -> Tab {
        let mut t = Tab::blank();
        t.entries = names.iter().zip(1..).map(|(n, size)| entry(n, size)).collect();
        t.rebuild_view(SortKey::Name, true, false, false);
        t
    }

    /// Önbellekteki özet, listeyi baştan gezince bulunanla aynı olmalı
    fn check(t: &Tab) {
        let sel: Vec<usize> = t.view.iter().copied().filter(|i| t.selection.contains(i)).collect();
        let fresh = Totals { count: sel.len(), size: sel.iter().map(|&i| t.entries[i].size).sum(), first: sel.first().copied() };
        assert_eq!(t.selection_totals(), fresh);
        assert_eq!(t.selection_totals(), fresh);
        assert_eq!(t.first_selected().map(|e| &e.name), t.selected_entries().first().map(|e| &e.name));
    }

    #[test]
    fn selection_totals_follow_every_change() {
        let mut t = tab(&["d", "a", "c", "b"]);
        check(&t);
        assert!(t.first_selected().is_none());
        t.select_only(2);
        check(&t);
        t.selection.insert(0);
        check(&t);
        t.selection.remove(&2);
        check(&t);
        t.select_range_to(0);
        check(&t);
        t.selection = t.view.iter().copied().collect();
        check(&t);
        assert_eq!(t.selection_totals().size, 10);
        t.selection = t.view.iter().copied().filter(|&i| i != 3).collect();
        check(&t);
        t.filter = "a".into();
        t.rebuild_view(SortKey::Name, true, false, false);
        check(&t);
        assert_eq!(t.selection_totals().count, 1);
        t.filter.clear();
        t.rebuild_view(SortKey::Name, false, false, false);
        check(&t);
        t.swap_in(vec![entry("a", 70), entry("z", 5)]);
        t.rebuild_view(SortKey::Name, true, false, false);
        check(&t);
        assert_eq!(t.selection_totals().size, 70);
        t.selection.clear();
        check(&t);
        assert_eq!(t.selected_entries().len(), usize::from(t.cursor.is_some()));
    }

    fn searching(names: &[&str]) -> (Tab, std::sync::mpsc::Sender<SearchMsg>) {
        let (tx, rx) = channel();
        let mut t = tab(&[]);
        t.search = Some(Search {
            query: String::new(),
            look: None,
            handle: SearchHandle { rx, cancel: Default::default(), scanned: Default::default() },
            done: false,
            started: Instant::now(),
            elapsed: Duration::ZERO,
            ext: None,
            ext_counts: vec![],
            counted: 0,
            counted_at: Instant::now(),
            touched: false,
            unseen: false,
            built_at: None,
            built: None,
        });
        receive(&mut t, &tx, names);
        (t, tx)
    }

    /// Bir parti sonuç yollar ve bekleme süresi dolmuş gibi listeyi kurar
    fn receive(t: &mut Tab, tx: &std::sync::mpsc::Sender<SearchMsg>, names: &[&str]) {
        tx.send(SearchMsg::Batch(names.iter().map(|n| entry(n, 1)).collect())).unwrap();
        t.search.as_mut().unwrap().built_at = None;
        t.poll(&egui::Context::default());
        assert!(t.view_dirty);
        t.rebuild_view(SortKey::Name, true, false, false);
    }

    fn names(t: &Tab) -> String {
        t.view.iter().map(|&i| t.entries[i].name.as_str()).collect()
    }

    #[test]
    fn scroll_is_restored_once_the_list_is_long_enough() {
        let mut t = tab(&["a"]);
        let (_tx, rx) = channel();
        t.loader = Some(rx);
        t.restore_scroll = Some(500.0);
        assert_eq!(t.take_restore_scroll(600.0, 300.0), None);
        assert_eq!(t.take_restore_scroll(800.0, 300.0), Some(500.0));
        assert_eq!(t.take_restore_scroll(800.0, 300.0), None);
        // Klasör kısaldıysa yükleme bitince elden gelen uygulanır
        t.restore_scroll = Some(500.0);
        t.loader = None;
        assert_eq!(t.take_restore_scroll(700.0, 300.0), Some(400.0));
    }

    #[test]
    fn untouched_search_results_stay_sorted() {
        let (mut t, tx) = searching(&["d", "b"]);
        assert_eq!(names(&t), "bd");
        receive(&mut t, &tx, &["c", "a"]);
        assert_eq!(names(&t), "abcd");
    }

    #[test]
    fn touched_search_results_keep_their_rows() {
        let (mut t, tx) = searching(&["d", "b"]);
        t.select_only(0);
        receive(&mut t, &tx, &["c", "a"]);
        assert_eq!(names(&t), "bdac");
        // Seçim kaldırılsa da liste yerinde kalır
        t.selection.clear();
        t.cursor = None;
        receive(&mut t, &tx, &["0"]);
        assert_eq!(names(&t), "bdac0");
        // Sütun başlığına tıklanınca baştan sıralanır
        t.rebuild_view(SortKey::Name, false, false, false);
        assert_eq!(names(&t), "dcba0");
        t.rebuild_view(SortKey::Name, true, false, false);
        receive(&mut t, &tx, &["1"]);
        assert_eq!(names(&t), "0abcd1");
        // Arama bitince de
        tx.send(SearchMsg::Done).unwrap();
        t.poll(&egui::Context::default());
        assert!(t.view_dirty);
        t.rebuild_view(SortKey::Name, true, false, false);
        assert_eq!(names(&t), "01abcd");
    }

    #[test]
    fn search_batches_wait_for_the_rebuild_interval() {
        let (mut t, tx) = searching(&["b"]);
        tx.send(SearchMsg::Batch(vec![entry("a", 1)])).unwrap();
        t.poll(&egui::Context::default());
        assert!(!t.view_dirty);
        assert_eq!(names(&t), "b");
    }
}
