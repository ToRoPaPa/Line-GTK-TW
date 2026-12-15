use super::*;
use crate::protocol::{FlexImage, FlexInfo};

use std::cell::Cell;
use std::time::Duration;

struct PreviewJob {
    slot: glib::WeakRef<gtk::Box>,
    start: Box<dyn FnOnce(&AppState)>,
}

#[derive(Default)]
pub(super) struct PreviewQueue {
    pending: RefCell<Vec<PreviewJob>>,
    scheduled: Cell<bool>,
}

impl PreviewQueue {
    pub(super) fn clear(&self) {
        self.pending.borrow_mut().clear();
    }
}

pub(super) fn wire(state: &AppState) {
    let adjustment = state.message_scroll.vadjustment();
    let s = state.clone();
    adjustment.connect_changed(move |_| schedule_previews(&s));
    let s = state.clone();
    adjustment.connect_value_changed(move |_| schedule_previews(&s));
}

fn schedule_previews(state: &AppState) {
    if state.flex_previews.pending.borrow().is_empty()
        || state.flex_previews.scheduled.replace(true)
    {
        return;
    }
    let state = state.clone();
    // Let layout and the initial scroll to the latest message settle first.
    glib::timeout_add_local_once(Duration::from_millis(40), move || {
        state.flex_previews.scheduled.set(false);
        let viewport = &state.message_scroll;
        let mut visible = Vec::new();
        let mut pending = state.flex_previews.pending.borrow_mut();
        let jobs = std::mem::take(&mut *pending);
        for job in jobs {
            let Some(slot) = job.slot.upgrade() else {
                continue;
            };
            let bounds = slot
                .is_mapped()
                .then(|| slot.compute_bounds(viewport))
                .flatten();
            if let Some(bounds) = bounds.filter(|bounds| {
                bounds.height() > 0.0
                    && bounds.y() + bounds.height() > 0.0
                    && bounds.y() < viewport.height() as f32
            }) {
                visible.push((bounds.y(), job.start));
            } else {
                pending.push(job);
            }
        }
        drop(pending);
        // Start with the newest visible card when opening a thread.
        visible.sort_by(|(a, _), (b, _)| b.total_cmp(a));
        for (_, start) in visible {
            start(&state);
        }
    });
}

