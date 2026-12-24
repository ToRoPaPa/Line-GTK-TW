//! Add friend: look someone up by LINE ID or phone number, show who it is,
//! and add them only when asked to.

use super::*;
use crate::i18n::{t, tf};
use serde_json::{Value, json};
use std::cell::Cell;

struct AddFriend {
    state: AppState,
    dialog: libadwaita::Dialog,
    by_phone: gtk::ToggleButton,
    country: gtk::Entry,
    entry: gtk::Entry,
    search: gtk::Button,
    hint: gtk::Label,
    result: gtk::Box,
    /// Bumped by every edit and search; an older answer is ignored.
    turn: Cell<u64>,
}

pub(super) fn open(state: &AppState, parent: &gtk::Window) {
    let by_id = gtk::ToggleButton::builder()
        .label(t("line_id"))
        .active(true)
        .hexpand(true)
        .build();
    let by_phone = gtk::ToggleButton::builder()
        .label(t("friend_by_phone"))
        .group(&by_id)
        .hexpand(true)
        .build();
    let modes = gtk::Box::builder().css_classes(["linked"]).build();
    modes.append(&by_id);
    modes.append(&by_phone);

    let country = gtk::Entry::builder()
        .text(default_country_code(&state.config.borrow().language))
        .placeholder_text("+886")
        .tooltip_text(t("friend_country_code"))
        .width_chars(5)
        .max_width_chars(5)
        .input_purpose(gtk::InputPurpose::Phone)
        .visible(false)
        .build();
    let entry = gtk::Entry::builder()
        .hexpand(true)
        .activates_default(false)
        .build();
    let search = gtk::Button::builder()
        .label(t("search"))
        .css_classes(["suggested-action"])
        .build();
    let inputs = gtk::Box::builder().spacing(8).build();
    inputs.append(&country);
    inputs.append(&entry);
    inputs.append(&search);

    let hint = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label", "caption"])
        .build();
    let result = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .vexpand(true)
        .valign(gtk::Align::Center)
        .build();

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_start(20)
        .margin_end(20)
        .margin_top(8)
        .margin_bottom(20)
        .build();
    content.append(&modes);
    content.append(&inputs);
    content.append(&hint);
    content.append(&result);
    let toolbar = libadwaita::ToolbarView::new();
    toolbar.add_top_bar(&libadwaita::HeaderBar::new());
    toolbar.set_content(Some(&content));
    let dialog = libadwaita::Dialog::builder()
        .title(t("add_friend"))
        .content_width(400)
        .content_height(600)
        .child(&toolbar)
        .build();

    let ui = Rc::new(AddFriend {
        state: state.clone(),
        dialog,
        by_phone,
        country,
        entry,
        search,
        hint,
        result,
        turn: Cell::new(0),
    });
    ui.mode_changed();

    // The widgets hold weak references; the dialog owns the page itself.
    let weak = Rc::downgrade(&ui);
    ui.by_phone.connect_toggled(move |_| {
        if let Some(ui) = weak.upgrade() {
            ui.mode_changed();
        }
    });
    let weak = Rc::downgrade(&ui);
    ui.search.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            ui.start_search();
        }
    });
    for field in [&ui.entry, &ui.country] {
        let weak = Rc::downgrade(&ui);
        field.connect_activate(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.start_search();
            }
        });
        let weak = Rc::downgrade(&ui);
        field.connect_changed(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.reset();
            }
        });
    }
    let owner = RefCell::new(Some(ui.clone()));
    ui.dialog.connect_closed(move |_| {
        owner.borrow_mut().take();
    });
    ui.dialog.present(Some(parent));
    ui.entry.grab_focus();
}

impl AddFriend {
    fn mode_changed(&self) {
        let phone = self.by_phone.is_active();
        self.country.set_visible(phone);
        self.entry.set_input_purpose(if phone {
            gtk::InputPurpose::Phone
        } else {
            gtk::InputPurpose::FreeForm
        });
        self.entry.set_placeholder_text(Some(&if phone {
            t("friend_by_phone")
        } else {
            t("line_id")
        }));
        self.hint.set_text(&t(if phone {
            "friend_phone_hint"
        } else {
            "friend_id_hint"
        }));
        self.entry.set_text("");
        self.reset();
        self.entry.grab_focus();
    }

    /// Drop the shown result and any answer still on its way.
    fn reset(&self) -> u64 {
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        self.search
            .set_sensitive(!self.entry.text().trim().is_empty());
        while let Some(child) = self.result.first_child() {
            self.result.remove(&child);
        }
        turn
    }

    fn start_search(self: &Rc<Self>) {
        // Enter and the button do the same; ignore repeats while searching.
        if !self.search.is_sensitive() {
            return;
        }
        let turn = self.reset();
        self.search.set_sensitive(false);
        self.result.append(
            &gtk::Spinner::builder()
                .spinning(true)
                .width_request(28)
                .height_request(28)
                .halign(gtk::Align::Center)
                .build(),
        );
        let query = json!({
            "by": if self.by_phone.is_active() { "phone" } else { "id" },
            "query": self.entry.text().as_str(),
            "countryCode": self.country.text().as_str(),
        });
        let ui = self.clone();
        glib::spawn_future_local(async move {
            let found = request_result(&ui.state, "search_friend", query).await;
            if ui.turn.get() != turn {
                return;
            }
            ui.reset();
            match found {
                Ok(person) => ui.show_person(&person),
                Err(error) => {
                    ui.show_note(&error_text(&error));
                }
            }
        });
    }

