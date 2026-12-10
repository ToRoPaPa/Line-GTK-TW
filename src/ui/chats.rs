use super::*;

pub(super) fn apply_chats(state: &AppState, mut chats: Vec<ChatInfo>, cached: bool) {
    clear_list(&state.chat_list);
    state.chat_avatars.borrow_mut().clear();
    state.chat_previews.borrow_mut().clear();
    state.chat_times.borrow_mut().clear();
    state.chat_unread_badges.borrow_mut().clear();

    for chat in &mut chats {
        if !chat.preview.is_empty() {
            chat.preview = localize_preview(&chat.preview);
        }
    }
    chat_organize::pinned_first(state, &mut chats);

    for chat in &chats {
        let (row, avatar, preview, badge, time) =
            build_chat_row(chat, *state.sidebar_compact.borrow());
        state.chat_times.borrow_mut().insert(chat.mid.clone(), time);
        state
            .chat_avatars
            .borrow_mut()
            .insert(chat.mid.clone(), avatar);
        state
            .chat_previews
            .borrow_mut()
            .insert(chat.mid.clone(), preview);
        state
            .chat_unread_badges
            .borrow_mut()
            .insert(chat.mid.clone(), badge);
        if chat_organize::is_pinned(state, &chat.mid) {
            chat_organize::set_row_pinned(&row, true);
        }
        state.chat_list.append(&row);
    }

    let n = chats.len();
    *state.chats.borrow_mut() = chats;
    chat_organize::refilter(state);

    if n == 0 {
        set_side_state(state, "empty", Some(&crate::i18n::t("no_chats")));
        state.status.set_text(&crate::i18n::t("status_no_chats"));
    } else {
        set_side_state(state, "list", None);
        let n_str = n.to_string();
        let status = if cached {
            crate::i18n::tf("status_chats_cache", &[("n", &n_str)])
        } else {
            crate::i18n::tf("status_chats_latest", &[("n", &n_str)])
        };
        state.status.set_text(&status);
        // After every rebuild, keep the open chat highlighted in the sidebar.
        select_sidebar_chat(state, state.current_chat.borrow().as_deref());
        maybe_restore_last_chat(state);
    }
    refresh_tray_menu(state);
}

pub(super) fn select_sidebar_chat(state: &AppState, mid: Option<&str>) {
    let Some(mid) = mid else {
        return;
    };
    let Some(pos) = state.chats.borrow().iter().position(|c| c.mid == mid) else {
        return;
    };
    if let Some(row) = state.chat_list.row_at_index(pos as i32) {
        state.chat_list.select_row(Some(&row));
        // Scroll it into view without grab_focus(): this runs on every list
        // rebuild/reorder and must not pull focus away from the composer.
        let list = state.chat_list.clone();
        glib::idle_add_local_once(move || scroll_row_into_view(&list, &row));
    }
}

/// The chat row actually drawn under (x, y), found by picking widgets.
///
/// `ListBox::row_at_y` searches GTK's own record of row positions, and with
/// the category filter on that record can stop matching what is on screen
/// after rows are hidden and reordered: a visible row then maps to no row at
/// all and clicking it does nothing until the list is laid out again (for
/// example by changing the filter). Picking uses the drawn widgets instead.
pub(super) fn chat_row_at(list: &gtk::ListBox, x: f64, y: f64) -> Option<gtk::ListBoxRow> {
    let hit = list.pick(x, y, gtk::PickFlags::DEFAULT)?;
    let row = if let Some(row) = hit.downcast_ref::<gtk::ListBoxRow>() {
        row.clone()
    } else {
        hit.ancestor(gtk::ListBoxRow::static_type())
            .and_downcast::<gtk::ListBoxRow>()?
    };
    // Only rows of this list (a popover parented to it is not one).
    (row.parent().as_ref() == Some(list.upcast_ref::<gtk::Widget>())).then_some(row)
}

fn scroll_row_into_view(list: &gtk::ListBox, row: &gtk::ListBoxRow) {
    let Some(scroller) = list
        .ancestor(gtk::ScrolledWindow::static_type())
        .and_downcast::<gtk::ScrolledWindow>()
    else {
        return;
    };
    let Some(bounds) = row.compute_bounds(list) else {
        return;
    };
    let adj = scroller.vadjustment();
    let (top, bottom) = (bounds.y() as f64, (bounds.y() + bounds.height()) as f64);
    if top < adj.value() {
        adj.set_value(top);
    } else if bottom > adj.value() + adj.page_size() {
        adj.set_value(bottom - adj.page_size());
    }
}

