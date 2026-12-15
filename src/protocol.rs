use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize)]
pub struct Request {
    pub id: u64,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Response {
    pub id: Option<u64>,
    pub ok: Option<bool>,
    pub result: Option<Value>,
    pub error: Option<String>,
    pub event: Option<String>,
    #[serde(flatten)]
    pub extra: Value,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Profile {
    pub mid: String,
    #[serde(rename = "displayName")]
    pub display_name: String,
    #[serde(rename = "statusMessage", default)]
    pub status_message: String,
    #[serde(rename = "picturePath", default)]
    pub picture_path: Option<String>,
    #[serde(rename = "avatarPath", default)]
    pub avatar_path: Option<String>,
    #[serde(rename = "pictureUrl", default)]
    pub picture_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChatInfo {
    pub mid: String,
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(rename = "avatarPath", default)]
    pub avatar_path: Option<String>,
    #[serde(rename = "lastActivity", default)]
    pub last_activity: i64,
    #[serde(default)]
    pub unread: i64,
    #[serde(default)]
    pub preview: String,
    #[serde(rename = "muted", default)]
    pub muted: bool,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq, Hash)]
pub struct FlexAction {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub data: Option<String>,
    #[serde(default)]
    pub uri: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Hash)]
pub struct FlexRegion {
    /// Left, top, width and height, in hundredths of a percent.
    pub rect: [u16; 4],
    pub action: FlexAction,
}

#[derive(Debug, Clone, Deserialize, Hash)]
pub struct FlexImage {
    pub url: String,
    pub ratio: Option<[u16; 2]>,
    pub regions: Vec<FlexRegion>,
}

#[derive(Debug, Clone, Deserialize, Hash)]
pub struct FlexInfo {
    #[serde(rename = "altText", default)]
    pub alt_text: String,
    #[serde(default)]
    pub texts: Vec<String>,
    #[serde(default)]
    pub actions: Vec<FlexAction>,
    #[serde(default)]
    pub images: Vec<FlexImage>,
    #[serde(default)]
    pub pages: Vec<FlexInfo>,
}

/// One piece of a text message: plain text or a LINE emoji (sticon) image.
#[derive(Debug, Clone, Deserialize)]
pub struct TextSegment {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub alt: String,
    #[serde(default)]
    pub path: Option<String>,
}

/// Open Graph / oEmbed preview for a URL in a message.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LinkPreviewInfo {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(rename = "siteName", default)]
    pub site_name: String,
    #[serde(rename = "imagePath", default)]
    pub image_path: Option<String>,
    #[serde(default)]
    pub video: bool,
    #[serde(default)]
    pub failed: bool,
}

/// A shared location.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LocationInfo {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub latitude: f64,
    #[serde(default)]
    pub longitude: f64,
}

/// One person's reaction to a message (LINE's six standard ones).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Reaction {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub from: String,
}

/// A mention in a text message, in characters (not UTF-16 units).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Mention {
    #[serde(default)]
    pub start: usize,
    #[serde(default)]
    pub end: usize,
    #[serde(default)]
    pub mid: String,
    #[serde(default)]
    pub all: bool,
}

/// The message a reply quotes. `text` is None when this client never had the
/// original, so only its id is known.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ReplyInfo {
    #[serde(rename = "messageId", default)]
    pub message_id: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub mine: bool,
    #[serde(rename = "contentType", default)]
    pub content_type: String,
    #[serde(rename = "senderName", default)]
    pub sender_name: String,
    #[serde(default)]
    pub unsent: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MessageInfo {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
    #[serde(default)]
    pub mine: bool,
    #[serde(rename = "createdTime", default)]
    pub created_time: i64,
    #[serde(rename = "contentType", default)]
    pub content_type: String,
    #[serde(rename = "imagePath", default)]
    pub image_path: Option<String>,
    #[serde(rename = "audioPath", default)]
    pub audio_path: Option<String>,
    #[serde(rename = "fileName", default)]
    pub file_name: Option<String>,
    #[serde(rename = "filePath", default)]
    pub file_path: Option<String>,
    #[serde(rename = "durationMs", default)]
    pub duration_ms: Option<i64>,
    #[serde(default)]
    pub flex: Option<FlexInfo>,
    #[serde(rename = "flexImagePaths", default)]
    pub flex_image_paths: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub segments: Option<Vec<TextSegment>>,
    /// Group chats: display name of the member who sent this message.
    #[serde(rename = "senderName", default)]
    pub sender_name: Option<String>,
    #[serde(rename = "senderAvatarPath", default)]
    pub sender_avatar_path: Option<String>,
    /// Letter Sealing message this device could not decrypt.
    #[serde(default)]
    pub undecryptable: bool,
    /// Unsent by its sender; the server keeps it without content.
    #[serde(default)]
    pub unsent: bool,
    /// Unsent without a notice: hidden entirely, like the LINE apps do.
    #[serde(rename = "silentlyUnsent", default)]
    pub silently_unsent: bool,
    /// A LINE reply: the quoted message.
    #[serde(rename = "replyTo", default)]
    pub reply_to: Option<ReplyInfo>,
    #[serde(default)]
    pub mentions: Vec<Mention>,
    #[serde(default)]
    pub reactions: Vec<Reaction>,
    #[serde(default)]
    pub location: Option<LocationInfo>,
}

