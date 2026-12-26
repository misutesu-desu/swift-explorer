//! Ayar dosyası, açılış sekmeleri ve güncelleme denetimi

use super::*;

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Config {
    pub(super) bookmarks: Vec<PathBuf>,
    pub(super) tabs: Vec<PathBuf>,
    pub(super) active: usize,
    pub(super) show_hidden: bool,
    pub(super) show_preview: bool,
    pub(super) show_ext: bool,
    pub(super) sort: SortKey,
    pub(super) asc: bool,
    pub(super) view_level: usize,
    pub(super) theme: u8,
    /// 0 = Windows diline göre, 1 = Türkçe, 2 = İngilizce
    pub(super) lang: u8,
    pub(super) recent: Vec<PathBuf>,
    pub(super) tips_dismissed: bool,
    /// "Değiştirme tarihi"ne göre gruplanan klasörler (Explorer'da İndirilenler varsayılan olarak böyle)
    pub(super) grouped: Vec<PathBuf>,
    /// Pencere kapanınca süreç gizlenip bekler, sonraki açılış anında olur (Windows)
    pub(super) background: bool,
    pub(super) auto_update: bool,
    /// Son güncelleme denetimi, Unix saniyesi. Uygulamayı sık açıp kapamak istek yağdırmasın.
    pub(super) last_update_check: u64,
    /// Varsayılan dosya yöneticisi yapılmadan önceki uygulama (Linux'ta geri yüklemek için)
    pub(super) previous_folder_app: Option<String>,
    /// Sağ tık menüsünde gösterilmeyen Windows menü öğeleri
    pub(super) hidden_shell_items: Vec<String>,
    /// Ayrıntılar görünümündeki sütun genişlikleri, `details::Col` sırasıyla. 0 ya da eksikse otomatik.
    pub(super) col_widths: Vec<f32>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            bookmarks: vec![],
            tabs: vec![],
            active: 0,
            show_hidden: false,
            show_preview: false,
            show_ext: true,
            sort: SortKey::Name,
            asc: true,
            view_level: 0,
            theme: 0,
            lang: 0,
            recent: vec![],
            tips_dismissed: false,
            grouped: dirs::download_dir().into_iter().collect(),
            background: true,
            auto_update: true,
            last_update_check: 0,
            previous_folder_app: None,
            hidden_shell_items: vec![],
            col_widths: vec![],
        }
    }
}

/// Okunamayan alan varsayılanına döner, dosyanın kalanı korunur
fn parse_config(s: &str) -> Option<Config> {
    use serde_json::{from_str, from_value, Map, Value};
    if let Ok(cfg) = from_str(s) {
        return Some(cfg);
    }
    let fields: Map<String, Value> = from_str(s).ok()?;
    let known = fields.into_iter().filter(|(k, v)| from_value::<Config>(Value::Object(Map::from_iter([(k.clone(), v.clone())]))).is_ok());
    from_value(Value::Object(known.collect())).ok()
}

pub(super) fn config_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("SwiftExplorer").join("config.json"))
}

pub(super) fn load_config() -> Config {
    config_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .or_else(|| legacy_config_path().and_then(|p| std::fs::read_to_string(p).ok()))
        .and_then(|s| parse_config(&s))
        .unwrap_or_default()
}

pub(super) const UPDATE_INTERVAL: u64 = 3600;

/// Ağ yoksa ya da sunucu yanıt vermediyse bir saat beklemeden yeniden dene
pub(super) const UPDATE_RETRY: u64 = 600;

pub(super) fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Güncelleme denetleyicisinin arayüze bildirdikleri
pub(super) enum UpdateNews {
    Found(crate::update::Found),
    /// Menüden denetlendi, yeni sürüm yok
    Current,
    /// Menüden denetlendi, sunucuya ulaşılamadı
    Failed(String),
}