/// Ensure a sidebar row exists for this mid (first message from a new friend).
pub(super) fn ensure_chat_visible(state: &AppState, chat: &ChatInfo) {
    if state.chats.borrow().iter().any(|c| c.mid == chat.mid) {
        return;
    }
    upsert_chat_row(state, chat.clone());
}

pub(super) fn upsert_chat_row(state: &AppState, chat: ChatInfo) {
    let mid = chat.mid.clone();
    let existed = state.chats.borrow().iter().any(|c| c.mid == mid);

    if existed {
        let mut newer = false;
        if let Some(cur) = state.chats.borrow_mut().iter_mut().find(|c| c.mid == mid) {
            if !chat.name.is_empty() && chat.name != mid {
                cur.name = chat.name.clone();
            }
            if !chat.kind.is_empty() {
                cur.kind = chat.kind.clone();
            }
            if !chat.preview.is_empty() {
                cur.preview = chat.preview.clone();
            }
            if chat.last_activity > cur.last_activity {
                cur.last_activity = chat.last_activity;
                newer = true;
            }
            if let Some(path) = chat.avatar_path.clone() {
                cur.avatar_path = Some(path);
            }
        }
        if let Some(label) = state.chat_previews.borrow().get(&mid)
            && !chat.preview.is_empty()
        {
            label.set_text(&chat.preview);
        }
        // Promote to top only for new activity; a renamed contact or a new
        // avatar is not a reason to reorder the list.
        if newer {
            promote_chat_to_top(state, &mid);
        }
        // Update name label on the row (first heading label in the row).
        if let Some(pos) = state.chats.borrow().iter().position(|c| c.mid == mid)
            && let Some(row) = state.chat_list.row_at_index(pos as i32)
        {
            update_chat_row_name(&row, &chat.name);
            if let Some(path) = chat.avatar_path.as_deref()
                && std::path::Path::new(path).exists()
                && let Some(img) = state.chat_avatars.borrow().get(&mid).cloned()
            {
                attach_texture_async(img, path.to_string(), 72);
            }
        }
        return;
    }

    let (row, avatar, preview, badge, time) =
        build_chat_row(&chat, *state.sidebar_compact.borrow());
    state.chat_times.borrow_mut().insert(mid.clone(), time);
    state.chat_avatars.borrow_mut().insert(mid.clone(), avatar);
    state
        .chat_previews
        .borrow_mut()
        .insert(mid.clone(), preview);
    state
        .chat_unread_badges
        .borrow_mut()
        .insert(mid.clone(), badge);
    let at = chat_organize::pinned_count(state, None);
    let visible = chat_organize::chat_visible(state, &chat, &state.search_entry.text());
    state.chats.borrow_mut().insert(at, chat);
    state.chat_list.insert(&row, at as i32);
    row.set_visible(visible);
    set_side_state(state, "list", None);
    let n = state.chats.borrow().len();
    state.status.set_text(&crate::i18n::tf(
        "status_chats_live",
        &[("n", &n.to_string())],
    ));
    refresh_tray_menu(state);
}

pub(super) fn promote_chat_to_top(state: &AppState, mid: &str) {
    let pos = {
        let chats = state.chats.borrow();
        chats.iter().position(|c| c.mid == mid)
    };
    let Some(pos) = pos else { return };
    // Pinned chats stay above the rest: others go to the top of the unpinned part.
    let target = if chat_organize::is_pinned(state, mid) {
        0
    } else {
        chat_organize::pinned_count(state, Some(mid))
    };
    if pos == target {
        return;
    }
    {
        let mut chats = state.chats.borrow_mut();
        let chat = chats.remove(pos);
        let len = chats.len();
        chats.insert(target.min(len), chat);
    }
    if let Some(row) = state.chat_list.row_at_index(pos as i32) {
        state.chat_list.remove(&row);
        state.chat_list.insert(&row, target as i32);
        if state.config.borrow().animations {
            row.add_css_class("line-chat-bump");
            let row_c = row.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(340), move || {
                row_c.remove_css_class("line-chat-bump");
            });
        }
    }
    // Keep selection on the open chat after row reorder.
    select_sidebar_chat(state, state.current_chat.borrow().as_deref());
    refresh_tray_menu(state);
}

