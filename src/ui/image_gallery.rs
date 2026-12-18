use super::*;
use crate::i18n::t;
use serde_json::{Value, json};
use std::cell::Cell;

#[derive(Clone)]
pub(super) struct AlbumPhoto {
    id: String,
    path: Rc<RefCell<Option<String>>>,
}

impl AlbumPhoto {
    fn new(id: &str) -> Self {
        Self {
            id: id.into(),
            path: Rc::new(RefCell::new(None)),
        }
    }

    pub(super) fn cached_path(&self) -> Option<String> {
        self.path
            .borrow()
            .as_ref()
            .filter(|path| std::path::Path::new(path).is_file())
            .cloned()
    }

    pub(super) fn remember_path(&self, path: &str) {
        *self.path.borrow_mut() = Some(path.to_owned());
    }
}

pub(super) struct AlbumPhotos {
    query: Value,
    photos: Vec<AlbumPhoto>,
    ids: HashSet<String>,
    cursor: Option<String>,
    cursors: HashSet<String>,
}

impl AlbumPhotos {
    pub(super) fn new(query: Value) -> Self {
        Self {
            query,
            photos: Vec::new(),
            ids: HashSet::new(),
            cursor: None,
            cursors: HashSet::new(),
        }
    }

    pub(super) fn include(&mut self, id: &str) -> Option<AlbumPhoto> {
        if !self.ids.insert(id.to_owned()) {
            return None;
        }
        let photo = AlbumPhoto::new(id);
        self.photos.push(photo.clone());
        Some(photo)
    }

    pub(super) fn set_next(&mut self, next: &Value) -> Option<String> {
        self.cursor = next
            .as_str()
            .filter(|cursor| !cursor.is_empty() && self.cursors.insert(cursor.to_string()))
            .map(str::to_owned);
        self.cursor.clone()
    }

    pub(super) fn open(&self, state: &AppState, parent: &gtk::Window, selected: &AlbumPhoto) {
        let Some(index) = self.photos.iter().position(|photo| photo.id == selected.id) else {
            return;
        };
        Gallery::open(
            state,
            parent,
            self.photos.iter().cloned().map(Photo::Album).collect(),
            Source::Album {
                query: self.query.clone(),
                cursor: self.cursor.clone(),
                cursors: self.cursors.clone(),
            },
            index,
        );
    }
}

#[derive(Clone)]
enum Photo {
    Chat(Box<MessageInfo>),
    Album(AlbumPhoto),
}

impl Photo {
    fn id(&self) -> &str {
        match self {
            Self::Chat(msg) => &msg.id,
            Self::Album(photo) => &photo.id,
        }
    }

    fn name(&self) -> String {
        match self {
            Self::Chat(msg) => suggest_media_name(msg),
            Self::Album(_) => "photo.jpg".into(),
        }
    }

    fn cached_path(&self, state: &AppState, source: &Source) -> Option<String> {
        match self {
            Self::Chat(msg) => {
                let current = matches!(source, Source::Chat { chat, .. }
                    if state.current_chat.borrow().as_deref() == Some(chat));
                if current
                    && let Some(cached) = state.media_msgs.borrow().get(&msg.id)
                    && let Some(path) = local_media_path(cached, true)
                {
                    return Some(path);
                }
                local_media_path(msg, true)
            }
            Self::Album(photo) => photo.cached_path(),
        }
    }
}

pub(super) fn open_chat(state: &AppState, chat: String, selected: &MessageInfo) {
    let mut messages: Vec<_> = state
        .media_msgs
        .borrow()
        .values()
        .filter(|msg| chat_photo(msg))
        .cloned()
        .collect();
    if !messages.iter().any(|msg| msg.id == selected.id) {
        messages.push(selected.clone());
    }
    messages.sort_by(|a, b| message_order(a).cmp(&message_order(b)));
    let Some(index) = messages.iter().position(|msg| msg.id == selected.id) else {
        return;
    };
    let before = if *state.older_exhausted.borrow() {
        None
    } else {
        state.oldest_loaded.borrow().clone()
    };
    Gallery::open(
        state,
        state.window.upcast_ref(),
        messages
            .into_iter()
            .map(|msg| Photo::Chat(Box::new(msg)))
            .collect(),
        Source::Chat { chat, before },
        index,
    );
}