    fn show_note(&self, text: &str) -> gtk::Label {
        let note = gtk::Label::builder()
            .label(text)
            .wrap(true)
            .justify(gtk::Justification::Center)
            .css_classes(["dim-label"])
            .build();
        self.result.append(&note);
        note
    }

    fn show_person(self: &Rc<Self>, person: &Value) {
        let text = |key: &str| person[key].as_str().unwrap_or_default().to_string();
        let (mid, name, avatar_path) = (text("mid"), text("name"), text("avatarPath"));

        let avatar = libadwaita::Avatar::new(96, Some(&name), true);
        self.result.append(&avatar);
        if !avatar_path.is_empty() {
            let (avatar, path) = (avatar.downgrade(), avatar_path.clone());
            glib::spawn_future_local(async move {
                let frames = gio::spawn_blocking(move || {
                    crate::sticker_anim::load_scaled(&path, 192, false)
                })
                .await;
                if let (Some(avatar), Ok(Some(frames))) = (avatar.upgrade(), frames)
                    && let Some(pixbuf) = frames.frames.first().and_then(raw_frame_to_pixbuf)
                {
                    avatar.set_custom_image(Some(&gdk::Texture::for_pixbuf(&pixbuf)));
                }
            });
        }
        self.result.append(
            &gtk::Label::builder()
                .label(&name)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .justify(gtk::Justification::Center)
                .css_classes(["title-2"])
                .build(),
        );
        if text("kind") == "bot" {
            self.show_note(&t("friend_bot"));
        }
        let status = text("statusMessage");
        if !status.trim().is_empty() {
            let status = self.show_note(status.trim());
            status.set_lines(3);
            status.set_ellipsize(gtk::pango::EllipsizeMode::End);
        }

        let button = gtk::Button::builder()
            .halign(gtk::Align::Center)
            .margin_top(6)
            .css_classes(["pill", "suggested-action"])
            .build();
        match text("relation").as_str() {
            "self" => {
                self.show_note(&t("friend_is_self"));
                return;
            }
            "blocked" => {
                self.show_note(&t("friend_is_blocked"));
                return;
            }
            "friend" => {
                self.show_note(&t("friend_already"));
                self.offer_chat(&button, mid, name, avatar_path);
            }
            _ => {
                button.set_label(&t("add_friend"));
                let ui = Rc::downgrade(self);
                button.connect_clicked(move |button| {
                    if let Some(ui) = ui.upgrade() {
                        ui.add(button, mid.clone(), name.clone(), avatar_path.clone());
                    }
                });
            }
        }
        // Leave the focus where it is: a second Enter must not add anyone.
        self.result.append(&button);
    }

    fn add(self: &Rc<Self>, button: &gtk::Button, mid: String, name: String, avatar: String) {
        button.set_sensitive(false);
        let turn = self.turn.get();
        let (ui, button) = (self.clone(), button.clone());
        glib::spawn_future_local(async move {
            let added = request_result(&ui.state, "add_friend", json!({ "mid": mid })).await;
            if ui.turn.get() != turn {
                return;
            }
            remove(&ui.result, &button);
            match added {
                Ok(_) => {
                    ui.show_note(&tf("friend_added", &[("name", &name)]));
                    let chat = gtk::Button::builder()
                        .halign(gtk::Align::Center)
                        .margin_top(6)
                        .css_classes(["pill", "suggested-action"])
                        .build();
                    ui.offer_chat(&chat, mid, name, avatar);
                    ui.result.append(&chat);
                }
                Err(error) => {
                    ui.show_note(&error_text(&error));
                }
            }
        });
    }

    /// Make `button` open the chat and close the friend windows.
    fn offer_chat(&self, button: &gtk::Button, mid: String, name: String, avatar: String) {
        button.set_label(&t("user_profile_send_message"));
        let (state, dialog) = (self.state.clone(), self.dialog.downgrade());
        button.connect_clicked(move |_| {
            if let Some(dialog) = dialog.upgrade() {
                dialog.close();
            }
            let friends = state
                .friends_ui
                .borrow()
                .as_ref()
                .map(|ui| ui.window.clone());
            if let Some(window) = friends {
                window.close();
            }
            let avatar = Some(avatar.clone()).filter(|path| !path.is_empty());
            profile_card::message_user(&state, &mid, &name, avatar);
        });
    }
}

fn remove(parent: &gtk::Box, child: &impl IsA<gtk::Widget>) {
    if child.parent().as_ref() == Some(parent.upcast_ref()) {
        parent.remove(child);
    }
}

/// The sidecar answers with `friend_*` codes for what it recognises.
fn error_text(error: &str) -> String {
    if error.starts_with("friend_") {
        t(error)
    } else {
        tf("friend_search_failed", &[("error", error)])
    }
}

/// Country calling code to start with; the user can change it.
fn default_country_code(language: &str) -> &'static str {
    match language {
        "zh_tw" | "zh-TW" | "zh" => "+886",
        "th" | "thai" => "+66",
        _ => "",
    }
}
