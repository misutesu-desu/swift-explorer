//! Dosya sistemi tarafı: girdiler, sıralama, desen eşleme, arka plan yükleyici/arama/işler.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::folder_lock::FolderLock;

const ATTR_READONLY: u32 = 0x1;
const ATTR_HIDDEN: u32 = 0x2;
const ATTR_SYSTEM: u32 = 0x4;
pub const ATTR_DIR: u32 = 0x10;
const ATTR_REPARSE: u32 = 0x400;

/// Windows dosya öznitelikleri. Diğer sistemlerde aynı bitler üretilir:
/// adı nokta ile başlayan gizli, sembolik bağlantı "reparse point" sayılır.
#[cfg(windows)]
pub fn attributes(_path: &Path, md: &fs::Metadata) -> u32 {
    use std::os::windows::fs::MetadataExt;
    md.file_attributes()
}

#[cfg(not(windows))]
pub fn attributes(path: &Path, md: &fs::Metadata) -> u32 {
    let mut a = 0;
    if md.file_type().is_symlink() {
        a |= ATTR_REPARSE;
        if fs::metadata(path).is_ok_and(|m| m.is_dir()) {
            a |= ATTR_DIR;
        }
    } else if md.is_dir() {
        a |= ATTR_DIR;
    }
    if path.file_name().is_some_and(|n| n.as_encoded_bytes().first() == Some(&b'.')) {
        a |= ATTR_HIDDEN;
    }
    a
}

/// Gizli ya da sistem dosyası
pub fn is_hidden_attr(a: u32) -> bool {
    a & (ATTR_HIDDEN | ATTR_SYSTEM) != 0
}

#[derive(Clone)]
pub struct Entry {
    pub name: String,
    pub name_lower: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub hidden: bool,
    pub ext: String,
    pub thumbnail: bool,
    /// Sıradan klasör: ikonu standart klasör ikonudur, tüm bu klasörler tek ikonu paylaşır.
    /// Windows klasöre özel ikonu (desktop.ini) yalnızca salt okunur ya da sistem
    /// özniteliği varsa uygular; bağlantı noktaları da ayrı tutulur.
    pub plain_dir: bool,
}

impl Entry {
    pub fn from_metadata(path: PathBuf, md: &fs::Metadata) -> Entry {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let attrs = attributes(&path, md);
        let is_dir = attrs & ATTR_DIR != 0;
        let ext = if is_dir {
            String::new()
        } else {
            path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
        };
        let thumbnail = !is_dir && has_thumbnail(&ext)
            && (attrs & ATTR_REPARSE == 0 || crate::folder_lock::required(&path).is_ok_and(|locks| locks.is_empty()));
        Entry {
            name_lower: name.to_lowercase(),
            name,
            path,
            is_dir,
            size: if is_dir { 0 } else { md.len() },
            modified: md.modified().ok(),
            created: md.created().ok(),
            hidden: is_hidden_attr(attrs),
            ext,
            thumbnail,
            plain_dir: cfg!(windows) && is_dir && attrs & (ATTR_READONLY | ATTR_SYSTEM | ATTR_REPARSE) == 0,
        }
    }
}

// ---------------------------------------------------------------- sıralama

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, Debug)]
pub enum SortKey {
    #[default]
    Name,
    Modified,
    Type,
    Size,
}