pub(super) fn update_chat_row_name(row: &gtk::ListBoxRow, name: &str) {
    if name.is_empty() {
        return;
    }
    row.set_tooltip_text(Some(name));
    // row > box > overlay + text_col > top > name label
    let Some(outer) = row.child() else { return };
    let Ok(box_) = outer.downcast::<gtk::Box>() else {
        return;
    };
    let mut child = box_.first_child();
    while let Some(w) = child {
        if w.css_classes().iter().any(|c| c == "line-chat-text")
            && let Ok(inner) = w.clone().downcast::<gtk::Box>()
            && let Some(top) = inner.first_child()
            && let Ok(top_box) = top.downcast::<gtk::Box>()
            && let Some(name_w) = top_box.first_child()
            && let Ok(label) = name_w.downcast::<gtk::Label>()
            && label.css_classes().iter().any(|c| c == "line-chat-name")
        {
            label.set_text(name);
            return;
        }
        child = w.next_sibling();
    }
}

pub(super) fn maybe_restore_last_chat(state: &AppState) {
    if *state.restored_last_chat.borrow() {
        return;
    }
    if state.current_chat.borrow().is_some() {
        *state.restored_last_chat.borrow_mut() = true;
        return;
    }
    if !*state.session_ready.borrow() {
        return;
    }
    let last = state.config.borrow().last_chat_mid.clone();
    if last.is_empty() {
        *state.restored_last_chat.borrow_mut() = true;
        return;
    }
    let chats = state.chats.borrow();
    let Some(chat) = chats.iter().find(|c| c.mid == last).cloned() else {
        return; // keep trying until the mid appears in a later refresh
    };
    drop(chats);
    *state.restored_last_chat.borrow_mut() = true;
    open_chat(state, &chat);
    select_sidebar_chat(state, Some(chat.mid.as_str()));
}

pub(super) fn build_chat_row(
    chat: &ChatInfo,
    compact: bool,
) -> (
    gtk::ListBoxRow,
    gtk::Picture,
    gtk::Label,
    gtk::Label,
    gtk::Label,
) {
    let row = gtk::ListBoxRow::new();
    row.set_tooltip_text(Some(&chat.name));
    let box_ = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(if compact { 0 } else { 12 })
        .margin_start(if compact { 0 } else { 8 })
        .margin_end(if compact { 0 } else { 8 })
        .margin_top(8)
        .margin_bottom(8)
        .hexpand(!compact)
        .halign(if compact {
            gtk::Align::Center
        } else {
            gtk::Align::Fill
        })
        .css_classes(["line-chat-row"])
        .build();

    let avatar_px = if compact {
        AVATAR_COMPACT_PX
    } else {
        AVATAR_CHAT_PX
    };
    let avatar_frame = gtk::Box::builder()
        .width_request(avatar_px)
        .height_request(avatar_px)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .css_classes(["line-avatar-frame"])
        .build();
    let avatar = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Cover)
        .can_shrink(true)
        .width_request(avatar_px)
        .height_request(avatar_px)
        .css_classes(["line-avatar"])
        .build();
    if let Some(path) = chat.avatar_path.as_deref()
        && std::path::Path::new(path).exists()
    {
        attach_texture_async(avatar.clone(), path.to_string(), avatar_px * 2);
    }
    avatar_frame.append(&avatar);

    let avatar_overlay = gtk::Overlay::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .css_classes(["line-avatar-overlay"])
        .build();
    avatar_overlay.set_child(Some(&avatar_frame));

    // Full sidebar: badge under the time (LINE style). Compact sidebar has no
    // text column, so the badge stays on the avatar there.
    let badge = gtk::Label::builder()
        .label(if chat.unread > 0 {
            chat.unread.to_string()
        } else {
            String::new()
        })
        .css_classes(if compact {
            vec!["line-unread", "line-unread-overlay"]
        } else {
            vec!["line-unread"]
        })
        .halign(gtk::Align::End)
        .valign(if compact {
            gtk::Align::End
        } else {
            gtk::Align::Start
        })
        .visible(chat.unread > 0)
        .build();
    if compact {
        avatar_overlay.add_overlay(&badge);
    }

    let text_col = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .visible(!compact)
        .css_classes(["line-chat-text"])
        .build();

    let top = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .build();
    let name = gtk::Label::builder()
        .label(&chat.name)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["line-chat-name"])
        .build();
    let time = gtk::Label::builder()
        .label(format_activity(chat.last_activity))
        .halign(gtk::Align::End)
        .css_classes(["dim-label", "caption"])
        .build();
    top.append(&name);

    let bottom = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .build();
    let preview_text = if chat.preview.is_empty() {
        if chat.last_activity > 0 {
            crate::i18n::t("loading_last")
        } else {
            crate::i18n::t("no_recent")
        }
    } else {
        localize_preview(&chat.preview)
    };
    let preview = gtk::Label::builder()
        .label(&preview_text)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["line-chat-preview"])
        .build();
    // A multi-line message must stay one line here; otherwise each line is
    // ellipsized on its own and the row grows. Every setter goes through this.
    preview.set_text(&one_line(&preview_text));
    preview.connect_label_notify(|label| {
        let text = label.text();
        if text.contains(['\n', '\r', '\t']) {
            label.set_text(&one_line(&text));
        }
    });
    bottom.append(&preview);

    text_col.append(&top);
    text_col.append(&bottom);
    box_.append(&avatar_overlay);
    box_.append(&text_col);
    if !compact {
        let meta_col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::End)
            .build();
        meta_col.append(&time);
        meta_col.append(&badge);
        box_.append(&meta_col);
    }
    row.set_child(Some(&box_));
    (row, avatar, preview, badge, time)
}

