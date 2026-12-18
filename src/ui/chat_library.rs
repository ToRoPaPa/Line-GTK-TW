//! Read-only, chat-scoped notes and albums. Each page owns its pagination
//! controls. Late responses cannot populate another room or a popped page.
use super::image_gallery::{AlbumPhotos, album_media_query};
use super::*;
use crate::i18n::{t, tf};
use libadwaita::{NavigationPage, NavigationView};
use serde_json::{Value, json};

pub(super) fn wire(state: &AppState, button: &gtk::MenuButton) {
    button.set_tooltip_text(Some(&t("library")));
    let menu = gtk::Popover::new();
    let items = gtk::Box::new(gtk::Orientation::Vertical, 2);
    for (kind, icon) in [
        ("notes", "document-edit-symbolic"),
        ("albums", "folder-pictures-symbolic"),
    ] {
        let item = gtk::Button::builder().css_classes(["flat"]).build();
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.append(&gtk::Image::from_icon_name(icon));
        row.append(&gtk::Label::new(Some(&t(kind))));
        item.set_child(Some(&row));
        let pop = menu.downgrade();
        let s = state.clone();
        item.connect_clicked(move |_| {
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
            open(&s, kind);
        });
        items.append(&item);
    }
    menu.set_child(Some(&items));
    button.set_popover(Some(&menu));
}

pub(super) fn open(s: &AppState, kind: &str) {
    let Some(chat) = s.current_chat.borrow().clone() else {
        toast(s, &t("library_chat"));
        return;
    };
    let nav = NavigationView::new();
    let win = libadwaita::Window::builder()
        .transient_for(&s.window)
        .destroy_with_parent(true)
        .default_width(if kind == "albums" { 760 } else { 620 })
        .default_height(680)
        .title(t(kind))
        .content(&nav)
        .build();
    let title = format!("{} · {}", t(kind), s.chat_title.text());
    push(s, &nav, &title, json!({"kind":kind,"chat":chat}));
    win.present();
}

fn push(state: &AppState, nav: &NavigationView, title: &str, query: Value) {
    let list = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&list)
        .build();
    let layout = libadwaita::ToolbarView::new();
    layout.add_top_bar(&libadwaita::HeaderBar::new());
    layout.set_content(Some(&scroll));
    nav.push(&NavigationPage::new(&layout, title));
    if query["kind"] == "albums" {
        album_grid(state, &list, &scroll, query);
    } else if query["kind"] == "post" {
        // The list stores the entire note even though the label shows three lines.
        // Keep it visible if the detail endpoint fails, and load replies separately.
        let mut request = query;
        let snapshot = request
            .as_object_mut()
            .and_then(|o| o.remove("snapshot"))
            .unwrap_or_default();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
        list.append(&content);
        append_item(state, &content, &request, &snapshot);
        refresh_post(state, &content, request.clone(), snapshot);
        list.append(
            &gtk::Label::builder()
                .label(t("comments"))
                .css_classes(["heading"])
                .xalign(0.)
                .build(),
        );
        request["kind"] = json!("comments");
        load(state, &list, request, None);
    } else {
        let album = (query["kind"] == "photos")
            .then(|| Rc::new(RefCell::new(AlbumPhotos::new(query.clone()))));
        load(state, &list, query, album);
    }
}

async fn request(state: &AppState, query: Value) -> Option<Value> {
    request_payload(state, "browse_chat", query).await
}

fn action(
    state: &AppState,
    list: &gtk::Box,
    query: Value,
    label: &str,
    album: Option<Rc<RefCell<AlbumPhotos>>>,
) {
    let btn = gtk::Button::builder()
        .label(label)
        .halign(gtk::Align::Center)
        .build();
    let s = state.clone();
    btn.connect_clicked(move |b| {
        if let Some(parent) = b.parent().and_downcast::<gtk::Box>() {
            parent.remove(b);
            load(&s, &parent, query.clone(), album.clone());
        }
    });
    list.append(&btn);
}

