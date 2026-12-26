//! Sağ tık menüleri

use super::*;

/// Sağ tık menülerinin ortak görünümü: 28 px satırlar, görünür ayraçlar
pub(super) fn menu_style(ui: &mut egui::Ui) {
    ui.set_min_width(260.0);
    // Varsayılan ayraç rengi menü zemininde neredeyse görünmüyor; menü kenarlığı rengi kullanılır
    let stroke = ui.visuals().window_stroke;
    ui.visuals_mut().widgets.noninteractive.bg_stroke = stroke;
    ui.spacing_mut().button_padding = egui::vec2(8.0, 5.0);
    // Simgeli uygulama öğelerinde metin, glifli satırlarla aynı yerden başlasın
    ui.spacing_mut().icon_spacing = 10.0;
}

/// 16 px simge sütunu ve ad. Simge yoksa sütun boş kalır, ad yine aynı yerden başlar.
pub(super) fn row_job(ui: &egui::Ui, glyph: &str, text: &str) -> egui::text::LayoutJob {
    use egui::text::TextFormat;
    let mut job = egui::text::LayoutJob::default();
    let color = ui.visuals().text_color();
    if !glyph.is_empty() {
        job.append(glyph, 0.0, TextFormat { font_id: fluent_font(16.0), color, valign: Align::Center, ..Default::default() });
    }
    let font = egui::TextStyle::Button.resolve(ui.style());
    job.append(text, if glyph.is_empty() { 26.0 } else { 10.0 }, TextFormat { font_id: font, color, valign: Align::Center, ..Default::default() });
    job
}

/// Menü satırı; `key` "Kes (Ctrl+X)" gibi kısayollu bir metinse kısayol sağa yazılır
pub(super) fn menu_item(ui: &mut egui::Ui, glyph: &str, key: &str) -> bool {
    let (name, keys) = crate::palette::split_shortcut(crate::i18n::t(key));
    ui.add(egui::Button::new(row_job(ui, glyph, name)).shortcut_text(keys)).clicked()
}

/// Tıklanırsa eylemi ekleyip menüyü kapatır
pub(super) fn menu_action(ui: &mut egui::Ui, actions: &mut Vec<Action>, glyph: &str, key: &str, action: Action) {
    if menu_item(ui, glyph, key) {
        actions.push(action);
        ui.close_menu();
    }
}

/// Menünün üstündeki simge satırı; tıklanan düğmenin sırası
pub(super) fn menu_strip(ui: &mut egui::Ui, buttons: &[(&str, &str)]) -> Option<usize> {
    let mut hit = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let w = buttons.len() as f32 * 44.0 - 4.0;
        ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
        for (i, (glyph, tip)) in buttons.iter().enumerate() {
            if flat_icon(ui, glyph, egui::vec2(40.0, 34.0), 16.0, true).on_hover_text(crate::i18n::t(tip)).clicked() {
                hit = Some(i);
            }
        }
    });
    hit
}

pub(super) fn shell_entry(ui: &mut egui::Ui, e: &shell::ShellEntry, actions: &mut Vec<Action>) {
    let image = e.icon.as_ref().map(|tex| egui::Image::new(tex).fit_to_exact_size(egui::vec2(16.0, 16.0)));
    if !e.children.is_empty() {
        let contents = |ui: &mut egui::Ui| {
            menu_style(ui);
            for c in &e.children {
                shell_entry(ui, c, actions);
            }
        };
        match image {
            Some(img) => ui.menu_image_text_button(img, &e.text, contents),
            None => ui.menu_button(row_job(ui, "", &e.text), contents),
        };
        return;
    }
    let b = match image {
        Some(img) => egui::Button::image_and_text(img, &e.text),
        None => egui::Button::new(row_job(ui, "", &e.text)),
    };
    if ui.add(b).clicked() {
        actions.push(Action::ShellInvoke(e.id));
        ui.close_menu();
    }
}

/// Menüde doğrudan görünen uygulama öğesi sayısı; fazlası "Diğer uygulamalar" altına girer
pub(super) const SHELL_INLINE: usize = 4;

