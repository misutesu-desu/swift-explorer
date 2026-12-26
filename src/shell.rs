//! Windows Shell entegrasyonu: sistem ikonları/küçük resimler, tür adları,
//! yerel sağ tık menüsü, uygulamadan dışarı sürükle-bırak ve vurgu rengi.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{implement, Interface, HRESULT, HSTRING, PCSTR, PCWSTR, PSTR, PWSTR};
use windows::Win32::Foundation::{
    BOOL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT,
    SIZE, S_OK, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DwmGetColorizationColor, DwmSetWindowAttribute, DWMWA_CLOAK};
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, IDataObject, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Ole::{DoDragDrop, OleInitialize, OleUninitialize, IDropSource, IDropSource_Impl, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_DataObject, BHID_SFUIObject, DefSubclassProc, IContextMenu, IContextMenu2, IContextMenu3, IShellItemArray,
    IShellItemImageFactory, SHCreateItemFromParsingName, SHCreateShellItemArrayFromIDLists, SHGetFileInfoW,
    SHParseDisplayName, RemoveWindowSubclass, SetWindowSubclass, CMF_CANRENAME, CMF_EXTENDEDVERBS, CMF_NORMAL,
    CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX, GCS_VERBW, SHFILEINFOW, SHGFI_TYPENAME,
    SHGFI_USEFILEATTRIBUTES, SIIGBF, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuItemInfoW, HMENU, MENUITEMINFOW, MFS_DISABLED, MFT_SEPARATOR,
    MIIM_BITMAP, MIIM_FTYPE, MIIM_ID, MIIM_STATE, MIIM_STRING, MIIM_SUBMENU, GetAncestor, GetCursorPos, GetWindowRect, IsZoomed, WindowFromPoint, GA_ROOT, TrackPopupMenuEx, HTBOTTOM, HTBOTTOMLEFT,
    HTBOTTOMRIGHT, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, SW_SHOWNORMAL, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_NCHITTEST, WM_DRAWITEM, WM_INITMENUPOPUP, WM_MEASUREITEM, WM_MENUCHAR, WM_MENUSELECT,
    CallNextHookEx, SetWindowsHookExW, UnhookWindowsHookEx, CBT_CREATEWNDW, HCBT_CREATEWND, HHOOK, WH_CBT, WS_CHILD,
    WM_CREATE, WM_SHOWWINDOW, AllowSetForegroundWindow, DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW, TranslateMessage, ASFW_ANY,
    MSG, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT,
};
use windows::Win32::System::Threading::{GetCurrentThreadId, INFINITE};

pub use crate::images::{ImageCache, Img};

fn hs(p: &Path) -> HSTRING {
    HSTRING::from(p.as_os_str())
}

// ---------------------------------------------------------------- görüntüler

/// Shell'den ikon ya da küçük resim alır (Explorer'ın kendi önbelleğini kullanır).
pub fn shell_image(path: &Path, size: i32, icon_only: bool) -> Option<egui::ColorImage> {
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&hs(path), None).ok()?;
        let mut flags: SIIGBF = SIIGBF_BIGGERSIZEOK;
        if icon_only {
            flags |= SIIGBF_ICONONLY;
        }
        let hbm = factory.GetImage(SIZE { cx: size, cy: size }, flags).ok()?;
        let img = hbitmap_to_image(hbm);
        let _ = DeleteObject(hbm);
        img
    }
}

unsafe fn hbitmap_to_image(hbm: HBITMAP) -> Option<egui::ColorImage> {
    let (buf, w, h) = hbitmap_bgra(hbm)?;
    Some(bgra_to_image(buf, w, h))
}

/// HBITMAP'in ham 32 bit BGRA pikselleri (yukarıdan aşağı)
unsafe fn hbitmap_bgra(hbm: HBITMAP) -> Option<(Vec<u8>, usize, usize)> {
    let mut bm = BITMAP::default();
    if GetObjectW(hbm, std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut c_void)) == 0 {
        return None;
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    if w <= 0 || h <= 0 {
        return None;
    }
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // yukarıdan aşağı
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let dc = GetDC(HWND::default());
    let lines = GetDIBits(dc, hbm, 0, h as u32, Some(buf.as_mut_ptr() as *mut c_void), &mut bi, DIB_RGB_COLORS);
    ReleaseDC(HWND::default(), dc);
    if lines == 0 {
        return None;
    }
    Some((buf, w as usize, h as usize))
}

