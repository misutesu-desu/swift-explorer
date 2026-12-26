//! Fontlar, renkler ve tema

use super::*;

pub(super) fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    #[cfg(not(windows))]
    if let Some(bytes) = linux_ui_font() {
        fonts.font_data.insert("system".into(), Arc::new(egui::FontData::from_owned(bytes)));
        fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap().insert(0, "system".into());
    }
    #[cfg(windows)]
    for (name, file, front) in [("segoe", "segoeui.ttf", true), ("segoe_sym", "seguisym.ttf", false)] {
        if let Ok(bytes) = std::fs::read(format!("C:\\Windows\\Fonts\\{file}")) {
            fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_owned(bytes)));
            let fam = fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap();
            if front {
                fam.insert(0, name.into());
            } else {
                fam.push(name.into());
            }
        }
    }
    // İkonlar: önce egui'nin emoji/ikon fontları, böylece Segoe UI'ın tek renkli glifleri araya girmez
    let mut icons: Vec<String> = vec!["emoji-icon-font".into(), "NotoEmoji-Regular".into()];
    icons.extend(fonts.families[&egui::FontFamily::Proportional].iter().cloned());
    // Explorer'ın kendi glifleri: Windows 11'de Segoe Fluent Icons, Windows 10'da Segoe MDL2 Assets
    let mut fluent = icons.clone();
    #[cfg(not(windows))]
    {
        fonts.font_data.insert(FLUENT.into(), Arc::new(egui::FontData::from_static(include_bytes!("../../assets/fluent-icons.ttf"))));
        fluent.insert(0, FLUENT.into());
    }
    #[cfg(windows)]
    for file in ["SegoeIcons.ttf", "segmdl2.ttf"] {
        if let Ok(bytes) = std::fs::read(format!("C:\\Windows\\Fonts\\{file}")) {
            fonts.font_data.insert(FLUENT.into(), Arc::new(egui::FontData::from_owned(bytes)));
            fluent.insert(0, FLUENT.into());
            break;
        }
    }
    fonts.families.insert(egui::FontFamily::Name(ICONS.into()), icons);
    fonts.families.insert(egui::FontFamily::Name(FLUENT.into()), fluent);
    ctx.set_fonts(fonts);
}

/// Çince, Japonca ve Korece glifler: dosya adları ve arayüz kutucuk yerine yazıyla görünsün diye
/// sistemin CJK fontları yedek olarak eklenir. Dosyalar 5-20 MB olduğundan arka planda okunur.
pub(super) fn load_cjk_fonts(ctx: &egui::Context) {
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        for (name, data) in cjk_fonts() {
            let families = [egui::FontFamily::Proportional, egui::FontFamily::Name(ICONS.into()), egui::FontFamily::Name(FLUENT.into())]
                .into_iter()
                .map(|family| egui::epaint::text::InsertFontFamily { family, priority: egui::epaint::text::FontPriority::Lowest })
                .collect();
            ctx.add_font(egui::epaint::text::FontInsert::new(name, data, families));
        }
        ctx.request_repaint();
    });
}

/// Microsoft YaHei (Çince ve kana), Hangul için Malgun Gothic. Japonca arayüzde Japon glif
/// biçimleri için önce Yu Gothic; YaHei yine de kalır, çünkü Yu Gothic'te Basitleştirilmiş Çince yok.
#[cfg(windows)]
pub(super) fn cjk_fonts() -> Vec<(&'static str, egui::FontData)> {
    let read = |file: &str| std::fs::read(format!("C:\\Windows\\Fonts\\{file}")).ok().map(egui::FontData::from_owned);
    // Yu Gothic'in glifleri Segoe UI'ın taban çizgisinin üstünde kalıyor; biraz aşağı alınır
    let ja = (crate::i18n::lang_code() == "ja").then(|| read("YuGothM.ttc")).flatten().map(|d| d.tweak(egui::FontTweak { y_offset_factor: 0.3, ..Default::default() }));
    [("cjk_ja", ja), ("cjk", read("msyh.ttc")), ("hangul", read("malgun.ttf"))].into_iter().filter_map(|(n, d)| Some((n, d?))).collect()
}