/// Öğe sağ tık menüsü, Windows 11 düzeninde: üstte simge satırı, altında komutlar ve uygulamalar.
/// `shell`: seçili öğelerin Windows menüsünden okunan uygulama öğeleri, `hidden`: gizlenenler
#[allow(clippy::too_many_arguments)]
pub(super) fn item_menu(ui: &mut egui::Ui, path: &Path, is_dir: bool, in_search: bool, shell: shell::MenuItems, hidden: &[String], wanted: &mut bool, actions: &mut Vec<Action>) {
    *wanted = true;
    menu_style(ui);
    // Windows'un paylaş penceresi varsa simge satırına çıkar
    let share = match shell {
        shell::MenuItems::Ready(items) => items.iter().find(|e| e.key.eq_ignore_ascii_case("verb:Windows.ModernShare")),
        _ => None,
    };
    let mut strip = vec![(g::CUT, "Kes (Ctrl+X)", Action::Cut), (g::COPY, "Kopyala (Ctrl+C)", Action::Copy), (g::RENAME, "Yeniden adlandır (F2)", Action::Rename)];
    if let Some(s) = share {
        strip.push((g::SHARE, "Paylaş", Action::ShellInvoke(s.id)));
    }
    strip.push((g::DELETE, "Sil (Del)  ·  Kalıcı sil: Shift+Del", Action::Delete { permanent: false }));
    let buttons: Vec<(&str, &str)> = strip.iter().map(|(glyph, tip, _)| (*glyph, *tip)).collect();
    if let Some(i) = menu_strip(ui, &buttons) {
        actions.push(strip.swap_remove(i).2);
        ui.close_menu();
    }
    ui.separator();

    menu_action(ui, actions, g::OPEN, "Aç                              Enter", Action::OpenSelected);
    if is_dir {
        menu_action(ui, actions, g::NEW_TAB, "Yeni sekmede aç", Action::NewTab(path.to_path_buf()));
        menu_action(ui, actions, "", "Klasör şifresi…", Action::FolderPassword(path.to_path_buf()));
        menu_action(ui, actions, g::PASTE, "Buraya yapıştır", Action::PasteInto(path.to_path_buf()));
    } else {
        menu_action(ui, actions, g::OPEN_WITH, "Birlikte aç…", Action::OpenWith(path.to_path_buf()));
        if crate::archive::is_zip(path) {
            menu_action(ui, actions, g::PACKAGE, "Buraya çıkart", Action::Extract(path.to_path_buf()));
        }
    }
    if in_search {
        if let Some(parent) = path.parent() {
            menu_action(ui, actions, g::FOLDER_OPEN, "Dosya konumunu aç", Action::NewTab(parent.to_path_buf()));
        }
    }
    if !in_search {
        menu_action(ui, actions, g::PACKAGE, "Zip dosyasına sıkıştır", Action::Compress);
    }
    menu_action(ui, actions, g::LINK, "Yolu kopyala (Ctrl+Shift+C)", Action::CopyPath);
    if is_dir {
        menu_action(ui, actions, g::PIN, "Hızlı erişime sabitle", Action::AddBookmark(path.to_path_buf()));
        menu_action(ui, actions, g::TERMINAL, "Terminalde aç", Action::Terminal(path.to_path_buf()));
        menu_action(ui, actions, g::RULER, "Boyutu hesapla", Action::CalcSize);
    }
    let show_label = if cfg!(windows) { "Explorer'da göster" } else { "Dosya yöneticisinde göster" };
    menu_action(ui, actions, g::FOLDER_OPEN, show_label, Action::ShowInExplorer(path.to_path_buf()));
    menu_action(ui, actions, g::INFO, "Özellikler              Alt+Enter", Action::Properties(path.to_path_buf()));

    if let shell::MenuItems::Ready(items) = shell {
        let apps: Vec<&shell::ShellEntry> = items.iter().filter(|e| !hidden.contains(&e.key) && share.is_none_or(|s| !std::ptr::eq(s, *e))).collect();
        ui.separator();
        for e in apps.iter().take(SHELL_INLINE) {
            shell_entry(ui, e, actions);
        }
        let edit = |ui: &mut egui::Ui, actions: &mut Vec<Action>| {
            if menu_item(ui, g::SETTINGS, "Bu listeyi düzenle…") {
                actions.push(Action::EditShellMenu);
                ui.close_menu();
            }
        };
        if apps.len() > SHELL_INLINE {
            ui.menu_button(row_job(ui, g::MORE, crate::i18n::t("Diğer uygulamalar")), |ui| {
                menu_style(ui);
                for e in &apps[SHELL_INLINE..] {
                    shell_entry(ui, e, actions);
                }
                ui.separator();
                edit(ui, actions);
            });
        } else {
            edit(ui, actions);
        }
    }
    if NATIVE_MENU {
        ui.separator();
        if menu_item(ui, g::MORE, "Daha fazla seçenek göster  Shift+F10") {
            actions.push(Action::ShellMenu { extended: false });
            ui.close_menu();
        }
    }
}