fn bgra_to_image(mut buf: Vec<u8>, w: usize, h: usize) -> egui::ColorImage {
    // JPEG küçük resimlerinde alfa kanalı boş gelir
    let no_alpha = buf.chunks_exact(4).all(|p| p[3] == 0);
    // Shell ikonları çoğu zaman ön-çarpılmamış alfa ile gelir; öyleyse ön-çarpılmış
    // gibi çizmek yarı saydam kenarlarda beyaz hale bırakır. Rengi alfadan büyük
    // bir piksel varsa veri ön-çarpılmamıştır.
    let straight = !no_alpha && buf.chunks_exact(4).any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]);
    for p in buf.chunks_exact_mut(4) {
        p.swap(0, 2); // BGRA → RGBA
        if no_alpha {
            p[3] = 255;
        } else if straight {
            // Windows gibi gamma uzayında çarp. egui 0.31'in from_rgba_unmultiplied'ı
            // lineer uzayda çarpar; yarı saydam kenarlar yine fazla parlak çıkar.
            let a = p[3] as u32;
            for c in &mut p[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
    }
    egui::ColorImage::from_rgba_premultiplied([w, h], &buf)
}

pub fn type_name(ext: &str) -> String {
    unsafe {
        let mut info = SHFILEINFOW::default();
        let name = HSTRING::from(format!("x.{ext}"));
        SHGetFileInfoW(
            &name,
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES,
        );
        // 32 bit Windows'ta yapı "packed"; alana referans almak yerine değeri kopyalarız
        let type_name = info.szTypeName;
        let len = type_name.iter().position(|&c| c == 0).unwrap_or(0);
        String::from_utf16_lossy(&type_name[..len])
    }
}

/// Görüntü iş parçacığı başlarken bir kez çağrılır (Shell, COM ister).
pub fn init_worker_thread() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

// ---------------------------------------------------------------- PIDL yardımcıları

struct Pidls(Vec<*mut ITEMIDLIST>);

impl Drop for Pidls {
    fn drop(&mut self) {
        for p in &self.0 {
            unsafe { CoTaskMemFree(Some(*p as *const c_void)) };
        }
    }
}

fn item_array(paths: &[PathBuf]) -> Option<(IShellItemArray, Pidls)> {
    unsafe {
        let mut pidls = Pidls(Vec::new());
        for p in paths {
            let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            if SHParseDisplayName(&hs(p), None, &mut pidl, 0, None).is_ok() && !pidl.is_null() {
                pidls.0.push(pidl);
            }
        }
        if pidls.0.is_empty() {
            return None;
        }
        let consts: Vec<*const ITEMIDLIST> = pidls.0.iter().map(|p| *p as *const _).collect();
        let arr = SHCreateShellItemArrayFromIDLists(&consts).ok()?;
        Some((arr, pidls))
    }
}

// ---------------------------------------------------------------- yerel sağ tık menüsü

thread_local! {
    static ACTIVE_MENU: RefCell<Option<IContextMenu>> = const { RefCell::new(None) };
}

static STARTUP_HOOK: AtomicIsize = AtomicIsize::new(0);
static STARTUP_HWND: AtomicIsize = AtomicIsize::new(0);
const STARTUP_SUBCLASS: usize = 0x5345;

/// Ana pencereyi daha gösterilmeden gizler. winit pencereyi GL yüzeyi hazır olmadan
/// (~250 ms önce) görünür yapabiliyor; o sürede boş/beyaz yüzey ekrana yansır.
/// Oluşturulan pencere alt sınıflanır ve gösterilmeden hemen önce DWM ile gizlenir.
pub fn begin_startup_cloak() {
    unsafe {
        if let Ok(h) = SetWindowsHookExW(WH_CBT, Some(cbt_proc), None, GetCurrentThreadId()) {
            STARTUP_HOOK.store(h.0 as isize, Ordering::Relaxed);
        }
    }
}

/// Açılış gizlemesini kaldırır; pencere bundan sonra normal davranır.
pub fn end_startup_cloak() {
    unhook_startup();
    let hwnd = STARTUP_HWND.swap(0, Ordering::Relaxed);
    if hwnd != 0 {
        unsafe {
            let _ = RemoveWindowSubclass(HWND(hwnd as *mut c_void), Some(startup_subclass), STARTUP_SUBCLASS);
        }
    }
}

fn unhook_startup() {
    let h = STARTUP_HOOK.swap(0, Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = UnhookWindowsHookEx(HHOOK(h as *mut c_void));
        }
    }
}

unsafe extern "system" fn cbt_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HCBT_CREATEWND as i32 && STARTUP_HWND.load(Ordering::Relaxed) == 0 {
        let cs = &*(*(lp.0 as *const CBT_CREATEWNDW)).lpcs;
        let top_level = cs.hwndParent.is_invalid() && (cs.style & WS_CHILD.0 as i32) == 0;
        if top_level && !cs.lpszName.is_null() && cs.lpszName.to_string().is_ok_and(|t| t == crate::APP_NAME) {
            let hwnd = HWND(wp.0 as *mut c_void);
            if SetWindowSubclass(hwnd, Some(startup_subclass), STARTUP_SUBCLASS, 0).as_bool() {
                STARTUP_HWND.store(wp.0 as isize, Ordering::Relaxed);
            }
        }
    }
    let r = CallNextHookEx(None, code, wp, lp);
    if STARTUP_HWND.load(Ordering::Relaxed) != 0 {
        unhook_startup(); // ana pencere bulundu, kancaya artık gerek yok
    }
    r
}

