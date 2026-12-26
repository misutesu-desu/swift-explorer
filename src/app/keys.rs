//! Klavye kısayolları ve liste gezinmesi

use super::*;

pub(super) const HELP: &[(&str, &str)] = &[
    ("Enter / çift tık", "Aç"),
    ("Alt+Sol / Alt+Sağ", "Geri / İleri (farenin yan tuşları da)"),
    ("Alt+Yukarı / Backspace", "Üst klasör"),
    ("Ctrl+L / Alt+D / F4", "Adres çubuğu (Tab ile otomatik tamamla)"),
    ("Ctrl+E / Ctrl+F / F3", "Arama kutusu — yazdıkça filtreler, Enter alt klasörlerde arar ★"),
    ("Ctrl+C / Ctrl+X / Ctrl+V", "Kopyala / Kes / Yapıştır (Explorer ile karşılıklı)"),
    ("Ctrl+Z", "Geri al: yeniden adlandırma, taşıma, kopyalama, silme"),
    ("Ctrl+Y / Ctrl+Shift+Z", "Yinele: geri alınan işlemi yeniden yap"),
    ("F2", "Yeniden adlandır (yerinde)"),
    ("F2 (birden çok öğe seçiliyken)", "Toplu yeniden adlandır: bul ve değiştir, numara, tarih ★"),
    ("Del / Shift+Del", "Geri dönüşüm kutusuna / kalıcı sil"),
    ("Ctrl+Shift+N", "Yeni klasör"),
    ("Ctrl+A", "Tümünü seç"),
    ("Shift+ok / Ctrl+Boşluk", "Aralık seç / tek tek seç"),
    ("Boşluk", "Büyük önizleme: ok tuşlarıyla gezin, Boşluk ya da Esc ile kapatın ★"),
    ("Harf yazmak", "O harfle başlayan öğeye atla"),
    ("Alt+Enter", "Özellikler"),
    ("Alt+P", "Ayrıntılar / önizleme bölmesi"),
    ("Ctrl+Shift+1…6", "Çok büyük … ayrıntılar görünümü"),
    ("Ctrl+fare tekerleği", "Simge boyutunu değiştir"),
    ("Ctrl+T / Ctrl+W", "Yeni sekme / sekmeyi kapat"),
    ("Ctrl+Shift+T", "Kapatılan sekmeyi yeniden aç ★"),
    ("Ctrl+Tab / Ctrl+1…9", "Sekmeler arası geçiş"),
    ("Ctrl+N", "Yeni pencere"),
    ("Ctrl+Shift+P", "Komut paleti: bütün komutları adıyla ara ★"),
    ("Ctrl+Shift+S", "Çift bölme: iki klasör yan yana ★"),
    ("F6", "Çift bölmede öbür bölmeye geç ★"),
    ("Shift+sağ tık / Shift+F10", "Windows'un tam sağ tık menüsü"),
    ("Orta tık", "Klasörü yeni sekmede aç / sekmeyi kapat ★"),
    ("Sürükle-bırak", "Aynı sürücü: taşı, farklı sürücü: kopyala (Ctrl: kopyala, Shift: taşı)"),
    ("Ctrl+Shift+C", "Yolu kopyala"),
    ("Ctrl+D", "Hızlı erişime sabitle ★"),
    ("Ctrl+H", "Gizli öğeleri göster/gizle ★"),
    ("F5 / Ctrl+R", "Yenile"),
    ("F11", "Tam ekran"),
    ("Esc", "Aramayı kapat / filtreyi temizle / seçimi kaldır"),
];

/// Yazarak aramada harfler arasında bu kadar beklenince arama baştan başlar
const TYPE_PAUSE: Duration = Duration::from_millis(900);

pub(super) fn is_digit_key(k: Key) -> bool {
    matches!(k, Key::Num0 | Key::Num1 | Key::Num2 | Key::Num3 | Key::Num4 | Key::Num5 | Key::Num6 | Key::Num7 | Key::Num8 | Key::Num9)
}

