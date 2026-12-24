use super::avatar_loader::AvatarLoader;
use crate::i18n;
use crate::protocol::ChatInfo;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

pub struct FriendsUi {
    pub window: gtk::Window,
    pub list: gtk::ListBox,
    pub stack: gtk::Stack,
    pub empty: gtk::Label,
    pub search: gtk::SearchEntry,
    rows: Rc<RefCell<Vec<FriendRow>>>,
    avatars: Rc<AvatarLoader>,
}

/// One list row, in list order.
struct FriendRow {
    row: gtk::ListBoxRow,
    /// None = section header.
    friend: Option<ChatInfo>,
    /// Lowercase name and mid, for the search box.
    key: String,
}

pub struct FriendsDeps {
    pub on_open: Rc<dyn Fn(ChatInfo)>,
    pub on_add: Rc<dyn Fn(&gtk::Window)>,
}

const AVATAR_SIZE: i32 = 40;

const THAI_CONSONANTS: &str = "กขฃคฅฆงจฉชซฌญฎฏฐฑฒณดตถทธนบปผฝพฟภมยรลวศษสหฬอฮ";

pub fn open_friends(parent: &impl IsA<gtk::Window>, deps: FriendsDeps) -> FriendsUi {
    let window = gtk::Window::builder()
        .transient_for(parent)
        .modal(true)
        .default_width(420)
        .default_height(560)
        .title(i18n::t("friends"))
        .build();

    let header = libadwaita::HeaderBar::builder()
        .decoration_layout(super::shell::decoration_layout_without_icon())
        .title_widget(
            &gtk::Label::builder()
                .label(i18n::t("friends"))
                .css_classes(["heading"])
                .build(),
        )
        .build();

    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(0)
        .build();
    window.set_titlebar(Some(&header));

    let search = gtk::SearchEntry::builder()
        .placeholder_text(i18n::t("friends_search"))
        .hexpand(true)
        .margin_start(16)
        .margin_end(16)
        .margin_top(12)
        .margin_bottom(8)
        .css_classes(["line-search"])
        .build();

    let stack = gtk::Stack::builder().vexpand(true).hexpand(true).build();
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .build();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::Single)
        .css_classes(["line-friend-list"])
        .build();
    scroll.set_child(Some(&list));

    let loading = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Center)
        .build();
    let spin = gtk::Spinner::builder().spinning(true).build();
    spin.set_size_request(28, 28);
    loading.append(&spin);
    loading.append(
        &gtk::Label::builder()
            .label(i18n::t("loading_friends"))
            .css_classes(["dim-label"])
            .build(),
    );

    let empty = gtk::Label::builder()
        .label(i18n::t("no_friends"))
        .css_classes(["dim-label", "title-4"])
        .justify(gtk::Justification::Center)
        .build();

    stack.add_named(&loading, Some("loading"));
    stack.add_named(&scroll, Some("list"));
    stack.add_named(&empty, Some("empty"));
    stack.set_visible_child_name("loading");

    let add_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .css_classes(["line-friend-add"])
        .build();
    let add_btn = gtk::Button::builder()
        .child(
            &libadwaita::ButtonContent::builder()
                .icon_name("contact-new-symbolic")
                .label(i18n::t("add_friend"))
                .build(),
        )
        .halign(gtk::Align::Center)
        .margin_top(8)
        .margin_bottom(12)
        .css_classes(["pill", "suggested-action"])
        .build();
    add_box.append(&add_btn);
    {
        let on_add = deps.on_add.clone();
        let window2 = window.downgrade();
        add_btn.connect_clicked(move |_| {
            if let Some(window) = window2.upgrade() {
                on_add(&window);
            }
        });
    }

    root.append(&search);
    root.append(&stack);
    root.append(&add_box);
    window.set_child(Some(&root));

    // Plain GtkWindow does not close on Escape; SearchEntry/Entry also eat Esc.
    // Capture-phase handler makes Esc always dismiss this modal.
    {
        let window2 = window.clone();
        let esc = gtk::EventControllerKey::new();
        esc.set_propagation_phase(gtk::PropagationPhase::Capture);
        esc.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                window2.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(esc);
    }

    let avatars = AvatarLoader::start(AVATAR_SIZE * 2);
    let rows = Rc::new(RefCell::new(Vec::<FriendRow>::new()));

    {
        let rows2 = rows.clone();
        search.connect_search_changed(move |entry| {
            filter_friend_rows(&rows2.borrow(), &entry.text());
        });
    }

    {
        let on_open = deps.on_open.clone();
        let rows2 = rows.clone();
        let window2 = window.downgrade();
        list.connect_row_activated(move |_, row| {
            let friend = usize::try_from(row.index())
                .ok()
                .and_then(|i| rows2.borrow().get(i).and_then(|r| r.friend.clone()));
            if let Some(friend) = friend {
                on_open(friend);
                if let Some(window) = window2.upgrade() {
                    window.close();
                }
            }
        });
    }

    window.present();

    FriendsUi {
        window,
        list,
        stack,
        empty,
        search,
        rows,
        avatars,
    }
}