unsafe extern "system" fn startup_subclass(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    match msg {
        WM_CREATE => {
            let r = DefSubclassProc(hwnd, msg, wp, lp);
            set_cloak(hwnd.0 as isize, true);
            r
        }
        WM_SHOWWINDOW if wp.0 != 0 => {
            set_cloak(hwnd.0 as isize, true);
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        _ => DefSubclassProc(hwnd, msg, wp, lp),
    }
}

/// Sistem ölçeği (ör. %150 → 1.5). Süreci, winit'in de yaptığı gibi monitör başına
/// DPI farkında yapar; aksi halde Windows her zaman 96 DPI bildirir.
pub fn system_scale() -> f32 {
    use windows::Win32::UI::HiDpi::{GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        GetDpiForSystem().max(96) as f32 / 96.0
    }
}

/// Pencereyi DWM düzeyinde gizler/gösterir. Gizliyken çizim sürer ama ekrana
/// hiçbir şey (ilk karedeki beyaz yüzey dahil) yansımaz.
pub fn set_cloak(hwnd: isize, cloak: bool) {
    unsafe {
        let v = BOOL::from(cloak);
        let _ = DwmSetWindowAttribute(HWND(hwnd as *mut c_void), DWMWA_CLOAK, &v as *const BOOL as *const c_void, std::mem::size_of::<BOOL>() as u32);
    }
}

/// Ana pencereyi alt sınıflar: "Gönder", "Birlikte aç" gibi alt menüler
/// IContextMenu2/3'e iletilen mesajlarla doldurulur.
pub fn install_subclass(hwnd: isize) {
    unsafe {
        let _ = SetWindowSubclass(HWND(hwnd as *mut c_void), Some(subclass_proc), 0x4847, 0);
    }
}

unsafe extern "system" fn subclass_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    if msg == WM_NCHITTEST {
        let hit = DefSubclassProc(hwnd, msg, wp, lp);
        if hit.0 == HTCLIENT as isize {
            if let Some(edge) = resize_edge(hwnd, lp) {
                return LRESULT(edge as isize);
            }
        }
        return hit;
    }
    if matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR | WM_MENUSELECT) {
        let handled = ACTIVE_MENU.with(|m| {
            let m = m.borrow();
            let cm = m.as_ref()?;
            if let Ok(cm3) = cm.cast::<IContextMenu3>() {
                let mut res = LRESULT(0);
                if cm3.HandleMenuMsg2(msg, wp, lp, Some(&mut res)).is_ok() {
                    return Some(res);
                }
            } else if let Ok(cm2) = cm.cast::<IContextMenu2>() {
                if cm2.HandleMenuMsg(msg, wp, lp).is_ok() {
                    return Some(LRESULT(0));
                }
            }
            None
        });
        if let Some(r) = handled {
            return r;
        }
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

/// Kenarlıksız pencerede kenarlardan boyutlandırma: imleç kenara yakınsa ilgili HT kodu.
unsafe fn resize_edge(hwnd: HWND, lp: LPARAM) -> Option<u32> {
    if IsZoomed(hwnd).as_bool() {
        return None;
    }
    let mut r = RECT::default();
    GetWindowRect(hwnd, &mut r).ok()?;
    let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
    let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96) as i32;
    let b = 6 * dpi / 96;
    let (l, rt, t, bt) = (x < r.left + b, x >= r.right - b, y < r.top + b, y >= r.bottom - b);
    Some(match (l, rt, t, bt) {
        (true, _, true, _) => HTTOPLEFT,
        (_, true, true, _) => HTTOPRIGHT,
        (true, _, _, true) => HTBOTTOMLEFT,
        (_, true, _, true) => HTBOTTOMRIGHT,
        (true, ..) => HTLEFT,
        (_, true, ..) => HTRIGHT,
        (_, _, true, _) => HTTOP,
        (.., true) => HTBOTTOM,
        _ => return None,
    })
}

pub enum MenuResult {
    None,
    Rename,
    Invoked,
}

/// Explorer'ın gerçek sağ tık menüsünü imleç konumunda gösterir.
pub fn context_menu(hwnd: isize, paths: &[PathBuf], extended: bool) -> MenuResult {
    unsafe {
        let Some((arr, _pidls)) = item_array(paths) else { return MenuResult::None };
        let Ok(cm) = arr.BindToHandler::<_, IContextMenu>(None, &BHID_SFUIObject) else { return MenuResult::None };
        let Ok(menu) = CreatePopupMenu() else { return MenuResult::None };
        let mut flags = CMF_NORMAL | CMF_CANRENAME;
        if extended {
            flags |= CMF_EXTENDEDVERBS;
        }
        if cm.QueryContextMenu(menu, 0, 1, 0x7FFF, flags).is_err() {
            let _ = DestroyMenu(menu);
            return MenuResult::None;
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let hwnd = HWND(hwnd as *mut c_void);
        ACTIVE_MENU.with(|m| *m.borrow_mut() = Some(cm.clone()));
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, pt.x, pt.y, hwnd, None);
        ACTIVE_MENU.with(|m| *m.borrow_mut() = None);
        let _ = DestroyMenu(menu);
        if cmd.0 <= 0 {
            return MenuResult::None;
        }
        let id = (cmd.0 - 1) as usize;
        let mut verb = [0u16; 64];
        if cm.GetCommandString(id, GCS_VERBW, None, PSTR(verb.as_mut_ptr() as *mut u8), verb.len() as u32).is_ok() {
            let len = verb.iter().position(|&c| c == 0).unwrap_or(0);
            if String::from_utf16_lossy(&verb[..len]).eq_ignore_ascii_case("rename") {
                return MenuResult::Rename;
            }
        }
        let info = CMINVOKECOMMANDINFOEX {
            cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: 0x4000 | 0x2000_0000, // CMIC_MASK_UNICODE | CMIC_MASK_PTINVOKE
            hwnd,
            lpVerb: PCSTR(id as *const u8),
            lpVerbW: PCWSTR(id as *const u16),
            nShow: SW_SHOWNORMAL.0,
            ptInvoke: pt,
            ..Default::default()
        };
        let _ = cm.InvokeCommand(&info as *const _ as *const CMINVOKECOMMANDINFO);
        MenuResult::Invoked
    }
}

