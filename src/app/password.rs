//! Klasör şifresi penceresi

use super::*;

/// Şifre işinin arka plandan dönen sonucu
#[derive(Default)]
pub(super) struct PasswordOutcome {
    valid: bool,
    /// Yeni şifreyle artık açık kalamayacak sekmeler
    relock: Vec<u64>,
    /// Son klasörlerden, artık şifre isteyenler
    hide_recent: Vec<PathBuf>,
}

/// Şifresi bilinmeyen yolların sıra numaraları; denetlenemeyen de kilitli sayılır.
/// Her yol ayrı sorulur ki erişilemeyenler birbirini beklemesin.
fn locked_paths(paths: &[(PathBuf, Vec<FolderLock>)]) -> Vec<usize> {
    let locked = |path: &Path, access: &[FolderLock]| !folder_lock::required(path).is_ok_and(|locks| locks.iter().all(|l| access.contains(l)));
    std::thread::scope(|s| {
        let checks: Vec<_> = paths.iter().map(|(path, access)| s.spawn(move || locked(path, access))).collect();
        checks.into_iter().enumerate().filter_map(|(i, c)| c.join().unwrap_or(true).then_some(i)).collect()
    })
}

impl App {
    fn password_changed(&mut self, ctx: &egui::Context, prompt: &FolderPasswordDialog, outcome: &PasswordOutcome) {
        self.renaming = None;
        self.preview = Preview::default();
        self.reset_subdirs();
        self.lookups.restart(ctx);
        self.recent.retain(|path| !outcome.hide_recent.contains(path));
        for path in outcome.hide_recent.iter().chain([&prompt.folder]) {
            self.folder_looks.forget(path);
        }
        self.toast(crate::i18n::t(if matches!(prompt.mode, FolderPasswordMode::Set) { "Klasör şifresi ayarlandı." } else { "Klasör şifresi kaldırıldı." }), false);
        ctx.request_repaint();
    }

    /// Şifre penceresini kapatır. Şifre o sırada konuyor ya da kaldırılıyorsa iş arka planda
    /// biter, sonucu `poll_late_passwords` işler.
    pub(super) fn dismiss_password_dialog(&mut self, ctx: &egui::Context) {
        if !matches!(self.dialog, Dialog::FolderPassword(_)) {
            return;
        }
        let Dialog::FolderPassword(prompt) = std::mem::replace(&mut self.dialog, Dialog::None) else { return };
        if prompt.result.is_some() && !matches!(prompt.mode, FolderPasswordMode::Open { .. }) {
            self.late_passwords.push(*prompt);
            self.relock_all(ctx);
            self.preview = Preview::default();
            self.reset_subdirs();
        }
    }

    /// Hangi sekmenin kilitlendiği henüz bilinmiyorsa hepsi yeniden sorulur
    fn relock_all(&mut self, ctx: &egui::Context) {
        for tab in &mut self.tabs {
            if tab.is_home() {
                tab.exit_search(ctx);
            } else {
                tab.relock();
            }
        }
    }

    pub(super) fn poll_late_passwords(&mut self, ctx: &egui::Context) {
        use std::sync::mpsc::TryRecvError;
        for prompt in std::mem::take(&mut self.late_passwords) {
            let Some(rx) = &prompt.result else { continue };
            match rx.try_recv() {
                Err(TryRecvError::Empty) => self.late_passwords.push(prompt),
                Ok(Ok(outcome)) if outcome.valid => {
                    // Kilit yazılmadan önce açılan sekme şifre sorulmadan okunmuş olabilir
                    self.relock_all(ctx);
                    self.password_changed(ctx, &prompt, &outcome);
                }
                Ok(Ok(_)) => self.toast(crate::i18n::t("Şifre yanlış."), true),
                Ok(Err(e)) => self.toast(crate::i18n::tf("Klasör şifresi işlemi başarısız: {}", &[&e]), true),
                Err(e) => self.toast(crate::i18n::tf("Klasör şifresi işlemi başarısız: {}", &[&e]), true),
            }
        }
    }