/// Değiştirici tuşları birebir eşleyen kısayol. Rakamlar fiziksel tuşa göre eşlenir (Türkçe Q'da Shift+2 = ').
pub(super) fn shortcut(i: &mut egui::InputState, mods: Modifiers, key: Key) -> bool {
    let mut hit = false;
    i.events.retain(|ev| match ev {
        egui::Event::Key { key: k, physical_key, pressed: true, modifiers, .. }
            if (*k == key || (is_digit_key(key) && *physical_key == Some(key))) && modifiers.ctrl == mods.ctrl && modifiers.shift == mods.shift && modifiers.alt == mods.alt =>
        {
            hit = true;
            false
        }
        _ => true,
    });
    hit
}

impl App {
    pub(super) fn handle_keys(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let typing = ctx.wants_keyboard_input();
        let focused = ctx.input(|i| i.focused);
        let home = !self.tabs[self.active].lists_files();

        // Ctrl+V ve Shift+Insert: panoda metin yoksa egui olay üretmez, doğrudan klavyeyi soruyoruz.
        let v = focused && win::paste_down();
        if v && !self.paste_prev && !typing && matches!(self.dialog, Dialog::None) {
            actions.push(Action::Paste);
        }
        self.paste_prev = v;
        // Linux: Ctrl+V pano metniyle birlikte yapıştırma olayı olarak gelir
        #[cfg(not(windows))]
        if !typing && matches!(self.dialog, Dialog::None) {
            let pasted = ctx.input(|i| i.events.iter().find_map(|e| if let egui::Event::Paste(s) = e { Some(s.clone()) } else { None }));
            if let Some(text) = pasted {
                win::note_paste_text(&text);
                actions.push(Action::Paste);
            }
        }

        if !matches!(self.dialog, Dialog::None) {
            return;
        }

        // Ctrl+tekerlek: görünüm boyutu (Explorer gibi)
        let zoom = ctx.input(|i| i.zoom_delta());
        if zoom != 1.0 {
            self.zoom_acc += zoom.ln();
            if self.zoom_acc.abs() > 0.12 {
                let up = self.zoom_acc > 0.0;
                self.zoom_acc = 0.0;
                let view = self.look().view;
                let lvl = if up { (view + 1).min(VIEW_LEVELS.len() - 1) } else { view.saturating_sub(1) };
                actions.push(Action::SetView(lvl));
            }
        }

        // Yazarken bile çalışan kısayollar
        ctx.input_mut(|i| {
            if shortcut(i, Modifiers::CTRL, Key::T) {
                actions.push(Action::NewTab(PathBuf::new()));
            }
            if shortcut(i, Modifiers::CTRL | Modifiers::SHIFT, Key::T) {
                actions.push(Action::ReopenTab);
            }
            if shortcut(i, Modifiers::CTRL, Key::W) {
                actions.push(Action::CloseTab(self.active));
            }
            if shortcut(i, Modifiers::CTRL, Key::N) {
                actions.push(Action::NewWindow);
            }
            if shortcut(i, Modifiers::CTRL, Key::L) || shortcut(i, Modifiers::ALT, Key::D) || shortcut(i, Modifiers::NONE, Key::F4) {
                self.address_edit = Some(self.tabs[self.active].path.to_string_lossy().into_owned());
                self.address_focus = true;
            }
            if shortcut(i, Modifiers::CTRL, Key::F) || shortcut(i, Modifiers::CTRL, Key::E) || shortcut(i, Modifiers::NONE, Key::F3) {
                self.focus_search = true;
            }
            if shortcut(i, Modifiers::CTRL | Modifiers::SHIFT, Key::Tab) {
                self.active = (self.active + self.tabs.len() - 1) % self.tabs.len();
            } else if shortcut(i, Modifiers::CTRL, Key::Tab) {
                self.active = (self.active + 1) % self.tabs.len();
            }
            if shortcut(i, Modifiers::NONE, Key::F5) || shortcut(i, Modifiers::CTRL, Key::R) {
                actions.push(Action::Refresh);
            }
            if shortcut(i, Modifiers::NONE, Key::F1) {
                self.dialog = Dialog::Help;
            }
            if shortcut(i, Modifiers::CTRL | Modifiers::SHIFT, Key::P) {
                self.dialog = Dialog::Palette { query: String::new(), sel: 0 };
            }
            if shortcut(i, Modifiers::CTRL | Modifiers::SHIFT, Key::S) {
                actions.push(Action::ToggleSplit);
            }
            if let Some(p) = self.split {
                if shortcut(i, Modifiers::NONE, Key::F6) {
                    self.focus = 1 - self.focus;
                    self.active = p[self.focus];
                }
            }
            if shortcut(i, Modifiers::NONE, Key::F11) {
                let fs = i.viewport().fullscreen.unwrap_or(false);
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
            }
            if shortcut(i, Modifiers::ALT, Key::ArrowLeft) || i.pointer.button_pressed(egui::PointerButton::Extra1) {
                actions.push(Action::Back);
            }
            if shortcut(i, Modifiers::ALT, Key::ArrowRight) || i.pointer.button_pressed(egui::PointerButton::Extra2) {
                actions.push(Action::Forward);
            }
            if shortcut(i, Modifiers::ALT, Key::ArrowUp) {
                actions.push(Action::Up);
            }
            if shortcut(i, Modifiers::ALT, Key::P) || shortcut(i, Modifiers::CTRL, Key::P) {
                self.show_preview = !self.show_preview;
            }
            if shortcut(i, Modifiers::CTRL, Key::H) {
                self.show_hidden = !self.show_hidden;
                for t in &mut self.tabs {
                    t.view_dirty = true;
                }
            }
            // Ctrl+Shift+1..6: Explorer'daki görünüm kısayolları
            for (k, lvl) in [(Key::Num1, 4), (Key::Num2, 3), (Key::Num3, 2), (Key::Num4, 1), (Key::Num6, 0)] {
                if shortcut(i, Modifiers::CTRL | Modifiers::SHIFT, k) {
                    actions.push(Action::SetView(lvl));
                }
            }
            for (n, k) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9]
                .into_iter()
                .enumerate()
            {
                if shortcut(i, Modifiers::CTRL, k) && n < self.tabs.len() {
                    self.active = n;
                }
            }
        });

