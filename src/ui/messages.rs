use super::*;

pub(super) fn message_list_fingerprint(messages: &[MessageInfo]) -> (usize, String, String) {
    use std::hash::{Hash, Hasher};
    let first = messages.first().map(|m| m.id.clone()).unwrap_or_default();
    // Content too, not just ids: an unsent or edited message keeps its id.
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for m in messages {
        (&m.id, &m.text, m.unsent, m.undecryptable).hash(&mut hasher);
    }
    let last = format!(
        "{}#{:x}",
        messages.last().map(|m| m.id.as_str()).unwrap_or_default(),
        hasher.finish()
    );
    (messages.len(), first, last)
}

pub(super) fn same_message_list(
    state: &AppState,
    chat_mid: &str,
    messages: &[MessageInfo],
) -> bool {
    let (len, first, last) = message_list_fingerprint(messages);
    matches!(
        state.msg_list_fp.borrow().as_ref(),
        Some((mid, l, f, la)) if mid == chat_mid && *l == len && f == &first && la == &last
    )
}

pub(super) fn apply_messages(state: &AppState, mut messages: Vec<MessageInfo>) {
    keep_live_messages(state, &mut messages);
    clear_messages(state);
    state.media_queue.borrow_mut().clear();
    *state.stick_bottom.borrow_mut() = true;
    messages.sort_by_key(|m| m.created_time);
    if let Some(mid) = state.current_chat.borrow().clone() {
        let (len, first, last) = message_list_fingerprint(&messages);
        *state.msg_list_fp.borrow_mut() = Some((mid, len, first, last));
    } else {
        *state.msg_list_fp.borrow_mut() = None;
    }
    if messages.is_empty() {
        set_msg_state(state, "empty", Some(&crate::i18n::t("no_messages")));
        state.chat_subtitle.set_text(&crate::i18n::t("empty"));
        return;
    }

    // Append in idle chunks so image-heavy threads don't freeze the window.
    let total = messages.len();
    set_msg_state(state, "list", None);
    state.chat_subtitle.set_text(&crate::i18n::tf(
        "messages_count",
        &[("n", &total.to_string())],
    ));

    let last_incoming = messages
        .iter()
        .rev()
        .find(|m| !m.mine)
        .map(|m| m.id.clone());
    if let Some(id) = last_incoming.clone() {
        *state.last_incoming_id.borrow_mut() = Some(id);
    }

    let chat_mid = state.current_chat.borrow().clone();
    let state_c = state.clone();
    let batch = Rc::new(RefCell::new(messages));
    glib::idle_add_local(move || {
        let mut left = batch.borrow_mut();
        let take = left.len().min(14);
        if take == 0 {
            pin_messages_to_latest(&state_c);
            if let Some(mid) = chat_mid.as_deref() {
                mark_chat_read(&state_c, mid);
                clear_unread_badge(&state_c, mid);
            }
            return glib::ControlFlow::Break;
        }
        let chunk: Vec<_> = left.drain(0..take).collect();
        drop(left);
        for msg in &chunk {
            append_message(&state_c, msg, false);
        }
        // Stay on the latest message while rows are still being inserted.
        scroll_messages_to_end(&state_c);
        glib::ControlFlow::Continue
    });
}

/// Re-add live rows that a freshly fetched list doesn't have yet. A fetch
/// started before a send (slow network right after a reconnect, for example)
/// would otherwise redraw the thread without the message just sent. Live rows
/// older than the newest fetched message were dropped on the server side
/// (unsent, or the list is newer), so they are not kept. Sending placeholders
/// are not re-added either: the rows are appended in idle chunks, and a send
/// that finishes in between would leave the placeholder behind for good.
fn keep_live_messages(state: &AppState, messages: &mut Vec<MessageInfo>) {
    let fetched: HashSet<&str> = messages.iter().map(|m| m.id.as_str()).collect();
    let newest = messages.iter().map(|m| m.created_time).max().unwrap_or(0);
    let mut live = state.live_msgs.borrow_mut();
    live.retain(|m| {
        !m.id.starts_with("pending-")
            && !fetched.contains(m.id.as_str())
            && m.created_time >= newest
    });
    messages.extend(live.iter().cloned());
}

/// Ask for the page of history before the oldest message shown. One request
/// at a time; stops once the server has nothing older.
pub(super) fn request_older_messages(state: &AppState) {
    if *state.older_loading.borrow() || *state.older_exhausted.borrow() {
        return;
    }
    let Some(chat_mid) = state.current_chat.borrow().clone() else {
        return;
    };
    let Some((before_id, before_time)) = state.oldest_loaded.borrow().clone() else {
        return;
    };
    if let Ok(id) = state
        .sidecar
        .fetch_older_messages(&chat_mid, &before_id, before_time, 40)
    {
        *state.older_loading.borrow_mut() = true;
        state
            .pending
            .borrow_mut()
            .insert(id, Pending::FetchOlder { chat_mid });
    }
}

/// Put a page of older history above the thread. Rows are built with the
/// normal append path (day separators, sender grouping), then moved to the
/// top; the list view keeps the visible rows in place.
pub(super) fn prepend_older_messages(state: &AppState, mut messages: Vec<MessageInfo>) {
    *state.older_loading.borrow_mut() = false;
    messages.retain(|m| !state.seen_msg_ids.borrow().contains(&m.id));
    if messages.is_empty() {
        *state.older_exhausted.borrow_mut() = true;
        return;
    }
    messages.sort_by_key(|m| m.created_time);
    let first_shown_day = state
        .oldest_loaded
        .borrow()
        .as_ref()
        .map(|(_, t)| day_key(*t));
    let saved_day = state.last_msg_day.borrow_mut().take();
    let saved_sender = state.last_sender.borrow_mut().take();
    let before = state.message_list.n_items();
    for msg in &messages {
        append_message(state, msg, false);
    }
    let added = state.message_list.n_items() - before;
    let last_new_day = state.last_msg_day.borrow().clone();
    *state.last_msg_day.borrow_mut() = saved_day;
    *state.last_sender.borrow_mut() = saved_sender;
    state.message_list.move_last_to_front(added);
    // The page ends on the day the thread started with: drop the thread's
    // own separator for that day, now right below the new rows.
    if last_new_day.is_some()
        && last_new_day == first_shown_day
        && let Some(sep) = state.message_list.row_with_class(added, "line-day-sep-row")
    {
        state.message_list.remove(&sep);
    }
}

/// Snapshot of a shown message, for the quote in our own reply.
pub(super) fn reply_info_of(msg: &MessageInfo) -> ReplyInfo {
    ReplyInfo {
        message_id: msg.id.clone(),
        text: Some(msg.text.clone()),
        from: msg.from.clone(),
        mine: msg.mine,
        content_type: msg.content_type.clone(),
        sender_name: msg.sender_name.clone().unwrap_or_default(),
        unsent: msg.unsent,
    }
}

fn reply_name(state: &AppState, reply: &ReplyInfo) -> String {
    if reply.mine {
        return crate::i18n::t("you");
    }
    if !reply.sender_name.is_empty() {
        return reply.sender_name.clone();
    }
    let chat = state.current_chat.borrow().clone().unwrap_or_default();
    let mid = if is_group_mid(&chat) {
        reply.from.clone()
    } else {
        chat
    };
    let name = peer_display_name(state, &mid);
    if name.is_empty() || name == mid {
        crate::i18n::t("they")
    } else {
        name
    }
}

/// One line describing the quoted message.
fn reply_snippet(reply: &ReplyInfo) -> String {
    if reply.unsent {
        return crate::i18n::t("reply_unsent");
    }
    let Some(text) = reply.text.as_deref() else {
        return crate::i18n::t("reply_original");
    };
    let key = match reply.content_type.to_ascii_uppercase().as_str() {
        "IMAGE" => Some("preview_photo"),
        "VIDEO" => Some("preview_video"),
        "STICKER" => Some("preview_sticker"),
        "AUDIO" => Some("voice_message"),
        "FILE" => Some("preview_file"),
        _ => None,
    };
    let line = text.lines().map(str::trim).find(|l| !l.is_empty());
    match (key, line) {
        (Some(key), _) => crate::i18n::t(key),
        (None, Some(line)) => line.chars().take(120).collect(),
        (None, None) => crate::i18n::t("reply_original"),
    }
}

/// Start replying to `msg`: show the bar above the composer.
pub(super) fn start_reply(state: &AppState, msg: &MessageInfo) {
    let info = reply_info_of(msg);
    state.reply_title.set_text(&crate::i18n::tf(
        "reply_to",
        &[("name", &reply_name(state, &info))],
    ));
    state.reply_snippet.set_text(&reply_snippet(&info));
    *state.replying_to.borrow_mut() = Some(msg.clone());
    state.reply_revealer.set_reveal_child(true);
    state.composer.view.grab_focus();
}

pub(super) fn cancel_reply(state: &AppState) {
    *state.replying_to.borrow_mut() = None;
    state.reply_revealer.set_reveal_child(false);
}

/// The quote at the top of a reply bubble; clicking it shows the original.
fn reply_quote(state: &AppState, reply: &ReplyInfo) -> gtk::Box {
    let quote = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .css_classes(["line-reply-quote"])
        .build();
    quote.append(
        &gtk::Label::builder()
            .label(reply_name(state, reply))
            .xalign(0.0)
            .css_classes(["line-reply-quote-name"])
            .build(),
    );
    quote.append(
        &gtk::Label::builder()
            .label(reply_snippet(reply))
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(40)
            .single_line_mode(true)
            .css_classes(["line-reply-quote-text"])
            .build(),
    );
    quote.set_cursor_from_name(Some("pointer"));
    let click = gtk::GestureClick::new();
    let (state, id) = (state.clone(), reply.message_id.clone());
    click.connect_released(move |_, _, _, _| jump_to_message(&state, &id));
    quote.add_controller(click);
    quote
}