/// "dosya2" < "dosya10" olacak şekilde doğal karşılaştırma. Bellek ayırmaz: on binlerce
/// öğeyi sıralarken her karşılaştırmada String oluşturmak belirgin takılmaya yol açıyordu.
/// UTF-8 bayt sırası kod noktası sırasıyla aynıdır; rakamlar tek bayttır.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let (ca, cb) = (a[i], b[j]);
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let digits = |s: &[u8], mut k: usize| {
                while k < s.len() && s[k] == b'0' {
                    k += 1;
                }
                let start = k;
                while k < s.len() && s[k].is_ascii_digit() {
                    k += 1;
                }
                (start, k)
            };
            let (sa, ea) = digits(a, i);
            let (sb, eb) = digits(b, j);
            let o = (ea - sa).cmp(&(eb - sb)).then_with(|| a[sa..ea].cmp(&b[sb..eb]));
            if o != Ordering::Equal {
                return o;
            }
            i = ea;
            j = eb;
        } else {
            if ca != cb {
                return ca.cmp(&cb);
            }
            i += 1;
            j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

pub fn compare(a: &Entry, b: &Entry, key: SortKey, asc: bool) -> Ordering {
    // Explorer gibi: tarihe göre sıralarken klasörler dosyalarla karışır, diğerlerinde önce gelir
    if key != SortKey::Modified && a.is_dir != b.is_dir {
        return b.is_dir.cmp(&a.is_dir);
    }
    let name = || natural_cmp(&a.name_lower, &b.name_lower);
    let o = match key {
        SortKey::Name => name(),
        SortKey::Size => a.size.cmp(&b.size).then_with(name),
        SortKey::Modified => a.modified.cmp(&b.modified).then_with(name),
        SortKey::Type => a.ext.cmp(&b.ext).then_with(name),
    };
    if asc {
        o
    } else {
        o.reverse()
    }
}

// ---------------------------------------------------------------- desen

/// Boşlukla ayrılmış kelimelerin hepsi geçmeli; `*` veya `?` varsa joker karakter eşlemesi.
#[derive(Clone)]
pub struct Pattern {
    glob: Option<Vec<char>>,
    words: Vec<String>,
}

impl Pattern {
    pub fn new(q: &str) -> Pattern {
        let q = q.trim().to_lowercase();
        if q.contains('*') || q.contains('?') {
            Pattern { glob: Some(q.chars().collect()), words: vec![] }
        } else {
            Pattern { glob: None, words: q.split_whitespace().map(str::to_owned).collect() }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.glob.is_none() && self.words.is_empty()
    }

    pub fn matches(&self, name_lower: &str) -> bool {
        match &self.glob {
            Some(g) => wildcard(g, &name_lower.chars().collect::<Vec<_>>()),
            None => self.words.iter().all(|w| name_lower.contains(w.as_str())),
        }
    }
}

fn wildcard(p: &[char], s: &[char]) -> bool {
    let (mut pi, mut si, mut star, mut mark) = (0, 0, None, 0);
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

// ---------------------------------------------------------------- biçimlendirme

/// Explorer'ın "Değiştirme tarihi"ne göre grup adları, en yeniden en eskiye
pub const DATE_GROUPS: [&str; 8] = ["Bugün", "Dün", "Bu haftanın başlarında", "Geçen hafta", "Bu ayın başlarında", "Geçen ay", "Bu yılın başlarında", "Uzun zaman önce"];

/// `DATE_GROUPS` içindeki sıra
pub fn date_group(t: Option<SystemTime>, now: chrono::DateTime<chrono::Local>) -> u8 {
    use chrono::{Datelike, Duration as CDur};
    let Some(t) = t else { return 7 };
    let d = chrono::DateTime::<chrono::Local>::from(t).date_naive();
    let today = now.date_naive();
    if d >= today {
        return 0;
    }
    if d == today - CDur::days(1) {
        return 1;
    }
    let week_start = today - CDur::days(today.weekday().num_days_from_monday() as i64);
    if d >= week_start {
        return 2;
    }
    if d >= week_start - CDur::days(7) {
        return 3;
    }
    let month_start = today.with_day(1).unwrap_or(today);
    if d >= month_start {
        return 4;
    }
    let last_month = month_start - CDur::days(1);
    if d.year() == last_month.year() && d.month() == last_month.month() {
        return 5;
    }
    if d.year() == today.year() {
        return 6;
    }
    7
}

pub fn kind_label(e: &Entry) -> String {
    if e.is_dir {
        crate::i18n::t("Klasör").into()
    } else if e.ext.is_empty() {
        crate::i18n::t("Dosya").into()
    } else {
        crate::i18n::tf("{} dosyası", &[&e.ext.to_uppercase()])
    }
}

pub fn is_image(ext: &str) -> bool {
    matches!(ext, "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "ico" | "svg")
}

pub fn icon(e: &Entry) -> &'static str {
    if e.is_dir {
        return "📁";
    }
    match e.ext.as_str() {
        x if is_image(x) => "🖼",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "wma" | "opus" => "🎵",
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "flv" | "m4v" => "🎞",
        "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2" | "zst" | "cab" | "iso" => "📦",
        "exe" | "msi" | "bat" | "cmd" | "ps1" | "dll" | "sys" | "com" => "⚙",
        "pdf" => "📕",
        "doc" | "docx" | "odt" | "rtf" | "xls" | "xlsx" | "csv" | "ppt" | "pptx" => "📊",
        "lnk" | "url" => "🔗",
        "txt" | "md" | "log" | "ini" | "cfg" | "json" | "toml" | "yaml" | "yml" | "xml" | "html" | "css"
        | "js" | "ts" | "rs" | "py" | "c" | "cpp" | "h" | "cs" | "java" | "go" | "lua" | "sh" => "📝",
        _ => "📄",
    }
}

// ---------------------------------------------------------------- dizin yükleyici

pub enum LoadMsg {
    Batch(Vec<Entry>),
    Done,
    Error(String),
}

/// Dizini arka planda okur. Windows'ta `DirEntry::metadata` ek sistem çağrısı yapmaz
/// (FindNextFile verisinden gelir), bu yüzden büyük klasörler bile çok hızlı listelenir.
pub fn spawn_load(path: PathBuf, ctx: egui::Context) -> Receiver<LoadMsg> {
    if let Some(rx) = take_prefetch(&path) {
        return rx;
    }
    spawn_load_with(path, move || ctx.request_repaint())
}

/// Açılışta, pencere ve GPU hazırlanırken başlatılan dizin okuması
static PREFETCH: Mutex<Prefetch> = Mutex::new(Prefetch::Empty);

enum Prefetch {
    Empty,
    Reading(PathBuf, Receiver<LoadMsg>),
    /// Arayüz ilk klasörünü istedi; bundan sonra gelen ön okuma eskimiş liste bırakırdı
    Closed,
}

/// İlk sekmenin klasörünü pencere beklenmeden okumaya başlar; `spawn_load` aynı
/// yol için çağrılınca bu sonuç kullanılır.
pub fn prefetch(path: PathBuf) {
    let mut slot = PREFETCH.lock().unwrap();
    if matches!(*slot, Prefetch::Empty) {
        *slot = Prefetch::Reading(path.clone(), spawn_load_with(path, crate::images::repaint));
    }
}

fn take_prefetch(path: &Path) -> Option<Receiver<LoadMsg>> {
    match std::mem::replace(&mut *PREFETCH.lock().unwrap(), Prefetch::Closed) {
        Prefetch::Reading(p, rx) if p == path => Some(rx),
        _ => None, // başka bir yere gidildi; eski sonuç atılır
    }
}

fn spawn_load_with(path: PathBuf, repaint: impl Fn() + Send + 'static) -> Receiver<LoadMsg> {
    let (tx, rx) = channel();
    thread::spawn(move || {
        let rd = match fs::read_dir(&path) {
            Ok(rd) => rd,
            Err(e) => {
                let _ = tx.send(LoadMsg::Error(e.to_string()));
                repaint();
                return;
            }
        };
        let mut batch = Vec::with_capacity(1024);
        let mut last = Instant::now();
        for de in rd.flatten() {
            if crate::folder_lock::is_marker(Path::new(&de.file_name())) {
                continue;
            }
            if let Ok(md) = de.metadata() {
                batch.push(Entry::from_metadata(de.path(), &md));
            }
            if batch.len() >= 8192 || (last.elapsed() > Duration::from_millis(60) && !batch.is_empty()) {
                if tx.send(LoadMsg::Batch(std::mem::take(&mut batch))).is_err() {
                    return;
                }
                repaint();
                last = Instant::now();
            }
        }
        let _ = tx.send(LoadMsg::Batch(batch));
        let _ = tx.send(LoadMsg::Done);
        repaint();
    });
    rx
}

// ---------------------------------------------------------------- özyinelemeli arama

pub enum SearchMsg {
    Batch(Vec<Entry>),
    Done,
}

pub struct SearchHandle {
    pub rx: Receiver<SearchMsg>,
    pub cancel: Arc<AtomicBool>,
    pub scanned: Arc<AtomicU64>,
}

pub fn spawn_search(roots: Vec<PathBuf>, pattern: Pattern, root_open: bool, ctx: egui::Context) -> SearchHandle {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let scanned = Arc::new(AtomicU64::new(0));
    let (c, s) = (cancel.clone(), scanned.clone());
    thread::spawn(move || {
        roots.par_iter().filter(|r| root_open || crate::folder_lock::required(r).is_ok_and(|locks| locks.is_empty()))
            .for_each(|r| search_dir(r, root_open, &pattern, &tx, &c, &s));
        let _ = tx.send(SearchMsg::Done);
        ctx.request_repaint();
    });
    SearchHandle { rx, cancel, scanned }
}

fn search_dir(dir: &Path, open: bool, pat: &Pattern, tx: &Sender<SearchMsg>, cancel: &AtomicBool, scanned: &AtomicU64) {
    if cancel.load(Relaxed) || !open && crate::folder_lock::has_marker(dir) {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    scanned.fetch_add(1, Relaxed);
    let mut found = Vec::new();
    let mut subdirs = Vec::new();
    for de in rd.flatten() {
        let name = de.file_name();
        if crate::folder_lock::is_marker(Path::new(&name)) {
            continue;
        }
        let Ok(md) = de.metadata() else { continue };
        let path = de.path();
        let attrs = attributes(&path, &md);
        if attrs & ATTR_DIR != 0 && attrs & ATTR_REPARSE == 0 {
            subdirs.push(path.clone());
        }
        if pat.matches(&name.to_string_lossy().to_lowercase()) {
            found.push(Entry::from_metadata(path, &md));
        }
    }
    if !found.is_empty() && tx.send(SearchMsg::Batch(found)).is_err() {
        cancel.store(true, Relaxed);
        return;
    }
    subdirs.par_iter().for_each(|d| search_dir(d, false, pat, tx, cancel, scanned));
}

// ---------------------------------------------------------------- klasör boyutu

pub fn dir_size(dir: &Path, cancel: &AtomicBool) -> u64 {
    if cancel.load(Relaxed) {
        return 0;
    }
    let Ok(rd) = fs::read_dir(dir) else { return 0 };
    let mut total = 0;
    let mut subdirs = Vec::new();
    for de in rd.flatten() {
        let Ok(md) = de.metadata() else { continue };
        let attrs = attributes(&de.path(), &md);
        if attrs & ATTR_DIR != 0 {
            if attrs & ATTR_REPARSE == 0 {
                subdirs.push(de.path());
            }
        } else {
            total += md.len();
        }
    }
    total + subdirs.par_iter().map(|d| dir_size(d, cancel)).sum::<u64>()
}

// ---------------------------------------------------------------- özellikler penceresi

/// Özellikler penceresi için bir ağacın toplam boyutu ve öğe sayıları; arka planda dolar
#[cfg(not(windows))]
#[derive(Default)]
pub struct TreeStats {
    pub size: AtomicU64,
    /// Diskte kapladığı yer, blok sayısından
    pub on_disk: AtomicU64,
    pub files: AtomicU64,
    pub dirs: AtomicU64,
    pub done: AtomicBool,
    pub cancel: AtomicBool,
}

/// `path` bir dosyaysa onu, klasörse içindekileri sayar. Sembolik bağlantılar izlenmez.
#[cfg(not(windows))]
pub fn scan_tree(path: &Path, st: &TreeStats) {
    let Ok(md) = fs::symlink_metadata(path) else { return };
    if md.is_dir() {
        scan_dir(path, st);
    } else {
        add_file(&md, st);
    }
}

#[cfg(not(windows))]
fn add_file(md: &fs::Metadata, st: &TreeStats) {
    use std::os::unix::fs::MetadataExt;
    st.files.fetch_add(1, Relaxed);
    st.size.fetch_add(md.len(), Relaxed);
    st.on_disk.fetch_add(md.blocks() * 512, Relaxed);
}

#[cfg(not(windows))]
fn scan_dir(dir: &Path, st: &TreeStats) {
    if st.cancel.load(Relaxed) {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut subdirs = Vec::new();
    for de in rd.flatten() {
        let Ok(ft) = de.file_type() else { continue };
        if ft.is_dir() {
            st.dirs.fetch_add(1, Relaxed);
            subdirs.push(de.path());
        } else if let Ok(md) = de.metadata() {
            add_file(&md, st);
        }
    }
    subdirs.par_iter().for_each(|d| scan_dir(d, st));
}

/// "rwxr-xr-x" biçimi; özel bitler (setuid, setgid, sticky) ls gibi gösterilir
#[cfg(not(windows))]
pub fn mode_string(mode: u32) -> String {
    let bit = |m: u32, c: char| if mode & m != 0 { c } else { '-' };
    // Çalıştırma hanesi: özel bit varsa s/t (çalıştırılabilirse küçük, değilse büyük harf)
    let exec = |x: u32, special: u32, lower: char| match (mode & x != 0, mode & special != 0) {
        (true, true) => lower,
        (false, true) => lower.to_ascii_uppercase(),
        (true, false) => 'x',
        (false, false) => '-',
    };
    [
        bit(0o400, 'r'),
        bit(0o200, 'w'),
        exec(0o100, 0o4000, 's'),
        bit(0o040, 'r'),
        bit(0o020, 'w'),
        exec(0o010, 0o2000, 's'),
        bit(0o004, 'r'),
        bit(0o002, 'w'),
        exec(0o001, 0o1000, 't'),
    ]
    .iter()
    .collect()
}

#[cfg(not(windows))]
pub fn user_name(uid: u32) -> Option<String> {
    let mut buf = vec![0 as libc::c_char; 4096];
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut res: *mut libc::passwd = std::ptr::null_mut();
    let rc = unsafe { libc::getpwuid_r(uid, &mut pwd, buf.as_mut_ptr(), buf.len(), &mut res) };
    if rc != 0 || res.is_null() {
        return None;
    }
    Some(unsafe { std::ffi::CStr::from_ptr(pwd.pw_name) }.to_string_lossy().into_owned())
}

#[cfg(not(windows))]
pub fn group_name(gid: u32) -> Option<String> {
    let mut buf = vec![0 as libc::c_char; 4096];
    let mut grp: libc::group = unsafe { std::mem::zeroed() };
    let mut res: *mut libc::group = std::ptr::null_mut();
    let rc = unsafe { libc::getgrgid_r(gid, &mut grp, buf.as_mut_ptr(), buf.len(), &mut res) };
    if rc != 0 || res.is_null() {
        return None;
    }
    Some(unsafe { std::ffi::CStr::from_ptr(grp.gr_name) }.to_string_lossy().into_owned())
}

// ---------------------------------------------------------------- işler (kopyala/taşı/sil/boyut)

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    Transfer,
    Delete,
    Size,
    Restore,
    /// Zip açma ya da oluşturma; tek çifti oluşan klasör ya da dosyadır
    Archive,
}

/// Hedefte aynı adda öğe varsa ne yapılacağı
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Conflict {
    KeepBoth,
    Replace,
    Skip,
}

/// Aktarımda hedefte zaten bulunan öğeler için kararlar
pub struct Decisions {
    /// Kaynak yoluna göre. Hedef klasörün kendi yolu, içindeki bütün çakışmalar için geçerlidir.
    pub each: HashMap<PathBuf, Conflict>,
    /// Kararı olmayanlar, örneğin sorulduktan sonra hedefte beliren bir dosya
    pub other: Conflict,
}

impl From<Conflict> for Decisions {
    fn from(other: Conflict) -> Decisions {
        Decisions { each: HashMap::new(), other }
    }
}

pub struct Job {
    pub label: String,
    pub kind: JobKind,
    pub cut: bool,
    pub permanent: bool,
    pub started: Instant,
    pub total: AtomicU64,
    pub done: AtomicU64,
    pub files: AtomicU64,
    pub finished: AtomicBool,
    /// Kopyalama bitti, yazılanlar diske indiriliyor
    pub syncing: AtomicBool,
    pub cancel: AtomicBool,
    pub current: Mutex<String>,
    pub errors: Mutex<Vec<String>>,
    /// (kaynak, hedef) — geri alma için
    pub pairs: Mutex<Vec<(PathBuf, PathBuf)>>,
    /// Başka bir program açık tuttuğu için yapılamayanlar ve o programlar
    pub locked: Mutex<Vec<(PathBuf, Retry)>>,
    pub lockers: Mutex<Vec<Locker>>,
}

/// Dosyayı açık tutan süreç
#[derive(Clone)]
pub struct Locker {
    pub pid: u32,
    /// Başlama zamanı: PID sonradan başka sürece geçtiyse yanlış program kapatılmasın
    pub started: u64,
    pub name: String,
    pub exe: Option<PathBuf>,
    pub service: bool,
    pub has_window: bool,
    pub is_self: bool,
}

/// Kilit kalkınca kilitli öğe için yeniden denenecek iş
#[derive(Clone, PartialEq)]
pub enum Retry {
    Delete { permanent: bool },
    Transfer { dest: PathBuf, cut: bool },
    /// Taşımayı geri alırken ya da yinelerken öğenin tam yolu
    Move { to: PathBuf },
    /// Taşımada kopya diske yazıldı, yalnızca kaynağın silinmesi kaldı
    RemoveSource(Leftover),
}

/// Kopyalanmış ama silinememiş kaynak
#[derive(Clone, PartialEq)]
pub struct Leftover {
    /// Dosyanın kopyalanan hali, klasörde yok
    copied: Option<(u64, Option<SystemTime>)>,
    /// Öğe silinince boşalabilecek klasörler, alttaki önce
    dirs: Arc<[PathBuf]>,
}

/// Kilit sorgusu her hatada klasör tarar; çok hatalı işte süreyi sınırlar
const LOCK_CHECKS: usize = 20;

/// Bitmemiş işler; süreç güncelleme için kendini kapatmadan önce bakar
static RUNNING: AtomicUsize = AtomicUsize::new(0);

pub fn jobs_running() -> bool {
    RUNNING.load(Relaxed) > 0
}

/// Var olduğu sürece bitmemiş bir iş sayılır
pub struct Running(());

impl Running {
    pub fn start() -> Running {
        RUNNING.fetch_add(1, Relaxed);
        Running(())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.fetch_sub(1, Relaxed);
    }
}

impl Job {
    pub(crate) fn new(label: String, kind: JobKind) -> Arc<Job> {
        RUNNING.fetch_add(1, Relaxed);
        Arc::new(Job {
            label,
            kind,
            cut: false,
            permanent: false,
            started: Instant::now(),
            total: AtomicU64::new(0),
            done: AtomicU64::new(0),
            files: AtomicU64::new(0),
            finished: AtomicBool::new(false),
            syncing: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            current: Mutex::new(String::new()),
            errors: Mutex::new(Vec::new()),
            pairs: Mutex::new(Vec::new()),
            locked: Mutex::new(Vec::new()),
            lockers: Mutex::new(Vec::new()),
        })
    }
    pub(crate) fn finish(&self) {
        self.finished.store(true, Relaxed);
        RUNNING.fetch_sub(1, Relaxed);
    }
    pub(crate) fn err(&self, e: String) {
        self.errors.lock().unwrap().push(e);
    }
    /// Hatayı kaydeder; öğeyi bir program açık tutuyorsa onu da
    fn path_err(&self, path: &Path, retry: Retry, e: String, checks: &mut usize) {
        self.err(e);
        // Değiştiği için bırakılan dosyada bekleyecek bir kilit yok
        if *checks >= LOCK_CHECKS || matches!(&retry, Retry::RemoveSource(Leftover { copied: Some(c), .. }) if stamp(path).is_ok_and(|now| now != *c)) {
            return;
        }
        *checks += 1;
        let found = crate::win::lockers(&[path.to_path_buf()]);
        if found.is_empty() {
            return;
        }
        self.locked.lock().unwrap().push((path.to_path_buf(), retry));
        let mut all = self.lockers.lock().unwrap();
        for l in found {
            if !all.iter().any(|a| a.pid == l.pid && a.started == l.started) {
                all.push(l);
            }
        }
    }
    fn interrupted(&self) -> io::Result<()> {
        if self.cancel.load(Relaxed) {
            Err(io::Error::new(io::ErrorKind::Interrupted, crate::i18n::t("iptal edildi")))
        } else {
            Ok(())
        }
    }
}

/// Hedefte aynı adda öğe varsa Explorer gibi "ad - Kopya", "ad - Kopya (2)" üretir.
pub fn unique_destination(dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    free_name(dir, name, is_dir, |p| p.exists())
}

fn free_name(dir: &Path, name: &str, is_dir: bool, used: impl Fn(&Path) -> bool) -> PathBuf {
    let candidate = dir.join(name);
    if !used(&candidate) {
        return candidate;
    }
    let p = Path::new(name);
    let (stem, ext) = if is_dir {
        (name.to_string(), String::new())
    } else {
        (
            p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| name.into()),
            p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default(),
        )
    };
    for n in 1.. {
        let suffix = if n == 1 { crate::i18n::t(" - Kopya").to_string() } else { crate::i18n::tf(" - Kopya ({})", &[&n]) };
        let c = dir.join(format!("{stem}{suffix}{ext}"));
        if !used(&c) {
            return c;
        }
    }
    unreachable!()
}

/// Aktarılacak tek dosya
struct CopyTask {
    src: PathBuf,
    dst: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
    /// Ait olduğu `Source`
    source: usize,
    /// Dosya, aktarılması istenen öğenin kendisi
    top: bool,
    /// Hedefte bu adda öğe yoktu
    new: bool,
    /// Bitince geri alma için kaydedilir; üst klasörü de yeniyse o klasörün kaydı yeter
    record: bool,
}

/// Aktarılması istenen her öğe
struct Source {
    /// İşteki sırası
    item: usize,
    /// Hedefte önceden olmayan en üst öğeler, geri alma yalnızca bunlara dokunur
    created: Vec<(PathBuf, PathBuf)>,
    /// Gezilen kaynak klasörler, üstteki önce
    dirs: Vec<PathBuf>,
    new_dirs: Vec<PathBuf>,
    /// Bir şey kopyalanamadı: taşımada kaynağa dokunulmaz
    incomplete: bool,
    /// Kendisi aktarılamadı ya da iş iptal edildi
    failed: bool,
}

enum Place {
    At { dst: PathBuf, new: bool, inherit: Option<Conflict> },
    Skip,
    /// Kaynak ve hedef diskte aynı dosya
    Itself,
    /// Hedefin kendi klasör şifresi var, kaynağınki onun yerine geçemez
    Marker,
}

/// Kopyalamadan önce hangi dosyanın nereye gideceğini çıkarır ve hedef klasörleri oluşturur
struct Planner<'a> {
    job: &'a Job,
    decisions: &'a Decisions,
    tasks: Vec<CopyTask>,
    /// Bu işin yazacağı adlar. Farklı klasörlerden gelen aynı adlı iki dosya birbirini ezmesin.
    taken: HashSet<PathBuf>,
    /// Bu işte yeniden adlandırılarak hedefe geçen klasörler
    moved_dirs: HashSet<PathBuf>,
    /// Aktarılacak öğelerin kendisi
    roots: HashSet<PathBuf>,
    /// Taşınmak üzere kopyalanacak öğeler ve onları içeren klasörler
    leaving: HashSet<PathBuf>,
    around_leaving: HashSet<PathBuf>,
}

fn taken_key(p: &Path) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(p.to_string_lossy().to_lowercase())
    } else {
        p.to_path_buf()
    }
}