fn load(
    state: &AppState,
    list: &gtk::Box,
    mut query: Value,
    album: Option<Rc<RefCell<AlbumPhotos>>>,
) {
    let spinner = gtk::Spinner::builder().spinning(true).build();
    list.append(&spinner);
    let weak = list.downgrade();
    let s = state.clone();
    glib::spawn_future_local(async move {
        let response = request(&s, query.clone()).await;
        let Some(list) = weak.upgrade() else { return };
        list.remove(&spinner);
        let Some(page) = response else {
            action(&s, &list, query, &t("library_error"), album);
            return;
        };
        let kind = query["kind"].as_str().unwrap_or_default();
        let items = page["items"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        if kind == "photos" {
            gallery(&s, &list, &query, items, album.as_ref());
        } else {
            for item in items {
                append_item(&s, &list, &query, item);
            }
        }
        let next = match &album {
            Some(album) => album.borrow_mut().set_next(&page["next"]),
            None => page["next"]
                .as_str()
                .filter(|v| !v.is_empty())
                .map(str::to_owned),
        };
        if let Some(next) = next {
            query["cursor"] = json!(next);
            action(&s, &list, query, &t("library_more"), album);
        } else if items.is_empty()
            && (list.first_child().is_none() || (kind == "comments" && query["cursor"].is_null()))
        {
            list.append(&gtk::Label::new(Some(&t("library_empty"))));
        }
    });
}

fn merge_post(snapshot: &Value, detail: &Value) -> Value {
    let mut merged = snapshot.clone();
    if !detail["id"].is_null() && detail["id"] != "" && detail["id"] != snapshot["id"] {
        return merged;
    }
    for key in ["text", "author"] {
        if detail[key].as_str().is_some_and(|s| !s.is_empty()) {
            merged[key] = detail[key].clone();
        }
    }
    if detail["images"].as_array().is_some_and(|a| !a.is_empty()) {
        merged["images"] = detail["images"].clone();
    }
    if detail["time"].as_i64().is_some_and(|n| n > 0) {
        merged["time"] = detail["time"].clone();
    }
    merged
}

fn refresh_post(state: &AppState, content: &gtk::Box, query: Value, snapshot: Value) {
    let weak = content.downgrade();
    let s = state.clone();
    glib::spawn_future_local(async move {
        let response = request(&s, query.clone()).await;
        let Some(content) = weak.upgrade() else {
            return;
        };
        if let Some(item) = response.as_ref().and_then(|r| r["items"].get(0)) {
            let merged = merge_post(&snapshot, item);
            if merged != snapshot {
                while let Some(child) = content.first_child() {
                    content.remove(&child);
                }
                append_item(&s, &content, &query, &merged);
            }
            return;
        }
        let retry = gtk::Button::builder()
            .icon_name("view-refresh-symbolic")
            .tooltip_text(t("library_refresh"))
            .css_classes(["flat", "circular"])
            .halign(gtk::Align::End)
            .build();
        retry.connect_clicked(move |btn| {
            if let Some(parent) = btn.parent().and_downcast::<gtk::Box>() {
                parent.remove(btn);
                refresh_post(&s, &parent, query.clone(), snapshot.clone());
            }
        });
        content.append(&retry);
    });
}

fn append_item(state: &AppState, list: &gtk::Box, query: &Value, item: &Value) {
    let kind = query["kind"].as_str().unwrap_or_default();
    let link = kind == "notes";
    let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let mut meta = Vec::new();
    if let Some(name) = item["author"].as_str().filter(|x| !x.is_empty()) {
        meta.push(name.to_owned());
    }
    if let Some(ms) = item["time"].as_i64().filter(|x| *x > 0)
        && let Some(dt) = chrono::DateTime::from_timestamp_millis(ms)
    {
        meta.push(
            dt.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string(),
        );
    }
    if !meta.is_empty() {
        card.append(
            &gtk::Label::builder()
                .label(meta.join(" · "))
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .xalign(0.)
                .css_classes(["dim-label", "caption"])
                .build(),
        );
    }
    let text = item["text"]
        .as_str()
        .filter(|x| !x.is_empty())
        .map(String::from)
        .unwrap_or_else(|| t("library_attachment"));
    let body = gtk::Label::builder()
        .label(&text)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.)
        .selectable(!link)
        .hexpand(true)
        .build();
    card.append(&body);
    if link && let Some(id) = item["id"].as_str().filter(|x| !x.is_empty()) {
        body.set_ellipsize(gtk::pango::EllipsizeMode::End);
        body.set_lines(3);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.append(&card);
        row.append(&gtk::Image::from_icon_name("go-next-symbolic"));
        let button = gtk::Button::builder()
            .child(&row)
            .css_classes(["card"])
            .build();
        let s = state.clone();
        let next = json!({"kind":"post","chat":query["chat"],"id":id,"snapshot":item});
        let title = t("notes");
        button.connect_clicked(move |b| {
            if let Some(nav) = b
                .ancestor(NavigationView::static_type())
                .and_downcast::<NavigationView>()
            {
                push(&s, &nav, &title, next.clone());
            }
        });
        list.append(&button);
    } else {
        list.append(&card);
        if let Some(images) = item["images"].as_array() {
            let photos: Vec<_> = images.iter().map(|oid| json!({"oid":oid})).collect();
            gallery(state, list, query, &photos, None);
        }
        list.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    }
}