/// Scroll to a loaded message and flash it.
pub(super) fn jump_to_message(state: &AppState, message_id: &str) {
    let row = state
        .msg_rows
        .borrow()
        .get(message_id)
        .map(|(row, _)| row.clone());
    let Some(row) = row else {
        toast(state, &crate::i18n::t("reply_not_loaded"));
        return;
    };
    *state.stick_bottom.borrow_mut() = false;
    if state.message_list.scroll_to_widget(&row) {
        row.add_css_class("line-msg-highlight");
        glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
            row.remove_css_class("line-msg-highlight");
        });
    }
}

/// LINE's standard reactions in the order the apps' picker shows them, with
/// the closest emoji to each face. OMG is no longer offered by the apps but
/// still arrives from older clients, so it is shown and never picked.
const REACTIONS: [(&str, &str); 6] = [
    ("NICE", "👍"),
    ("AMAZING", "🥹"),
    ("LOVE", "😍"),
    ("FUN", "😆"),
    ("SAD", "😢"),
    ("OMG", "😱"),
];
const PICKER_REACTIONS: usize = 5;

fn my_reaction(state: &AppState, message_id: &str) -> Option<String> {
    let me = state.self_mid.borrow().clone()?;
    state
        .msg_reactions
        .borrow()
        .get(message_id)?
        .iter()
        .find(|r| r.from == me)
        .map(|r| r.kind.clone())
}

/// Chips under a message: one per reaction kind with its count; hover for
/// who reacted, click to set or clear ours.
fn render_reactions(state: &AppState, message_id: &str) {
    let Some(slot) = state.reaction_slots.borrow().get(message_id).cloned() else {
        return;
    };
    while let Some(child) = slot.first_child() {
        slot.remove(&child);
    }
    let reactions = state
        .msg_reactions
        .borrow()
        .get(message_id)
        .cloned()
        .unwrap_or_default();
    let mine = my_reaction(state, message_id);
    for (kind, emoji) in REACTIONS {
        let who: Vec<&crate::protocol::Reaction> =
            reactions.iter().filter(|r| r.kind == kind).collect();
        if who.is_empty() {
            continue;
        }
        let names: Vec<String> = who
            .iter()
            .map(|r| {
                if state.self_mid.borrow().as_deref() == Some(r.from.as_str()) {
                    crate::i18n::t("you")
                } else {
                    let n = peer_display_name(state, &r.from);
                    if n == r.from {
                        crate::i18n::t("they")
                    } else {
                        n
                    }
                }
            })
            .collect();
        // One reaction shows just the face, as in the LINE apps.
        let label = if who.len() > 1 {
            format!("{emoji} {}", who.len())
        } else {
            emoji.to_string()
        };
        let chip = gtk::Button::builder()
            .label(label)
            .tooltip_text(names.join("、"))
            .css_classes(["flat", "line-reaction-chip"])
            .build();
        if mine.as_deref() == Some(kind) {
            chip.add_css_class("line-reaction-mine");
        }
        let (state_c, id) = (state.clone(), message_id.to_string());
        chip.connect_clicked(move |_| toggle_reaction(&state_c, &id, kind));
        slot.append(&chip);
    }
    slot.set_visible(slot.first_child().is_some());
}

/// Set our reaction to `kind`, or clear it when it already is `kind`.
pub(super) fn toggle_reaction(state: &AppState, message_id: &str, kind: &str) {
    let Some(chat) = state.current_chat.borrow().clone() else {
        return;
    };
    let next = (my_reaction(state, message_id).as_deref() != Some(kind)).then_some(kind);
    match state.sidecar.react(&chat, message_id, next) {
        Ok(id) => {
            state.pending.borrow_mut().insert(id, Pending::React);
        }
        Err(e) => toast(
            state,
            &crate::i18n::tf("reaction_failed", &[("error", &e.to_string())]),
        ),
    }
}

/// A reaction was added, changed or removed.
pub(super) fn apply_reaction(state: &AppState, message_id: &str, from: &str, kind: Option<&str>) {
    {
        let mut all = state.msg_reactions.borrow_mut();
        let Some(list) = all.get_mut(message_id) else {
            return;
        };
        list.retain(|r| r.from != from);
        if let Some(kind) = kind {
            list.push(crate::protocol::Reaction {
                kind: kind.to_string(),
                from: from.to_string(),
            });
        }
    }
    render_reactions(state, message_id);
}

/// A received location: title, address and a link to open it on a map.
/// Nothing is fetched until the link is clicked. Based on
/// yu88569/Line-yux@ee3aab1 as ported in TangerineNightmare/line-gtk-super.
fn append_location_card(bubble: &gtk::Box, location: &crate::protocol::LocationInfo) {
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .width_request(220)
        .css_classes(["line-flex-card"])
        .build();
    let title = if location.title.is_empty() {
        crate::i18n::t("location")
    } else {
        location.title.clone()
    };
    card.append(
        &gtk::Label::builder()
            .label(format!("📍 {title}"))
            .xalign(0.0)
            .wrap(true)
            .css_classes(["heading"])
            .build(),
    );
    if !location.address.is_empty() {
        card.append(
            &gtk::Label::builder()
                .label(&location.address)
                .xalign(0.0)
                .wrap(true)
                .selectable(true)
                .css_classes(["caption"])
                .build(),
        );
    }
    let url = format!(
        "https://www.google.com/maps/search/?api=1&query={:.6},{:.6}",
        location.latitude, location.longitude
    );
    let open = gtk::Button::builder()
        .label(crate::i18n::t("location_open_map"))
        .halign(gtk::Align::Start)
        .tooltip_text(&url)
        .css_classes(["flat"])
        .build();
    open.connect_clicked(move |_| open_uri(&url));
    card.append(&open);
    bubble.append(&card);
}

/// LINE only lets a sender unsend within 24 hours.
const UNSEND_WINDOW_MS: i64 = 24 * 60 * 60 * 1000;

fn unsent_label(note: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(note)
        .halign(gtk::Align::Center)
        .css_classes(["line-day-sep", "line-unsent"])
        .build()
}

fn unsent_row(note: &str) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::builder()
        .selectable(false)
        .activatable(false)
        .css_classes(["line-day-sep-row"])
        .build();
    row.set_child(Some(&unsent_label(note)));
    row
}

/// Who to name in the notice for someone else's unsent message.
fn unsent_name(state: &AppState, msg: &MessageInfo) -> Option<String> {
    if msg.mine {
        return None;
    }
    let chat = state.current_chat.borrow().clone().unwrap_or_default();
    if is_group_mid(&chat) {
        return msg.sender_name.clone().filter(|n| !n.is_empty());
    }
    let name = peer_display_name(state, &chat);
    (name != chat).then_some(name)
}

/// "你已收回訊息" / "{name}已收回訊息", like the LINE apps.
pub(super) fn unsent_note(mine: bool, name: Option<&str>) -> String {
    match (mine, name) {
        (true, _) => crate::i18n::t("unsent_by_you"),
        (false, Some(name)) if !name.is_empty() => crate::i18n::tf("unsent_by", &[("name", name)]),
        _ => crate::i18n::t("unsent_by_them"),
    }
}

/// Replace a message in the open thread with the unsent notice (an empty
/// note removes the row: unsent silently), and keep it that way if a stale
/// list shows the message again this session.
pub(super) fn mark_message_unsent(state: &AppState, message_id: &str, note: &str) {
    state
        .unsent_notes
        .borrow_mut()
        .insert(message_id.to_string(), note.to_string());
    state.live_msgs.borrow_mut().retain(|m| m.id != message_id);
    state.receipt_slots.borrow_mut().remove(message_id);
    state.media_slots.borrow_mut().remove(message_id);
    state.media_msgs.borrow_mut().remove(message_id);
    let row = state.msg_rows.borrow_mut().remove(message_id);
    if let Some((row, _)) = row {
        if note.is_empty() {
            state.message_list.remove(&row);
            return;
        }
        row.set_css_classes(&["line-day-sep-row"]);
        row.set_selectable(false);
        row.set_activatable(false);
        row.set_child(Some(&unsent_label(note)));
    }
}

/// Right-click menu on a message: copy its text, unsend our own.
fn attach_message_menu(state: &AppState, widget: &gtk::Box, msg: &MessageInfo) {
    if !msg.id.chars().all(|c| c.is_ascii_digit()) {
        return;
    }
    let click = gtk::GestureClick::builder()
        .button(gtk::gdk::BUTTON_SECONDARY)
        // Before the selectable label's own menu, which only offers copy.
        .propagation_phase(gtk::PropagationPhase::Capture)
        .build();
    let state = state.clone();
    let msg = msg.clone();
    let target = widget.downgrade();
    click.connect_pressed(move |gesture, _, x, y| {
        let Some(widget) = target.upgrade() else {
            return;
        };
        gesture.set_state(gtk::EventSequenceState::Claimed);
        show_message_menu(&state, &widget, &msg, x, y);
    });
    widget.add_controller(click);
}

