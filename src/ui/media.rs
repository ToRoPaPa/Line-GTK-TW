use super::*;

pub(super) fn suggest_media_name(msg: &MessageInfo) -> String {
    if let Some(n) = msg.file_name.as_deref().filter(|s| !s.is_empty()) {
        return n.to_string();
    }
    let ct = msg.content_type.to_ascii_uppercase();
    match ct.as_str() {
        "IMAGE" => format!("{}.jpg", msg.id),
        "VIDEO" => format!("{}.mp4", msg.id),
        "AUDIO" => format!("{}.m4a", msg.id),
        "FILE" if !msg.text.is_empty() && msg.text != "[File]" => msg.text.clone(),
        _ => format!("line-{}", msg.id),
    }
}

pub(super) fn is_thumb_media_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains(".thumb.") || lower.ends_with(".thumb.jpg") || lower.ends_with(".thumb.png")
}

pub(super) fn is_full_media_path(path: &str) -> bool {
    path.to_ascii_lowercase().contains(".full.")
}

pub(super) fn image_looks_low_res(path: &str) -> bool {
    if is_full_media_path(path) {
        return false;
    }
    if is_thumb_media_path(path) {
        return true;
    }
    // Header-only probe: decoding the whole image here blocked the UI thread.
    match gdk_pixbuf::Pixbuf::file_info(path) {
        Some((_, w, h)) => w <= 512 && h <= 512,
        None => false,
    }
}

pub(super) fn full_image_candidate(path: &str) -> Option<String> {
    if is_full_media_path(path) && std::path::Path::new(path).exists() {
        return Some(path.to_string());
    }
    if !is_thumb_media_path(path)
        && std::path::Path::new(path).exists()
        && !image_looks_low_res(path)
    {
        return Some(path.to_string());
    }
    // Try sibling .full. next to a polluted preview or thumb.
    let p = std::path::Path::new(path);
    let parent = p.parent()?;
    let name = p.file_name()?.to_str()?;
    let id = name.split('.').next().filter(|s| !s.is_empty())?;
    for ext in ["jpg", "jpeg", "png", "webp", "gif"] {
        let cand = parent.join(format!("{id}.full.{ext}"));
        if cand.is_file() {
            return Some(cand.to_string_lossy().to_string());
        }
    }
    if is_thumb_media_path(path) {
        for ext in ["jpg", "jpeg", "png", "webp", "gif"] {
            let cand = parent.join(format!("{id}.{ext}"));
            if cand.is_file() && !image_looks_low_res(&cand.to_string_lossy()) {
                return Some(cand.to_string_lossy().to_string());
            }
        }
    }
    None
}

pub(super) fn local_media_path(msg: &MessageInfo, for_viewer: bool) -> Option<String> {
    let ct = msg.content_type.to_ascii_uppercase();
    if ct == "AUDIO" {
        return msg
            .audio_path
            .as_ref()
            .or(msg.file_path.as_ref())
            .filter(|p| std::path::Path::new(p).exists())
            .cloned();
    }
    if ct == "VIDEO" {
        if let Some(p) = msg.file_path.as_ref().filter(|p| {
            std::path::Path::new(p).exists() && p.to_ascii_lowercase().ends_with(".mp4")
        }) {
            return Some(p.clone());
        }
        // Viewer needs full video; thumb alone is not enough.
        if for_viewer {
            return None;
        }
    }
    if let Some(p) = msg
        .file_path
        .as_ref()
        .filter(|p| std::path::Path::new(p).exists() && !is_thumb_media_path(p))
        && !(for_viewer && ct == "IMAGE" && image_looks_low_res(p))
    {
        return Some(p.clone());
    }
    if ct == "IMAGE" {
        if for_viewer {
            // Never open the chat thumbnail / OBS preview in the viewer.
            if let Some(p) = msg.file_path.as_ref().and_then(|p| full_image_candidate(p)) {
                return Some(p);
            }
            if let Some(p) = msg
                .image_path
                .as_ref()
                .and_then(|p| full_image_candidate(p))
            {
                return Some(p);
            }
            return None;
        }
        if let Some(p) = msg
            .image_path
            .as_ref()
            .filter(|p| std::path::Path::new(p).exists())
        {
            return Some(p.clone());
        }
    } else if !for_viewer
        && let Some(p) = msg
            .image_path
            .as_ref()
            .filter(|p| std::path::Path::new(p).exists())
    {
        return Some(p.clone());
    }
    None
}

pub(super) fn request_media_download(state: &AppState, msg: &MessageInfo, action: &str) {
    let Some(chat_mid) = state.current_chat.borrow().clone() else {
        toast(state, &crate::i18n::t("select_chat_first"));
        return;
    };
    if msg.id.is_empty() {
        toast(state, &crate::i18n::t("media_download_failed"));
        return;
    }
    if action == "open_viewer" && msg.content_type.eq_ignore_ascii_case("image") {
        image_gallery::open_chat(state, chat_mid, msg);
        return;
    }
    // Prefer freshest paths from hydrate / download cache.
    let msg = state
        .media_msgs
        .borrow()
        .get(&msg.id)
        .cloned()
        .unwrap_or_else(|| msg.clone());
    // Viewer and image copy want the full image, not the chat thumbnail.
    let for_viewer = matches!(action, "open_viewer" | "copy_image" | "share");
    if let Some(path) = local_media_path(&msg, for_viewer) {
        finish_media_action(
            state,
            action,
            &path,
            &suggest_media_name(&msg),
            &msg.content_type,
        );
        return;
    }
    state.status.set_text(&crate::i18n::t("media_downloading"));
    match state.sidecar.download_media(&chat_mid, &msg.id) {
        Ok(id) => {
            state.pending.borrow_mut().insert(
                id,
                Pending::DownloadMedia {
                    message_id: msg.id.clone(),
                    action: action.to_string(),
                    content_type: msg.content_type.clone(),
                    suggest_name: suggest_media_name(&msg),
                },
            );
        }
        Err(e) => toast(
            state,
            &crate::i18n::tf("media_download_failed_err", &[("error", &e.to_string())]),
        ),
    }
}

pub(super) fn finish_media_action(
    state: &AppState,
    action: &str,
    path: &str,
    suggest_name: &str,
    content_type: &str,
) {
    match action {
        "open_viewer" => open_media_viewer(state, path, content_type, suggest_name),
        "save_dialog" => save_media_as(state, path, suggest_name, content_type),
        "save_as" => save_media_with(state, &state.window, path, suggest_name, content_type, true),
        "reveal" => {
            gtk::FileLauncher::new(Some(&gio::File::for_path(path))).open_containing_folder(
                Some(&state.window),
                None::<&gio::Cancellable>,
                |_| {},
            );
        }
        "share" => share_media_picker(state, path, suggest_name),
        "copy_image" => {
            let texture = crate::sticker_anim::safe_image_info(path)
                .and_then(|_| gdk::Texture::from_filename(path).ok());
            match texture {
                Some(texture) => {
                    state.window.clipboard().set_texture(&texture);
                    toast(state, &crate::i18n::t("copied"));
                }
                None => toast(state, &crate::i18n::t("media_unsupported_preview")),
            }
        }
        "play_audio" => {
            if let Err(e) = play_audio_file(path, &state.config.borrow().audio_output) {
                toast(
                    state,
                    &crate::i18n::tf("voice_play_failed", &[("error", &e)]),
                );
            }
        }
        _ => save_media_as(state, path, suggest_name, content_type),
    }
}

pub(super) fn copy_media_to_dest(state: &AppState, src: &str, dest: &std::path::Path) {
    match std::fs::copy(src, dest) {
        Ok(_) => {
            toast(
                state,
                &crate::i18n::tf("media_saved", &[("path", &dest.display().to_string())]),
            );
            state.status.set_text(&crate::i18n::t("media_saved_status"));
        }
        Err(e) => toast(
            state,
            &crate::i18n::tf("media_download_failed_err", &[("error", &e.to_string())]),
        ),
    }
}

pub(super) fn save_media_as(state: &AppState, path: &str, suggest_name: &str, content_type: &str) {
    save_media_with(
        state,
        &state.window,
        path,
        suggest_name,
        content_type,
        false,
    );
}