    pub(super) fn folder_password_dialog(&mut self, ctx: &egui::Context, mut prompt: FolderPasswordDialog) {
        use crate::i18n::{t, tf};

        let result = prompt.result.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(e) => Some(Err(std::io::Error::other(e))),
        });
        if let Some(result) = result {
            prompt.result = None;
            match result {
                Ok(outcome) if outcome.valid => {
                    match prompt.mode {
                        FolderPasswordMode::Open { action, tab, mut verified, lock } => {
                            verified.push(lock);
                            self.request(tab, action, verified);
                        }
                        FolderPasswordMode::Set | FolderPasswordMode::Remove(_) => {
                            for tab in &mut self.tabs {
                                if outcome.relock.contains(&tab.id) {
                                    tab.relock();
                                } else {
                                    tab.exit_search(ctx);
                                }
                            }
                            self.password_changed(ctx, &prompt, &outcome);
                        }
                    }
                    return;
                }
                Ok(_) => prompt.error = Some(t("Şifre yanlış.").into()),
                Err(e) => prompt.error = Some(tf("Klasör şifresi işlemi başarısız: {}", &[&e])),
            }
            prompt.focus = true;
        }

        let (title, submit) = match prompt.mode {
            FolderPasswordMode::Open { .. } => ("Klasör şifresini gir", "Aç"),
            FolderPasswordMode::Set => ("Klasöre şifre koy", "Uygula"),
            FolderPasswordMode::Remove(_) => ("Klasör şifresini kaldır", "Uygula"),
        };
        let setting = matches!(prompt.mode, FolderPasswordMode::Set);
        let busy = prompt.result.is_some();
        let id = egui::Id::new("folder_password");
        let password_id = id.with("password");
        let confirmation_id = id.with("confirmation");
        let resp = egui::Modal::new(id).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.heading(t(title));
            ui.add(egui::Label::new(path_label(&prompt.folder)).wrap());
            if setting {
                ui.label(RichText::new(t("Şifre yalnızca Swift Explorer'da sorulur.")).weak());
            }
            ui.add_space(8.0);
            let edit = |ui: &mut egui::Ui, text: &mut String, field, hint| {
                ui.add_enabled(!busy, egui::TextEdit::singleline(text).id(field).password(true).char_limit(256).desired_width(f32::INFINITY).hint_text(t(hint)))
            };
            let password = edit(ui, &mut prompt.password, password_id, "Şifre");
            if std::mem::take(&mut prompt.focus) {
                password.request_focus();
            }
            if setting {
                edit(ui, &mut prompt.confirmation, confirmation_id, "Şifreyi tekrar gir");
            }
            if let Some(error) = &prompt.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            ui.add_space(8.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let cancel = ui.add_enabled(!busy, egui::Button::new(t("Vazgeç"))).clicked();
                let submit = ui.add_enabled(!busy, egui::Button::new(t(submit))).clicked();
                if busy {
                    ui.spinner();
                }
                (cancel, submit || !busy && ui.input(|i| i.key_pressed(Key::Enter)))
            }).inner
        });
        let (cancel, submit) = resp.inner;
        if !busy && (cancel || resp.should_close()) {
            egui::TextEdit::store_state(ctx, password_id, Default::default());
            egui::TextEdit::store_state(ctx, confirmation_id, Default::default());
            return;
        }
        if submit {
            let error = if prompt.password.is_empty() {
                Some("Şifre girin.")
            } else if setting && prompt.password != prompt.confirmation {
                Some("Şifreler eşleşmiyor.")
            } else {
                None
            };
            prompt.error = error.map(|e| t(e).into());
            if error.is_none() {
                let (lock, remove) = match &prompt.mode {
                    FolderPasswordMode::Open { lock, .. } => (Some(lock.clone()), false),
                    FolderPasswordMode::Remove(lock) => (Some(lock.clone()), true),
                    FolderPasswordMode::Set => (None, false),
                };
                let password = std::mem::take(&mut prompt.password);
                prompt.confirmation.clear();
                egui::TextEdit::store_state(ctx, password_id, Default::default());
                egui::TextEdit::store_state(ctx, confirmation_id, Default::default());
                let folder = prompt.folder.clone();
                // Şifre değişince açık sekmeler ve son klasörler de yeniden denetlenir
                let (ids, tabs): (Vec<u64>, Vec<_>) = if lock.is_none() || remove {
                    self.tabs.iter().filter(|t| !t.is_lazy()).map(|t| (t.id, (t.path.clone(), t.folder_access.clone()))).unzip()
                } else {
                    Default::default()
                };
                let recent: Vec<_> = if setting { self.recent.iter().map(|p| (p.clone(), vec![])).collect() } else { vec![] };
                let ctx = ctx.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                prompt.result = Some(rx);
                std::thread::spawn(move || {
                    let result = if let Some(lock) = lock {
                        lock.verify(&password).and_then(|valid| {
                            if valid && remove {
                                lock.remove()?;
                            }
                            Ok(valid)
                        })
                    } else {
                        folder_lock::create(&folder, &password).map(|()| true)
                    };
                    let result = result.map(|valid| {
                        if !valid {
                            return PasswordOutcome::default();
                        }
                        let (relock, hide_recent) = std::thread::scope(|s| {
                            let relock = s.spawn(|| locked_paths(&tabs));
                            let hidden = locked_paths(&recent);
                            // Denetim çökerse bütün sekmeler kilitlenir
                            (relock.join().unwrap_or_else(|_| (0..tabs.len()).collect()), hidden)
                        });
                        PasswordOutcome {
                            valid,
                            relock: relock.into_iter().map(|i| ids[i]).collect(),
                            hide_recent: hide_recent.into_iter().map(|i| recent[i].0.clone()).collect(),
                        }
                    });
                    let _ = tx.send(result);
                    ctx.request_repaint();
                });
            }
        }
        self.dialog = Dialog::FolderPassword(Box::new(prompt));
    }
}