// ---------------------------------------------------------------- uygulama menü öğeleri

/// Windows sağ tık menüsünden okunan bir öğe; `children` doluysa alt menüdür
pub struct ShellEntry {
    /// Gizleme ayarında kullanılan kimlik: komutun fiili, yoksa adı
    pub key: String,
    pub text: String,
    pub id: u32,
    pub icon: Option<egui::TextureHandle>,
    pub children: Vec<ShellEntry>,
}

/// Okunmuş menü. Öğe çalıştırılana kadar Windows'un menü nesnesi canlı tutulur.
/// Yalnızca menü iş parçacığında yaşar.
struct OpenMenu {
    cm: IContextMenu,
    menu: HMENU,
    _arr: IShellItemArray,
    _pidls: Pidls,
}

impl Drop for OpenMenu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.menu);
        }
    }
}

/// Uygulamada zaten karşılığı olan komutlar listelenmez
const BUILT_IN_VERBS: &[&str] = &["open", "explore", "opennewwindow", "cut", "copy", "paste", "delete", "rename", "properties", "copyaspath", "pintohome"];

/// Menü metnindeki "&" kısayol işaretlerini ve sekmeden sonraki kısayolu atar
fn menu_text(raw: &str) -> String {
    let raw = raw.split('\t').next().unwrap_or("");
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                out.push('&');
                chars.next();
            }
        } else {
            out.push(c);
        }
    }
    out.trim().to_string()
}

impl OpenMenu {
    /// Seçili öğelerin Windows menüsünü okur; göstermez. `stale` true dönerse sonuç artık
    /// istenmiyordur ve alt menülerle ikonlar boşuna okunmaz.
    fn query(paths: &[PathBuf], ctx: &egui::Context, stale: &dyn Fn() -> bool) -> Option<(OpenMenu, Vec<ShellEntry>)> {
        unsafe {
            let (arr, pidls) = item_array(paths)?;
            let cm: IContextMenu = arr.BindToHandler(None, &BHID_SFUIObject).ok()?;
            let menu = CreatePopupMenu().ok()?;
            let open = OpenMenu { cm, menu, _arr: arr, _pidls: pidls };
            open.cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL).ok()?;
            if stale() {
                return None;
            }
            let items = open.read(menu, ctx, 0);
            Some((open, items))
        }
    }

    unsafe fn read(&self, menu: HMENU, ctx: &egui::Context, depth: u32) -> Vec<ShellEntry> {
        let mut out = Vec::new();
        let n = GetMenuItemCount(menu);
        for i in 0..n.max(0) as u32 {
            let mut info = MENUITEMINFOW {
                cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_ID | MIIM_SUBMENU | MIIM_FTYPE | MIIM_STATE | MIIM_STRING | MIIM_BITMAP,
                ..Default::default()
            };
            if GetMenuItemInfoW(menu, i, true, &mut info).is_err() || info.fType.contains(MFT_SEPARATOR) || info.fState.contains(MFS_DISABLED) {
                continue;
            }
            let mut buf = vec![0u16; info.cch as usize + 1];
            info.dwTypeData = PWSTR(buf.as_mut_ptr());
            info.cch += 1;
            if GetMenuItemInfoW(menu, i, true, &mut info).is_err() {
                continue;
            }
            let text = menu_text(&String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]));
            if text.is_empty() {
                continue;
            }
            let verb = if info.hSubMenu.is_invalid() { self.verb(info.wID) } else { None };
            if verb.as_deref().is_some_and(|v| BUILT_IN_VERBS.iter().any(|b| v.eq_ignore_ascii_case(b))) {
                continue;
            }
            let mut children = Vec::new();
            if !info.hSubMenu.is_invalid() {
                if depth > 2 {
                    continue;
                }
                // "Gönder", "Birlikte aç" gibi alt menüler ancak açılırken doldurulur
                self.init_popup(info.hSubMenu, i);
                children = self.read(info.hSubMenu, ctx, depth + 1);
                if children.is_empty() {
                    continue;
                }
            }
            // HBMMENU_* sabitleri (1..11 ve -1) gerçek bitmap değildir
            let hbm = info.hbmpItem;
            let icon = if (hbm.0 as isize) > 11 {
                hbitmap_bgra(hbm).map(|(b, w, h)| ctx.load_texture(format!("shellmenu-{depth}-{i}-{text}"), bgra_to_image(b, w, h), egui::TextureOptions::LINEAR))
            } else {
                None
            };
            let key = match &verb {
                Some(v) => format!("verb:{v}"),
                None => format!("text:{text}"),
            };
            out.push(ShellEntry { key, text, id: info.wID, icon, children });
        }
        out
    }

    unsafe fn verb(&self, id: u32) -> Option<String> {
        let mut verb = [0u16; 128];
        self.cm.GetCommandString(id as usize - 1, GCS_VERBW, None, PSTR(verb.as_mut_ptr() as *mut u8), verb.len() as u32).ok()?;
        let len = verb.iter().position(|&c| c == 0).unwrap_or(0);
        Some(String::from_utf16_lossy(&verb[..len])).filter(|v| !v.is_empty())
    }

    unsafe fn init_popup(&self, sub: HMENU, index: u32) {
        let (wp, lp) = (WPARAM(sub.0 as usize), LPARAM(index as isize));
        if let Ok(cm3) = self.cm.cast::<IContextMenu3>() {
            let _ = cm3.HandleMenuMsg2(WM_INITMENUPOPUP, wp, lp, None);
        } else if let Ok(cm2) = self.cm.cast::<IContextMenu2>() {
            let _ = cm2.HandleMenuMsg(WM_INITMENUPOPUP, wp, lp);
        }
    }

    /// Okunan öğelerden birini çalıştırır
    fn invoke(&self, hwnd: isize, id: u32, pt: POINT) -> MenuResult {
        unsafe {
            if self.verb(id).is_some_and(|v| v.eq_ignore_ascii_case("rename")) {
                return MenuResult::Rename;
            }
            let cmd = (id - 1) as usize;
            let info = CMINVOKECOMMANDINFOEX {
                cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                fMask: 0x4000 | 0x2000_0000, // CMIC_MASK_UNICODE | CMIC_MASK_PTINVOKE
                hwnd: HWND(hwnd as *mut c_void),
                lpVerb: PCSTR(cmd as *const u8),
                lpVerbW: PCWSTR(cmd as *const u16),
                nShow: SW_SHOWNORMAL.0,
                ptInvoke: pt,
                ..Default::default()
            };
            let _ = self.cm.InvokeCommand(&info as *const _ as *const CMINVOKECOMMANDINFO);
            MenuResult::Invoked
        }
    }
}