        // Son iş hangi sayfada olunursa olsun geri alınabilir; metin kutusunda bu tuşlar metnindir
        if !typing {
            ctx.input_mut(|i| {
                if shortcut(i, Modifiers::CTRL, Key::Z) {
                    actions.push(Action::Undo);
                }
                if shortcut(i, Modifiers::CTRL, Key::Y) || shortcut(i, Modifiers::CTRL | Modifiers::SHIFT, Key::Z) {
                    actions.push(Action::Redo);
                }
            });
        }

        if typing || home {
            return;
        }

        let searching = !self.type_buf.is_empty() && self.type_time.elapsed() <= TYPE_PAUSE;
        self.quick_look_keys(ctx, searching);

        let mut text_typed = String::new();
        ctx.input_mut(|i| {
            if shortcut(i, Modifiers::CTRL | Modifiers::SHIFT, Key::N) {
                actions.push(Action::NewFolder);
            }
            if shortcut(i, Modifiers::CTRL, Key::A) {
                actions.push(Action::SelectAll);
            }
            if shortcut(i, Modifiers::CTRL | Modifiers::SHIFT, Key::C) {
                actions.push(Action::CopyPath);
            }
            if shortcut(i, Modifiers::CTRL, Key::D) {
                let p = self.tabs[self.active].path.clone();
                actions.push(Action::AddBookmark(p));
            }
            if shortcut(i, Modifiers::SHIFT, Key::Delete) {
                actions.push(Action::Delete { permanent: true });
            }
            if shortcut(i, Modifiers::NONE, Key::Delete) {
                actions.push(Action::Delete { permanent: false });
            }
            if shortcut(i, Modifiers::NONE, Key::F2) {
                actions.push(Action::Rename);
            }
            if NATIVE_MENU && shortcut(i, Modifiers::SHIFT, Key::F10) {
                actions.push(Action::ShellMenu { extended: false });
            }
            if shortcut(i, Modifiers::NONE, Key::Backspace) {
                actions.push(Action::Up);
            }
            if shortcut(i, Modifiers::ALT, Key::Enter) {
                if let Some(e) = self.tabs[self.active].selected_entries().first() {
                    actions.push(Action::Properties(e.path.clone()));
                }
            }
            if shortcut(i, Modifiers::NONE, Key::Enter) {
                actions.push(Action::OpenSelected);
            }
            if shortcut(i, Modifiers::NONE, Key::Escape) {
                let t = &mut self.tabs[self.active];
                if t.search.is_some() {
                    actions.push(Action::ExitSearch);
                } else if !t.filter.is_empty() {
                    t.filter.clear();
                    t.view_dirty = true;
                } else {
                    t.selection.clear();
                }
            }
            for ev in &i.events {
                match ev {
                    egui::Event::Copy => actions.push(Action::Copy),
                    // egui-winit, Windows'ta Shift+Del'i eski Kes kısayolu sayıp tuş yerine bu olayı gönderir
                    egui::Event::Cut if cfg!(windows) && i.modifiers.shift && !i.modifiers.ctrl => actions.push(Action::Delete { permanent: true }),
                    egui::Event::Cut => actions.push(Action::Cut),
                    egui::Event::Text(t) if !i.modifiers.ctrl && !i.modifiers.alt => text_typed.push_str(t),
                    _ => {}
                }
            }
        });

