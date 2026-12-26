//! Birden çok ekranın kullandığı küçük çizim yardımcıları

use super::*;

pub(crate) fn fluent_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(FLUENT.into()))
}

pub(super) fn fl(glyph: &str, size: f32) -> RichText {
    RichText::new(glyph).font(fluent_font(size))
}

/// Elle çizilen düğmeyi ekran okuyucuya tanıtır
pub(super) fn button_info(resp: &egui::Response, enabled: bool, name: &str) {
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, name));
}

/// Explorer tarzı düz ikon düğmesi: yalnızca üzerine gelince zemin. `name` ekranda görünmez,
/// ekran okuyucu okur; kısayollu bir metinse kısayol atılır.
pub(super) fn flat_icon(ui: &mut egui::Ui, glyph: &str, name: &str, size: Vec2, glyph_size: f32, enabled: bool) -> egui::Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    button_info(&resp, enabled, crate::palette::split_shortcut(name).0);
    let p = pal_of(ui);
    if enabled && (resp.hovered() || resp.is_pointer_button_down_on()) {
        let bg = if resp.is_pointer_button_down_on() { p.nav_sel } else { p.hover };
        ui.painter().rect_filled(rect, 4.0, bg);
    }
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, fluent_font(glyph_size), if enabled { p.text } else { p.disabled });
    resp
}

/// İkon glifi + metin (+ isteğe bağlı aşağı ok) tek satırda
pub(super) fn glyph_job(ui: &egui::Ui, glyph: &str, glyph_color: Option<Color32>, text: &str, chevron: bool) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let style = ui.style();
    let mut i = fl(glyph, 16.0);
    if let Some(c) = glyph_color {
        i = i.color(c);
    }
    i.append_to(&mut job, style, egui::FontSelection::Default, Align::Center);
    RichText::new(format!("  {text}")).append_to(&mut job, style, egui::FontSelection::Default, Align::Center);
    if chevron {
        RichText::new("  ").append_to(&mut job, style, egui::FontSelection::Default, Align::Center);
        fl(g::CHEVRON_DOWN, 8.0).append_to(&mut job, style, egui::FontSelection::Default, Align::Center);
    }
    job
}

/// Sistem ikonunu verilen dikdörtgene çizer (alan ayırmadan)
pub(super) fn draw_icon(painter: &egui::Painter, images: &mut ImageCache, path: &Path, is_dir: bool, ext: &str, rect: Rect) {
    let px = icon_px(painter.ctx(), rect.width());
    let key = icon_key(path, is_dir, ext, px, false);
    match images.get(&key, path, px, true) {
        Img::Ready(tex) => {
            painter.image(tex.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        Img::Failed => paint_fallback(painter, rect, is_dir),
        Img::Pending(since) => paint_waiting(painter, rect, is_dir, since),
    }
}

/// Explorer grup başlığı: "⌄ Dün". Tıklanınca açılır/kapanır.
pub(super) fn group_header(ui: &mut egui::Ui, rect: Rect, label: &str, open: bool, id: egui::Id) -> egui::Response {
    let resp = ui.interact(rect, id, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::CollapsingHeader, true, label));
    ui.ctx().accesskit_node_builder(resp.id, |node| node.set_expanded(open));
    let p = pal_of(ui);
    if resp.hovered() {
        ui.painter().rect_filled(rect.shrink2(egui::vec2(2.0, 2.0)), 4.0, p.hover);
    }
    let c = egui::pos2(rect.left() + 13.0, rect.center().y);
    ui.painter().text(c, Align2::CENTER_CENTER, if open { g::CHEVRON_DOWN } else { g::CHEVRON_RIGHT }, fluent_font(8.0), p.text);
    ui.painter().text(egui::pos2(rect.left() + 26.0, rect.center().y), Align2::LEFT_CENTER, label, egui::FontId::proportional(14.0), p.text);
    resp
}

pub(super) fn icon_rt(s: &str) -> RichText {
    RichText::new(s).family(egui::FontFamily::Name(ICONS.into()))
}

/// İkon + metin, ikonu ikon fontuyla
pub(super) fn icon_label(ui: &egui::Ui, icon: &str, color: Option<Color32>, text: &str) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let style = ui.style();
    let mut i = icon_rt(&format!("{icon}  "));
    if let Some(c) = color {
        i = i.color(c);
    }
    i.append_to(&mut job, style, egui::FontSelection::Default, Align::Center);
    RichText::new(text).append_to(&mut job, style, egui::FontSelection::Default, Align::Center);
    job
}

