//! Klasör şifresi penceresi

use super::*;

impl App {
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
                Ok(true) => {
                    match prompt.mode {
                        FolderPasswordMode::Open { action, tab, mut verified, lock } => {
                            if self.active == tab {
                                verified.push(lock);
                                self.apply_with_folder_access(action, verified);
                            }
                        }
                        FolderPasswordMode::Set | FolderPasswordMode::Remove(_) => {
                            for tab in &mut self.tabs {
                                if !tab.is_lazy() && folder_lock::required(&tab.path).is_ok_and(|locks| locks.iter().any(|lock| !tab.folder_access.contains(lock))) {
                                    tab.relock();
                                } else {
                                    tab.exit_search(ctx);
                                }
                            }
                            self.renaming = None;
                            self.preview = Preview { path: None, data: Arc::new(Mutex::new(None)) };
                            self.subdirs.clear();
                            if matches!(prompt.mode, FolderPasswordMode::Set) {
                                self.recent.retain(|path| folder_lock::required(path).is_ok_and(|locks| locks.is_empty()));
                            }
                            self.toast(t(if matches!(prompt.mode, FolderPasswordMode::Set) { "Klasör şifresi ayarlandı." } else { "Klasör şifresi kaldırıldı." }), false);
                            ctx.request_repaint();
                        }
                    }
                    return;
                }
                Ok(false) => prompt.error = Some(t("Şifre yanlış.").into()),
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
                    let _ = tx.send(result);
                    ctx.request_repaint();
                });
            }
        }
        self.dialog = Dialog::FolderPassword(Box::new(prompt));
    }
}
