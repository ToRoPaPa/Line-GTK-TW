> **This is a fork of [MidnightTale/Line-GTK](https://github.com/MidnightTale/Line-GTK)** with Traditional Chinese (Taiwan) support and stability fixes. All credit for the original client goes to its author.
>
> **本專案 fork 自 [MidnightTale/Line-GTK](https://github.com/MidnightTale/Line-GTK)**，加上繁體中文介面與穩定性改進。原始程式的功勞屬於原作者。

## 中文說明

非官方的 Linux 原生 LINE 用戶端，介面使用 GTK4 / Libadwaita，通訊協定透過 [linejs](https://github.com/evex-dev/linejs)。
LINE 官方 Chrome 擴充功能將於 2027-01-26 停止服務，之後 Linux 就沒有官方的使用方式了。這個 fork 的目標是讓它成為能日常使用的 Linux LINE 用戶端。

![主畫面](./assets/screenshot.png)

<sub>個人資訊已模糊處理。</sub>

### 功能

**基本功能（原專案即有）**

- QR 碼登入（以「其他裝置」身分登入，手機照常使用）
- 一對一、群組聊天，好友清單，貼圖
- 照片、影片、語音訊息、檔案的收發；貼上與拖放附件
- 內建圖片、影片、PDF、文字檢視器，下載管理
- 系統匣、主題、Discord 狀態顯示
- 介面語言：繁體中文、英文、泰文

**這個 fork 新增或改進的**

- **繁體中文（台灣）介面**
- **端對端加密（Letter Sealing）相容性修正**
  - Line-GTK 傳出的群組訊息，手機和其他電腦都能正常解密（根本原因回報為 [linejs#301](https://github.com/evex-dev/linejs/issues/301)，上游已在 linejs 3.6.13 修正，本專案已升級）。
  - 對方換過加密金鑰後的舊訊息也能解開。
  - 登入前的加密訊息無法解密時，會顯示說明，不再顯示 `(none)`。
- **聊天清單**
  - 仿官方 App 的版面：最後一則訊息、時間、未讀數、群組名稱與發言者。
  - 右鍵可以置頂或隱藏聊天室；隱藏的聊天室有新訊息時會再出現。
  - 可依好友／群組／官方帳號篩選，可以複選。
- **訊息**
  - 已讀狀態、LINE 表情貼（sticon）、網址預覽、位置資訊卡片。
  - 往上捲動會自動載入更早的訊息。
  - 送出速度更快：直接用加密送出，少一次必定被拒絕的請求。
- **訊息右鍵選單**
  - 表情回應（LINE 的 6 種基本回應）、引用回覆、複製文字。
  - 收回自己 24 小時內的訊息；別人收回的訊息會顯示「XXX已收回訊息」。
  - 圖片、影片、檔案：另存新檔、在資料夾中顯示、複製圖片。
- **群組 @提及**：輸入 @ 會跳出成員清單，也可以選「所有人」；被提及時，即使群組已關閉通知也會提醒。
- **瀏覽記事本與相簿**：從聊天室右上角的「⋮」選單查看記事全文、留言與相簿。點選照片可放大或另存，影片點選後才下載。也可以點選建立相簿的通知開啟相簿列表。目前僅供瀏覽。
- **搜尋與草稿**：Ctrl+F 搜尋目前聊天室已載入的訊息；切換聊天室時，沒送出的文字會保留。
- **輸入框**：預設一行，Shift+Enter 換行並往下擴展；打開聊天室會自動 focus 到輸入框。
- **通知**：桌面通知上有「回覆」按鈕，會開一個小視窗直接回覆，不用切換聊天室。
- **連線穩定性**
  - 睡眠喚醒或斷線恢復後自動重新同步，並改用新的網路連線，不會卡在逾時。
  - 剛送出的訊息不會被晚到的舊資料蓋掉。
  - 登入資料原子寫入，並保存 LINE 自動更新的權杖；開機時網路還沒好，會自動重試約 1 分鐘，不會直接跳回登入畫面。
- **桌面整合**：工作列顯示未讀數字，只允許開一個視窗。
- **設定**：快取頁面顯示各類快取大小，可分別清除。
- **其他**：修正 QR 登入；減少啟動時的請求量，降低被 LINE 判定異常的風險；關閉程式時一併結束背景程序；下載和圖片解碼設有大小上限。

部分功能參考並移植自其他 fork（[WindyWin](https://github.com/WindyWin/Line-GTK)、[TangerineNightmare/line-gtk-super](https://github.com/TangerineNightmare/line-gtk-super)、[yu88569](https://github.com/yu88569/Line-yux)、[Coded5](https://github.com/Coded5/Line-GTK)、[urguide](https://github.com/urguide/line-rust)），來源記載於各 commit 訊息中。

**尚未支援**：語音／視訊通話（實驗中，預設關閉）、LINE 社群（OpenChat）、新增、編輯或刪除記事與相簿、付費表情回應、多帳號切換。

### 系統需求

| 套件 | 用途 |
| --- | --- |
| Rust（stable） | 編譯主程式 |
| GTK4、Libadwaita 1.5 以上 | 介面 |
| Deno 2 | 執行通訊協定的背景程序（第一次執行時會自動下載相依套件，需要網路） |
| ffmpeg / ffprobe | 錄製語音訊息、影片縮圖 |
| poppler（選用） | PDF 預覽 |
| gst-plugins-good、gst-libav（選用） | 播放更多影片格式 |

Wayland 和 X11 都可以用，主要在 Arch 系（CachyOS）的 KDE Plasma 上測試。
中文輸入：使用 fcitx5 時請安裝 `fcitx5-gtk`，GTK4 的輸入框才能正常輸入中文。

### 安裝與執行

**Arch Linux／CachyOS／Manjaro**

```bash
sudo pacman -S --needed base-devel git rust gtk4 libadwaita deno ffmpeg
# 選用：PDF 預覽、更多影片格式
sudo pacman -S --needed poppler gst-plugins-good gst-libav

git clone https://github.com/ToRoPaPa/Line-GTK-TW.git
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

登入後手機照常使用，Line-GTK 是以「其他裝置」的身分登入。登入資料存在 `~/.local/share/line-gtk/`，請不要分享這個資料夾。

### 注意事項與常見問題

- **這是非官方用戶端**，使用可能違反 LINE 的使用條款，帳號有被限制的風險，請自行評估。程式已盡量避免多餘的請求。
- **登入前的加密訊息看不到**：端對端加密的訊息只有登入當下已存在的裝置能解開，所以登入之前的部分訊息會顯示「無法解密這則加密訊息」，這是正常的。
- **群組出現「請先用手機在群組傳一則訊息」**：這個群組還沒有加密金鑰，用手機在群組傳一則訊息後就能從 Line-GTK 傳送了。
- **LINE 社群（OpenChat）**目前不支援，請用手機。

> 非官方用戶端，與 LY Corporation 無關，使用風險請自行評估。

---

## What this fork changes

The official LINE Chrome extension shuts down on 2027-01-26, leaving Linux without an official client. This fork aims to make Line-GTK usable as a daily driver.

- **Traditional Chinese (Taiwan) UI**
- **Letter Sealing (E2EE) interop fixes**
  - Group messages sent from Line-GTK now decrypt on phones and other desktops (root cause reported as [evex-dev/linejs#301](https://github.com/evex-dev/linejs/issues/301), fixed upstream in linejs 3.6.13).
  - Messages sealed with a contact's rotated key decrypt again.
  - Messages sealed before this login show an explanation instead of `(none)`.
- **Chat list** in the style of the official app: last message, time, unread count, group names and senders; right-click to pin or hide a chat, and filter by friends / groups / official accounts (any combination).
- **Messages**: read receipts, LINE emoji (sticons), link previews, location cards, and faster sending; scrolling up loads older messages.
- **Message menu** (right-click): reactions, quoted replies, copy, unsend (within 24 hours), and Save as / Show in folder / Copy image for media. Messages unsent by others show "… unsent a message", as in the LINE apps.
- **Group @mentions**: type @ to pick a member or "All"; a mention still notifies in a muted group.
- **Notes and albums** — Open the top-right menu in a chat to read posts and comments or browse albums. Click a photo to view or save it. Videos download on demand. Click an album creation notice to open the chat’s albums. Editing is unavailable.
- **Search and drafts**: Ctrl+F searches the loaded messages of the open chat; unsent text is kept per chat.
- **Reply from notifications**: a Reply button on desktop notifications opens a small reply window.
- **Connection**: re-syncs after suspend or a network drop on fresh connections (no more request timeouts after resume), and just-sent messages are no longer lost from the open thread.
- **Desktop**: unread badge on the taskbar, single instance.
- **Composer** starts at one line and grows on Shift+Enter; opening a chat focuses it.
- **Settings** show the size of each cache, with a new link-preview cache.
- **Other**: QR login fix, fewer startup requests (less likely to look unusual to LINE), the sidecar exits with the app, the session file is written atomically and refreshed tokens are saved, boot restore retries while the network comes up, and downloads and image decoding are bounded.

Some features are ported from or based on other forks ([WindyWin](https://github.com/WindyWin/Line-GTK), [TangerineNightmare/line-gtk-super](https://github.com/TangerineNightmare/line-gtk-super), [yu88569](https://github.com/yu88569/Line-yux), [Coded5](https://github.com/Coded5/Line-GTK), [urguide](https://github.com/urguide/line-rust)); each commit message names its source.

See [Build and run](#build-and-run) below.

> Unofficial client, not affiliated with LY Corporation. Use at your own risk.

---

Unofficial native LINE client for Linux. GTK4 / Libadwaita UI with a Deno protocol sidecar ([linejs](https://github.com/evex-dev/linejs)).


![main](./assets/screenshot.png)

---

## Implementation

- [x] QR login (additional device)
- [x] Chats, messages, stickers, friends
- [x] Photos, video, voice messages, files
- [x] Paste and drag-and-drop attachments
- [x] In-app viewers (image, video, PDF, text)
- [x] Downloads, tray, Thai / English / Traditional Chinese, themes
- [x] Discord RPC
- [ ] Voice call (WIP)
- [ ] Account switcher

---

## Requirements

| Dependency | Notes |
| --- | --- |
| Rust | stable toolchain |
| GTK4 + Libadwaita | `pacman -S gtk4 libadwaita` |
| Deno | Build-time protocol compiler; source-tree runs use `deno` or `DENO` |
| ffmpeg / ffprobe | voice record, video thumbs |
| Optional | `pdftoppm`, `pdftotext` for PDF preview |

Wayland and X11 both work. Tested mainly on Arch-based desktops.

---

## Install (Arch / AUR)

> The AUR packages and the Flatpak bundle below are upstream builds and do not include this fork's changes. To use this fork, see [Build and run](#build-and-run).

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
git clone https://github.com/ToRoPaPa/Line-GTK-TW.git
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