/// fontconfig'in Çince (Japonca arayüzde Japonca) için seçtiği font; Noto Sans CJK Korece'yi de kapsar
#[cfg(not(windows))]
pub(super) fn cjk_fonts() -> Vec<(&'static str, egui::FontData)> {
    let lang = if crate::i18n::lang_code() == "ja" { "ja" } else { "zh-cn" };
    let font = || {
        let out = std::process::Command::new("fc-match").args(["-f", "%{file}\n%{index}", &format!("sans-serif:lang={lang}")]).output().ok()?;
        let out = String::from_utf8(out.stdout).ok()?;
        let (path, index) = out.split_once('\n')?;
        let mut data = egui::FontData::from_owned(std::fs::read(path.trim()).ok()?);
        data.index = index.trim().parse().unwrap_or(0);
        Some(data)
    };
    font().map(|d| vec![("cjk", d)]).unwrap_or_default()
}

/// Masaüstünün arayüz fontu: GNOME'un ayarı (ör. Adwaita Sans), yoksa fontconfig'in "sans-serif" seçimi
#[cfg(not(windows))]
pub(super) fn linux_ui_font() -> Option<Vec<u8>> {
    gnome_font_family().and_then(|f| font_file(&f)).or_else(|| font_file("sans-serif"))
}

/// `gsettings` çıktısı "'Adwaita Sans 11'" gibidir: tırnaklar ve sondaki boyut atılır
#[cfg(not(windows))]
pub(super) fn gnome_font_family() -> Option<String> {
    let out = crate::win::host_command("gsettings").args(["get", "org.gnome.desktop.interface", "font-name"]).output().ok()?;
    let s = String::from_utf8(out.stdout).ok()?;
    let s = s.trim().trim_matches('\'');
    let family = s.rsplit_once(' ').filter(|(_, size)| size.parse::<f32>().is_ok()).map_or(s, |(f, _)| f);
    (!family.is_empty()).then(|| family.to_string())
}

#[cfg(not(windows))]
pub(super) fn font_file(pattern: &str) -> Option<Vec<u8>> {
    let out = std::process::Command::new("fc-match").args(["-f", "%{file}", pattern]).output().ok()?;
    let path = String::from_utf8(out.stdout).ok()?;
    let path = path.trim();
    (path.ends_with(".ttf") || path.ends_with(".otf")).then(|| std::fs::read(path).ok()).flatten()
}

/// Explorer'dan ölçülen renkler (Windows 11, koyu/açık)
#[derive(Clone, Copy)]
pub(super) struct Pal {
    /// Sekme şeridi (başlık çubuğu)
    pub(super) strip: Color32,
    /// Etkin sekme + gezinme satırı
    pub(super) nav: Color32,
    /// Adres ve arama kutusu
    pub(super) field: Color32,
    pub(super) field_stroke: Stroke,
    /// Satırları ayıran yatay çizgiler
    pub(super) line: Color32,
    /// Komut çubuğu, gezinti bölmesi, içerik
    pub(super) content: Color32,
    pub(super) status: Color32,
    pub(super) hover: Color32,
    /// Gezinti bölmesinde seçili satır
    pub(super) nav_sel: Color32,
    /// İçerikte seçili öğe
    pub(super) sel: Color32,
    pub(super) sel_hover: Color32,
    pub(super) text: Color32,
    pub(super) weak: Color32,
    pub(super) disabled: Color32,
}