/// Menü öğelerinin arayüze görünen hali
pub enum MenuItems<'a> {
    Loading,
    Ready(&'a [ShellEntry]),
    /// Okunamadı ya da süresi doldu
    Missing,
}

type QueryFn = fn(&[PathBuf], &egui::Context, &dyn Fn() -> bool) -> Option<(OpenMenu, Vec<ShellEntry>)>;

/// Bundan uzun süren sorguda bir uzantı asılmış sayılır
const QUERY_LIMIT: Duration = Duration::from_secs(5);
/// Çalıştırılan komut kendi penceresini açıp bekletebilir; yeni sorgu onu bundan fazla beklemez
const INVOKE_LIMIT: Duration = Duration::from_millis(500);
/// Ön ısıtma sorgusunun sırası; gerçek istekler 1'den başlar
const WARM_UP: u64 = 0;

enum Command {
    Query { seq: u64, paths: Vec<PathBuf> },
    Invoke { seq: u64, id: u32, hwnd: isize, pt: POINT },
    Release,
}

enum Reply {
    Menu { seq: u64, items: Option<Vec<ShellEntry>> },
    Rename,
}

#[derive(Clone, Copy)]
enum Task {
    Query(u64),
    Invoke,
}

#[derive(Default)]
struct Inbox {
    commands: VecDeque<Command>,
    busy: Option<(Instant, Task)>,
    retired: bool,
}

impl Inbox {
    /// Bekleyen sorgu ve bırakma yeni komutla geçersizleşir. Çalıştırma isteği kullanıcının
    /// tıklamasıdır, hep yerine getirilir.
    fn push(&mut self, command: Command) {
        if !matches!(command, Command::Invoke { .. }) {
            self.drop_queries();
        }
        self.commands.push_back(command);
    }

    fn drop_queries(&mut self) {
        self.commands.retain(|c| matches!(c, Command::Invoke { .. }));
    }

    fn next(&mut self) -> Option<Command> {
        let command = self.commands.pop_front();
        self.busy = match &command {
            Some(Command::Query { seq, .. }) => Some((Instant::now(), Task::Query(*seq))),
            Some(Command::Invoke { .. }) => Some((Instant::now(), Task::Invoke)),
            _ => None,
        };
        command
    }

    /// Süren sorgunun yerini yeni bir komut aldı
    fn superseded(&self) -> bool {
        self.retired || self.commands.iter().any(|c| !matches!(c, Command::Invoke { .. }))
    }
}

struct Shared {
    inbox: Mutex<Inbox>,
    /// Gelen kutusu değişince kurulan olay; HANDLE Send olmadığından sayı olarak tutulur
    wake: isize,
}

impl Shared {
    fn update(&self, f: impl FnOnce(&mut Inbox)) {
        f(&mut self.inbox.lock().unwrap());
        unsafe { windows_sys::Win32::System::Threading::SetEvent(self.wake as _) };
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.wake as _) };
    }
}