impl Planner<'_> {
    fn free_name(&self, wanted: &Path, is_dir: bool) -> PathBuf {
        let name = wanted.file_name().unwrap_or_default().to_string_lossy();
        free_name(wanted.parent().unwrap_or(Path::new("")), &name, is_dir, |p| self.taken.contains(&taken_key(p)) || p.exists())
    }

    /// Yolda bu işin hedefe taşıdığı ya da henüz okumadığı bir dosya olabilir
    fn is_ours(&self, dst: &Path) -> bool {
        dst.ancestors().map(taken_key).any(|p| self.moved_dirs.contains(&p) || self.roots.contains(&p))
    }

    /// `fresh`: hedefin üst klasörü bu işte oluşturuldu, içinde bir şey olamaz
    fn resolve(&self, src: &Path, is_dir: bool, dst: PathBuf, inherit: Option<Conflict>, fresh: bool) -> Place {
        let planned = self.taken.contains(&taken_key(&dst));
        if !planned {
            if fresh || !dst.exists() {
                return Place::At { dst, new: true, inherit };
            }
            if crate::win::same_file(src, &dst) {
                return Place::Itself;
            }
            if crate::folder_lock::is_marker(src) {
                return Place::Marker;
            }
        }
        let explicit = self.decisions.each.get(src).copied();
        let choice = if is_dir && !planned && dst.is_dir() {
            explicit.unwrap_or(Conflict::Replace)
        } else {
            match explicit.or(inherit).unwrap_or(self.decisions.other) {
                Conflict::Replace if planned || self.is_ours(&dst) => Conflict::KeepBoth,
                c => c,
            }
        };
        match choice {
            Conflict::Skip => Place::Skip,
            Conflict::Replace => Place::At { dst, new: false, inherit: explicit.or(inherit) },
            Conflict::KeepBoth => Place::At { dst: self.free_name(&dst, is_dir), new: true, inherit },
        }
    }

    fn child(&mut self, src: &Path, dst: PathBuf, inherit: Option<Conflict>, fresh: bool, at: &mut Source, source: usize) -> io::Result<()> {
        self.job.interrupted()?;
        // Kendi başına başka yere taşınıyor
        if !self.leaving.is_empty() && self.leaving.contains(&taken_key(src)) {
            return Ok(());
        }
        let md = fs::symlink_metadata(src)?;
        let is_dir = attributes(src, &md) & ATTR_DIR != 0;
        match self.resolve(src, is_dir, dst, inherit, fresh) {
            Place::At { dst, new, inherit } => self.place(src, &md, dst, new, inherit, new && !fresh, at, source, false)?,
            Place::Skip | Place::Marker => {}
            Place::Itself => at.incomplete = true,
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn place(&mut self, src: &Path, md: &fs::Metadata, dst: PathBuf, new: bool, inherit: Option<Conflict>, record: bool, at: &mut Source, source: usize, top: bool) -> io::Result<()> {
        self.job.interrupted()?;
        let attrs = attributes(src, md);
        if attrs & ATTR_DIR == 0 {
            self.taken.insert(taken_key(&dst));
            self.tasks.push(CopyTask { src: src.to_path_buf(), dst, len: md.len(), modified: md.modified().ok(), source, top, new, record });
            return Ok(());
        }
        if attrs & ATTR_REPARSE != 0 {
            // Bağlantı noktalarını izleme: sonsuz döngü riski
            if self.job.cut {
                self.job.err(crate::i18n::tf("{}: bağlantı taşınmadı, kaynakta bırakıldı", &[&src.display()]));
            }
            at.incomplete = true;
            return Ok(());
        }
        fs::create_dir_all(&dst)?;
        if new {
            at.new_dirs.push(dst.clone());
        }
        if record {
            at.created.push((src.to_path_buf(), dst.clone()));
        }
        at.dirs.push(src.to_path_buf());
        for de in fs::read_dir(src)? {
            let de = de?;
            match self.child(&de.path(), dst.join(de.file_name()), inherit, new, at, source) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
                Err(e) => {
                    self.job.err(format!("{}: {e}", de.path().display()));
                    at.incomplete = true;
                }
            }
        }
        Ok(())
    }
}

pub fn already_exists(p: &Path) -> io::Error {
    let name = p.file_name().unwrap_or_default().to_string_lossy();
    io::Error::new(io::ErrorKind::AlreadyExists, crate::i18n::tf("\"{}\" adında bir öğe zaten var", &[&name]))
}

/// Var olan bir öğenin üzerine yazmadan yeniden adlandırır. Yalnızca büyük/küçük harfi değişen
/// ad Windows'ta aynı dosyayı gösterir, o engel sayılmaz.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(to).is_ok() && !only_case_differs(from, to) {
        return Err(already_exists(to));
    }
    fs::rename(from, to)
}

/// Dosya kimliğine bakmak yetmez: bağlantı ile hedefi ve aynı dosyanın iki sabit bağlantısı da
/// aynı kimliği verir. Yeni ad klasörde birebir yazılıyorsa ayrı bir öğedir.
fn only_case_differs(from: &Path, to: &Path) -> bool {
    let (Some(a), Some(b)) = (from.file_name(), to.file_name()) else { return false };
    from.parent() == to.parent()
        && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
        && from.parent().and_then(|dir| fs::read_dir(dir).ok()).is_some_and(|mut dir| dir.all(|e| e.is_ok_and(|e| e.file_name() != b)))
}

pub fn read_entry(path: &Path) -> Option<Entry> {
    fs::symlink_metadata(path).ok().map(|md| Entry::from_metadata(path.to_path_buf(), &md))
}

/// Bundan büyük dosyalar parça parça kopyalanır: ilerleme görünür, iptal hemen işler
const BIG_FILE: u64 = 32 * 1024 * 1024;

/// Dosyanın kopyalandığındaki haliyle karşılaştırılacak boyutu ve tarihi
fn stamp(p: &Path) -> io::Result<(u64, Option<SystemTime>)> {
    fs::symlink_metadata(p).map(|md| (md.len(), md.modified().ok()))
}

/// Kopyası alınmış kaynağı siler. Kopyadan sonra değişen dosya ve içine bir şey eklenen klasör kalır.
fn remove_source(p: &Path, copied: Option<(u64, Option<SystemTime>)>) -> io::Result<()> {
    let Some(copied) = copied else { return fs::remove_dir(p) };
    if stamp(p)? != copied {
        return Err(io::Error::other(crate::i18n::t("taşınırken değişti, yeni hali kaynakta bırakıldı")));
    }
    fs::remove_file(p)
}

/// Taşımadan sonra boşalan kaynak klasörleri siler. Klasör şifresi, altında tek bir dosya bile
/// kaldıysa yerinde durur.
fn remove_empty(dirs: &[PathBuf]) -> Vec<(PathBuf, io::Error)> {
    let mut failed = Vec::new();
    for d in dirs {
        let Ok(left) = fs::read_dir(d).and_then(|r| r.map(|e| e.map(|e| e.path())).collect::<io::Result<Vec<_>>>()) else { continue };
        if !left.iter().all(|p| crate::folder_lock::is_marker(p)) {
            continue;
        }
        if let Err(e) = left.iter().try_for_each(fs::remove_file).and_then(|_| fs::remove_dir(d)) {
            failed.push((d.clone(), e));
        }
    }
    failed
}

/// Kilidi kalkan kaynakları siler
pub fn spawn_remove_sources(items: Vec<(PathBuf, Leftover)>, ctx: egui::Context) -> Arc<Job> {
    let job = Job::new(crate::i18n::tf("{}: {} öğe", &[&crate::i18n::t("Kalıcı siliniyor"), &items.len()]), JobKind::Delete);
    let j = job.clone();
    thread::spawn(move || {
        let mut checks = 0;
        for (p, left) in &items {
            if let Err(e) = remove_source(p, left.copied) {
                j.path_err(p, Retry::RemoveSource(left.clone()), format!("{}: {e}", p.display()), &mut checks);
            }
        }
        for (_, left) in &items {
            remove_empty(&left.dirs);
        }
        j.finish();
        ctx.request_repaint();
    });
    job
}

static TEMP_COPIES: AtomicUsize = AtomicUsize::new(0);