/// Save a media file: straight into the download folder, or through a save
/// dialog when `always_ask` or the "ask every time" setting says so.
pub(super) fn save_media_with(
    state: &AppState,
    parent: &impl IsA<gtk::Window>,
    path: &str,
    suggest_name: &str,
    content_type: &str,
    always_ask: bool,
) {
    let cfg = state.config.borrow().clone();
    let dest_dir = cfg.download_dir_for(content_type);
    if let Err(e) = std::fs::create_dir_all(&dest_dir) {
        toast(
            state,
            &crate::i18n::tf("media_download_failed_err", &[("error", &e.to_string())]),
        );
        return;
    }

    if !cfg.download_ask_every_time && !always_ask {
        let dest = downloads::unique_download_dest(&dest_dir, suggest_name);
        copy_media_to_dest(state, path, &dest);
        return;
    }

    let filter = gtk::FileFilter::new();
    filter.set_name(Some("All files"));
    filter.add_pattern("*");
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let dialog = gtk::FileDialog::builder()
        .title(crate::i18n::t("media_save_as"))
        .modal(true)
        .initial_name(suggest_name)
        .filters(&filters)
        .default_filter(&filter)
        .build();
    dialog.set_initial_folder(Some(&gio::File::for_path(&dest_dir)));
    let s = state.clone();
    let src = path.to_string();
    dialog.save(Some(parent), None::<&gio::Cancellable>, move |result| {
        let Ok(file) = result else {
            return;
        };
        let Some(dest) = file.path() else {
            toast(&s, &crate::i18n::t("media_download_failed"));
            return;
        };
        if let Some(parent) = dest.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        copy_media_to_dest(&s, &src, &dest);
    });
}

pub(super) fn wire_media_open_click(
    state: &AppState,
    pic: &gtk::Picture,
    msg: &MessageInfo,
    _kind: &str,
) {
    wire_media_open_click_widget(state, pic.upcast_ref::<gtk::Widget>(), msg);
}

/// Window size that fits the image: its own size when it fits, otherwise
/// scaled down to 85% of the screen. Wide enough for the toolbar.
pub(super) fn image_window_size(state: &AppState, path: &str) -> (i32, i32) {
    const TOOLBAR_H: f64 = 64.0;
    const MIN_W: f64 = 780.0;
    const MIN_H: f64 = 360.0;
    let Some((iw, ih)) = crate::sticker_anim::safe_image_info(path) else {
        return (1080, 760);
    };
    let (screen_w, screen_h) = state
        .window
        .surface()
        .and_then(|surface| surface.display().monitor_at_surface(&surface))
        .map(|m| {
            let g = m.geometry();
            (g.width() as f64, g.height() as f64)
        })
        .unwrap_or((1920.0, 1080.0));
    let (max_w, max_h) = (screen_w * 0.85, screen_h * 0.85 - TOOLBAR_H);
    let scale = (max_w / iw as f64).min(max_h / ih as f64).min(1.0);
    let w = (iw as f64 * scale).max(MIN_W);
    let h = (ih as f64 * scale + TOOLBAR_H).max(MIN_H);
    (w.round() as i32, h.round() as i32)
}

pub(super) struct MediaWindow {
    pub win: gtk::Window,
    pub root: gtk::Box,
    pub title: gtk::Label,
    pub bar: gtk::Box,
    pub body: gtk::Box,
}

impl MediaWindow {
    pub fn new(parent: &impl IsA<gtk::Window>, name: &str, (def_w, def_h): (i32, i32)) -> Self {
        let win = gtk::Window::builder()
            .transient_for(parent)
            .destroy_with_parent(true)
            .modal(true)
            .title(crate::i18n::t("media_viewer_title"))
            .default_width(def_w)
            .default_height(def_h)
            .css_classes(["line-media-viewer"])
            .build();

        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(0)
            .css_classes(["line-media-viewer-root"])
            .build();

        let bar = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(6)
            .margin_start(12)
            .margin_end(12)
            .margin_top(8)
            .margin_bottom(8)
            .css_classes(["line-media-viewer-bar"])
            .build();
        let title = gtk::Label::builder()
            .label(name)
            .hexpand(true)
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["heading"])
            .build();

        bar.append(&title);

        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .vexpand(true)
            .halign(gtk::Align::Fill)
            .valign(gtk::Align::Fill)
            .css_classes(["line-media-viewer-body"])
            .build();

        root.append(&bar);
        root.append(&body);
        win.set_child(Some(&root));

        let keys = gtk::EventControllerKey::new();
        let window = win.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape
                && let Some(window) = window.upgrade()
            {
                window.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        win.add_controller(keys);

        Self {
            win,
            root,
            title,
            bar,
            body,
        }
    }
}

pub(super) fn viewer_file_buttons() -> (gtk::Button, gtk::Button) {
    let open_ext = gtk::Button::builder()
        .icon_name("document-open-symbolic")
        .tooltip_text(crate::i18n::t("media_open_externally"))
        .css_classes(["flat", "circular"])
        .build();
    let dl = gtk::Button::builder()
        .icon_name("folder-download-symbolic")
        .tooltip_text(crate::i18n::t("media_download"))
        .css_classes(["flat", "circular"])
        .build();
    (open_ext, dl)
}

pub(super) fn open_media_viewer(
    state: &AppState,
    path: &str,
    content_type: &str,
    suggest_name: &str,
) {
    let kind = viewer_kind_for(content_type, path, suggest_name);
    let size = match kind {
        ViewerKind::Video => (1100, 720),
        ViewerKind::Image => image_window_size(state, path),
        ViewerKind::Pdf | ViewerKind::Text => (920, 700),
        _ => (720, 480),
    };
    let MediaWindow { win, bar, body, .. } = MediaWindow::new(&state.window, suggest_name, size);

    match kind {
        ViewerKind::Video => append_gpu_video_viewer(&body, path),
        ViewerKind::Image => {
            if let Some(pixbuf) = crate::sticker_anim::safe_image_info(path)
                .and_then(|_| Pixbuf::from_file(path).ok())
            {
                append_image_viewer(state, &bar, &body, path, &win, pixbuf, Default::default());
            } else {
                body.append(&gtk::Label::new(Some(&crate::i18n::t(
                    "media_unsupported_preview",
                ))));
            }
        }
        ViewerKind::Pdf => append_pdf_viewer(&body, path, suggest_name),
        ViewerKind::Text => append_text_viewer(&body, path),
        ViewerKind::Audio => append_audio_viewer(state, &body, path),
        ViewerKind::Generic => append_generic_file_viewer(&body, path, suggest_name),
    }

    let (open_ext, dl) = viewer_file_buttons();
    bar.append(&open_ext);
    bar.append(&dl);
    let file = path.to_string();
    open_ext.connect_clicked(move |_| open_path_externally(&file));
    let s = state.clone();
    let file = path.to_string();
    let name = suggest_name.to_string();
    let ct = content_type.to_string();
    let window = win.downgrade();
    dl.connect_clicked(move |_| {
        if let Some(window) = window.upgrade() {
            save_media_with(&s, &window, &file, &name, &ct, false);
        }
    });
    win.present();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ViewerKind {
    Image,
    Video,
    Pdf,
    Text,
    Audio,
    Generic,
}

pub(super) fn viewer_kind_for(content_type: &str, path: &str, name: &str) -> ViewerKind {
    let ct = content_type.to_ascii_uppercase();
    let lower = format!(
        "{} {}",
        path.to_ascii_lowercase(),
        name.to_ascii_lowercase()
    );
    if ct == "VIDEO"
        || lower.contains(".mp4")
        || lower.contains(".webm")
        || lower.contains(".mkv")
        || lower.contains(".mov")
        || lower.contains(".m4v")
    {
        return ViewerKind::Video;
    }
    if ct == "IMAGE"
        || lower.contains(".jpg")
        || lower.contains(".jpeg")
        || lower.contains(".png")
        || lower.contains(".webp")
        || lower.contains(".gif")
        || lower.contains(".bmp")
    {
        return ViewerKind::Image;
    }
    if ct == "AUDIO"
        || lower.contains(".m4a")
        || lower.contains(".mp3")
        || lower.contains(".aac")
        || lower.contains(".ogg")
        || lower.contains(".wav")
        || lower.contains(".flac")
    {
        return ViewerKind::Audio;
    }
    if lower.contains(".pdf") {
        return ViewerKind::Pdf;
    }
    if lower.contains(".txt")
        || lower.contains(".md")
        || lower.contains(".log")
        || lower.contains(".json")
        || lower.contains(".csv")
        || lower.contains(".xml")
        || lower.contains(".yaml")
        || lower.contains(".yml")
        || lower.contains(".toml")
        || lower.contains(".rs")
        || lower.contains(".py")
        || lower.contains(".js")
        || lower.contains(".ts")
        || lower.contains(".css")
        || lower.contains(".html")
        || lower.contains(".c")
        || lower.contains(".h")
        || lower.contains(".go")
    {
        return ViewerKind::Text;
    }
    // Sniff text files without extension.
    if (ct == "FILE" || ct.is_empty()) && looks_like_text_file(path) {
        return ViewerKind::Text;
    }
    ViewerKind::Generic
}

pub(super) fn looks_like_text_file(path: &str) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    use std::io::Read;
    let mut buf = [0u8; 512];
    let Ok(n) = f.read(&mut buf) else {
        return false;
    };
    if n == 0 {
        return false;
    }
    let sample = &buf[..n];
    if sample.contains(&0) {
        return false;
    }
    let textish = sample
        .iter()
        .filter(|b| b.is_ascii_graphic() || b.is_ascii_whitespace())
        .count();
    textish * 100 / n >= 90
}