pub(super) fn per_path_icon(ext: &str) -> bool {
    matches!(ext, "exe" | "lnk" | "ico" | "url" | "cur" | "ani" | "msc" | "cpl" | "scr" | "appref-ms" | "website")
}

/// Küçük ikon için önbellek anahtarı + kaynak yol
pub(super) fn icon_key(path: &Path, is_dir: bool, ext: &str, px: i32, plain_dir: bool) -> String {
    if plain_dir {
        format!("i{px}:<klasör>")
    } else if is_dir || ext.is_empty() || per_path_icon(ext) {
        format!("i{px}:{}", path.display())
    } else {
        format!("i{px}:.{ext}")
    }
}

pub(super) fn icon_px(ctx: &egui::Context, logical: f32) -> i32 {
    px_bucket(logical * ctx.pixels_per_point())
}

/// İstenen fiziksel boyutu karşılayan en küçük standart ikon boyutu
pub(super) fn px_bucket(physical: f32) -> i32 {
    let want = physical.ceil() as i32;
    [16, 24, 32, 48, 64, 96, 128, 256, 512].into_iter().find(|&b| b >= want).unwrap_or(512)
}

/// Shell ikonu alınamazsa çizilen sade klasör/dosya simgesi
pub(super) fn paint_fallback(painter: &egui::Painter, rect: Rect, is_dir: bool) {
    let r = rect.shrink(rect.width() * 0.08);
    if is_dir {
        let tab = Rect::from_min_size(r.left_top() + egui::vec2(0.0, r.height() * 0.12), egui::vec2(r.width() * 0.42, r.height() * 0.2));
        painter.rect_filled(tab, 2.0, Color32::from_rgb(214, 160, 40));
        let body = Rect::from_min_max(r.left_top() + egui::vec2(0.0, r.height() * 0.24), r.right_bottom() - egui::vec2(0.0, r.height() * 0.08));
        painter.rect_filled(body, 2.5, Color32::from_rgb(240, 190, 70));
    } else {
        let page = Rect::from_center_size(r.center(), egui::vec2(r.width() * 0.72, r.height()));
        painter.rect(page, 2.0, Color32::from_gray(245), Stroke::new(1.0_f32, Color32::from_gray(150)), egui::StrokeKind::Inside);
        for k in 1..4 {
            let y = page.top() + page.height() * (0.25 + 0.18 * k as f32);
            painter.line_segment([egui::pos2(page.left() + page.width() * 0.2, y), egui::pos2(page.right() - page.width() * 0.2, y)], Stroke::new(1.0_f32, Color32::from_gray(170)));
        }
    }
}

/// Simge bu kadar sürede gelirse yer tutucu hiç görünmez, yoksa hızlı gelen simgeler yanıp söner
const PLACEHOLDER_DELAY: Duration = Duration::from_millis(80);

/// Görüntü yer tutucu gerektirecek kadar gecikti mi. Gecikmediyse süre dolunca yeniden çizdirir.
pub(super) fn waited_long(ctx: &egui::Context, since: Instant) -> bool {
    match PLACEHOLDER_DELAY.checked_sub(since.elapsed()) {
        Some(left) if !left.is_zero() => {
            ctx.request_repaint_after(left);
            false
        }
        _ => true,
    }
}

/// Simge beklenirken sade simgenin soluk hâli
pub(super) fn paint_waiting(painter: &egui::Painter, rect: Rect, is_dir: bool, since: Instant) {
    if waited_long(painter.ctx(), since) {
        let mut faint = painter.clone();
        faint.multiply_opacity(0.35);
        paint_fallback(&faint, rect, is_dir);
    }
}