fn copy_file(t: &CopyTask, job: &Job) -> io::Result<()> {
    job.interrupted()?;
    // Uzun işte plan eskimiş olabilir; araya giren dosyanın üzerine yazma
    if t.new && t.dst.exists() {
        return Err(already_exists(&t.dst));
    }
    *job.current.lock().unwrap() = t.src.file_name().unwrap_or_default().to_string_lossy().into_owned();
    // Üzerine yazılacak dosya, yenisi tamamlanana kadar yerinde durur
    let out = if t.new {
        t.dst.clone()
    } else {
        t.dst.with_file_name(format!(".swift-copy-{}-{}", std::process::id(), TEMP_COPIES.fetch_add(1, Relaxed)))
    };
    let r = write_copy(t, &out, job).and_then(|_| if t.new { Ok(()) } else { fs::rename(&out, &t.dst) });
    if r.is_err() {
        let _ = fs::remove_file(&out);
        return r;
    }
    job.files.fetch_add(1, Relaxed);
    Ok(())
}

fn write_copy(t: &CopyTask, out: &Path, job: &Job) -> io::Result<()> {
    if t.len < BIG_FILE {
        fs::copy(&t.src, out)?; // CopyFileExW: küçük dosyalar için en hızlısı
        job.done.fetch_add(t.len, Relaxed);
    } else {
        let mut r = fs::File::open(&t.src)?;
        let mut w = fs::File::create(out)?;
        let mut buf = vec![0u8; 4 * 1024 * 1024];
        loop {
            job.interrupted()?;
            let n = r.read(&mut buf)?;
            if n == 0 {
                break;
            }
            w.write_all(&buf[..n])?;
            job.done.fetch_add(n as u64, Relaxed);
        }
        if let Some(m) = t.modified {
            let _ = w.set_modified(m);
        }
    }
    Ok(())
}

/// Küçük dosyada süre aç kapa beklemesine gider, dönmeyen diskte bunlar üst üste bindirilir.
/// Dönen diskte kafa dosyalar arasında gidip geldiği için paralel kopya daha yavaştır.
const COPY_THREADS: usize = 8;

/// `fast`: kaynak ve hedef dönmeyen sabit diskte mi, yalnızca gerekirse sorulur
fn copy_files(tasks: &[CopyTask], job: &Job, fast: impl FnOnce() -> bool) -> Vec<io::Result<()>> {
    let small = tasks.iter().filter(|t| t.len < BIG_FILE).count();
    let pool = (small > 1 && fast()).then(|| rayon::ThreadPoolBuilder::new().num_threads(small.min(COPY_THREADS)).build().ok()).flatten();
    let Some(pool) = pool else { return tasks.iter().map(|t| copy_file(t, job)).collect() };
    let done: Vec<Option<io::Result<()>>> = pool.install(|| tasks.par_iter().map(|t| (t.len < BIG_FILE).then(|| copy_file(t, job))).collect());
    tasks.iter().zip(done).map(|(t, r)| r.unwrap_or_else(|| copy_file(t, job))).collect()
}

/// Yazılanları işletim sisteminin önbelleğinden diske indirir, terminaldeki `sync` gibi.
/// Bu olmadan iş bittiğinde veri hâlâ bellekte olabilir; USB bellek o anda çıkarılırsa
/// dosyalar yarım ya da boş kalır.
#[cfg(windows)]
fn sync_to_disk(written: &[PathBuf], _dests: &HashSet<PathBuf>) -> Vec<String> {
    written.par_iter().filter_map(|f| flush_file(f).err().map(|e| format!("{}: {e}", f.display()))).collect()
}

/// FlushFileBuffers yazma izni ister; salt okunur dosyada öznitelik geçici olarak kaldırılır.
#[cfg(windows)]
fn flush_file(p: &Path) -> io::Result<()> {
    let open = || fs::OpenOptions::new().write(true).open(p)?.sync_all();
    match open() {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            let mut perm = fs::metadata(p)?.permissions();
            if !perm.readonly() {
                return Err(e);
            }
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            fs::set_permissions(p, perm.clone())?;
            let r = open();
            perm.set_readonly(true);
            fs::set_permissions(p, perm)?;
            r
        }
        r => r,
    }
}

/// syncfs hedefin bulunduğu dosya sisteminin tamamını tek çağrıda yazar; dosya dosya fsync'ten
/// çok daha hızlı. Aynı sürücüdeki yeniden adlandırmalar da böylece kalıcı olur.
#[cfg(not(windows))]
fn sync_to_disk(_written: &[PathBuf], dests: &HashSet<PathBuf>) -> Vec<String> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;
    let mut devices = HashSet::new();
    let mut errors = Vec::new();
    for dest in dests {
        let synced = fs::File::open(dest).and_then(|d| {
            if !devices.insert(d.metadata()?.dev()) || unsafe { libc::syncfs(d.as_raw_fd()) } == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        });
        if let Err(e) = synced {
            errors.push(format!("{}: {e}", dest.display()));
        }
    }
    errors
}

pub fn spawn_transfer(srcs: Vec<PathBuf>, dest: PathBuf, cut: bool, decisions: impl Into<Decisions>, ctx: egui::Context) -> Arc<Job> {
    let verb = if cut { crate::i18n::t("Taşınıyor") } else { crate::i18n::t("Kopyalanıyor") };
    let items: Vec<(PathBuf, PathBuf)> = srcs.into_iter().filter_map(|s| s.file_name().map(|n| dest.join(n)).map(|d| (s, d))).collect();
    let (job, j) = transfer_job(verb, &items, &dest, cut);
    let decisions = decisions.into();
    thread::spawn(move || {
        transfer(&j, items, &decisions, Pass::New, &ctx);
        j.finish();
        ctx.request_repaint();
    });
    job
}

fn transfer_job(verb: &str, items: &[(PathBuf, PathBuf)], dest: &Path, cut: bool) -> (Arc<Job>, Arc<Job>) {
    let dest_name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| dest.to_string_lossy().into_owned());
    let mut job = Job::new(crate::i18n::tf("{}: {} öğe → {}", &[&verb, &items.len(), &dest_name]), JobKind::Transfer);
    Arc::get_mut(&mut job).unwrap().cut = cut;
    (job.clone(), job)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Pass {
    New,
    Undo,
    Redo,
}

/// Her öğeyi verilen yola taşır, taşımayı geri almak ve yinelemek için. Yol doluysa öğe
/// "- Kopya" ekiyle yanına konur.
pub fn spawn_moves(pairs: Vec<(PathBuf, PathBuf)>, pass: Pass, ctx: egui::Context) -> Arc<Job> {
    let dest = pairs.first().map(|(_, to)| dest_of(to)).unwrap_or_default();
    let (job, j) = transfer_job(crate::i18n::t("Taşınıyor"), &pairs, &dest, true);
    thread::spawn(move || {
        // Birleştirilerek taşınmışsa kaynak klasör silinmiştir. Bu işte kendisi taşınacak klasör
        // önceden oluşturulmaz, yoksa yeri dolu görünür.
        let targets: HashSet<&Path> = pairs.iter().map(|(_, to)| to.as_path()).collect();
        for dir in pairs.iter().filter_map(|(_, to)| to.parent()).collect::<HashSet<_>>() {
            if dir.ancestors().any(|a| targets.contains(a)) {
                continue;
            }
            if let Err(e) = fs::create_dir_all(dir) {
                j.err(format!("{}: {e}", dir.display()));
            }
        }
        transfer(&j, pairs, &Conflict::KeepBoth.into(), pass, &ctx);
        j.finish();
        ctx.request_repaint();
    });
    job
}

/// Taşınırken kaynakta dosya kaldıysa klasör şifresi iki yerde de durur. Geri alırken hedefteki
/// silinir, yinelerken kaynaktaki yerinde bırakılıp yeniden kopyalanır.
fn move_marker(from: &Path, to: &Path) -> io::Result<()> {
    if fs::read(to).is_ok_and(|there| fs::read(from).is_ok_and(|here| here == there)) {
        return fs::remove_file(from);
    }
    if fs::symlink_metadata(to).is_ok() {
        return Err(already_exists(to));
    }
    fs::copy(from, to)?;
    let dir = from.parent().unwrap_or(from);
    let empty = fs::read_dir(dir)?.all(|e| e.is_ok_and(|e| crate::folder_lock::is_marker(&e.path())));
    if empty { fs::remove_file(from) } else { Ok(()) }
}