pub(super) fn pal(dark: bool) -> Pal {
    if let Some(c) = scheme::active().filter(|c| c.dark == dark) {
        let sel = if dark { 0.28 } else { 0.22 };
        return Pal {
            strip: c.crust,
            nav: c.mantle,
            field: c.surface,
            field_stroke: if dark { Stroke::NONE } else { Stroke::new(1.0_f32, c.border) },
            line: c.border,
            content: c.base,
            status: c.base,
            hover: scheme::mix(c.base, c.surface, 0.7),
            nav_sel: scheme::mix(c.surface, c.border, 0.5),
            sel: scheme::mix(c.base, c.accent, sel),
            sel_hover: scheme::mix(c.base, c.accent, sel + 0.08),
            text: c.text,
            weak: c.weak,
            disabled: c.disabled,
        };
    }
    if dark {
        Pal {
            strip: Color32::from_rgb(10, 10, 10),
            nav: Color32::from_rgb(31, 31, 31),
            field: Color32::from_rgb(44, 44, 44),
            field_stroke: Stroke::NONE,
            line: Color32::from_rgb(58, 58, 58),
            content: Color32::from_rgb(25, 25, 25),
            status: Color32::from_rgb(28, 28, 28),
            hover: Color32::from_rgb(45, 45, 45),
            nav_sel: Color32::from_rgb(51, 51, 51),
            sel: Color32::from_rgb(65, 65, 65),
            sel_hover: Color32::from_rgb(77, 77, 77),
            text: Color32::from_rgb(255, 255, 255),
            weak: Color32::from_rgb(200, 200, 200),
            disabled: Color32::from_rgb(109, 109, 109),
        }
    } else {
        Pal {
            strip: Color32::from_rgb(232, 232, 232),
            nav: Color32::from_rgb(249, 249, 249),
            field: Color32::from_rgb(255, 255, 255),
            field_stroke: Stroke::new(1.0_f32, Color32::from_rgb(229, 229, 229)),
            line: Color32::from_rgb(229, 229, 229),
            content: Color32::from_rgb(255, 255, 255),
            status: Color32::from_rgb(255, 255, 255),
            hover: Color32::from_rgb(240, 240, 240),
            nav_sel: Color32::from_rgb(234, 234, 234),
            sel: Color32::from_rgb(204, 232, 255),
            sel_hover: Color32::from_rgb(190, 225, 255),
            text: Color32::from_rgb(26, 26, 26),
            weak: Color32::from_rgb(96, 96, 96),
            disabled: Color32::from_rgb(160, 160, 160),
        }
    }
}

pub(super) fn pal_of(ui: &egui::Ui) -> Pal {
    pal(ui.visuals().dark_mode)
}

/// Dil ayarını uygular (0 = Windows diline göre, n = `i18n::LANGS` içindeki n-1. dil)
pub(super) fn apply_lang(lang: u8) {
    // SWIFT_EXPLORER_LANG=en|tr|de|… ayarı geçersiz kılar (test ve kısayol için)
    let forced = std::env::var("SWIFT_EXPLORER_LANG").ok().and_then(|c| crate::i18n::lang_index(&c));
    crate::i18n::set_lang(match (forced, lang) {
        (Some(i), _) => i,
        (None, 0) => crate::i18n::system_lang(),
        (None, n) => n as usize - 1,
    });
}

/// Şemanın vurgu rengi, yoksa Windows'unki
pub(super) fn theme_accent(theme: u8) -> Color32 {
    scheme::get(theme).map(|c| c.accent).or_else(shell::accent_color).unwrap_or(Color32::from_rgb(0, 120, 212))
}

pub(super) fn apply_theme(ctx: &egui::Context, accent: Color32, theme: u8) {
    scheme::set_active(theme);
    ctx.options_mut(|o| {
        o.theme_preference = match (scheme::get(theme), theme) {
            (Some(c), _) if c.dark => egui::ThemePreference::Dark,
            (Some(_), _) | (None, 1) => egui::ThemePreference::Light,
            (None, 2) => egui::ThemePreference::Dark,
            _ => egui::ThemePreference::System,
        }
    });
    for t in [egui::Theme::Dark, egui::Theme::Light] {
        let dark = t == egui::Theme::Dark;
        ctx.style_mut_of(t, |s| {
            s.interaction.selectable_labels = false;
            s.interaction.tooltip_delay = 0.45;
            // Menüler, açılır listeler ve klavyeyle kaydırma beklemeden tepki versin
            s.animation_time = 0.0;
            s.scroll_animation = egui::style::ScrollAnimation::none();
            s.spacing.item_spacing = egui::vec2(6.0, 4.0);
            s.spacing.button_padding = egui::vec2(8.0, 4.0);
            s.spacing.interact_size.y = 26.0;
            s.spacing.menu_margin = egui::Margin::same(6);
            for (style, size) in [
                (egui::TextStyle::Body, 14.0),
                (egui::TextStyle::Button, 14.0),
                (egui::TextStyle::Small, 12.0),
                (egui::TextStyle::Heading, 20.0),
                (egui::TextStyle::Monospace, 13.0),
            ] {
                if let Some(f) = s.text_styles.get_mut(&style) {
                    f.size = size;
                }
            }
            let v = &mut s.visuals;
            let c = Chrome::of(dark);
            v.panel_fill = c.panel;
            v.window_fill = c.popup;
            v.extreme_bg_color = c.extreme;
            v.faint_bg_color = c.faint;
            v.code_bg_color = c.window;
            v.override_text_color = None;
            v.hyperlink_color = accent;
            let p = pal(dark);
            v.selection.bg_fill = p.sel;
            v.selection.stroke = Stroke::new(1.0_f32, c.text);
            v.window_corner_radius = CornerRadius::same(8);
            v.menu_corner_radius = CornerRadius::same(8);
            v.window_stroke = Stroke::new(1.0_f32, c.popup_stroke);
            v.striped = false;
            let w = &mut v.widgets;
            for wv in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
                wv.corner_radius = CornerRadius::same(5);
            }
            // Gezinti bölmesinin sağındaki ayraç ve menü ayraçları
            w.noninteractive.bg_stroke = Stroke::new(1.0_f32, c.divider);
            w.inactive.weak_bg_fill = c.button;
            w.inactive.bg_fill = w.inactive.weak_bg_fill;
            w.inactive.bg_stroke = Stroke::new(1.0_f32, c.button_stroke);
            w.hovered.weak_bg_fill = p.hover;
            w.hovered.bg_fill = w.hovered.weak_bg_fill;
            w.hovered.bg_stroke = Stroke::NONE;
            w.active.weak_bg_fill = c.pressed;
            w.active.bg_fill = w.active.weak_bg_fill;
            w.active.bg_stroke = Stroke::NONE;
            w.inactive.fg_stroke.color = c.text;
            w.hovered.fg_stroke.color = c.text;
            w.active.fg_stroke.color = c.text;
            w.noninteractive.fg_stroke.color = c.label;
        });
    }
}

