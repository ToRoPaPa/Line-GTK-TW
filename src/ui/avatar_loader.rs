//! Avatars for long lists, decoded one by one on a worker thread. Decoding
//! hundreds of them on the GTK thread froze the whole app for seconds.

use super::media::raw_frame_to_pixbuf;
use crate::sticker_anim::{AnimFrames, load_scaled};
use gtk::{gdk, glib};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub(super) struct AvatarLoader {
    widgets: RefCell<HashMap<String, libadwaita::Avatar>>,
    /// Decoded pictures, kept so that a rebuilt list shows them at once.
    ready: RefCell<HashMap<String, gdk::Texture>>,
    jobs: async_channel::Sender<(String, String)>,
    results: async_channel::Receiver<(String, AnimFrames)>,
}

impl AvatarLoader {
    /// Works until the last reference is dropped.
    pub(super) fn start(max_px: i32) -> Rc<Self> {
        let (jobs, queue) = async_channel::unbounded::<(String, String)>();
        let (done, results) = async_channel::bounded(8);
        std::thread::spawn(move || {
            while let Ok((mid, path)) = queue.recv_blocking() {
                let Some(frames) = load_scaled(&path, max_px, false) else {
                    continue;
                };
                // Fails once the list is gone; the rest is not needed.
                if done.send_blocking((mid, frames)).is_err() {
                    break;
                }
            }
        });
        let loader = Rc::new(Self {
            widgets: Default::default(),
            ready: Default::default(),
            jobs,
            results: results.clone(),
        });
        let weak = Rc::downgrade(&loader);
        glib::spawn_future_local(async move {
            while let Ok((mid, frames)) = results.recv().await {
                let Some(loader) = weak.upgrade() else { break };
                if let Some(pixbuf) = frames.frames.first().and_then(raw_frame_to_pixbuf) {
                    loader.show(mid, gdk::Texture::for_pixbuf(&pixbuf));
                }
            }
        });
        loader
    }

    /// Show this person's picture in `avatar` as soon as it is decoded.
    pub(super) fn attach(&self, mid: &str, path: Option<&str>, avatar: &libadwaita::Avatar) {
        if let Some(texture) = self.ready.borrow().get(mid) {
            avatar.set_custom_image(Some(texture));
        } else if let Some(path) = path {
            self.load(mid, path);
        }
        self.widgets
            .borrow_mut()
            .insert(mid.to_string(), avatar.clone());
    }

    /// The picture file changed.
    pub(super) fn reload(&self, mid: &str, path: &str) {
        if self.widgets.borrow().contains_key(mid) {
            self.load(mid, path);
        }
    }

    /// The list is being rebuilt; decoded pictures stay.
    pub(super) fn detach_all(&self) {
        self.widgets.borrow_mut().clear();
    }

    fn load(&self, mid: &str, path: &str) {
        let _ = self.jobs.try_send((mid.to_string(), path.to_string()));
    }

    fn show(&self, mid: String, texture: gdk::Texture) {
        if let Some(avatar) = self.widgets.borrow().get(&mid) {
            avatar.set_custom_image(Some(&texture));
        }
        self.ready.borrow_mut().insert(mid, texture);
    }
}

impl Drop for AvatarLoader {
    fn drop(&mut self) {
        self.results.close();
    }
}