/// Ekrana sistem ikonunu ya da (yüklenemezse) sade bir yedek simge çizer.
pub(super) fn paint_icon(ui: &mut egui::Ui, images: &mut ImageCache, path: &Path, is_dir: bool, ext: &str, plain_dir: bool, size: f32, fallback: &str) -> egui::Response {
    let px = icon_px(ui.ctx(), size);
    let key = icon_key(path, is_dir, ext, px, plain_dir);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    match images.get(&key, path, px, true) {
        Img::Ready(tex) => {
            ui.painter().image(tex.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        Img::Failed => {
            let _ = fallback;
            paint_fallback(ui.painter(), rect, is_dir);
        }
        Img::Pending(since) => paint_waiting(ui.painter(), rect, is_dir, since),
    }
    resp
}

pub(super) fn fit_rect(tex: Vec2, b: Rect) -> Rect {
    let s = (b.width() / tex.x.max(1.0)).min(b.height() / tex.y.max(1.0));
    Rect::from_center_size(b.center(), tex * s)
}

pub(super) fn display_name(e: &Entry, show_ext: bool) -> String {
    if show_ext || e.is_dir || e.ext.is_empty() {
        e.name.clone()
    } else {
        // `ext` küçük harflidir ve İ küçülünce uzar, uzunluğu addan düşülemez
        e.name[..e.name.rfind('.').unwrap_or(e.name.len())].to_string()
    }
}

pub(super) fn short(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        s.chars().take(max - 1).collect::<String>() + "…"
    } else {
        s.to_string()
    }
}

/// Farenin altındaki bırakma hedefini sürükleme etiketi için saklar. Üst üste hedeflerde
/// bırakılanı ilk sorulan alır, burada da ilk yazılan kalır.
pub(super) fn note_drop_target(resp: &egui::Response, target: &Path) {
    if resp.dnd_hover_payload::<DragPaths>().is_some() {
        resp.ctx.data_mut(|d| {
            d.get_temp_mut_or_insert_with(egui::Id::new(DROP_TARGET), || target.to_path_buf());
        });
    }
}

pub(super) const DROP_TARGET: &str = "drop_target";

/// Bir yanıtı sürükle-bırak hedefi yapar: üzerine gelince vurgular, bırakınca eylem üretir.
pub(super) fn drop_target(ui: &egui::Ui, resp: &egui::Response, target: &Path, accent: Color32, actions: &mut Vec<Action>) {
    note_drop_target(resp, target);
    if let Some(p) = resp.dnd_hover_payload::<DragPaths>() {
        if !p.0.iter().any(|s| s == target || target.starts_with(s)) {
            ui.painter().rect_stroke(resp.rect.expand(1.0), 4.0, Stroke::new(2.0_f32, accent), egui::StrokeKind::Inside);
        }
    }
    if let Some(p) = resp.dnd_release_payload::<DragPaths>() {
        let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl, i.modifiers.shift));
        actions.push(Action::DropPaths { paths: p.0.clone(), target: target.to_path_buf(), ctrl, shift });
    }
}

pub(super) fn path_label(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.to_string_lossy().trim_end_matches('\\').to_string())
}

pub(super) fn type_name_cached(map: &mut HashMap<String, String>, e: &Entry) -> String {
    if e.is_dir {
        return crate::i18n::t("Dosya klasörü").into();
    }
    if e.ext.is_empty() {
        return crate::i18n::t("Dosya").into();
    }
    map.entry(e.ext.clone())
        .or_insert_with(|| {
            let n = shell::type_name(&e.ext);
            if n.is_empty() { fsutil::kind_label(e) } else { n }
        })
        .clone()
}

pub(super) fn drop_target_p(painter: &egui::Painter, resp: &egui::Response, target: &Path, accent: Color32, actions: &mut Vec<Action>) -> bool {
    note_drop_target(resp, target);
    let mut hovering = false;
    if let Some(p) = resp.dnd_hover_payload::<DragPaths>() {
        if !p.0.iter().any(|s| s == target || target.starts_with(s)) {
            painter.rect(resp.rect, 4.0, accent.gamma_multiply(0.18), Stroke::new(1.5_f32, accent), egui::StrokeKind::Inside);
            hovering = true;
        }
    }
    if let Some(p) = resp.dnd_release_payload::<DragPaths>() {
        let (ctrl, shift) = resp.ctx.input(|i| (i.modifiers.ctrl, i.modifiers.shift));
        actions.push(Action::DropPaths { paths: p.0.clone(), target: target.to_path_buf(), ctrl, shift });
    }
    hovering
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_extension_may_have_turkish_capitals() {
        let shown = |name: &str| {
            let ext = Path::new(name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
            let e = Entry { name: name.into(), name_lower: name.to_lowercase(), path: name.into(), is_dir: false, size: 0, modified: None, created: None, hidden: false, ext, thumbnail: false, plain_dir: false };
            display_name(&e, false)
        };
        assert_eq!(shown("BELGE.GİF"), "BELGE");
        assert_eq!(shown("çö.GİF"), "çö");
        assert_eq!(shown("a.İİ"), "a");
        assert_eq!(shown("arşiv.tar.gz"), "arşiv.tar");
        assert_eq!(shown(".gitignore"), ".gitignore");
    }
}