#[derive(Debug, Clone)]
pub enum ProtocolEvent {
    Ready {
        has_auth: bool,
    },
    Session {
        mid: String,
        display_name: String,
        status_message: String,
        picture_path: Option<String>,
        avatar_path: Option<String>,
        picture_url: Option<String>,
    },
    SessionFailed {
        error: String,
    },
    Qr {
        url: String,
    },
    Pin {
        pin: String,
    },
    Listening,
    /// Push re-opened after a gap: refresh chats and the open thread.
    Resynced,
    /// Push listener dropped; the sidecar retries after `retry_in_ms`.
    ListenDown {
        retry_in_ms: u64,
    },
    Message(Box<MessageInfo>),
    Chats {
        chats: Vec<ChatInfo>,
        cached: bool,
    },
    Messages {
        chat_mid: String,
        messages: Vec<MessageInfo>,
    },
    AvatarReady {
        mid: String,
        avatar_path: String,
    },
    FriendsUpdated {
        friends: Vec<ChatInfo>,
    },
    ChatUpsert {
        chat: ChatInfo,
    },
    ChatPreview {
        mid: String,
        preview: String,
        last_activity: i64,
    },
    ChatMute {
        mid: String,
        muted: bool,
    },
    MediaReady {
        chat_mid: String,
        message_id: String,
        image_path: String,
        audio_path: Option<String>,
        file_path: Option<String>,
    },
    MediaFailed {
        chat_mid: String,
        message_id: String,
    },
    Progress {
        scope: String,
        chat_mid: Option<String>,
        state: String,
        error: Option<String>,
    },
    UploadProgress {
        chat_mid: String,
        progress: f64,
        label: String,
        done: bool,
    },
    ReadReceipt {
        chat_mid: String,
        user_mid: String,
        message_id: String,
    },
    /// We read this chat on another device (the phone). `up_to_latest`:
    /// nothing newer than what was read there has arrived here.
    ChatReadElsewhere {
        chat_mid: String,
        up_to_latest: bool,
    },
    /// A message was unsent, by us (`mine`) or by its sender.
    MessageUnsent {
        chat_mid: String,
        message_id: String,
        mine: bool,
        from: String,
        /// It was the newest message of the chat (update the list preview).
        was_last: bool,
        /// Unsent without a notice: drop the row instead.
        silent: bool,
    },
    /// Someone reacted to a message (`kind` None: reaction removed).
    Reaction {
        message_id: String,
        from: String,
        kind: Option<String>,
    },
    /// A message was edited; reload the thread if it is open.
    MessageEdited {
        chat_mid: String,
    },
    /// Last read message id per member (excluding us) for one chat.
    ReadState {
        chat_mid: String,
        readers: std::collections::HashMap<String, String>,
    },
    CallIncoming {
        call_id: String,
        from: String,
        kind: String,
    },
    CallCanceled {
        call_id: String,
        from: String,
        reason: String,
    },
    CallState {
        call_id: String,
        peer: String,
        state: String,
        error: Option<String>,
    },
    Response {
        id: u64,
        ok: bool,
        result: Value,
        error: Option<String>,
    },
    LinkPreview(LinkPreviewInfo),
    Error(String),
    Exited(i32),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_event_envelope_and_extra_fields() {
        let response: Response =
            serde_json::from_str(r#"{"event":"ready","hasAuth":true,"dataDir":"/tmp/line-gtk"}"#)
                .unwrap();
        assert_eq!(response.event.as_deref(), Some("ready"));
        assert_eq!(response.extra["hasAuth"], true);
        assert_eq!(response.extra["dataDir"], "/tmp/line-gtk");
    }

    #[test]
    fn message_defaults_tolerate_protocol_evolution() {
        let message: MessageInfo = serde_json::from_str(r#"{"id":"42","text":"hello"}"#).unwrap();
        assert_eq!(message.id, "42");
        assert_eq!(message.text, "hello");
        assert_eq!(message.created_time, 0);
        assert!(!message.mine);
        assert!(message.image_path.is_none());
    }

    #[test]
    fn request_omits_absent_params() {
        let request = Request {
            id: 7,
            method: "list_chats".into(),
            params: None,
        };
        let value = serde_json::to_value(request).unwrap();
        assert_eq!(
            value,
            serde_json::json!({ "id": 7, "method": "list_chats" })
        );
    }
}