/// Menü iş parçacığının tutamacı. Bırakılınca iş parçacığı elindeki işi ve bekleyen
/// çalıştırma isteklerini bitirip kapanır.
struct Worker(Arc<Shared>);

impl Worker {
    fn spawn(ctx: egui::Context, tx: Sender<Reply>, query: QueryFn) -> Worker {
        let wake = unsafe { windows_sys::Win32::System::Threading::CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) } as isize;
        let shared = Arc::new(Shared { inbox: Mutex::default(), wake });
        let s = shared.clone();
        std::thread::spawn(move || unsafe {
            let _ = OleInitialize(None);
            serve(&s, &ctx, &tx, query);
            OleUninitialize();
        });
        Worker(shared)
    }

    /// Şu anki iş, süresini aştıysa
    fn stuck(&self, query_limit: Duration) -> Option<Task> {
        let (since, task) = self.0.inbox.lock().unwrap().busy?;
        let limit = if let Task::Query(_) = task { query_limit } else { INVOKE_LIMIT };
        (since.elapsed() > limit).then_some(task)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.0.update(|i| {
            i.drop_queries();
            i.retired = true;
        });
    }
}

/// Menü iş parçacığının döngüsü. COM nesneleri ve kabuk uzantılarının pencereleri bu iş
/// parçacığına bağlıdır, bu yüzden istek beklerken pencere mesajları da dağıtılır.
unsafe fn serve(shared: &Shared, ctx: &egui::Context, tx: &Sender<Reply>, query: QueryFn) {
    let mut open: Option<(u64, OpenMenu)> = None;
    loop {
        loop {
            let Some(command) = shared.inbox.lock().unwrap().next() else { break };
            match command {
                Command::Query { seq, paths } => {
                    open = None;
                    let stale = || shared.inbox.lock().unwrap().superseded();
                    let items = query(&paths, ctx, &stale).map(|(menu, items)| {
                        // Isıtma menüsü tutulmaz, yoksa güncelleyicinin değiştireceği exe'ye bağlı kalır
                        if seq != WARM_UP {
                            open = Some((seq, menu));
                        }
                        items
                    });
                    let _ = tx.send(Reply::Menu { seq, items });
                    ctx.request_repaint();
                }
                Command::Invoke { seq, id, hwnd, pt } => {
                    if let Some((_, menu)) = open.as_ref().filter(|(s, _)| *s == seq) {
                        if let MenuResult::Rename = menu.invoke(hwnd, id, pt) {
                            let _ = tx.send(Reply::Rename);
                            ctx.request_repaint();
                        }
                    }
                }
                Command::Release => open = None,
            }
        }
        if shared.inbox.lock().unwrap().retired {
            return;
        }
        MsgWaitForMultipleObjectsEx(Some(&[HANDLE(shared.wake as *mut c_void)]), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

enum State {
    Idle,
    Loading,
    Ready(Vec<ShellEntry>),
    Missing,
}

/// Sağ tık menüsündeki uygulama öğeleri. Kabuk uzantıları yavaş olabildiği ya da
/// asılabildiği için menü ayrı bir iş parçacığında okunur ve orada çalıştırılır.
pub struct ShellMenu {
    ctx: egui::Context,
    worker: Option<Worker>,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
    seq: u64,
    paths: Vec<PathBuf>,
    state: State,
    warmed: bool,
    query: QueryFn,
    query_limit: Duration,
}

impl ShellMenu {
    pub fn new(ctx: &egui::Context) -> ShellMenu {
        ShellMenu::with(ctx, OpenMenu::query, QUERY_LIMIT)
    }

    fn with(ctx: &egui::Context, query: QueryFn, query_limit: Duration) -> ShellMenu {
        let (tx, rx) = channel();
        ShellMenu { ctx: ctx.clone(), worker: None, tx, rx, seq: WARM_UP, paths: Vec::new(), state: State::Idle, warmed: false, query, query_limit }
    }

    fn post(&mut self, command: Command) {
        let worker = self.worker.get_or_insert_with(|| Worker::spawn(self.ctx.clone(), self.tx.clone(), self.query));
        worker.0.update(|i| i.push(command));
    }

    /// Uzantı DLL'lerini önceden yükletir; ilk menü soğuk açılışı beklemesin
    pub fn warm_up(&mut self) {
        if !std::mem::replace(&mut self.warmed, true) {
            if let Ok(exe) = std::env::current_exe() {
                self.post(Command::Query { seq: WARM_UP, paths: vec![exe] });
            }
        }
    }

    /// Seçili öğelerin menüsünü ister; aynı seçim için yeniden sormaz
    pub fn request(&mut self, paths: Vec<PathBuf>) {
        if !matches!(self.state, State::Idle) && self.paths == paths {
            return;
        }
        self.warmed = true;
        self.paths = paths;
        self.send_query();
    }

    fn send_query(&mut self) {
        self.seq += 1;
        self.state = State::Loading;
        self.post(Command::Query { seq: self.seq, paths: self.paths.clone() });
        self.watch();
    }

    /// Asılan iş parçacığı arayüzü uyandıramaz; beklerken arada bir bakılır
    fn watch(&self) {
        self.ctx.request_repaint_after(Duration::from_millis(250));
    }

    /// Menü kapandı: sonuç artık istenmiyor, Windows'un menü nesnesi bırakılır
    pub fn release(&mut self) {
        if !matches!(self.state, State::Idle) {
            self.state = State::Idle;
            self.paths.clear();
            if self.worker.is_some() {
                self.post(Command::Release);
            }
        }
    }

    /// Gelen sonuçları alır, asılan iş parçacığını değiştirir. Çalıştırılan öğe yeniden
    /// adlandırma ise true döner.
    pub fn poll(&mut self) -> bool {
        let mut rename = false;
        for reply in self.rx.try_iter() {
            match reply {
                Reply::Menu { seq, items } => {
                    if seq == self.seq && matches!(self.state, State::Loading) {
                        self.state = items.map_or(State::Missing, State::Ready);
                    }
                }
                Reply::Rename => rename = true,
            }
        }
        if matches!(self.state, State::Loading) {
            match self.worker.as_ref().and_then(|w| w.stuck(self.query_limit)) {
                Some(Task::Query(seq)) if seq == self.seq => {
                    self.worker = None;
                    self.state = State::Missing;
                }
                Some(_) => {
                    self.worker = None;
                    self.send_query();
                }
                None => self.watch(),
            }
        }
        rename
    }

    /// `path` için açılan menünün öğeleri. Seçim bu karede değiştiyse eldeki liste
    /// eski seçimindir, gösterilmez.
    pub fn items(&self, path: &Path) -> MenuItems<'_> {
        match &self.state {
            State::Ready(items) if self.paths.iter().any(|p| p == path) => MenuItems::Ready(items),
            State::Missing if self.paths.iter().any(|p| p == path) => MenuItems::Missing,
            _ => MenuItems::Loading,
        }
    }

    pub fn entries(&self) -> &[ShellEntry] {
        if let State::Ready(items) = &self.state { items } else { &[] }
    }

    /// Okunan öğelerden birini menü iş parçacığında çalıştırır
    pub fn invoke(&mut self, hwnd: isize, id: u32) {
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
            // Öne geçme hakkı son girdiyi alan süreçtedir; komutun başlattığı programa da verilir
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
        self.post(Command::Invoke { seq: self.seq, id, hwnd, pt });
    }
}

// ---------------------------------------------------------------- dışarı sürükle-bırak

#[implement(IDropSource)]
struct DropSource;

impl IDropSource_Impl for DropSource_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.0 & MK_LBUTTON.0 == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, _effect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Seçili öğeleri OLE sürükle-bırak ile masaüstüne/Explorer'a/başka uygulamalara taşır.
/// Bırakılana kadar engeller (Windows'un kendi sürükleme döngüsü).
pub fn drag_out(paths: &[PathBuf]) -> bool {
    unsafe {
        let Some((arr, _pidls)) = item_array(paths) else { return false };
        let Ok(data) = arr.BindToHandler::<_, IDataObject>(None, &BHID_DataObject) else { return false };
        let source: IDropSource = DropSource.into();
        let mut effect = DROPEFFECT_NONE;
        let hr = DoDragDrop(&data, &source, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK, &mut effect);
        hr == DRAGDROP_S_DROP
    }
}

/// İmleç bizim pencerenin görünen bir parçasında değilse true döner. Pencerenin
/// üstündeki başka bir uygulama, örneğin sürüklerken Alt+Tab ile öne gelen, de sayılır.
pub fn cursor_outside_window(hwnd: isize) -> bool {
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return false;
        }
        let under = WindowFromPoint(pt);
        under.is_invalid() || GetAncestor(under, GA_ROOT) != HWND(hwnd as *mut c_void)
    }
}