/// `items`: kaynak ve istenen hedef yolu. Geri alırken ve yinelerken kilitli öğe yeniden
/// denense de adı korunur.
fn transfer(j: &Job, items: Vec<(PathBuf, PathBuf)>, decisions: &Decisions, pass: Pass, ctx: &egui::Context) {
    let cut = j.cut;
    let retry = |dst: &Path| if pass != Pass::New { Retry::Move { to: dst.to_path_buf() } } else { Retry::Transfer { dest: dest_of(dst), cut } };
    let mut plan = Planner {
        job: j,
        decisions,
        tasks: Vec::new(),
        taken: HashSet::new(),
        moved_dirs: HashSet::new(),
        roots: items.iter().map(|(s, _)| taken_key(s)).collect(),
        leaving: HashSet::new(),
        around_leaving: HashSet::new(),
    };
    let mut sources: Vec<Source> = Vec::new();
    let mut dests: HashSet<PathBuf> = HashSet::new();
    let mut same_dirs: HashMap<(PathBuf, PathBuf), bool> = HashMap::new();
    let mut checks = 0;
    let mut moved: Vec<(usize, (PathBuf, PathBuf))> = Vec::new();
    let mut markers = Vec::new();
    for (item, (s, wanted)) in items.into_iter().enumerate() {
        let (Some(parent), Some(dest), Some(name)) = (s.parent(), wanted.parent(), s.file_name()) else { continue };
        if !dests.contains(dest) {
            dests.insert(dest.to_path_buf());
        }
        // Yol farklı yazılmış ya da bir bağlantıdan geçiyor olabilir; diskteki kimliğe de bakılır
        let real_dir = fs::symlink_metadata(&s).is_ok_and(|m| m.is_dir());
        if dest.starts_with(&s) || real_dir && dest.ancestors().any(|a| crate::win::same_file(a, &s)) {
            j.err(crate::i18n::tf("{}: klasör kendi içine kopyalanamaz", &[&name.to_string_lossy()]));
            continue;
        }
        let same_dir = *same_dirs
            .entry((parent.to_path_buf(), dest.to_path_buf()))
            .or_insert_with(|| parent == dest || crate::win::same_file(parent, dest));
        if cut && same_dir {
            continue;
        }
        if crate::folder_lock::is_marker(&s) && (pass == Pass::Redo || pass == Pass::Undo && fs::symlink_metadata(&wanted).is_ok()) {
            markers.push((item, (s, wanted)));
            continue;
        }
        let is_dir = s.is_dir();
        let place = if same_dir {
            Place::At { dst: plan.free_name(&wanted, is_dir), new: true, inherit: None }
        } else {
            let inherit = decisions.each.get(dest).copied();
            plan.resolve(&s, is_dir, wanted, inherit, false)
        };
        let Place::At { dst, new, inherit } = place else { continue };
        // Aynı sürücüde taşıma: anında yeniden adlandırma. Var olan klasörle ise birleştirilir.
        // İçinden kopyalanmayı bekleyen bir öğe varsa klasör yerinde kalmalı.
        if cut && (new || !real_dir) && !plan.around_leaving.contains(&taken_key(&s)) && fs::rename(&s, &dst).is_ok() {
            if real_dir {
                plan.moved_dirs.insert(taken_key(&dst));
            } else {
                plan.taken.insert(taken_key(&dst));
            }
            j.files.fetch_add(1, Relaxed);
            moved.push((item, (s, dst)));
            continue;
        }
        if cut {
            for dir in parent.ancestors() {
                if !plan.around_leaving.insert(taken_key(dir)) {
                    break;
                }
            }
        }
        let mut at = Source {
            item,
            created: Vec::new(),
            dirs: Vec::new(),
            new_dirs: Vec::new(),
            incomplete: false,
            failed: false,
        };
        let retry = retry(&dst);
        let r = fs::symlink_metadata(&s).and_then(|md| plan.place(&s, &md, dst, new, inherit, new, &mut at, sources.len(), true));
        let stop = matches!(&r, Err(e) if e.kind() == io::ErrorKind::Interrupted);
        if let Err(e) = r {
            at.failed = true;
            if !stop {
                j.path_err(&s, retry, format!("{}: {e}", s.display()), &mut checks);
            }
        }
        sources.push(at);
        if cut {
            plan.leaving.insert(taken_key(&s));
        }
        if stop {
            break;
        }
    }
    let tasks = plan.tasks;
    j.total.store(tasks.iter().map(|t| t.len).sum(), Relaxed);
    let results = copy_files(&tasks, j, || dests.iter().chain(same_dirs.keys().map(|(from, _)| from)).all(|p| crate::win::no_seek_penalty(p)));

    let mut written = Vec::new();
    // Taşımada kaynaktan silinecek dosyalar
    let mut copied: Vec<Vec<(PathBuf, u64, Option<SystemTime>)>> = sources.iter().map(|_| Vec::new()).collect();
    // Taşımada hedefte yeni oluşan dosyalar ve ait oldukları `Source`
    let mut half: Vec<(usize, PathBuf)> = Vec::new();
    for (t, r) in tasks.into_iter().zip(results) {
        let at = &mut sources[t.source];
        match r {
            Ok(()) => {
                if t.record {
                    at.created.push((t.src.clone(), t.dst.clone()));
                }
                if cut {
                    if t.new {
                        half.push((t.source, t.dst.clone()));
                    }
                    copied[t.source].push((t.src, t.len, t.modified));
                }
                written.push(t.dst);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => at.failed = true,
            Err(e) if t.top => {
                at.failed = true;
                j.path_err(&t.src, retry(&t.dst), format!("{}: {e}", t.src.display()), &mut checks);
            }
            Err(e) => {
                at.incomplete = true;
                j.err(format!("{}: {e}", t.src.display()));
            }
        }
    }
    if j.cancel.load(Relaxed) {
        // Taşımada kaynak yerinde duruyor. Yarım kalan kopyası silinmezse iş yeniden denenince
        // aynı dosyalar iki kez olurdu.
        for f in half.iter().filter(|(source, _)| sources[*source].failed).map(|(_, f)| f) {
            let _ = fs::remove_file(f);
        }
        // Klasörler dosyalardan önce oluşturuldu; sırası gelmeyenler hedefte boş kalmasın
        for d in sources.iter().filter(|s| s.failed).flat_map(|s| s.new_dirs.iter().rev()) {
            let _ = fs::remove_dir(d);
        }
    }
    j.syncing.store(true, Relaxed);
    ctx.request_repaint();
    let sync_errors = sync_to_disk(&written, &dests);
    let synced = sync_errors.is_empty();
    for e in sync_errors {
        j.err(e);
    }
    for (at, files) in sources.into_iter().zip(copied) {
        if at.failed {
            continue;
        }
        if cut {
            // Kaynak ancak tamamı kopyalanıp diske yazıldıktan sonra silinir
            if !synced || at.incomplete {
                continue;
            }
            // Klasör topluca silinmez: atlanan ya da iş sürerken eklenen dosyalar kaynakta kalır
            let dirs: Arc<[PathBuf]> = at.dirs.into_iter().rev().collect();
            for (f, len, modified) in files {
                if !dirs.is_empty() && crate::folder_lock::is_marker(&f) {
                    continue;
                }
                let copied = Some((len, modified));
                if let Err(e) = remove_source(&f, copied) {
                    j.path_err(&f, Retry::RemoveSource(Leftover { copied, dirs: dirs.clone() }), format!("{}: {e}", f.display()), &mut checks);
                }
            }
            for (d, e) in remove_empty(&dirs) {
                j.path_err(&d, Retry::RemoveSource(Leftover { copied: None, dirs: dirs.clone() }), format!("{}: {e}", d.display()), &mut checks);
            }
        }
        moved.extend(at.created.into_iter().map(|p| (at.item, p)));
    }
    // Kaynakta dosya kalıp kalmadığı ancak burada belli
    for (item, (from, to)) in markers {
        match move_marker(&from, &to) {
            Ok(()) => moved.push((item, (from, to))),
            Err(e) => j.err(format!("{}: {e}", from.display())),
        }
    }
    // Yeniden adlandırılanlar kopyalananlardan önce biter, geri alma ise işteki sıraya güvenir
    moved.sort_by_key(|(item, _)| *item);
    j.pairs.lock().unwrap().extend(moved.into_iter().map(|(_, p)| p));
}

fn dest_of(target: &Path) -> PathBuf {
    target.parent().unwrap_or(target).to_path_buf()
}

/// Çakışan öğenin bir tarafı
pub struct Side {
    /// Klasörde yok
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
}

/// Hedefte karşılığı olan bir öğe
pub struct Clash {
    /// `Decisions::each` anahtarı
    pub src: PathBuf,
    pub dst: PathBuf,
    /// Biri dosya öbürü klasörse üzerine yazılamaz
    pub replaceable: bool,
    /// Kaynak ve hedef. Şifresi sorulmamış bir klasördeyse `None`: içeriği hakkında bilgi verilmez,
    /// karar o klasördeki bütün çakışmalar için geçerlidir.
    pub sides: Option<(Side, Side)>,
}

impl Clash {
    /// Toplu seçimin bu öğedeki karşılığı
    pub fn all(&self, choice: Conflict) -> Conflict {
        match choice {
            Conflict::Replace if !self.replaceable => Conflict::KeepBoth,
            c => c,
        }
    }

    /// Yeni olan kalır, tarihler eşitse hedefe dokunulmaz. Karşılaştırılamıyorsa ikisi de kalır.
    pub fn newer(&self) -> Conflict {
        let Some((Some(from), Some(to))) = self.sides.as_ref().map(|(from, to)| (from.modified, to.modified)) else { return Conflict::KeepBoth };
        if !self.replaceable {
            Conflict::KeepBoth
        } else if from > to {
            Conflict::Replace
        } else {
            Conflict::Skip
        }
    }
}

/// Hedefte aynı adı taşıyan öğeler (aynı klasöre yapıştırma hariç). İki tarafı da klasör olanlar
/// birleştirileceği için kendileri değil içlerindeki çakışmalar listelenir.
/// `granted`: şifresi girilmiş klasörler.
pub fn conflicts(srcs: &[PathBuf], dest: &Path, granted: &[FolderLock], cancel: &AtomicBool) -> Vec<Clash> {
    let hidden = |p: &Path| !crate::folder_lock::required(p).is_ok_and(|locks| locks.iter().all(|l| granted.contains(l)));
    if !dest.exists() {
        return Vec::new();
    }
    if hidden(dest) {
        return vec![Clash { src: dest.to_path_buf(), dst: dest.to_path_buf(), replaceable: true, sides: None }];
    }
    let mut out = Vec::new();
    let mut parents: HashMap<&Path, (bool, bool)> = HashMap::new();
    for s in srcs {
        let (Some(parent), Some(name)) = (s.parent(), s.file_name()) else { continue };
        let (same_dir, closed) = *parents.entry(parent).or_insert_with(|| (parent == dest || crate::win::same_file(parent, dest), hidden(parent)));
        if !same_dir {
            find_clashes(s, dest.join(name), closed, &hidden, cancel, &mut out);
        }
    }
    out
}

fn find_clashes(src: &Path, dst: PathBuf, closed: bool, hidden: &dyn Fn(&Path) -> bool, cancel: &AtomicBool, out: &mut Vec<Clash>) {
    if cancel.load(Relaxed) {
        return;
    }
    let (Ok(to), Ok(from)) = (fs::metadata(&dst), fs::symlink_metadata(src)) else { return };
    let attrs = attributes(src, &from);
    let is_dir = attrs & ATTR_DIR != 0;
    // Klasör bağlantıları kopyalanmaz
    if is_dir && attrs & ATTR_REPARSE != 0 || crate::folder_lock::is_marker(src) || crate::win::same_file(src, &dst) {
        return;
    }
    // Üst klasörün şifresi girilmiş olsa da öğenin kendi şifresi olabilir, bağlantı da şifreli bir yeri gösterebilir
    let own = |p: &Path, dir: bool| (dir && crate::folder_lock::has_marker(p) || !fs::symlink_metadata(p).is_ok_and(|m| !m.is_symlink())) && hidden(p);
    let closed = closed || own(src, is_dir) || own(&dst, to.is_dir());
    if is_dir && to.is_dir() && !closed {
        for de in fs::read_dir(src).into_iter().flatten().flatten() {
            find_clashes(&de.path(), dst.join(de.file_name()), false, hidden, cancel, out);
        }
        return;
    }
    let side = |m: &fs::Metadata| Side { size: (!m.is_dir()).then(|| m.len()), modified: m.modified().ok() };
    out.push(Clash { src: src.to_path_buf(), replaceable: is_dir == to.is_dir(), sides: (!closed).then(|| (side(&from), side(&to))), dst });
}

/// Geri dönüşüm kutusundaki en son silinmiş kopyaları geri yükler.
pub fn restore_from_trash(paths: &[PathBuf]) -> Result<(), String> {
    let items = trash::os_limited::list().map_err(|e| e.to_string())?;
    let low = |p: &Path| p.to_string_lossy().to_lowercase();
    // Çöp kutusu öğe adını "görünen ad"dan verir: uzantılar gizliyse "dosya.txt" → "dosya".
    let matches = |it: &trash::TrashItem, p: &Path| -> bool {
        let parent_ok = p.parent().map(|pp| low(pp) == low(&it.original_parent)).unwrap_or(false);
        let name = it.name.to_string_lossy().to_lowercase();
        let full = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        let stem = p.file_stem().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        parent_ok && (name == full || name == stem)
    };
    let mut picked: HashMap<PathBuf, trash::TrashItem> = HashMap::new();
    for it in items {
        if let Some(p) = paths.iter().find(|p| matches(&it, p)) {
            let newer = picked.get(p).is_none_or(|old| old.time_deleted < it.time_deleted);
            if newer {
                picked.insert(p.clone(), it);
            }
        }
    }
    if picked.is_empty() {
        return Err(crate::i18n::t("Geri dönüşüm kutusunda bulunamadı").into());
    }
    trash::os_limited::restore_all(picked.into_values()).map_err(|e| e.to_string())
}

pub fn spawn_delete(paths: Vec<PathBuf>, permanent: bool, ctx: egui::Context) -> Arc<Job> {
    let label = if permanent { crate::i18n::t("Kalıcı siliniyor") } else { crate::i18n::t("Geri dönüşüm kutusuna") };
    let mut job = Job::new(crate::i18n::tf("{}: {} öğe", &[&label, &paths.len()]), JobKind::Delete);
    Arc::get_mut(&mut job).unwrap().permanent = permanent;
    let j = job.clone();
    thread::spawn(move || {
        j.total.store(paths.len() as u64, Relaxed);
        let mut checks = 0;
        if permanent {
            for p in &paths {
                if j.cancel.load(Relaxed) {
                    break;
                }
                *j.current.lock().unwrap() = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let r = if p.is_dir() { fs::remove_dir_all(p) } else { fs::remove_file(p) };
                if let Err(e) = r {
                    j.path_err(p, Retry::Delete { permanent: true }, format!("{}: {e}", p.display()), &mut checks);
                }
                j.done.fetch_add(1, Relaxed);
            }
        } else if let Err(e) = trash::delete_all(&paths) {
            j.err(e.to_string());
            // Hata toplu gelir; hangi öğenin kilitli olduğuna tek tek bakılır
            let mut found = Vec::new();
            for p in paths.iter().take(LOCK_CHECKS) {
                if !crate::win::lockers(std::slice::from_ref(p)).is_empty() {
                    found.push(p.clone());
                }
            }
            if !found.is_empty() {
                *j.lockers.lock().unwrap() = crate::win::lockers(&found);
                j.locked.lock().unwrap().extend(found.into_iter().map(|p| (p, Retry::Delete { permanent: false })));
            }
        } else {
            j.done.store(paths.len() as u64, Relaxed);
            j.pairs.lock().unwrap().extend(paths.iter().map(|p| (p.clone(), p.clone())));
        }
        j.finish();
        ctx.request_repaint();
    });
    job
}

pub fn spawn_sizes(dirs: Vec<PathBuf>, out: Arc<Mutex<HashMap<PathBuf, u64>>>, ctx: egui::Context) -> Arc<Job> {
    let job = Job::new(crate::i18n::tf("Boyut hesaplanıyor: {} klasör", &[&dirs.len()]), JobKind::Size);
    let j = job.clone();
    thread::spawn(move || {
        j.total.store(dirs.len() as u64, Relaxed);
        for d in dirs {
            *j.current.lock().unwrap() = d.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let s = dir_size(&d, &j.cancel);
            if j.cancel.load(Relaxed) {
                break;
            }
            out.lock().unwrap().insert(d, s);
            j.done.fetch_add(1, Relaxed);
            ctx.request_repaint();
        }
        j.finish();
        ctx.request_repaint();
    });
    job
}

pub fn spawn_restore(paths: Vec<PathBuf>, ctx: egui::Context) -> Arc<Job> {
    let job = Job::new(crate::i18n::tf("Geri yükleniyor: {} öğe", &[&paths.len()]), JobKind::Restore);
    let j = job.clone();
    thread::spawn(move || {
        if let Err(e) = restore_from_trash(&paths) {
            j.err(e);
        }
        j.finish();
        ctx.request_repaint();
    });
    job
}

/// Shell'in gerçek küçük resim üretebildiği türler (diğerleri için büyük ikon kullanılır)
pub fn has_thumbnail(ext: &str) -> bool {
    is_image(ext)
        || matches!(
            ext,
            "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "m4v" | "pdf" | "heic" | "avif" | "tif" | "tiff" | "psd"
                | "cr2" | "nef" | "arw" | "dng" | "mp3" | "flac" | "m4a"
        )
}

// ---------------------------------------------------------------- önizleme

pub enum PreviewData {
    Text(String),
    Binary,
    Error(String),
    /// Klasörün ilk öğeleri ve toplam öğe sayısı
    Folder(Vec<Entry>, usize),
}

/// Klasör önizlemesi: önce klasörler, ada göre; en fazla `limit` öğe
pub fn read_folder_preview(path: &Path, show_hidden: bool, limit: usize) -> PreviewData {
    let rd = match fs::read_dir(path) {
        Ok(rd) => rd,
        Err(e) => return PreviewData::Error(e.to_string()),
    };
    let mut items: Vec<Entry> = rd
        .flatten()
        .filter(|d| !crate::folder_lock::is_marker(Path::new(&d.file_name())))
        .filter_map(|d| Some(Entry::from_metadata(d.path(), &d.metadata().ok()?)))
        .filter(|e| show_hidden || !e.hidden)
        .collect();
    let total = items.len();
    items.sort_by(|a, b| compare(a, b, SortKey::Name, true));
    items.truncate(limit);
    PreviewData::Folder(items, total)
}

pub fn read_preview(path: &Path) -> PreviewData {
    let mut f = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) => return PreviewData::Error(e.to_string()),
    };
    let mut buf = vec![0u8; 64 * 1024];
    let n = match f.read(&mut buf) {
        Ok(n) => n,
        Err(e) => return PreviewData::Error(e.to_string()),
    };
    buf.truncate(n);
    // UTF-16 LE BOM
    if buf.starts_with(&[0xFF, 0xFE]) {
        let u: Vec<u16> = buf[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return PreviewData::Text(String::from_utf16_lossy(&u));
    }
    if buf.iter().take(8192).any(|&b| b == 0) {
        return PreviewData::Binary;
    }
    PreviewData::Text(String::from_utf8_lossy(&buf).into_owned())
}