/// "Bu bilgisayar" menüsü. `tree` kenar çubuğundaki satırın açık olup olmadığı,
/// sayfanın boş alanında None. Genişlet/Daralt seçilirse true döner.
pub(super) fn pc_menu(ui: &mut egui::Ui, tree: Option<bool>, actions: &mut Vec<Action>) -> bool {
    menu_style(ui);
    let pc = PathBuf::from(THIS_PC);
    let mut toggle = false;
    match tree {
        Some(open) => {
            let (glyph, key) = if open { (g::CHEVRON_DOWN, "Daralt") } else { (g::CHEVRON_RIGHT, "Genişlet") };
            if menu_item(ui, glyph, key) {
                toggle = true;
                ui.close_menu();
            }
            menu_action(ui, actions, g::OPEN, "Aç", Action::Navigate(pc.clone()));
            menu_action(ui, actions, g::NEW_TAB, "Yeni sekmede aç", Action::NewTab(pc.clone()));
        }
        None => menu_action(ui, actions, g::REFRESH, "Yenile (F5)", Action::Refresh),
    }
    if NATIVE_MENU {
        ui.separator();
        menu_action(ui, actions, g::SETTINGS, "Yönet", Action::System(SysTool::Manage));
        menu_action(ui, actions, g::LINK, "Ağ sürücüsüne bağlan…", Action::System(SysTool::MapDrive));
        menu_action(ui, actions, g::CANCEL, "Ağ sürücüsünün bağlantısını kes…", Action::System(SysTool::DisconnectDrive));
        ui.separator();
        menu_action(ui, actions, g::INFO, "Özellikler", Action::System(SysTool::About));
        ui.separator();
        menu_action(ui, actions, g::MORE, "Daha fazla seçenek göster", Action::NativeMenu { path: pc, extended: false });
    }
    toggle
}

pub(super) fn background_menu(ui: &mut egui::Ui, current: &Path, in_search: bool, can_undo: bool, view_level: usize, actions: &mut Vec<Action>) {
    menu_style(ui);
    ui.menu_button(row_job(ui, g::VIEW, crate::i18n::t("Görünüm")), |ui| {
        menu_style(ui);
        for (i, (_, n)) in VIEW_LEVELS.iter().enumerate() {
            if ui.radio(view_level == i, crate::i18n::t(n)).clicked() {
                actions.push(Action::SetView(i));
                ui.close_menu();
            }
        }
    });
    ui.menu_button(row_job(ui, g::SORT, crate::i18n::t("Sırala")), |ui| {
        menu_style(ui);
        for (k, n) in [(SortKey::Name, "Ad"), (SortKey::Modified, "Değiştirme tarihi"), (SortKey::Type, "Tür"), (SortKey::Size, "Boyut")] {
            if ui.add(egui::Button::new(row_job(ui, "", crate::i18n::t(n)))).clicked() {
                actions.push(Action::Sort(k));
                ui.close_menu();
            }
        }
    });
    menu_action(ui, actions, g::REFRESH, "Yenile (F5)", Action::Refresh);
    ui.separator();
    if !in_search {
        menu_action(ui, actions, g::PASTE, "Yapıştır (Ctrl+V)", Action::Paste);
        menu_action(ui, actions, "", "Klasör şifresi…", Action::FolderPassword(current.to_path_buf()));
        if can_undo {
            menu_action(ui, actions, g::UNDO, "Geri al                   Ctrl+Z", Action::Undo);
        }
        ui.menu_button(row_job(ui, g::NEW, crate::i18n::t("Yeni")), |ui| {
            menu_style(ui);
            menu_action(ui, actions, g::FOLDER, "Klasör          Ctrl+Shift+N", Action::NewFolder);
            menu_action(ui, actions, g::DOCUMENT, "Metin Belgesi", Action::NewFile);
        });
        ui.separator();
    }
    menu_action(ui, actions, g::SELECT_ALL, "Tümünü seç            Ctrl+A", Action::SelectAll);
    menu_action(ui, actions, g::TERMINAL, "Terminalde aç", Action::Terminal(current.to_path_buf()));
    menu_action(ui, actions, g::PIN, "Hızlı erişime sabitle   Ctrl+D", Action::AddBookmark(current.to_path_buf()));
    menu_action(ui, actions, g::INFO, "Özellikler", Action::Properties(current.to_path_buf()));
}