fn handle_flex_action(state: &AppState, chat_mid: &str, message_id: &str, action: &FlexAction) {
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

pub(super) fn append(state: &AppState, bubble: &gtk::Box, msg: &MessageInfo, flex: &FlexInfo) {
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .css_classes(["line-flex-card"])
        .build();
    match flex.pages.as_slice() {
        [] => card.append(&card_page(state, msg, flex)),
        [only] => card.append(&card_page(state, msg, only)),
        pages => {
            let stack = gtk::Stack::builder()
                .hhomogeneous(false)
                .vhomogeneous(false)
                .build();
            let count = pages.len();
            for (index, page) in pages.iter().enumerate() {
                stack.add_named(&card_page(state, msg, page), Some(&index.to_string()));
            }
            card.append(&stack);
            card.append(&carousel_controls(&stack, count));
        }
    }
    bubble.append(&card);
}

fn carousel_controls(stack: &gtk::Stack, count: usize) -> gtk::Box {
    let row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .css_classes(["line-flex-carousel-controls"])
        .build();
    let previous = gtk::Button::builder()
        .icon_name("go-previous-symbolic")
        .tooltip_text(crate::i18n::t("flex_previous"))
        .css_classes(["flat", "circular"])
        .build();
    let page = gtk::Label::builder()
        .hexpand(true)
        .css_classes(["dim-label", "caption"])
        .build();
    let next = gtk::Button::builder()
        .icon_name("go-next-symbolic")
        .tooltip_text(crate::i18n::t("flex_next"))
        .css_classes(["flat", "circular"])
        .build();
    row.append(&previous);
    row.append(&page);
    row.append(&next);
    for (button, step) in [(&previous, -1), (&next, 1)] {
        let stack = stack.downgrade();
        button.connect_clicked(move |_| {
            if let Some(stack) = stack.upgrade()
                && let Some(index) = page_index(&stack).checked_add_signed(step)
                && index < count
            {
                stack.set_visible_child_name(&index.to_string());
            }
        });
    }
    page.set_text(&format!("1 / {count}"));
    previous.set_sensitive(false);
    stack.connect_visible_child_name_notify(move |stack| {
        let index = page_index(stack);
        page.set_text(&format!("{} / {count}", index + 1));
        previous.set_sensitive(index > 0);
        next.set_sensitive(index + 1 < count);
    });
    row
}

fn page_index(stack: &gtk::Stack) -> usize {
    stack
        .visible_child_name()
        .and_then(|name| name.parse().ok())
        .unwrap_or(0)
}

fn card_page(state: &AppState, msg: &MessageInfo, flex: &FlexInfo) -> gtk::Box {
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .build();
    let images = gtk::Box::new(gtk::Orientation::Vertical, 8);
    card.append(&images);

    let title = if flex.alt_text.is_empty() {
        &msg.text
    } else {
        &flex.alt_text
    };
    let heading = gtk::Label::builder()
        .label(title)
        .visible(!title.is_empty())
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .max_width_chars(24)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .lines(3)
        .tooltip_text(title)
        .css_classes(["line-flex-title"])
        .build();
    card.append(&heading);
    for text in flex.texts.iter().filter(|&text| text != title).take(6) {
        card.append(
            &gtk::Label::builder()
                .label(text)
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .max_width_chars(24)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .lines(3)
                .tooltip_text(text)
                .css_classes(["dim-label"])
                .build(),
        );
    }

    let chat = state.current_chat.borrow().clone().unwrap_or_default();
    let action_list = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let actions: gtk::Widget = if flex.actions.len() > 4 {
        gtk::Expander::builder()
            .label(crate::i18n::t("flex_links"))
            .child(&action_list)
            .build()
            .upcast()
    } else {
        action_list.clone().upcast()
    };
    actions.set_visible(!flex.actions.is_empty());
    card.append(&actions);
    let mut links = Vec::new();
    for (idx, action) in flex.actions.iter().take(24).enumerate() {
        let label = action_label(action, idx);
        let button = gtk::Button::builder()
            .label(&label)
            .hexpand(true)
            .css_classes(["line-flex-action"])
            .build();
        wire_action(&button, state, &chat, &msg.id, action);
        action_list.append(&button);
        links.push((action.clone(), button.downgrade()));
    }
    let previews = &flex.images[..flex.images.len().min(4)];
    let remaining_images = Rc::new(Cell::new(previews.len()));
    let summary = flex.texts.is_empty().then(|| heading.downgrade());
    // An image-only card can use its hotspots once the artwork is ready.
    if summary.is_some()
        && !previews.is_empty()
        && links.iter().all(|(action, _)| {
            previews
                .iter()
                .any(|image| image.regions.iter().any(|region| &region.action == action))
        })
    {
        heading.set_visible(false);
        actions.set_visible(false);
    }
    let actions = actions.downgrade();
    let links = Rc::new(links);

    for image in previews {
        let slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let placeholder = image_placeholder(image);
        slot.append(&placeholder);
        images.append(&slot);
        let state = state.clone();
        let image = image.clone();
        let cache_path = msg.flex_image_paths.get(&image.url).cloned();
        let chat = chat.clone();
        let msg_id = msg.id.clone();
        let alt = title.clone();
        let links = links.clone();
        let actions = actions.clone();
        let summary = summary.clone();
        let remaining_images = remaining_images.clone();
        let queued = Cell::new(false);
        slot.connect_map(move |slot| {
            if !queued.replace(true) {
                let (image, cache_path, chat, msg_id, alt) = (
                    image.clone(),
                    cache_path.clone(),
                    chat.clone(),
                    msg_id.clone(),
                    alt.clone(),
                );
                let links = links.clone();
                let actions = actions.clone();
                let summary = summary.clone();
                let remaining_images = remaining_images.clone();
                let weak_slot = slot.downgrade();
                state.flex_previews.pending.borrow_mut().push(PreviewJob {
                    slot: weak_slot.clone(),
                    start: Box::new(move |state| {
                        let state = state.clone();
                        glib::spawn_future_local(async move {
                            let frames = load_image(&state, &image.url, cache_path).await;
                            let Some(slot) = weak_slot.upgrade() else {
                                return;
                            };
                            let picture = frames.and_then(|frames| {
                                image_view(&state, &chat, &msg_id, &alt, &image, frames)
                            });
                            if let Some(placeholder) = slot.first_child() {
                                slot.remove(&placeholder);
                            }
                            let loaded = picture.is_some();
                            if let Some(picture) = picture {
                                slot.append(&picture);
                                for (action, button) in links.iter() {
                                    if image.regions.iter().any(|region| &region.action == action)
                                        && let Some(button) = button.upgrade()
                                    {
                                        button.set_visible(false);
                                    }
                                }
                                remaining_images.set(remaining_images.get() - 1);
                            } else {
                                slot.set_visible(false);
                            }

                            let has_fallbacks = links.iter().any(|(_, button)| {
                                button.upgrade().is_some_and(|button| button.is_visible())
                            });
                            if let Some(actions) = actions.upgrade()
                                && (!loaded || !has_fallbacks)
                            {
                                actions.set_visible(has_fallbacks);
                            }
                            if let Some(summary) = summary.and_then(|label| label.upgrade()) {
                                if !loaded {
                                    summary.set_visible(!alt.is_empty());
                                } else if remaining_images.get() == 0 && !has_fallbacks {
                                    summary.set_visible(false);
                                }
                            }
                            if state.current_chat.borrow().as_deref() == Some(chat.as_str()) {
                                scroll_messages_to_end(&state);
                            }
                        });
                    }),
                });
            }
            schedule_previews(&state);
        });
    }
    card
}

async fn load_image(
    state: &AppState,
    url: &str,
    cache_path: Option<String>,
) -> Option<crate::sticker_anim::AnimFrames> {
    if let Some(path) = cache_path
        && let Some(frames) = decode_image(path).await
    {
        return Some(frames);
    }
    let result = request_payload(state, "flex_image", serde_json::json!({"url": url})).await?;
    decode_image(result["path"].as_str()?.to_owned()).await
}

async fn decode_image(path: String) -> Option<crate::sticker_anim::AnimFrames> {
    gio::spawn_blocking(move || crate::sticker_anim::load_scaled(&path, 1040, false))
        .await
        .ok()
        .flatten()
}

fn image_size(image: &FlexImage, fallback_ratio: f64) -> (i32, i32) {
    let ratio = image
        .ratio
        .filter(|[w, h]| *w > 0 && *h > 0)
        .map_or(fallback_ratio, |[w, h]| f64::from(w) / f64::from(h));
    let width = (520.0 * ratio).clamp(1.0, 304.0).round();
    let height = (width / ratio).clamp(1.0, 520.0).round();
    (width as i32, height as i32)
}

fn image_placeholder(image: &FlexImage) -> gtk::Box {
    let (width, height) = image_size(image, 4.0 / 3.0);
    let placeholder = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .halign(gtk::Align::Start)
        .width_request(width)
        .height_request(height)
        .tooltip_text(crate::i18n::t("loading_image"))
        .css_classes(["line-flex-image"])
        .build();
    placeholder.append(
        &gtk::Spinner::builder()
            .spinning(true)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .vexpand(true)
            .css_classes(["dim-label"])
            .build(),
    );
    placeholder
}

fn image_view(
    state: &AppState,
    chat: &str,
    message_id: &str,
    alt: &str,
    image: &FlexImage,
    frames: crate::sticker_anim::AnimFrames,
) -> Option<gtk::Overlay> {
    let frame = frames.frames.first()?;
    let (width, height) = image_size(image, f64::from(frame.width) / f64::from(frame.height));
    let pixbuf = raw_frame_to_pixbuf(frame)?;
    let picture = gtk::DrawingArea::builder()
        .content_width(width)
        .content_height(height)
        .accessible_role(gtk::AccessibleRole::Img)
        .build();
    picture.update_property(&[gtk::accessible::Property::Label(alt)]);
    picture.set_draw_func(move |_, cr, width, height| {
        let (width, height) = (f64::from(width), f64::from(height));
        let (source_width, source_height) = (f64::from(pixbuf.width()), f64::from(pixbuf.height()));
        let scale = (width / source_width).max(height / source_height);
        if cr.save().is_ok() {
            cr.translate(
                (width - source_width * scale) / 2.0,
                (height - source_height * scale) / 2.0,
            );
            cr.scale(scale, scale);
            gdk::prelude::GdkCairoContextExt::set_source_pixbuf(cr, &pixbuf, 0.0, 0.0);
            let _ = cr.paint();
            let _ = cr.restore();
        }
    });
    let overlay = gtk::Overlay::builder()
        .child(&picture)
        .width_request(width)
        .height_request(height)
        .halign(gtk::Align::Start)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["line-flex-image"])
        .build();

    let mut areas = Vec::new();
    for (index, region) in image.regions.iter().take(25).enumerate() {
        let button = gtk::Button::builder()
            .css_classes(["flat", "line-flex-region"])
            .build();
        let label = action_label(&region.action, index);
        button.update_property(&[gtk::accessible::Property::Label(&label)]);
        button.set_cursor_from_name(Some("pointer"));
        wire_action(&button, state, chat, message_id, &region.action);
        overlay.add_overlay(&button);
        areas.push((button.downgrade(), region.rect));
    }
    if !areas.is_empty() {
        overlay.connect_get_child_position(move |overlay, child| {
            let (_, rect) = areas.iter().find(|(button, _)| {
                button
                    .upgrade()
                    .is_some_and(|button| button.upcast_ref::<gtk::Widget>() == child)
            })?;
            let picture = overlay.child()?;
            Some(region_rect(*rect, picture.width(), picture.height()))
        });
    }
    Some(overlay)
}