/// Son denetimden bu yana bir saat geçtiyse yeni sürümü denetler: açılıştan biraz sonra,
/// saatte bir ve dönen kanala sinyal gelince, yani pencere yeniden açılınca. Pencere gizliyken
/// de çalışır: yeni sürüm kurulunca gizli süreç onu arka planda başlatıp çıkar. `enabled` yoksa denetlemez.
/// Kanala `true` gelirse kullanıcı menüden istemiştir: süreye ve otomatik güncelleme ayarına bakmadan denetler.
pub(super) fn spawn_update_checker(enabled: Option<Arc<AtomicBool>>, last_check: Arc<AtomicU64>, ctx: egui::Context) -> (std::sync::mpsc::Receiver<UpdateNews>, std::sync::mpsc::Sender<bool>) {
    use std::sync::mpsc::RecvTimeoutError;
    let (tx, rx) = std::sync::mpsc::channel();
    let (wake_tx, wake_rx) = std::sync::mpsc::channel::<bool>();
    let Some(enabled) = enabled.filter(|_| crate::update::enabled()) else { return (rx, wake_tx) };
    std::thread::spawn(move || {
        crate::update::remove_old();
        // Açılışla yarışmasın; menüden istenirse beklemeden denetle
        let mut manual = false;
        let started = Instant::now();
        while let Some(left) = Duration::from_secs(15).checked_sub(started.elapsed()) {
            match wake_rx.recv_timeout(left) {
                Ok(true) => {
                    manual = true;
                    break;
                }
                Ok(false) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        let mut told = None;
        loop {
            let now = unix_now();
            let last = last_check.load(Relaxed);
            // Saat geri alındıysa da denetle
            let due = now < last || now - last >= UPDATE_INTERVAL;
            if manual || enabled.load(Relaxed) && due {
                last_check.store(now, Relaxed);
                match crate::update::check() {
                    Ok(Some(crate::update::Found::Installed(v))) => {
                        if !fsutil::jobs_running() && win::take_parked() {
                            crate::update::launch_hidden();
                            std::process::exit(0);
                        }
                        let _ = tx.send(UpdateNews::Found(crate::update::Found::Installed(v)));
                        ctx.request_repaint();
                        return;
                    }
                    Ok(Some(crate::update::Found::Available(v, url))) => {
                        if manual || told.as_ref() != Some(&v) {
                            told = Some(v.clone());
                            let _ = tx.send(UpdateNews::Found(crate::update::Found::Available(v, url)));
                        }
                    }
                    Ok(None) if manual => {
                        let _ = tx.send(UpdateNews::Current);
                    }
                    Ok(None) => {}
                    Err(e) => {
                        eprintln!("güncelleme denetlenemedi: {e}");
                        last_check.store(now.saturating_sub(UPDATE_INTERVAL - UPDATE_RETRY), Relaxed);
                        if manual {
                            let _ = tx.send(UpdateNews::Failed(e));
                        }
                    }
                }
                ctx.request_repaint();
            }
            // Bütün kopyalar aynı dakikada sormasın diye 10 dakikaya kadar rastgele kaydır
            use std::hash::BuildHasher;
            let jitter = std::collections::hash_map::RandomState::new().hash_one(now) % 600;
            let next = if enabled.load(Relaxed) { (last_check.load(Relaxed) + UPDATE_INTERVAL).saturating_sub(unix_now()).min(UPDATE_INTERVAL) } else { UPDATE_INTERVAL };
            manual = match wake_rx.recv_timeout(Duration::from_secs(next + jitter)) {
                Ok(m) => m,
                Err(RecvTimeoutError::Timeout) => false,
                Err(RecvTimeoutError::Disconnected) => return,
            };
        }
    });
    (rx, wake_tx)
}

/// Açılacak sekmeler ve etkin olanın sırası
pub(super) fn startup_tabs(cfg: &Config, start: Option<PathBuf>) -> (Vec<PathBuf>, usize) {
    // Bir klasörle başlatıldıysa (ör. "Birlikte aç", Ctrl+N) yalnızca onu aç
    if let Some(s) = start {
        return (vec![s], 0);
    }
    if cfg.tabs.is_empty() {
        return (vec![PathBuf::new()], 0); // Giriş
    }
    // Yolların varlığı burada sorulmaz: kapalı bir ağ klasörü pencereyi bekletmesin, sekmesi de kaybolmasın
    (cfg.tabs.clone(), cfg.active.min(cfg.tabs.len() - 1))
}

/// Uygulama silinmeden önce kaldırma betiği çağırır: klasörler yine eski uygulamada açılır,
/// oturum açılınca başlatma kaydı silinir. Pencere açmaz.
pub fn unregister() {
    if win::is_default_file_manager() {
        win::set_default_file_manager(false, load_config().previous_folder_app.as_deref());
    }
    win::set_autostart(false);
}

/// Pencere ve GPU sürücüsü hazırlanırken (~200 ms) ilk ekranı hazırlar: açılış klasörünü
/// okur, ikon iş parçacıklarını başlatır ve ilk görünecek öğelerin ikon/küçük resimlerini
/// arayüzün isteyeceği boyut ve türde önceden üretir.
pub fn prefetch_startup(start: Option<PathBuf>) {
    crate::images::start();
    let cfg = load_config();
    let (paths, active) = startup_tabs(&cfg, start);
    let first = Some(normalize(&paths[active])).filter(|p| !crate::tab::is_virtual(p));
    let level = cfg.view_level.min(VIEW_LEVELS.len() - 1);
    let grouped = first.as_ref().is_some_and(|d| cfg.grouped.contains(d));
    let (sort, asc, show_hidden) = (cfg.sort, cfg.asc, cfg.show_hidden);
    // Gezinti bölmesi ve sekme şeridi: açılış klasörü yanıt vermese de hazır olsun
    std::thread::spawn(move || {
        let small = px_bucket(16.0 * shell::system_scale());
        let places = known_folders().into_iter().map(|(_, _, p)| p).chain(paths.iter().map(|p| App::loc_icon(p)));
        crate::images::prefetch(places.map(|p| (p, small, true)).collect());
    });
    let begun = Instant::now();
    std::thread::spawn(move || {
        let dir = first.filter(|p| folder_lock::required(p).is_ok_and(|locks| locks.is_empty()));
        if let Some(d) = &dir {
            fsutil::prefetch(d.clone());
        }
        let scale = shell::system_scale();
        let px = |logical: f32| px_bucket(logical * scale);
        let mut reqs = Vec::new();
        // İlk ekrandaki öğeler, arayüzdeki sırayla (rebuild_view ile aynı kurallar)
        if let Some(dir) = &dir {
            let mut entries: Vec<Entry> = std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|de| !folder_lock::is_marker(Path::new(&de.file_name())))
                .filter_map(|de| de.metadata().ok().map(|md| Entry::from_metadata(de.path(), &md)))
                .filter(|e| show_hidden || !e.hidden)
                .collect();
            entries.sort_by(|a, b| fsutil::compare(a, b, sort, asc));
            if grouped {
                let now = chrono::Local::now();
                entries.sort_by_key(|e| fsutil::date_group(e.modified, now));
            }
            let mut seen = std::collections::HashSet::new();
            for e in entries.iter().take(60) {
                let (p, icon_only) = if level == 0 {
                    (px(18.0), true)
                } else {
                    (px(VIEW_LEVELS[level].0 as f32), !e.thumbnail)
                };
                let key = if icon_only { icon_key(&e.path, e.is_dir, &e.ext, p, e.plain_dir) } else { format!("t{p}:{}", e.path.display()) };
                if seen.insert(key) {
                    reqs.push((e.path.clone(), p, icon_only));
                }
            }
        }
        // Pencere bu süreden sonra beklemeden gösterilir, geç kalan ön istekler boşuna saklanırdı
        if begun.elapsed() < Duration::from_secs(1) {
            crate::images::prefetch(reqs);
        }
    });
}

/// Uygulamanın eski adıyla (Hızlı Gezgin) kaydedilmiş ayarlar; yeni dosya yoksa bunlar okunur
pub(super) fn legacy_config_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("HizliGezgin").join("config.json"))
}

