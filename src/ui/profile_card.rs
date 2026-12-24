//! Profile card: a small dialog with someone's avatar, name, status message
//! and a button to message them. Opened from the chat header, group message
//! avatars and names, the chat list menu, and our own avatar.
//!
//! Based on WindyWin/Line-GTK's user profile card (src/ui/user_profile.rs in
//! TangerineNightmare/line-gtk-super), reduced to the card itself.

use super::*;

struct Card {
    mid: String,
    dialog: libadwaita::Dialog,
    avatar: libadwaita::Avatar,
    name: gtk::Label,
    original: gtk::Label,
    status: gtk::Label,
}

thread_local! {
    static OPEN: RefCell<Option<Card>> = const { RefCell::new(None) };
}

/// Open the card for a user; `name` shows until the profile arrives.
pub(super) fn open(state: &AppState, mid: &str, name: &str) {
    if !mid.starts_with('u') {
        return;
    }
    OPEN.with(|c| {
        if let Some(card) = c.borrow_mut().take() {
            card.dialog.close();
        }
    });
    let avatar = libadwaita::Avatar::new(112, Some(name), true);
    let name_label = gtk::Label::builder()
        .label(name)
        .wrap(true)
        .justify(gtk::Justification::Center)
        .selectable(true)
        .css_classes(["title-2"])
        .build();
    let original = gtk::Label::builder()
        .wrap(true)
        .visible(false)
        .css_classes(["caption", "dim-label"])
        .build();
    let status = gtk::Label::builder()
        .label(crate::i18n::t("user_profile_loading"))
        .wrap(true)
        .justify(gtk::Justification::Center)
        .selectable(true)
        .css_classes(["dim-label"])
        .build();
    let is_self = state.self_mid.borrow().as_deref() == Some(mid);
    let message = gtk::Button::builder()
        .label(crate::i18n::t("user_profile_send_message"))
        .halign(gtk::Align::Center)
        .css_classes(["pill", "suggested-action"])
        .visible(!is_self)
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .margin_start(24)
        .margin_end(24)
        .margin_top(8)
        .margin_bottom(24)
        .build();
    content.append(&avatar);
    content.append(&name_label);
    content.append(&original);
    content.append(&status);
    content.append(&message);
    let toolbar = libadwaita::ToolbarView::new();
    toolbar.add_top_bar(&libadwaita::HeaderBar::builder().show_title(false).build());
    toolbar.set_content(Some(&content));
    let dialog = libadwaita::Dialog::builder()
        .content_width(340)
        .child(&toolbar)
        .build();

    let (s, m, n) = (state.clone(), mid.to_string(), name.to_string());
    let d = dialog.clone();
    message.connect_clicked(move |_| {
        d.close();
        message_user(&s, &m, &n, None);
    });
    dialog.connect_closed(|_| {
        OPEN.with(|c| c.borrow_mut().take());
    });
    dialog.present(Some(&state.window));
    // A selectable label that gets the initial focus has all its text
    // selected; start on the button (or nowhere, on our own card) instead.
    {
        let (d, m, labels) = (
            dialog.clone(),
            message.clone(),
            [name_label.clone(), status.clone()],
        );
        glib::idle_add_local_once(move || {
            if m.is_visible() {
                m.grab_focus();
            } else {
                d.set_focus(None::<&gtk::Widget>);
            }
            for label in labels {
                label.select_region(0, 0);
            }
        });
    }

    OPEN.with(|c| {
        *c.borrow_mut() = Some(Card {
            mid: mid.to_string(),
            dialog,
            avatar,
            name: name_label,
            original,
            status,
        })
    });
    if let Ok(id) = state.sidecar.user_profile(mid) {
        state.pending.borrow_mut().insert(
            id,
            Pending::UserProfile {
                mid: mid.to_string(),
            },
        );
    }
}

/// Open the chat with this user, adding it to the list if there is none yet.
pub(super) fn message_user(state: &AppState, mid: &str, name: &str, avatar_path: Option<String>) {
    let chat = state.chats.borrow().iter().find(|c| c.mid == mid).cloned();
    let chat = chat.unwrap_or_else(|| {
        let chat = ChatInfo {
            mid: mid.to_string(),
            name: name.to_string(),
            kind: "dm".into(),
            avatar_path,
            last_activity: 0,
            unread: 0,
            preview: String::new(),
            muted: false,
        };
        upsert_chat_row(state, chat.clone());
        chat
    });
    present_main_window(state);
    open_chat(state, &chat);
}

/// The profile arrived: fill the open card.
pub(super) fn fill(mid: &str, result: &serde_json::Value) {
    let text = |k: &str| {
        result
            .get(k)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    OPEN.with(|c| {
        let card = c.borrow();
        let Some(card) = card.as_ref().filter(|card| card.mid == mid) else {
            return;
        };
        let name = text("name");
        if !name.is_empty() {
            card.name.set_text(&name);
            card.avatar.set_text(Some(&name));
        }
        let original = text("originalName");
        card.original.set_visible(!original.is_empty());
        card.original.set_text(&crate::i18n::tf(
            "user_profile_original_name",
            &[("name", &original)],
        ));
        let status = text("statusMessage");
        card.status.set_visible(!status.is_empty());
        card.status.set_text(&status);
        let path = text("avatarPath");
        if !path.is_empty()
            && crate::sticker_anim::safe_image_info(&path).is_some()
            && let Ok(texture) = gdk::Texture::from_filename(&path)
        {
            card.avatar.set_custom_image(Some(&texture));
        }
    });
}

pub(super) fn failed(mid: &str) {
    OPEN.with(|c| {
        if let Some(card) = c.borrow().as_ref().filter(|card| card.mid == mid) {
            card.status
                .set_text(&crate::i18n::t("user_profile_unavailable"));
        }
    });
}

/// Make a widget open the card for `mid` on click.
pub(super) fn link(state: &AppState, widget: &impl IsA<gtk::Widget>, mid: &str, name: &str) {
    widget.set_cursor_from_name(Some("pointer"));
    let click = gtk::GestureClick::new();
    let (s, m, n) = (state.clone(), mid.to_string(), name.to_string());
    click.connect_released(move |_, _, _, _| open(&s, &m, &n));
    widget.add_controller(click);
}

/// The chat header and our own avatar open cards too.
pub(super) fn wire(state: &AppState) {
    state.chat_title.set_cursor_from_name(Some("pointer"));
    let click = gtk::GestureClick::new();
    let s = state.clone();
    click.connect_released(move |_, _, _, _| {
        let Some(mid) = s.current_chat.borrow().clone() else {
            return;
        };
        let name = s.chat_title.text().to_string();
        open(&s, &mid, &name);
    });
    state.chat_title.add_controller(click);

    state.profile_avatar.set_cursor_from_name(Some("pointer"));
    let click = gtk::GestureClick::new();
    let s = state.clone();
    click.connect_released(move |_, _, _, _| {
        let Some(mid) = s.self_mid.borrow().clone() else {
            return;
        };
        let name = s
            .profile_avatar
            .tooltip_text()
            .map(|t| t.to_string())
            .unwrap_or_default();
        open(&s, &mid, &name);
    });
    state.profile_avatar.add_controller(click);
}