fn show_message_menu(state: &AppState, widget: &gtk::Box, msg: &MessageInfo, x: f64, y: f64) {
    let can_copy = !msg.text.trim().is_empty();
    let can_react = !msg.unsent;
    let can_reply = !msg.unsent;
    let can_unsend = msg.mine
        && msg.id.chars().all(|c| c.is_ascii_digit())
        && msg.created_time > 0
        && now_ms() - msg.created_time < UNSEND_WINDOW_MS;
    if !can_copy && !can_react && !can_reply && !can_unsend {
        return;
    }
    let popover = gtk::Popover::builder().has_arrow(false).build();
    popover.set_parent(widget);
    popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    let items = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .build();
    let item = |label: &str| {
        let button = gtk::Button::builder()
            .label(label)
            .css_classes(["flat"])
            .build();
        if let Some(child) = button.child().and_downcast::<gtk::Label>() {
            child.set_xalign(0.0);
        }
        items.append(&button);
        button
    };
    if can_react {
        let row = gtk::Box::builder().spacing(2).build();
        let mine = my_reaction(state, &msg.id);
        for (kind, emoji) in REACTIONS.into_iter().take(PICKER_REACTIONS) {
            let button = gtk::Button::builder()
                .label(emoji)
                .css_classes(["flat", "line-reaction-pick"])
                .build();
            if mine.as_deref() == Some(kind) {
                button.add_css_class("line-reaction-mine");
            }
            let (state, popover, id) = (state.clone(), popover.clone(), msg.id.clone());
            button.connect_clicked(move |_| {
                popover.popdown();
                toggle_reaction(&state, &id, kind);
            });
            row.append(&button);
        }
        items.append(&row);
        items.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    }
    if can_reply {
        let button = item(&crate::i18n::t("menu_reply"));
        let (state, popover, msg) = (state.clone(), popover.clone(), msg.clone());
        button.connect_clicked(move |_| {
            popover.popdown();
            start_reply(&state, &msg);
        });
    }
    let media = msg.content_type.to_ascii_uppercase();
    if !msg.unsent && matches!(media.as_str(), "IMAGE" | "VIDEO" | "FILE" | "AUDIO") {
        let mut actions = vec![
            ("save_as", "menu_save_as"),
            ("reveal", "menu_show_in_folder"),
        ];
        if media == "IMAGE" {
            actions.insert(0, ("copy_image", "menu_copy_image"));
        }
        if media != "AUDIO" {
            actions.insert(0, ("share", "menu_share"));
        }
        for (action, label) in actions {
            let button = item(&crate::i18n::t(label));
            let (state, popover, msg) = (state.clone(), popover.clone(), msg.clone());
            button.connect_clicked(move |_| {
                popover.popdown();
                request_media_download(&state, &msg, action);
            });
        }
    }
    if can_copy {
        let button = item(&crate::i18n::t("menu_copy"));
        let (state, popover, text) = (state.clone(), popover.clone(), msg.text.clone());
        button.connect_clicked(move |b| {
            b.clipboard().set_text(&text);
            popover.popdown();
            toast(&state, &crate::i18n::t("copied"));
        });
    }
    if can_unsend {
        let button = item(&crate::i18n::t("menu_unsend"));
        button.add_css_class("destructive-action");
        let (state, popover, msg) = (state.clone(), popover.clone(), msg.clone());
        button.connect_clicked(move |_| {
            popover.popdown();
            confirm_unsend(&state, &msg);
        });
    }
    popover.set_child(Some(&items));
    popover.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    popover.popup();
}

fn confirm_unsend(state: &AppState, msg: &MessageInfo) {
    let dialog = libadwaita::AlertDialog::new(
        Some(&crate::i18n::t("unsend_heading")),
        Some(&crate::i18n::t("unsend_body")),
    );
    dialog.add_response("cancel", &crate::i18n::t("unsend_cancel"));
    dialog.add_response("unsend", &crate::i18n::t("menu_unsend"));
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    dialog.set_response_appearance("unsend", libadwaita::ResponseAppearance::Destructive);
    let state_c = state.clone();
    let chat_mid = if msg.to.is_empty() {
        state.current_chat.borrow().clone().unwrap_or_default()
    } else {
        msg.to.clone()
    };
    let message_id = msg.id.clone();
    dialog.connect_response(None, move |_, response| {
        if response != "unsend" {
            return;
        }
        match state_c.sidecar.unsend_message(&chat_mid, &message_id) {
            Ok(id) => {
                state_c.pending.borrow_mut().insert(id, Pending::Unsend);
            }
            Err(e) => toast(
                &state_c,
                &crate::i18n::tf("unsend_failed", &[("error", &e.to_string())]),
            ),
        }
    });
    dialog.present(Some(&state.window));
}