pub(super) fn known_folders() -> Vec<(&'static str, &'static str, PathBuf)> {
    [
        ("🖥", crate::i18n::t("Masaüstü"), dirs::desktop_dir()),
        ("⬇", crate::i18n::t("İndirilenler"), dirs::download_dir()),
        ("📄", crate::i18n::t("Belgeler"), dirs::document_dir()),
        ("🖼", crate::i18n::t("Resimler"), dirs::picture_dir()),
        ("🎵", crate::i18n::t("Müzikler"), dirs::audio_dir()),
        ("🎞", crate::i18n::t("Videolar"), dirs::video_dir()),
    ]
    .into_iter()
    .filter_map(|(i, n, p)| p.map(|p| (i, n, p)))
    .collect()
}

impl App {
    pub(super) fn poll_update(&mut self) {
        while let Ok(news) = self.update_rx.try_recv() {
            self.update_checking = false;
            match news {
                UpdateNews::Found(crate::update::Found::Installed(v)) => {
                    self.update_installed = true;
                    self.toast(crate::i18n::tf("Swift Explorer {} yüklendi. Pencereyi kapatınca yeni sürüme geçilir.", &[&v]), false);
                }
                UpdateNews::Found(crate::update::Found::Available(v, url)) => {
                    self.toast(crate::i18n::tf("Yeni sürüm var: {}. İndirmek için: {}", &[&v, &url]), false);
                }
                UpdateNews::Current => {
                    self.toast(crate::i18n::tf("Swift Explorer güncel: {}", &[&env!("CARGO_PKG_VERSION")]), false);
                }
                UpdateNews::Failed(e) => {
                    self.toast(crate::i18n::tf("Güncelleme denetlenemedi: {}", &[&e]), true);
                }
            }
        }
    }