fn gallery(
    state: &AppState,
    list: &gtk::Box,
    query: &Value,
    items: &[Value],
    album: Option<&Rc<RefCell<AlbumPhotos>>>,
) {
    if items.is_empty() {
        return;
    }
    let grid = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .min_children_per_line(1)
        .max_children_per_line(3)
        .homogeneous(true)
        .column_spacing(5)
        .row_spacing(5)
        .css_classes(["library-grid"])
        .build();
    list.append(&grid);
    let mut previews = Vec::new();
    for item in items {
        let video = item["video"] == true;
        let Some(id) = item["oid"].as_str().filter(|id| !id.is_empty()) else {
            continue;
        };
        let album_photo = if let Some(album) = album.filter(|_| !video) {
            let Some(photo) = album.borrow_mut().include(id) else {
                continue;
            };
            Some((album, photo))
        } else {
            None
        };
        let btn = gtk::Button::builder()
            .width_request(130)
            .height_request(180)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["flat", "library-photo"])
            .build();
        grid.insert(&btn, -1);
        let q = album_media_query(query, id, video);
        if video {
            btn.set_icon_name("media-playback-start-symbolic");
            wire_media(state, &btn, q);
        } else {
            btn.set_child(Some(&gtk::Spinner::builder().spinning(true).build()));
            if let Some((album, photo)) = album_photo {
                let album = album.clone();
                let selected = photo.clone();
                let s = state.clone();
                btn.set_tooltip_text(Some(&t("media_open_image")));
                btn.connect_clicked(move |button| {
                    if let Some(parent) = button.root().and_downcast::<gtk::Window>() {
                        album.borrow().open(&s, &parent, &selected);
                    }
                });
                previews.push((btn.downgrade(), q, Some(photo)));
            } else {
                btn.set_sensitive(false);
                previews.push((btn.downgrade(), q, None));
            }
        }
    }
    // Load one image at a time. Videos are only fetched on click.
    let s = state.clone();
    glib::spawn_future_local(async move {
        for (weak, q, album_photo) in previews {
            let Some(btn) = weak.upgrade() else { break };
            if let Some(photo) = album_photo {
                let path = match photo.cached_path() {
                    Some(path) => Some(path),
                    None => library_media_path(&s, &q).await,
                };
                if let Some(path) = path {
                    photo.remember_path(&path);
                    if show_photo_thumbnail(&btn, &path).await {
                        continue;
                    }
                }
                btn.set_icon_name("image-missing-symbolic");
                continue;
            }
            if !show_media(&s, &btn, &q).await {
                btn.set_icon_name("view-refresh-symbolic");
                btn.set_tooltip_text(Some(&t("library_error")));
                wire_media(&s, &btn, q);
            }
            btn.set_sensitive(true);
        }
    });
}

fn wire_media(state: &AppState, btn: &gtk::Button, q: Value) {
    let s = state.clone();
    let handler = Rc::new(RefCell::new(None));
    let slot = handler.clone();
    let id = btn.connect_clicked(move |b| {
        b.set_sensitive(false);
        let (s, b, q, slot) = (s.clone(), b.clone(), q.clone(), slot.clone());
        glib::spawn_future_local(async move {
            if show_media(&s, &b, &q).await {
                if let Some(id) = slot.borrow_mut().take() {
                    b.disconnect(id);
                }
            } else {
                b.set_tooltip_text(Some(&t("library_error")));
            }
            b.set_sensitive(true);
        });
    });
    *handler.borrow_mut() = Some(id);
}

async fn library_media_path(state: &AppState, query: &Value) -> Option<String> {
    let result = request(state, query.clone()).await?;
    result["path"].as_str().map(str::to_owned)
}

async fn show_photo_thumbnail(btn: &gtk::Button, path: &str) -> bool {
    let file = path.to_owned();
    let Ok(Some(frames)) =
        gio::spawn_blocking(move || crate::sticker_anim::load_scaled(&file, 360, false)).await
    else {
        return false;
    };
    let pic = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Cover)
        .can_shrink(true)
        .build();
    apply_frames_to_picture(&pic, frames, false);
    btn.set_child(Some(&pic));
    true
}