fn chat_photo(msg: &MessageInfo) -> bool {
    !msg.id.is_empty()
        && !msg.unsent
        && !msg.silently_unsent
        && !msg.undecryptable
        && msg.content_type.eq_ignore_ascii_case("image")
}

fn message_order(msg: &MessageInfo) -> (i64, usize, &str) {
    (msg.created_time, msg.id.len(), &msg.id)
}

#[derive(Clone, Copy)]
enum Direction {
    Previous,
    Next,
}

impl Direction {
    fn neighbor(self, index: usize, len: usize) -> Option<usize> {
        match self {
            Self::Previous => index.checked_sub(1),
            Self::Next => (index + 1 < len).then_some(index + 1),
        }
    }
}

enum Source {
    Chat {
        chat: String,
        before: Option<(String, i64)>,
    },
    Album {
        query: Value,
        cursor: Option<String>,
        cursors: HashSet<String>,
    },
}

impl Source {
    fn page_request(&self, direction: Direction) -> Option<(&'static str, Value)> {
        match (self, direction) {
            (
                Self::Chat {
                    chat,
                    before: Some((id, time)),
                },
                Direction::Previous,
            ) => Some((
                "fetch_older_messages",
                json!({"chatMid": chat, "beforeId": id, "beforeTime": time, "limit": 40, "hydrate": false}),
            )),
            (
                Self::Album {
                    query,
                    cursor: Some(cursor),
                    ..
                },
                Direction::Next,
            ) => {
                let mut query = query.clone();
                query["cursor"] = json!(cursor);
                Some(("browse_chat", query))
            }
            _ => None,
        }
    }

    fn can_page(&self, direction: Direction) -> bool {
        matches!(
            (self, direction),
            (
                Self::Chat {
                    before: Some(_),
                    ..
                },
                Direction::Previous
            ) | (
                Self::Album {
                    cursor: Some(_),
                    ..
                },
                Direction::Next
            )
        )
    }

    fn media_request(&self, id: &str) -> (&'static str, Value) {
        match self {
            Self::Chat { chat, .. } => {
                ("download_media", json!({"chatMid": chat, "messageId": id}))
            }
            Self::Album { query, .. } => ("browse_chat", album_media_query(query, id, false)),
        }
    }

    fn read_page(&mut self, page: Value) -> Vec<Photo> {
        match self {
            Self::Chat { before, .. } => {
                let mut messages: Vec<MessageInfo> = page
                    .get("messages")
                    .cloned()
                    .and_then(|messages| serde_json::from_value(messages).ok())
                    .unwrap_or_default();
                messages.sort_by(|a, b| message_order(a).cmp(&message_order(b)));
                *before = if page["hasMore"] == false {
                    None
                } else {
                    messages
                        .iter()
                        .find(|msg| {
                            msg.created_time > 0
                                && !msg.id.is_empty()
                                && msg.id.bytes().all(|c| c.is_ascii_digit())
                        })
                        .map(|msg| (msg.id.clone(), msg.created_time))
                        .filter(|anchor| before.as_ref() != Some(anchor))
                };
                messages
                    .into_iter()
                    .filter(chat_photo)
                    .map(|msg| Photo::Chat(Box::new(msg)))
                    .collect()
            }
            Self::Album {
                cursor, cursors, ..
            } => {
                *cursor = page["next"]
                    .as_str()
                    .filter(|next| !next.is_empty() && cursors.insert(next.to_string()))
                    .map(str::to_owned);
                page["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|item| item["video"] != true)
                    .filter_map(|item| item["oid"].as_str().filter(|id| !id.is_empty()))
                    .map(|id| Photo::Album(AlbumPhoto::new(id)))
                    .collect()
            }
        }
    }
}

pub(super) fn album_media_query(query: &Value, id: &str, video: bool) -> Value {
    json!({"kind": "media", "source": query["kind"], "chat": query["chat"], "id": query["id"], "oid": id, "video": video})
}

struct Gallery {
    state: AppState,
    window: glib::WeakRef<gtk::Window>,
    title: gtk::Label,
    tools: gtk::Box,
    body: gtk::Box,
    previous: gtk::Button,
    next: gtk::Button,
    position: gtk::Label,
    status: gtk::Label,
    open_ext: gtk::Button,
    download: gtk::Button,
    source: RefCell<Source>,
    photos: RefCell<Vec<Photo>>,
    index: Cell<usize>,
    selection: Cell<u64>,
    paging: Cell<bool>,
    file: RefCell<Option<String>>,
    drawings: RefCell<HashMap<String, ImageStrokes>>,
}

impl Gallery {
    fn open(
        state: &AppState,
        parent: &gtk::Window,
        photos: Vec<Photo>,
        source: Source,
        index: usize,
    ) {
        let size = photos[index]
            .cached_path(state, &source)
            .map(|path| image_window_size(state, &path))
            .unwrap_or((920, 620));
        let frame = MediaWindow::new(parent, "", size);
        let (open_ext, download) = viewer_file_buttons();
        let tools = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        frame.bar.append(&tools);
        frame.bar.append(&open_ext);
        frame.bar.append(&download);

        let footer = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["line-image-gallery-footer"])
            .build();
        let navigation = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .halign(gtk::Align::Center)
            .build();
        let previous = navigation_button("go-previous-symbolic", "media_previous_image");
        let next = navigation_button("go-next-symbolic", "media_next_image");
        let position = gtk::Label::builder()
            .width_chars(8)
            .css_classes(["dim-label"])
            .build();
        let status = gtk::Label::builder()
            .css_classes(["dim-label"])
            .wrap(true)
            .visible(false)
            .build();
        navigation.append(&previous);
        navigation.append(&position);
        navigation.append(&next);
        footer.append(&navigation);
        footer.append(&status);
        frame.root.append(&footer);