pub(super) fn format_bytes(n: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let v = n as f64;
    if v >= GB {
        format!("{:.1} GB", v / GB)
    } else if v >= MB {
        format!("{:.1} MB", v / MB)
    } else if v >= KB {
        format!("{:.0} KB", v / KB)
    } else {
        format!("{n} B")
    }
}

pub(super) fn open_path_externally(path: &str) {
    let uri = format!("file://{}", path);
    if gio::AppInfo::launch_default_for_uri(&uri, None::<&gio::AppLaunchContext>).is_ok() {
        return;
    }
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

/// Prefer GPU decode + offloaded composition for in-app video.
pub(super) fn append_gpu_video_viewer(body: &gtk::Box, path: &str) {
    let file = gio::File::for_path(path);
    let stream = gtk::MediaFile::for_file(&file);
    stream.set_loop(false);

    let video = gtk::Video::for_media_stream(Some(&stream));
    video.set_autoplay(true);
    video.set_loop(false);
    video.set_hexpand(true);
    video.set_vexpand(true);
    video.add_css_class("line-media-viewer-video");
    // GTK 4.14+: keep decoded frames on the GPU instead of round-tripping through CPU.
    video.set_graphics_offload(gtk::GraphicsOffloadEnabled::Enabled);

    let offload = gtk::GraphicsOffload::new(Some(&video));
    offload.set_hexpand(true);
    offload.set_vexpand(true);
    offload.add_css_class("line-media-viewer-video");

    body.append(&offload);

    // Without a demuxer or decoder (e.g. gst-plugins-good missing for MP4)
    // the stream just errors and the viewer stays black; say why instead.
    let path_owned = path.to_string();
    let body_weak = body.downgrade();
    stream.connect_error_notify(move |stream| {
        let Some(err) = stream.error() else { return };
        tracing::warn!("video playback failed for {path_owned}: {err}");
        let Some(body) = body_weak.upgrade() else {
            return;
        };
        body.remove(&offload);
        let column = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .vexpand(true)
            .build();
        let label = gtk::Label::builder()
            .label(crate::i18n::t("media_video_play_failed").replace("{error}", err.message()))
            .wrap(true)
            .justify(gtk::Justification::Center)
            .css_classes(["dim-label"])
            .build();
        let open = gtk::Button::with_label(&crate::i18n::t("media_open_externally"));
        open.add_css_class("suggested-action");
        open.set_halign(gtk::Align::Center);
        let p = path_owned.clone();
        open.connect_clicked(move |_| open_path_externally(&p));
        column.append(&label);
        column.append(&open);
        body.append(&column);
    });
    stream.play();
}

pub(super) struct Stroke {
    color: (f64, f64, f64, f64),
    width: f64,
    points: Vec<(f64, f64)>,
}

pub(super) type ImageStrokes = Rc<RefCell<Vec<Stroke>>>;

pub(super) fn append_image_viewer(
    state: &AppState,
    bar: &gtk::Box,
    body: &gtk::Box,
    path: &str,
    win: &gtk::Window,
    base_pixbuf: Pixbuf,
    strokes: ImageStrokes,
) {
    let nat_w = base_pixbuf.width().max(1);
    let nat_h = base_pixbuf.height().max(1);

    // View transform: image pixel (ix,iy) -> widget (ox + ix*zoom, oy + iy*zoom).
    let zoom = Rc::new(RefCell::new(1.0_f64));
    let offset = Rc::new(RefCell::new((0.0_f64, 0.0_f64)));
    let fitted = Rc::new(RefCell::new(false));
    let fast_paint = Rc::new(RefCell::new(false));
    let pixbuf = Rc::new(base_pixbuf);
    // Reused viewport-sized buffer so pan/zoom never reallocates every frame.
    let scratch = Rc::new(RefCell::new(None::<gdk_pixbuf::Pixbuf>));
    let draw_mode = Rc::new(RefCell::new(false));
    let brush_color = Rc::new(RefCell::new((0.90_f64, 0.22, 0.21, 1.0)));
    let brush_width = Rc::new(RefCell::new(6.0_f64));
    let active_stroke = Rc::new(RefCell::new(None::<Stroke>));
    let pan_origin = Rc::new(RefCell::new((0.0_f64, 0.0)));

    let copy_btn = gtk::Button::builder()
        .icon_name("edit-copy-symbolic")
        .tooltip_text(crate::i18n::t("menu_copy_image"))
        .css_classes(["flat", "circular"])
        .build();
    let zoom_out = gtk::Button::builder()
        .icon_name("zoom-out-symbolic")
        .tooltip_text(crate::i18n::t("media_zoom_out"))
        .css_classes(["flat", "circular"])
        .build();
    let zoom_reset = gtk::Button::builder()
        .icon_name("zoom-fit-best-symbolic")
        .tooltip_text(crate::i18n::t("media_zoom_reset"))
        .css_classes(["flat", "circular"])
        .build();
    let zoom_in = gtk::Button::builder()
        .icon_name("zoom-in-symbolic")
        .tooltip_text(crate::i18n::t("media_zoom_in"))
        .css_classes(["flat", "circular"])
        .build();
    bar.append(&copy_btn);
    bar.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    bar.append(&zoom_out);
    bar.append(&zoom_reset);
    bar.append(&zoom_in);

    let draw_btn = gtk::ToggleButton::builder()
        .icon_name("document-edit-symbolic")
        .tooltip_text(crate::i18n::t("media_draw"))
        .css_classes(["flat", "circular"])
        .build();
    let undo_btn = gtk::Button::builder()
        .icon_name("edit-undo-symbolic")
        .tooltip_text(crate::i18n::t("media_draw_undo"))
        .css_classes(["flat", "circular"])
        .sensitive(false)
        .build();
    let clear_btn = gtk::Button::builder()
        .icon_name("edit-clear-all-symbolic")
        .tooltip_text(crate::i18n::t("media_draw_clear"))
        .css_classes(["flat", "circular"])
        .sensitive(false)
        .build();
    let send_btn = gtk::Button::builder()
        .icon_name("mail-send-symbolic")
        .tooltip_text(crate::i18n::t("media_draw_send"))
        .css_classes(["flat", "circular", "suggested-action"])
        .build();
    bar.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    bar.append(&draw_btn);
    for (r, g, b, class, tip) in [
        (0.90, 0.22, 0.21, "line-draw-c-red", "Red"),
        (0.26, 0.63, 0.28, "line-draw-c-green", "Green"),
        (0.12, 0.53, 0.90, "line-draw-c-blue", "Blue"),
        (0.99, 0.85, 0.21, "line-draw-c-yellow", "Yellow"),
        (1.0, 1.0, 1.0, "line-draw-c-white", "White"),
        (0.13, 0.13, 0.13, "line-draw-c-black", "Black"),
    ] {
        let btn = gtk::Button::builder()
            .label("●")
            .tooltip_text(tip)
            .css_classes(["flat", "circular", "line-draw-swatch", class])
            .build();
        let brush_color = brush_color.clone();
        let draw_btn = draw_btn.clone();
        btn.connect_clicked(move |_| {
            *brush_color.borrow_mut() = (r, g, b, 1.0);
            if !draw_btn.is_active() {
                draw_btn.set_active(true);
            }
        });
        bar.append(&btn);
    }
    bar.append(&undo_btn);
    bar.append(&clear_btn);
    bar.append(&send_btn);

    let area = gtk::DrawingArea::builder()
        .hexpand(true)
        .vexpand(true)
        .halign(gtk::Align::Fill)
        .valign(gtk::Align::Fill)
        .css_classes(["line-media-viewer-image"])
        .build();
    area.set_cursor_from_name(Some("grab"));
    area.set_draw_func({
        let pixbuf = pixbuf.clone();
        let scratch = scratch.clone();
        let zoom = zoom.clone();
        let offset = offset.clone();
        let fast_paint = fast_paint.clone();
        let strokes = strokes.clone();
        let active_stroke = active_stroke.clone();
        move |_area, cr, width, height| {
            if width <= 0 || height <= 0 {
                return;
            }
            // Clear is handled by GTK/CSS background; only composite the scaled viewport.
            let z = (*zoom.borrow()).max(0.01);
            let (ox, oy) = *offset.borrow();
            let interp = if *fast_paint.borrow() {
                gdk_pixbuf::InterpType::Nearest
            } else {
                gdk_pixbuf::InterpType::Bilinear
            };

            {
                let mut slot = scratch.borrow_mut();
                let needs = slot
                    .as_ref()
                    .map(|p| p.width() != width || p.height() != height)
                    .unwrap_or(true);
                if needs {
                    *slot = gdk_pixbuf::Pixbuf::new(
                        gdk_pixbuf::Colorspace::Rgb,
                        true,
                        8,
                        width,
                        height,
                    );
                }
                if let Some(dest) = slot.as_ref() {
                    // Transparent edges so the themed DrawingArea background shows through.
                    dest.fill(0);
                    // Scale only into the rectangle the image covers. Asked
                    // to fill the whole area, gdk-pixbuf repeats the edge
                    // pixels outward, which showed as streaks beside the image.
                    let iw = pixbuf.width() as f64 * z;
                    let ih = pixbuf.height() as f64 * z;
                    let x0 = ox.max(0.0).floor() as i32;
                    let y0 = oy.max(0.0).floor() as i32;
                    let x1 = ((ox + iw).min(width as f64)).ceil() as i32;
                    let y1 = ((oy + ih).min(height as f64)).ceil() as i32;
                    if x1 > x0 && y1 > y0 {
                        pixbuf.scale(dest, x0, y0, x1 - x0, y1 - y0, ox, oy, z, z, interp);
                    }
                    gdk::prelude::GdkCairoContextExt::set_source_pixbuf(cr, dest, 0.0, 0.0);
                    let _ = cr.paint();
                }
            }

            // Strokes in image space → widget space.
            let paint_stroke = |cr: &gtk::cairo::Context, stroke: &Stroke| {
                if stroke.points.is_empty() {
                    return;
                }
                let (r, g, b, a) = stroke.color;
                cr.set_source_rgba(r, g, b, a);
                cr.set_line_width((stroke.width * z).max(1.0));
                cr.set_line_cap(gtk::cairo::LineCap::Round);
                cr.set_line_join(gtk::cairo::LineJoin::Round);
                let (x0, y0) = stroke.points[0];
                cr.move_to(ox + x0 * z, oy + y0 * z);
                for &(x, y) in stroke.points.iter().skip(1) {
                    cr.line_to(ox + x * z, oy + y * z);
                }
                if stroke.points.len() == 1 {
                    cr.line_to(ox + x0 * z + 0.01, oy + y0 * z);
                }
                let _ = cr.stroke();
            };
            for stroke in strokes.borrow().iter() {
                paint_stroke(cr, stroke);
            }
            if let Some(stroke) = active_stroke.borrow().as_ref() {
                paint_stroke(cr, stroke);
            }
        }
    });

    let fit_to_area = {
        let zoom = zoom.clone();
        let offset = offset.clone();
        let area = area.downgrade();
        Rc::new(move || {
            let Some(area) = area.upgrade() else { return };
            let aw = area.width().max(1) as f64;
            let ah = area.height().max(1) as f64;
            let z = (aw / nat_w as f64).min(ah / nat_h as f64).clamp(0.05, 1.0);
            *zoom.borrow_mut() = z;
            *offset.borrow_mut() = ((aw - nat_w as f64 * z) * 0.5, (ah - nat_h as f64 * z) * 0.5);
            area.queue_draw();
        })
    };

    let zoom_at = {
        let zoom = zoom.clone();
        let offset = offset.clone();
        let area = area.downgrade();
        let fast_paint = fast_paint.clone();
        Rc::new(move |factor: f64, pivot_x: f64, pivot_y: f64, fast: bool| {
            let Some(area) = area.upgrade() else { return };
            let old = (*zoom.borrow()).max(0.01);
            let new_z = (old * factor).clamp(0.05, 16.0);
            if (new_z - old).abs() < f64::EPSILON {
                return;
            }
            let (ox, oy) = *offset.borrow();
            // Keep the image point under the pivot fixed.
            let ox2 = pivot_x - (pivot_x - ox) * (new_z / old);
            let oy2 = pivot_y - (pivot_y - oy) * (new_z / old);
            *zoom.borrow_mut() = new_z;
            *offset.borrow_mut() = (ox2, oy2);
            *fast_paint.borrow_mut() = fast;
            area.queue_draw();
        })
    };

    {
        let area = area.clone();
        let fitted = fitted.clone();
        let fit_to_area = fit_to_area.clone();
        area.connect_resize(move |_, _, _| {
            if !*fitted.borrow() {
                *fitted.borrow_mut() = true;
                fit_to_area();
            }
        });
    }

    {
        let zoom_at = zoom_at.clone();
        let area = area.clone();
        let fast_paint = fast_paint.clone();
        zoom_in.connect_clicked(move |_| {
            let cx = area.width() as f64 * 0.5;
            let cy = area.height() as f64 * 0.5;
            zoom_at(1.25, cx, cy, false);
            *fast_paint.borrow_mut() = false;
            area.queue_draw();
        });
    }
    {
        let zoom_at = zoom_at.clone();
        let area = area.clone();
        let fast_paint = fast_paint.clone();
        zoom_out.connect_clicked(move |_| {
            let cx = area.width() as f64 * 0.5;
            let cy = area.height() as f64 * 0.5;
            zoom_at(1.0 / 1.25, cx, cy, false);
            *fast_paint.borrow_mut() = false;
            area.queue_draw();
        });
    }
    {
        let fit_to_area = fit_to_area.clone();
        let fast_paint = fast_paint.clone();
        zoom_reset.connect_clicked(move |_| {
            *fast_paint.borrow_mut() = false;
            fit_to_area();
        });
    }

    let refresh_edit_btns = {
        let undo = undo_btn.downgrade();
        let clear = clear_btn.downgrade();
        let strokes = strokes.clone();
        Rc::new(move || {
            let has_strokes = !strokes.borrow().is_empty();
            if let Some(button) = undo.upgrade() {
                button.set_sensitive(has_strokes);
            }
            if let Some(button) = clear.upgrade() {
                button.set_sensitive(has_strokes);
            }
        })
    };
    refresh_edit_btns();

    {
        let draw_mode = draw_mode.clone();
        let area = area.clone();
        draw_btn.connect_toggled(move |btn| {
            let on = btn.is_active();
            *draw_mode.borrow_mut() = on;
            area.set_cursor_from_name(Some(if on { "crosshair" } else { "grab" }));
        });
    }
    {
        let strokes = strokes.clone();
        let area = area.clone();
        let refresh = refresh_edit_btns.clone();
        undo_btn.connect_clicked(move |_| {
            strokes.borrow_mut().pop();
            refresh();
            area.queue_draw();
        });
    }
    {
        let strokes = strokes.clone();
        let area = area.clone();
        let refresh = refresh_edit_btns.clone();
        clear_btn.connect_clicked(move |_| {
            strokes.borrow_mut().clear();
            refresh();
            area.queue_draw();
        });
    }
    {
        // Copy the image as shown, drawings included, at full resolution.
        let s = state.clone();
        let pixbuf = pixbuf.clone();
        let strokes = strokes.clone();
        copy_btn.connect_clicked(move |b| {
            let texture = if strokes.borrow().is_empty() {
                Some(gdk::Texture::for_pixbuf(pixbuf.as_ref()))
            } else {
                let packed: Vec<_> = strokes
                    .borrow()
                    .iter()
                    .map(|st| (st.color, st.width, st.points.clone()))
                    .collect();
                export_annotated_image(pixbuf.as_ref(), &packed, &s.data_dir)
                    .ok()
                    .and_then(|p| gdk::Texture::from_filename(p).ok())
            };
            match texture {
                Some(texture) => {
                    b.clipboard().set_texture(&texture);
                    toast(&s, &crate::i18n::t("copied"));
                }
                None => toast(&s, &crate::i18n::t("media_unsupported_preview")),
            }
        });
    }
    {
        let s = state.clone();
        let win = win.downgrade();
        let pixbuf = pixbuf.clone();
        let strokes = strokes.clone();
        let src_path = path.to_string();
        send_btn.connect_clicked(move |_| {
            let out = if strokes.borrow().is_empty() {
                std::path::PathBuf::from(&src_path)
            } else {
                let packed: Vec<_> = strokes
                    .borrow()
                    .iter()
                    .map(|st| (st.color, st.width, st.points.clone()))
                    .collect();
                match export_annotated_image(pixbuf.as_ref(), &packed, &s.data_dir) {
                    Ok(p) => p,
                    Err(e) => {
                        toast(
                            &s,
                            &crate::i18n::tf("media_send_failed", &[("error", &e.to_string())]),
                        );
                        return;
                    }
                }
            };
            if send_local_image_file(&s, &out)
                && let Some(win) = win.upgrade()
            {
                win.close();
            }
        });
    }

    // Where the pointer is over the image, so the wheel zooms toward it.
    let pointer = Rc::new(RefCell::new(None::<(f64, f64)>));
    let motion = gtk::EventControllerMotion::new();
    {
        let p = pointer.clone();
        motion.connect_enter(move |_, x, y| *p.borrow_mut() = Some((x, y)));
        let p = pointer.clone();
        motion.connect_motion(move |_, x, y| *p.borrow_mut() = Some((x, y)));
        let p = pointer.clone();
        motion.connect_leave(move |_| *p.borrow_mut() = None);
    }
    area.add_controller(motion);

    // Scroll: the wheel zooms toward the pointer; Shift+wheel and sideways
    // scrolling (touchpad, tilt wheel) pan.
    let scroll_ctl = gtk::EventControllerScroll::new(
        gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::DISCRETE,
    );
    {
        let zoom_at = zoom_at.clone();
        let offset = offset.clone();
        let area = area.downgrade();
        let fast_paint = fast_paint.clone();
        let pointer = pointer.clone();
        scroll_ctl.connect_scroll(move |ctl, dx, dy| {
            let Some(area) = area.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let state = ctl.current_event_state();
            let shift = state.contains(gtk::gdk::ModifierType::SHIFT_MASK);
            if !shift && dy != 0.0 {
                let (px, py) = (*pointer.borrow())
                    .unwrap_or((area.width() as f64 * 0.5, area.height() as f64 * 0.5));
                let factor = if dy < 0.0 {
                    1.15
                } else if dy > 0.0 {
                    1.0 / 1.15
                } else {
                    return glib::Propagation::Stop;
                };
                zoom_at(factor, px, py, true);
                let fast_paint = fast_paint.clone();
                let area = area.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(120), move || {
                    *fast_paint.borrow_mut() = false;
                    area.queue_draw();
                });
                return glib::Propagation::Stop;
            }
            // Pan: Shift+wheel moves sideways, as in most viewers.
            let (dx, dy) = if shift && dx == 0.0 {
                (dy, 0.0)
            } else {
                (dx, dy)
            };
            let mut off = offset.borrow_mut();
            off.0 -= dx * 48.0;
            off.1 -= dy * 48.0;
            drop(off);
            area.queue_draw();
            glib::Propagation::Stop
        });
    }
    area.add_controller(scroll_ctl);

    // Drag: pan when browsing, draw when edit mode is on.
    let drag = gtk::GestureDrag::new();
    drag.set_button(1);
    {
        let draw_mode = draw_mode.clone();
        let pan_origin = pan_origin.clone();
        let offset = offset.clone();
        let active_stroke = active_stroke.clone();
        let brush_color = brush_color.clone();
        let brush_width = brush_width.clone();
        let zoom = zoom.clone();
        let area = area.downgrade();
        let fast_paint = fast_paint.clone();
        drag.connect_drag_begin(move |gesture, x, y| {
            let Some(area) = area.upgrade() else { return };
            if *draw_mode.borrow() {
                let z = (*zoom.borrow()).max(0.01);
                let (ox, oy) = *offset.borrow();
                let color = *brush_color.borrow();
                let width = (*brush_width.borrow() / z).max(1.0);
                *active_stroke.borrow_mut() = Some(Stroke {
                    color,
                    width,
                    points: vec![((x - ox) / z, (y - oy) / z)],
                });
                area.set_cursor_from_name(Some("crosshair"));
            } else {
                *pan_origin.borrow_mut() = *offset.borrow();
                *fast_paint.borrow_mut() = true;
                area.set_cursor_from_name(Some("grabbing"));
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
        });
    }
    {
        let draw_mode = draw_mode.clone();
        let pan_origin = pan_origin.clone();
        let offset = offset.clone();
        let active_stroke = active_stroke.clone();
        let zoom = zoom.clone();
        let area = area.downgrade();
        drag.connect_drag_update(move |gesture, _x, _y| {
            let Some(area) = area.upgrade() else { return };
            let Some((dx, dy)) = gesture.offset() else {
                return;
            };
            let Some((sx, sy)) = gesture.start_point() else {
                return;
            };
            if *draw_mode.borrow() {
                let z = (*zoom.borrow()).max(0.01);
                let (ox, oy) = *offset.borrow();
                if let Some(stroke) = active_stroke.borrow_mut().as_mut() {
                    stroke.points.push(((sx + dx - ox) / z, (sy + dy - oy) / z));
                }
                area.queue_draw();
            } else {
                let (ox, oy) = *pan_origin.borrow();
                *offset.borrow_mut() = (ox + dx, oy + dy);
                area.queue_draw();
            }
        });
    }
    {
        let draw_mode = draw_mode.clone();
        let active_stroke = active_stroke.clone();
        let strokes = strokes.clone();
        let area = area.downgrade();
        let refresh = refresh_edit_btns.clone();
        let fast_paint = fast_paint.clone();
        drag.connect_drag_end(move |_, _x, _y| {
            let Some(area) = area.upgrade() else { return };
            if *draw_mode.borrow() {
                if let Some(stroke) = active_stroke.borrow_mut().take()
                    && !stroke.points.is_empty()
                {
                    strokes.borrow_mut().push(stroke);
                    refresh();
                }
                area.set_cursor_from_name(Some("crosshair"));
            } else {
                *fast_paint.borrow_mut() = false;
                area.set_cursor_from_name(Some("grab"));
            }
            area.queue_draw();
        });
    }
    area.add_controller(drag);

    body.append(&area);
}

pub(super) type PackedStroke = ((f64, f64, f64, f64), f64, Vec<(f64, f64)>);

pub(super) fn export_annotated_image(
    pixbuf: &gdk_pixbuf::Pixbuf,
    strokes: &[PackedStroke],
    data_dir: &std::path::Path,
) -> anyhow::Result<PathBuf> {
    let w = pixbuf.width().max(1);
    let h = pixbuf.height().max(1);
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h)
        .map_err(|e| anyhow::anyhow!("cairo surface: {e}"))?;
    let cr = cairo::Context::new(&surface).map_err(|e| anyhow::anyhow!("cairo: {e}"))?;
    gdk::prelude::GdkCairoContextExt::set_source_pixbuf(&cr, pixbuf, 0.0, 0.0);
    cr.paint().map_err(|e| anyhow::anyhow!("paint: {e}"))?;

    for (color, width, points) in strokes {
        if points.is_empty() {
            continue;
        }
        let (r, g, b, a) = *color;
        cr.set_source_rgba(r, g, b, a);
        cr.set_line_width(*width);
        cr.set_line_cap(cairo::LineCap::Round);
        cr.set_line_join(cairo::LineJoin::Round);
        cr.move_to(points[0].0, points[0].1);
        for &(x, y) in points.iter().skip(1) {
            cr.line_to(x, y);
        }
        if points.len() == 1 {
            cr.line_to(points[0].0 + 0.01, points[0].1);
        }
        cr.stroke().map_err(|e| anyhow::anyhow!("stroke: {e}"))?;
    }

    let dir = data_dir.join("cache/media");
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(format!(
        "annotated-{}.png",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    ));
    let mut file = std::fs::File::create(&dest)?;
    surface
        .write_to_png(&mut file)
        .map_err(|e| anyhow::anyhow!("png: {e}"))?;
    Ok(dest)
}

