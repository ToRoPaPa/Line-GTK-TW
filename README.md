> **This is a fork of [MidnightTale/Line-GTK](https://github.com/MidnightTale/Line-GTK)** with Traditional Chinese (Taiwan) support and stability fixes. All credit for the original client goes to its author.
>
> **本專案 fork 自 [MidnightTale/Line-GTK](https://github.com/MidnightTale/Line-GTK)**，加上繁體中文介面與穩定性改進。原始程式的功勞屬於原作者。

## 中文說明

Line-GTK-TW 是非官方的 Linux 原生 LINE 用戶端。介面使用 GTK 4 與 Libadwaita，背景通訊使用 Deno 和 linejs 3.6.14。

[English feature guide](#english)

![主畫面](./assets/screenshot.png)

<sub>個人資訊已模糊處理。</sub>

### 目前支援

| 功能 | 可使用的操作 |
| --- | --- |
| 登入與好友 | 用手機 LINE 掃描 QR 碼，將 Line-GTK 加為追加裝置。可瀏覽好友清單，也能用 LINE ID 或電話號碼搜尋，確認對方後再加入好友。 |
| 一對一與群組聊天 | 收發文字、貼圖、照片、影片、語音訊息和檔案。可貼上或拖放附件、錄製語音訊息。 |
| 訊息操作 | 查看已讀、LINE 表情貼、網址預覽和位置卡片。可引用回覆、複製文字、使用 6 種基本表情回應，或在 24 小時內收回自己的訊息。群組支援 @成員與 @所有人。 |
| 聊天清單 | 顯示最後訊息、時間和未讀數。可置頂、隱藏、靜音，並依好友、群組、官方帳號篩選。隱藏的聊天室收到新訊息時會重新出現。 |
| 歷史訊息與草稿 | 往上捲動會載入更早的訊息。Ctrl+F 可搜尋目前聊天室已載入的訊息。切換聊天室時會保留各聊天室尚未送出的文字。 |
| 媒體與下載 | 內建圖片、影片、PDF 和文字檔檢視器。可另存附件、複製圖片、將媒體分享至另一個聊天室。影片播放依賴系統的解碼器，也可用外部播放器開啟。 |
| 記事本與相簿瀏覽 | 從聊天室右上角「⋮」選單閱讀記事、查看留言和瀏覽相簿。可放大及另存照片、點選後載入相簿影片。點選建立相簿的通知也可開啟相簿列表。 |
| 通話紀錄 | 在聊天室顯示通話時長，例如「通話時間 0:56」。零秒或缺少時長的項目顯示「通話紀錄」。 |
| 桌面整合 | 支援桌面通知、通知快速回覆、系統匣、工作列未讀徽章、主題和可選用的 Discord 狀態顯示。繁體中文、英文、泰文介面。 |

Line-GTK 支援 Letter Sealing 訊息與附件。斷線或睡眠喚醒後會重新連線及同步，設定頁可檢視和清除各類快取。加密歷史訊息仍受限於這台裝置持有的金鑰。 [群組加密相容性修正](https://github.com/evex-dev/linejs/issues/301)

### 實驗功能

**一對一語音通話**可從「設定 → 實驗功能」開啟，支援撥打、接聽和掛斷。預設關閉，變更設定會重新啟動程式並要求掃 QR 碼重新登入。通話穩定性仍在測試中。聊天室的通話紀錄在關閉此功能時也會顯示。

### 尚未支援

- **群組語音和視訊通話**，以及一對一視訊通話。
- **LINE 社群（OpenChat）**。
- **記事本編輯與互動**，包含發表、編輯、刪除記事，以及新增留言或按讚。
- **相簿管理**，包含建立、重新命名、刪除相簿，以及上傳、移除照片或影片。
- **付費表情回應、多帳號切換與跨聊天室的完整歷史訊息搜尋**。

部分功能參考或移植自其他 fork，來源記載於各提交訊息中。 [WindyWin](https://github.com/WindyWin/Line-GTK) · [TangerineNightmare](https://github.com/TangerineNightmare/line-gtk-super) · [yu88569](https://github.com/yu88569/Line-yux) · [Coded5](https://github.com/Coded5/Line-GTK) · [urguide](https://github.com/urguide/line-rust)

### 系統需求

| 套件 | 用途 |
| --- | --- |
| Rust（stable） | 編譯主程式 |
| GTK 4.14 以上、Libadwaita 1.5 以上 | 介面 |
| Deno 2 | 執行通訊協定的背景程序（第一次執行時會自動下載相依套件，需要網路） |
| ffmpeg / ffprobe | 錄製語音訊息、影片縮圖 |
| poppler（選用） | PDF 預覽 |
| gst-plugins-good、gst-libav（選用） | 播放更多影片格式 |

Wayland 和 X11 都可以用，主要在 Arch 系（CachyOS）的 KDE Plasma 上測試。
中文輸入：使用 fcitx5 時請安裝 `fcitx5-gtk`，GTK4 的輸入框才能正常輸入中文。

### 安裝與執行

到 [GitHub Releases](https://github.com/ToRoPaPa/Line-GTK-TW/releases) 下載 x86_64 套件。Ubuntu 24.04 或相容的 Debian 系統可使用 `sudo apt install ./套件.deb`，Fedora 系統可使用 `sudo dnf install ./套件.rpm`。AppImage 設為可執行後即可開啟，需先安裝 GTK 4.14 以上、Libadwaita 1.5 以上及 ffmpeg。三種套件都已內建通訊程序。

**Arch Linux／CachyOS／Manjaro**

```bash
sudo pacman -S --needed base-devel git rust gtk4 libadwaita deno ffmpeg
# 選用：PDF 預覽、更多影片格式
sudo pacman -S --needed poppler gst-plugins-good gst-libav

git clone --branch zh-tw-improvements https://github.com/ToRoPaPa/Line-GTK-TW.git
cd Line-GTK-TW
cargo build --release
./target/release/line-gtk
```

**Ubuntu 24.04／Debian 系（未實測）**

```bash
sudo apt install build-essential git libgtk-4-dev libadwaita-1-dev ffmpeg
curl https://sh.rustup.rs -sSf | sh   # 安裝 Rust
curl -fsSL https://deno.land/install.sh | sh   # 安裝 Deno
```

之後同上，clone 並 `cargo build --release`。

> AUR 上的 `line-gtk`／`line-gtk-git` 和 Flatpak 都是原專案的版本，不含這個 fork 的修改。如果兩者都有裝，程式可能會讀到系統安裝的版本，請用下面的 `LINE_GTK_ROOT` 指定這個資料夾。

**加到應用程式選單**

把下面的內容存成 `~/.local/share/applications/dev.linegtk.LineGtk.desktop`，並把 `/path/to/Line-GTK-TW` 換成你實際 clone 的位置：

```ini
[Desktop Entry]
Name=LINE GTK
Comment[zh_TW]=非官方原生 LINE 用戶端
Exec=env LINE_GTK_ROOT=/path/to/Line-GTK-TW /path/to/Line-GTK-TW/target/release/line-gtk
Icon=line-gtk
Terminal=false
Type=Application
Categories=Network;InstantMessaging;
StartupWMClass=dev.linegtk.LineGtk
```

選單圖示可以用專案內附的：

```bash
cp -r assets/icons/hicolor ~/.local/share/icons/
```

**更新**

```bash
cd Line-GTK-TW
git pull
cargo build --release
```

更新後重新開啟程式即可，登入狀態和設定都會保留。

### 第一次登入

1. 開啟程式後畫面會顯示 QR 碼。
2. 用手機 LINE 的 QR 碼掃描器掃描，並在手機上確認登入。
3. 如果電腦畫面出現驗證碼，請在手機上輸入。

Line-GTK 以追加裝置身分登入，手機仍可照常使用。登入資料存在 `~/.local/share/line-gtk/`，請不要分享這個資料夾。

### 注意事項與常見問題

- **這是非官方用戶端**，使用可能違反 LINE 的使用條款，帳號有被限制的風險，請自行評估。程式已盡量避免多餘的請求。
- **部分加密歷史訊息無法顯示**。這台裝置若缺少該則訊息的金鑰，聊天室會顯示「無法解密這則加密訊息」。
- **群組提示「請先用手機在群組傳一則訊息」**。這表示目前沒有可用的群組加密金鑰。用手機在該群組傳送一則訊息後，再從 Line-GTK 重試。

> 非官方用戶端，與 LY Corporation 無關，使用風險請自行評估。

---

## English

Line-GTK-TW is an unofficial native LINE client for Linux. It uses GTK 4 and Libadwaita for the interface and Deno with linejs 3.6.14 for the protocol. See [Build and run](#build-and-run) for this fork.

### Supported features

| Feature | What you can do |
| --- | --- |
| Login and friends | Scan a QR code with LINE on your phone to sign in as an additional device. Browse your friends and add people by LINE ID. |
| Direct and group chats | Send and receive text, stickers, photos, videos, voice messages, and files. Record voice messages and paste or drag in attachments. |
| Message actions | View read receipts, LINE emoji, link previews, and location cards. Quote, copy, use the six basic reactions, and unsend your own messages within 24 hours. Mention members or everyone in a group. |
| Chat list | See the latest message, timestamp, and unread count. Pin, hide, or mute chats, and filter by friends, groups, or official accounts. New messages bring hidden chats back. |
| History and drafts | Scroll up to load older history. Ctrl+F searches loaded messages in the current chat. Drafts are kept per chat while switching conversations. |
| Media and downloads | View images, video, PDF, and text files. Save attachments, copy images, and share media to another chat. Video playback depends on installed codecs and can fall back to an external player. |
| Notes and albums | Open the chat's top-right menu to read notes and comments, browse albums, and view or save photos. Album videos load on demand. Click an album creation notice to open the chat's albums. |
| Call history | Read call duration in the chat, such as “Call duration 0:56”. Entries with zero or missing duration display “Call history”. |
| Desktop integration | Desktop notifications with quick replies, system tray, taskbar unread badge, themes, and optional Discord Rich Presence. Available in Traditional Chinese, English, and Thai. |

The client reconnects and syncs after a network interruption or suspend. Settings show cache sizes by category and let you clear them. Letter Sealing works for messages and attachments. Older encrypted messages still require the corresponding keys on this device. [Group encryption fix](https://github.com/evex-dev/linejs/issues/301)

### Experimental

**One-to-one voice calls** can be enabled in Settings → Experimental. Placing, answering, and ending calls are available in this mode. It is off by default. Changing the setting restarts the app and requires a fresh QR login. Call reliability is still being tested. Call history remains visible with this setting off.

### Unsupported

- Group voice calls, group video calls, and one-to-one video calls.
- LINE OpenChat.
- Creating, editing, or deleting notes, posting comments, and liking notes.
- Creating, renaming, or deleting albums and adding or removing album media.
- Paid reactions, account switching, and full-history search across chats.

## Requirements

| Dependency | Notes |
| --- | --- |
| Rust | stable toolchain |
| GTK 4.14+ and Libadwaita 1.5+ | `pacman -S gtk4 libadwaita` |
| Deno | Build-time protocol compiler; source-tree runs use `deno` or `DENO` |
| ffmpeg / ffprobe | voice record, video thumbs |
| Optional | `pdftoppm`, `pdftotext` for PDF preview |

Wayland and X11 both work. Tested mainly on Arch-based desktops.

---

## Install (Arch / AUR)

This fork publishes x86_64 Debian, RPM, and AppImage downloads on [GitHub Releases](https://github.com/ToRoPaPa/Line-GTK-TW/releases). See the [packaging guide](./packaging/README.md) for prerequisites and release steps.

> The AUR packages and the Flatpak bundle below are upstream builds. Arch users can also [build this fork from source](#build-and-run).

```bash
# Development snapshot
yay -S line-gtk-git

# Tagged release
yay -S line-gtk
```

## Install (Flatpak bundle)
```bash
flatpak install --user ./line-gtk-0.1.2-x86_64.flatpak
flatpak run dev.linegtk.LineGtk
```

## Build and run

```bash
git clone --branch zh-tw-improvements https://github.com/ToRoPaPa/Line-GTK-TW.git
cd Line-GTK-TW
cargo build --release
./target/release/line-gtk
```

## Development checks

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --all-features
deno task --config protocol/deno.json check
```

---

## Warning

This is an unofficial client. Using it may violate LINE Terms of Service. Prefer a secondary account or device session. Expect breakage when LINE changes login or crypto.

---

## Acknowledgments

The original Line-GTK client is by [MidnightTale](https://github.com/MidnightTale/Line-GTK); this repository is a fork of it.

Protocol and E2EE talk to LINE through [linejs](https://github.com/evex-dev/linejs) by [evex-dev](https://github.com/evex-dev). This app is a GTK frontend around that library; it is not affiliated with LINE Corporation or evex-dev.

---

## License

[GPL-3.0-or-later](LICENSE)