pub(super) fn append_message(state: &AppState, msg: &MessageInfo, live: bool) {
    if !msg.id.is_empty() && !state.seen_msg_ids.borrow_mut().insert(msg.id.clone()) {
        return;
    }
    if live && !msg.id.is_empty() {
        state.live_msgs.borrow_mut().push(msg.clone());
    }
    if msg.created_time > 0 && msg.id.chars().all(|c| c.is_ascii_digit()) && !msg.id.is_empty() {
        let mut oldest = state.oldest_loaded.borrow_mut();
        if oldest.as_ref().is_none_or(|(_, t)| msg.created_time < *t) {
            *oldest = Some((msg.id.clone(), msg.created_time));
        }
    }
    let note = if msg.unsent {
        (!msg.silently_unsent).then(|| unsent_note(msg.mine, unsent_name(state, msg).as_deref()))
    } else {
        state.unsent_notes.borrow().get(&msg.id).cloned()
    };
    if msg.unsent || note.is_some() {
        // An empty note means it was unsent silently: show nothing.
        if let Some(note) = note.filter(|n| !n.is_empty()) {
            state.message_list.append(&unsent_row(&note));
        }
        *state.last_sender.borrow_mut() = None;
        return;
    }

    // Prefer a path that already finished hydrating (race with list rebuild).
    let ready_path = {
        let missing = msg
            .image_path
            .as_deref()
            .map(|p| !std::path::Path::new(p).exists())
            .unwrap_or(true);
        if missing {
            state
                .media_ready_paths
                .borrow()
                .get(&msg.id)
                .filter(|p| std::path::Path::new(p).exists())
                .cloned()
        } else {
            None
        }
    };
    let msg_owned;
    let msg = if let Some(path) = ready_path {
        msg_owned = MessageInfo {
            image_path: Some(path),
            ..msg.clone()
        };
        &msg_owned
    } else {
        msg
    };

    let list = &state.message_list;

    // Date separator like mobile LINE (Today / Yesterday / Fri, Jul 24).
    if msg.created_time > 0 {
        let day = day_key(msg.created_time);
        let need_sep = state.last_msg_day.borrow().as_deref() != Some(day.as_str());
        if need_sep {
            *state.last_msg_day.borrow_mut() = Some(day);
            *state.last_sender.borrow_mut() = None;
            let sep_row = gtk::ListBoxRow::builder()
                .selectable(false)
                .activatable(false)
                .css_classes(["line-day-sep-row"])
                .build();
            let sep = gtk::Label::builder()
                .label(format_day_separator(msg.created_time))
                .halign(gtk::Align::Center)
                .css_classes(["line-day-sep"])
                .build();
            sep_row.set_child(Some(&sep));
            list.append(&sep_row);
        }
    }

    if msg.content_type == "ALBUM_CREATED" {
        let row = gtk::ListBoxRow::builder()
            .selectable(false)
            .activatable(false)
            .css_classes(["line-day-sep-row"])
            .build();
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        content.append(&gtk::Image::from_icon_name("folder-pictures-symbolic"));
        content.append(
            &gtk::Label::builder()
                .label(&msg.text)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .justify(gtk::Justification::Center)
                .max_width_chars(42)
                .build(),
        );
        let button = gtk::Button::builder()
            .child(&content)
            .halign(gtk::Align::Center)
            .tooltip_text(crate::i18n::t("albums"))
            .css_classes(["flat", "line-day-sep"])
            .build();
        let s = state.clone();
        button.connect_clicked(move |_| chat_library::open(&s, "albums"));
        row.set_child(Some(&button));
        state
            .msg_rows
            .borrow_mut()
            .insert(msg.id.clone(), (row.clone(), msg.clone()));
        list.append(&row);
        *state.last_sender.borrow_mut() = None;
        return;
    }

    let row = gtk::ListBoxRow::new();
    let outer = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .hexpand(true)
        .valign(gtk::Align::End)
        .build();

    let is_sticker = msg.content_type.eq_ignore_ascii_case("sticker");
    let is_flex = msg.content_type.eq_ignore_ascii_case("flex") || msg.flex.is_some();
    let is_pending = msg.id.starts_with("pending-");
    let bubble = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .halign(if msg.mine {
            gtk::Align::End
        } else {
            gtk::Align::Start
        })
        .css_classes(if is_sticker {
            vec!["line-bubble", "line-bubble-sticker"]
        } else if is_flex {
            vec!["line-bubble", "line-bubble-in"]
        } else {
            vec![
                "line-bubble",
                if msg.mine {
                    "line-bubble-out"
                } else {
                    "line-bubble-in"
                },
            ]
        })
        .build();
    if is_pending {
        bubble.add_css_class("line-bubble-pending");
        outer.add_css_class("line-msg-pending");
    }
    if let Some(reply) = msg.reply_to.as_ref() {
        bubble.append(&reply_quote(state, reply));
    }

    let has_image = msg
        .image_path
        .as_deref()
        .map(|p| std::path::Path::new(p).exists())
        .unwrap_or(false);
    let waiting_visual = (msg.content_type.eq_ignore_ascii_case("image")
        || msg.content_type.eq_ignore_ascii_case("sticker")
        || msg.content_type.eq_ignore_ascii_case("video"))
        && !has_image;
    let is_audio = msg.content_type.eq_ignore_ascii_case("audio");
    let is_file = msg.content_type.eq_ignore_ascii_case("file");
    let is_video = msg.content_type.eq_ignore_ascii_case("video");
    let is_image = msg.content_type.eq_ignore_ascii_case("image");
    let has_audio = msg
        .audio_path
        .as_deref()
        .map(|p| std::path::Path::new(p).exists())
        .unwrap_or(false);

    if let Some(flex) = msg.flex.as_ref() {
        append_flex_card(state, &bubble, msg, flex);
    } else if is_audio {
        append_voice_card(state, &bubble, msg, has_audio);
    } else if is_file {
        append_file_card(state, &bubble, msg);
    } else if msg.content_type == "CALL" {
        let record = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        record.append(&gtk::Image::from_icon_name("call-start-symbolic"));
        let label = gtk::Label::builder()
            .label(&msg.text)
            .wrap(true)
            .xalign(0.0)
            .css_classes(["line-bubble-text"])
            .build();
        record.append(&label);
        bubble.append(&record);
    } else if let Some(location) = msg.location.as_ref() {
        append_location_card(&bubble, location);
    } else {
        let show_text = !msg.text.is_empty()
            && msg.text != "[Image]"
            && msg.text != "[Video]"
            && msg.text != "[Sticker]"
            && !is_sticker;

        let sticon_segments = msg
            .segments
            .as_ref()
            .filter(|segs| segs.iter().any(|seg| seg.kind == "sticon"));
        if show_text && let Some(segs) = sticon_segments {
            append_sticon_text(&bubble, segs, msg.mine);
            append_link_chips(state, &bubble, &msg.text);
        } else if show_text {
            let label = gtk::Label::builder()
                .label(&msg.text)
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .selectable(true)
                .max_width_chars(42)
                .css_classes(["line-bubble-text"])
                .build();
            if !msg.mentions.is_empty() {
                label.set_markup(&mentions::mention_markup(&msg.text, &msg.mentions));
            }
            bubble.append(&label);
            append_link_chips(state, &bubble, &msg.text);
        } else if !has_image && !waiting_visual {
            // A sealed message we could not decrypt, or an empty plain one
            // (e.g. unsent or system messages) that has nothing to show.
            let fallback = if msg.undecryptable {
                crate::i18n::t("e2ee_unavailable")
            } else if msg.content_type.is_empty() || msg.content_type == "NONE" {
                crate::i18n::t("message_unavailable")
            } else {
                format!("({})", msg.content_type.to_lowercase())
            };
            let label = gtk::Label::builder()
                .label(&fallback)
                .xalign(0.0)
                .wrap(true)
                .css_classes(["dim-label", "line-e2ee-unavailable"])
                .build();
            bubble.append(&label);
        }
    }

    if has_image {
        if let Some(path) = msg.image_path.as_deref() {
            let pic = make_media_picture_placeholder(is_sticker);
            let animate = is_sticker && state.config.borrow().animations;
            attach_texture_async_anim(
                pic.clone(),
                path.to_string(),
                if is_sticker { 128 } else { 320 },
                animate,
            );
            if !is_sticker && (is_image || is_video) {
                if is_video {
                    let overlay = wrap_video_thumb(state, &pic, msg);
                    bubble.append(&overlay);
                } else {
                    wire_media_open_click(state, &pic, msg, "image");
                    pic.set_tooltip_text(Some(&crate::i18n::t("media_open_image")));
                    bubble.append(&pic);
                }
            } else {
                bubble.append(&pic);
            }
        }
    } else if waiting_visual {
        if is_video {
            append_video_placeholder(state, &bubble, msg, false);
        } else {
            let placeholder = gtk::Label::builder()
                .label(if is_sticker {
                    crate::i18n::t("loading_sticker")
                } else {
                    crate::i18n::t("loading_image")
                })
                .xalign(0.0)
                .css_classes(["dim-label", "line-media-placeholder"])
                .build();
            bubble.append(&placeholder);
        }
    }

    if !msg.id.is_empty() && message_tracks_media(msg) {
        state
            .media_slots
            .borrow_mut()
            .insert(msg.id.clone(), bubble.clone());
        state
            .media_msgs
            .borrow_mut()
            .insert(msg.id.clone(), msg.clone());
    }

    if !msg.mine && !msg.id.is_empty() {
        *state.last_incoming_id.borrow_mut() = Some(msg.id.clone());
    }
    if !msg.id.is_empty() && msg.created_time > 0 {
        state
            .msg_created
            .borrow_mut()
            .insert(msg.id.clone(), msg.created_time);
    }

    let time_txt = format_msg_time(msg.created_time);

    if msg.mine {
        // Outgoing (LINE style): "Read" above the time, both left of the bubble.
        let chat_mid = state.current_chat.borrow().clone().unwrap_or_default();
        let read_n = read_count(state, &chat_mid, &msg.id);
        let status = gtk::Label::builder()
            .label(read_label_text(read_n, is_group_mid(&chat_mid)))
            .halign(gtk::Align::End)
            .visible(read_n > 0)
            .css_classes(["line-msg-status"])
            .build();
        if !msg.id.is_empty() {
            state
                .receipt_slots
                .borrow_mut()
                .insert(msg.id.clone(), status.clone());
        }
        let time = gtk::Label::builder()
            .label(&time_txt)
            .halign(gtk::Align::End)
            .css_classes(["line-msg-time"])
            .build();
        let meta = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::End)
            .halign(gtk::Align::End)
            .build();
        meta.append(&status);
        meta.append(&time);
        outer.append(&gtk::Box::builder().hexpand(true).build());
        outer.append(&meta);
        outer.append(&bubble);
    } else {
        // Incoming: bubble + time on the right (mobile style).
        let time = gtk::Label::builder()
            .label(&time_txt)
            .valign(gtk::Align::End)
            .css_classes(["line-msg-time"])
            .build();
        let chat_mid = state.current_chat.borrow().clone().unwrap_or_default();
        if is_group_mid(&chat_mid) {
            // Group chat: avatar + name on the first message of a run, like LINE.
            let first_of_run = state.last_sender.borrow().as_deref() != Some(msg.from.as_str());
            const AVATAR_PX: i32 = 34;
            let name = msg
                .sender_name
                .clone()
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| crate::i18n::t("unknown_member"));
            if first_of_run {
                let avatar = libadwaita::Avatar::new(AVATAR_PX, Some(&name), true);
                avatar.set_valign(gtk::Align::Start);
                if let Some(path) = msg
                    .sender_avatar_path
                    .as_deref()
                    .filter(|p| std::path::Path::new(p).exists())
                    && let Ok(texture) = gdk::Texture::from_filename(path)
                {
                    avatar.set_custom_image(Some(&texture));
                }
                profile_card::link(state, &avatar, &msg.from, &name);
                outer.append(&avatar);
            } else {
                outer.append(&gtk::Box::builder().width_request(AVATAR_PX).build());
            }
            let col = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(2)
                .build();
            if first_of_run {
                let sender = gtk::Label::builder()
                    .label(&name)
                    .xalign(0.0)
                    .halign(gtk::Align::Start)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .max_width_chars(30)
                    .css_classes(["line-sender-name"])
                    .build();
                profile_card::link(state, &sender, &msg.from, &name);
                col.append(&sender);
            }
            let line = gtk::Box::builder()
                .orientation(gtk::Orientation::Horizontal)
                .spacing(8)
                .build();
            line.append(&bubble);
            line.append(&time);
            col.append(&line);
            outer.append(&col);
        } else {
            outer.append(&bubble);
            outer.append(&time);
        }
        outer.append(&gtk::Box::builder().hexpand(true).build());
    }
    *state.last_sender.borrow_mut() = if msg.mine {
        None
    } else {
        Some(msg.from.clone())
    };

    // Reactions sit under the bubble, outside it, like the LINE apps.
    let wrap = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .build();
    wrap.append(&outer);
    row.set_child(Some(&wrap));
    if !is_pending && msg.id.chars().all(|c| c.is_ascii_digit()) && !msg.id.is_empty() {
        let in_group = is_group_mid(&state.current_chat.borrow().clone().unwrap_or_default());
        let slot = gtk::Box::builder()
            .spacing(4)
            .halign(if msg.mine {
                gtk::Align::End
            } else {
                gtk::Align::Start
            })
            // Line up with the bubble: past the avatar column in groups.
            .margin_start(if !msg.mine && in_group { 42 } else { 0 })
            .css_classes(["line-reactions"])
            .visible(false)
            .build();
        wrap.append(&slot);
        state
            .reaction_slots
            .borrow_mut()
            .insert(msg.id.clone(), slot);
        state
            .msg_reactions
            .borrow_mut()
            .insert(msg.id.clone(), msg.reactions.clone());
        render_reactions(state, &msg.id);
    }
    if !is_pending && !msg.id.is_empty() {
        attach_message_menu(state, &outer, msg);
        state
            .msg_rows
            .borrow_mut()
            .insert(msg.id.clone(), (row.clone(), msg.clone()));
    }
    if is_pending {
        row.add_css_class("line-msg-pending-row");
        state
            .pending_rows
            .borrow_mut()
            .insert(msg.id.clone(), row.clone());
    }
    if live && state.config.borrow().animations {
        row.add_css_class("line-msg-enter");
        if msg.mine {
            row.add_css_class("line-msg-out");
        }
        let row_c = row.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(260), move || {
            row_c.remove_css_class("line-msg-enter");
            row_c.remove_css_class("line-msg-out");
        });
    }
    list.append(&row);
}

/// "Read" (1:1) / "Read 3" (groups); empty while nobody has read it.
pub(super) fn read_label_text(read_count: usize, group: bool) -> String {
    if read_count == 0 {
        String::new()
    } else if group {
        format!("{} {}", crate::i18n::t("status_read"), read_count)
    } else {
        crate::i18n::t("status_read")
    }
}

pub(super) fn day_key(ts_ms: i64) -> String {
    let secs = if ts_ms > 1_000_000_000_000 {
        ts_ms / 1000
    } else {
        ts_ms
    };
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|d| {
            d.with_timezone(&chrono::Local)
                .format("%Y-%m-%d")
                .to_string()
        })
        .unwrap_or_default()
}

pub(super) fn format_day_separator(ts_ms: i64) -> String {
    let secs = if ts_ms > 1_000_000_000_000 {
        ts_ms / 1000
    } else {
        ts_ms
    };
    let Some(dt) = chrono::DateTime::from_timestamp(secs, 0) else {
        return String::new();
    };
    let local = dt.with_timezone(&chrono::Local);
    let today = chrono::Local::now().date_naive();
    let day = local.date_naive();
    if day == today {
        crate::i18n::t("day_today")
    } else if day == today - chrono::Duration::days(1) {
        crate::i18n::t("day_yesterday")
    } else {
        local.format("%a, %b %-d").to_string()
    }
}

/// "下午 3:25" / "3:25 PM" depending on the UI language.
pub(super) fn format_clock(dt: &chrono::DateTime<chrono::Local>) -> String {
    use chrono::Timelike;
    let (pm, h12) = dt.hour12();
    let ampm = crate::i18n::t(if pm { "clock_pm" } else { "clock_am" });
    crate::i18n::t("clock_pattern")
        .replace("{ampm}", &ampm)
        .replace("{h}", &h12.to_string())
        .replace("{mm}", &format!("{:02}", dt.minute()))
}

pub(super) fn format_msg_time(ts_ms: i64) -> String {
    if ts_ms <= 0 {
        return String::new();
    }
    let secs = if ts_ms > 1_000_000_000_000 {
        ts_ms / 1000
    } else {
        ts_ms
    };
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|d| format_clock(&d.with_timezone(&chrono::Local)))
        .unwrap_or_default()
}