pub(super) fn send_local_image_file(state: &AppState, path: &std::path::Path) -> bool {
    let Some(chat_mid) = state.current_chat.borrow().clone() else {
        toast(state, &crate::i18n::t("select_chat_first"));
        return false;
    };
    if !*state.session_ready.borrow() {
        toast(state, &crate::i18n::t("still_restoring"));
        return false;
    }
    let cached = match copy_into_media_cache(state, path) {
        Ok(p) => p,
        Err(e) => {
            toast(
                state,
                &crate::i18n::tf("media_send_failed", &[("error", &e.to_string())]),
            );
            return false;
        }
    };
    let path_str = cached.to_string_lossy().to_string();
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("image.png")
        .to_string();
    match state
        .sidecar
        .send_media(&chat_mid, &path_str, "image", None)
    {
        Ok(id) => {
            begin_optimistic_send(
                state,
                id,
                &chat_mid,
                MessageInfo {
                    id: String::new(),
                    text: "[Image]".into(),
                    from: String::new(),
                    to: chat_mid.clone(),
                    mine: true,
                    created_time: now_ms(),
                    content_type: "IMAGE".into(),
                    image_path: Some(path_str.clone()),
                    audio_path: None,
                    file_name: Some(file_name),
                    file_path: Some(path_str),
                    duration_ms: None,
                    flex: None,
                    flex_image_paths: Default::default(),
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
                },
            );
            show_upload_progress(state, 0.02, &crate::i18n::t("media_uploading"));
            dismiss_new_marker(state);
            pin_messages_to_latest(state);
            true
        }
        Err(e) => {
            toast(
                state,
                &crate::i18n::tf("media_send_failed", &[("error", &e.to_string())]),
            );
            false
        }
    }
}

