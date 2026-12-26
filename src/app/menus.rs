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

/// Menünün üstündeki simge satırı: glif, ipucu, etkin mi. Tıklanan düğmenin sırasını döner.
pub(super) fn menu_strip(ui: &mut egui::Ui, buttons: &[(&str, &str, bool)]) -> Option<usize> {
    let mut hit = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let w = buttons.len() as f32 * 44.0 - 4.0;
        ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
        for (i, (glyph, tip, enabled)) in buttons.iter().enumerate() {
            if flat_icon(ui, glyph, crate::i18n::t(tip), egui::vec2(40.0, 34.0), 16.0, *enabled).on_hover_text(crate::i18n::t(tip)).clicked() {
                hit = Some(i);
            }
        }
    });
    hit
}

/// `width` genişliğine sığmayan metnin sonunu "…" ile keser
fn fit_text(ui: &egui::Ui, text: &str, width: f32) -> String {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let fits = |s: &str| ui.fonts(|f| f.layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE).size().x) <= width;
    if fits(text) {
        return text.to_owned();
    }
    let mut cut = text.to_owned();
    while cut.pop().is_some() {
        let s = format!("{}…", cut.trim_end());
        if fits(&s) {
            return s;
        }
    }
    "…".into()
}

/// `width`: ada ayrılan en fazla genişlik
pub(super) fn shell_entry(ui: &mut egui::Ui, e: &shell::ShellEntry, width: f32, actions: &mut Vec<Action>) {
    let text = fit_text(ui, &e.text, width);
    let image = e.icon.as_ref().map(|tex| egui::Image::new(tex).fit_to_exact_size(egui::vec2(16.0, 16.0)));
    if !e.children.is_empty() {
        let contents = |ui: &mut egui::Ui| {
            menu_style(ui);
            for c in &e.children {
                shell_entry(ui, c, f32::INFINITY, actions);
            }
        };
        match image {
            Some(img) => ui.menu_image_text_button(img, text, contents),
            None => ui.menu_button(row_job(ui, "", &text), contents),
        };
        return;
    }
    let b = match image {
        Some(img) => egui::Button::image_and_text(img, text),
        None => egui::Button::new(row_job(ui, "", &text)),
    };
    if ui.add(b).clicked() {
        actions.push(Action::ShellInvoke(e.id));
        ui.close_menu();
    }
}

/// Menüde doğrudan görünen uygulama öğesi sayısı; fazlası "Diğer uygulamalar" altına girer
pub(super) const SHELL_INLINE: usize = 4;

/// Doğrudan gösterilecek uygulama sayısı. `space` yükleniyor satırından pencerenin altına kadar
/// kalan yükseklik. Menü bundan uzun olursa egui onu yukarı kaydırır ve imlecin altındaki komut
/// değişir. Son satır hep "Diğer uygulamalar" ya da "Bu listeyi düzenle…" içindir.
fn inline_count(apps: usize, space: f32, row: f32, gap: f32) -> usize {
    let rows = ((space + gap) / (row + gap)).max(0.0) as usize;
    apps.min(SHELL_INLINE).min(rows.saturating_sub(1))
}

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
    let mut strip = vec![(g::CUT, "Kes (Ctrl+X)", Some(Action::Cut)), (g::COPY, "Kopyala (Ctrl+C)", Some(Action::Copy)), (g::RENAME, "Yeniden adlandır (F2)", Some(Action::Rename))];
    if NATIVE_MENU {
        // Menü okunana kadar soluk durur; sonradan eklenseydi yanındaki simgeler kayardı
        strip.push((g::SHARE, "Paylaş", share.map(|s| Action::ShellInvoke(s.id))));
    }
    strip.push((g::DELETE, "Sil (Del)  ·  Kalıcı sil: Shift+Del", Some(Action::Delete { permanent: false })));
    let buttons: Vec<(&str, &str, bool)> = strip.iter().map(|(glyph, tip, action)| (*glyph, *tip, action.is_some())).collect();
    if let Some(i) = menu_strip(ui, &buttons) {
        actions.extend(strip.swap_remove(i).2);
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

    if NATIVE_MENU {
        ui.separator();
        if menu_item(ui, g::MORE, "Daha fazla seçenek göster  Shift+F10") {
            actions.push(Action::ShellMenu { extended: false });
            ui.close_menu();
        }
    }
    // Sonradan geldikleri için en altta dururlar, üstlerindeki komutlar yerinde kalır
    match shell {
        shell::MenuItems::Loading => {
            ui.separator();
            let text = row_job(ui, "", crate::i18n::t("Uygulamalar yükleniyor…"));
            let row = egui::vec2(0.0, app_row_height(ui));
            ui.add_enabled(false, egui::Button::new(text).min_size(row));
        }
        shell::MenuItems::Ready(items) => {
            ui.separator();
            let apps: Vec<&shell::ShellEntry> = items.iter().filter(|e| !hidden.contains(&e.key) && share.is_none_or(|s| !std::ptr::eq(s, *e))).collect();
            app_entries(ui, &apps, actions);
        }
        shell::MenuItems::Missing => {}
    }
}