pub(super) fn append_voice_card(
    state: &AppState,
    bubble: &gtk::Box,
    msg: &MessageInfo,
    has_audio: bool,
) {
    let row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(10)
        .css_classes(["line-voice-card"])
        .build();
    let play = gtk::Button::builder()
        .icon_name(if has_audio {
            "media-playback-start-symbolic"
        } else {
            "content-loading-symbolic"
        })
        .sensitive(has_audio)
        .css_classes(["circular", "line-voice-play"])
        .tooltip_text(crate::i18n::t("play_voice"))
        .build();

    let peaks = Rc::new(RefCell::new(placeholder_peaks(36)));
    let progress = Rc::new(RefCell::new(0.0_f32));
    let mine = msg.mine;
    let wave = gtk::DrawingArea::builder()
        .hexpand(true)
        .content_width(160)
        .content_height(32)
        .css_classes(["line-voice-wave"])
        .build();
    {
        let peaks_draw = peaks.clone();
        let progress_draw = progress.clone();
        wave.set_draw_func(move |area, cr, width, height| {
            draw_waveform(
                area,
                cr,
                width as f64,
                height as f64,
                &peaks_draw.borrow(),
                mine,
                Some(*progress_draw.borrow()),
            );
        });
    }

    let duration_ms = if let Some(ms) = msg.duration_ms.filter(|v| *v > 0) {
        ms as u64
    } else if has_audio {
        msg.audio_path
            .as_deref()
            .and_then(|p| ffprobe_duration_ms(std::path::Path::new(p)))
            .unwrap_or(0)
    } else {
        0
    };
    let dur_txt = if duration_ms > 0 {
        format_voice_duration(duration_ms)
    } else if has_audio {
        "--:--".into()
    } else {
        crate::i18n::t("loading_voice")
    };
    let dur = gtk::Label::builder()
        .label(&dur_txt)
        .css_classes(["line-voice-dur"])
        .build();

    if has_audio && let Some(path) = msg.audio_path.clone() {
        let s = state.clone();
        let play_btn = play.clone();
        let wave_btn = wave.clone();
        let dur_btn = dur.clone();
        let progress_btn = progress.clone();
        let msg_id = msg.id.clone();
        let total_label = dur_txt.clone();
        play.connect_clicked(move |_| {
            toggle_voice_playback(VoicePlaybackRequest {
                state: &s,
                msg_id: &msg_id,
                path: &path,
                play_btn: &play_btn,
                wave: &wave_btn,
                duration_label: &dur_btn,
                progress: progress_btn.clone(),
                duration_ms,
                total_label: &total_label,
            });
        });
    }

    let dl = gtk::Button::builder()
        .icon_name("folder-download-symbolic")
        .css_classes(["flat", "circular"])
        .tooltip_text(crate::i18n::t("media_download"))
        .build();
    {
        let s = state.clone();
        let msg = msg.clone();
        dl.connect_clicked(move |_| {
            request_media_download(&s, &msg, "save_dialog");
        });
    }

    row.append(&play);
    row.append(&wave);
    row.append(&dur);
    row.append(&dl);
    bubble.append(&row);

    if has_audio && let Some(path) = msg.audio_path.clone() {
        let wave2 = wave.clone();
        let peaks2 = peaks.clone();
        let (tx, rx) = async_channel::bounded::<Vec<f32>>(1);
        std::thread::spawn(move || {
            let extracted = extract_audio_peaks(std::path::Path::new(&path), 36)
                .unwrap_or_else(|| placeholder_peaks(36));
            let _ = tx.send_blocking(extracted);
        });
        glib::spawn_future_local(async move {
            if let Ok(extracted) = rx.recv().await {
                *peaks2.borrow_mut() = extracted;
                wave2.queue_draw();
            }
        });
    }
}

pub(super) struct VoicePlaybackRequest<'a> {
    state: &'a AppState,
    msg_id: &'a str,
    path: &'a str,
    play_btn: &'a gtk::Button,
    wave: &'a gtk::DrawingArea,
    duration_label: &'a gtk::Label,
    progress: Rc<RefCell<f32>>,
    duration_ms: u64,
    total_label: &'a str,
}

pub(super) fn toggle_voice_playback(request: VoicePlaybackRequest<'_>) {
    let VoicePlaybackRequest {
        state,
        msg_id,
        path,
        play_btn,
        wave,
        duration_label,
        progress,
        duration_ms,
        total_label,
    } = request;
    // Second press on the same bubble stops playback.
    // Drop the borrow before stop_voice_playback (it needs borrow_mut).
    let same_bubble = state
        .voice_playback
        .borrow()
        .as_ref()
        .is_some_and(|cur| cur.msg_id == msg_id);
    if same_bubble {
        stop_voice_playback(state);
        return;
    }
    stop_voice_playback(state);

    let child = match spawn_audio_player(path, &state.config.borrow().audio_output, 1.0) {
        Ok(c) => c,
        Err(e) => {
            toast(
                state,
                &crate::i18n::tf("voice_play_failed", &[("error", &e)]),
            );
            return;
        }
    };

    play_btn.set_icon_name("media-playback-stop-symbolic");
    play_btn.set_tooltip_text(Some(&crate::i18n::t("stop_voice")));
    play_btn.add_css_class("playing");
    wave.add_css_class("playing");
    *progress.borrow_mut() = 0.0;
    wave.queue_draw();

    let playback = VoicePlayback {
        child,
        msg_id: msg_id.to_string(),
        play_btn: play_btn.clone(),
        wave: wave.clone(),
        dur: duration_label.clone(),
        duration_ms: duration_ms.max(500),
        started: std::time::Instant::now(),
        progress: progress.clone(),
        total_label: total_label.to_string(),
        tick: None,
    };
    *state.voice_playback.borrow_mut() = Some(playback);

    let s = state.clone();
    let tick = glib::timeout_add_local(std::time::Duration::from_millis(50), move || {
        let mut slot = s.voice_playback.borrow_mut();
        let Some(pb) = slot.as_mut() else {
            return glib::ControlFlow::Break;
        };
        // Finished?
        match pb.child.try_wait() {
            Ok(Some(_)) => {
                drop(slot);
                stop_voice_playback(&s);
                return glib::ControlFlow::Break;
            }
            Err(_) => {
                drop(slot);
                stop_voice_playback(&s);
                return glib::ControlFlow::Break;
            }
            Ok(None) => {}
        }
        let elapsed = pb.started.elapsed().as_millis() as u64;
        let frac = (elapsed as f32 / pb.duration_ms as f32).clamp(0.0, 1.0);
        *pb.progress.borrow_mut() = frac;
        pb.wave.queue_draw();
        let remain = pb.duration_ms.saturating_sub(elapsed);
        pb.dur.set_text(&format_voice_duration(remain.max(1)));
        if frac >= 1.0 {
            // Duration reached but process still alive — keep waiting for exit.
        }
        glib::ControlFlow::Continue
    });
    if let Some(pb) = state.voice_playback.borrow_mut().as_mut() {
        pb.tick = Some(tick);
    }
}

pub(super) fn stop_voice_playback(state: &AppState) {
    let Some(mut pb) = state.voice_playback.borrow_mut().take() else {
        return;
    };
    if let Some(tick) = pb.tick.take() {
        tick.remove();
    }
    let _ = pb.child.kill();
    let _ = pb.child.wait();
    *pb.progress.borrow_mut() = 0.0;
    pb.play_btn.set_icon_name("media-playback-start-symbolic");
    pb.play_btn
        .set_tooltip_text(Some(&crate::i18n::t("play_voice")));
    pb.play_btn.remove_css_class("playing");
    pb.wave.remove_css_class("playing");
    pb.wave.queue_draw();
    pb.dur.set_text(&pb.total_label);
}

pub(super) fn append_file_card(state: &AppState, bubble: &gtk::Box, msg: &MessageInfo) {
    let name = msg
        .file_name
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if msg.text.is_empty() || msg.text == "[File]" {
                crate::i18n::t("preview_file")
            } else {
                msg.text.clone()
            }
        });
    let kind = viewer_kind_for("FILE", "", &name);
    let icon_name = match kind {
        ViewerKind::Pdf => "application-pdf-symbolic",
        ViewerKind::Text => "text-x-generic-symbolic",
        ViewerKind::Image => "image-x-generic-symbolic",
        ViewerKind::Video => "video-x-generic-symbolic",
        ViewerKind::Audio => "audio-x-generic-symbolic",
        ViewerKind::Generic => "folder-download-symbolic",
    };
    let row = gtk::Button::builder()
        .css_classes(["flat", "line-file-card"])
        .tooltip_text(crate::i18n::t("media_open_file"))
        .halign(gtk::Align::Fill)
        .build();
    let inner = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(10)
        .build();
    let icon = gtk::Image::from_icon_name(icon_name);
    icon.set_pixel_size(22);
    let label = gtk::Label::builder()
        .label(&name)
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .max_width_chars(28)
        .hexpand(true)
        .css_classes(["line-bubble-text"])
        .build();
    let chevron = gtk::Image::from_icon_name("go-next-symbolic");
    inner.append(&icon);
    inner.append(&label);
    inner.append(&chevron);
    row.set_child(Some(&inner));
    let s = state.clone();
    let msg = msg.clone();
    row.connect_clicked(move |_| {
        request_media_download(&s, &msg, "open_viewer");
    });
    bubble.append(&row);
}

pub(super) fn format_voice_duration(ms: u64) -> String {
    let secs = ((ms + 500) / 1000).max(1);
    let m = secs / 60;
    let s = secs % 60;
    format!("{m}:{s:02}")
}

pub(super) fn placeholder_peaks(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| {
            let t = i as f32 / n as f32;
            0.18 + 0.12 * ((t * std::f32::consts::PI * 4.0).sin()).abs()
        })
        .collect()
}