/// egui'nin kendi çizdiği yüzeyler: menüler, düğmeler, metin kutuları
pub(super) struct Chrome {
    pub(super) panel: Color32,
    pub(super) window: Color32,
    pub(super) popup: Color32,
    pub(super) popup_stroke: Color32,
    pub(super) extreme: Color32,
    pub(super) faint: Color32,
    pub(super) divider: Color32,
    pub(super) button: Color32,
    pub(super) button_stroke: Color32,
    pub(super) pressed: Color32,
    pub(super) text: Color32,
    pub(super) label: Color32,
}

impl Chrome {
    fn of(dark: bool) -> Chrome {
        if let Some(c) = scheme::active().filter(|c| c.dark == dark) {
            let field = if dark { c.surface } else { c.base };
            return Chrome {
                panel: c.mantle,
                window: c.base,
                popup: field,
                popup_stroke: c.border,
                extreme: field,
                faint: scheme::mix(c.base, c.mantle, 0.5),
                divider: scheme::mix(c.mantle, c.border, 0.6),
                button: if dark { c.surface } else { scheme::mix(c.base, c.surface, 0.3) },
                button_stroke: c.border,
                pressed: c.border,
                text: c.text,
                label: c.text,
            };
        }
        if dark {
            Chrome {
                panel: Color32::from_rgb(32, 32, 32),
                window: Color32::from_rgb(25, 25, 25),
                popup: Color32::from_rgb(44, 44, 44),
                popup_stroke: Color32::from_gray(60),
                extreme: Color32::from_rgb(44, 44, 44),
                faint: Color32::from_rgb(29, 29, 29),
                divider: Color32::from_gray(48),
                button: Color32::from_gray(45),
                button_stroke: Color32::from_gray(58),
                pressed: Color32::from_gray(66),
                text: Color32::from_rgb(240, 240, 240),
                label: Color32::from_gray(225),
            }
        } else {
            Chrome {
                panel: Color32::from_rgb(243, 243, 243),
                window: Color32::WHITE,
                popup: Color32::WHITE,
                popup_stroke: Color32::from_gray(215),
                extreme: Color32::WHITE,
                faint: Color32::from_rgb(250, 250, 250),
                divider: Color32::from_gray(229),
                button: Color32::from_gray(251),
                button_stroke: Color32::from_gray(222),
                pressed: Color32::from_gray(222),
                text: Color32::from_rgb(26, 26, 26),
                label: Color32::from_gray(35),
            }
        }
    }
}

impl App {
    pub(super) fn set_theme(&mut self, theme: u8) {
        self.theme = theme;
        self.accent = theme_accent(theme);
        apply_theme(&self.ctx, self.accent, theme);
    }
}
