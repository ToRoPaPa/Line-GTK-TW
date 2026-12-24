use super::{call_window, friends, login, virtual_list};
use crate::config::AppConfig;
use crate::protocol::{ChatInfo, MessageInfo};
use crate::sidecar::Sidecar;
use gtk::glib;
use libadwaita::{Application, ApplicationWindow};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;

/// Currently playing voice bubble (UI + process).
pub(super) struct VoicePlayback {
    pub child: std::process::Child,
    pub msg_id: String,
    pub play_btn: gtk::Button,
    pub wave: gtk::DrawingArea,
    pub dur: gtk::Label,
    pub duration_ms: u64,
    pub started: std::time::Instant,
    pub progress: Rc<RefCell<f32>>,
    pub total_label: String,
    pub tick: Option<glib::SourceId>,
}

pub(super) type MessageListFingerprint = (String, usize, String, String);

#[derive(Clone)]
pub(super) struct AppState {
    pub app: Application,
    pub sidecar: Rc<Sidecar>,
    pub window: ApplicationWindow,
    pub toast_overlay: libadwaita::ToastOverlay,
    pub stack: gtk::Stack,
    pub chat_list: gtk::ListBox,
    pub message_list: virtual_list::VirtualMessageList,
    pub message_scroll: gtk::ScrolledWindow,
    pub flex_previews: Rc<super::flex_cards::PreviewQueue>,
    pub composer: super::composer_input::ComposerInput,
    pub composer_row: gtk::Box,
    pub conversation: gtk::Box,
    pub send_btn: gtk::Button,
    pub status: gtk::Label,
    pub login: Rc<login::LoginWidgets>,
    pub profile_label: gtk::Label,
    pub profile_avatar: gtk::Picture,
    pub brand_label: gtk::Label,
    pub brand_icon: gtk::Image,
    pub chat_title: gtk::Label,
    pub chat_subtitle: gtk::Label,
    pub side_stack: gtk::Stack,
    pub side_spinner: gtk::Spinner,
    pub side_empty: gtk::Label,
    pub side_load_label: gtk::Label,
    pub msg_stack: gtk::Stack,
    pub msg_spinner: gtk::Spinner,
    pub msg_empty: gtk::Label,
    pub msg_load_label: gtk::Label,
    pub msg_idle: gtk::Label,
    pub current_chat: Rc<RefCell<Option<String>>>,
    pub chats: Rc<RefCell<Vec<ChatInfo>>>,
    pub chat_avatars: Rc<RefCell<HashMap<String, gtk::Picture>>>,
    pub chat_previews: Rc<RefCell<HashMap<String, gtk::Label>>>,
    pub chat_times: Rc<RefCell<HashMap<String, gtk::Label>>>,
    pub chat_unread_badges: Rc<RefCell<HashMap<String, gtk::Label>>>,
    pub media_slots: Rc<RefCell<HashMap<String, gtk::Box>>>,
    pub media_msgs: Rc<RefCell<HashMap<String, MessageInfo>>>,
    pub receipt_slots: Rc<RefCell<HashMap<String, gtk::Label>>>,
    pub msg_created: Rc<RefCell<HashMap<String, i64>>>,
    pub last_msg_day: Rc<RefCell<Option<String>>>,
    /// Sender of the previous row, to group consecutive group-chat messages.
    pub last_sender: Rc<RefCell<Option<String>>>,
    pub seen_msg_ids: Rc<RefCell<HashSet<String>>>,
    pub last_incoming_id: Rc<RefCell<Option<String>>>,
    /// chat mid -> (reader mid -> last message id they read).
    pub read_by: Rc<RefCell<HashMap<String, HashMap<String, String>>>>,
    pub restored_last_chat: Rc<RefCell<bool>>,
    pub media_queue: Rc<RefCell<VecDeque<(String, String)>>>,
    pub media_pumping: Rc<RefCell<bool>>,
    pub stick_bottom: Rc<RefCell<bool>>,
    pub scroll_pinning: Rc<RefCell<bool>>,
    pub scroll_pin_gen: Rc<RefCell<u64>>,
    pub new_sep_row: Rc<RefCell<Option<gtk::ListBoxRow>>>,
    pub pending_new_below: Rc<RefCell<u32>>,
    pub jump_banner: gtk::Revealer,
    pub reply_revealer: gtk::Revealer,
    pub reply_title: gtk::Label,
    pub reply_snippet: gtk::Label,
    pub reply_close: gtk::Button,
    /// The message the composer is replying to.
    pub replying_to: Rc<RefCell<Option<MessageInfo>>>,
    pub mention_ui: Rc<super::mentions::MentionUi>,
    /// Reactions per message id, and the row strip that shows them.
    pub msg_reactions: Rc<RefCell<HashMap<String, Vec<crate::protocol::Reaction>>>>,
    pub reaction_slots: Rc<RefCell<HashMap<String, gtk::Box>>>,
    /// Unsent composer text per chat, kept while switching chats.
    pub drafts: Rc<RefCell<HashMap<String, String>>>,
    /// Retries of a failed background refresh, and whether one is scheduled.
    pub refresh_retries: Rc<std::cell::Cell<u32>>,
    pub refresh_retry_pending: Rc<std::cell::Cell<bool>>,
    pub msg_search: Rc<super::message_search::SearchUi>,
    /// Open quick reply windows by chat mid.
    pub reply_windows: Rc<RefCell<HashMap<String, Rc<super::notification_reply::ReplyWindow>>>>,
    pub jump_banner_btn: gtk::Button,
    pub jump_banner_label: gtk::Label,
    pub pending: Rc<RefCell<HashMap<u64, Pending>>>,
    pub pending_rows: Rc<RefCell<HashMap<String, gtk::ListBoxRow>>>,
    /// Messages shown live in the open thread (sent, pushed, or still sending)
    /// since it was opened. A history fetch that was already in flight
    /// returns a list without them; `apply_messages` puts them back.
    pub live_msgs: Rc<RefCell<Vec<MessageInfo>>>,
    /// Rows of the open thread by message id, with the message they show.
    pub msg_rows: Rc<RefCell<HashMap<String, (gtk::ListBoxRow, MessageInfo)>>>,
    /// Message id -> "已收回訊息" notice, for messages unsent this session, so
    /// a cached copy that still has the message shows the notice instead.
    pub unsent_notes: Rc<RefCell<HashMap<String, String>>>,
    /// Oldest message shown in the open thread (id, created time): the
    /// anchor for loading older history.
    pub oldest_loaded: Rc<RefCell<Option<(String, i64)>>>,
    /// An older-history page is on its way.
    pub older_loading: Rc<RefCell<bool>>,
    /// The server has no history older than `oldest_loaded`.
    pub older_exhausted: Rc<RefCell<bool>>,
    pub restarting: Rc<RefCell<bool>>,
    pub recovery_attempts: Rc<RefCell<u8>>,
    pub repo_root: PathBuf,
    pub data_dir: PathBuf,
    pub config: Rc<RefCell<AppConfig>>,
    pub settings_btn: gtk::Button,
    pub friends_btn: gtk::Button,
    pub friends_ui: Rc<RefCell<Option<friends::FriendsUi>>>,
    pub side_title: gtk::Label,
    pub search_entry: gtk::SearchEntry,
    pub compact_search_btn: gtk::Button,
    pub compact_search_entry: gtk::SearchEntry,
    pub sidebar: gtk::Box,
    pub sidebar_paned: gtk::Paned,
    pub side_header: gtk::Box,
    pub sidebar_compact: Rc<RefCell<bool>>,
    pub composer_narrow: Rc<RefCell<bool>>,
    pub mic_btn: gtk::Button,
    pub attach_btn: gtk::Button,
    pub sticker_btn: gtk::Button,
    pub sticker_popover: gtk::Popover,
    pub call_btn: gtk::Button,
    pub mute_btn: gtk::Button,
    pub composer_stack: gtk::Stack,
    pub record_cancel_btn: gtk::Button,
    pub record_send_btn: gtk::Button,
    pub record_timer: gtk::Label,
    pub record_wave: gtk::DrawingArea,
    pub upload_revealer: gtk::Revealer,
    pub upload_bar: gtk::ProgressBar,
    pub upload_label: gtk::Label,
    pub recording: Rc<RefCell<Option<std::process::Child>>>,
    pub recording_started: Rc<RefCell<Option<std::time::Instant>>>,
    pub recording_levels: Rc<RefCell<Vec<f32>>>,
    pub recording_tick: Rc<RefCell<Option<glib::SourceId>>>,
    pub voice_playback: Rc<RefCell<Option<VoicePlayback>>>,
    pub session_ready: Rc<RefCell<bool>>,
    pub active_call_peer: Rc<RefCell<Option<String>>>,
    pub incoming_call_from: Rc<RefCell<Option<String>>>,
    pub call_ui: Rc<RefCell<Option<call_window::CallUi>>>,
    pub call_mic_muted: Rc<RefCell<bool>>,
    pub call_deafened: Rc<RefCell<bool>>,
    pub tray: Rc<RefCell<Option<crate::tray::TrayController>>>,
    pub tray_tx: async_channel::Sender<crate::tray::TrayAction>,
    pub discord: crate::discord_rpc::DiscordRpc,
    pub discord_session_start: Rc<RefCell<Option<i64>>>,
    pub self_mid: Rc<RefCell<Option<String>>>,
    pub self_display_name: Rc<RefCell<String>>,
    pub self_avatar_path: Rc<RefCell<Option<String>>>,
    pub self_picture_url: Rc<RefCell<Option<String>>>,
    pub msg_list_fp: Rc<RefCell<Option<MessageListFingerprint>>>,
    pub notif_pending: Rc<RefCell<HashMap<String, PendingNotif>>>,
    pub media_ready_paths: Rc<RefCell<HashMap<String, String>>>,
    /// URL -> preview cards waiting for (or showing) that link's preview.
    pub link_cards: Rc<RefCell<HashMap<String, Vec<glib::WeakRef<gtk::Box>>>>>,
    /// URL -> preview already received this session.
    pub link_previews: Rc<RefCell<HashMap<String, crate::protocol::LinkPreviewInfo>>>,
}

#[derive(Debug, Clone)]
pub(super) struct PendingNotif {
    pub chat_mid: String,
    pub title: String,
    pub body: String,
    pub avatar_path: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) enum Pending {
    Payload(async_channel::Sender<Result<serde_json::Value, String>>),
    Login,
    ListChats,
    ListFriends,
    FetchMessages {
        chat_mid: String,
    },
    Send {
        chat_mid: String,
        placeholder_id: String,
    },
    ListStickers,
    Unsend,
    UserProfile {
        mid: String,
    },
    NotificationReply {
        chat_mid: String,
    },
    React,
    MentionMembers {
        chat_mid: String,
    },
    FetchOlder {
        chat_mid: String,
    },
    DownloadMedia {
        message_id: String,
        action: String,
        content_type: String,
        suggest_name: String,
    },
}