/// Uygulama bölümünün en yüksek satırı, glifli olan
fn app_row_height(ui: &egui::Ui) -> f32 {
    let job = row_job(ui, g::MORE, crate::i18n::t("Diğer uygulamalar"));
    let text = ui.fonts(|f| f.layout_job(job)).size().y;
    (text + 2.0 * ui.spacing().button_padding.y).max(ui.spacing().interact_size.y)
}

fn app_entries(ui: &mut egui::Ui, apps: &[&shell::ShellEntry], actions: &mut Vec<Action>) {
    let bottom = ui.ctx().screen_rect().bottom() - egui::Frame::menu(ui.style()).total_margin().bottom;
    let inline = inline_count(apps.len(), bottom - ui.cursor().top(), app_row_height(ui), ui.spacing().item_spacing.y);
    // Kenar boşlukları, simge sütunu ve alt menü oku. Uzun ad menüyü genişletip sola kaydırmasın.
    let width = ui.available_width() - 72.0;
    for e in &apps[..inline] {
        shell_entry(ui, e, width, actions);
    }
    let edit = |ui: &mut egui::Ui, actions: &mut Vec<Action>| {
        if menu_item(ui, g::SETTINGS, "Bu listeyi düzenle…") {
            actions.push(Action::EditShellMenu);
            ui.close_menu();
        }
    };
    if apps.len() > inline {
        ui.menu_button(row_job(ui, g::MORE, crate::i18n::t("Diğer uygulamalar")), |ui| {
            menu_style(ui);
            for e in &apps[inline..] {
                shell_entry(ui, e, f32::INFINITY, actions);
            }
            ui.separator();
            edit(ui, actions);
        });
    } else {
        edit(ui, actions);
    }
}

/// Açık öğe menüsü. Satıra değil dosyaya bağlıdır: liste yenilenip satırlar kaysa da ilk açıldığı
/// dosyanın menüsü kalır.
pub(super) struct ItemMenu {
    tab: u64,
    path: PathBuf,
    is_dir: bool,
    /// Menüyü açan sağ tık, menü ilk kez çizilene dek
    click: Option<egui::Response>,
}

impl ItemMenu {
    pub(super) fn new(tab: u64, e: &Entry, click: &egui::Response) -> ItemMenu {
        ItemMenu { tab, path: e.path.clone(), is_dir: e.is_dir, click: Some(click.clone()) }
    }

    /// Menüyü çizer, kapandıysa false döner
    fn show(&mut self, ui: &egui::Ui, contents: impl FnOnce(&mut egui::Ui, &Path, bool)) -> bool {
        let id = egui::Id::new("item_menu");
        // Satırın sonraki karelerde çizilmesi gerekmez, menü ekranda yeri olmayan bir öğeye bağlanır
        let host = match self.click.take() {
            Some(mut row) => {
                row.id = id;
                row
            }
            // Tıklanabilir sayılmazsa egui onu odaklanabilir bir öğe olarak kaydeder
            None => {
                let mut host = ui.interact(Rect::NOTHING, id, Sense::hover());
                host.sense = Sense::click();
                host
            }
        };
        host.context_menu(|ui| contents(ui, &self.path, self.is_dir));
        host.context_menu_opened()
    }

