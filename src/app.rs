//! Arayüz: Windows 11 Dosya Gezgini düzeni — sekmeler, gezinme çubuğu, komut çubuğu,
//! gezinti bölmesi (ağaç), Giriş sayfası, ayrıntılar/simge görünümleri, ayrıntılar bölmesi.

mod actions;
mod address;
mod command_bar;
mod command_palette;
mod config;
mod details;
mod dialogs;
mod file_ops;
mod files;
mod glyphs;
mod grid;
mod keys;
mod lookup;
mod menus;
mod overlays;
mod pages;
mod password;
mod preview;
mod quick_look;
mod sidebar;
mod status;
mod tab_strip;
mod theme;
mod widgets;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use egui::{Align, Align2, Color32, CornerRadius, DragAndDrop, Key, Layout, Modifiers, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use egui_extras::{Column, TableBuilder};
use serde::{Deserialize, Serialize};

use crate::folder_lock::{self, FolderLock};
use crate::fsutil::{self, Conflict, Entry, Job, JobKind, Locker, PreviewData, Retry, SortKey};
use crate::scheme;
use crate::shell::{self, ImageCache, Img, MenuResult};
use crate::tab::{normalize, Look, Tab, THIS_PC};
use crate::win::{self, DriveInfo};

use actions::*;
use config::*;
use dialogs::ConflictDialog;
use file_ops::*;
use details::*;
use files::*;
use glyphs::*;
use grid::*;
use keys::*;
use lookup::*;
use menus::*;
use overlays::*;
use password::PasswordOutcome;
use preview::*;
use sidebar::*;
use tab_strip::*;
use theme::*;
use widgets::*;

pub(crate) use actions::valid_name;
pub use config::{prefetch_startup, unregister};

/// Görünüm seviyeleri: 0 = Ayrıntılar, diğerleri simge boyutu (mantıksal piksel)
const VIEW_LEVELS: [(u32, &str); 5] = [(0, "Ayrıntılar"), (32, "Küçük simgeler"), (48, "Orta simgeler"), (96, "Büyük simgeler"), (256, "Çok büyük simgeler")];

const ICONS: &str = "icons";

const FLUENT: &str = "fluent";

#[derive(Clone)]
struct DragPaths(Vec<PathBuf>);

enum Action {
    Navigate(PathBuf),
    OpenEntry(PathBuf, bool),
    OpenSelected,
    Up,
    Back,
    Forward,
    Refresh,
    NewTab(PathBuf),
    LoadTab,
    NewWindow,
    CloseTab(usize),
    ReopenTab,
    Copy,
    Cut,
    Paste,
    PasteInto(PathBuf),
    Delete { permanent: bool },
    Rename,
    NewFolder,
    NewFile,
    SelectAll,
    SelectNone,
    InvertSelection,
    CopyPath,
    Terminal(PathBuf),
    RunTerminal { name: String, args: String, dir: PathBuf },
    Properties(PathBuf),
    ShowInExplorer(PathBuf),
    OpenWith(PathBuf),
    ShellMenu { extended: bool },
    /// Seçimden bağımsız bir yolun Windows menüsü; kenar çubuğundaki "Bu bilgisayar" gibi
    NativeMenu { path: PathBuf, extended: bool },
    System(SysTool),
    CalcSize,
    FolderPassword(PathBuf),
    AddBookmark(PathBuf),
    RemoveBookmark(PathBuf),
    StartSearch,
    ExitSearch,
    Sort(SortKey),
    SetView(usize),
    DropPaths { paths: Vec<PathBuf>, target: PathBuf, ctrl: bool, shift: bool },
    Extract(PathBuf),
    Compress,
    ToggleSplit,
    ShellInvoke(u32),
    EditShellMenu,
    /// Seçili öğeleri öbür bölmenin klasörüne kopyala ya da taşı
    ToOtherPane { cut: bool },
    Undo,
    Redo,
}

/// Explorer'ın "Bu bilgisayar" menüsündeki Windows araçları
enum SysTool {
    Manage,
    MapDrive,
    DisconnectDrive,
    About,
}

enum Dialog {
    None,
    ConfirmDelete { paths: Vec<PathBuf> },
    Conflict(Box<ConflictDialog>),
    Help,
    Palette { query: String, sel: usize },
    /// Windows menü öğelerinden hangilerinin görüneceği: (kimlik, ad)
    ShellItems(Vec<(String, String)>),
    /// `names`: klasördeki adlar, pencere açılınca arka planda okunur
    BatchRename { items: Vec<crate::rename::Item>, rule: crate::rename::Rule, names: Option<Arc<OnceLock<crate::rename::Names>>> },
    #[cfg(not(windows))]
    Properties(Box<crate::properties::Properties>),
    Locked(Box<LockedDialog>),
    FolderPassword(Box<FolderPasswordDialog>),
}

enum FolderPasswordMode {
    Open { action: Action, tab: u64, verified: Vec<FolderLock>, lock: FolderLock },
    Set,
    Remove(FolderLock),
}

struct FolderPasswordDialog {
    folder: PathBuf,
    mode: FolderPasswordMode,
    password: String,
    confirmation: String,
    error: Option<String>,
    result: Option<std::sync::mpsc::Receiver<std::io::Result<PasswordOutcome>>>,
    focus: bool,
}

impl FolderPasswordDialog {
    fn new(folder: PathBuf, mode: FolderPasswordMode) -> Self {
        Self { folder, mode, password: String::new(), confirmation: String::new(), error: None, result: None, focus: true }
    }
}

/// Bir program açık tuttuğu için silinemeyen ya da taşınamayan öğeler
struct LockedDialog {
    items: Vec<(PathBuf, Retry)>,
    lockers: Vec<Locker>,
    /// Liste her saniye arka planda yenilenir; program kapanınca iş kendiliğinden yeniden denenir
    fresh: Arc<Mutex<Option<Vec<Locker>>>>,
    busy: Arc<AtomicBool>,
    checked: Instant,
}

/// Komut paletindeki bir satırın yaptığı iş
enum Cmd {
    Do(Action),
    Address,
    Search,
    Help,
    Fullscreen,
    Preview,
    Hidden,
    Extensions,
    Theme(u8),
}

enum UndoOp {
    Rename { from: PathBuf, to: PathBuf },
    Created(PathBuf),
    Moved(Vec<(PathBuf, PathBuf)>),
    Copied(Vec<PathBuf>),
    Trashed(Vec<PathBuf>),
    /// Toplu yeniden adlandırma: (eski, yeni)
    Renamed(Vec<(PathBuf, PathBuf)>),
}

struct Renaming {
    path: PathBuf,
    text: String,
    first: bool,
}

pub struct App {
    tabs: Vec<Tab>,
    active: usize,
    /// Sürüklenen sekmenin kimliği; sırası sürüklerken değişebilir
    tab_drag: Option<u64>,
    /// Kapatılan sekmelerin yolu ve sırası, sonuncusu en sonda. Kilitli klasörün de yalnız yolu tutulur.
    closed_tabs: Vec<(PathBuf, usize)>,
    /// Kaydı olmayan klasörlerin sıralaması ve görünümü
    default_look: Look,
    folder_looks: FolderLooks,
    show_hidden: bool,
    show_preview: bool,
    show_ext: bool,
    theme: u8,
    lang: u8,
    bookmarks: Vec<PathBuf>,
    recent: Vec<PathBuf>,
    tips_dismissed: bool,
    grouped: Vec<PathBuf>,
    background: bool,
    /// Sonraki açılışları bu süreç karşılıyor; kapanınca gizlenip bekleyebilir
    resident: bool,
    parked: bool,
    autostart: bool,
    previous_folder_app: Option<String>,
    /// Varsayılan dosya yöneticisi mi; menü ilk açılınca sorulur (Linux'ta bir süreç çalıştırır)
    default_fm: Option<bool>,
    /// Arka plandaki denetleyici okur; kapatılınca bir sonraki denetim atlanır
    auto_update: Arc<AtomicBool>,
    update_rx: std::sync::mpsc::Receiver<UpdateNews>,
    /// Güncelleme denetleyicisini uyandırır; `true` menüden istenen denetimdir
    update_wake: std::sync::mpsc::Sender<bool>,
    /// Bu süreçte denetleyici çalışıyor; Windows'ta yalnızca sonraki açılışları karşılayan süreçte
    checks_updates: bool,
    /// Menüden istenen denetim sürüyor
    update_checking: bool,
    /// Kullanıcı menüden yeniden başlatmayı seçti: kapanınca yeni sürüm pencereyle açılır
    restart_on_close: bool,
    last_update_check: Arc<AtomicU64>,
    /// Yeni sürüm kuruldu: pencere kapanınca gizlenmek yerine yeni sürüm başlatılır
    update_installed: bool,
    /// Oturum açılışında başladı: pencere hiç gösterilmeden beklemeye geçer
    #[cfg_attr(not(windows), allow(dead_code))]
    start_hidden: bool,
    /// Son sağlam pencere konumu ve boyutu, eframe'in kayıt biçiminde
    window_state: Option<String>,
    /// Bilinen klasörler (Masaüstü, İndirilenler…) — açılışta bir kez
    known: Vec<(&'static str, &'static str, PathBuf)>,
    /// Gezinti bölmesinde açık düğümler
    tree_open: std::collections::HashSet<PathBuf>,
    /// Okuyla az önce açılan düğüm ve o anki sekme; kilitli çıkarsa kapanır ve şifresi o sekmede sorulur
    tree_expanded: Option<(u64, PathBuf)>,
    tree_drag: TreeDrag,
    drives: Arc<Mutex<Vec<DriveInfo>>>,
    drives_refreshed: Instant,
    clipboard: Option<(Vec<PathBuf>, bool)>,
    /// Kesilen yollar; pano kesme durumundayken geçerlidir
    cut_paths: std::collections::HashSet<PathBuf>,
    jobs: Vec<Arc<Job>>,
    dir_sizes: Arc<Mutex<HashMap<PathBuf, u64>>>,
    dialog: Dialog,
    /// Pencere gizlenirken süren şifre koyma ve kaldırma işleri
    late_passwords: Vec<FolderPasswordDialog>,
    lookups: Lookups,
    address_edit: Option<String>,
    address_focus: bool,
    focus_search: bool,
    type_buf: String,
    type_time: Instant,
    toasts: Vec<Toast>,
    taskbar: TaskbarJobs,
    /// Sürüklenen ilk öğe, hedef ve aynı sürücüde olup olmadıkları; yanıt gelene dek `None`
    drag_volume: Arc<Mutex<(PathBuf, PathBuf, Option<bool>)>>,
    preview: Preview,
    /// Boşlukla açılan büyük önizleme görünüyor
    quick_look: bool,
    paste_prev: bool,
    last_title: String,
    images: ImageCache,
    type_names: HashMap<String, String>,
    hwnd: Option<isize>,
    renaming: Option<Renaming>,
    undo: History,
    ops: Ops,
    /// Sağ tık menüsüne eklenen Windows menü öğeleri; menü açıkken seçili öğeler için okunur
    shell_menu: shell::ShellMenu,
    item_menu: Option<ItemMenu>,
    /// Bu karede bir öğe menüsü çizildi
    shell_wanted: bool,
    hidden_shell: Vec<String>,
    col_widths: Vec<f32>,
    /// Yan yana iki bölme: soldaki ve sağdaki sekmenin sırası
    split: Option<[usize; 2]>,
    /// Klavyenin ve komutların gittiği bölme (0 sol, 1 sağ)
    focus: usize,
    /// Etkin klasör ve içinde bulunduğu git deposunun dalı
    git_branch: (PathBuf, Option<String>),
    /// Dal arka planda okunur; klasör değişince kanal yenilenir, eski klasörün sonucu düşer
    git_rx: Option<std::sync::mpsc::Receiver<Option<String>>>,
    /// Alt klasör listeleri (gezinti ağacı, adres çubuğu). Arka planda okunur; paylaşımlı
    /// tutulur ki her karede kopyalanmasın.
    subdirs: HashMap<PathBuf, Arc<[PathBuf]>>,
    subdirs_pending: std::collections::HashSet<PathBuf>,
    subdirs_tx: std::sync::mpsc::Sender<Subdirs>,
    subdirs_rx: std::sync::mpsc::Receiver<Subdirs>,
    grid_cols: usize,
    inject_release: Option<Pos2>,
    accent: Color32,
    zoom_acc: f32,
    marquee: Option<Marquee>,
    silent_jobs: Vec<usize>,
    saved_config: String,
    last_autosave: Instant,
    /// Açılış: pencere ilk içerik (liste + ikonlar) hazır olana dek gizli
    #[cfg_attr(not(windows), allow(dead_code))]
    started: Instant,
    frames: u32,
    revealed: bool,
    ctx: egui::Context,
}

/// Windows'un kendi sağ tık menüsü ve OLE sürükle-bırak yalnızca Windows'ta
const NATIVE_MENU: bool = cfg!(windows);

/// Shell ayrıştırma adları: ikonları doğrudan Windows'tan alınır
const HOME_SHELL: &str = "::{F874310E-B6B7-47DC-BC84-B9E6B38F5903}";

const NETWORK_SHELL: &str = "::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}";

/// Kenarlıksız pencereyi kenarlarından boyutlandırma (Windows'ta bunu WM_NCHITTEST yapar)
#[cfg(not(windows))]
fn resize_edges(ctx: &egui::Context) {
    use egui::viewport::ResizeDirection as D;
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)) {
        return;
    }
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
    let r = ctx.screen_rect();
    let b = 6.0;
    let (l, rt, t, bt) = (pos.x < r.left() + b, pos.x > r.right() - b, pos.y < r.top() + b, pos.y > r.bottom() - b);
    let (dir, icon) = match (l, rt, t, bt) {
        (true, _, true, _) => (D::NorthWest, egui::CursorIcon::ResizeNorthWest),
        (_, true, true, _) => (D::NorthEast, egui::CursorIcon::ResizeNorthEast),
        (true, _, _, true) => (D::SouthWest, egui::CursorIcon::ResizeSouthWest),
        (_, true, _, true) => (D::SouthEast, egui::CursorIcon::ResizeSouthEast),
        (true, ..) => (D::West, egui::CursorIcon::ResizeWest),
        (_, true, ..) => (D::East, egui::CursorIcon::ResizeEast),
        (_, _, true, _) => (D::North, egui::CursorIcon::ResizeNorth),
        (.., true) => (D::South, egui::CursorIcon::ResizeSouth),
        _ => return,
    };
    ctx.set_cursor_icon(icon);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
    }
}