pub(super) fn draw_waveform(
    area: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
    width: f64,
    height: f64,
    peaks: &[f32],
    mine: bool,
    progress: Option<f32>,
) {
    if width <= 1.0 || height <= 1.0 || peaks.is_empty() {
        return;
    }
    // Named theme colors still require StyleContext::lookup_color (GTK < 4.10 path).
    #[allow(deprecated)]
    let accent = area
        .style_context()
        .lookup_color("accent_bg_color")
        .or_else(|| area.style_context().lookup_color("accent_color"));
    let muted = area.color();
    let (base_r, base_g, base_b) = if mine {
        match accent {
            Some(c) => (
                f64::from(c.red()),
                f64::from(c.green()),
                f64::from(c.blue()),
            ),
            None => (
                f64::from(muted.red()),
                f64::from(muted.green()),
                f64::from(muted.blue()),
            ),
        }
    } else {
        (
            f64::from(muted.red()),
            f64::from(muted.green()),
            f64::from(muted.blue()),
        )
    };
    let n = peaks.len() as f64;
    let gap = 2.0_f64.min((width / n) * 0.35).max(1.0);
    // Spread bars across the full width (do not cap bar width).
    let bar_w = ((width - gap * (n - 1.0)) / n).max(1.0);
    let mid = height * 0.5;
    let max_h = (height * 0.42).max(3.0);
    let prog = progress.unwrap_or(-1.0);
    for (i, p) in peaks.iter().enumerate() {
        let amp = (*p).clamp(0.08, 1.0) as f64;
        let h = max_h * amp;
        let x = i as f64 * (bar_w + gap);
        let t = (i as f32 + 0.5) / peaks.len() as f32;
        let played = prog >= 0.0 && t <= prog;
        let alpha = if played {
            1.0
        } else if prog >= 0.0 {
            0.35
        } else if mine {
            0.95
        } else {
            0.75
        };
        cr.set_source_rgba(base_r, base_g, base_b, alpha);
        cr.rectangle(x, mid - h, bar_w, h * 2.0);
        let _ = cr.fill();
    }
}

/// How many live spectrum bars fit the record-wave width (~3px bar + gap).
pub(super) fn spectrum_bar_count(width: f64) -> usize {
    let slot = 5.0_f64;
    ((width / slot).round() as usize).clamp(32, 160)
}

pub(super) fn extract_audio_peaks(path: &std::path::Path, bars: usize) -> Option<Vec<f32>> {
    if bars == 0 || !path.exists() {
        return None;
    }
    let out = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-i",
            path.to_str()?,
            "-ac",
            "1",
            "-ar",
            "8000",
            "-f",
            "s16le",
            "-",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.len() < 4 {
        return None;
    }
    let pcm = out.stdout;
    let n = pcm.len() / 2;
    if n == 0 {
        return None;
    }
    let mut peaks = vec![0.0f32; bars];
    for i in 0..n {
        let s = i16::from_le_bytes([pcm[i * 2], pcm[i * 2 + 1]]) as f32 / 32768.0;
        let bi = (i * bars) / n;
        if bi < bars {
            peaks[bi] = peaks[bi].max(s.abs());
        }
    }
    let max = peaks.iter().cloned().fold(0.05f32, f32::max);
    Some(
        peaks
            .into_iter()
            .map(|p| (p / max).clamp(0.08, 1.0))
            .collect(),
    )
}

pub(super) fn wav_tail_level(path: &std::path::Path) -> f32 {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return 0.08;
    };
    let Ok(meta) = file.metadata() else {
        return 0.08;
    };
    let len = meta.len() as usize;
    if len < 44 + 512 {
        return 0.08;
    }
    let bytes = (1024 * 2).min(len.saturating_sub(44));
    let start = (len - bytes) as u64;
    if file.seek(SeekFrom::Start(start)).is_err() {
        return 0.08;
    }
    let mut buf = vec![0u8; bytes];
    if file.read_exact(&mut buf).is_err() {
        return 0.08;
    }
    let samples = buf.len() / 2;
    if samples == 0 {
        return 0.08;
    }
    let mut sum = 0.0f64;
    for i in 0..samples {
        let s = i16::from_le_bytes([buf[i * 2], buf[i * 2 + 1]]) as f64 / 32768.0;
        sum += s * s;
    }
    let rms = (sum / samples as f64).sqrt() as f32;
    (rms * 4.5).clamp(0.08, 1.0)
}

pub(super) fn wire_record_wave(state: &AppState) {
    let levels = state.recording_levels.clone();
    state
        .record_wave
        .set_draw_func(move |area, cr, width, height| {
            draw_waveform(
                area,
                cr,
                width as f64,
                height as f64,
                &levels.borrow(),
                true,
                None,
            );
        });

    // Custom DrawingAreas do not auto-repaint when the color scheme flips.
    let root = state.window.clone().upcast::<gtk::Widget>();
    let record_wave = state.record_wave.clone();
    libadwaita::StyleManager::default().connect_dark_notify(move |_| {
        record_wave.queue_draw();
        queue_draw_voice_waves(&root);
    });
}

pub(super) fn queue_draw_voice_waves(widget: &gtk::Widget) {
    if let Ok(area) = widget.clone().downcast::<gtk::DrawingArea>()
        && (area.has_css_class("line-voice-wave") || area.has_css_class("line-record-wave"))
    {
        area.queue_draw();
    }
    let mut child = widget.first_child();
    while let Some(w) = child {
        queue_draw_voice_waves(&w);
        child = w.next_sibling();
    }
}

pub(super) fn attach_audio_to_slot(state: &AppState, message_id: &str, path: &str) {
    let Some(bubble) = state.media_slots.borrow().get(message_id).cloned() else {
        return;
    };
    while let Some(child) = bubble.first_child() {
        bubble.remove(&child);
    }
    let duration_ms = ffprobe_duration_ms(std::path::Path::new(path)).map(|v| v as i64);
    let msg = MessageInfo {
        id: message_id.to_string(),
        text: "Voice message".into(),
        from: String::new(),
        to: String::new(),
        mine: true,
        created_time: 0,
        content_type: "AUDIO".into(),
        image_path: None,
        audio_path: Some(path.to_string()),
        file_name: None,
        file_path: Some(path.to_string()),
        duration_ms,
        flex: None,
        segments: None,
        sender_name: None,
        sender_avatar_path: None,
        undecryptable: false,
        unsent: false,
        silently_unsent: false,
        reply_to: None,
        mentions: Vec::new(),
        reactions: Vec::new(),
        location: None,
    };
    append_voice_card(state, &bubble, &msg, true);
}