fn region_rect(
    [x, y, width, height]: [u16; 4],
    total_width: i32,
    total_height: i32,
) -> gdk::Rectangle {
    let coord = |value: u32, extent: i32| {
        (f64::from(value.min(10000)) * f64::from(extent) / 10000.0).round() as i32
    };
    let left = coord(x.into(), total_width);
    let top = coord(y.into(), total_height);
    let right = coord(u32::from(x) + u32::from(width), total_width);
    let bottom = coord(u32::from(y) + u32::from(height), total_height);
    gdk::Rectangle::new(left, top, right - left, bottom - top)
}

fn action_label(action: &FlexAction, index: usize) -> String {
    if action.uri.as_deref() == Some(action.label.as_str()) || action.label.is_empty() {
        format!("{} {}", crate::i18n::t("open_link"), index + 1)
    } else {
        action.label.clone()
    }
}

fn wire_action(
    button: &gtk::Button,
    state: &AppState,
    chat: &str,
    message_id: &str,
    action: &FlexAction,
) {
    button.set_tooltip_text(action.uri.as_deref().or(Some(&action.label)));
    let (state, chat, message_id, action) = (
        state.clone(),
        chat.to_owned(),
        message_id.to_owned(),
        action.clone(),
    );
    button.connect_clicked(move |_| handle_flex_action(&state, &chat, &message_id, &action));
}