    pub(super) fn save_config(&mut self) {
        let cfg = Config {
            bookmarks: self.bookmarks.clone(),
            tabs: self.tabs.iter().map(|t| t.path.clone()).collect(),
            active: self.active,
            show_hidden: self.show_hidden,
            show_preview: self.show_preview,
            show_ext: self.show_ext,
            sort: self.sort,
            asc: self.asc,
            view_level: self.view_level,
            theme: self.theme,
            lang: self.lang,
            recent: self.recent.clone(),
            hidden_shell_items: self.hidden_shell.clone(),
            col_widths: self.col_widths.clone(),
            tips_dismissed: self.tips_dismissed,
            grouped: self.grouped.clone(),
            background: self.background,
            auto_update: self.auto_update.load(Relaxed),
            last_update_check: self.last_update_check.load(Relaxed),
            previous_folder_app: self.previous_folder_app.clone(),
        };
        if let Some(p) = config_path() {
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            if let Ok(s) = serde_json::to_string_pretty(&cfg) {
                if s != self.saved_config {
                    let _ = std::fs::write(p, &s);
                    self.saved_config = s;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_values_only_reset_their_own_setting() {
        let cfg = parse_config(r#"{"sort":"Colour","view_level":2,"theme":"neon","asc":false}"#).unwrap();
        assert!(cfg.sort == SortKey::Name && cfg.theme == 0);
        assert!(cfg.view_level == 2 && !cfg.asc);
        assert!(parse_config("{").is_none());
    }

    #[test]
    fn unreachable_tabs_survive_startup() {
        let missing = std::env::temp_dir().join("swift-explorer-olmayan-klasor");
        let cfg = Config { tabs: vec![PathBuf::new(), missing.clone()], active: 1, ..Default::default() };
        assert_eq!(startup_tabs(&cfg, None), (cfg.tabs.clone(), 1));
        assert_eq!(startup_tabs(&cfg, Some(missing.clone())), (vec![missing], 0));
        assert_eq!(startup_tabs(&Config::default(), None), (vec![PathBuf::new()], 0));
    }
}