// ---------------------------------------------------------------- tema

pub fn accent_color() -> Option<egui::Color32> {
    unsafe {
        let mut c = 0u32;
        let mut opaque = BOOL(0);
        DwmGetColorizationColor(&mut c, &mut opaque).ok()?;
        Some(egui::Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_text_drops_accelerators() {
        assert_eq!(menu_text("&Aç"), "Aç");
        assert_eq!(menu_text("Kes && yapıştır\tCtrl+X"), "Kes & yapıştır");
        assert_eq!(menu_text("  7-&Zip "), "7-Zip");
    }

    /// Arayüz döngüsü gibi, yanıt gelene dek yoklar
    fn wait(menu: &mut ShellMenu) {
        let start = Instant::now();
        while matches!(menu.state, State::Loading) {
            assert!(start.elapsed() < Duration::from_secs(30), "yanıt gelmedi");
            menu.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn reads_the_menu_of_a_file_without_built_in_commands() {
        let dir = std::env::temp_dir().join(format!("swift-explorer-menu-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "x").unwrap();
        let ctx = egui::Context::default();
        let mut menu = ShellMenu::with(&ctx, OpenMenu::query, Duration::from_secs(30));
        menu.request(vec![dir.clone()]);
        menu.request(vec![file.clone()]);
        assert!(matches!(menu.items(&file), MenuItems::Loading));
        wait(&mut menu);
        assert!(matches!(menu.items(&file), MenuItems::Ready(_)), "menü okunamadı");
        assert!(matches!(menu.items(&dir), MenuItems::Loading));
        fn walk(items: &[ShellEntry], depth: usize) {
            for e in items {
                println!("{}{}  [{}] icon={}", "  ".repeat(depth), e.text, e.key, e.icon.is_some());
                assert!(!BUILT_IN_VERBS.iter().any(|b| e.key.eq_ignore_ascii_case(&format!("verb:{b}"))));
                walk(&e.children, depth + 1);
            }
        }
        walk(menu.entries(), 0);
        assert!(!menu.entries().is_empty());
        menu.release();
        assert!(menu.entries().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_the_last_queued_query_runs() {
        static GATE: Mutex<()> = Mutex::new(());
        static ASKED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
        fn query(paths: &[PathBuf], _: &egui::Context, _: &dyn Fn() -> bool) -> Option<(OpenMenu, Vec<ShellEntry>)> {
            ASKED.lock().unwrap().push(paths[0].clone());
            drop(GATE.lock().unwrap());
            None
        }
        let gate = GATE.lock().unwrap();
        let mut menu = ShellMenu::with(&egui::Context::default(), query, Duration::from_secs(30));
        menu.request(vec!["a".into()]);
        while ASKED.lock().unwrap().is_empty() {
            std::thread::sleep(Duration::from_millis(1));
        }
        menu.request(vec!["b".into()]);
        menu.request(vec!["c".into()]);
        drop(gate);
        wait(&mut menu);
        assert!(matches!(menu.items(Path::new("c")), MenuItems::Missing));
        assert_eq!(*ASKED.lock().unwrap(), [PathBuf::from("a"), PathBuf::from("c")]);
    }

    #[test]
    fn a_hung_query_does_not_block_the_next_one() {
        static GATE: Mutex<()> = Mutex::new(());
        static ANSWERED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
        fn query(paths: &[PathBuf], _: &egui::Context, _: &dyn Fn() -> bool) -> Option<(OpenMenu, Vec<ShellEntry>)> {
            if paths[0] == Path::new("hung") {
                drop(GATE.lock().unwrap());
            }
            ANSWERED.lock().unwrap().push(paths[0].clone());
            None
        }
        let gate = GATE.lock().unwrap();
        let mut menu = ShellMenu::with(&egui::Context::default(), query, Duration::from_millis(100));
        menu.request(vec!["hung".into()]);
        wait(&mut menu);
        assert!(matches!(menu.items(Path::new("hung")), MenuItems::Missing));
        menu.request(vec!["b".into()]);
        wait(&mut menu);
        // Asılan sorgunun arkasında bekleyen istek de yeni iş parçacığına geçer
        menu.request(vec!["hung".into()]);
        std::thread::sleep(Duration::from_millis(20));
        menu.request(vec!["c".into()]);
        wait(&mut menu);
        assert_eq!(*ANSWERED.lock().unwrap(), [PathBuf::from("b"), PathBuf::from("c")]);
        drop(gate);
    }

    #[test]
    fn a_click_survives_the_menu_closing() {
        let mut inbox = Inbox::default();
        inbox.push(Command::Invoke { seq: 1, id: 7, hwnd: 0, pt: POINT::default() });
        inbox.push(Command::Release);
        assert!(matches!(inbox.next(), Some(Command::Invoke { id: 7, .. })));
        assert!(matches!(inbox.next(), Some(Command::Release)));
        assert!(inbox.next().is_none());
    }

    /// Ön-çarpılmış pikselde hiçbir renk kanalı alfadan büyük olamaz; olursa
    /// çizimde yarı saydam kenarlar beyaza çalar.
    fn bad_pixels(img: &egui::ColorImage) -> usize {
        img.pixels.iter().filter(|c| c.r() > c.a() || c.g() > c.a() || c.b() > c.a()).count()
    }

    #[test]
    fn shell_icons_have_valid_premultiplied_alpha() {
        init_worker_thread();
        let win = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
        let files = [
            format!(r"{win}\explorer.exe"),
            format!(r"{win}\notepad.exe"),
            format!(r"{win}\regedit.exe"),
            format!(r"{win}\System32"),
            format!(r"{win}\win.ini"),
            format!(r"{win}\System32\cmd.exe"),
        ];
        let mut straight_inputs = 0;
        for f in &files {
            for size in [16, 32, 48, 96, 256] {
                let raw = unsafe {
                    let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&hs(Path::new(f)), None).unwrap();
                    let hbm = factory.GetImage(SIZE { cx: size, cy: size }, SIIGBF_BIGGERSIZEOK | SIIGBF_ICONONLY).unwrap();
                    let r = hbitmap_bgra(hbm).unwrap();
                    let _ = DeleteObject(hbm);
                    r
                };
                let raw_bad = raw.0.chunks_exact(4).filter(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]).count();
                if raw_bad > 0 {
                    straight_inputs += 1;
                }
                let img = bgra_to_image(raw.0, raw.1, raw.2);
                println!("{f} @{size}: ham geçersiz piksel {raw_bad} → dönüşümden sonra {}", bad_pixels(&img));
                assert_eq!(bad_pixels(&img), 0, "{f} @{size}");
            }
        }
        println!("ön-çarpılmamış gelen ikon sayısı: {straight_inputs}");
    }
}