pub(super) fn append_pdf_viewer(body: &gtk::Box, path: &str, suggest_name: &str) {
    let wrap = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .margin_start(16)
        .margin_end(16)
        .margin_top(12)
        .margin_bottom(12)
        .hexpand(true)
        .vexpand(true)
        .css_classes(["line-media-viewer-doc"])
        .build();

    let preview_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .hexpand(true)
        .vexpand(true)
        .halign(gtk::Align::Fill)
        .css_classes(["line-media-viewer-pdf-preview"])
        .build();

    // Render first page with pdftoppm when available.
    let cache = std::env::temp_dir().join(format!(
        "line-gtk-pdf-{}-preview",
        std::path::Path::new(path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("doc")
    ));
    let _ = std::fs::create_dir_all(&cache);
    let out_prefix = cache.join("page");
    let rendered = std::process::Command::new("pdftoppm")
        .args([
            "-jpeg",
            "-f",
            "1",
            "-l",
            "1",
            "-r",
            "120",
            path,
            out_prefix.to_str().unwrap_or("/tmp/line-gtk-pdf"),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let preview_path = cache.join("page-1.jpg");
    if rendered && preview_path.is_file() {
        let scroll = gtk::ScrolledWindow::builder()
            .hexpand(true)
            .vexpand(true)
            .build();
        let pic = gtk::Picture::for_filename(&preview_path);
        pic.set_content_fit(gtk::ContentFit::Contain);
        pic.set_can_shrink(true);
        pic.set_hexpand(true);
        pic.set_vexpand(true);
        scroll.set_child(Some(&pic));
        preview_box.append(&scroll);
    } else {
        let hint = gtk::Label::builder()
            .label(crate::i18n::t("media_pdf_preview"))
            .css_classes(["title-3"])
            .build();
        preview_box.append(&hint);
    }

    let meta = gtk::Label::builder()
        .label({
            let size = std::fs::metadata(path)
                .map(|m| format_bytes(m.len()))
                .unwrap_or_else(|_| "?".into());
            format!(
                "{suggest_name} · {}",
                crate::i18n::tf("media_file_size", &[("size", &size)])
            )
        })
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();

    // Optional text extract for searchable peek.
    let text_out = std::process::Command::new("pdftotext")
        .args(["-f", "1", "-l", "2", "-layout", path, "-"])
        .output()
        .ok()
        .and_then(|o| {
            if o.status.success() {
                String::from_utf8(o.stdout).ok()
            } else {
                None
            }
        })
        .unwrap_or_default();
    if !text_out.trim().is_empty() {
        let scroll = gtk::ScrolledWindow::builder()
            .hexpand(true)
            .min_content_height(140)
            .css_classes(["line-media-viewer-text-scroll"])
            .build();
        let tv = gtk::TextView::builder()
            .editable(false)
            .cursor_visible(false)
            .wrap_mode(gtk::WrapMode::WordChar)
            .monospace(true)
            .css_classes(["line-media-viewer-text"])
            .build();
        let buf = tv.buffer();
        let snippet: String = text_out.chars().take(4_000).collect();
        buf.set_text(&snippet);
        scroll.set_child(Some(&tv));
        wrap.append(&preview_box);
        wrap.append(&meta);
        wrap.append(&scroll);
    } else {
        wrap.append(&preview_box);
        wrap.append(&meta);
    }

    let open_btn = gtk::Button::builder()
        .label(crate::i18n::t("media_open_externally"))
        .halign(gtk::Align::Start)
        .css_classes(["suggested-action"])
        .build();
    let path_owned = path.to_string();
    open_btn.connect_clicked(move |_| open_path_externally(&path_owned));
    wrap.append(&open_btn);
    body.append(&wrap);
}

pub(super) fn append_text_viewer(body: &gtk::Box, path: &str) {
    let scroll = gtk::ScrolledWindow::builder()
        .hexpand(true)
        .vexpand(true)
        .css_classes(["line-media-viewer-text-scroll"])
        .build();
    let tv = gtk::TextView::builder()
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk::WrapMode::WordChar)
        .monospace(true)
        .left_margin(14)
        .right_margin(14)
        .top_margin(12)
        .bottom_margin(12)
        .css_classes(["line-media-viewer-text"])
        .build();
    let buf = tv.buffer();
    const LIMIT: u64 = 1_500_000;
    let meta = std::fs::metadata(path).ok();
    let truncated = meta.map(|m| m.len() > LIMIT).unwrap_or(false);
    match std::fs::read(path) {
        Ok(bytes) => {
            let slice = if bytes.len() as u64 > LIMIT {
                &bytes[..LIMIT as usize]
            } else {
                &bytes[..]
            };
            let text = String::from_utf8_lossy(slice);
            if truncated {
                buf.set_text(&format!(
                    "{}\n\n{}",
                    crate::i18n::t("media_text_truncated"),
                    text
                ));
            } else {
                buf.set_text(&text);
            }
        }
        Err(e) => {
            buf.set_text(&crate::i18n::tf(
                "file_read_failed",
                &[("error", &e.to_string())],
            ));
        }
    }
    scroll.set_child(Some(&tv));
    body.append(&scroll);
}

pub(super) fn append_audio_viewer(state: &AppState, body: &gtk::Box, path: &str) {
    let wrap = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(16)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .hexpand(true)
        .vexpand(true)
        .css_classes(["line-media-viewer-audio"])
        .build();
    let icon = gtk::Image::from_icon_name("audio-x-generic-symbolic");
    icon.set_pixel_size(72);
    let size = std::fs::metadata(path)
        .map(|m| format_bytes(m.len()))
        .unwrap_or_else(|_| "?".into());
    let label = gtk::Label::builder()
        .label(crate::i18n::tf("media_file_size", &[("size", &size)]))
        .css_classes(["dim-label"])
        .build();
    let play = gtk::Button::builder()
        .label(crate::i18n::t("play_voice"))
        .css_classes(["suggested-action", "pill"])
        .build();
    let cfg = state.config.clone();
    let toast_state = state.clone();
    let path = path.to_string();
    play.connect_clicked(move |_| {
        if let Err(e) = play_audio_file(&path, &cfg.borrow().audio_output) {
            toast(
                &toast_state,
                &crate::i18n::tf("voice_play_failed", &[("error", &e)]),
            );
        }
    });
    wrap.append(&icon);
    wrap.append(&label);
    wrap.append(&play);
    body.append(&wrap);
}

pub(super) fn append_generic_file_viewer(body: &gtk::Box, path: &str, suggest_name: &str) {
    let wrap = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .hexpand(true)
        .vexpand(true)
        .margin_start(24)
        .margin_end(24)
        .css_classes(["line-media-viewer-generic"])
        .build();
    let icon = gtk::Image::from_icon_name("folder-download-symbolic");
    icon.set_pixel_size(64);
    let name = gtk::Label::builder()
        .label(suggest_name)
        .wrap(true)
        .justify(gtk::Justification::Center)
        .css_classes(["title-3"])
        .build();
    let size = std::fs::metadata(path)
        .map(|m| format_bytes(m.len()))
        .unwrap_or_else(|_| "?".into());
    let meta = gtk::Label::builder()
        .label(crate::i18n::tf("media_file_size", &[("size", &size)]))
        .css_classes(["dim-label"])
        .build();
    let hint = gtk::Label::builder()
        .label(crate::i18n::t("media_unsupported_preview"))
        .wrap(true)
        .justify(gtk::Justification::Center)
        .css_classes(["dim-label"])
        .build();
    let open_btn = gtk::Button::builder()
        .label(crate::i18n::t("media_open_externally"))
        .css_classes(["suggested-action"])
        .build();
    let path_owned = path.to_string();
    open_btn.connect_clicked(move |_| open_path_externally(&path_owned));
    wrap.append(&icon);
    wrap.append(&name);
    wrap.append(&meta);
    wrap.append(&hint);
    wrap.append(&open_btn);
    body.append(&wrap);
}

pub(super) fn pulse_device_list(kind: &str) -> Vec<(String, String)> {
    // kind: "sources" | "sinks"
    let out = std::process::Command::new("pactl")
        .args(["list", "short", kind])
        .output()
        .ok();
    let Some(out) = out else {
        return vec![("default".into(), "Default".into())];
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut list = vec![("default".into(), "Default".into())];
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 2 {
            continue;
        }
        let name = cols[1].to_string();
        // Skip monitors as record sources unless nothing else.
        if kind == "sources" && name.contains(".monitor") {
            continue;
        }
        let label = name.clone();
        list.push((name, label));
    }
    list
}

pub fn pulse_sources() -> Vec<(String, String)> {
    pulse_device_list("sources")
}

pub fn pulse_sinks() -> Vec<(String, String)> {
    pulse_device_list("sinks")
}

pub(super) fn guess_media_o_type(path: &std::path::Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "gif" => "gif",
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "heic" => "image",
        "mp4" | "webm" | "mov" | "mkv" | "m4v" => "video",
        "m4a" | "mp3" | "wav" | "ogg" | "oga" | "aac" | "flac" => "audio",
        _ => "file",
    }
}

pub(super) fn ffprobe_duration_ms(path: &std::path::Path) -> Option<u64> {
    let out = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
            path.to_str()?,
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let secs: f64 = text.trim().parse().ok()?;
    if !secs.is_finite() || secs <= 0.0 {
        return None;
    }
    Some((secs * 1000.0).round() as u64)
}

pub(super) fn copy_into_media_cache(
    state: &AppState,
    src: &std::path::Path,
) -> anyhow::Result<PathBuf> {
    let dir = state.data_dir.join("cache/media");
    std::fs::create_dir_all(&dir)?;
    // Keep the original name (the sidecar strips the `out-<ms>-` prefix and
    // sends the rest as the file name), minus anything unsafe in a path.
    let original = src
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file.bin")
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect::<String>();
    let name = format!(
        "out-{}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0),
        original
    );
    let dest = dir.join(name);
    std::fs::copy(src, &dest)?;
    Ok(dest)
}

pub(super) fn mark_media_failed(state: &AppState, message_id: &str) {
    let Some(bubble) = state.media_slots.borrow().get(message_id).cloned() else {
        return;
    };
    let msg = state.media_msgs.borrow().get(message_id).cloned();
    let is_video = msg
        .as_ref()
        .map(|m| m.content_type.eq_ignore_ascii_case("video"))
        .unwrap_or(false);
    // Don't clobber a voice card with "image unavailable".
    let mut child = bubble.first_child();
    while let Some(w) = child {
        let next = w.next_sibling();
        if w.css_classes().iter().any(|c| c == "line-voice-card") {
            // Keep voice UI; just mark play unavailable text if needed.
            let fail = gtk::Label::builder()
                .label(crate::i18n::t("voice_unavailable"))
                .xalign(0.0)
                .css_classes(["dim-label", "line-media-failed"])
                .build();
            bubble.append(&fail);
            return;
        }
        child = next;
    }
    let mut child = bubble.first_child();
    while let Some(w) = child {
        let next = w.next_sibling();
        let drop = w.css_classes().iter().any(|c| {
            c == "line-media-placeholder"
                || c == "line-bubble-image"
                || c == "line-media-failed"
                || c == "line-video-wrap"
                || c == "line-video-placeholder"
        }) || w.downcast_ref::<gtk::Picture>().is_some()
            || w.downcast_ref::<gtk::Overlay>().is_some();
        if drop {
            bubble.remove(&w);
        }
        child = next;
    }
    if is_video && let Some(msg) = msg.as_ref() {
        append_video_placeholder(state, &bubble, msg, true);
        return;
    }
    let label = gtk::Label::builder()
        .label(crate::i18n::t("image_unavailable"))
        .xalign(0.0)
        .css_classes(["dim-label", "line-media-failed"])
        .build();
    bubble.append(&label);
}

pub(super) fn make_media_picture_placeholder(sticker: bool) -> gtk::Picture {
    let (w, h) = if sticker { (128, 128) } else { (220, 160) };
    gtk::Picture::builder()
        .content_fit(if sticker {
            gtk::ContentFit::Contain
        } else {
            gtk::ContentFit::Cover
        })
        .can_shrink(true)
        .width_request(w)
        .height_request(h)
        .css_classes(if sticker {
            ["line-sticker-image"]
        } else {
            ["line-bubble-image"]
        })
        .build()
}

pub(super) fn wrap_video_thumb(
    state: &AppState,
    pic: &gtk::Picture,
    msg: &MessageInfo,
) -> gtk::Overlay {
    pic.add_css_class("line-video-thumb");
    pic.set_tooltip_text(Some(&crate::i18n::t("media_open_video")));
    let overlay = gtk::Overlay::builder()
        .child(pic)
        .css_classes(["line-video-wrap"])
        .build();
    let badge = gtk::Image::builder()
        .icon_name("media-playback-start-symbolic")
        .pixel_size(28)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .css_classes(["line-video-play-badge"])
        .build();
    overlay.add_overlay(&badge);
    wire_media_open_click_widget(state, overlay.upcast_ref::<gtk::Widget>(), msg);
    overlay
}

pub(super) fn append_video_placeholder(
    state: &AppState,
    bubble: &gtk::Box,
    msg: &MessageInfo,
    failed: bool,
) {
    let box_ = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .width_request(180)
        .height_request(110)
        .css_classes(if failed {
            vec!["line-video-placeholder", "line-media-failed"]
        } else {
            vec!["line-video-placeholder", "line-media-placeholder"]
        })
        .build();
    let icon = gtk::Image::builder()
        .icon_name(if failed {
            "media-playback-start-symbolic"
        } else {
            "content-loading-symbolic"
        })
        .pixel_size(28)
        .css_classes(["line-video-play-badge"])
        .build();
    let label = gtk::Label::builder()
        .label(if failed {
            crate::i18n::t("video_unavailable")
        } else {
            crate::i18n::t("media_open_video")
        })
        .wrap(true)
        .justify(gtk::Justification::Center)
        .css_classes(["dim-label"])
        .build();
    box_.append(&icon);
    box_.append(&label);
    wire_media_open_click_widget(state, box_.upcast_ref::<gtk::Widget>(), msg);
    bubble.append(&box_);
}

pub(super) fn show_upload_progress(state: &AppState, progress: f64, label: &str) {
    let frac = progress.clamp(0.0, 1.0);
    state.upload_bar.set_fraction(frac);
    let text = if label.is_empty() {
        crate::i18n::t("media_uploading")
    } else {
        label.to_string()
    };
    state.upload_label.set_text(&text);
    state.upload_revealer.set_reveal_child(true);
    state.status.set_text(&text);
}

pub(super) fn hide_upload_progress(state: &AppState) {
    state.upload_revealer.set_reveal_child(false);
    state.upload_bar.set_fraction(0.0);
    state.upload_label.set_text("");
}

pub(super) fn wire_media_open_click_widget(
    state: &AppState,
    widget: &gtk::Widget,
    msg: &MessageInfo,
) {
    let click = gtk::GestureClick::new();
    click.set_button(1);
    let s = state.clone();
    let msg = msg.clone();
    click.connect_released(move |_, _n, _x, _y| {
        request_media_download(&s, &msg, "open_viewer");
    });
    widget.add_controller(click);
    widget.set_cursor_from_name(Some("pointer"));
}

pub(super) fn raw_frame_to_pixbuf(frame: &crate::sticker_anim::RawFrame) -> Option<Pixbuf> {
    let bytes = glib::Bytes::from_owned(frame.rgba.clone());
    Some(Pixbuf::from_bytes(
        &bytes,
        gdk_pixbuf::Colorspace::Rgb,
        true,
        8,
        frame.width,
        frame.height,
        frame.width * 4,
    ))
}

pub(super) fn apply_frames_to_picture(
    picture: &gtk::Picture,
    frames: crate::sticker_anim::AnimFrames,
    animate: bool,
) {
    let Some(first) = frames.frames.first().and_then(raw_frame_to_pixbuf) else {
        return;
    };
    picture.set_paintable(Some(&gdk::Texture::for_pixbuf(&first)));
    if !animate || frames.frames.len() <= 1 {
        return;
    }

    let max_plays = frames.plays;
    let pixbufs: Vec<(Pixbuf, u32)> = frames
        .frames
        .iter()
        .filter_map(|f| {
            let pb = raw_frame_to_pixbuf(f)?;
            Some((pb, f.delay_ms))
        })
        .collect();
    if pixbufs.len() <= 1 {
        return;
    }

    let frames = std::rc::Rc::new(pixbufs);
    let idx = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let completed_plays = std::rc::Rc::new(std::cell::Cell::new(0u32));
    let picture = picture.clone();

    fn schedule(
        picture: gtk::Picture,
        frames: std::rc::Rc<Vec<(Pixbuf, u32)>>,
        idx: std::rc::Rc<std::cell::Cell<usize>>,
        completed_plays: std::rc::Rc<std::cell::Cell<u32>>,
        max_plays: u32,
    ) {
        let delay = frames
            .get(idx.get())
            .map(|(_, d)| (*d as u64).max(20))
            .unwrap_or(50);
        let picture_weak = picture.downgrade();
        glib::timeout_add_local_once(std::time::Duration::from_millis(delay), move || {
            let Some(picture) = picture_weak.upgrade() else {
                return;
            };
            if picture.parent().is_none() {
                return;
            }
            let next = (idx.get() + 1) % frames.len();
            if next == 0 {
                let completed = completed_plays.get().saturating_add(1);
                completed_plays.set(completed);
                if max_plays > 0 && completed >= max_plays {
                    return;
                }
            }
            idx.set(next);
            if let Some((pb, _)) = frames.get(next) {
                picture.set_paintable(Some(&gdk::Texture::for_pixbuf(pb)));
            }
            schedule(picture, frames, idx, completed_plays, max_plays);
        });
    }

    schedule(picture, frames, idx, completed_plays, max_plays);
}

pub(super) fn attach_texture_async(picture: gtk::Picture, path: String, max_px: i32) {
    attach_texture_async_anim(picture, path, max_px, false);
}

pub(super) fn attach_texture_async_anim(
    picture: gtk::Picture,
    path: String,
    max_px: i32,
    animate: bool,
) {
    let (tx, rx) = async_channel::bounded::<Option<crate::sticker_anim::AnimFrames>>(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(crate::sticker_anim::load_scaled(&path, max_px, animate));
    });
    glib::spawn_future_local(async move {
        match rx.recv().await {
            Ok(Some(frames)) => apply_frames_to_picture(&picture, frames, animate),
            _ => {
                if let Some(parent) = picture.parent()
                    && let Some(box_) = parent.downcast_ref::<gtk::Box>()
                {
                    box_.remove(&picture);
                    let label = gtk::Label::builder()
                        .label(crate::i18n::t("image_unavailable"))
                        .xalign(0.0)
                        .css_classes(["dim-label", "line-media-failed"])
                        .build();
                    box_.append(&label);
                }
            }
        }
    });
}