async fn show_media(state: &AppState, btn: &gtk::Button, q: &Value) -> bool {
    let Some(path) = library_media_path(state, q).await else {
        return false;
    };
    let video = q["video"] == true;
    let (kind, name) = if video {
        ("VIDEO", "video.mp4")
    } else {
        ("IMAGE", "photo.jpg")
    };
    if !video && !show_photo_thumbnail(btn, &path).await {
        return false;
    }
    if btn.root().is_none() {
        return false;
    }
    btn.set_tooltip_text(None);
    if video {
        open_media_viewer(state, &path, kind, name);
    }
    let s = state.clone();
    btn.connect_clicked(move |_| open_media_viewer(&s, &path, kind, name));
    true
}

struct Cover {
    tile: glib::WeakRef<gtk::Overlay>,
    query: Value,
}

// Keep the grid responsive when the account has years of albums. Re-evaluate
// visibility after each download so a long scroll reprioritizes the next one.
fn watch_covers(
    state: &AppState,
    scroll: &gtk::ScrolledWindow,
    queue: Rc<RefCell<Vec<Cover>>>,
) -> async_channel::Sender<()> {
    let (tx, rx) = async_channel::bounded(1);
    let changes = tx.clone();
    scroll.vadjustment().connect_changed(move |_| {
        let _ = changes.try_send(());
    });
    let on_scroll = tx.clone();
    scroll.vadjustment().connect_value_changed(move |_| {
        let _ = on_scroll.try_send(());
    });
    let view = scroll.downgrade();
    let s = state.clone();
    glib::spawn_future_local(async move {
        while rx.recv().await.is_ok() {
            loop {
                let job = {
                    let Some(scroll) = view.upgrade() else { return };
                    let mut queue = queue.borrow_mut();
                    let Some(index) = queue.iter().position(|c| {
                        c.tile
                            .upgrade()
                            .and_then(|tile| tile.compute_bounds(&scroll))
                            .is_some_and(|rect| {
                                rect.height() > 0.
                                    && rect.y() + rect.height() > -100.
                                    && rect.y() < scroll.height() as f32 + 100.
                            })
                    }) else {
                        break;
                    };
                    queue.remove(index)
                };
                let Some(data) = request(&s, job.query).await else {
                    continue;
                };
                let Some(path) = data["path"].as_str().map(String::from) else {
                    continue;
                };
                let Ok(Some(frames)) = gio::spawn_blocking(move || {
                    crate::sticker_anim::load_scaled(&path, 480, false)
                })
                .await
                else {
                    continue;
                };
                let Some(tile) = job.tile.upgrade() else {
                    continue;
                };
                let photo = gtk::Picture::builder()
                    .content_fit(gtk::ContentFit::Cover)
                    .can_shrink(true)
                    .build();
                apply_frames_to_picture(&photo, frames, false);
                tile.add_overlay(&photo);
                if let Some(icon) = tile.child() {
                    icon.set_opacity(0.);
                }
            }
        }
    });
    tx
}