        let gallery = Rc::new(Self {
            state: state.clone(),
            window: frame.win.downgrade(),
            title: frame.title,
            tools,
            body: frame.body,
            previous,
            next,
            position,
            status,
            open_ext,
            download,
            source: RefCell::new(source),
            photos: RefCell::new(photos),
            index: Cell::new(index),
            selection: Cell::new(0),
            paging: Cell::new(false),
            file: RefCell::new(None),
            drawings: RefCell::new(HashMap::new()),
        });
        gallery.connect_controls(&frame.win);
        frame.win.present();
        gallery.select(index);
    }

    fn connect_controls(self: &Rc<Self>, window: &gtk::Window) {
        for (button, direction) in [
            (&self.previous, Direction::Previous),
            (&self.next, Direction::Next),
        ] {
            let gallery = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(gallery) = gallery.upgrade() {
                    gallery.step(direction);
                }
            });
        }
        let gallery = Rc::downgrade(self);
        self.open_ext.connect_clicked(move |_| {
            if let Some(gallery) = gallery.upgrade()
                && let Some(path) = gallery.file.borrow().as_deref()
            {
                open_path_externally(path);
            }
        });
        let gallery = Rc::downgrade(self);
        self.download.connect_clicked(move |_| {
            if let Some(gallery) = gallery.upgrade()
                && let Some(window) = gallery.window.upgrade()
                && let Some(path) = gallery.file.borrow().as_deref()
            {
                let name = gallery.photos.borrow()[gallery.index.get()].name();
                save_media_with(&gallery.state, &window, path, &name, "IMAGE", false);
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let gallery = self.clone();
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let shortcuts = gdk::ModifierType::SHIFT_MASK
                | gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SUPER_MASK;
            if modifiers.intersects(shortcuts) {
                return glib::Propagation::Proceed;
            }
            let direction = match key {
                gdk::Key::Left | gdk::Key::KP_Left => Direction::Previous,
                gdk::Key::Right | gdk::Key::KP_Right => Direction::Next,
                _ => return glib::Propagation::Proceed,
            };
            gallery.step(direction);
            glib::Propagation::Stop
        });
        window.add_controller(keys);
    }

    fn visible_window(&self) -> Option<gtk::Window> {
        self.window.upgrade().filter(|win| win.is_visible())
    }

    fn refresh_navigation(&self) {
        let index = self.index.get();
        let total = self.photos.borrow().len();
        let source = self.source.borrow();
        self.position
            .set_text(&format!("{} / {}", index + 1, total));
        for (button, direction) in [
            (&self.previous, Direction::Previous),
            (&self.next, Direction::Next),
        ] {
            button.set_sensitive(
                !self.paging.get()
                    && (direction.neighbor(index, total).is_some() || source.can_page(direction)),
            );
        }
    }

    fn set_status(&self, label: Option<&str>) {
        self.status.set_text(label.unwrap_or_default());
        self.status.set_visible(label.is_some());
    }

    fn select(self: &Rc<Self>, index: usize) {
        let photo = self.photos.borrow()[index].clone();
        self.index.set(index);
        let selection = self.selection.get().wrapping_add(1);
        self.selection.set(selection);
        self.set_status(None);
        self.title.set_text(&photo.name());
        self.file.borrow_mut().take();
        self.open_ext.set_sensitive(false);
        self.download.set_sensitive(false);
        self.refresh_navigation();
        clear_box(&self.tools);
        clear_box(&self.body);
        let loading = image_status(&t("loading_image"));
        loading.prepend(&gtk::Spinner::builder().spinning(true).build());
        self.body.append(&loading);

        let gallery = self.clone();
        glib::spawn_future_local(async move {
            let path = gallery.load_path(&photo).await;
            if gallery.selection.get() != selection || gallery.visible_window().is_none() {
                return;
            }
            let pixbuf = if let Some(path) = path.as_deref() {
                decode_photo(path).await
            } else {
                None
            };
            let Some(window) = gallery
                .visible_window()
                .filter(|_| gallery.selection.get() == selection)
            else {
                return;
            };
            clear_box(&gallery.body);
            match (path, pixbuf) {
                (Some(path), Some(pixbuf)) => {
                    let strokes = gallery
                        .drawings
                        .borrow_mut()
                        .entry(photo.id().to_owned())
                        .or_default()
                        .clone();
                    append_image_viewer(
                        &gallery.state,
                        &gallery.tools,
                        &gallery.body,
                        &path,
                        &window,
                        pixbuf,
                        strokes,
                    );
                    gallery.file.replace(Some(path));
                    gallery.open_ext.set_sensitive(true);
                    gallery.download.set_sensitive(true);
                }
                (path, _) => {
                    let label = if path.is_some() {
                        "media_unsupported_preview"
                    } else {
                        "media_download_failed"
                    };
                    let error = image_status(&t(label));
                    let retry = gtk::Button::with_label(&t("retry"));
                    let view = Rc::downgrade(&gallery);
                    retry.connect_clicked(move |_| {
                        if let Some(gallery) = view.upgrade() {
                            gallery.select(index);
                        }
                    });
                    error.append(&retry);
                    gallery.body.append(&error);
                    let has_file = path.is_some();
                    gallery.file.replace(path);
                    gallery.open_ext.set_sensitive(has_file);
                    gallery.download.set_sensitive(has_file);
                }
            }
        });
    }

    async fn load_path(&self, photo: &Photo) -> Option<String> {
        let (method, query) = {
            let source = self.source.borrow();
            if let Some(path) = photo.cached_path(&self.state, &source) {
                return Some(path);
            }
            source.media_request(photo.id())
        };
        let result = request_payload(&self.state, method, query).await?;
        let path = result["path"].as_str()?.to_string();
        match photo {
            Photo::Album(photo) => photo.remember_path(&path),
            Photo::Chat(msg) => {
                let current = self.state.current_chat.borrow();
                if matches!(&*self.source.borrow(), Source::Chat { chat, .. } if current.as_deref() == Some(chat))
                    && let Some(msg) = self.state.media_msgs.borrow_mut().get_mut(&msg.id)
                {
                    msg.file_path = Some(path.clone());
                }
                if let Some(Photo::Chat(entry)) = self
                    .photos
                    .borrow_mut()
                    .iter_mut()
                    .find(|entry| entry.id() == &msg.id)
                {
                    entry.file_path = Some(path.clone());
                }
            }
        }
        Some(path)
    }

    fn step(self: &Rc<Self>, direction: Direction) {
        if self.paging.get() || self.visible_window().is_none() {
            return;
        }
        let index = self.index.get();
        let count = self.photos.borrow().len();
        if let Some(neighbor) = direction.neighbor(index, count) {
            self.select(neighbor);
        } else if self.source.borrow().can_page(direction) {
            self.paging.set(true);
            self.refresh_navigation();
            self.set_status(Some(&t("media_loading_more_images")));
            let gallery = self.clone();
            glib::spawn_future_local(async move {
                let result = gallery.load_neighbor_page(direction).await;
                if gallery.visible_window().is_none() {
                    return;
                }
                gallery.paging.set(false);
                gallery.refresh_navigation();
                match result {
                    Ok(Some(index)) => gallery.select(index),
                    Ok(None) => {
                        let label = if gallery.source.borrow().can_page(direction) {
                            "media_no_images_in_pages"
                        } else {
                            "media_no_more_images"
                        };
                        gallery.set_status(Some(&t(label)));
                    }
                    Err(()) => gallery.set_status(Some(&t("media_more_images_failed"))),
                }
            });
        }
    }

    async fn load_neighbor_page(&self, direction: Direction) -> Result<Option<usize>, ()> {
        // There can be several pages of text messages or videos between photos.
        // Bound the number of requests triggered by a single click.
        for _ in 0..5 {
            let request = self.source.borrow().page_request(direction);
            let Some((method, query)) = request else {
                break;
            };
            let page = request_payload(&self.state, method, query)
                .await
                .ok_or(())?;
            if self.visible_window().is_none() {
                break;
            }
            let incoming = self.source.borrow_mut().read_page(page);
            let mut photos = self.photos.borrow_mut();
            let mut ids: HashSet<_> = photos.iter().map(|photo| photo.id().to_owned()).collect();
            let incoming: Vec<_> = incoming
                .into_iter()
                .filter(|photo| ids.insert(photo.id().to_owned()))
                .collect();
            if incoming.is_empty() {
                continue;
            }
            let next_index = match direction {
                Direction::Previous => {
                    let added = incoming.len();
                    photos.splice(0..0, incoming);
                    self.index.set(self.index.get() + added);
                    added - 1
                }
                Direction::Next => {
                    let first = photos.len();
                    photos.extend(incoming);
                    first
                }
            };
            return Ok(Some(next_index));
        }
        Ok(None)
    }
}

