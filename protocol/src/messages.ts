export function isVisualType(contentType: string): boolean {
  return contentType === "IMAGE" || contentType === "VIDEO" ||
    contentType === "STICKER";
}

export function isMediaType(contentType: string): boolean {
  return isVisualType(contentType) || contentType === "AUDIO" ||
    contentType === "FILE";
}

export function formatCallHistory(
  text: string,
  language: string,
  metadataDuration?: string,
): string {
  const history = /^Call History\s*:\s*(\d+) millisecs,\s*Result:\s*-?\d+$/i
    .exec(text.trim());
  // Preserve any readable description LINE already provided.
  if (!history && text.trim() && !/^\[?CALL\]?$/i.test(text.trim())) {
    return text;
  }

  const lang = language.toLowerCase();
  const zh = ["zh_tw", "zh-tw", "zh"].includes(lang);
  const th = lang === "th" || lang === "thai";
  const millis = Number(history?.[1] ?? metadataDuration);
  // The duration is useful even when LINE's result code is unfamiliar.
  if (!Number.isSafeInteger(millis) || millis <= 0) {
    return zh ? "通話紀錄" : th ? "ประวัติการโทร" : "Call history";
  }
  const seconds = Math.floor(millis / 1000);
  const minutes = Math.floor(seconds / 60);
  const hours = Math.floor(minutes / 60);
  const tail = String(seconds % 60).padStart(2, "0");
  const duration = hours
    ? `${hours}:${String(minutes % 60).padStart(2, "0")}:${tail}`
    : `${minutes}:${tail}`;
  return zh
    ? `通話時間 ${duration}`
    : th
    ? `ระยะเวลาการโทร ${duration}`
    : `Call duration ${duration}`;
}

/** LINE sometimes omits contentMetadata; linejs otherwise crashes. */
export function normalizeRaw(
  raw: Record<string, unknown> | null | undefined,
): Record<string, unknown> {
  const normalized = { ...(raw ?? {}) };
  if (
    normalized.contentMetadata == null ||
    typeof normalized.contentMetadata !== "object"
  ) {
    normalized.contentMetadata = {};
  }
  return normalized;
}

/** Convert the thrift representations used by LINE into an integer value. */
export function coerceI64(value: unknown): bigint | number {
  if (typeof value === "bigint") return value;
  if (typeof value === "number" && Number.isFinite(value)) return value;
  if (typeof value === "string" && /^-?\d+$/.test(value)) {
    const number = Number(value);
    return Number.isSafeInteger(number) ? number : BigInt(value);
  }
  if (
    typeof value === "object" && value !== null &&
    typeof (value as { toString?: () => string }).toString === "function"
  ) {
    const string = String(value);
    if (/^-?\d+$/.test(string)) return BigInt(string);
  }
  throw new TypeError(
    `cannot coerce thrift i64 from ${typeof value}: ${value}`,
  );
}

/** Type 16 is shared by album and notebook events. Only AB/BA is the
 * album-created notification observed on the phone. Leave other events intact
 * when LINE already supplied a description. */
export function postNotification(
  meta: Record<string, string>,
  text: string,
  mine: boolean,
  sender: string,
  language: string,
) {
  const lang = language.toLowerCase();
  const zh = ["zh_tw", "zh-tw", "zh"].includes(lang);
  const th = lang === "th" || lang === "thai";
  const album = meta.serviceType === "AB";
  const name = String(meta.albumName ?? "").replace(/[\r\n\t]+/g, " ").trim();
  if (album && meta.locKey === "BA") {
    const who = mine
      ? (zh ? "你" : th ? "คุณ" : "You")
      : sender || (zh ? "對方" : th ? "อีกฝ่าย" : "They");
    const body = zh
      ? who + "建立了相簿" + (name ? "「" + name + "」" : "")
      : th
      ? who + " สร้างอัลบั้ม" + (name ? " “" + name + "”" : "")
      : who + " created " + (name ? "the album “" + name + "”" : "an album");
    return { contentType: "ALBUM_CREATED", text: body };
  }
  const fallback = album
    ? (zh ? "相簿更新" : th ? "อัปเดตอัลบั้ม" : "Album update")
    : (zh
      ? "相簿或記事本通知"
      : th
      ? "การแจ้งเตือนอัลบั้มหรือโน้ต"
      : "Album or note notification");
  const readable = [text, meta.ALT_TEXT].find((value) =>
    value?.trim() && !/^\[?POSTNOTIFICATION\]?$/i.test(value.trim())
  );
  return { contentType: "POSTNOTIFICATION", text: readable || fallback };
}