/// eframe'in pencere konumunu sakladığı anahtar
const WINDOW_KEY: &str = "window";

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, start: Option<PathBuf>, hidden: bool) -> App {
        let mut app = Self::from_config(cc, start, hidden, load_config(), true);
        app.apply(Action::LoadTab);
        app.refresh_drives();
        app.watch_drives();
        app
    }

    fn from_config(cc: &eframe::CreationContext<'_>, start: Option<PathBuf>, hidden: bool, cfg: Config, connect: bool) -> App {
        let ctx = cc.egui_ctx.clone();
        setup_fonts(&ctx);

        let accent = theme_accent(cfg.theme);
        apply_lang(cfg.lang);
        load_cjk_fonts(&ctx);
        apply_theme(&ctx, accent, cfg.theme);

        let (paths, active) = startup_tabs(&cfg, start);
        let (subdirs_tx, subdirs_rx) = std::sync::mpsc::channel();
        let resident = connect && win::serve(ctx.clone());
        if resident && !crate::update::dev_build() {
            std::thread::spawn(win::refresh_default_file_manager);
        }
        let auto_update = Arc::new(AtomicBool::new(cfg.auto_update));
        // Aynı anda tek süreç güncellesin: sonraki açılışları karşılayan süreç
        let last_update_check = Arc::new(AtomicU64::new(cfg.last_update_check));
        let checks_updates = connect && (resident || !cfg!(windows)) && crate::update::enabled();
        let (update_rx, update_wake) = spawn_update_checker(checks_updates.then(|| auto_update.clone()), last_update_check.clone(), ctx.clone());
        let tabs = paths.into_iter().map(Tab::new_lazy).collect();

        App {
            tabs,
            active,
            tab_drag: None,
            closed_tabs: vec![],
            default_look: cfg.default_look(),
            folder_looks: cfg.folder_looks,
            show_hidden: cfg.show_hidden,
            show_preview: cfg.show_preview,
            show_ext: cfg.show_ext,
            theme: cfg.theme,
            lang: cfg.lang,
            bookmarks: cfg.bookmarks,
            recent: cfg.recent,
            tips_dismissed: cfg.tips_dismissed,
            grouped: cfg.grouped,
            background: cfg.background,
            resident,
            parked: false,
            autostart: connect && win::autostart(),
            previous_folder_app: cfg.previous_folder_app,
            default_fm: None,
            auto_update,
            update_rx,
            update_wake,
            checks_updates,
            update_checking: false,
            restart_on_close: false,
            last_update_check,
            update_installed: false,
            start_hidden: hidden,
            window_state: cc.storage.and_then(|s| s.get_string(WINDOW_KEY)),
            known: known_folders(),
            tree_open: Default::default(),
            tree_expanded: None,
            tree_drag: TreeDrag::default(),
            drives: Arc::new(Mutex::new(vec![])),
            drives_refreshed: Instant::now(),
            clipboard: None,
            cut_paths: Default::default(),
            jobs: vec![],
            dir_sizes: Arc::new(Mutex::new(HashMap::new())),
            dialog: Dialog::None,
            late_passwords: vec![],
            lookups: Lookups::default(),
            address_edit: None,
            address_focus: false,
            focus_search: false,
            type_buf: String::new(),
            type_time: Instant::now(),
            toasts: vec![],
            taskbar: TaskbarJobs::default(),
            drag_volume: Default::default(),
            preview: Preview::default(),
            quick_look: false,
            paste_prev: false,
            last_title: String::new(),
            images: ImageCache::new(&ctx),
            type_names: HashMap::new(),
            hwnd: None,
            renaming: None,
            git_branch: (PathBuf::new(), None),
            git_rx: None,
            split: None,
            focus: 0,
            shell_menu: shell::ShellMenu::new(&ctx),
            item_menu: None,
            shell_wanted: false,
            hidden_shell: cfg.hidden_shell_items,
            undo: History::default(),
            ops: Ops::new(),
            col_widths: cfg.col_widths,
            subdirs: HashMap::new(),
            subdirs_pending: Default::default(),
            subdirs_tx,
            subdirs_rx,
            grid_cols: 1,
            inject_release: None,
            accent,
            zoom_acc: 0.0,
            marquee: None,
            silent_jobs: vec![],
            saved_config: String::new(),
            last_autosave: Instant::now(),
            started: Instant::now(),
            frames: 0,
            revealed: false,
            ctx,
        }
    }

    fn refresh_drives(&self) {
        let store = self.drives.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let d = win::drives();
            *store.lock().unwrap() = d;
            ctx.request_repaint();
        });
    }

    /// USB bellek takılınca listeyi hemen yeniler. 20 saniyelik yenilemeyi beklemesin diye
    /// sürücü maskesine saniyede bir bakar; maske değişmedikçe arayüzü uyandırmaz.
    fn watch_drives(&self) {
        let store = self.drives.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let mut last = win::drive_mask();
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let mask = win::drive_mask();
                if mask != last {
                    last = mask;
                    *store.lock().unwrap() = win::drives();
                    ctx.request_repaint();
                }
            }
        });
    }

    /// Linux'ta pencere eframe'in ilk karesiyle görünür; yalnızca açılış ön
    /// sonuçlarından kullanılmayanları bırakır.
    #[cfg(not(windows))]
    fn reveal_when_ready(&mut self, _ctx: &egui::Context) {
        if !self.revealed {
            self.frames += 1;
            if self.frames >= 2 {
                crate::images::end_prefetch();
                self.revealed = true;
            }
        }
    }

    /// Pencereyi içerik hazır olunca tek seferde gösterir: önce boş liste,
    /// sonra tek tek beliren ikonlar yerine. En fazla 350 ms bekler.
    #[cfg(windows)]
    fn reveal_when_ready(&mut self, ctx: &egui::Context) {
        if self.revealed {
            return;
        }
        let Some(hwnd) = self.hwnd else { return };
        self.frames += 1;
        let ready = !self.tabs[self.active].is_loading() && !self.images.busy();
        if self.frames >= 2 && (ready || self.started.elapsed() >= Duration::from_millis(350)) {
            if std::mem::take(&mut self.start_hidden) {
                shell::end_startup_cloak();
                crate::images::end_prefetch();
                self.revealed = true;
                if self.resident {
                    self.park(hwnd);
                } else {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                return;
            }
            shell::set_cloak(hwnd, false);
            shell::end_startup_cloak();
            crate::images::end_prefetch();
            self.revealed = true;
        } else {
            ctx.request_repaint();
        }
    }

    fn tab(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    /// Kapatma: pencere gizlenir, süreç sonraki açılışı bekler
    fn park(&mut self, hwnd: isize) {
        self.parked = true;
        self.renaming = None;
        self.quick_look = false;
        self.dismiss_password_dialog(&self.ctx.clone());
        self.lookups.clear();
        for tab in &mut self.tabs {
            // Yolu sorulurken gizlenen sekme de sonraki açılışta baştan sorulsun
            if !tab.folder_access.is_empty() || tab.is_lazy() {
                tab.relock();
            }
        }
        self.save_config();
        win::park(hwnd);
    }

    /// Gizliyken gelen açılış. Klasörle açıldıysa o sekmeye geçer, yoksa yeni sekmede açar.
    fn reopen(&mut self, start: Option<PathBuf>) {
        // Pencere yeni içerik hazır olana dek gizli kalsın, açılıştaki gibi
        self.parked = false;
        self.revealed = false;
        self.frames = 0;
        self.started = Instant::now();
        self.dismiss_password_dialog(&self.ctx.clone());
        if let Some(p) = start.map(|p| normalize(&p)) {
            match self.tabs.iter().position(|t| t.path == p) {
                Some(i) => {
                    self.active = i;
                    // Beklerken klasöre şifre konmuş olabilir: denetim bitene kadar içeriği gösterilmez
                    self.tab().relock();
                    self.apply(Action::LoadTab);
                }
                None => self.apply(Action::NewTab(p)),
            }
        }
        self.refresh_drives();
        let _ = self.update_wake.send(false);
    }

    /// Explorer'ın gösterdiği ad: Giriş, Bu bilgisayar, sürücü etiketi, bilinen klasör adı ya da klasör adı
    fn loc_name(&self, p: &Path) -> String {
        if p.as_os_str().is_empty() {
            return crate::i18n::t("Giriş").into();
        }
        if p.as_os_str() == THIS_PC {
            return crate::i18n::t("Bu bilgisayar").into();
        }
        if p.parent().is_none() {
            if let Some(d) = self.drives.lock().unwrap().iter().find(|d| d.root == p) {
                return d.label.clone();
            }
        }
        if let Some((_, n, _)) = self.known.iter().find(|(_, _, k)| k == p) {
            return n.to_string();
        }
        path_label(p)
    }

    /// Konumun ikonu için Shell yolu (Giriş/Bu bilgisayar dahil)
    fn loc_icon(p: &Path) -> PathBuf {
        if p.as_os_str().is_empty() {
            PathBuf::from(HOME_SHELL)
        } else {
            p.to_path_buf()
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        #[cfg(feature = "screenshot")]
        crate::screenshot::tick(ctx);
        #[cfg(not(windows))]
        let _ = frame;
        #[cfg(not(windows))]
        resize_edges(ctx);
        #[cfg(windows)]
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        #[cfg(windows)]
        if self.hwnd.is_none() {
            if let Ok(h) = frame.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() {
                    let hwnd = w.hwnd.get();
                    self.hwnd = Some(hwnd);
                    shell::install_subclass(hwnd);
                    // eframe pencereyi ilk kareden sonra gösterir; o an DWM henüz
                    // GL yüzeyini almadığından bir kare beyaz parlar. Hazır olana dek gizle.
                    shell::set_cloak(hwnd, true);
                }
            }
        }

        if let Some(start) = win::take_reopen() {
            self.reopen(start);
        }
        self.poll_update();
        if self.update_installed && ctx.input(|i| i.viewport().close_requested()) {
            // Gizlenmek yerine çık; yeni sürüm arka planda bekleyecek
            if self.restart_on_close {
                crate::update::restart();
            } else if self.resident && self.background {
                crate::update::launch_hidden();
            }
        } else if self.resident && self.background && ctx.input(|i| i.viewport().close_requested()) {
            if let Some(hwnd) = self.hwnd {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.park(hwnd);
            }
        }

        let mut actions = Vec::new();
        self.shell_wanted = false;
        self.images.poll(ctx);
        if self.shell_menu.poll() {
            actions.push(Action::Rename);
        }
        self.reveal_when_ready(ctx);
        if self.revealed {
            crate::update::confirm_started();
        }
        if self.revealed && !self.parked {
            self.shell_menu.warm_up();
        }

        if !self.parked && matches!(self.dialog, Dialog::None) && self.tab().request_load() {
            self.apply(Action::LoadTab);
        }
        self.poll_subdirs();
        if !self.parked {
            self.poll_late_passwords(ctx);
            self.poll_lookups(ctx);
        }
        for t in &mut self.tabs {
            t.poll(ctx);
        }
        for t in &mut self.tabs {
            if t.take_opened() {
                if t.folder_access.is_empty() {
                    self.folder_looks.touch(&t.path, unix_now());
                } else {
                    // Şifre başka bir yoldan ya da pencereden konmuş olabilir
                    self.folder_looks.forget(&t.path);
                }
            }
            if t.view_dirty {
                let look = t.look(|p| self.folder_looks.get(p).unwrap_or(self.default_look));
                let grouped = self.grouped.contains(&t.path);
                t.rebuild_view(look.sort, look.asc, self.show_hidden, grouped);
            }
        }
        // Yeni oluşturulan öğe listeye gelince yerinde adlandırmaya geç
        {
            let t = &mut self.tabs[self.active];
            if let Some(p) = t.rename_after_load.clone() {
                if let Some(e) = t.entries.iter().find(|e| e.path == p) {
                    self.renaming = Some(Renaming { path: p, text: e.name.clone(), first: true });
                    t.rename_after_load = None;
                } else if !t.is_loading() && t.select_after_load.is_none() {
                    t.rename_after_load = None;
                }
            }
        }
        // Son klasörler
        let cur = self.tabs[self.active].path.clone();
        if !crate::tab::is_virtual(&cur) && self.tabs[self.active].folder_access.is_empty() && !self.tabs[self.active].is_lazy() && self.recent.first() != Some(&cur) {
            self.recent.retain(|p| p != &cur);
            self.recent.insert(0, cur);
            self.recent.truncate(30);
        }

        // Biten işler → geri-al kaydı + bildirim
        let mut finished = Vec::new();
        self.jobs.retain(|j| {
            let f = j.finished.load(Relaxed);
            if f {
                finished.push(j.clone());
            }
            !f
        });
        for j in finished {
            let key = Arc::as_ptr(&j) as usize;
            let silent = self.silent_jobs.contains(&key);
            let history = self.settle_history(key, &j);
            self.silent_jobs.retain(|k| *k != key);
            let pairs = j.pairs.lock().unwrap().clone();
            let pair_count = pairs.len();
            if !silent && !pairs.is_empty() {
                match j.kind {
                    JobKind::Transfer if j.cut => self.undo.push(UndoOp::Moved(pairs)),
                    JobKind::Transfer => self.undo.push(UndoOp::Copied(pairs.into_iter().map(|(_, d)| d).collect())),
                    JobKind::Delete if !j.permanent => self.undo.push(UndoOp::Trashed(pairs.into_iter().map(|(s, _)| s).collect())),
                    JobKind::Archive => pairs.into_iter().for_each(|(_, d)| self.undo.push(UndoOp::Created(d))),
                    _ => {}
                }
            }
            let errs = j.errors.lock().unwrap().clone();
            let locked = std::mem::take(&mut *j.locked.lock().unwrap());
            if !locked.is_empty() && matches!(self.dialog, Dialog::None) {
                let lockers = j.lockers.lock().unwrap().clone();
                self.dialog = Dialog::Locked(Box::new(LockedDialog {
                    items: locked,
                    lockers,
                    fresh: Arc::new(Mutex::new(None)),
                    busy: Arc::new(AtomicBool::new(false)),
                    checked: Instant::now(),
                }));
            } else if let Some(first) = errs.first() {
                let more = if errs.len() > 1 { crate::i18n::tf(" (+{} hata)", &[&(errs.len() - 1)]) } else { String::new() };
                self.toast(format!("{first}{more}"), true);
            } else if j.cancel.load(Relaxed) {
                self.toast(crate::i18n::tf("İptal edildi: {}", &[&j.label]), false);
            } else if let Some(text) = history {
                self.toast(text, false);
            } else if j.kind == JobKind::Delete && !j.permanent {
                self.trashed_toast(pair_count, !silent && pair_count > 0);
            } else if j.kind == JobKind::Transfer && j.started.elapsed() > Duration::from_secs(2) {
                self.toast(crate::i18n::tf("Diske yazıldı, sürücüyü çıkarabilirsiniz: {}", &[&j.label]), false);
            }
        }
        self.poll_ops();
        if !self.jobs.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        // Ayarları/sekmeleri değiştiyse arada bir kaydet (çökme veya zorla kapatmada kaybolmasın)
        if self.last_autosave.elapsed() > Duration::from_secs(3) {
            self.last_autosave = Instant::now();
            self.save_config();
        }
        if self.drives_refreshed.elapsed() > Duration::from_secs(20) {
            self.drives_refreshed = Instant::now();
            self.refresh_drives();
        }
        ctx.request_repaint_after(Duration::from_secs(20));

        // Dışarıdan sürüklenip bırakılan dosyalar → bu klasöre kopyala
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if !dropped.is_empty() {
            let t = &self.tabs[self.active];
            if !t.is_home() && t.search.is_none() {
                let dest = t.path.clone();
                self.start_transfer(dropped, dest, false);
            }
        }

        self.handle_keys(ctx, &mut actions);
        self.close_covered_quick_look();

        // Explorer düzeni: sekme şeridi, gezinme satırı, komut çubuğu (aralarında ince çizgiler),
        // solda gezinti bölmesi, altta durum çubuğu
        let pl = pal(ctx.style().visuals.dark_mode);
        let hline = |ctx: &egui::Context, rect: Rect| {
            ctx.layer_painter(egui::LayerId::background()).hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0_f32, pl.line));
        };
        egui::TopBottomPanel::top("tabs").exact_height(TITLE_H).frame(egui::Frame::new().fill(pl.strip).inner_margin(egui::Margin { left: 8, right: 0, top: 0, bottom: 0 })).show_separator_line(false).show(ctx, |ui| {
            self.tab_bar(ui, &mut actions);
        });
        let r = egui::TopBottomPanel::top("nav").frame(egui::Frame::new().fill(pl.nav).inner_margin(egui::Margin { left: 8, right: 12, top: 8, bottom: 8 })).show_separator_line(false).show(ctx, |ui| {
            self.nav_bar(ui, &mut actions);
        });
        hline(ctx, r.response.rect);
        let r = egui::TopBottomPanel::top("cmd").frame(egui::Frame::new().fill(pl.content).inner_margin(egui::Margin { left: 12, right: 12, top: 7, bottom: 7 })).show_separator_line(false).show(ctx, |ui| {
            self.command_bar(ui, &mut actions);
        });
        hline(ctx, r.response.rect);
        egui::TopBottomPanel::bottom("status").exact_height(23.0).frame(egui::Frame::new().fill(pl.status).inner_margin(egui::Margin { left: 14, right: 8, top: 0, bottom: 0 })).show_separator_line(false).show(ctx, |ui| {
            self.status_bar(ui, &mut actions);
        });
        egui::SidePanel::left("nav_pane").resizable(true).default_width(158.0).width_range(120.0..=450.0).frame(egui::Frame::new().fill(pl.content).inner_margin(egui::Margin { left: 0, right: 0, top: 0, bottom: 0 })).show(ctx, |ui| {
            self.sidebar(ui, &mut actions);
        });
        if self.show_preview {
            egui::SidePanel::right("preview").resizable(true).default_width(320.0).width_range(220.0..=900.0).frame(egui::Frame::new().fill(pl.content).inner_margin(12)).show(ctx, |ui| {
                self.preview_panel(ui, &mut actions);
            });
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(pl.content).inner_margin(egui::Margin { left: 6, right: 4, top: 2, bottom: 0 })).show(ctx, |ui| {
            // Sekme şeridinde az önce seçilen sekme odaktaki bölmeye geçsin
            self.sync_split();
            match self.split {
                Some(panes) => self.split_panes(ui, panes, &mut actions),
                None => self.pane(ui, &mut actions),
            }
        });

        self.show_quick_look(ctx, &mut actions);
        self.dialogs(ctx, &mut actions);
        self.overlays(ctx);
        self.drag_overlay(ctx);

        // Pencereden dışarı sürükleme → Windows'un sürükle-bırak'ı (masaüstü, Explorer, diğer uygulamalar)
        if let Some(p) = DragAndDrop::payload::<DragPaths>(ctx) {
            ctx.request_repaint();
            if let Some(hwnd) = self.hwnd {
                if shell::cursor_outside_window(hwnd) && ctx.input(|i| i.pointer.primary_down()) {
                    let paths = p.0.clone();
                    DragAndDrop::clear_payload(ctx);
                    self.marquee = None;
                    shell::drag_out(&paths);
                    self.inject_release = Some(ctx.input(|i| i.pointer.latest_pos()).unwrap_or_default());
                    ctx.request_repaint();
                }
            }
        }

        self.follow_tree_drag(ctx, &actions);
        for a in actions {
            self.apply(a);
        }
        if self.shell_wanted {
            self.shell_menu.request(self.tabs[self.active].selected_paths());
        } else {
            self.shell_menu.release();
        }

        let t = &self.tabs[self.active];
        let title = format!("{} — Swift Explorer", if t.is_home() { self.loc_name(&t.path) } else { t.path.display().to_string() });
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        #[cfg(feature = "screenshot")]
        crate::screenshot::input_hook(raw);
        // OLE sürükleme / yerel menü fare bırakma olayını yuttu; egui'ye bildir
        if let Some(pos) = self.inject_release.take() {
            raw.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: raw.modifiers });
            raw.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed: false, modifiers: raw.modifiers });
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        // eframe pencere konumunu bundan hemen önce yazar. Simge durumundaki pencerede
        // boyut 0, konum -32000 gelir; bu kalırsa sonraki açılış köşede minicik başlar.
        let broken = self.ctx.input(|i| {
            let v = i.viewport();
            v.minimized == Some(true) || v.inner_rect.is_some_and(|r| r.width() < 640.0 || r.height() < 400.0)
        });
        if broken {
            if let Some(w) = &self.window_state {
                storage.set_string(WINDOW_KEY, w.clone());
            }
        } else {
            self.window_state = storage.get_string(WINDOW_KEY);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        for t in &mut self.tabs {
            t.cancel_search();
        }
        self.save_config();
        self.finish_ops();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bekleyen yollar öğrenilip eylemler uygulanana ya da şifre sorulana kadar bekler
    fn settle(app: &mut App) {
        let ctx = app.ctx.clone();
        let started = Instant::now();
        while !app.lookups.is_empty() && matches!(app.dialog, Dialog::None) {
            assert!(started.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(1));
            app.poll_lookups(&ctx);
        }
    }

    fn apply(app: &mut App, action: Action) {
        app.apply(action);
        settle(app);
    }

    fn enter_folder_password(app: &mut App, password: &str) {
        let ctx = app.ctx.clone();
        let Dialog::FolderPassword(prompt) = &mut app.dialog else { panic!("password prompt is missing") };
        prompt.password = password.into();
        let input = egui::RawInput {
            events: vec![egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }],
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| app.dialogs(ctx, &mut Vec::new()));
    }

    fn submit_folder_password(app: &mut App, password: &str) {
        let ctx = app.ctx.clone();
        enter_folder_password(app, password);
        let Dialog::FolderPassword(prompt) = &mut app.dialog else { panic!("password prompt closed before validation") };
        let result = prompt.result.take().unwrap().recv_timeout(Duration::from_secs(30)).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(result).unwrap();
        prompt.result = Some(rx);
        let _ = ctx.run(egui::RawInput::default(), |ctx| app.dialogs(ctx, &mut Vec::new()));
        settle(app);
    }

    #[test]
    fn navigation_prompts_again_after_leaving_a_locked_folder() {
        let root = std::env::temp_dir().join(format!("swift-explorer-password-navigation-{}", std::process::id()));
        let locked = root.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::write(locked.join("secret.txt"), b"secret").unwrap();
        folder_lock::create(&locked, "folder password").unwrap();

        let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        let mut app = App::from_config(&cc, Some(locked.clone()), false, Config::default(), false);
        assert!(app.tab().is_lazy());
        assert!(app.tab().entries.is_empty());
        apply(&mut app, Action::LoadTab);
        submit_folder_password(&mut app, "wrong password");
        assert!(app.tab().is_lazy());
        assert!(app.tab().entries.is_empty());
        assert!(matches!(&app.dialog, Dialog::FolderPassword(prompt) if prompt.error.is_some()));
        submit_folder_password(&mut app, "folder password");
        assert!(matches!(app.dialog, Dialog::None));
        assert_eq!(app.tab().path, locked);
        assert!(!app.tab().is_lazy());
        // Şifreli klasörde seçilen görünüm sekmede kalır, klasörün yolu kaydedilmez
        apply(&mut app, Action::SetView(3));
        assert_eq!(app.look().view, 3);
        assert!(app.folder_looks.get(&locked).is_none());

        apply(&mut app, Action::Up);
        apply(&mut app, Action::Back);
        assert_eq!(app.tab().path, root);
        assert!(matches!(app.dialog, Dialog::FolderPassword(_)));

        app.dialog = Dialog::None;
        apply(&mut app, Action::FolderPassword(locked.clone()));
        submit_folder_password(&mut app, "folder password");
        assert!(folder_lock::own_lock(&locked).unwrap().is_none());
        apply(&mut app, Action::Navigate(locked.clone()));
        assert_eq!(app.tab().path, locked);
        assert_eq!(app.look().view, 0);
        apply(&mut app, Action::SetView(3));
        assert!(app.folder_looks.get(&locked).is_some());

        apply(&mut app, Action::FolderPassword(locked.clone()));
        let Dialog::FolderPassword(prompt) = &mut app.dialog else { panic!("password setup is missing") };
        prompt.confirmation = "folder password".into();
        submit_folder_password(&mut app, "folder password");
        assert!(matches!(app.dialog, Dialog::None));
        assert!(app.tab().is_lazy());
        assert!(app.tab().entries.is_empty());
        assert!(app.folder_looks.get(&locked).is_none());
        // Şifresi sorulmamış sekmede de kayıt oluşmaz
        apply(&mut app, Action::SetView(3));
        assert!(app.folder_looks.get(&locked).is_none());

        // Erişilemeyen klasörün sekmesi kapanmaz, klasör gelince aynı sekmede açılır
        let late = root.join("late");
        apply(&mut app, Action::NewTab(late.clone()));
        assert!(app.tab().is_lazy() && app.tab().error.is_some());
        assert_eq!(app.tab().path, late);
        std::fs::create_dir(&late).unwrap();
        apply(&mut app, Action::LoadTab);
        assert!(!app.tab().is_lazy() && app.tab().error.is_none());

        // Ağaçtaki kilitli düğümün geç cevabı başka sekmeyi ya da yeni gezinmeyi etkilemez
        let secret = root.join("secret");
        std::fs::create_dir(&secret).unwrap();
        folder_lock::create(&secret, "folder password").unwrap();
        let expand = |app: &mut App, tab: u64| {
            app.subdirs.remove(&secret);
            app.tree_open.insert(secret.clone());
            app.tree_expanded = Some((tab, secret.clone()));
            app.subdirs_cached(&secret);
        };
        let answer = |app: &mut App| {
            let started = Instant::now();
            while !app.subdirs_pending.is_empty() {
                assert!(started.elapsed() < Duration::from_secs(30));
                std::thread::sleep(Duration::from_millis(1));
                app.poll_subdirs();
            }
            assert!(!app.tree_open.contains(&secret));
            settle(app);
        };
        let (here, other) = (app.tab().id, app.tabs[0].id);
        expand(&mut app, other);
        answer(&mut app);
        assert!(matches!(app.dialog, Dialog::None));
        expand(&mut app, here);
        app.apply(Action::Navigate(root.clone()));
        answer(&mut app);
        assert!(matches!(app.dialog, Dialog::None));
        assert_eq!(app.tab().path, root);
        expand(&mut app, here);
        answer(&mut app);
        assert!(matches!(app.dialog, Dialog::FolderPassword(_)));
        app.dialog = Dialog::None;
        apply(&mut app, Action::Navigate(late.clone()));

        // Silinen klasör geçmişten düşer, sıradaki Geri ondan öncekine gider
        let gone = root.join("gone");
        std::fs::create_dir(&gone).unwrap();
        apply(&mut app, Action::Navigate(root.clone()));
        apply(&mut app, Action::Navigate(gone.clone()));
        apply(&mut app, Action::Up);
        std::fs::remove_dir(&gone).unwrap();
        apply(&mut app, Action::Back);
        assert_eq!(app.tab().path, root);
        apply(&mut app, Action::Back);
        assert_eq!(app.tab().path, late);

        // Cevap, istendiği sekmeye uygulanır; kapanan sekmeninki düşer
        let id = app.tab().id;
        app.apply(Action::Navigate(root.clone()));
        app.active = 0;
        settle(&mut app);
        assert_eq!(app.active, 0);
        assert_eq!(app.tabs.iter().find(|t| t.id == id).unwrap().path, root);
        app.active = 1;
        app.apply(Action::Navigate(late.clone()));
        apply(&mut app, Action::CloseTab(1));
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tab().path, locked);

        // Şifre konurken pencere gizlenirse klasör yine kilitlenir
        apply(&mut app, Action::Navigate(late.clone()));
        assert!(!app.tab().is_lazy());
        app.recent = vec![late.clone(), root.clone()];
        apply(&mut app, Action::FolderPassword(late.clone()));
        let Dialog::FolderPassword(prompt) = &mut app.dialog else { panic!("password setup is missing") };
        prompt.confirmation = "folder password".into();
        enter_folder_password(&mut app, "folder password");
        let ctx = app.ctx.clone();
        app.dismiss_password_dialog(&ctx);
        assert!(matches!(app.dialog, Dialog::None));
        assert!(app.tab().is_lazy() && app.tab().entries.is_empty());
        let started = Instant::now();
        while !app.late_passwords.is_empty() {
            assert!(started.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(1));
            app.poll_late_passwords(&ctx);
        }
        assert!(folder_lock::own_lock(&late).unwrap().is_some());
        assert!(app.tab().is_lazy());
        assert_eq!(app.recent, [root.clone()]);
        apply(&mut app, Action::LoadTab);
        assert!(matches!(app.dialog, Dialog::FolderPassword(_)));
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }
}
