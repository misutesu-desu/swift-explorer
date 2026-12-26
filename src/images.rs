//! İkon ve küçük resimleri arka planda üretip doku olarak önbelleğe alır.
//! Görüntülerin kendisi platform modülünden (`shell::shell_image`) gelir.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Instant;

#[derive(Clone)]
pub enum Img {
    /// İstendiği an
    Pending(Instant),
    Ready(egui::TextureHandle),
    Failed,
}

/// `key` boşsa açılış ön isteğidir: sonuç `EARLY` tablosuna yazılır
struct Req {
    key: String,
    path: PathBuf,
    size: i32,
    icon_only: bool,
}

/// Bekleyen istekler. Sondaki önce işlenir: hızlı kaydırmada ekrandaki öğeler önce gelir.
#[derive(Default)]
struct Queue {
    icons: Vec<Req>,
    thumbs: Vec<Req>,
}

impl Queue {
    fn push(&mut self, r: Req) {
        if r.icon_only { &mut self.icons } else { &mut self.thumbs }.push(r);
    }

    fn pop(&mut self, icons_only: bool) -> Option<Req> {
        self.icons.pop().or_else(|| if icons_only { None } else { self.thumbs.pop() })
    }

    /// Ekranda olmayanları en sona bırakır, iki kümenin kendi sırası değişmez
    fn defer_thumbs(&mut self, on_screen: impl Fn(&Req) -> bool) {
        self.thumbs.sort_by_cached_key(|r| on_screen(r));
    }
}

/// Dosyanın değiştirilme zamanı ve boyutu
pub type Version = (Option<std::time::SystemTime>, u64);

type Done = (String, Option<egui::ColorImage>);
type EarlyKey = (PathBuf, i32, bool);

enum Early {
    /// Üretiliyor; arayüz bu arada isterse sonucu bu anahtarla kanala gönder
    Pending(Option<String>),
    Done(Option<egui::ColorImage>),
}

/// Arka plan iş parçacıkları süreç başına bir kez başlar. `start` pencere ve GPU
/// hazırlanırken çağrılır; Windows kabuğunun soğuk açılışı (COM, ikon işleyicileri)
/// ve ilk ekranın ikonları pencere beklenirken biter.
struct Workers {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    tx: Sender<Done>,
    rx: Mutex<Option<Receiver<Done>>>,
}

static WORKERS: OnceLock<Workers> = OnceLock::new();
static EARLY: Mutex<Option<HashMap<EarlyKey, Early>>> = Mutex::new(None);

/// Bitince yeniden çizim istenecek arayüz bağlamı (pencere hazır olunca atanır)
pub static UI_CTX: OnceLock<egui::Context> = OnceLock::new();

pub fn repaint() {
    if let Some(ctx) = UI_CTX.get() {
        ctx.request_repaint();
    }
}