impl FriendsUi {
    pub fn is_empty(&self) -> bool {
        self.rows.borrow().is_empty()
    }

    /// A friend's picture was downloaded or changed.
    pub fn avatar_ready(&self, mid: &str, path: &str) {
        for friend in self
            .rows
            .borrow_mut()
            .iter_mut()
            .filter_map(|r| r.friend.as_mut())
            .filter(|f| f.mid == mid)
        {
            friend.avatar_path = Some(path.to_string());
        }
        self.avatars.reload(mid, path);
    }
}

pub fn apply_friends(ui: &FriendsUi, mut friends: Vec<ChatInfo>) {
    friends.sort_by_cached_key(|f| (friend_sort_key(&f.name), f.mid.clone()));

    if friends.is_empty() {
        clear_rows(ui);
        ui.stack.set_visible_child_name("empty");
        return;
    }
    ui.stack.set_visible_child_name("list");
    // The refresh after the cached list usually brings the same friends.
    let same = {
        let rows = ui.rows.borrow();
        let shown: Vec<_> = rows.iter().filter_map(|r| r.friend.as_ref()).collect();
        shown.len() == friends.len()
            && shown.iter().zip(&friends).all(|(a, b)| {
                a.mid == b.mid
                    && a.name == b.name
                    && a.kind == b.kind
                    && a.avatar_path == b.avatar_path
            })
    };
    if same {
        return;
    }
    clear_rows(ui);

    let mut last_bucket: Option<String> = None;
    for friend in friends {
        let bucket = letter_bucket(&friend.name);
        if last_bucket.as_deref() != Some(bucket.as_str()) {
            append_section_header(ui, &bucket);
            last_bucket = Some(bucket);
        }
        append_friend_row(ui, friend);
    }

    filter_friend_rows(&ui.rows.borrow(), &ui.search.text());
}

fn clear_rows(ui: &FriendsUi) {
    ui.avatars.detach_all();
    ui.rows.borrow_mut().clear();
    ui.list.remove_all();
}

fn append_section_header(ui: &FriendsUi, letter: &str) {
    let row = gtk::ListBoxRow::builder()
        .selectable(false)
        .activatable(false)
        .css_classes(["line-friend-section-row"])
        .build();
    let label = gtk::Label::builder()
        .label(letter)
        .xalign(0.0)
        .css_classes(["line-friend-section"])
        .build();
    row.set_child(Some(&label));
    ui.list.append(&row);
    ui.rows.borrow_mut().push(FriendRow {
        row,
        friend: None,
        key: String::new(),
    });
}

fn append_friend_row(ui: &FriendsUi, friend: ChatInfo) {
    let row = gtk::ListBoxRow::builder()
        .css_classes(["line-friend-row"])
        .build();
    let box_ = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(12)
        .margin_start(12)
        .margin_end(12)
        .margin_top(8)
        .margin_bottom(8)
        .build();

    let avatar = libadwaita::Avatar::new(AVATAR_SIZE, Some(&friend.name), true);
    ui.avatars
        .attach(&friend.mid, friend.avatar_path.as_deref(), &avatar);

    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    text.append(
        &gtk::Label::builder()
            .label(&friend.name)
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["heading"])
            .build(),
    );
    let sub = if friend.kind.eq_ignore_ascii_case("bot") {
        i18n::t("friend_bot")
    } else {
        i18n::t("friend_tap_chat")
    };
    text.append(
        &gtk::Label::builder()
            .label(&sub)
            .xalign(0.0)
            .css_classes(["dim-label", "caption"])
            .build(),
    );

    box_.append(&avatar);
    box_.append(&text);
    row.set_child(Some(&box_));
    ui.list.append(&row);
    ui.rows.borrow_mut().push(FriendRow {
        row,
        key: format!("{}\n{}", friend.name, friend.mid).to_lowercase(),
        friend: Some(friend),
    });
}