/// En çok geçen dosya uzantıları ve sayıları, çoktan aza; klasörler sayılmaz
pub fn top_extensions(entries: &[Entry], n: usize) -> Vec<(String, usize)> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for e in entries.iter().filter(|e| !e.is_dir && !e.ext.is_empty()) {
        *counts.entry(&e.ext).or_default() += 1;
    }
    let mut v: Vec<(String, usize)> = counts.into_iter().map(|(k, c)| (k.to_string(), c)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v.truncate(n);
    v
}

// ---------------------------------------------------------------- git

/// Klasör bir git deposunun içindeyse etkin dalın adı; dal yoksa commit'in kısa hali
pub fn git_branch(dir: &Path) -> Option<String> {
    let dot = dir.ancestors().map(|d| d.join(".git")).find(|g| g.exists())?;
    // Alt modül ve worktree'lerde .git bir dosyadır: "gitdir: <yol>"
    let git_dir = if dot.is_file() {
        let s = fs::read_to_string(&dot).ok()?;
        let p = PathBuf::from(s.strip_prefix("gitdir:")?.trim());
        if p.is_absolute() { p } else { dot.parent()?.join(p) }
    } else {
        dot
    };
    let head = fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    match head.strip_prefix("ref: ") {
        Some(r) => Some(r.strip_prefix("refs/heads/").unwrap_or(r).to_string()),
        None => Some(head.get(..7)?.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(windows))]
    #[test]
    fn mode_strings() {
        assert_eq!(mode_string(0o755), "rwxr-xr-x");
        assert_eq!(mode_string(0o644), "rw-r--r--");
        assert_eq!(mode_string(0o000), "---------");
        assert_eq!(mode_string(0o4755), "rwsr-xr-x");
        assert_eq!(mode_string(0o4644), "rwSr--r--");
        assert_eq!(mode_string(0o1777), "rwxrwxrwt");
        assert_eq!(mode_string(0o1776), "rwxrwxrwT");
    }

    #[cfg(not(windows))]
    #[test]
    fn tree_stats_count_files_dirs_and_size() {
        let root = std::env::temp_dir().join(format!("swift-explorer-props-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::write(root.join("one.txt"), [0u8; 10]).unwrap();
        fs::write(root.join("a/two.txt"), [0u8; 20]).unwrap();
        fs::write(root.join("a/b/three.txt"), [0u8; 30]).unwrap();
        let st = TreeStats::default();
        scan_tree(&root, &st);
        assert_eq!(st.files.load(Relaxed), 3);
        assert_eq!(st.dirs.load(Relaxed), 2);
        assert_eq!(st.size.load(Relaxed), 60);
        let single = TreeStats::default();
        scan_tree(&root.join("one.txt"), &single);
        assert_eq!((single.files.load(Relaxed), single.dirs.load(Relaxed), single.size.load(Relaxed)), (1, 0, 10));
        let _ = fs::remove_dir_all(&root);
    }

    /// Önceki (bellek ayıran) sürüm: yenisi bununla birebir aynı sırayı vermeli
    fn natural_cmp_reference(a: &str, b: &str) -> Ordering {
        let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
        loop {
            match (ai.peek().copied(), bi.peek().copied()) {
                (None, None) => return Ordering::Equal,
                (None, _) => return Ordering::Less,
                (_, None) => return Ordering::Greater,
                (Some(ca), Some(cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                    let mut na = String::new();
                    while let Some(c) = ai.peek().copied().filter(char::is_ascii_digit) {
                        na.push(c);
                        ai.next();
                    }
                    let mut nb = String::new();
                    while let Some(c) = bi.peek().copied().filter(char::is_ascii_digit) {
                        nb.push(c);
                        bi.next();
                    }
                    let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                    let o = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                    if o != Ordering::Equal {
                        return o;
                    }
                }
                (Some(ca), Some(cb)) => {
                    if ca != cb {
                        return ca.cmp(&cb);
                    }
                    ai.next();
                    bi.next();
                }
            }
        }
    }

    #[test]
    fn natural_cmp_matches_reference() {
        let alphabet: Vec<char> = "0123456789aAbz._- çğışöüİ€😀".chars().collect();
        let mut seed = 0x9E3779B97F4A7C15u64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut words = vec![
            "dosya2".to_string(), "dosya10".into(), "dosya010".into(), "dosya0010".into(), "a".into(), "".into(),
            "a1b2".into(), "a01b2".into(), "a1b02".into(), "x9".into(), "x09".into(), "x0".into(), "x".into(),
        ];
        for _ in 0..3000 {
            let n = (rnd() % 10) as usize;
            words.push((0..n).map(|_| alphabet[(rnd() % alphabet.len() as u64) as usize]).collect());
        }
        for a in &words {
            for b in words.iter().step_by(7) {
                assert_eq!(natural_cmp(a, b), natural_cmp_reference(a, b), "{a:?} <> {b:?}");
            }
        }
    }

    #[test]
    fn natural_cmp_large_sort_is_fast() {
        // WinSxS benzeri adlar: çok sayıda sayı parçası
        let names: Vec<String> = (0..15000)
            .map(|i| format!("amd64_microsoft-windows-{}_31bf3856ad364e35_10.0.{}.{}_none_{:x}", i % 97, 22621 + i % 13, i, i * 7919))
            .collect();
        let t = std::time::Instant::now();
        let mut v: Vec<&String> = names.iter().collect();
        v.sort_by(|a, b| natural_cmp(a, b));
        let new = t.elapsed();
        let t = std::time::Instant::now();
        let mut v2: Vec<&String> = names.iter().collect();
        v2.sort_by(|a, b| natural_cmp_reference(a, b));
        let old = t.elapsed();
        assert_eq!(v, v2);
        println!("15000 ad sıralama: yeni {new:?}, eski {old:?}");
    }

    #[cfg(windows)]
    #[test]
    fn delete_of_open_file_names_the_program_holding_it() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = std::env::temp_dir().join(format!("swift-explorer-lock-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let file = root.join("açık.txt");
        fs::write(&file, b"veri").unwrap();
        // Paylaşımsız açılan dosya silinemez, Explorer'daki "dosya kullanımda" durumu
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();

        let job = spawn_delete(vec![file.clone()], true, egui::Context::default());
        while !job.finished.load(Relaxed) {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(job.errors.lock().unwrap().len(), 1);
        assert!(*job.locked.lock().unwrap() == vec![(file.clone(), Retry::Delete { permanent: true })]);
        assert!(job.lockers.lock().unwrap().iter().any(|l| l.is_self && l.pid == std::process::id()));

        drop(held);
        assert!(crate::win::lockers(std::slice::from_ref(&file)).is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn copy_waits_for_disk_and_keeps_read_only_files() {
        let root = std::env::temp_dir().join(format!("swift-explorer-sync-{}", std::process::id()));
        let (src, dest) = (root.join("src"), root.join("dest"));
        fs::create_dir_all(src.join("klasör")).unwrap();
        fs::create_dir_all(&dest).unwrap();
        let ro = src.join("klasör").join("salt-okunur.txt");
        fs::write(&ro, b"veri").unwrap();
        let mut perm = fs::metadata(&ro).unwrap().permissions();
        perm.set_readonly(true);
        fs::set_permissions(&ro, perm).unwrap();

        let job = spawn_transfer(vec![src.join("klasör")], dest.clone(), false, Conflict::Replace, egui::Context::default());
        while !job.finished.load(Relaxed) {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(job.syncing.load(Relaxed));
        assert_eq!(*job.errors.lock().unwrap(), Vec::<String>::new());
        let copied = dest.join("klasör").join("salt-okunur.txt");
        assert_eq!(fs::read(&copied).unwrap(), b"veri");
        assert!(fs::metadata(&copied).unwrap().permissions().readonly());

        for f in [&ro, &copied] {
            let mut perm = fs::metadata(f).unwrap().permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            fs::set_permissions(f, perm).unwrap();
        }
        fs::remove_dir_all(&root).unwrap();
    }
    fn run(srcs: Vec<PathBuf>, dest: PathBuf, cut: bool) -> Arc<Job> {
        let job = spawn_transfer(srcs, dest, cut, Conflict::Replace, egui::Context::default());
        while !job.finished.load(Relaxed) {
            thread::sleep(Duration::from_millis(5));
        }
        job
    }

    #[test]
    fn move_keeps_the_source_when_a_file_cannot_be_copied() {
        let root = std::env::temp_dir().join(format!("swift-explorer-move-fail-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (src, dest) = (root.join("from/project"), root.join("to"));
        fs::create_dir_all(&src).unwrap();
        // Hedefte aynı adda klasör duruyor: dosya üzerine yazılamaz
        fs::create_dir_all(dest.join("project/report.txt")).unwrap();
        fs::write(src.join("report.txt"), b"new").unwrap();
        fs::write(src.join("other.txt"), b"other").unwrap();
        let job = run(vec![src.clone()], dest.clone(), true);
        assert!(!job.errors.lock().unwrap().is_empty());
        assert_eq!(fs::read(src.join("report.txt")).unwrap(), b"new");
        assert!(src.join("other.txt").exists());
        assert!(job.pairs.lock().unwrap().is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn merging_records_only_items_the_destination_did_not_have() {
        let root = std::env::temp_dir().join(format!("swift-explorer-merge-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (src, dest) = (root.join("from/project"), root.join("to"));
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::create_dir_all(dest.join("project")).unwrap();
        fs::write(dest.join("project/old.txt"), b"old").unwrap();
        fs::write(src.join("new.txt"), b"new").unwrap();
        fs::write(src.join("sub/deep.txt"), b"deep").unwrap();
        let job = run(vec![src], dest.clone(), false);
        let mut made: Vec<PathBuf> = job.pairs.lock().unwrap().iter().map(|(_, d)| d.clone()).collect();
        made.sort();
        assert_eq!(made, [dest.join("project/new.txt"), dest.join("project/sub")]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn parallel_copy_reports_the_missing_file_and_finishes_the_rest() {
        let root = std::env::temp_dir().join(format!("swift-explorer-parallel-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let task = |i: usize, len: u64| CopyTask { src: root.join(format!("{i}")), dst: root.join(format!("{i}.out")), len, modified: None, source: 0, top: false, new: true, record: true };
        let mut tasks: Vec<CopyTask> = (0..200).map(|i| task(i, 1)).collect();
        // Büyük dosya paralel turun dışında kalır ama sonucu kendi sırasında döner
        tasks[50].len = BIG_FILE;
        for t in tasks.iter().filter(|t| t.src != root.join("120")) {
            fs::write(&t.src, t.src.to_string_lossy().as_bytes()).unwrap();
        }
        let job = Job::new(String::new(), JobKind::Transfer);
        let results = copy_files(&tasks, &job, || true);
        for (i, (t, r)) in tasks.iter().zip(&results).enumerate() {
            assert_eq!(r.is_ok(), i != 120);
            assert_eq!(fs::read(&t.dst).ok(), fs::read(&t.src).ok());
        }
        assert_eq!(job.files.load(Relaxed), 199);
        job.cancel.store(true, Relaxed);
        assert!(copy_files(&tasks, &job, || true).iter().all(|r| r.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::Interrupted)));
        job.finish();
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_move_of_many_files_keeps_the_source_when_one_is_missing() {
        let root = std::env::temp_dir().join(format!("swift-explorer-move-many-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (src, dest) = (root.join("from/project"), root.join("to"));
        fs::create_dir_all(&src).unwrap();
        // Hedef klasör önceden var: yeniden adlandırma değil, dosya dosya kopya yapılır
        fs::create_dir_all(dest.join("project/57")).unwrap();
        for i in 0..100 {
            fs::write(src.join(i.to_string()), b"veri").unwrap();
        }
        let job = run(vec![src.clone()], dest.clone(), true);
        assert_eq!(job.errors.lock().unwrap().len(), 1);
        assert_eq!(fs::read_dir(&src).unwrap().count(), 100);
        assert_eq!(fs::read_dir(dest.join("project")).unwrap().count(), 100);
        assert!(job.pairs.lock().unwrap().is_empty());
        // Engel kalkınca aynı taşıma kaynağı da siler
        fs::remove_dir(dest.join("project/57")).unwrap();
        let job = run(vec![src.clone()], dest.clone(), true);
        assert!(job.errors.lock().unwrap().is_empty());
        assert!(!src.exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    #[ignore = "ölçüm"]
    fn measure_small_file_copy() {
        let root = std::env::temp_dir().join(format!("swift-explorer-speed-{}", std::process::id()));
        fs::create_dir_all(root.join("from")).unwrap();
        for i in 0..3000 {
            fs::write(root.join(format!("from/{i}")), vec![1u8; 8192]).unwrap();
        }
        println!("no_seek_penalty: {}", crate::win::no_seek_penalty(&root));
        for (to, fast) in [("warm", false), ("one", false), ("many", true), ("one2", false), ("many2", true)] {
            fs::create_dir_all(root.join(to)).unwrap();
            let tasks: Vec<CopyTask> = (0..3000)
                .map(|i| CopyTask { src: root.join(format!("from/{i}")), dst: root.join(format!("{to}/{i}")), len: 8192, modified: None, source: 0, top: false, new: true, record: true })
                .collect();
            let job = Job::new(String::new(), JobKind::Transfer);
            let t = Instant::now();
            assert!(copy_files(&tasks, &job, || fast).iter().all(|r| r.is_ok()));
            println!("{to}: {:?}", t.elapsed());
            job.finish();
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_file_added_while_moving_stays_in_the_source() {
        let root = std::env::temp_dir().join(format!("swift-explorer-move-add-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (src, dest) = (root.join("from/project"), root.join("to"));
        fs::create_dir_all(&src).unwrap();
        // Klasör hedefte de var: yeniden adlandırılamaz, kopyalanıp silinir
        fs::create_dir_all(dest.join("project")).unwrap();
        for i in 0..4 {
            fs::File::create(src.join(format!("{i}.bin"))).unwrap().set_len(BIG_FILE).unwrap();
        }
        let job = spawn_transfer(vec![src.clone()], dest.clone(), true, Conflict::Replace, egui::Context::default());
        while job.done.load(Relaxed) == 0 {
            thread::yield_now();
        }
        fs::write(src.join("late.txt"), b"late").unwrap();
        while !job.finished.load(Relaxed) {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(fs::read(src.join("late.txt")).unwrap(), b"late");
        assert!(!src.join("0.bin").exists());
        assert!(dest.join("project/3.bin").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rename_changes_case_but_never_overwrites() {
        let root = std::env::temp_dir().join(format!("swift-explorer-rename-new-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), b"a").unwrap();
        fs::write(root.join("b.txt"), b"b").unwrap();
        assert_eq!(rename_new(&root.join("a.txt"), &root.join("b.txt")).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(root.join("b.txt")).unwrap(), b"b");
        rename_new(&root.join("a.txt"), &root.join("A.txt")).unwrap();
        // Aynı dosyanın ikinci adı ayrı bir öğedir, yok olmamalı
        fs::hard_link(root.join("A.txt"), root.join("c.txt")).unwrap();
        assert_eq!(rename_new(&root.join("c.txt"), &root.join("A.txt")).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        fs::remove_file(root.join("c.txt")).unwrap();
        assert!(fs::read_dir(&root).unwrap().any(|e| e.unwrap().file_name() == "A.txt"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_move_can_be_taken_back_and_repeated() {
        let root = std::env::temp_dir().join(format!("swift-explorer-moves-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("to")).unwrap();
        fs::write(root.join("to/a - Kopya.txt"), b"a").unwrap();
        // Kaynak klasör artık yok ve öğe hedefte başka ad almış
        let pair = (root.join("from/a.txt"), root.join("to/a - Kopya.txt"));
        let moves = |from: &PathBuf, to: &PathBuf| {
            let job = spawn_moves(vec![(from.clone(), to.clone())], Pass::Undo, egui::Context::default());
            while !job.finished.load(Relaxed) {
                thread::sleep(Duration::from_millis(5));
            }
            assert!(job.errors.lock().unwrap().is_empty());
            assert_eq!(*job.pairs.lock().unwrap(), [(from.clone(), to.clone())]);
            assert!(!from.exists());
            assert_eq!(fs::read(to).unwrap(), b"a");
        };
        moves(&pair.1, &pair.0);
        moves(&pair.0, &pair.1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn conflicts_list_files_inside_merged_folders() {
        let root = std::env::temp_dir().join(format!("swift-explorer-clash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (src, dest) = (root.join("from/project"), root.join("to"));
        let out = dest.join("project");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::create_dir_all(out.join("sub")).unwrap();
        fs::create_dir_all(out.join("mixed")).unwrap();
        for f in ["sub/deep", "free", "mixed"] {
            fs::write(src.join(f), b"source").unwrap();
        }
        fs::write(out.join("sub/deep"), b"old").unwrap();
        let never = AtomicBool::new(false);
        let mut found = conflicts(&[src.clone()], &dest, &[], &never);
        found.sort_by(|a, b| a.src.cmp(&b.src));
        assert_eq!(found.iter().map(|c| c.src.clone()).collect::<Vec<_>>(), [src.join("mixed"), src.join("sub/deep")]);
        assert!(!found[0].replaceable);
        assert_eq!(found[0].all(Conflict::Replace), Conflict::KeepBoth);
        let (from, to) = found[1].sides.as_ref().unwrap();
        assert_eq!((from.size, to.size), (Some(6), Some(3)));
        assert!(conflicts(&[src.clone()], &root.join("from"), &[], &never).is_empty());

        // Şifresi girilmemiş klasörün içindeki adlar listelenmez
        crate::folder_lock::create(&out, "folder password").unwrap();
        let locked = conflicts(&[src.clone()], &dest, &[], &never);
        assert_eq!(locked.iter().map(|c| &c.dst).collect::<Vec<_>>(), [&out]);
        assert!(locked[0].sides.is_none());
        let inside = conflicts(&[src.join("sub")], &out, &[], &never);
        assert_eq!(inside.iter().map(|c| &c.dst).collect::<Vec<_>>(), [&out]);
        let granted = crate::folder_lock::required(&out).unwrap();
        assert_eq!(conflicts(&[src], &dest, &granted, &never).len(), 2);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn newer_keeps_the_later_file_and_never_guesses() {
        let at = |s: u64| Some(SystemTime::UNIX_EPOCH + Duration::from_secs(s));
        let clash = |from, to, replaceable| Clash {
            src: PathBuf::new(),
            dst: PathBuf::new(),
            replaceable,
            sides: Some((Side { size: Some(1), modified: from }, Side { size: Some(1), modified: to })),
        };
        assert_eq!(clash(at(2), at(1), true).newer(), Conflict::Replace);
        assert_eq!(clash(at(1), at(2), true).newer(), Conflict::Skip);
        assert_eq!(clash(at(1), at(1), true).newer(), Conflict::Skip);
        assert_eq!(clash(None, at(1), true).newer(), Conflict::KeepBoth);
        assert_eq!(clash(at(2), at(1), false).newer(), Conflict::KeepBoth);
        assert_eq!(Clash { sides: None, ..clash(None, None, true) }.newer(), Conflict::KeepBoth);
    }

    #[test]
    fn a_folder_password_is_not_replaced_by_the_one_being_copied() {
        let root = std::env::temp_dir().join(format!("swift-explorer-marker-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (src, dest) = (root.join("from/project"), root.join("to"));
        let out = dest.join("project");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&out).unwrap();
        crate::folder_lock::create(&src, "known").unwrap();
        crate::folder_lock::create(&out, "secret").unwrap();
        let job = run(vec![src.clone()], dest, true);
        assert!(job.errors.lock().unwrap().is_empty());
        assert!(!src.exists());
        let lock = crate::folder_lock::own_lock(&out).unwrap().unwrap();
        assert!(lock.verify("secret").unwrap());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_file_is_never_copied_over_itself() {
        let root = std::env::temp_dir().join(format!("swift-explorer-self-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (src, dest) = (root.join("from"), root.join("to"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dest).unwrap();
        // 32 MB üstü dosya hedefi önce sıfırlar: kendisiyle ezilirse içeriği gider
        let big = src.join("big.bin");
        fs::write(&big, vec![7u8; BIG_FILE as usize + 1]).unwrap();
        fs::hard_link(&big, dest.join("big.bin")).unwrap();
        let job = run(vec![big.clone()], dest.clone(), false);
        assert!(job.errors.lock().unwrap().is_empty());
        assert_eq!(fs::metadata(&big).unwrap().len(), BIG_FILE + 1);
        assert_eq!(fs::read(&big).unwrap()[0], 7);
        assert!(crate::win::same_file(&src, &src.join("../from")));
        assert!(!crate::win::same_file(&src, &dest));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn same_named_files_from_two_folders_are_both_kept() {
        let root = std::env::temp_dir().join(format!("swift-explorer-twins-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for d in ["a", "b", "to"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        fs::write(root.join("a/x.txt"), b"a").unwrap();
        fs::write(root.join("b/x.txt"), b"b").unwrap();
        for cut in [false, true] {
            let dest = root.join("to");
            run(vec![root.join("a/x.txt"), root.join("b/x.txt")], dest.clone(), cut);
            let mut all: Vec<Vec<u8>> = fs::read_dir(&dest).unwrap().map(|e| fs::read(e.unwrap().path()).unwrap()).collect();
            all.sort();
            assert_eq!(all, [b"a", b"b"]);
            fs::remove_dir_all(&dest).unwrap();
            fs::create_dir_all(&dest).unwrap();
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn each_file_follows_its_own_decision() {
        let root = std::env::temp_dir().join(format!("swift-explorer-decide-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (src, dest) = (root.join("from/project"), root.join("to"));
        let out = dest.join("project");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&out).unwrap();
        for n in ["take", "keep", "both"] {
            fs::write(src.join(n), b"new").unwrap();
            fs::write(out.join(n), b"old").unwrap();
        }
        fs::write(src.join("free"), b"new").unwrap();
        let each = [("take", Conflict::Replace), ("keep", Conflict::Skip)].into_iter().map(|(n, c)| (src.join(n), c)).collect();
        // Taşımada yalnızca tutulmasına karar verilen dosya kaynakta kalır
        let job = spawn_transfer(vec![src.clone()], dest, true, Decisions { each, other: Conflict::KeepBoth }, egui::Context::default());
        while !job.finished.load(Relaxed) {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(*job.errors.lock().unwrap(), Vec::<String>::new());
        let read = |n: &str| String::from_utf8(fs::read(out.join(n)).unwrap()).unwrap();
        assert_eq!([read("take"), read("keep"), read("both"), read("free")], ["new", "old", "old", "new"]);
        assert_eq!(fs::read_dir(&out).unwrap().count(), 5);
        let left: Vec<_> = fs::read_dir(&src).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["keep"]);
        fs::remove_dir_all(&root).unwrap();
    }

    fn wait(job: &Job) {
        while !job.finished.load(Relaxed) {
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn test_dir(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("swift-explorer-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn put(p: PathBuf, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    #[test]
    fn replacing_never_touches_files_of_the_same_move() {
        let root = test_dir("ours");
        // İkisi de foo olarak aynı yere gidiyor, ilki yeniden adlandırılarak
        put(root.join("a/foo/x"), "a");
        put(root.join("b/foo/x"), "b");
        fs::create_dir_all(root.join("to")).unwrap();
        let job = run(vec![root.join("a/foo"), root.join("b/foo")], root.join("to"), true);
        assert!(job.errors.lock().unwrap().is_empty());
        let mut all: Vec<_> = fs::read_dir(root.join("to/foo")).unwrap().map(|e| fs::read_to_string(e.unwrap().path()).unwrap()).collect();
        all.sort();
        assert_eq!(all, ["a", "b"]);

        // Hedef klasör kaynağı içeriyor, foo/x hem hedef hem sıradaki kaynak
        put(root.join("n/foo/foo/x"), "orta");
        put(root.join("n/foo/foo/foo/x"), "alt");
        run(vec![root.join("n/foo/foo")], root.join("n"), true);
        assert_eq!(fs::read_to_string(root.join("n/foo/x")).unwrap(), "orta");
        let left: Vec<_> = fs::read_dir(root.join("n/foo/foo")).unwrap().map(|e| fs::read_to_string(e.unwrap().path()).unwrap()).collect();
        assert_eq!(left, ["alt"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_planned_item_is_not_carried_away_with_its_folder() {
        let root = test_dir("nested");
        put(root.join("to/foo/x"), "a");
        put(root.join("to/foo/y"), "b");
        put(root.join("b/foo/kalan"), "k");
        fs::create_dir_all(root.join("a")).unwrap();
        // y, dolu bir klasörle birleştiği için kopyalanarak taşınır; ardından foo'nun kendisi gider
        // Windows'ta aynı klasör iki farklı yazılmış olabilir
        let written = if cfg!(windows) { "to/Foo/sub" } else { "to/foo/sub" };
        let pairs = vec![(root.join(written), root.join("b/foo/sub")), (root.join("to/foo"), root.join("a/foo"))];
        put(root.join("to/foo/sub/y"), "s");
        put(root.join("b/foo/sub/eski"), "e");
        let job = spawn_moves(pairs, Pass::Undo, egui::Context::default());
        wait(&job);
        assert_eq!(*job.errors.lock().unwrap(), Vec::<String>::new());
        assert!(!root.join("to/foo").exists() && !root.join("a/foo/sub").exists());
        assert!(root.join("a/foo/x").exists() && root.join("b/foo/sub/y").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn finished_moves_are_listed_in_the_order_they_were_given() {
        let root = test_dir("order");
        put(root.join("a/foo/x"), "x");
        put(root.join("to/foo/z"), "z");
        put(root.join("b/y"), "y");
        // İlki dolu klasörle birleştiği için kopyalanır, ikincisi hemen yeniden adlandırılır
        let job = run(vec![root.join("a/foo"), root.join("b/y")], root.join("to"), true);
        let from: Vec<_> = job.pairs.lock().unwrap().iter().map(|(from, _)| from.clone()).collect();
        assert_eq!(from, [root.join("a/foo/x"), root.join("b/y")]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_failed_replace_keeps_the_old_file() {
        let root = test_dir("replace");
        put(root.join("old"), "eski");
        let task = CopyTask { src: root.join("yok"), dst: root.join("old"), len: 1, modified: None, source: 0, top: true, new: false, record: false };
        assert!(copy_file(&task, &Job::new(String::new(), JobKind::Transfer)).is_err());
        fs::File::create(root.join("big")).unwrap().set_len(BIG_FILE).unwrap();
        let job = Job::new(String::new(), JobKind::Transfer);
        job.cancel.store(true, Relaxed);
        let big = CopyTask { src: root.join("big"), len: BIG_FILE, ..task };
        assert!(write_copy(&big, &root.join("part"), &job).is_err());
        assert!(copy_file(&big, &job).is_err());
        assert_eq!(fs::read_to_string(root.join("old")).unwrap(), "eski");
        job.cancel.store(false, Relaxed);
        copy_file(&big, &job).unwrap();
        assert_eq!(fs::metadata(root.join("old")).unwrap().len(), BIG_FILE);
        fs::remove_file(root.join("part")).unwrap();
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_source_saved_after_the_copy_is_not_deleted() {
        let root = test_dir("saved");
        let file = root.join("d/a.txt");
        put(file.clone(), "eski");
        let left = Leftover { copied: Some(stamp(&file).unwrap()), dirs: vec![root.join("d")].into() };
        put(file.clone(), "yeni hali");
        let job = spawn_remove_sources(vec![(file.clone(), left)], egui::Context::default());
        wait(&job);
        assert_eq!(job.errors.lock().unwrap().len(), 1);
        assert_eq!(fs::read_to_string(&file).unwrap(), "yeni hali");
        let left = Leftover { copied: Some(stamp(&file).unwrap()), dirs: vec![root.join("d")].into() };
        wait(&spawn_remove_sources(vec![(file, left)], egui::Context::default()));
        assert!(!root.join("d").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn files_left_behind_stay_locked() {
        let root = test_dir("locked");
        let src = root.join("from/p");
        put(src.join("keep"), "yeni");
        put(src.join("go"), "yeni");
        put(src.join(crate::folder_lock::FILE_NAME), "kilit");
        put(root.join("to/p/keep"), "eski");
        let each = [(src.join("keep"), Conflict::Skip)].into_iter().collect();
        let job = spawn_transfer(vec![src.clone()], root.join("to"), true, Decisions { each, other: Conflict::KeepBoth }, egui::Context::default());
        wait(&job);
        let locked = |dir: &Path| dir.join(crate::folder_lock::FILE_NAME).exists();
        let to = root.join("to/p");
        assert!(src.join("keep").exists() && locked(&src) && !src.join("go").exists());
        // Geri alınca hedefin kilidi kalkar, yineleyince iki taraf da kilitlidir
        let mut pairs = job.pairs.lock().unwrap().clone();
        assert!(locked(&to));
        for pass in [Pass::Undo, Pass::Redo] {
            let job = spawn_moves(pairs.into_iter().map(|(a, b)| if pass == Pass::Undo { (b, a) } else { (a, b) }).collect(), pass, egui::Context::default());
            wait(&job);
            assert!(job.errors.lock().unwrap().is_empty());
            assert!(locked(&src) && locked(&to) == (pass == Pass::Redo) && src.join("go").exists() == (pass == Pass::Undo));
            pairs = job.pairs.lock().unwrap().iter().cloned().map(|(a, b)| if pass == Pass::Undo { (b, a) } else { (a, b) }).collect();
        }
        fs::remove_file(root.join("to/p/keep")).unwrap();
        wait(&spawn_transfer(vec![src.clone()], root.join("to"), true, Conflict::KeepBoth, egui::Context::default()));
        assert!(!src.exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn git_branch_reads_head() {
        let root = std::env::temp_dir().join(format!("swift-explorer-git-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("repo/.git")).unwrap();
        fs::create_dir_all(root.join("repo/src/deep")).unwrap();
        fs::write(root.join("repo/.git/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        assert_eq!(git_branch(&root.join("repo/src/deep")).as_deref(), Some("feature/x"));
        fs::write(root.join("repo/.git/HEAD"), "0123456789abcdef0123456789abcdef01234567\n").unwrap();
        assert_eq!(git_branch(&root.join("repo")).as_deref(), Some("0123456"));
        // Worktree: .git dosyası başka bir klasörü gösterir
        fs::create_dir_all(root.join("wt-meta")).unwrap();
        fs::write(root.join("wt-meta/HEAD"), "ref: refs/heads/side\n").unwrap();
        fs::create_dir_all(root.join("wt")).unwrap();
        fs::write(root.join("wt/.git"), "gitdir: ../wt-meta\n").unwrap();
        assert_eq!(git_branch(&root.join("wt")).as_deref(), Some("side"));
        fs::remove_dir_all(&root).unwrap();
    }
    #[test]
    fn folder_preview_lists_folders_first_and_counts_all() {
        let root = std::env::temp_dir().join(format!("swift-explorer-folder-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("z klasör")).unwrap();
        for n in ["b.txt", "a10.txt", "a2.txt"] {
            fs::write(root.join(n), b"x").unwrap();
        }
        let PreviewData::Folder(items, total) = read_folder_preview(&root, true, 3) else { panic!() };
        assert_eq!(total, 4);
        let names: Vec<&str> = items.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["z klasör", "a2.txt", "a10.txt"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn search_skips_locked_contents_until_that_folder_is_open() {
        let root = std::env::temp_dir().join(format!("swift-explorer-search-password-{}", std::process::id()));
        let locked = root.join("locked");
        fs::create_dir_all(&locked).unwrap();
        fs::write(root.join("visible.txt"), b"visible").unwrap();
        fs::write(locked.join("secret.txt"), b"secret").unwrap();
        crate::folder_lock::create(&locked, "password").unwrap();

        let search = |folder: PathBuf| {
            let handle = spawn_search(vec![folder], Pattern::new("*.txt"), true, egui::Context::default());
            let mut names = Vec::new();
            while let SearchMsg::Batch(entries) = handle.rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                names.extend(entries.into_iter().map(|entry| entry.name));
            }
            names
        };
        assert_eq!(search(root.clone()), ["visible.txt"]);
        assert_eq!(search(locked), ["secret.txt"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn top_extensions_counts_files_only() {
        let e = |name: &str, is_dir: bool| {
            let path = PathBuf::from(name);
            let ext = if is_dir { String::new() } else { path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default() };
            Entry { name: name.into(), name_lower: name.to_lowercase(), path, is_dir, size: 0, modified: None, created: None, hidden: false, ext, thumbnail: false, plain_dir: false }
        };
        let list = [e("a.pdf", false), e("b.PDF", false), e("c.txt", false), e("d.zip", false), e("klasor.pdf", true), e("README", false)];
        assert_eq!(top_extensions(&list, 2), [("pdf".to_string(), 2), ("txt".to_string(), 1)]);
    }
}