/// Update a chat row's time label after new activity.
pub(super) fn set_chat_time(state: &AppState, mid: &str, ts: i64) {
    if let Some(label) = state.chat_times.borrow().get(mid) {
        label.set_text(&format_activity(ts));
    }
}

/// Chat list time, LINE style: today -> clock time, yesterday -> "Yesterday",
/// within the past week -> weekday, older -> date (year added if not this year).
pub(super) fn format_activity(ts: i64) -> String {
    use chrono::Datelike;
    if ts <= 0 {
        return String::new();
    }
    let secs = if ts > 1_000_000_000_000 {
        ts / 1000
    } else {
        ts
    };
    let Some(dt) = chrono::DateTime::from_timestamp(secs, 0) else {
        return String::new();
    };
    let dt = dt.with_timezone(&chrono::Local);
    let today = chrono::Local::now().date_naive();
    let days = (today - dt.date_naive()).num_days();
    if days <= 0 {
        format_clock(&dt)
    } else if days == 1 {
        crate::i18n::t("day_yesterday")
    } else if days < 7 {
        crate::i18n::t(&format!("weekday_{}", dt.weekday().num_days_from_monday()))
    } else if dt.year() == today.year() {
        dt.format("%-m/%-d").to_string()
    } else {
        dt.format("%Y/%-m/%-d").to_string()
    }
}

pub(super) fn clear_list(list: &gtk::ListBox) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
}

pub(super) fn msg_id_le(a: &str, b: &str) -> bool {
    match (a.parse::<u128>(), b.parse::<u128>()) {
        (Ok(x), Ok(y)) => x <= y,
        _ => a <= b,
    }
}

pub(super) fn mark_chat_read(state: &AppState, chat_mid: &str) {
    if !state.config.borrow().auto_mark_read {
        return;
    }
    let Some(last_id) = state.last_incoming_id.borrow().clone() else {
        return;
    };
    if last_id.is_empty() {
        return;
    }
    let _ = state.sidecar.mark_read(chat_mid, &last_id);
}

/// The open chat counts as read once it is really on screen: the window is
/// active and the thread is at its latest message. Messages that arrived
/// while the window was in the background, or while scrolled up, stayed
/// unread until another chat was opened; this clears them as soon as the
/// user comes back to the window or scrolls down.
pub(super) fn read_open_chat_if_seen(state: &AppState) {
    let Some(mid) = state.current_chat.borrow().clone() else {
        return;
    };
    if !state.window.is_active() || !*state.stick_bottom.borrow() {
        return;
    }
    let unread = state
        .chats
        .borrow()
        .iter()
        .find(|c| c.mid == mid)
        .map(|c| c.unread)
        .unwrap_or(0);
    if unread <= 0 {
        return;
    }
    mark_chat_read(state, &mid);
    clear_unread_badge(state, &mid);
}

pub(super) fn clear_unread_badge(state: &AppState, chat_mid: &str) {
    if let Some(chat) = state
        .chats
        .borrow_mut()
        .iter_mut()
        .find(|c| c.mid == chat_mid)
    {
        chat.unread = 0;
    }
    if let Some(badge) = state.chat_unread_badges.borrow().get(chat_mid) {
        badge.set_text("");
        badge.set_visible(false);
    }
    if state.current_chat.borrow().as_deref() == Some(chat_mid) {
        state
            .chat_subtitle
            .set_text(&crate::i18n::t("conversation"));
    }
    refresh_tray_menu(state);
}