pub(super) fn pump_media_queue(state: &AppState) {
    if *state.media_pumping.borrow() {
        return;
    }
    let next = state.media_queue.borrow_mut().pop_front();
    let Some((message_id, image_path)) = next else {
        return;
    };
    if !std::path::Path::new(&image_path).exists() {
        mark_media_failed(state, &message_id);
        let state = state.clone();
        glib::idle_add_local_once(move || pump_media_queue(&state));
        return;
    }

    let Some(bubble) = state.media_slots.borrow().get(&message_id).cloned() else {
        // Bubble not mounted yet (list rebuild / idle chunk). Keep the path so
        // append_message can attach it when the row appears; do not spin the queue.
        state
            .media_ready_paths
            .borrow_mut()
            .insert(message_id, image_path);
        let state = state.clone();
        glib::idle_add_local_once(move || pump_media_queue(&state));
        return;
    };

    *state.media_pumping.borrow_mut() = true;
    let is_sticker = bubble
        .css_classes()
        .iter()
        .any(|c| c == "line-bubble-sticker");

    // Keep the "Loading…" label until decode succeeds.
    let max_px = if is_sticker { 128 } else { 320 };
    let animate = is_sticker && state.config.borrow().animations;
    let state2 = state.clone();
    let bubble2 = bubble.clone();
    let message_id2 = message_id.clone();

    let (tx, rx) = async_channel::bounded::<Option<crate::sticker_anim::AnimFrames>>(1);
    let image_path2 = image_path.clone();
    std::thread::spawn(move || {
        let loaded =
            crate::sticker_anim::load_scaled(&image_path2, max_px, animate).or_else(|| {
                // Brief retry — avoids rare races right after atomic rename.
                std::thread::sleep(std::time::Duration::from_millis(30));
                crate::sticker_anim::load_scaled(&image_path2, max_px, animate)
            });
        let _ = tx.send_blocking(loaded);
    });
    glib::spawn_future_local(async move {
        let frames = rx.recv().await.ok().flatten();
        if let Some(frames) = frames {
            let mut child = bubble2.first_child();
            while let Some(w) = child {
                let next_w = w.next_sibling();
                if w.css_classes().iter().any(|c| {
                    c == "line-media-placeholder"
                        || c == "line-media-failed"
                        || c == "line-bubble-image"
                        || c == "line-video-wrap"
                        || c == "line-video-placeholder"
                }) || w.downcast_ref::<gtk::Picture>().is_some()
                    || w.downcast_ref::<gtk::Overlay>().is_some()
                {
                    bubble2.remove(&w);
                }
                child = next_w;
            }
            let pic = make_media_picture_placeholder(is_sticker);
            apply_frames_to_picture(&pic, frames, animate);
            let msg = state2.media_msgs.borrow().get(&message_id2).cloned();
            let is_video = msg
                .as_ref()
                .map(|m| m.content_type.eq_ignore_ascii_case("video"))
                .unwrap_or(false);
            let is_image = msg
                .as_ref()
                .map(|m| m.content_type.eq_ignore_ascii_case("image"))
                .unwrap_or(false);
            if !is_sticker && is_video {
                if let Some(msg) = msg.as_ref() {
                    let overlay = wrap_video_thumb(&state2, &pic, msg);
                    bubble2.append(&overlay);
                } else {
                    bubble2.append(&pic);
                }
            } else {
                bubble2.append(&pic);
                if !is_sticker
                    && is_image
                    && let Some(msg) = msg.as_ref()
                {
                    wire_media_open_click(&state2, &pic, msg, "image");
                    pic.set_tooltip_text(Some(&crate::i18n::t("media_open_image")));
                }
            }
            if *state2.stick_bottom.borrow() {
                scroll_messages_to_end(&state2);
            }
        } else {
            mark_media_failed(&state2, &message_id2);
        }
        *state2.media_pumping.borrow_mut() = false;
        let state3 = state2.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(12), move || {
            pump_media_queue(&state3);
        });
    });
}

