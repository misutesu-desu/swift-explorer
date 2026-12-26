//! Sayı, boyut, süre ve tarihlerin ekrandaki biçimi

use std::time::SystemTime;

pub fn size(n: u64) -> String {
    const U: [&str; 5] = ["bayt", "KB", "MB", "GB", "TB"];
    if n < 1024 {
        return crate::i18n::tf("{} bayt", &[&n]);
    }
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    let s = if v < 10.0 { format!("{v:.2}") } else if v < 100.0 { format!("{v:.1}") } else { format!("{v:.0}") };
    format!("{} {}", s.replace('.', ","), U[i])
}

pub fn time(t: Option<SystemTime>) -> String {
    match t {
        Some(t) => chrono::DateTime::<chrono::Local>::from(t).format("%d.%m.%Y %H:%M").to_string(),
        None => String::new(),
    }
}

/// Türkçe binlik ayracı: 1172 → "1.172"
pub fn count(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('.');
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