pub(super) fn play_audio_file(path: &str, output_sink: &str) -> Result<(), String> {
    spawn_audio_player(path, output_sink, 1.0).map(|mut child| {
        // Detach: notifications / one-shot viewers don't track the process.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    })
}

pub(super) fn spawn_audio_player(
    path: &str,
    output_sink: &str,
    gain: f64,
) -> Result<std::process::Child, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() < 256 {
        return Err("file too small / corrupt".into());
    }
    let sink = if output_sink.is_empty() || output_sink == "default" {
        None
    } else {
        Some(output_sink.to_string())
    };
    let gain = gain.clamp(0.0, 2.5);
    let mpv_vol = (gain * 100.0).round().clamp(0.0, 250.0);

    let mut mpv = std::process::Command::new("mpv");
    mpv.args(["--no-video", "--really-quiet"]);
    mpv.arg(format!("--volume={mpv_vol}"));
    if let Some(ref s) = sink {
        mpv.arg(format!("--audio-device=pulse/{s}"));
    }
    mpv.arg(path);
    mpv.stdout(std::process::Stdio::null());
    mpv.stderr(std::process::Stdio::null());
    if let Ok(child) = mpv.spawn() {
        return Ok(child);
    }

    let mut ff = std::process::Command::new("ffplay");
    ff.args(["-nodisp", "-autoexit", "-loglevel", "quiet"]);
    if gain != 1.0 {
        ff.args(["-af", &format!("volume={gain}")]);
    }
    if let Some(ref s) = sink {
        ff.args(["-audiodevice", s]);
    }
    ff.arg(path);
    ff.stdout(std::process::Stdio::null());
    ff.stderr(std::process::Stdio::null());
    if let Ok(child) = ff.spawn() {
        return Ok(child);
    }

    if (gain - 1.0).abs() < 0.01 {
        let mut paplay = std::process::Command::new("paplay");
        if let Some(ref s) = sink {
            paplay.args(["--device", s]);
        }
        paplay.arg(path);
        paplay.stdout(std::process::Stdio::null());
        paplay.stderr(std::process::Stdio::null());
        if let Ok(child) = paplay.spawn() {
            return Ok(child);
        }
    }

    Err("no audio player (mpv/ffplay)".into())
}

pub(super) fn filter_chats(state: &AppState, query: &str) {
    let q = query.trim().to_lowercase();
    let chats = state.chats.borrow();
    let mut idx = 0;
    while let Some(row) = state.chat_list.row_at_index(idx) {
        let visible = chats
            .get(idx as usize)
            .map(|c| chat_organize::chat_visible(state, c, &q))
            .unwrap_or(true);
        row.set_visible(visible);
        idx += 1;
    }
}

pub(super) fn append_flex_card(
    state: &AppState,
    bubble: &gtk::Box,
    msg: &MessageInfo,
    flex: &crate::protocol::FlexInfo,
) {
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .css_classes(["line-flex-card"])
        .build();

    let title = if flex.alt_text.is_empty() {
        msg.text.clone()
    } else {
        flex.alt_text.clone()
    };
    if !title.is_empty() {
        card.append(
            &gtk::Label::builder()
                .label(&title)
                .xalign(0.0)
                .wrap(true)
                .max_width_chars(40)
                .css_classes(["line-flex-title"])
                .build(),
        );
    }
    for t in flex.texts.iter().take(6) {
        if *t == title {
            continue;
        }
        card.append(
            &gtk::Label::builder()
                .label(t)
                .xalign(0.0)
                .wrap(true)
                .max_width_chars(40)
                .css_classes(["dim-label"])
                .build(),
        );
    }

    for action in flex.actions.iter().take(12) {
        let btn = gtk::Button::builder()
            .label(&action.label)
            .hexpand(true)
            .css_classes(["line-flex-action"])
            .build();
        let state = state.clone();
        let action = action.clone();
        let msg_id = msg.id.clone();
        let chat = state.current_chat.borrow().clone().unwrap_or_default();
        btn.connect_clicked(move |_| {
            handle_flex_action(&state, &chat, &msg_id, &action);
        });
        card.append(&btn);
    }

    bubble.append(&card);
}

pub(super) fn handle_flex_action(
    state: &AppState,
    chat_mid: &str,
    message_id: &str,
    action: &FlexAction,
) {
    let kind = action.kind.to_ascii_lowercase();
    if (kind == "uri" || kind == "url")
        && let Some(uri) = action.uri.as_deref()
    {
        open_uri(uri);
        return;
    }
    if kind == "message" {
        let text = action.data.clone().unwrap_or_else(|| action.label.clone());
        if let Err(e) = state.sidecar.send_message(chat_mid, &text, None, &[]) {
            toast(
                state,
                &crate::i18n::tf("send_failed", &[("error", &e.to_string())]),
            );
        }
        return;
    }
    // postback / default
    let data = action.data.clone().unwrap_or_else(|| action.label.clone());
    match state
        .sidecar
        .send_postback(chat_mid, message_id, &data, action.uri.as_deref())
    {
        Ok(_) => toast(
            state,
            &crate::i18n::tf("action_sent", &[("label", &action.label)]),
        ),
        Err(e) => toast(
            state,
            &crate::i18n::tf("action_failed", &[("error", &e.to_string())]),
        ),
    }
}

/// Render a text message that contains LINE emoji (sticons).
/// Emoji-only messages show large images without a bubble, like LINE does;
/// mixed text uses a read-only TextView with inline emoji images.
fn append_sticon_text(bubble: &gtk::Box, segs: &[crate::protocol::TextSegment], mine: bool) {
    let emoji_only = segs
        .iter()
        .all(|seg| seg.kind == "sticon" || seg.text.trim().is_empty());
    if emoji_only {
        let count = segs.iter().filter(|seg| seg.kind == "sticon").count();
        let px = if count <= 3 { 64 } else { 36 };
        bubble.remove_css_class(if mine {
            "line-bubble-out"
        } else {
            "line-bubble-in"
        });
        bubble.add_css_class("line-bubble-sticker");
        let flow = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .max_children_per_line(8)
            .min_children_per_line(count.clamp(1, 8) as u32)
            .homogeneous(false)
            .column_spacing(2)
            .row_spacing(2)
            .build();
        for seg in segs.iter().filter(|seg| seg.kind == "sticon") {
            match seg
                .path
                .as_deref()
                .filter(|p| std::path::Path::new(p).exists())
            {
                Some(path) => {
                    let pic = gtk::Picture::builder()
                        .width_request(px)
                        .height_request(px)
                        .content_fit(gtk::ContentFit::Contain)
                        .can_shrink(true)
                        .tooltip_text(&seg.alt)
                        .build();
                    attach_texture_async(pic.clone(), path.to_string(), px * 2);
                    flow.insert(&pic, -1);
                }
                None => flow.insert(&gtk::Label::new(Some(&seg.alt)), -1),
            }
        }
        bubble.append(&flow);
        return;
    }

    const INLINE_PX: i32 = 22;
    let buffer = gtk::TextBuffer::new(None);
    let mut plain = String::new();
    for seg in segs {
        if seg.kind != "sticon" {
            let mut end = buffer.end_iter();
            buffer.insert(&mut end, &seg.text);
            plain.push_str(&seg.text);
            continue;
        }
        let texture = seg
            .path
            .as_deref()
            .filter(|p| crate::sticker_anim::safe_image_info(p).is_some())
            .and_then(|p| {
                gdk_pixbuf::Pixbuf::from_file_at_scale(p, INLINE_PX, INLINE_PX, true).ok()
            })
            .map(|pb| gdk::Texture::for_pixbuf(&pb));
        let mut end = buffer.end_iter();
        match texture {
            Some(tex) => {
                buffer.insert_paintable(&mut end, &tex);
                plain.push('囗');
            }
            None => {
                buffer.insert(&mut end, &seg.alt);
                plain.push_str(&seg.alt);
            }
        }
    }
    let view = gtk::TextView::builder()
        .buffer(&buffer)
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk::WrapMode::WordChar)
        .hexpand(false)
        .css_classes(["line-bubble-text", "line-sticon-text"])
        .build();
    // TextView has no "natural width"; size it like the equivalent Label would be.
    let probe = gtk::Label::builder()
        .label(&plain)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .max_width_chars(42)
        .css_classes(["line-bubble-text"])
        .build();
    let (_, natural, _, _) = probe.measure(gtk::Orientation::Horizontal, -1);
    view.set_size_request(natural + 4, -1);
    bubble.append(&view);
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    } else {
        s.to_string()
    }
}

/// Fill (or refill) a link card with its preview, or a plain link chip.
pub(super) fn fill_link_card(
    card: &gtk::Box,
    url: &str,
    preview: Option<&crate::protocol::LinkPreviewInfo>,
) {
    while let Some(child) = card.first_child() {
        card.remove(&child);
    }
    let rich = preview.filter(|p| !p.failed && (!p.title.is_empty() || !p.description.is_empty()));
    let Some(p) = rich else {
        if youtube_id(url).is_some() {
            card.append(
                &gtk::Label::builder()
                    .label(crate::i18n::t("youtube_video"))
                    .xalign(0.0)
                    .css_classes(["line-flex-title"])
                    .build(),
            );
        }
        let label = if youtube_id(url).is_some() {
            crate::i18n::t("open_play_browser")
        } else {
            truncate_chars(url, 48)
        };
        card.append(
            &gtk::LinkButton::builder()
                .label(label)
                .uri(url)
                .css_classes(["line-link-chip"])
                .build(),
        );
        return;
    };

    if let Some(path) = p
        .image_path
        .as_deref()
        .filter(|path| std::path::Path::new(path).exists())
    {
        // Show the whole image scaled down (like LINE mobile), never cropped.
        const MAX_W: i32 = 244;
        const MAX_H: i32 = 260;
        let (w, h) = gdk_pixbuf::Pixbuf::file_info(path)
            .map(|(_, w, h)| (w.max(1), h.max(1)))
            .unwrap_or((16, 9));
        let mut disp_w = MAX_W.min(w);
        let mut disp_h = (disp_w as f64 * h as f64 / w as f64).round() as i32;
        if disp_h > MAX_H {
            disp_h = MAX_H;
            disp_w = (MAX_H as f64 * w as f64 / h as f64).round() as i32;
        }
        let pic = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Contain)
            .can_shrink(true)
            .width_request(disp_w.max(1))
            .height_request(disp_h.max(1))
            .halign(gtk::Align::Center)
            .css_classes(["line-link-image"])
            .build();
        attach_texture_async(pic.clone(), path.to_string(), 640);
        if p.video {
            let overlay = gtk::Overlay::builder().halign(gtk::Align::Center).build();
            overlay.set_child(Some(&pic));
            let play = gtk::Image::builder()
                .icon_name("media-playback-start-symbolic")
                .pixel_size(36)
                .halign(gtk::Align::Center)
                .valign(gtk::Align::Center)
                .css_classes(["osd", "circular"])
                .build();
            overlay.add_overlay(&play);
            card.append(&overlay);
        } else {
            card.append(&pic);
        }
    }
    // Compact like LINE: title (max 2 lines) + one line of description.
    // max_width_chars caps the natural width so long text can't widen the card.
    const CARD_CHARS: i32 = 24;
    if !p.title.is_empty() {
        card.append(
            &gtk::Label::builder()
                .label(&p.title)
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .lines(2)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .max_width_chars(CARD_CHARS)
                .css_classes(["line-flex-title"])
                .build(),
        );
    }
    let subline = if !p.description.is_empty() {
        p.description.as_str()
    } else {
        p.site_name.as_str()
    };
    if !subline.is_empty() {
        card.append(
            &gtk::Label::builder()
                .label(subline)
                .xalign(0.0)
                .single_line_mode(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .max_width_chars(CARD_CHARS)
                .css_classes(["dim-label", "caption"])
                .build(),
        );
    }
}

pub(super) fn append_link_chips(state: &AppState, bubble: &gtk::Box, text: &str) {
    let want_previews = state.config.borrow().link_previews;
    for url in extract_urls(text).into_iter().take(3) {
        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .width_request(260)
            .halign(gtk::Align::Start)
            .css_classes(["line-flex-card", "line-link-card"])
            .build();
        card.set_cursor_from_name(Some("pointer"));
        let click = gtk::GestureClick::new();
        {
            let url = url.clone();
            click.connect_released(move |_, _, _, _| open_uri(&url));
        }
        card.add_controller(click);
        card.set_tooltip_text(Some(&url));

        let cached = state.link_previews.borrow().get(&url).cloned();
        fill_link_card(&card, &url, cached.as_ref());
        if want_previews && cached.is_none() {
            let first_request = {
                let mut cards = state.link_cards.borrow_mut();
                let entry = cards.entry(url.clone()).or_default();
                entry.retain(|w| w.upgrade().is_some());
                let first = entry.is_empty();
                entry.push(card.downgrade());
                first
            };
            if first_request && let Err(e) = state.sidecar.link_preview(&url) {
                tracing::warn!("link preview request failed: {e}");
            }
        }
        bubble.append(&card);
    }
}

pub(super) fn clear_messages(state: &AppState) {
    stop_voice_playback(state);
    state.message_list.clear();
    state.media_slots.borrow_mut().clear();
    state.media_msgs.borrow_mut().clear();
    state.receipt_slots.borrow_mut().clear();
    state.msg_created.borrow_mut().clear();
    state.pending_rows.borrow_mut().clear();
    state.msg_rows.borrow_mut().clear();
    state.msg_reactions.borrow_mut().clear();
    state.reaction_slots.borrow_mut().clear();
    *state.oldest_loaded.borrow_mut() = None;
    *state.older_loading.borrow_mut() = false;
    *state.older_exhausted.borrow_mut() = false;
    *state.last_msg_day.borrow_mut() = None;
    *state.last_sender.borrow_mut() = None;
    state.seen_msg_ids.borrow_mut().clear();
    *state.last_incoming_id.borrow_mut() = None;
    state.media_queue.borrow_mut().clear();
    *state.media_pumping.borrow_mut() = false;
    *state.new_sep_row.borrow_mut() = None;
    *state.pending_new_below.borrow_mut() = 0;
    state.jump_banner.set_reveal_child(false);
    // Keep media_ready_paths across rebuilds so late slots can still attach.
}