fn album_grid(state: &AppState, list: &gtk::Box, scroll: &gtk::ScrolledWindow, mut query: Value) {
    let grid = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .min_children_per_line(1)
        .max_children_per_line(4)
        .homogeneous(true)
        .column_spacing(14)
        .row_spacing(18)
        .css_classes(["library-grid"])
        .build();
    list.append(&grid);
    let covers = Rc::new(RefCell::new(Vec::new()));
    let wake = watch_covers(state, scroll, covers.clone());
    let weak = list.downgrade();
    let grid = grid.downgrade();
    let s = state.clone();
    glib::spawn_future_local(async move {
        let mut ids = HashSet::new();
        let mut cursors = HashSet::new();
        let mut pages = 0;
        loop {
            let spinner = gtk::Spinner::builder().spinning(true).build();
            let Some(parent) = weak.upgrade() else { return };
            parent.append(&spinner);
            drop(parent);
            let page = request(&s, query.clone()).await;
            let (Some(list), Some(grid)) = (weak.upgrade(), grid.upgrade()) else {
                return;
            };
            list.remove(&spinner);
            let mut label = "library_error";
            if let Some(page) = page {
                for album in page["items"].as_array().into_iter().flatten() {
                    let Some(id) = album["id"].as_str() else {
                        continue;
                    };
                    if ids.insert(id.to_owned()) {
                        let (button, cover) = album_tile(&s, &query, album);
                        if album["count"] != 0 {
                            covers.borrow_mut().push(cover);
                        }
                        grid.insert(&button, -1);
                    }
                }
                // A short first page does not change the scroll range. Wait
                // until GTK has allocated the tiles before checking visibility.
                let notify = wake.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(80), move || {
                    let _ = notify.try_send(());
                });
                let next = page["next"].as_str().unwrap_or_default();
                if next.is_empty() || !cursors.insert(next.to_owned()) {
                    if ids.is_empty() {
                        grid.set_visible(false);
                        list.append(
                            &libadwaita::StatusPage::builder()
                                .icon_name("folder-pictures-symbolic")
                                .title(t("library_empty"))
                                .build(),
                        );
                    }
                    break;
                }
                query["cursor"] = json!(next);
                pages += 1;
                if pages < 20 {
                    continue;
                }
                label = "library_more";
            }
            // Keep existing tiles and resume at the same cursor after an error.
            let button = gtk::Button::builder()
                .label(t(label))
                .halign(gtk::Align::Center)
                .build();
            let (tx, rx) = async_channel::bounded(1);
            button.connect_clicked(move |b| {
                b.set_sensitive(false);
                let _ = tx.try_send(());
            });
            list.append(&button);
            drop(button);
            drop(list);
            drop(grid);
            if rx.recv().await.is_err() {
                return;
            }
            if let Some(list) = weak.upgrade()
                && let Some(last) = list.last_child()
            {
                list.remove(&last);
            }
            pages = 0;
        }
    });
}

fn album_tile(state: &AppState, query: &Value, album: &Value) -> (gtk::Button, Cover) {
    let name = album["text"]
        .as_str()
        .filter(|v| !v.is_empty())
        .map(String::from)
        .unwrap_or_else(|| t("albums"));
    let tile = gtk::Overlay::builder()
        .height_request(146)
        .width_request(184)
        .hexpand(true)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["library-cover"])
        .build();
    tile.set_child(Some(
        &gtk::Image::builder()
            .icon_name("folder-pictures-symbolic")
            .pixel_size(38)
            .build(),
    ));
    let content = gtk::Box::new(gtk::Orientation::Vertical, 5);
    content.append(&tile);
    let title = gtk::Label::builder()
        .label(&name)
        .xalign(0.)
        .margin_top(4)
        .max_width_chars(18)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["heading"])
        .build();
    content.append(&title);
    let mut details = Vec::new();
    if let Some(ms) = album["time"].as_i64().filter(|x| *x > 0)
        && let Some(dt) = chrono::DateTime::from_timestamp_millis(ms)
    {
        details.push(
            dt.with_timezone(&chrono::Local)
                .format("%Y.%m.%d")
                .to_string(),
        );
    }
    if let Some(n) = album["count"].as_u64() {
        details.push(tf("library_photos", &[("n", &n.to_string())]));
    }
    let detail = gtk::Label::builder()
        .label(details.join("  ·  "))
        .xalign(0.)
        .css_classes(["caption", "dim-label"])
        .build();
    content.append(&detail);
    let button = gtk::Button::builder()
        .child(&content)
        .tooltip_text(&name)
        .css_classes(["flat", "library-album"])
        .build();
    let s = state.clone();
    let room = album.get("roomId").unwrap_or(&query["chat"]);
    let page = json!({"kind":"photos","chat":room,"id":album["id"]});
    button.connect_clicked(move |b| {
        if let Some(nav) = b
            .ancestor(NavigationView::static_type())
            .and_downcast::<NavigationView>()
        {
            push(&s, &nav, &name, page.clone());
        }
    });
    (
        button,
        Cover {
            tile: tile.downgrade(),
            query: json!({"kind":"cover","chat":room,"id":album["id"],"oid":album["cover"]}),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_post_preserves_list_content() {
        let listed = json!({"id":"1","text":"note","author":"A","images":["photo"]});
        let updated = merge_post(
            &listed,
            &json!({"id":"1","text":"full note","images":[],"author":""}),
        );
        assert_eq!(updated["images"], listed["images"]);
        assert_eq!(updated["author"], "A");
        assert_eq!(updated["text"], "full note");
        assert_eq!(
            merge_post(&listed, &json!({"id":"2","text":"other"})),
            listed
        );
    }
}