pub(super) fn bump_unread(state: &AppState, chat_mid: &str) {
    let n = if let Some(chat) = state
        .chats
        .borrow_mut()
        .iter_mut()
        .find(|c| c.mid == chat_mid)
    {
        chat.unread = chat.unread.saturating_add(1);
        chat.unread
    } else {
        1
    };
    if let Some(badge) = state.chat_unread_badges.borrow().get(chat_mid) {
        badge.set_text(&n.to_string());
        badge.set_visible(true);
    }
    refresh_tray_menu(state);
}

pub(super) fn update_mute_btn(state: &AppState, muted: bool) {
    if muted {
        state.mute_btn.set_icon_name("audio-volume-muted-symbolic");
        state
            .mute_btn
            .set_tooltip_text(Some(&crate::i18n::t("unmute_chat")));
    } else {
        state.mute_btn.set_icon_name("audio-volume-high-symbolic");
        state
            .mute_btn
            .set_tooltip_text(Some(&crate::i18n::t("mute_chat")));
    }
}

pub(super) fn toggle_chat_mute(state: &AppState) {
    let Some(mid) = state.current_chat.borrow().clone() else {
        return;
    };
    if !mid.starts_with('u') {
        toast(state, &crate::i18n::t("mute_dm_only"));
        return;
    }
    let currently = state
        .chats
        .borrow()
        .iter()
        .find(|c| c.mid == mid)
        .map(|c| c.muted)
        .unwrap_or(false);
    let next = !currently;
    match state.sidecar.mute_chat(&mid, next) {
        Ok(_) => {
            if let Some(chat) = state.chats.borrow_mut().iter_mut().find(|c| c.mid == mid) {
                chat.muted = next;
            }
            update_mute_btn(state, next);
        }
        Err(e) => toast(
            state,
            &crate::i18n::tf("mute_failed", &[("error", &e.to_string())]),
        ),
    }
}

/// Group chats (c…) and rooms (r…) show a reader count; 1:1 shows "Read".
pub(super) fn is_group_mid(mid: &str) -> bool {
    mid.starts_with('c') || mid.starts_with('r')
}

/// How many members (excluding us) have read up to `message_id`.
pub(super) fn read_count(state: &AppState, chat_mid: &str, message_id: &str) -> usize {
    if message_id.is_empty() {
        return 0;
    }
    state
        .read_by
        .borrow()
        .get(chat_mid)
        .map(|readers| {
            readers
                .values()
                .filter(|upto| msg_id_le(message_id, upto))
                .count()
        })
        .unwrap_or(0)
}

/// Remember that `user_mid` read up to `message_id`; returns true if it advanced.
pub(super) fn record_peer_read(
    state: &AppState,
    chat_mid: &str,
    user_mid: &str,
    message_id: &str,
) -> bool {
    if chat_mid.is_empty() || message_id.is_empty() {
        return false;
    }
    // In 1:1 chats the reader is the peer, whose mid is the chat mid.
    let reader = if user_mid.is_empty() {
        chat_mid
    } else {
        user_mid
    };
    if state.self_mid.borrow().as_deref() == Some(reader) {
        return false; // our own reads synced from another device
    }
    let mut all = state.read_by.borrow_mut();
    let readers = all.entry(chat_mid.to_string()).or_default();
    match readers.get(reader) {
        Some(prev) if msg_id_le(message_id, prev) => false,
        _ => {
            readers.insert(reader.to_string(), message_id.to_string());
            true
        }
    }
}

pub(super) fn refresh_read_labels(state: &AppState, chat_mid: &str) {
    if state.current_chat.borrow().as_deref() != Some(chat_mid) {
        return;
    }
    let group = is_group_mid(chat_mid);
    for (id, label) in state.receipt_slots.borrow().iter() {
        let count = read_count(state, chat_mid, id);
        if count == 0 {
            continue;
        }
        label.set_text(&read_label_text(count, group));
        label.set_visible(true);
    }
}

pub(super) fn apply_peer_read(state: &AppState, chat_mid: &str, user_mid: &str, message_id: &str) {
    if record_peer_read(state, chat_mid, user_mid, message_id) {
        refresh_read_labels(state, chat_mid);
    }
}

/// Collapse line breaks and runs of whitespace into single spaces.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
