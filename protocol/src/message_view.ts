import { isMediaType } from "./messages.ts";
import { join } from "@std/path";
import type { FlexCard } from "./flex.ts";

type Json = Record<string, unknown>;

export type MessageViewRuntime = {
  normType: (value: unknown) => string;
  existingFullImage: (id: string) => Promise<string | null>;
  existingImage: (path: string) => Promise<string | null>;
  existingFlexImage: (url: string) => Promise<string | null>;
  mediaDest: (id: string, ext?: string) => string;
  thumbDest: (id: string) => string;
  isValidAudioFile: (path: string | null) => Promise<boolean>;
  uiMediaPath: (id: string, path: string) => Promise<string | null>;
  stickerDir: string;
};

export function createMessageView(runtime: MessageViewRuntime) {
  const {
    normType,
    existingFullImage,
    existingImage,
    existingFlexImage,
    mediaDest,
    thumbDest,
    isValidAudioFile,
    uiMediaPath,
    stickerDir,
  } = runtime;

  function previewBody(msg: Json): string {
    const ct = normType(msg.contentType);
    const text = String(msg.text ?? "").trim();
    const L = previewLang();
    if (ct === "IMAGE") return L.photo;
    if (ct === "VIDEO") return L.video;
    if (ct === "STICKER") return L.sticker;
    if (ct === "AUDIO") return L.voice;
    if (ct === "FILE") return L.file;
    if (ct === "LOCATION") return L.location;
    if (ct === "FLEX") return text || L.flex;
    if (!text) return ct !== "NONE" ? ct.toLowerCase() : L.message;
    return text.length > 64 ? `${text.slice(0, 63)}…` : text;
  }

  function previewLang() {
    const code = (Deno.env.get("LINE_GTK_LANG") || "en").toLowerCase();
    if (code === "zh_tw" || code === "zh-tw" || code === "zh") {
      return {
        you: "你",
        they: "對方",
        photo: "照片",
        video: "影片",
        sticker: "貼圖",
        voice: "語音訊息",
        file: "檔案",
        flex: "Flex 訊息",
        message: "訊息",
        tap: "點一下開啟",
        empty: "沒有可顯示的訊息",
        location: "位置資訊",
        unsentYou: "你已收回訊息",
        unsentBy: (name: string) => `${name}已收回訊息`,
      };
    }
    const th = code === "th" || code === "thai";
    return th
      ? {
        you: "คุณ",
        they: "เขา",
        photo: "รูปภาพ",
        video: "วิดีโอ",
        sticker: "สติกเกอร์",
        voice: "ข้อความเสียง",
        file: "ไฟล์",
        flex: "ข้อความ Flex",
        message: "ข้อความ",
        tap: "แตะเพื่อเปิด",
        empty: "ไม่มีข้อความที่แสดงได้",
        location: "ตำแหน่ง",
        unsentYou: "คุณยกเลิกข้อความแล้ว",
        unsentBy: (name: string) => `${name} ยกเลิกข้อความแล้ว`,
      }
      : {
        you: "You",
        they: "They",
        photo: "Photo",
        video: "Video",
        sticker: "Sticker",
        voice: "Voice message",
        file: "File",
        flex: "Flex message",
        message: "Message",
        tap: "Tap to open",
        empty: "No messages to show",
        location: "Location",
        unsentYou: "You unsent a message",
        unsentBy: (name: string) => `${name} unsent a message`,
      };
  }

  function previewLine(msg: Json): string {
    const L = previewLang();
    const who = msg.mine ? L.you : L.they;
    // Same wording as the LINE apps; no "You: " prefix to strip.
    if (msg.unsent) {
      return msg.mine
        ? L.unsentYou
        : L.unsentBy(String(msg.senderName ?? "") || L.they);
    }
    return `${who}: ${previewBody(msg)}`;
  }

  /** Serve disk-cached stickers/thumbs immediately; only hydrate misses. */
  async function forUiMessages(messages: Json[]): Promise<Json[]> {
    return await Promise.all(messages.map(async (m) => {
      const ct = normType(m.contentType);
      const id = String(m.id ?? "");
      let imagePath: string | null = (m.imagePath as string) || null;
      let audioPath: string | null = (m.audioPath as string) || null;
      let needsMedia = isMediaType(ct) && !imagePath && !audioPath;

      if (ct === "STICKER") {
        const stkId = String(m.stickerId || "");
        if (stkId) {
          const anim = await existingImage(
            join(stickerDir, `${stkId}.anim.png`),
          );
          const st = await existingImage(join(stickerDir, `${stkId}.png`));
          if (anim) {
            imagePath = anim;
            needsMedia = false;
          } else if (st) {
            // Show static now; hydrate may upgrade to APNG.
            imagePath = st;
            needsMedia = true;
          }
        }
      } else if (ct === "IMAGE" || ct === "VIDEO") {
        const cached = await existingImage(thumbDest(id)) ||
          await existingFullImage(id) ||
          await existingImage(mediaDest(id)) ||
          await existingImage(mediaDest(id, "png"));
        if (cached) {
          imagePath = (await uiMediaPath(id, cached)) || cached;
          needsMedia = false;
        }
      } else if (ct === "AUDIO") {
        audioPath = null;
        for (const ext of ["m4a", "mp3", "aac", "ogg"]) {
          const p = mediaDest(id, ext);
          if (await isValidAudioFile(p)) {
            audioPath = p;
            break;
          }
        }
        if (audioPath) needsMedia = false;
        else needsMedia = true;
      } else if (ct === "FILE") {
        // Filename-only bubble; download is on demand / background, not a preview.
        needsMedia = false;
      }

      const flex = m.flex as FlexCard | null | undefined;
      if (flex) {
        const initialPage = flex.pages?.[0] ?? flex;
        const paths = await Promise.all(
          (initialPage.images ?? []).slice(0, 4).map(async ({ url }) =>
            [url, await existingFlexImage(url)] as const
          ),
        );
        return {
          ...m,
          imagePath,
          audioPath,
          needsMedia,
          flexImagePaths: Object.fromEntries(paths.filter(([, path]) => path)),
        };
      }
      return { ...m, imagePath, audioPath, needsMedia };
    }));
  }

  return {
    previewBody,
    previewLang,
    previewLine,
    forUiMessages,
  };
}
