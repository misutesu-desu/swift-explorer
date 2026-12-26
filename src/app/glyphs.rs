//! Fluent simge glifleri

/// Segoe Fluent Icons glif kodları (Explorer'ın kullandıkları)
#[cfg(windows)]
pub(crate) mod g {
    pub const BACK: &str = "\u{E72B}";
    pub const FORWARD: &str = "\u{E72A}";
    pub const UP: &str = "\u{E74A}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const CHEVRON_RIGHT: &str = "\u{E76C}";
    pub const CHEVRON_DOWN: &str = "\u{E70D}";
    pub const PC: &str = "\u{E7F4}";
    pub const SEARCH: &str = "\u{E721}";
    pub const NEW: &str = "\u{ECC8}";
    pub const CUT: &str = "\u{E8C6}";
    pub const COPY: &str = "\u{E8C8}";
    pub const PASTE: &str = "\u{E77F}";
    pub const RENAME: &str = "\u{E8AC}";
    pub const LINK: &str = "\u{E71B}";
    pub const DELETE: &str = "\u{E74D}";
    pub const SORT: &str = "\u{E8CB}";
    pub const LIST: &str = "\u{E8FD}";
    pub const TILES: &str = "\u{ECA5}";
    pub const MORE: &str = "\u{E712}";
    pub const PANE: &str = "\u{E89F}";
    pub const PIN: &str = "\u{E718}";
    pub const ADD: &str = "\u{E710}";
    pub const CANCEL: &str = "\u{E711}";
    pub const MIN: &str = "\u{E921}";
    pub const MAX: &str = "\u{E922}";
    pub const RESTORE: &str = "\u{E923}";
    pub const CLOSE: &str = "\u{E8BB}";
    pub const ICONS_VIEW: &str = "\u{E739}";
    pub const OPEN: &str = "\u{E8E5}";
    pub const OPEN_WITH: &str = "\u{E7AC}";
    pub const SHARE: &str = "\u{E72D}";
    pub const INFO: &str = "\u{E946}";
    pub const PACKAGE: &str = "\u{E7B8}";
    pub const NEW_TAB: &str = "\u{E8A7}";
    pub const TERMINAL: &str = "\u{E756}";
    pub const FOLDER_OPEN: &str = "\u{E838}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const DOCUMENT: &str = "\u{E8A5}";
    pub const UNDO: &str = "\u{E7A7}";
    pub const SELECT_ALL: &str = "\u{E8B3}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const RULER: &str = "\u{ED5E}";
    pub const VIEW: &str = "\u{E890}";
}

/// Fluent UI System Icons glif kodları (assets/fluent-icons.ttf, MIT)
#[cfg(not(windows))]
pub(crate) mod g {
    pub const BACK: &str = "\u{F15B}";
    pub const FORWARD: &str = "\u{F181}";
    pub const UP: &str = "\u{F19B}";
    pub const REFRESH: &str = "\u{F13D}";
    pub const CHEVRON_RIGHT: &str = "\u{F2AF}";
    pub const CHEVRON_DOWN: &str = "\u{F2A2}";
    pub const PC: &str = "\u{F359}";
    pub const SEARCH: &str = "\u{F68F}";
    pub const NEW: &str = "\u{F10C}";
    pub const CUT: &str = "\u{F33A}";
    pub const COPY: &str = "\u{F32B}";
    pub const PASTE: &str = "\u{F2D5}";
    pub const RENAME: &str = "\u{F669}";
    pub const LINK: &str = "\u{F4E4}";
    pub const DELETE: &str = "\u{F34C}";
    pub const SORT: &str = "\u{F18A}";
    pub const LIST: &str = "\u{ECD9}";
    pub const TILES: &str = "\u{F8CB}";
    pub const MORE: &str = "\u{E824}";
    pub const PANE: &str = "\u{E8BD}";
    pub const PIN: &str = "\u{F601}";
    pub const ADD: &str = "\u{F109}";
    pub const CANCEL: &str = "\u{F369}";
    pub const MIN: &str = "\u{EBD0}";
    pub const MAX: &str = "\u{E7EB}";
    pub const RESTORE: &str = "\u{EB96}";
    pub const CLOSE: &str = "\u{F369}";
    pub const ICONS_VIEW: &str = "\u{F462}";
    // Paketteki font bunları içermiyor; menüde simge sütunları boş kalır
    pub const OPEN: &str = "";
    pub const OPEN_WITH: &str = "";
    pub const SHARE: &str = "";
    pub const INFO: &str = "";
    pub const PACKAGE: &str = "";
    pub const NEW_TAB: &str = "";
    pub const TERMINAL: &str = "";
    pub const FOLDER_OPEN: &str = "";
    pub const FOLDER: &str = "";
    pub const DOCUMENT: &str = "";
    pub const UNDO: &str = "";
    pub const SELECT_ALL: &str = "";
    pub const SETTINGS: &str = "";
    pub const RULER: &str = "";
    pub const VIEW: &str = "";
}