fn clear_box(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

fn navigation_button(icon: &str, label: &str) -> gtk::Button {
    let label = t(label);
    let button = gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(&label)
        .css_classes(["flat", "circular"])
        .build();
    button.update_property(&[gtk::accessible::Property::Label(&label)]);
    button
}

fn image_status(label: &str) -> gtk::Box {
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .vexpand(true)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();
    content.append(
        &gtk::Label::builder()
            .label(label)
            .wrap(true)
            .css_classes(["dim-label"])
            .build(),
    );
    content
}

async fn decode_photo(path: &str) -> Option<Pixbuf> {
    crate::sticker_anim::safe_image_info(path)?;
    let stream = gio::File::for_path(path)
        .read_future(glib::Priority::DEFAULT)
        .await
        .ok()?;
    Pixbuf::from_stream_future(&stream).await.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_history_uses_all_messages_as_anchors_and_only_navigates_photos() {
        let mut source = Source::Chat {
            chat: "chat".into(),
            before: Some(("10".into(), 100)),
        };
        let page = json!({"messages": [
            {"id": "8", "createdTime": 80, "contentType": "IMAGE"},
            {"id": "7", "createdTime": 70, "contentType": "VIDEO"},
            {"id": "9", "createdTime": 91, "contentType": "IMAGE", "undecryptable": true},
            {"id": "9", "createdTime": 90, "contentType": "IMAGE", "unsent": true}
        ], "hasMore": true});
        let photos = source.read_page(page);
        assert_eq!(photos.iter().map(Photo::id).collect::<Vec<_>>(), ["8"]);
        let (_, next) = source.page_request(Direction::Previous).unwrap();
        assert_eq!(next["beforeId"], "7");
        assert!(!source.can_page(Direction::Next));
        assert!(
            source
                .read_page(json!({"messages": [], "hasMore": false}))
                .is_empty()
        );
        assert!(!source.can_page(Direction::Previous));
    }

    #[test]
    fn album_pagination_skips_videos_and_stops_at_a_repeated_cursor() {
        let mut source = Source::Album {
            query: json!({"kind": "photos", "chat": "chat", "id": "album"}),
            cursor: Some("page2".into()),
            cursors: HashSet::from(["page2".into()]),
        };
        assert!(!source.can_page(Direction::Previous));
        let (_, next) = source.page_request(Direction::Next).unwrap();
        assert_eq!(next["id"], "album");
        assert_eq!(next["cursor"], "page2");
        let photos = source.read_page(json!({"items": [
            {"oid": "video", "video": true},
            {"oid": "photo"},
        ], "next": "page2"}));
        assert_eq!(photos.iter().map(Photo::id).collect::<Vec<_>>(), ["photo"]);
        assert!(!source.can_page(Direction::Next));
    }
}