    /// egui kendi açık menü kaydını bırakmazsa eski menünün üstüne gelen sağ tık yenisini açmaz
    fn close(mut self, ui: &egui::Ui) {
        self.show(ui, |ui, _, _| ui.close_menu());
    }
}

impl App {
    /// Etkin sekmede açılmış öğe menüsü; dosya listeden kalkınca kapanır
    pub(super) fn show_item_menu(&mut self, ui: &egui::Ui, actions: &mut Vec<Action>) {
        let Some(mut menu) = self.item_menu.take() else { return };
        let t = &self.tabs[self.active];
        if menu.tab != t.id {
            // Öbür bölmenin menüsünü o bölme çizer
            if self.split.is_some_and(|p| p.iter().any(|&i| self.tabs[i].id == menu.tab)) {
                self.item_menu = Some(menu);
            } else {
                menu.close(ui);
            }
            return;
        }
        let listed = !t.is_leaving() && t.view.iter().any(|&i| t.entries[i].path.as_os_str() == menu.path.as_os_str());
        let in_search = t.search.is_some();
        let (shell, hidden, wanted) = (&self.shell_menu, &self.hidden_shell, &mut self.shell_wanted);
        if !listed {
            menu.close(ui);
        } else if menu.show(ui, |ui, path, is_dir| item_menu(ui, path, is_dir, in_search, shell.items(path), hidden, wanted, actions)) {
            self.item_menu = Some(menu);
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn apps_fill_only_the_space_below_the_menu() {
        assert_eq!(inline_count(9, 1000.0, 28.0, 3.0), SHELL_INLINE);
        assert_eq!(inline_count(2, 1000.0, 28.0, 3.0), 2);
        assert_eq!(inline_count(9, 28.0, 28.0, 3.0), 0);
        assert_eq!(inline_count(9, 3.0 * 28.0 + 2.0 * 3.0, 28.0, 3.0), 2);
        assert_eq!(inline_count(9, -50.0, 28.0, 3.0), 0);
    }

    /// Menüyü `click` noktasında açar, uygulamalar okunmadan önceki ve sonraki karelerde
    /// yazıların yerlerini döner
    fn text_positions(click: Pos2) -> [Vec<(String, Pos2)>; 2] {
        let ctx = egui::Context::default();
        setup_fonts(&ctx);
        let app = |i: usize| shell::ShellEntry { key: format!("app{i}"), text: format!("App {i} {}", "long name ".repeat(12)), id: i as u32 + 1, icon: None, children: vec![] };
        let share = shell::ShellEntry { key: "verb:Windows.ModernShare".into(), text: "Share".into(), id: 50, icon: None, children: vec![] };
        let items: Vec<_> = (0..7).map(app).chain([share]).collect();
        let frame = |events: Vec<egui::Event>, ready: bool| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 800.0))), events, ..Default::default() };
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let resp = ui.allocate_rect(ui.max_rect(), Sense::click());
                    let shell = if ready { shell::MenuItems::Ready(&items) } else { shell::MenuItems::Loading };
                    resp.context_menu(|ui| item_menu(ui, Path::new("C:\\a.txt"), false, false, shell, &[], &mut false, &mut Vec::new()));
                });
            });
            fn collect(shape: &egui::Shape, out: &mut Vec<(String, Pos2)>) {
                match shape {
                    egui::Shape::Text(t) => out.push((t.galley.text().to_owned(), t.pos)),
                    egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
                    _ => {}
                }
            }
            let mut texts = Vec::new();
            out.shapes.iter().for_each(|s| collect(&s.shape, &mut texts));
            texts
        };
        let button = |pressed| egui::Event::PointerButton { pos: click, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        frame(vec![egui::Event::PointerMoved(click)], false);
        frame(vec![button(true)], false);
        frame(vec![button(false)], false);
        // İmleç "Diğer uygulamalar" üstünde kalırsa alt menü de açılır
        frame(vec![egui::Event::PointerMoved(egui::pos2(2.0, 798.0))], false);
        let before = frame(vec![], false);
        frame(vec![], true);
        frame(vec![], true);
        [before, frame(vec![], true)]
    }

    #[test]
    fn an_item_menu_follows_its_file_when_rows_move() {
        let ctx = egui::Context::default();
        let mut menu: Option<ItemMenu> = None;
        // Menünün gösterdiği dosyayı döner
        let mut frame = |files: &[&str], events: Vec<egui::Event>| {
            let mut shown = None;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 400.0))), events, ..Default::default() };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    for name in files {
                        let (_, resp) = ui.allocate_exact_size(egui::vec2(200.0, 20.0), Sense::click_and_drag());
                        if resp.secondary_clicked() {
                            menu = Some(ItemMenu { tab: 0, path: name.into(), is_dir: false, click: Some(resp) });
                        }
                    }
                    let Some(mut m) = menu.take() else { return };
                    if !files.iter().any(|f| Path::new(f) == m.path) {
                        m.close(ui);
                    } else if m.show(ui, |ui, path, _| {
                        ui.label("Aç");
                        shown = Some(path.display().to_string());
                    }) {
                        menu = Some(m);
                    }
                });
            });
            shown
        };
        let at = |y| egui::pos2(50.0, y);
        let button = |pos, button, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE };
        let right = |y| [true, false].map(|down| button(at(y), egui::PointerButton::Secondary, down));
        let open = |frame: &mut dyn FnMut(&[&str], Vec<egui::Event>) -> Option<String>, y| {
            frame(&["a", "b"], vec![egui::Event::PointerMoved(at(y))]);
            let [down, up] = right(y);
            frame(&["a", "b"], vec![down]);
            frame(&["a", "b"], vec![up])
        };
        assert_eq!(open(&mut frame, 15.0).as_deref(), Some("a"));
        assert_eq!(frame(&["0", "a", "b"], vec![]).as_deref(), Some("a"));
        // Dosya gidince kapanır, geri gelince kendiliğinden açılmaz
        assert_eq!(frame(&["0", "b"], vec![]), None);
        assert_eq!(frame(&["a", "b"], vec![]), None);
        // Kapanan menünün durduğu yere sağ tıklanınca yenisi açılır
        assert_eq!(open(&mut frame, 25.0).as_deref(), Some("a"));

        // Dışarı tıklayınca kapanır
        assert_eq!(open(&mut frame, 40.0).as_deref(), Some("b"));
        assert_eq!(frame(&["a", "b"], vec![]).as_deref(), Some("b"));
        let far = egui::pos2(390.0, 390.0);
        frame(&["a", "b"], vec![egui::Event::PointerMoved(far), button(far, egui::PointerButton::Primary, true)]);
        assert_eq!(frame(&["a", "b"], vec![button(far, egui::PointerButton::Primary, false)]), None);
    }

    #[test]
    fn commands_stay_put_when_the_apps_arrive() {
        for y in (20..800).step_by(76) {
            let [before, after] = text_positions(egui::pos2(100.0 + y as f32, y as f32));
            // Son yazı yükleniyor satırı
            let fixed = &before[..before.len() - 1];
            assert!(fixed.len() > 10, "{fixed:?}");
            assert_eq!(fixed, &after[..fixed.len()]);
            let inline = after.iter().filter(|(t, _)| t.starts_with("App ")).count();
            println!("{y}: {inline}");
            match y {
                20 => assert_eq!(inline, SHELL_INLINE),
                780 => assert_eq!(inline, 0),
                _ => {}
            }
        }
    }
}