fn produce(req: &Req) -> Option<egui::ColorImage> {
    // Shell ara sıra (özellikle aynı anda çok istekte) başarısız olur; birkaç kez dene
    let mut img = None;
    for attempt in 0..3 {
        img = crate::shell::shell_image(&req.path, req.size, req.icon_only);
        if img.is_some() {
            break;
        }
        if !req.icon_only && attempt == 1 {
            // Küçük resim yoksa ikona düş
            img = crate::shell::shell_image(&req.path, req.size, true);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    img
}

fn workers() -> &'static Workers {
    WORKERS.get_or_init(|| {
        let queue: Arc<(Mutex<Queue>, Condvar)> = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let (tx, rx): (Sender<Done>, _) = channel();
        for n in 0..4 {
            // Küçük resim üretmek saniyeler sürebilir; biri hep simgelere açık kalır
            let icons_only = n == 0;
            let q = queue.clone();
            let tx = tx.clone();
            std::thread::spawn(move || {
                crate::shell::init_worker_thread();
                loop {
                    let req = {
                        let (m, cv) = &*q;
                        let mut g = m.lock().unwrap();
                        loop {
                            if let Some(r) = g.pop(icons_only) {
                                break r;
                            }
                            g = cv.wait(g).unwrap();
                        }
                    };
                    let img = produce(&req);
                    let key = if req.key.is_empty() {
                        let mut early = EARLY.lock().unwrap();
                        let Some(map) = early.as_mut() else { continue };
                        let k = (req.path, req.size, req.icon_only);
                        match map.get_mut(&k) {
                            Some(Early::Pending(Some(_))) => {
                                let Some(Early::Pending(Some(key))) = map.remove(&k) else { unreachable!() };
                                key
                            }
                            Some(e) => {
                                *e = Early::Done(img);
                                continue;
                            }
                            None => continue, // açılış bitti, artık istenmiyor
                        }
                    } else {
                        req.key
                    };
                    if tx.send((key, img)).is_err() {
                        return;
                    }
                    repaint();
                }
            });
        }
        Workers { queue, tx, rx: Mutex::new(Some(rx)) }
    })
}

/// İş parçacıklarını başlatır (zaten başladıysa bir şey yapmaz)
pub fn start() {
    workers();
}

/// Açılışta ilk ekranda istenecek görüntüleri (yol, piksel, yalnızca ikon) önceden üretir.
/// Arayüz aynı isteği yapınca sonuç beklemeden kullanılır.
pub fn prefetch(items: Vec<EarlyKey>) {
    let mut reqs = Vec::with_capacity(items.len());
    {
        let mut early = EARLY.lock().unwrap();
        let map = early.get_or_insert_with(HashMap::new);
        for (path, size, icon_only) in items {
            if map.insert((path.clone(), size, icon_only), Early::Pending(None)).is_none() {
                reqs.push(Req { key: String::new(), path, size, icon_only });
            }
        }
    }
    // LIFO kuyruk: ilk öğe en önce işlensin diye ters sırayla ve dibe ekle
    reqs.reverse();
    let (m, cv) = &*workers().queue;
    let (icons, thumbs): (Vec<Req>, Vec<Req>) = reqs.into_iter().partition(|r| r.icon_only);
    let mut q = m.lock().unwrap();
    q.icons.splice(0..0, icons);
    q.thumbs.splice(0..0, thumbs);
    drop(q);
    cv.notify_all();
}

/// Açılış bitti: kullanılmayan ön sonuçları bırak. Üretimi süren ve arayüzün beklediği
/// istekler (Pending(Some)) iş parçacığı bitirince teslim edilir.
pub fn end_prefetch() {
    let mut early = EARLY.lock().unwrap();
    if let Some(map) = early.as_mut() {
        map.retain(|_, e| matches!(e, Early::Pending(Some(_))));
        if map.is_empty() {
            *early = None;
        }
    }
}

/// Önbellekteki görüntülerin toplam piksel belleği (GPU/paylaşımlı bellek) üst sınırı.
/// Aşılınca en uzun süredir çizilmeyenler bırakılır; ekrandakiler hiç atılmaz.
const BUDGET_BYTES: usize = 160 << 20;

struct Slot {
    img: Img,
    /// En son istendiği kare
    used: u64,
    /// Son isteğin yapıldığı sürüm, simgelerde boş. İstek kuyruktan atıldıysa None.
    version: Option<Version>,
    /// `version` sürümünün en son istendiği kare
    matched: u64,
    /// Başka bir listenin istediği, yeniden çizim beklenen eski sürüm
    older: Option<Version>,
    /// İstek kuyrukta ya da üretiliyor. O sırada `img` eski görüntüyü göstermeyi sürdürür.
    loading: bool,
}

impl Slot {
    fn new(version: Version, frame: u64) -> Slot {
        Slot { img: Img::Pending(Instant::now()), used: frame, version: Some(version), matched: frame, older: None, loading: true }
    }

    /// Görüntü `version` için yeniden üretilmeli mi; öyleyse isteği yapılmış sayar.
    /// Üretim sürerken yenisi istenmez, bitince sürüm hâlâ farklıysa sonraki karede istenir.
    fn renew(&mut self, version: Version, frame: u64) -> bool {
        if self.version == Some(version) {
            self.matched = frame;
            return false;
        }
        if self.loading {
            return false;
        }
        // Aynı dosyayı gösteren iki listeden biri henüz yenilenmemiş olabilir. Eski sürüm ancak
        // yenisini isteyen kalmayınca üretilir, yoksa iki liste görüntüyü sırayla yeniletirdi.
        if self.version.is_some_and(|v| version < v) && self.matched + 1 >= frame {
            if self.older.replace(version) != Some(version) {
                repaint();
            }
            return false;
        }
        (self.version, self.matched, self.older, self.loading) = (Some(version), frame, None, true);
        true
    }

    /// Kuyruktan atılan istek. Gösterilecek eski görüntü yoksa false döner.
    fn cancel(&mut self) -> bool {
        self.version = None;
        self.loading = false;
        !matches!(self.img, Img::Pending(_))
    }
}

/// Arka plan iş parçacıklarında ikon/küçük resim üretip doku olarak önbelleğe alır.
/// Piksel olarak aynı görüntüler (ör. binlerce standart klasör ikonu) tek dokuyu paylaşır.
pub struct ImageCache {
    textures: HashMap<String, Slot>,
    /// İçerik özeti → doku ve bayt boyutu
    unique: HashMap<u64, (egui::TextureHandle, usize)>,
    unique_bytes: usize,
    frame: u64,
    /// Bekleyen bir görüntü yeniden ekrana girdi: kuyrukta öne alınmalı
    reorder: bool,
    queue: Arc<(Mutex<Queue>, Condvar)>,
    rx: Receiver<Done>,
    tx: Sender<Done>,
}

impl ImageCache {
    pub fn new(ctx: &egui::Context) -> ImageCache {
        let _ = UI_CTX.set(ctx.clone());
        let w = workers();
        let rx = w.rx.lock().unwrap().take().expect("ImageCache yalnızca bir kez oluşturulur");
        ImageCache {
            textures: HashMap::new(),
            unique: HashMap::new(),
            unique_bytes: 0,
            frame: 0,
            reorder: false,
            queue: w.queue.clone(),
            rx,
            tx: w.tx.clone(),
        }
    }

    /// `thumb` küçük resmi istenen dosyanın sürümü, None simge ister
    pub fn get(&mut self, key: &str, path: &Path, size: i32, thumb: Option<Version>) -> Img {
        let icon_only = thumb.is_none();
        let version = thumb.unwrap_or_default();
        let img = if let Some(t) = self.textures.get_mut(key) {
            self.reorder |= !icon_only && t.used + 1 < self.frame && t.loading;
            t.used = self.frame;
            if !t.renew(version, self.frame) {
                return t.img.clone();
            }
            t.img.clone()
        } else {
            let slot = Slot::new(version, self.frame);
            let img = slot.img.clone();
            self.textures.insert(key.to_string(), slot);
            if self.take_early(key, path, size, icon_only) {
                return img;
            }
            img
        };
        let (m, cv) = &*self.queue;
        m.lock().unwrap().push(Req { key: key.to_string(), path: path.to_path_buf(), size, icon_only });
        // Tek uyandırma, küçük resim alamayan simge iş parçacığına denk gelebilir
        cv.notify_all();
        img
    }

    /// Açılışta önceden istenmiş bir görüntüyse onu kullanır; hazırsa bir sonraki
    /// `poll`'da, değilse üretilince gelir. Yeni istek gerekmez.
    fn take_early(&mut self, key: &str, path: &Path, size: i32, icon_only: bool) -> bool {
        let mut early = EARLY.lock().unwrap();
        let Some(map) = early.as_mut() else { return false };
        let k = (path.to_path_buf(), size, icon_only);
        match map.get_mut(&k) {
            Some(Early::Pending(slot @ None)) => {
                *slot = Some(key.to_string());
                true
            }
            Some(Early::Done(_)) => {
                let Some(Early::Done(img)) = map.remove(&k) else { unreachable!() };
                let _ = self.tx.send((key.to_string(), img));
                true
            }
            _ => false,
        }
    }

    /// Yüklenmeyi bekleyen görüntü var mı (açılışta pencereyi göstermek için)
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn busy(&self) -> bool {
        self.textures.values().any(|t| matches!(t.img, Img::Pending(_)))
    }

    /// Bekleyen (henüz işlenmemiş) istekleri atar; klasör değişince eski istekler beklemesin.
    /// Açılış ön istekleri kuyrukta kalır; ilgili sekme/görünüm hâlâ isteyebilir.
    pub fn drop_pending(&mut self) {
        let mut q = self.queue.0.lock().unwrap();
        let Queue { icons, thumbs } = &mut *q;
        for list in [icons, thumbs] {
            list.retain(|r| {
                if self.textures.get_mut(&r.key).is_some_and(|s| !s.cancel()) {
                    self.textures.remove(&r.key);
                }
                r.key.is_empty()
            });
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        // Yeni istekler zaten en önde. Sıra yalnız bekleyen bir öğeye geri kaydırılınca bozulur.
        if std::mem::take(&mut self.reorder) {
            let (textures, frame) = (&self.textures, self.frame);
            self.queue.0.lock().unwrap().defer_thumbs(|r| textures.get(&r.key).is_some_and(|s| s.used + 1 >= frame));
        }
        let mut replaced = false;
        while let Ok((key, img)) = self.rx.try_recv() {
            let img = match img {
                Some(i) => Img::Ready(self.texture_for(ctx, &key, i)),
                None => Img::Failed,
            };
            let Some(slot) = self.textures.get_mut(&key) else { continue };
            replaced |= matches!(slot.img, Img::Ready(_));
            (slot.img, slot.used, slot.loading) = (img, self.frame, false);
        }
        if replaced {
            self.prune_unique();
        }
        if self.unique_bytes > BUDGET_BYTES {
            self.evict();
        }
    }

    /// Aynı piksellere sahip bir doku varsa onu paylaşır, yoksa yükler
    fn texture_for(&mut self, ctx: &egui::Context, key: &str, img: egui::ColorImage) -> egui::TextureHandle {
        use std::hash::{BuildHasher, Hash, Hasher};
        let mut h = egui::ahash::RandomState::with_seeds(1, 2, 3, 4).build_hasher();
        img.size.hash(&mut h);
        img.as_raw().hash(&mut h);
        let digest = h.finish();
        if let Some((tex, _)) = self.unique.get(&digest) {
            return tex.clone();
        }
        let bytes = img.pixels.len() * 4;
        let tex = ctx.load_texture(key, img, egui::TextureOptions::LINEAR);
        self.unique.insert(digest, (tex.clone(), bytes));
        self.unique_bytes += bytes;
        tex
    }

    /// En uzun süredir çizilmeyenleri bütçenin %75'ine inene dek bırakır
    fn evict(&mut self) {
        let mut order: Vec<(u64, String)> =
            self.textures.iter().filter(|(_, s)| s.used < self.frame.saturating_sub(1) && !s.loading).map(|(k, s)| (s.used, k.clone())).collect();
        order.sort_unstable();
        let target = BUDGET_BYTES / 4 * 3;
        for chunk in order.chunks(64) {
            for (_, k) in chunk {
                self.textures.remove(k);
            }
            self.prune_unique();
            if self.unique_bytes <= target {
                break;
            }
        }
    }

    /// Artık hiçbir anahtarın göstermediği dokuları bırakır
    fn prune_unique(&mut self) {
        let live: std::collections::HashSet<egui::TextureId> =
            self.textures.values().filter_map(|s| if let Img::Ready(t) = &s.img { Some(t.id()) } else { None }).collect();
        let mut freed = 0;
        self.unique.retain(|_, (t, b)| {
            let keep = live.contains(&t.id());
            if !keep {
                freed += *b;
            }
            keep
        });
        self.unique_bytes -= freed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue(items: &[(&str, bool)]) -> Queue {
        let mut q = Queue::default();
        for &(key, icon_only) in items {
            q.push(Req { key: key.into(), path: PathBuf::new(), size: 16, icon_only });
        }
        q
    }

    fn drain(q: &mut Queue, icons_only: bool) -> Vec<String> {
        std::iter::from_fn(|| q.pop(icons_only)).map(|r| r.key).collect()
    }

    #[test]
    fn thumbnails_do_not_block_icons() {
        let mut q = queue(&[("i1", true), ("t1", false), ("i2", true), ("t2", false)]);
        assert_eq!(drain(&mut q, true), ["i2", "i1"]);
        assert_eq!(drain(&mut q, false), ["t2", "t1"]);
    }

    /// Üretilmiş bir küçük resim
    fn ready(version: Version, frame: u64) -> Slot {
        let tex = egui::Context::default().load_texture("t", egui::ColorImage::example(), egui::TextureOptions::LINEAR);
        Slot { img: Img::Ready(tex), loading: false, ..Slot::new(version, frame) }
    }

    fn at(secs: u64) -> Version {
        (Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs)), 10)
    }

    #[test]
    fn an_edited_file_keeps_its_old_thumbnail_until_the_new_one_is_made() {
        let mut s = ready(at(1), 1);
        assert!(!s.renew(at(1), 2));
        assert!(s.renew(at(2), 3));
        assert!(matches!(s.img, Img::Ready(_)));
        // Üretilirken dosya yine değişirse ikinci istek öncekinin bitmesini bekler
        assert!(!s.renew(at(3), 4));
        s.loading = false;
        assert!(s.renew(at(3), 5));
        // Klasör değişince atılan istek yeniden yapılır, eski görüntü durur
        assert!(s.cancel());
        assert!(s.renew(at(3), 6));
        assert!(!Slot::new(at(1), 1).cancel());
    }

    #[test]
    fn two_lists_with_different_versions_do_not_take_turns() {
        let mut s = ready(at(2), 1);
        for frame in 2..5 {
            assert!(!s.renew(at(1), frame));
            assert!(!s.renew(at(2), frame));
        }
        // Dosyanın eski hâli geri konduysa yenisini isteyen kalmaz
        assert!(!s.renew(at(1), 5));
        assert!(s.renew(at(1), 6));
    }

    #[test]
    fn off_screen_thumbnails_go_last() {
        let mut q = queue(&[("a", false), ("b", false), ("c", false), ("d", false)]);
        q.defer_thumbs(|r| r.key == "a" || r.key == "b");
        assert_eq!(drain(&mut q, false), ["b", "a", "d", "c"]);
    }
}
