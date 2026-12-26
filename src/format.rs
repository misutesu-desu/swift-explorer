//! Sayı, boyut, süre ve tarihlerin ekrandaki biçimi

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime};

/// Sayı yazımı: Windows'ta kullanıcının bölge ayarı, Linux'ta arayüz dili
pub struct Region {
    pub decimal: String,
    pub group: String,
    /// En sağdaki üç basamaktan sonraki grupların boyu; Hindistan'da 2
    pub rest: usize,
}

struct Cache {
    read: Instant,
    lang: &'static str,
    region: Region,
    /// Dakika başına yazılmış tarih; aynı satırlar her karede yeniden çizilir
    times: HashMap<u64, String>,
}

thread_local! {
    static CACHE: RefCell<Option<Cache>> = const { RefCell::new(None) };
}

/// Bölge ayarı uygulama açıkken değişebilir, arka planda bekleyen süreç günlerce yaşar
const REREAD: Duration = Duration::from_secs(5);

const MAX_TIMES: usize = 10_000;

fn cached<R>(f: impl FnOnce(&mut Cache) -> R) -> R {
    CACHE.with_borrow_mut(|c| {
        let lang = crate::i18n::lang_code();
        if c.as_ref().is_none_or(|c| c.lang != lang || c.read.elapsed() > REREAD || c.times.len() > MAX_TIMES) {
            *c = Some(Cache { read: Instant::now(), lang, region: crate::win::region(), times: HashMap::new() });
        }
        f(c.as_mut().unwrap())
    })
}

pub fn size(n: u64) -> String {
    if n < 1024 {
        return crate::i18n::tf("{} bayt", &[&n]);
    }
    cached(|c| size_in(n, &c.region))
}

/// 1024 bayt ve üstü
fn size_in(n: u64, region: &Region) -> String {
    const U: [&str; 4] = ["KB", "MB", "GB", "TB"];
    let mut v = n as f64 / 1024.0;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    let digits = if v < 10.0 { 2 } else if v < 100.0 { 1 } else { 0 };
    let s = format!("{v:.digits$}");
    let s = match s.split_once('.') {
        Some((whole, part)) => format!("{whole}{}{part}", region.decimal),
        None => group(&s, region),
    };
    format!("{s} {}", U[i])
}

pub fn time(t: Option<SystemTime>) -> String {
    let Some(t) = t else { return String::new() };
    let write = || crate::win::date_time(&t.into());
    match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => cached(|c| c.times.entry(d.as_secs() / 60).or_insert_with(write).clone()),
        Err(_) => write(),
    }
}

/// Binlik ayraçlı sayı: 1172, Türkçede "1.172"
pub fn count(n: usize) -> String {
    cached(|c| group(&n.to_string(), &c.region))
}

fn group(digits: &str, region: &Region) -> String {
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        let left = digits.len() - i;
        if i > 0 && left >= 3 && (left - 3) % region.rest == 0 {
            out.push_str(&region.group);
        }
        out.push(c);
    }
    out
}

pub fn duration(s: f64) -> String {
    let s = s.round() as u64;
    if s < 60 {
        crate::i18n::tf("{} sn", &[&s])
    } else if s < 3600 {
        crate::i18n::tf("{} dk {} sn", &[&(s / 60), &(s % 60)])
    } else {
        crate::i18n::tf("{} sa {} dk", &[&(s / 3600), &((s % 3600) / 60)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(decimal: &str, group: &str, rest: usize) -> Region {
        Region { decimal: decimal.into(), group: group.into(), rest }
    }

    #[test]
    fn numbers_follow_the_region() {
        let (tr, en, hindi) = (region(",", ".", 3), region(".", ",", 3), region(".", ",", 2));
        assert_eq!(group("172", &tr), "172");
        assert_eq!(group("1172", &tr), "1.172");
        assert_eq!(group("1234567", &en), "1,234,567");
        assert_eq!(group("12345678", &hindi), "1,23,45,678");
        assert_eq!(size_in(1536, &tr), "1,50 KB");
        assert_eq!(size_in(1536, &en), "1.50 KB");
        assert_eq!(size_in(1023 * 1024 * 1024, &tr), "1.023 MB");
        assert_eq!(size_in(5000 << 40, &en), "5,000 TB");
    }
}