/// Show matching friends, and the section headers that still have any.
fn filter_friend_rows(rows: &[FriendRow], query: &str) {
    let query = query.trim().to_lowercase();
    let mut header: Option<&FriendRow> = None;
    for entry in rows {
        if entry.friend.is_none() {
            entry.row.set_visible(query.is_empty());
            header = Some(entry);
            continue;
        }
        let show = query.is_empty() || entry.key.contains(&query);
        entry.row.set_visible(show);
        if show && let Some(header) = header.take() {
            header.row.set_visible(true);
        }
    }
}

/// Sort: Thai ก–ฮ, then A–Z, then digits/#, then other.
fn friend_sort_key(name: &str) -> (u8, u32, String) {
    let bucket = letter_bucket(name);
    let (group, ord) = bucket_ord(&bucket);
    (group, ord, name.to_lowercase())
}

fn bucket_ord(bucket: &str) -> (u8, u32) {
    if bucket.len() == 1 {
        let ch = bucket.chars().next().unwrap();
        if let Some(pos) = THAI_CONSONANTS.chars().position(|c| c == ch) {
            return (0, pos as u32);
        }
        if ch.is_ascii_uppercase() {
            return (1, (ch as u32) - ('A' as u32));
        }
    }
    if bucket == "#" {
        return (2, 0);
    }
    (3, 0)
}

fn letter_bucket(name: &str) -> String {
    let Some(ch) = first_index_char(name) else {
        return "#".into();
    };
    if THAI_CONSONANTS.contains(ch) {
        return ch.to_string();
    }
    // Thai leading vowels → following consonant when possible.
    if "เแโใไ".contains(ch) {
        if let Some(cons) = following_thai_consonant(name) {
            return cons.to_string();
        }
        return ch.to_string();
    }
    // Other Thai letters (vowels / tones used as first glyph) → #
    if is_thai(ch) {
        return "#".into();
    }
    if ch.is_ascii_alphabetic() {
        return ch.to_ascii_uppercase().to_string();
    }
    if ch.is_ascii_digit() {
        return "#".into();
    }
    "#".into()
}

fn first_index_char(name: &str) -> Option<char> {
    for ch in name.chars() {
        if ch.is_whitespace() {
            continue;
        }
        // Skip common emoji / symbol ranges used as name prefixes.
        if is_decorative(ch) {
            continue;
        }
        return Some(ch);
    }
    name.chars().find(|c| !c.is_whitespace())
}

fn following_thai_consonant(name: &str) -> Option<char> {
    let mut seen_lead = false;
    for ch in name.chars() {
        if ch.is_whitespace() || is_decorative(ch) {
            continue;
        }
        if !seen_lead {
            if "เแโใไ".contains(ch) {
                seen_lead = true;
                continue;
            }
            return None;
        }
        if THAI_CONSONANTS.contains(ch) {
            return Some(ch);
        }
        if is_thai(ch) {
            continue;
        }
        break;
    }
    None
}

fn is_thai(ch: char) -> bool {
    ('\u{0E00}'..='\u{0E7F}').contains(&ch)
}

fn is_decorative(ch: char) -> bool {
    matches!(
        ch,
        '\u{2600}'..='\u{27BF}'
            | '\u{1F300}'..='\u{1FAFF}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{200D}'
            | '\u{20E3}'
            | '•' | '·' | '|' | '~' | '-' | '_' | '.'
    ) || ch.is_ascii_punctuation()
}

pub fn set_friends_loading(ui: &FriendsUi) {
    ui.stack.set_visible_child_name("loading");
}