/// Pick a chat or group and send this media file there.
fn share_media_picker(state: &AppState, path: &str, suggest_name: &str) {
    // Stage under the name the recipient should see (the cache file is named
    // after the message id).
    let staged = {
        let dir = state.data_dir.join("cache/media/share");
        let _ = std::fs::create_dir_all(&dir);
        let dest = dir.join(suggest_name.replace(['/', '\\'], "_"));
        if std::fs::copy(path, &dest).is_ok() {
            dest
        } else {
            PathBuf::from(path)
        }
    };

    let dialog = libadwaita::Dialog::builder()
        .title(crate::i18n::t("share_to_title"))
        .content_width(420)
        .content_height(560)
        .build();
    let header = libadwaita::HeaderBar::new();
    let search = gtk::SearchEntry::builder()
        .placeholder_text(crate::i18n::t("search"))
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["navigation-sidebar"])
        .build();
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&list)
        .build();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.append(&search);
    column.append(&scroller);
    let view = libadwaita::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&column));
    dialog.set_child(Some(&view));

    let mut chats: Vec<ChatInfo> = state
        .chats
        .borrow()
        .iter()
        .filter(|c| !c.mid.is_empty())
        .cloned()
        .collect();
    chats.sort_by_key(|c| std::cmp::Reverse(c.last_activity));
    let names: Rc<Vec<String>> = Rc::new(chats.iter().map(|c| c.name.to_lowercase()).collect());
    let avatars = avatar_loader::AvatarLoader::start(64);
    for chat in &chats {
        let row_box = gtk::Box::builder()
            .spacing(10)
            .margin_top(4)
            .margin_bottom(4)
            .build();
        let avatar = libadwaita::Avatar::new(32, Some(&chat.name), true);
        avatars.attach(&chat.mid, chat.avatar_path.as_deref(), &avatar);
        let label = gtk::Label::builder()
            .label(&chat.name)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        row_box.append(&avatar);
        row_box.append(&label);
        let row = gtk::ListBoxRow::builder()
            .child(&row_box)
            .activatable(true)
            .build();
        list.append(&row);
    }

    {
        let names = names.clone();
        let search_c = search.clone();
        list.set_filter_func(move |row| {
            let q = search_c.text().to_lowercase();
            q.is_empty()
                || usize::try_from(row.index())
                    .ok()
                    .and_then(|i| names.get(i))
                    .is_some_and(|n| n.contains(q.trim()))
        });
    }
    {
        let list = list.clone();
        search.connect_search_changed(move |_| list.invalidate_filter());
    }

    let chats = Rc::new(chats);
    {
        let (state, dialog, chats) = (state.clone(), dialog.clone(), chats.clone());
        list.connect_row_activated(move |_, row| {
            let Some(chat) = usize::try_from(row.index()).ok().and_then(|i| chats.get(i)) else {
                return;
            };
            dialog.close();
            send_local_media_path_to(&state, &chat.mid, staged.clone());
            toast(
                &state,
                &crate::i18n::tf("shared_to", &[("name", &chat.name)]),
            );
        });
    }
    let avatars = RefCell::new(Some(avatars));
    dialog.connect_closed(move |_| {
        avatars.borrow_mut().take();
    });
    dialog.present(Some(&state.window));
    search.grab_focus();
}