        // Ok tuşları: ayrıntılarda satır, simgelerde ızgara
        let grid = self.shown_look().view > 0;
        let sideways = grid || self.quick_look;
        let cols = if grid { self.grid_cols.max(1) as isize } else { 1 };
        let (n, shift, ctrl, step) = ctx.input(|i| {
            let mut step: Option<isize> = None;
            let page = if grid { cols * 4 } else { 20 };
            if i.key_pressed(Key::ArrowDown) {
                step = Some(cols);
            } else if i.key_pressed(Key::ArrowUp) {
                step = Some(-cols);
            } else if sideways && i.key_pressed(Key::ArrowRight) {
                step = Some(1);
            } else if sideways && i.key_pressed(Key::ArrowLeft) {
                step = Some(-1);
            } else if i.key_pressed(Key::PageDown) {
                step = Some(page);
            } else if i.key_pressed(Key::PageUp) {
                step = Some(-page);
            } else if i.key_pressed(Key::Home) {
                step = Some(isize::MIN / 2);
            } else if i.key_pressed(Key::End) {
                step = Some(isize::MAX / 2);
            }
            (self.tabs[self.active].view.len(), i.modifiers.shift, i.modifiers.ctrl, step)
        });
        if let (Some(step), true) = (step, n > 0) {
            self.type_buf.clear();
            let t = self.tab();
            let cur = t.cursor_row().map(|r| r as isize).unwrap_or(-1);
            let row = if cur < 0 && step > 0 && step < 100_000 { 0 } else { cur.saturating_add(step).clamp(0, n as isize - 1) as usize };
            let idx = t.view[row];
            if shift {
                t.select_range_to(row);
            } else if ctrl {
                t.cursor = Some(idx);
            } else {
                t.select_only(idx);
            }
            t.scroll_to_cursor = true;
        }
        if ctrl {
            ctx.input(|i| {
                if i.key_pressed(Key::Space) {
                    let t = &mut self.tabs[self.active];
                    if let Some(c) = t.cursor {
                        if !t.selection.remove(&c) {
                            t.selection.insert(c);
                        }
                    }
                }
            });
        }

        // Yazarak atla: ada göre ilk eşleşmeye git (aynı harfe tekrar basınca sıradakine)
        let text_typed: String = text_typed.chars().filter(|c| !c.is_control()).collect();
        if !text_typed.is_empty() && (text_typed != " " || searching) {
            if !searching {
                self.type_buf.clear();
            }
            self.type_time = Instant::now();
            self.type_buf.push_str(&text_typed.to_lowercase());
            let buf = self.type_buf.clone();
            let t = self.tab();
            let start = t.cursor_row().unwrap_or(0);
            let n = t.view.len();
            let first = buf.chars().next().unwrap();
            let single_repeat = buf.chars().all(|c| c == first);
            let (needle, from) = if single_repeat { (first.to_string(), start + 1) } else { (buf, start) };
            if let Some(row) = (0..n).map(|k| (from + k) % n).find(|&r| t.entries[t.view[r]].name_lower.starts_with(&needle)) {
                let idx = t.view[row];
                t.select_only(idx);
                t.scroll_to_cursor = true;
            }
        }
    }
}