pub(super) fn message_tracks_media(msg: &MessageInfo) -> bool {
    let ct = msg.content_type.to_ascii_uppercase();
    matches!(
        ct.as_str(),
        "IMAGE" | "VIDEO" | "AUDIO" | "FILE" | "STICKER"
    ) || msg.image_path.is_some()
        || msg.audio_path.is_some()
        || msg.file_path.is_some()
        || msg.flex.is_some()
}

pub(super) fn set_side_state(state: &AppState, name: &str, empty_text: Option<&str>) {
    if let Some(text) = empty_text {
        state.side_empty.set_text(text);
    }
    if name == "loading" {
        state.side_spinner.set_spinning(true);
        state.side_spinner.set_visible(true);
    }
    state.side_stack.set_visible_child_name(name);
}

pub(super) fn set_msg_state(state: &AppState, name: &str, empty_text: Option<&str>) {
    if let Some(text) = empty_text {
        state.msg_empty.set_text(text);
    }
    if name == "loading" {
        state.msg_spinner.set_spinning(true);
    }
    state.msg_stack.set_visible_child_name(name);
}

pub(super) fn preview_body_ui(msg: &MessageInfo) -> String {
    let ct = msg.content_type.to_ascii_uppercase();
    match ct.as_str() {
        "IMAGE" => crate::i18n::t("preview_photo"),
        "VIDEO" => crate::i18n::t("preview_video"),
        "STICKER" => crate::i18n::t("preview_sticker"),
        "AUDIO" => crate::i18n::t("voice_message"),
        "FILE" => crate::i18n::t("preview_file"),
        "LOCATION" => crate::i18n::t("location"),
        "FLEX" => {
            let t = msg.text.trim();
            if t.is_empty() {
                crate::i18n::t("preview_flex")
            } else {
                t.to_string()
            }
        }
        _ => {
            let t = msg.text.trim();
            if t.is_empty() {
                if ct.is_empty() {
                    crate::i18n::t("preview_message")
                } else {
                    ct.to_ascii_lowercase()
                }
            } else if t.chars().count() > 64 {
                format!("{}…", t.chars().take(63).collect::<String>())
            } else {
                t.to_string()
            }
        }
    }
}

/// Rewrite cached English (or mismatched) preview prefixes into the active UI language.
pub(super) fn localize_preview(preview: &str) -> String {
    let mut s = preview.to_string();
    let pairs = [
        ("You: ", "you"),
        ("They: ", "they"),
        ("คุณ: ", "you"),
        ("เขา: ", "they"),
        ("你: ", "you"),
        ("對方: ", "they"),
    ];
    // Chat list shows only the message body (LINE style): unread implies the
    // other side, so the "You: " / "They: " prefix is dropped.
    for (prefix, _key) in pairs {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_string();
            break;
        }
    }
    // Localized media placeholders that may appear after the who-prefix.
    let replacements = [
        ("Photo", "preview_photo"),
        ("Video", "preview_video"),
        ("Sticker", "preview_sticker"),
        ("Voice message", "voice_message"),
        ("File", "preview_file"),
        ("Flex message", "preview_flex"),
        ("Location", "location"),
        ("Message", "preview_message"),
        ("Tap to open", "tap_open"),
        ("Loading last message…", "loading_last"),
        ("Loading last message...", "loading_last"),
        ("No recent messages", "no_recent"),
        ("รูปภาพ", "preview_photo"),
        ("วิดีโอ", "preview_video"),
        ("สติกเกอร์", "preview_sticker"),
        ("ข้อความเสียง", "voice_message"),
        ("ไฟล์", "preview_file"),
        ("ข้อความ Flex", "preview_flex"),
        ("ข้อความ", "preview_message"),
        ("แตะเพื่อเปิด", "tap_open"),
        ("กำลังโหลดข้อความล่าสุด…", "loading_last"),
        ("ไม่มีข้อความล่าสุด", "no_recent"),
        ("照片", "preview_photo"),
        ("影片", "preview_video"),
        ("貼圖", "preview_sticker"),
        ("語音訊息", "voice_message"),
        ("檔案", "preview_file"),
        ("Flex 訊息", "preview_flex"),
        ("訊息", "preview_message"),
        ("點一下開啟", "tap_open"),
    ];
    if let Some((who, body)) = s.split_once(": ") {
        let mut body = body.to_string();
        for (from, key) in replacements {
            if body == from {
                body = crate::i18n::t(key);
                break;
            }
        }
        return format!("{who}: {body}");
    }
    for (from, key) in replacements {
        if s == from {
            return crate::i18n::t(key);
        }
    }
    s
}

pub(super) fn snap_adj_to_bottom(adj: &gtk::Adjustment) {
    let target = (adj.upper() - adj.page_size()).max(0.0);
    if (adj.value() - target).abs() > 0.5 {
        adj.set_value(target);
    }
}

pub(super) fn scroll_last_row_into_view(state: &AppState) {
    state.message_list.scroll_to_end();
    snap_adj_to_bottom(&state.message_scroll.vadjustment());
}

pub(super) fn scroll_messages_to_end(state: &AppState) {
    if !*state.stick_bottom.borrow() {
        return;
    }
    // Supersede any previous pin chain — overlapping clears were leaving stick=false
    // and stopping one message short of the latest.
    let pin_gen = {
        let mut g = state.scroll_pin_gen.borrow_mut();
        *g = g.saturating_add(1);
        *g
    };
    *state.scroll_pinning.borrow_mut() = true;
    state.message_list.queue_allocate();

    let state_c = state.clone();
    let step = Rc::new(RefCell::new(None::<Rc<dyn Fn(u32)>>));
    let step_fn = {
        let step = step.clone();
        let state_c = state_c.clone();
        Rc::new(move |attempt: u32| {
            if *state_c.scroll_pin_gen.borrow() != pin_gen {
                return;
            }
            if !*state_c.stick_bottom.borrow() {
                *state_c.scroll_pinning.borrow_mut() = false;
                return;
            }
            *state_c.scroll_pinning.borrow_mut() = true;
            scroll_last_row_into_view(&state_c);
            snap_adj_to_bottom(&state_c.message_scroll.vadjustment());

            let adj = state_c.message_scroll.vadjustment();
            let target = (adj.upper() - adj.page_size()).max(0.0);
            let at_bottom = adj.value() + 1.0 >= target;
            // Keep pinning across delayed ListBox allocation (~0.5–0.7s).
            // Require a few consecutive at-bottom frames so we don't stop one row short.
            if attempt >= 48 {
                *state_c.scroll_pinning.borrow_mut() = false;
                if *state_c.stick_bottom.borrow() {
                    *state_c.scroll_pinning.borrow_mut() = true;
                    scroll_last_row_into_view(&state_c);
                    snap_adj_to_bottom(&adj);
                    *state_c.scroll_pinning.borrow_mut() = false;
                }
                return;
            }
            if at_bottom && attempt >= 12 {
                // One more settle pass on the next ticks, then release.
                if attempt >= 18 {
                    *state_c.scroll_pinning.borrow_mut() = false;
                    return;
                }
            }
            let step = step.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(16), move || {
                if let Some(f) = step.borrow().as_ref() {
                    f(attempt + 1);
                }
            });
        }) as Rc<dyn Fn(u32)>
    };
    *step.borrow_mut() = Some(step_fn.clone());
    step_fn(0);
}

pub(super) fn pin_messages_to_latest(state: &AppState) {
    *state.stick_bottom.borrow_mut() = true;
    scroll_messages_to_end(state);
}

pub(super) fn state_chat_open(state: &AppState) -> bool {
    state.current_chat.borrow().is_some()
        && state.msg_stack.visible_child_name().as_deref() == Some("list")
}

pub(super) fn ensure_new_message_separator(state: &AppState) {
    if state.new_sep_row.borrow().is_some() {
        return;
    }
    let sep_row = gtk::ListBoxRow::builder()
        .selectable(false)
        .activatable(false)
        .css_classes(["line-new-sep-row"])
        .build();
    let row_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .valign(gtk::Align::Center)
        .hexpand(true)
        .css_classes(["line-new-sep"])
        .build();
    let line = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .css_classes(["line-new-sep-line"])
        .build();
    line.set_height_request(1);
    let badge = gtk::Label::builder()
        .label(crate::i18n::t("new_messages_badge"))
        .css_classes(["line-new-sep-badge"])
        .valign(gtk::Align::Center)
        .build();
    row_box.append(&line);
    row_box.append(&badge);
    sep_row.set_child(Some(&row_box));
    state.message_list.append(&sep_row);
    *state.new_sep_row.borrow_mut() = Some(sep_row);
}

pub(super) fn dismiss_new_marker(state: &AppState) {
    if let Some(row) = state.new_sep_row.borrow_mut().take() {
        state.message_list.remove(&row);
    }
    *state.pending_new_below.borrow_mut() = 0;
    update_jump_banner(state);
}

pub(super) fn update_jump_banner(state: &AppState) {
    let n = *state.pending_new_below.borrow();
    let show = n > 0 && !*state.stick_bottom.borrow();
    if show {
        let label = if n == 1 {
            crate::i18n::t("jump_new_one")
        } else {
            crate::i18n::tf("jump_new_n", &[("n", &n.to_string())])
        };
        state.jump_banner_label.set_text(&label);
    }
    state.jump_banner.set_reveal_child(show);
}

pub(super) fn jump_to_latest(state: &AppState) {
    *state.pending_new_below.borrow_mut() = 0;
    update_jump_banner(state);
    pin_messages_to_latest(state);
    if let Some(mid) = state.current_chat.borrow().clone() {
        mark_chat_read(state, &mid);
        clear_unread_badge(state, &mid);
    }
}
