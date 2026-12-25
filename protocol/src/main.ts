/**
 * LINE protocol sidecar for line-gtk.
 * NDJSON over stdin/stdout. Heavy I/O is cached + async so GTK stays snappy.
 */

import { browseChat, logLibraryFailure } from "./chat_library.ts";
import { Client, loginWithAuthToken, TalkMessage } from "@evex/linejs";
import { openProtocolStorage } from "./protocol_storage.ts";
import { persistRefreshedTokens, restoreWithRetry } from "./session.ts";
import { Buffer } from "node:buffer";
import { fromFileUrl, join } from "@std/path";
import { atomicWriteJson, ensurePrivateDir } from "./storage.ts";
import { AuthStore, LineDevice } from "./auth.ts";
import { CachePolicy, policyFor } from "./cache_policy.ts";
import { contactKind, picturePathOf, profileUrl } from "./contacts.ts";
import {
  addFoundFriend,
  findFriend,
  friendErrorCode,
  type FriendSearchBy,
  relationOf,
} from "./friend_search.ts";
import {
  coerceI64,
  formatCallHistory,
  normalizeRaw,
  postNotification,
} from "./messages.ts";
import * as calls from "./calls.ts";
import { createOutgoingMedia } from "./outgoing_media.ts";
import { createMediaCache } from "./media_cache.ts";
import { createStickerService } from "./stickers.ts";
import { createCommandService } from "./commands.ts";
import { createListener } from "./listener.ts";
import { createMessageView } from "./message_view.ts";
import { extractFlex, extractRich } from "./flex.ts";
import { createRichText, type TextSegment } from "./rich_text.ts";
import { MessageCache } from "./message_cache.ts";
import { lineFetch, resetLineConnections } from "./line_fetch.ts";
import { lineMentions } from "./mentions.ts";
import { locationPayload } from "./locations.ts";
import {
  normalizeReactions,
  predefined,
  reactionOperation,
} from "./reactions.ts";

type Json = Record<string, unknown>;

type ChatRow = {
  mid: string;
  name: string;
  kind: string;
  avatarPath: string | null;
  picturePath?: string | null;
  lastActivity: number;
  unread: number;
  preview: string;
  muted?: boolean;
};

const dataDir = Deno.env.get("LINE_GTK_DATA") ??
  join(Deno.env.get("HOME") ?? ".", ".local", "share", "line-gtk");
await ensurePrivateDir(dataDir);
const cacheDir = join(dataDir, "cache");
const avatarDir = join(cacheDir, "avatars");
const mediaDir = join(cacheDir, "media");
const stickerDir = join(cacheDir, "stickers");
await ensurePrivateDir(avatarDir);
await ensurePrivateDir(mediaDir);
await ensurePrivateDir(stickerDir);
const richText = createRichText({ cacheDir });

const storagePath = join(dataDir, "linejs-storage.json");
const authStore = new AuthStore(dataDir);
/** Docs: reliable PLANET audio needs ANDROID / ANDROIDSECONDARY, not DESKTOPWIN. */
const LINE_DEVICE = (Deno.env.get("LINE_DEVICE")?.trim() ||
  "ANDROIDSECONDARY") as LineDevice;
const LINE_VERSION = Deno.env.get("LINE_VERSION")?.trim() || "26.6.2";
/**
 * LEGY encrypted gateway (/enc) has returned empty-body 404 since 2026-11-18
 * (evex-dev/linejs#280). Default to the plain gateway (still TLS); set
 * LINE_LEGY_ENCRYPTED=1 or =auto to go back once LINE fixes /enc.
 */
const LINE_LEGY_ENCRYPTED: boolean | "auto" = (() => {
  const v = Deno.env.get("LINE_LEGY_ENCRYPTED")?.trim().toLowerCase();
  if (v === "auto") return "auto";
  if (v === "1" || v === "true") return true;
  return false;
})();
const LINE_LEGY = { encrypted: LINE_LEGY_ENCRYPTED };
const chatCachePath = join(cacheDir, "chats.json");
const contactCachePath = join(cacheDir, "contacts.json");
const msgDiskDir = join(cacheDir, "messages");
const MSG_DISK_VERSION = 2;
await ensurePrivateDir(msgDiskDir);

let cacheRetention = (Deno.env.get("LINE_GTK_CACHE_RETENTION") || "smart")
  .toLowerCase();
let cachePolicyState = policyFor(cacheRetention);
let cachePolicyCheckedAt = 0;

async function refreshCachePolicy() {
  if (Date.now() - cachePolicyCheckedAt < 3_000) return cachePolicyState;
  cachePolicyCheckedAt = Date.now();
  try {
    const raw = JSON.parse(
      await Deno.readTextFile(join(dataDir, "settings.json")),
    );
    const next = String(raw.cache_retention || cacheRetention || "smart")
      .toLowerCase();
    if (next !== cacheRetention) {
      cacheRetention = next;
      cachePolicyState = policyFor(next);
      console.error(`[cache] retention → ${next}`);
    }
  } catch {
    /* keep current */
  }
  return cachePolicyState;
}

function cachePolicy(): CachePolicy {
  return cachePolicyState;
}
const AVATAR_CONCURRENCY = 3;
const MEDIA_CONCURRENCY = 1;
const PREVIEW_CONCURRENCY = 2;
const PREVIEW_TOP = 28;
const MEDIA_FIRST_BATCH = 5;
const THUMB_MAX = 440;
const THUMB_BYTES = 220_000;
/** Treat cached images at or below this as LINE previews, not full originals. */
const PREVIEW_MAX_EDGE = 512;

const _err = console.error.bind(console);
for (const level of ["log", "info", "debug", "warn"] as const) {
  console[level] = (...args: unknown[]) => _err(`[linejs:${level}]`, ...args);
}

const textEnc = new TextEncoder();
/** False after GTK closes the sidecar pipe (logout / quit / restart). */
let stdoutAlive = true;

function emit(obj: Json) {
  if (!stdoutAlive) return;
  try {
    Deno.stdout.writeSync(textEnc.encode(`${JSON.stringify(obj)}\n`));
  } catch (e) {
    const code = (e as { code?: string })?.code;
    const msg = e instanceof Error ? e.message : String(e);
    if (code === "EPIPE" || msg.includes("Broken pipe")) {
      stdoutAlive = false;
      return;
    }
    throw e;
  }
}
function emitEvent(event: string, payload: Json = {}) {
  emit({ event, ...payload });
}
function ok(id: number | string | null, result: unknown = {}) {
  emit({ id, ok: true, result });
}
function fail(id: number | string | null, error: string) {
  emit({ id, ok: false, error });
}

// linejs listen() async loops can reject without a caller catch (e.g. logged-out token).
let authDead = false;
globalThis.addEventListener("unhandledrejection", (ev) => {
  const reason = (ev as PromiseRejectionEvent).reason;
  let msg = "";
  if (reason instanceof Error) {
    msg = reason.message;
  } else if (typeof reason === "string") {
    msg = reason;
  } else {
    try {
      msg = JSON.stringify(reason ?? "");
    } catch {
      msg = String(reason ?? "unhandledrejection");
    }
  }
  const loggedOut = msg.includes("NOT_AUTHORIZED") ||
    msg.includes("LOGGED_OUT") ||
    msg.includes("AUTHENTICATION") ||
    msg.includes("V3_TOKEN_CLIENT_LOGGED_OUT") ||
    msg.includes("NOT_AUTHORIZED_DEVICE");
  if (loggedOut) {
    ev.preventDefault();
    if (authDead) return;
    authDead = true;
    listener.stop();
    listening = false;
    client = null;
    cancelBackgroundWork();
    console.error("[auth] session ended:", msg);
    void clearAuth();
    emitEvent("session_failed", { error: msg });
    return;
  }
  console.error("[unhandledrejection]", msg);
});

let client: Client | null = null;
let listening = false;

calls.configureCallRuntime({
  getClient: () => client,
  loadAuthDevice,
  emitEvent,
  ok,
  fail,
});

const mediaCache = createMediaCache({
  getClient: () => client,
  avatarDir,
  mediaDir,
  thumbMax: THUMB_MAX,
  thumbBytes: THUMB_BYTES,
  previewMaxEdge: PREVIEW_MAX_EDGE,
  refetchMessageData,
});
const {
  existingFile,
  isImageBytes,
  existingImage,
  writeImageFile,
  cacheUrl,
  cacheFlexImage,
  existingFlexImage,
  avatarPathFor,
  mediaDest,
  fullDest,
  thumbDest,
  isPreviewOrThumbImage,
  existingFullImage,
  writeFullImage,
  uiMediaPath,
  isValidAudioFile,
  downloadAudioBytes,
} = mediaCache;

const messageView = createMessageView({
  normType,
  existingFullImage,
  existingImage,
  existingFlexImage,
  mediaDest,
  thumbDest,
  isValidAudioFile,
  uiMediaPath,
  stickerDir,
});
const { previewLang, previewLine, forUiMessages } = messageView;

const stickers = createStickerService({
  getClient: () => client,
  dataDir,
  stickerDir,
  refreshCachePolicy,
  cachePolicy,
  cacheUrl,
  existingImage,
  sentMessagePayload,
  invalidateMessages: (chatMid) => msgCache.delete(chatMid),
  touchChatPreviewFromMessage,
  ok,
  fail,
});

const outgoingMedia = createOutgoingMedia({
  getClient: () => client,
  mediaDir,
  mediaDest,
  fullDest,
  thumbDest,
  existingFile,
  existingImage,
  isImageBytes,
  writeImageFile,
  writeFullImage,
  refetchMessageData,
  uiMediaPath,
  isPreviewOrThumbImage,
  getBoxCursor: (chatMid) => boxCursor.get(chatMid),
  isMineFrom,
  normType,
  getCachedMessages: (chatMid) => msgCache.get(chatMid)?.messages,
  invalidateMessages: (chatMid) => msgCache.delete(chatMid),
  sentMessagePayload,
  touchChatPreviewFromMessage,
  emitEvent,
  ok,
  fail,
});

let chatCache: { at: number; chats: ChatRow[] } | null = null;
const msgCache = new MessageCache();
const inFlight = new Map<string, Promise<unknown>>();
const contactIndex = new Map<
  string,
  { name: string; picturePath: string | null; kind: string; muted: boolean }
>();
/**
 * Who is a friend. contactIndex also holds group members and people we only
 * chat with. Null until LINE has told us (or an older cache was loaded).
 */
let friendMids: Set<string> | null = null;
const mediaEpoch = new Map<string, number>();
type BoxCursor = {
  messageId: bigint | number;
  deliveredTime: bigint | number;
};
const boxCursor = new Map<string, BoxCursor>();

/**
 * We read a chat on another device (the phone): LINE pushes SEND_CHAT_CHECKED
 * to our other devices. Without this, a chat read on the phone stayed unread
 * here until the next restart or reconnect.
 */
function readElsewhere(op: {
  type?: unknown;
  param1?: unknown;
  param2?: unknown;
  param3?: unknown;
}) {
  const type = String(op.type ?? "");
  const params = [op.param1, op.param2, op.param3].map((p) => String(p ?? ""));
  const me = myMid();
  const ours = type === "SEND_CHAT_CHECKED" ||
    (type === "NOTIFIED_READ_MESSAGE" && !!me && params[1] === me);
  if (!ours) return;
  const chatMid = params[0];
  const messageId = params.find((p) => /^\d{10,}$/.test(p)) ?? "";
  // Read up to the newest message we know of? A message that came in after
  // the one read there is still unread.
  let upToLatest = true;
  const cursor = boxCursor.get(chatMid);
  if (cursor && messageId) {
    try {
      upToLatest = BigInt(messageId) >= BigInt(cursor.messageId);
    } catch { /* keep true */ }
  }
  console.error(
    "[read-sync]",
    type,
    chatMid.slice(0, 8) || "?",
    messageId ? "msg" : "no-msg",
    upToLatest ? "latest" : "older",
  );
  if (chatMid) emitEvent("chat_read_elsewhere", { chatMid, upToLatest });
}

const listener = createListener({
  getClient: () => client,
  isListening: () => listening,
  setListening: (next) => {
    listening = next;
  },
  invalidateMessages: (chatMid) => msgCache.delete(chatMid),
  summarizeTalkMessage,
  storeBoxCursor,
  upsertChatFromMessage,
  hydrateLiveMedia,
  upsertChatFromContact,
  onMessageDestroyed: messageDestroyed,
  onOperation: (op) => {
    readElsewhere(op);
    const reaction = reactionOperation(op, myMid());
    if (!reaction) return;
    // The cached copy has the old reactions; the next fetch reloads them.
    msgCache.delete(reaction.chatMid);
    emitEvent("reaction", reaction);
  },
  decorateMessages: async (msgs) =>
    await resolveReplies(await decorateSenders(msgs)),
  onReconnected: () => {
    // Give the new push connection a moment, then refresh from the server.
    setTimeout(() => {
      if (!client || !stdoutAlive) return;
      msgCache.clear();
      readStateFetchedAt.clear();
      // The UI answers with forced list_chats / fetch_messages requests.
      emitEvent("resynced");
    }, 1500);
  },
  resetConnections: () => resetLineConnections(),
  emitEvent,
});

const commands = createCommandService({
  getClient: () => client,
  setClient: (next) => {
    client = next;
  },
  isListening: () => listening,
  setAuthDead: (dead) => {
    authDead = dead;
  },
  getChatCache: () => chatCache,
  setChatCache: (cache) => {
    chatCache = cache;
  },
  msgCache,
  contactIndex,
  boxCursor,
  avatarDir,
  chatCachePath,
  storagePath,
  lineDevice: LINE_DEVICE,
  lineVersion: LINE_VERSION,
  lineLegy: LINE_LEGY,
  refreshCachePolicy,
  cachePolicy,
  dedupe,
  storeBoxCursor,
  existingFile,
  loadDiskContacts,
  refreshContactIndex,
  hydrateAvatars,
  hydratePreviews,
  resolveContactInfo,
  bumpMediaEpoch,
  loadDiskMessages,
  saveDiskMessages,
  forUiMessages: async (msgs: Json[]) =>
    await resolveReplies(await decorateSenders(await forUiMessages(msgs))),
  resolveReplies,
  hydrateMedia,
  summarizeTalkMessage,
  summarizeRawMessage: (raw, opts) =>
    summarizeRawMessage(
      raw as Parameters<typeof summarizeRawMessage>[0],
      opts,
    ),
  saveAuth,
  loadAuth,
  loadAuthDevice,
  clearAuth,
  myProfilePayload,
  patchE2eeGuards,
  startListen: listener.start,
  sentMessagePayload,
  touchChatPreviewFromMessage,
  emitEvent,
  ok,
  fail,
});

function storeBoxCursor(
  mid: string,
  last?: { messageId?: unknown; deliveredTime?: unknown } | null,
) {
  if (last?.messageId == null || last?.deliveredTime == null) return;
  try {
    const next = {
      messageId: coerceI64(last.messageId),
      deliveredTime: coerceI64(last.deliveredTime),
    };
    // Only move forward: a late push replay or a box list fetched before a
    // send must not hide newer messages from the next history fetch.
    const prev = boxCursor.get(mid);
    if (prev && BigInt(prev.deliveredTime) > BigInt(next.deliveredTime)) return;
    boxCursor.set(mid, next);
    // There are messages after the ones we cached (perhaps missed while push
    // was down), so opening this chat must fetch its history again.
    if (prev && BigInt(prev.messageId) !== BigInt(next.messageId)) {
      msgCache.delete(mid);
    }
  } catch (e) {
    console.error("[boxCursor]", mid, e);
  }
}

function bumpMediaEpoch(chatMid: string): number {
  const n = (mediaEpoch.get(chatMid) ?? 0) + 1;
  mediaEpoch.set(chatMid, n);
  return n;
}

/** Bumped to cancel hydrateMedia / hydratePreviews after logout / token kick. */
let workGen = 0;
function cancelBackgroundWork() {
  workGen++;
  for (const mid of [...mediaEpoch.keys()]) {
    bumpMediaEpoch(mid);
  }
}

function sleep(ms: number) {
  return new Promise((r) => setTimeout(r, ms));
}

function normType(t: unknown): string {
  if (typeof t === "number") {
    // Matches @evex/linejs-types ContentType enum.
    const map: Record<number, string> = {
      0: "NONE",
      1: "IMAGE",
      2: "VIDEO",
      3: "AUDIO",
      4: "HTML",
      5: "PDF",
      6: "CALL",
      7: "STICKER",
      8: "PRESENCE",
      9: "GIFT",
      10: "GROUPBOARD",
      11: "APPLINK",
      12: "LINK",
      13: "CONTACT",
      14: "FILE",
      15: "LOCATION",
      16: "POSTNOTIFICATION",
      17: "RICH",
      18: "CHATEVENT",
      19: "MUSIC",
      20: "PAYMENT",
      21: "EXTIMAGE",
      22: "FLEX",
    };
    return map[t] ?? String(t);
  }
  return String(t ?? "NONE").toUpperCase();
}

async function fromRawTalkSafe(raw: unknown): Promise<TalkMessage> {
  const normalized = normalizeRaw(raw as Record<string, unknown>);
  return await TalkMessage.fromRawTalk(
    normalized as unknown as Parameters<typeof TalkMessage.fromRawTalk>[0],
    client!,
  );
}

/** Sender/receiver key ids of a sealed message, for logs (no content). */
function chunkKeyIds(msg: Record<string, unknown>): string {
  try {
    const ch = (msg.chunks ?? []) as unknown[];
    const kid = (c: unknown) => {
      const b = c instanceof Uint8Array
        ? c
        : typeof c === "string"
        ? Uint8Array.from(atob(c), (x) => x.charCodeAt(0))
        : null;
      return b && b.length >= 4
        ? new DataView(b.buffer, b.byteOffset, b.byteLength).getInt32(
          b.length - 4,
        )
        : "?";
    };
    return `(to ${String(msg.to ?? "").slice(0, 8)} sender key ${
      kid(ch[3])
    } receiver key ${kid(ch[4])})`;
  } catch {
    return "";
  }
}

const e2eeFailReasons = new Set<string>();

function patchE2eeGuards() {
  if (!client) return;
  const e2ee = client.base.e2ee as unknown as {
    decryptE2EEMessage: (
      m: Record<string, unknown>,
    ) => Promise<Record<string, unknown>>;
    getE2EELocalPublicKey: (
      mid: string,
      keyId?: string | number,
    ) => Promise<unknown>;
    tryRegisterE2EEGroupKey: (chatMid: string) => Promise<unknown>;
  };
  const talk = client.base.talk as unknown as {
    getE2EEPublicKey: (
      req: { mid: string; keyVersion: number; keyId: number },
    ) => Promise<Record<string, unknown>>;
    getE2EEGroupSharedKey: (
      req: Record<string, unknown>,
    ) => Promise<Record<string, unknown>>;
  };

  // When a group has no current shared key (LINE drops it when the
  // membership changes) the first sender makes one, as the LINE apps do.
  // linejs 3.6.13 makes it clamped, so the apps read it (linejs#301 was
  // about unclamped keys). Two requests: members' keys, then register.
  const origRegister = e2ee.tryRegisterE2EEGroupKey.bind(e2ee);
  e2ee.tryRegisterE2EEGroupKey = async (chatMid: string) => {
    console.error(
      "[e2ee] registering a new group key for",
      chatMid.slice(0, 8),
    );
    return await origRegister(chatMid);
  };

  // linejs only asks for a contact's *current* public key, so anything
  // sealed with a key they have since rotated (new phone, reinstall) fails
  // with "No E2EEKey". LINE still serves older keys by id; fetch that one.
  const publicKeyInflight = new Map<string, Promise<Record<string, unknown>>>();
  const origLocalKey = e2ee.getE2EELocalPublicKey.bind(e2ee);
  e2ee.getE2EELocalPublicKey = async (mid, keyId) => {
    try {
      return await origLocalKey(mid, keyId);
    } catch (e) {
      const noKey = e instanceof Error && /No E2EEKey|not found on/.test(
        `${(e as { type?: string }).type ?? ""} ${e.message}`,
      );
      if (!mid.startsWith("u") || !noKey || keyId === undefined) throw e;
      const pk = `${mid}:${keyId}`;
      let pending = publicKeyInflight.get(pk);
      if (!pending) {
        pending = talk.getE2EEPublicKey({
          mid,
          keyVersion: 1,
          keyId: Number(keyId),
        }).finally(() => publicKeyInflight.delete(pk));
        publicKeyInflight.set(pk, pending);
      }
      const res = await pending;
      const raw = res?.keyData ?? res?.["4"] ?? res?.["3"];
      const buf = raw instanceof Uint8Array
        ? Buffer.from(raw)
        : typeof raw === "string"
        ? Buffer.from(raw, "base64")
        : null;
      const gotId = Number(res?.keyId ?? res?.["2"]);
      if (!buf || buf.length !== 32 || (gotId && gotId !== Number(keyId))) {
        console.error(
          "[e2ee] old public key lookup failed",
          mid.slice(0, 8),
          keyId,
        );
        throw e;
      }
      await client!.base.storage.set(
        `e2eePublicKeys:${mid}:${keyId}`,
        buf.toString("base64"),
      );
      return buf;
    }
  };

  // linejs decrypts a page of messages in parallel, so every message sealed
  // with the same group key asks the server for it at once. Share one
  // in-flight request per key, and note who made each key (ids only).
  const groupKeyInflight = new Map<string, Promise<Record<string, unknown>>>();
  const origById = talk.getE2EEGroupSharedKey.bind(talk);
  talk.getE2EEGroupSharedKey = (req) => {
    const k = `${req.chatMid}:${req.groupKeyId}`;
    let p = groupKeyInflight.get(k);
    if (!p) {
      p = origById(req).then((res) => {
        console.error(
          "[e2ee] group key",
          String(req.chatMid ?? "").slice(0, 8),
          res.groupKeyId,
          "by",
          String(res.creator ?? "").slice(0, 8),
        );
        return res;
      }).finally(() => groupKeyInflight.delete(k));
      groupKeyInflight.set(k, p);
    }
    return p;
  };

  const orig = e2ee.decryptE2EEMessage.bind(e2ee);
  e2ee.decryptE2EEMessage = async (messageObj) => {
    const msg = normalizeRaw(messageObj);
    try {
      return await orig(msg);
    } catch (e) {
      // Messages sealed with a key this device never received fail one by
      // one; log each distinct reason once instead of a stack per message.
      const reason = `${e instanceof Error ? e.message : String(e)} ${
        chunkKeyIds(msg)
      }`;
      if (!e2eeFailReasons.has(reason)) {
        e2eeFailReasons.add(reason);
        console.error("[e2ee decrypt fallback]", reason);
      }
      return msg;
    }
  };
}

async function refetchMessageData(
  chatMid: string,
  messageId: string,
  opts: { allowNonImage?: boolean } = {},
): Promise<{ buf: Uint8Array; mime: string } | null> {
  if (!client) return null;
  let cursor = boxCursor.get(chatMid);
  if (!cursor) {
    try {
      const boxes = await client.base.talk.getMessageBoxes({
        messageBoxListRequest: {},
      });
      for (const box of boxes.messageBoxes ?? []) {
        storeBoxCursor(String(box.id ?? ""), box.lastDeliveredMessageId);
      }
      cursor = boxCursor.get(chatMid);
    } catch {
      return null;
    }
  }
  if (!cursor) return null;
  try {
    const messages = await client.base.talk.getPreviousMessagesV2WithRequest({
      request: {
        messageBoxId: chatMid,
        endMessageId: {
          messageId: cursor.messageId,
          deliveredTime: cursor.deliveredTime,
        },
        messagesCount: 100,
      },
    });
    const raw = messages.find((m) => String(m.id) === messageId);
    if (!raw) return null;
    const tm = await fromRawTalkSafe(raw);
    const blob = await tm.getData(false);
    const buf = new Uint8Array(await blob.arrayBuffer());
    if (!opts.allowNonImage && !isImageBytes(buf)) return null;
    return { buf, mime: blob.type || "application/octet-stream" };
  } catch (e) {
    console.error("[refetchMessageData]", messageId, e);
    return null;
  }
}

function dedupe<T>(key: string, fn: () => Promise<T>): Promise<T> {
  const existing = inFlight.get(key);
  if (existing) return existing as Promise<T>;
  const p = fn().finally(() => {
    if (inFlight.get(key) === p) inFlight.delete(key);
  });
  inFlight.set(key, p);
  return p;
}

async function mapPool<T, R>(
  items: T[],
  concurrency: number,
  worker: (item: T, i: number) => Promise<R>,
): Promise<R[]> {
  const out = new Array<R>(items.length);
  let next = 0;
  async function run() {
    while (next < items.length) {
      const i = next++;
      out[i] = await worker(items[i], i);
    }
  }
  await Promise.all(
    Array.from(
      { length: Math.min(concurrency, Math.max(items.length, 1)) },
      () => run(),
    ),
  );
  return out;
}

async function saveAuth(token: string, device = LINE_DEVICE) {
  await authStore.save(token, device);
}
async function loadAuth(): Promise<string | null> {
  return await authStore.loadToken();
}
async function loadAuthDevice(): Promise<LineDevice> {
  return await authStore.loadDevice();
}
async function clearAuth() {
  await authStore.clear();
}

/** Members whose contact lookup failed this session (don't retry each open). */
const senderLookupFailed = new Set<string>();

function isGroupMid(mid: string): boolean {
  return mid.startsWith("c") || mid.startsWith("r");
}

/**
 * Attach `senderName` / `senderAvatarPath` to incoming group messages so the
 * UI can show who said what. Contacts come from the local index first; only
 * unknown members are looked up (once per session), 3 at a time.
 */
async function decorateSenders(messages: Json[]): Promise<Json[]> {
  const need = new Set<string>();
  for (const m of messages) {
    if (!m.mine && m.from && isGroupMid(String(m.to ?? ""))) {
      need.add(String(m.from));
    }
  }
  if (!need.size) return messages;
  const info = new Map<string, { name: string; avatarPath: string | null }>();
  await mapPool([...need], 3, async (mid) => {
    let c = contactIndex.get(mid);
    if (
      (!c?.name || c.name === mid) && !senderLookupFailed.has(mid) && client
    ) {
      c = await resolveContactInfo(mid);
      if (!c.name || c.name === mid) senderLookupFailed.add(mid);
    }
    let avatarPath: string | null = null;
    try {
      avatarPath = await avatarPathFor(mid, c?.picturePath ?? null);
    } catch { /* no avatar */ }
    info.set(mid, {
      name: c?.name && c.name !== mid ? c.name : "",
      avatarPath,
    });
  });
  return messages.map((m) => {
    const i = info.get(String(m.from ?? ""));
    return i ? { ...m, senderName: i.name, senderAvatarPath: i.avatarPath } : m;
  });
}

/** chatMid -> last fetch time; read ranges are re-queried at most every 20 s. */
const readStateFetchedAt = new Map<string, number>();
const READ_STATE_MIN_INTERVAL_MS = 20_000;

/**
 * Ask LINE how far each member has read in `chatMid` and emit
 * `read_state { chatMid, readers: { userMid: lastReadMessageId } }`.
 */
async function emitReadState(chatMid: string) {
  if (!client || !chatMid || !stdoutAlive) return;
  const last = readStateFetchedAt.get(chatMid) ?? 0;
  if (Date.now() - last < READ_STATE_MIN_INTERVAL_MS) return;
  readStateFetchedAt.set(chatMid, Date.now());
  try {
    const result = await client.base.talk.getMessageReadRange({
      chatIds: [chatMid],
      syncReason: "INTERNAL",
    });
    const me = myMid();
    const readers: Record<string, string> = {};
    // linejs' thrift decoding may hand back plain objects, Maps, a single
    // entry or a list of entries — accept all of them.
    const pairs = (v: unknown): Array<[string, unknown]> =>
      v instanceof Map
        ? [...v.entries()].map(([k, x]) => [String(k), x])
        : v && typeof v === "object"
        ? Object.entries(v as Record<string, unknown>)
        : [];
    const entryList = (v: unknown): unknown[] =>
      Array.isArray(v)
        ? v
        : v instanceof Map
        ? [...v.values()]
        : v && typeof v === "object" &&
            ("endMessageId" in (v as Record<string, unknown>) ||
              "2" in (v as Record<string, unknown>) &&
                typeof (v as Record<string, unknown>)["2"] !== "object")
        ? [v]
        : v && typeof v === "object"
        ? Object.values(v as Record<string, unknown>)
        : [];
    const list = Array.isArray(result) ? result : entryList(result);
    for (const range of list) {
      const byUser = (range as { ranges?: unknown })?.ranges;
      for (const [userMid, entries] of pairs(byUser)) {
        if (!userMid || userMid === me) continue;
        let best: bigint | null = null;
        for (const e of entryList(entries)) {
          try {
            // linejs may leave this struct undecoded: field 2 = endMessageId.
            const ent = e as Record<string, unknown> | null;
            const raw = ent?.endMessageId ?? ent?.["2"];
            const v = BigInt(String(raw ?? ""));
            if (best === null || v > best) best = v;
          } catch { /* skip */ }
        }
        if (best !== null && best > 0n) readers[userMid] = best.toString();
      }
    }
    emitEvent("read_state", { chatMid, readers });
  } catch (e) {
    console.error("[read_state]", chatMid, e instanceof Error ? e.message : e);
  }
}

function myMid(): string {
  try {
    return client?.base?.profile?.mid ?? "";
  } catch {
    return "";
  }
}

/** Prefer raw mid compare — TalkMessage.isMyMessage crashes if client was cleared. */
function isMineFrom(from: unknown): boolean {
  const mid = myMid();
  const f = String(from ?? "");
  return !!mid && !!f && f === mid;
}

async function myProfilePayload(profile: {
  mid: string;
  displayName?: string;
  statusMessage?: string;
}) {
  let picturePath = picturePathOf(
    profile as unknown as Record<string, unknown>,
  );
  if (!picturePath) {
    picturePath = contactIndex.get(profile.mid)?.picturePath ?? null;
  }
  const pictureUrl = profileUrl(picturePath);
  let avatarPath: string | null = null;
  try {
    avatarPath = await avatarPathFor(profile.mid, picturePath);
  } catch (e) {
    console.error("[myProfile avatar]", e);
  }
  if (avatarPath) {
    emitEvent("avatar_ready", { mid: profile.mid, avatarPath });
  }
  return {
    mid: profile.mid,
    displayName: profile.displayName ?? "",
    statusMessage: profile.statusMessage ?? "",
    picturePath,
    avatarPath,
    pictureUrl,
  };
}

async function loadDiskContacts() {
  if (contactIndex.size > 0) return;
  try {
    const raw = JSON.parse(await Deno.readTextFile(contactCachePath));
    if (!raw?.contacts) return;
    for (
      const [mid, c] of Object.entries(
        raw.contacts as Record<string, {
          name: string;
          picturePath: string | null;
          kind?: string;
          muted?: boolean;
        }>,
      )
    ) {
      contactIndex.set(mid, {
        name: c.name,
        picturePath: c.picturePath ?? null,
        kind: c.kind || "dm",
        muted: !!c.muted,
      });
    }
    if (Array.isArray(raw.friends)) friendMids = new Set(raw.friends);
    const at = Number(raw.at || 0);
    if (Number.isFinite(at) && at > 0) contactsAt = at;
  } catch { /* miss */ }
}

async function saveDiskContacts() {
  const contacts: Record<
    string,
    { name: string; picturePath: string | null; kind: string; muted: boolean }
  > = {};
  for (const [mid, c] of contactIndex) contacts[mid] = c;
  try {
    await atomicWriteJson(contactCachePath, {
      at: Date.now(),
      contacts,
      ...(friendMids && { friends: [...friendMids] }),
    });
  } catch (error) {
    console.error("[contacts-cache]", error);
  }
}

async function loadDiskMessages(chatMid: string): Promise<Json[] | null> {
  try {
    await refreshCachePolicy();
    const raw = JSON.parse(
      await Deno.readTextFile(join(msgDiskDir, `${chatMid}.json`)),
    );
    if (Date.now() - Number(raw.at || 0) > cachePolicy().diskMsg) return null;
    // v2 adds sticon `segments`; older files lack them and show raw emoji codes.
    if (raw.v !== MSG_DISK_VERSION) return null;
    if (Array.isArray(raw.messages)) {
      // Old summaries omitted the event metadata. Do not infer creation
      // from the placeholder while the normal history refresh runs.
      for (const msg of raw.messages) {
        if (msg.unsent) continue;
        if (msg.contentType === "CALL") {
          msg.text = formatCallHistory(
            String(msg.text ?? ""),
            Deno.env.get("LINE_GTK_LANG") || "en",
          );
        } else if (msg.contentType === "POSTNOTIFICATION") {
          msg.text = describePost({}, String(msg.text ?? ""), msg.from).text;
        }
      }
      return raw.messages as Json[];
    }
  } catch { /* miss */ }
  return null;
}

async function saveDiskMessages(chatMid: string, messages: Json[]) {
  try {
    await atomicWriteJson(join(msgDiskDir, `${chatMid}.json`), {
      v: MSG_DISK_VERSION,
      at: Date.now(),
      messages,
    });
  } catch (error) {
    console.error("[messages-cache]", chatMid, error);
  }
}

let contactsAt = 0;
/**
 * Cached names that are only mids are worth one early refresh. Some accounts
 * (deleted ones) never get a name, so asking on every call would refetch the
 * whole contact list each time the chat list refreshes.
 */
let retriedNameless = false;

async function refreshContactIndex(force = false) {
  if (!client) return;
  if (
    !force &&
    Date.now() - contactsAt < cachePolicy().contactsRefresh &&
    contactIndex.size > 0 &&
    friendMids &&
    (retriedNameless ||
      ![...contactIndex].some(([mid, c]) =>
        mid.startsWith("u") && c.name === mid
      ))
  ) {
    return;
  }
  const ids: string[] = await client.base.talk.getAllContactIds({});
  friendMids = new Set(ids);
  // Include open message boxes so bots/OA resolve even if not in the friend list.
  try {
    const boxes = await client.base.talk.getMessageBoxes({
      messageBoxListRequest: {},
    });
    for (const box of boxes.messageBoxes ?? []) {
      const mid = String(box.id ?? "");
      if (mid.startsWith("u") && !ids.includes(mid)) ids.push(mid);
    }
  } catch { /* ignore */ }

  // Chunk to avoid huge thrift payloads
  const chunk = 40;
  for (let i = 0; i < ids.length; i += chunk) {
    const slice = ids.slice(i, i + chunk);
    try {
      const contacts = await client.base.talk.getContacts({ mids: slice });
      for (const c of contacts ?? []) {
        const mid = String(c.mid ?? "");
        if (!mid) continue;
        const previous = contactIndex.get(mid);
        const kind = contactKind(mid, c, previous?.kind);
        const prevName = previous?.name;
        const fresh = contactName(c, mid);
        contactIndex.set(mid, {
          name: fresh === mid && prevName ? prevName : fresh,
          picturePath: c.picturePath ?? null,
          kind,
          muted: !!(c as { notificationDisabled?: boolean })
            .notificationDisabled,
        });
      }
    } catch (e) {
      console.error("[contacts chunk]", e);
      for (const mid of slice) {
        try {
          const c = await client.base.talk.getContact({ mid });
          contactIndex.set(mid, {
            name: contactName(c, mid),
            picturePath: c.picturePath ?? null,
            kind: contactKind(mid, c, contactIndex.get(mid)?.kind),
            muted: !!(c as { notificationDisabled?: boolean })
              .notificationDisabled,
          });
        } catch {
          /* bot/OA without contact entry */
        }
      }
    }
  }
  await fillMissingContactNames(ids);
  retriedNameless = true;
  contactsAt = Date.now();
  await saveDiskContacts();
}

/** The name LINE shows for a contact: the nickname we gave them, else theirs. */
function contactName(
  c:
    | { displayName?: string; displayNameOverridden?: string }
    | null
    | undefined,
  mid: string,
): string {
  const pick = (v: unknown) => (typeof v === "string" ? v.trim() : "");
  return pick(c?.displayNameOverridden) || pick(c?.displayName) || mid;
}

/**
 * The old getContacts call returns some people with an empty name. Ask the
 * newer getContactsV2 for those, and keep any name we already knew rather
 * than replacing it with the bare mid.
 */
async function fillMissingContactNames(ids: string[]) {
  if (!client) return;
  const missing = ids.filter((mid) => {
    const c = contactIndex.get(mid);
    return !c || !c.name || c.name === mid;
  });
  if (!missing.length) return;
  let found = 0;
  for (let i = 0; i < missing.length; i += 40) {
    const slice = missing.slice(i, i + 40);
    try {
      const res = await client.base.talk.getContactsV2({ mids: slice });
      for (const [mid, entry] of Object.entries(res?.contacts ?? {})) {
        const c = entry?.contact;
        if (!c) continue;
        const name = contactName(c, mid);
        if (name === mid) continue;
        const prev = contactIndex.get(mid);
        contactIndex.set(mid, {
          name,
          picturePath: c.picturePath || prev?.picturePath || null,
          kind: contactKind(mid, c, prev?.kind),
          muted: prev?.muted ?? false,
        });
        found++;
      }
    } catch (e) {
      console.error("[contacts v2]", e instanceof Error ? e.message : e);
      break;
    }
  }
  console.error(
    `[contacts] ${missing.length} without a name, ${found} named by getContactsV2`,
  );
}

/** File names read from sealed (E2EE) file messages, by message id. */
const sealedNames = new Map<string, string>();

/** The name of a sealed file message, from its encrypted payload. */
async function sealedFileName(
  id: string,
  raw: unknown,
): Promise<string | null> {
  const known = sealedNames.get(id);
  if (known) return known;
  const msg = raw as { chunks?: unknown[] } | null;
  if (!client || !msg?.chunks?.length) return null;
  try {
    const data = await client.base.e2ee.decryptE2EEDataMessage(
      msg as Parameters<typeof client.base.e2ee.decryptE2EEDataMessage>[0],
    );
    const name = typeof data?.fileName === "string" ? data.fileName.trim() : "";
    if (!name) return null;
    if (sealedNames.size > 2000) sealedNames.clear();
    sealedNames.set(id, name);
    return name;
  } catch (e) {
    console.error("[file name]", id, e instanceof Error ? e.message : e);
    return null;
  }
}

function describePost(
  meta: Record<string, string>,
  text: string,
  from: unknown,
) {
  return postNotification(
    meta,
    text,
    isMineFrom(from),
    contactIndex.get(String(from ?? ""))?.name ?? "",
    Deno.env.get("LINE_GTK_LANG") || "en",
  );
}

async function summarizeTalkMessage(
  tm: TalkMessage,
  opts: { withMedia?: boolean } = {},
): Promise<Json> {
  const withMedia = opts.withMedia === true;
  const raw = tm.raw as {
    id?: string | number;
    from?: string;
    to?: string;
    createdTime?: number | string | bigint;
    contentType?: string | number;
    contentMetadata?: Record<string, string>;
    relatedMessageId?: string | number | bigint;
    messageRelationType?: string | number;
    reactions?: unknown;
    location?: unknown;
  };
  let contentType = normType(raw.contentType);
  const meta = raw.contentMetadata ?? {};
  let text = tm.text || meta.ALT_TEXT || meta.STKTXT || "";
  let imagePath: string | null = null;
  let imageUrl: string | null = meta.PREVIEW_URL || meta.DOWNLOAD_URL || null;
  const id = String(raw.id ?? "");
  const stkId = meta.STKID || "";
  const stkPkg = meta.STKPKGID || "";

  if (contentType === "AUDIO") {
    text = text || "Voice message";
    const duration = meta.DURATION || meta.AUDLEN || "";
    let audioPath: string | null = null;
    if (withMedia) {
      const candidates = [
        mediaDest(id, "m4a"),
        mediaDest(id, "mp3"),
        mediaDest(id, "aac"),
        mediaDest(id, "ogg"),
      ];
      for (const p of candidates) {
        if (await isValidAudioFile(p)) {
          audioPath = p;
          break;
        }
        try {
          await Deno.remove(p);
        } catch { /* ignore */ }
      }
      if (!audioPath) {
        try {
          const blob = await tm.getData(false);
          const buf = new Uint8Array(await blob.arrayBuffer());
          if (buf.length >= 1024) {
            const mime = blob.type || "";
            const ext = mime.includes("mpeg") || mime.includes("mp3")
              ? "mp3"
              : mime.includes("aac")
              ? "aac"
              : mime.includes("ogg")
              ? "ogg"
              : "m4a";
            const dest = mediaDest(id, ext);
            await Deno.writeFile(dest, buf);
            if (await isValidAudioFile(dest)) audioPath = dest;
            else {
              try {
                await Deno.remove(dest);
              } catch { /* ignore */ }
            }
          }
        } catch (e) {
          console.error("[audio]", id, e);
        }
      }
    }
    const flex = null;
    return {
      id,
      text: duration
        ? `Voice message (${Math.round(Number(duration) / 1000)}s)`
        : text,
      from: raw.from ?? "",
      to: raw.to ?? "",
      mine: isMineFrom(raw.from),
      createdTime: Number(raw.createdTime ?? 0),
      contentType,
      imagePath: null,
      imageUrl: null,
      audioPath,
      fileName: null,
      filePath: audioPath,
      stickerId: null,
      flex,
      durationMs: duration ? Number(duration) : null,
      needsMedia: !audioPath,
    };
  }

  let fileName: string | null = meta.FILE_NAME || meta.FILENAME || null;
  let filePath: string | null = null;

  if (contentType === "IMAGE") {
    if (!text) text = "[Image]";
    if (withMedia) {
      const full = await existingFullImage(id);
      if (full) {
        filePath = full;
        imagePath = (await uiMediaPath(id, full)) || full;
      } else {
        try {
          // E2EE: getData ignores preview and returns decrypted original.
          const blob = await tm.getData(false);
          const buf = new Uint8Array(await blob.arrayBuffer());
          if (isImageBytes(buf)) {
            const ext = (blob.type || "").includes("png") || buf[0] === 0x89
              ? "png"
              : "jpg";
            filePath = await writeFullImage(id, buf, blob.type || ext);
            imagePath = (await uiMediaPath(id, filePath)) || filePath;
          }
          if (!filePath && imageUrl) {
            const cached = await cacheUrl(imageUrl, fullDest(id, "jpg"));
            filePath = cached;
            imagePath = (await uiMediaPath(id, filePath)) || filePath;
          }
        } catch (e) {
          console.error("[media image]", id, e);
          if (imageUrl) {
            filePath = await cacheUrl(imageUrl, fullDest(id, "jpg"));
            imagePath = (await uiMediaPath(id, filePath)) || filePath;
          }
        }
      }
      // UI can still show a prior thumb while full download is pending.
      if (!imagePath) {
        imagePath = await existingImage(thumbDest(id));
      }
    }
  } else if (contentType === "VIDEO") {
    if (!text) text = "[Video]";
    fileName = fileName || `${id}.mp4`;
    if (withMedia) {
      const vpath = await existingFile(mediaDest(id, "mp4"));
      if (vpath) filePath = vpath;
      const cached = await existingImage(thumbDest(id)) ||
        await existingImage(mediaDest(id)) ||
        await existingImage(mediaDest(id, "png"));
      if (cached) {
        imagePath = cached;
      } else {
        try {
          const blob = await tm.getData(false);
          const buf = new Uint8Array(await blob.arrayBuffer());
          imagePath = await outgoingMedia.materializeVideoPreview(id, buf);
          filePath = await existingFile(mediaDest(id, "mp4"));
        } catch (e) {
          console.error("[media video]", id, e);
        }
      }
    }
  } else if (contentType === "FILE") {
    // With Letter Sealing the name is inside the encrypted payload, not in
    // the metadata; without this every file showed and saved as "[File]".
    if (!fileName) fileName = await sealedFileName(id, tm.raw);
    text = (text && text !== "[File]" ? text : "") || fileName || "[File]";
    if (withMedia) {
      try {
        for await (const ent of Deno.readDir(mediaDir)) {
          if (
            ent.isFile && ent.name.startsWith(`${id}.`) &&
            !ent.name.includes(".thumb.")
          ) {
            filePath = join(mediaDir, ent.name);
            break;
          }
        }
      } catch { /* ignore */ }
    }
  } else if (contentType === "STICKER") {
    text = text || "[Sticker]";
    if (stkId) {
      imageUrl = stickers.animationUrl(stkId);
      if (withMedia) {
        imagePath = await stickers.ensureImage(stkId);
      }
    }
  } else if (contentType === "POSTNOTIFICATION") {
    ({ text, contentType } = describePost(meta, text, raw.from));
  } else if (contentType === "CALL") {
    text = formatCallHistory(
      text,
      Deno.env.get("LINE_GTK_LANG") || "en",
      meta.DURATION,
    );
  } else if (contentType === "FLEX") {
    text = text || meta.ALT_TEXT || "[Flex message]";
  } else if (!text) {
    text = contentType !== "NONE" ? `[${contentType}]` : "";
  }

  // LINE emoji (sticons): split into text / image segments; keep a readable
  // "(keyword)" form in `text` for chat previews and notifications.
  let segments: TextSegment[] | null = null;
  if (contentType === "NONE" && text) {
    try {
      const rich = await richText.segment(text, meta);
      if (rich) {
        text = rich.plain;
        if (rich.segments.some((s) => s.kind === "sticon")) {
          segments = rich.segments;
        }
      }
    } catch (e) {
      console.error("[sticon]", e);
      text = richText.stripPua(text);
    }
  }

  const flex = contentType === "FLEX"
    ? extractFlex(meta)
    : contentType === "RICH"
    ? extractRich(meta)
    : null;

  // Unsent messages stay in history with UNSENT=true and no content.
  // SILENTLY_UNSENT means "unsend without a notice": the apps hide it.
  const unsent = meta.UNSENT === "true";
  const silentlyUnsent = unsent && meta.SILENTLY_UNSENT === "true";
  if (unsent) text = "";

  return {
    id,
    text,
    from: raw.from ?? "",
    to: raw.to ?? "",
    mine: isMineFrom(raw.from),
    createdTime: Number(raw.createdTime ?? 0),
    contentType,
    imagePath,
    imageUrl,
    audioPath: null,
    fileName,
    filePath,
    stickerId: stkId || null,
    stickerPackageId: stkPkg || null,
    flex,
    segments: unsent ? null : segments,
    replyTo: replyRef(raw),
    reactions: normalizeReactions(raw.reactions),
    ...locationPayload(raw, contentType),
    mentions: contentType === "NONE" && !unsent ? lineMentions(text, meta) : [],
    unsent,
    silentlyUnsent,
    // Still sealed: Letter Sealing chunks present but no text came out.
    undecryptable: !unsent && contentType === "NONE" && !text &&
      ((tm.raw as { chunks?: unknown[] }).chunks?.length ?? 0) > 0,
    durationMs: meta.DURATION ? Number(meta.DURATION) : null,
    needsMedia: (contentType === "IMAGE" || contentType === "VIDEO" ||
        contentType === "STICKER")
      ? !imagePath
      : contentType === "AUDIO"
      ? true
      : false,
  };
}

/** `{ messageId }` when the message quotes another one (a LINE reply). */
function replyRef(
  raw: { relatedMessageId?: unknown; messageRelationType?: unknown },
): Json | null {
  const type = raw.messageRelationType;
  if (type !== "REPLY" && type !== 3) return null;
  const id = String(raw.relatedMessageId ?? "");
  return /^\d+$/.test(id) ? { messageId: id } : null;
}

/** Messages seen this session by id, to quote replies whose original is no
 * longer in a cache. Bounded; oldest entries go first. */
const recentMessages = new Map<string, Json>();
const RECENT_MESSAGES_MAX = 2000;

function rememberMessages(messages: Json[]) {
  for (const m of messages) {
    const id = String(m.id ?? "");
    if (!/^\d+$/.test(id)) continue;
    recentMessages.delete(id);
    recentMessages.set(id, m);
  }
  while (recentMessages.size > RECENT_MESSAGES_MAX) {
    recentMessages.delete(recentMessages.keys().next().value!);
  }
}

function conversationOf(m: Json): string {
  const to = String(m.to ?? "");
  return isGroupMid(to) || m.mine ? to : String(m.from ?? "");
}

function replySnapshot(o: Json): Json {
  const from = String(o.from ?? "");
  const unsent = o.unsent === true;
  return {
    messageId: String(o.id),
    text: unsent ? "" : Array.from(String(o.text ?? "")).slice(0, 200).join(""),
    from,
    mine: o.mine === true,
    contentType: String(o.contentType ?? "NONE"),
    senderName: String(o.senderName ?? "") || contactIndex.get(from)?.name ||
      "",
    unsent,
  };
}

/**
 * Fill each reply's quote (text, sender) from messages this client already
 * has: the same batch, this session, the memory and disk caches. Nothing is
 * fetched; a quote whose original is unknown keeps just its id.
 */
async function resolveReplies(messages: Json[]): Promise<Json[]> {
  rememberMessages(messages);
  const open = messages.filter((m) => {
    const r = m.replyTo as Json | null | undefined;
    return r?.messageId && r.text === undefined;
  });
  if (!open.length) return messages;
  const find = async (m: Json, id: string): Promise<Json | undefined> => {
    const hit = recentMessages.get(id);
    if (hit) return hit;
    for (const entry of msgCache.values()) {
      const c = entry.messages.find((x) => String(x.id) === id);
      if (c) return c;
    }
    const disk = await loadDiskMessages(conversationOf(m));
    return disk?.find((x) => String(x.id) === id);
  };
  return await Promise.all(messages.map(async (m) => {
    const r = m.replyTo as Json | null | undefined;
    if (!r?.messageId || r.text !== undefined) return m;
    const original = await find(m, String(r.messageId));
    return original ? { ...m, replyTo: replySnapshot(original) } : m;
  }));
}

async function summarizeRawMessage(
  raw: Parameters<typeof TalkMessage.fromRawTalk>[0],
  opts?: { withMedia?: boolean },
) {
  try {
    const tm = await fromRawTalkSafe(raw);
    return await summarizeTalkMessage(tm, opts);
  } catch (e) {
    console.error("[summarizeRawMessage]", e);
    const r = normalizeRaw(raw as unknown as Record<string, unknown>);
    const meta = (r.contentMetadata ?? {}) as Record<string, string>;
    let contentType = normType(r.contentType);
    let text = richText.stripPua(
      String(r.text ?? meta.ALT_TEXT ?? meta.STKTXT ?? ""),
    );
    if (contentType === "POSTNOTIFICATION") {
      ({ text, contentType } = describePost(meta, text, r.from));
    } else if (contentType === "CALL") {
      text = formatCallHistory(
        text,
        Deno.env.get("LINE_GTK_LANG") || "en",
        meta.DURATION,
      );
    } else if (!text) {
      if (contentType === "AUDIO") text = "Voice message";
      else if (contentType === "IMAGE") text = "[Image]";
      else if (contentType === "VIDEO") text = "[Video]";
      else if (contentType === "FILE") {
        text = meta.FILE_NAME || meta.FILENAME || "[File]";
      } else if (contentType === "STICKER") text = "[Sticker]";
      else if (contentType !== "NONE") text = `[${contentType}]`;
    }
    return {
      id: String(r.id ?? ""),
      text,
      from: String(r.from ?? ""),
      to: String(r.to ?? ""),
      mine: isMineFrom(r.from),
      createdTime: Number(r.createdTime ?? 0),
      contentType,
      imagePath: null,
      imageUrl: meta.PREVIEW_URL || meta.DOWNLOAD_URL || null,
      audioPath: null,
      fileName: meta.FILE_NAME || meta.FILENAME || null,
      filePath: null,
      stickerId: meta.STKID || null,
      replyTo: replyRef(
        r as { relatedMessageId?: unknown; messageRelationType?: unknown },
      ),
      stickerPackageId: meta.STKPKGID || null,
      flex: contentType === "FLEX"
        ? extractFlex(meta)
        : contentType === "RICH"
        ? extractRich(meta)
        : null,
      durationMs: meta.DURATION ? Number(meta.DURATION) : null,
      needsMedia: contentType === "IMAGE" || contentType === "VIDEO" ||
        contentType === "STICKER" || contentType === "AUDIO",
    };
  }
}

async function hydrateMedia(
  messages: Json[],
  chatMid: string,
  opts: { isolated?: boolean } = {},
) {
  if (!client || !stdoutAlive) return;
  // Live listen hydrates must not bump the chat epoch — a concurrent fetch would
  // cancel the download and leave the bubble stuck until restart.
  const isolated = !!opts.isolated;
  const epoch = isolated ? -1 : bumpMediaEpoch(chatMid);
  const epochOk = () => isolated || mediaEpoch.get(chatMid) === epoch;
  const gen = workGen;
  const pending = messages
    .filter((m) => m.needsMedia && m.id)
    .slice()
    .reverse(); // newest first
  if (!pending.length) return;

  const first = pending.slice(0, MEDIA_FIRST_BATCH);
  const rest = pending.slice(MEDIA_FIRST_BATCH);

  const failOne = (id: string) => {
    if (!stdoutAlive || workGen !== gen) return;
    if (!epochOk()) return;
    emitEvent("media_failed", { chatMid, messageId: id });
  };

  const work = async (m: Json) => {
    if (!client || !stdoutAlive || workGen !== gen) return;
    if (!epochOk()) return;
    try {
      const id = String(m.id);
      const ct = normType(m.contentType);
      let path: string | null = null;

      if (ct === "STICKER") {
        const stkId = String(m.stickerId || "");
        if (!stkId) {
          failOne(id);
          return;
        }
        if (!epochOk()) return;
        path = await stickers.ensureImage(stkId);
        if (path) {
          emitEvent("media_ready", { chatMid, messageId: id, imagePath: path });
        } else {
          failOne(id);
        }
        return;
      }

      if (ct === "AUDIO") {
        let audioPath: string | null = null;
        for (const ext of ["m4a", "mp3", "aac", "ogg"]) {
          const p = mediaDest(id, ext);
          if (await isValidAudioFile(p)) {
            audioPath = p;
            break;
          }
          try {
            await Deno.remove(p);
          } catch { /* ignore */ }
        }
        if (!audioPath) {
          const got = await downloadAudioBytes(id, chatMid);
          if (got) {
            const ext = got.mime.includes("mpeg") || got.mime.includes("mp3")
              ? "mp3"
              : got.mime.includes("aac")
              ? "aac"
              : got.mime.includes("ogg")
              ? "ogg"
              : "m4a";
            const dest = mediaDest(id, ext);
            await Deno.writeFile(dest, got.buf);
            if (await isValidAudioFile(dest)) audioPath = dest;
            else {
              try {
                await Deno.remove(dest);
              } catch { /* ignore */ }
            }
          }
        }
        if (audioPath) {
          m.audioPath = audioPath;
          m.needsMedia = false;
          const cached = msgCache.get(chatMid);
          if (cached) {
            const row = cached.messages.find((x) => String(x.id) === id);
            if (row) {
              row.audioPath = audioPath;
              row.needsMedia = false;
            }
          }
          emitEvent("media_ready", {
            chatMid,
            messageId: id,
            imagePath: null,
            audioPath,
          });
        } else {
          failOne(id);
        }
        return;
      }

      if (ct === "FILE") {
        // No bubble preview; stop retry loops.
        m.needsMedia = false;
        const cached = msgCache.get(chatMid);
        if (cached) {
          const row = cached.messages.find((x) => String(x.id) === id);
          if (row) row.needsMedia = false;
        }
        return;
      }

      path = await existingFullImage(id);

      if (!path && typeof m.imageUrl === "string" && m.imageUrl) {
        path = await cacheUrl(m.imageUrl, fullDest(id, "jpg"));
        if (path && (await isPreviewOrThumbImage(path))) {
          try {
            await Deno.copyFile(path, thumbDest(id));
            await Deno.remove(path);
          } catch { /* ignore */ }
          path = null;
        }
      }

      // OBS preview is UI-only — never write it over the full media slot.
      if (!path && client) {
        try {
          const file = await client.base.obs.downloadMessageData({
            messageId: id,
            isPreview: true,
            isSquare: false,
          });
          if (!epochOk()) return;
          const buf = new Uint8Array(await file.arrayBuffer());
          if (buf.length > 32 && isImageBytes(buf)) {
            await writeImageFile(thumbDest(id), buf);
          }
        } catch (e) {
          console.error("[hydrateMedia obs preview]", id, e);
        }
      }

      // Full original: TalkMessage.getData (E2EE-aware)
      if (!path) {
        const got = await refetchMessageData(chatMid, id, {
          allowNonImage: ct === "VIDEO",
        });
        if (got) {
          if (ct === "VIDEO") {
            path = await outgoingMedia.materializeVideoPreview(id, got.buf);
          } else if (isImageBytes(got.buf)) {
            path = await writeFullImage(id, got.buf, got.mime);
          }
        }
      }

      if (path && epochOk()) {
        // If hydrate somehow still got a preview, demote it to thumb and keep downloading.
        if (ct !== "VIDEO" && (await isPreviewOrThumbImage(path))) {
          try {
            await Deno.copyFile(path, thumbDest(id));
            if (!path.includes(".thumb.") && !path.includes(".full.")) {
              await Deno.remove(path);
            }
          } catch { /* ignore */ }
          const got = await refetchMessageData(chatMid, id, {
            allowNonImage: false,
          });
          if (got && isImageBytes(got.buf)) {
            path = await writeFullImage(id, got.buf, got.mime);
          } else {
            // Keep preview thumb rather than failing the bubble.
            path = await existingImage(thumbDest(id));
          }
        }
      }

      if (path && epochOk()) {
        const uiPath = await uiMediaPath(id, path);
        m.imagePath = uiPath || path;
        m.needsMedia = false;
        // Keep full-resolution path for viewer/download (ui path may be a thumb).
        if (ct === "VIDEO") {
          const vpath = await existingFile(mediaDest(id, "mp4"));
          if (vpath) m.filePath = vpath;
        } else {
          m.filePath = path.includes(".thumb.") ? null : path;
        }
        const cached = msgCache.get(chatMid);
        if (cached) {
          const row = cached.messages.find((x) => String(x.id) === id);
          if (row) {
            row.imagePath = m.imagePath;
            row.needsMedia = false;
            if (m.filePath) row.filePath = m.filePath;
          }
        }
        emitEvent("media_ready", {
          chatMid,
          messageId: id,
          imagePath: m.imagePath,
          filePath: m.filePath ?? (ct === "VIDEO" ? null : path),
        });
        await sleep(30);
      } else if (epochOk()) {
        // Still show thumb in UI if we have one; mark failed only when nothing.
        const thumb = await existingImage(thumbDest(id));
        if (thumb) {
          m.imagePath = thumb;
          m.needsMedia = false;
          emitEvent("media_ready", {
            chatMid,
            messageId: id,
            imagePath: thumb,
            filePath: null,
          });
        } else {
          failOne(id);
        }
      }
    } catch (e) {
      console.error("[hydrateMedia worker]", e);
      try {
        failOne(String(m.id));
      } catch { /* ignore */ }
    }
  };

  await mapPool(first, MEDIA_CONCURRENCY, (m) => work(m));
  if (!epochOk()) return;
  await sleep(120);
  await mapPool(rest, MEDIA_CONCURRENCY, (m) => work(m));
}

async function hydratePreviews(
  chats: ChatRow[],
  lastMessages?: Map<string, unknown>,
) {
  if (!client || !stdoutAlive) return;
  const gen = workGen;
  const L = previewLang();
  const placeholder = (p: string) =>
    !p || p === "Tap to open" || p === L.tap ||
    // An earlier undecryptable message; worth one more try when the box
    // already handed us the message (no extra request).
    p === `${L.you}: ${L.message}` || p === `${L.they}: ${L.message}`;
  const missing = chats.filter((c) => {
    if (c.lastActivity <= 0) return false;
    const last = lastMessages?.get(c.mid) as Json | undefined;
    if (!last) {
      return !c.preview || c.preview === "Tap to open" || c.preview === L.tap;
    }
    // Refresh the old call-history placeholder using the message already in
    // the box, without an extra request or rewriting ordinary chat text.
    return placeholder(c.preview) ||
      (normType(last.contentType) === "CALL" &&
        /\bCall History\s*:|\[CALL\]$/i.test(c.preview));
  });

  const setPreview = (c: ChatRow, preview: string) => {
    c.preview = preview;
    if (chatCache) {
      const row = chatCache.chats.find((x) => x.mid === c.mid);
      if (row) row.preview = preview;
    }
    emitEvent("chat_preview", {
      mid: c.mid,
      preview,
      lastActivity: c.lastActivity,
    });
  };

  // Boxes from getMessageBoxes already carry their last message: decode
  // those directly (only an uncached E2EE key may cost a request).
  const fromBox = missing.filter((c) => lastMessages?.has(c.mid));
  await mapPool(fromBox, PREVIEW_CONCURRENCY, async (c) => {
    if (!client || !stdoutAlive || workGen !== gen) return;
    try {
      const summary = await summarizeRawMessage(
        lastMessages!.get(c.mid) as Parameters<typeof summarizeRawMessage>[0],
        { withMedia: false },
      );
      if (workGen !== gen || !stdoutAlive) return;
      setPreview(c, previewLine(summary));
    } catch (e) {
      console.error("[hydratePreviews box]", c.mid, e);
    }
  });

  const need = missing.filter((c) => !lastMessages?.has(c.mid)).slice(
    0,
    PREVIEW_TOP,
  );
  if (!need.length) {
    if (fromBox.length) await saveChatCacheQuietly();
    return;
  }

  // Refresh missing cursors with ONE getMessageBoxes call for the whole batch
  // (previously each chat without a cursor issued its own identical call).
  if (need.some((c) => !boxCursor.has(c.mid))) {
    try {
      const boxes = await client.base.talk.getMessageBoxes({
        messageBoxListRequest: {},
      });
      if (!client || workGen !== gen) return;
      for (const box of boxes.messageBoxes ?? []) {
        const mid = String(box.id ?? "");
        storeBoxCursor(mid, box.lastDeliveredMessageId);
      }
    } catch (e) {
      console.error("[hydratePreviews boxes]", e);
    }
  }

  await mapPool(need, PREVIEW_CONCURRENCY, async (c) => {
    if (!client || !stdoutAlive || workGen !== gen) return;
    try {
      const cursor = boxCursor.get(c.mid);
      if (!cursor) return;

      const messages = await client.base.talk.getPreviousMessagesV2WithRequest({
        request: {
          messageBoxId: c.mid,
          endMessageId: {
            messageId: cursor.messageId,
            deliveredTime: cursor.deliveredTime,
          },
          messagesCount: 1,
        },
      });
      if (!client || workGen !== gen || !stdoutAlive) return;
      const raw = messages?.[messages.length - 1] ?? messages?.[0];
      if (!raw) {
        // Nothing retrievable (e.g. LINE system notices): say so instead of
        // leaving the row on "loading" forever.
        setPreview(c, L.empty);
        return;
      }
      const summary = await summarizeRawMessage(raw, { withMedia: false });
      if (workGen !== gen || !stdoutAlive) return;
      setPreview(c, previewLine(summary));
    } catch (e) {
      console.error("[hydratePreviews]", c.mid, e);
      if (!c.preview) setPreview(c, L.tap);
    }
  });

  await saveChatCacheQuietly();
}

async function saveChatCacheQuietly() {
  if (!chatCache) return;
  try {
    await atomicWriteJson(chatCachePath, chatCache);
  } catch (error) {
    console.error("[chat-preview-cache]", error);
  }
}

async function buildFriendsList(): Promise<ChatRow[]> {
  const friends: ChatRow[] = [];
  for (const [mid, info] of contactIndex) {
    // Users / bots / OA use u… mids; skip groups (c…) and rooms (r…).
    if (!mid.startsWith("u")) continue;
    if (friendMids && !friendMids.has(mid)) continue;
    friends.push({
      mid,
      name: info.name || mid,
      kind: info.kind || "dm",
      picturePath: info.picturePath,
      avatarPath: await existingFile(join(avatarDir, `${mid}.jpg`)),
      lastActivity: 0,
      unread: 0,
      preview: "",
      muted: !!info.muted,
    });
  }
  friends.sort((a, b) =>
    a.name.localeCompare(b.name) || a.mid.localeCompare(b.mid)
  );
  return friends;
}

async function doListFriends(id: number | string | null, force = false) {
  if (!client) {
    fail(id, "not_logged_in");
    return;
  }
  await refreshCachePolicy();
  try {
    await loadDiskContacts();
    const cached = await buildFriendsList();
    const stale = force ||
      contactIndex.size === 0 ||
      !friendMids ||
      Date.now() - contactsAt >= cachePolicy().contactsRefresh;

    // Stale-while-revalidate: show disk/memory cache immediately.
    if (cached.length > 0) {
      ok(id, { friends: cached, count: cached.length, cached: true });
      hydrateAvatars(cached);
      if (stale) {
        refreshContactIndex(force).then(async () => {
          const friends = await buildFriendsList();
          emitEvent("friends_updated", { friends, count: friends.length });
          hydrateAvatars(friends);
        }).catch((e) => console.error("[friends refresh]", e));
      }
      return;
    }

    await refreshContactIndex(true);
    const friends = await buildFriendsList();
    ok(id, { friends, count: friends.length, cached: false });
    hydrateAvatars(friends);
  } catch (e) {
    fail(id, e instanceof Error ? e.message : String(e));
  }
}

/** The last person found, so adding them needs no second lookup. */
let foundFriend: {
  mid: string;
  by: FriendSearchBy;
  query: string;
  info: { name: string; picturePath: string | null; kind: string };
} | null = null;

async function searchFriend(id: number | string | null, params: Json) {
  if (!client) {
    fail(id, "not_logged_in");
    return;
  }
  const by: FriendSearchBy = params.by === "phone" ? "phone" : "id";
  try {
    const { query, contact } = await findFriend(
      client.base,
      by,
      String(params.query ?? ""),
      String(params.countryCode ?? ""),
    );
    const mid = contact.mid;
    const picturePath = contact.picturePath || null;
    const kind = contactKind(mid, contact, contactIndex.get(mid)?.kind);
    const name = contactName(contact, mid);
    foundFriend = { mid, by, query, info: { name, picturePath, kind } };
    let avatarPath: string | null = null;
    try {
      avatarPath = await avatarPathFor(mid, picturePath);
    } catch { /* no avatar */ }
    ok(id, {
      mid,
      name,
      statusMessage: contact.statusMessage ?? "",
      avatarPath,
      kind,
      relation: relationOf(contact, myMid()),
    });
  } catch (e) {
    const code = friendErrorCode(e);
    // Never log who was searched for.
    console.error(`[friend search] by ${by}: ${code}`);
    fail(id, code);
  }
}

async function addFriend(id: number | string | null, params: Json) {
  if (!client) {
    fail(id, "not_logged_in");
    return;
  }
  const found = foundFriend;
  if (!found || found.mid !== params.mid) {
    fail(id, "friend_search_again");
    return;
  }
  const { mid, by, query, info } = found;
  try {
    await addFoundFriend(client.base, by, mid, query);
  } catch (e) {
    const code = friendErrorCode(e);
    console.error(`[friend add] by ${by}: ${code}`);
    fail(id, code);
    return;
  }
  contactIndex.set(mid, {
    ...info,
    muted: contactIndex.get(mid)?.muted ?? false,
  });
  friendMids?.add(mid);
  await saveDiskContacts();
  ok(id, { mid });
  const friends = await buildFriendsList();
  emitEvent("friends_updated", { friends, count: friends.length });
}

async function hydrateAvatars(chats: ChatRow[]) {
  const need = chats.filter((c) => c.picturePath && !c.avatarPath);
  await mapPool(need, AVATAR_CONCURRENCY, async (c) => {
    const path = await avatarPathFor(c.mid, c.picturePath);
    if (!path) return;
    c.avatarPath = path;
    if (chatCache) {
      const row = chatCache.chats.find((x) => x.mid === c.mid);
      if (row) row.avatarPath = path;
    }
    emitEvent("avatar_ready", { mid: c.mid, avatarPath: path });
  });
  if (chatCache) {
    try {
      await atomicWriteJson(chatCachePath, chatCache);
    } catch (error) {
      console.error("[chat-avatar-cache]", error);
    }
  }
}

function touchChatPreviewFromMessage(message: Json) {
  void upsertChatFromMessage(message);
}

async function resolveContactInfo(mid: string): Promise<{
  name: string;
  picturePath: string | null;
  kind: string;
  muted: boolean;
}> {
  const cached = contactIndex.get(mid);
  if (cached?.name && cached.name !== mid) return cached;
  if (!client) {
    return cached ?? {
      name: mid,
      picturePath: null,
      kind: contactKind(mid),
      muted: false,
    };
  }
  if (isGroupMid(mid)) {
    try {
      const chat = await client.getChat(mid);
      const raw = chat.raw as unknown as { picturePath?: string };
      const info = {
        name: chat.name || mid,
        picturePath: raw?.picturePath ?? null,
        kind: "group",
        muted: cached?.muted ?? false,
      };
      if (info.name !== mid) {
        contactIndex.set(mid, info);
        await saveDiskContacts();
      }
      return info;
    } catch {
      return cached ??
        { name: mid, picturePath: null, kind: "group", muted: false };
    }
  }
  try {
    const c = await client.base.talk.getContact({ mid });
    const info = {
      name: contactName(c, mid),
      picturePath: c.picturePath ?? null,
      kind: contactKind(mid, c, cached?.kind),
      muted: !!(c as { notificationDisabled?: boolean }).notificationDisabled,
    };
    contactIndex.set(mid, info);
    await saveDiskContacts();
    return info;
  } catch {
    return cached ?? {
      name: mid,
      picturePath: null,
      kind: contactKind(mid),
      muted: false,
    };
  }
}

async function upsertChatFromMessage(message: Json) {
  // Group/room messages belong to the group (`to`), not the sender.
  const to = String(message.to ?? "");
  const peer = isGroupMid(to) || message.mine ? to : String(message.from);
  if (!peer) return;
  const preview = previewLine(message);
  const activity = Number(message.createdTime ?? 0);

  let row = chatCache?.chats.find((x) => x.mid === peer);
  let created = false;
  if (!row) {
    const info = await resolveContactInfo(peer);
    row = {
      mid: peer,
      name: info.name,
      kind: info.kind,
      picturePath: info.picturePath,
      avatarPath: await existingFile(join(avatarDir, `${peer}.jpg`)),
      lastActivity: activity,
      unread: 0,
      preview,
    };
    created = true;
  } else {
    row.preview = preview;
    if (activity > row.lastActivity) row.lastActivity = activity;
    if (!row.name || row.name === peer) {
      const info = await resolveContactInfo(peer);
      row.name = info.name;
      row.kind = info.kind || row.kind;
      row.picturePath = info.picturePath ?? row.picturePath ?? null;
    }
  }

  // Before the list is loaded there is nothing to add to. Starting one with
  // only this chat replaced the saved list of every chat with a single row.
  if (chatCache) {
    chatCache.chats = [row, ...chatCache.chats.filter((c) => c.mid !== peer)];
    chatCache.at = Date.now();
    try {
      await atomicWriteJson(chatCachePath, chatCache);
    } catch (error) {
      console.error("[chat-message-cache]", peer, error);
    }
  }

  emitEvent("chat_upsert", { chat: row, created });
  emitEvent("chat_preview", { mid: peer, preview, lastActivity: activity });
  if (row.picturePath && !row.avatarPath) {
    hydrateAvatars([row]);
  }
}

const MID_RE = /^[ucr][0-9a-f]{32}$/;

/**
 * Profile card data for one user: name (and the original name when we set a
 * nickname), status message and avatar. One request per user per 10 min.
 * Based on WindyWin/Line-GTK's user profiles (TangerineNightmare/line-gtk-super).
 */
const profileCache = new Map<string, { at: number; profile: Json }>();
async function userProfile(id: number | string | null, mid: string) {
  if (!client) {
    fail(id, "not_logged_in");
    return;
  }
  if (!/^u[0-9a-f]{32}$/.test(mid)) {
    fail(id, "invalid_user");
    return;
  }
  const hit = profileCache.get(mid);
  if (hit && Date.now() - hit.at < 10 * 60_000) {
    ok(id, hit.profile);
    return;
  }
  try {
    const text = (v: unknown) => (typeof v === "string" ? v.trim() : "");
    let profile: Json;
    if (mid === myMid()) {
      const me = await client.getMyProfile();
      const raw = me as unknown as Record<string, unknown>;
      profile = {
        mid,
        name: text(raw.displayName) || mid,
        originalName: "",
        statusMessage: text(raw.statusMessage),
        picturePath: picturePathOf(raw),
        self: true,
      };
    } else {
      const c = await client.base.talk.getContact({ mid });
      const nickname = text(c.displayNameOverridden);
      profile = {
        mid,
        name: nickname || text(c.displayName) || mid,
        originalName: nickname ? text(c.displayName) : "",
        statusMessage: text(c.statusMessage),
        picturePath: c.picturePath ?? null,
        self: false,
      };
    }
    let avatarPath: string | null = null;
    try {
      avatarPath = await avatarPathFor(mid, profile.picturePath as string);
    } catch { /* no avatar */ }
    profile = { ...profile, avatarPath };
    profileCache.set(mid, { at: Date.now(), profile });
    ok(id, profile);
  } catch (e) {
    fail(id, e instanceof Error ? e.message : String(e));
  }
}

/**
 * A message was unsent: DESTROY_MESSAGE when we unsent it (from any of our
 * devices), NOTIFIED_DESTROY_MESSAGE when someone else did. LINE puts the
 * chat and the message id in the op params; the order is not documented,
 * so pick them by shape and fall back to the message caches for the chat.
 * Drops the message from the caches and tells the UI.
 */
async function messageDestroyed(
  op: { type: string; params: string[]; silent?: boolean },
) {
  const me = myMid();
  const messageId = op.params.find((p) => /^\d{10,}$/.test(p)) ?? "";
  if (!messageId) {
    console.error("[unsend] no message id in", op.type);
    return;
  }
  const mids = op.params.filter((p) => MID_RE.test(p) && p !== me);
  let chatMid = mids.find((p) => !p.startsWith("u")) ?? mids[0] ?? "";
  let from = "";
  const holds = (list?: Json[] | null) =>
    list?.find((m) => String(m.id) === messageId);
  for (const [mid, entry] of msgCache) {
    const hit = holds(entry.messages);
    if (hit && (!chatMid || mid === chatMid)) {
      chatMid = mid;
      from = String(hit.from ?? "");
      break;
    }
  }
  if (chatMid) {
    const disk = await loadDiskMessages(chatMid);
    const hit = holds(disk);
    if (hit) {
      from ||= String(hit.from ?? "");
      // Keep it as unsent, the way the server's history now returns it.
      await saveDiskMessages(
        chatMid,
        disk!.map((m) =>
          String(m.id) === messageId
            ? {
              ...m,
              text: "",
              segments: null,
              unsent: true,
              silentlyUnsent: op.silent === true,
            }
            : m
        ),
      );
    }
    // Also bumps the generation, so a history fetch already in flight
    // doesn't cache the list that still has this message.
    msgCache.delete(chatMid);
  }
  const mine = op.type === "DESTROY_MESSAGE" || (!!from && from === me);
  const wasLast = !!chatMid &&
    String(boxCursor.get(chatMid)?.messageId ?? "") === messageId;
  console.error(
    "[unsend]",
    op.type,
    chatMid.slice(0, 8) || "?",
    mine ? "mine" : "theirs",
    wasLast ? "last" : "",
  );
  emitEvent("message_unsent", {
    chatMid,
    messageId,
    mine,
    from,
    wasLast,
    silent: op.silent === true,
  });
}

/**
 * A contact changed (profile update, friend added): refresh the name and
 * picture of its chat row. Never creates a row or reorders the list; the
 * LINE apps only show a chat once there are messages, and a profile change
 * is not chat activity.
 */
async function upsertChatFromContact(mid: string) {
  if (!mid || (!mid.startsWith("u") && !mid.startsWith("c"))) return;
  const row = chatCache?.chats.find((x) => x.mid === mid);
  if (!row) return;
  const info = await resolveContactInfo(mid);
  row.name = info.name || row.name;
  row.kind = info.kind || row.kind;
  row.picturePath = info.picturePath ?? row.picturePath ?? null;
  try {
    await atomicWriteJson(chatCachePath, chatCache);
  } catch (error) {
    console.error("[chat-contact-cache]", mid, error);
  }
  emitEvent("chat_upsert", { chat: row, created: false });
  if (row.picturePath && !row.avatarPath) hydrateAvatars([row]);
}

/**
 * Hydrate media for a just-received TalkMessage using tm.getData() directly.
 * refetchMessageData() walks recent history and often misses the brand-new id.
 */
async function hydrateLiveMedia(
  tm: TalkMessage,
  message: Json,
  chatMid: string,
) {
  if (!client || !stdoutAlive) return;
  const id = String(message.id ?? "");
  const ct = normType(message.contentType);
  if (!id) return;

  if (ct === "STICKER" || ct === "AUDIO" || ct === "FILE") {
    await hydrateMedia([message], chatMid, { isolated: true });
    return;
  }

  const fail = () => {
    if (!stdoutAlive) return;
    emitEvent("media_failed", { chatMid, messageId: id });
  };

  try {
    let path = await existingFullImage(id);

    if (!path) {
      try {
        const blob = await tm.getData(false);
        const buf = new Uint8Array(await blob.arrayBuffer());
        if (ct === "VIDEO") {
          path = await outgoingMedia.materializeVideoPreview(id, buf);
        } else if (isImageBytes(buf)) {
          path = await writeFullImage(id, buf, blob.type || "");
        } else if (buf.length > 1024) {
          // Some video payloads lack an image magic header.
          path = await outgoingMedia.materializeVideoPreview(id, buf);
        }
      } catch (e) {
        console.error("[hydrateLive getData]", id, e);
      }
    }

    if (!path && typeof message.imageUrl === "string" && message.imageUrl) {
      path = await cacheUrl(String(message.imageUrl), fullDest(id, "jpg"));
      if (path && (await isPreviewOrThumbImage(path))) {
        try {
          await Deno.copyFile(path, thumbDest(id));
          await Deno.remove(path);
        } catch { /* ignore */ }
        path = null;
      }
    }

    if (!path && client) {
      try {
        const file = await client.base.obs.downloadMessageData({
          messageId: id,
          isPreview: true,
          isSquare: false,
        });
        const buf = new Uint8Array(await file.arrayBuffer());
        if (buf.length > 32 && isImageBytes(buf)) {
          await writeImageFile(thumbDest(id), buf);
        }
      } catch (e) {
        console.error("[hydrateLive obs preview]", id, e);
      }
    }

    if (!path) {
      const got = await refetchMessageData(chatMid, id, {
        allowNonImage: ct === "VIDEO",
      });
      if (got) {
        if (ct === "VIDEO") {
          path = await outgoingMedia.materializeVideoPreview(id, got.buf);
        } else if (isImageBytes(got.buf)) {
          path = await writeFullImage(id, got.buf, got.mime);
        }
      }
    }

    if (!path) {
      path = await existingImage(thumbDest(id));
    }

    if (!path) {
      fail();
      return;
    }

    const uiPath = await uiMediaPath(id, path);
    const imagePath = uiPath || path;
    let filePath: string | null = null;
    if (ct === "VIDEO") {
      filePath = await existingFile(mediaDest(id, "mp4"));
    } else if (!path.includes(".thumb.")) {
      filePath = path;
    }

    message.imagePath = imagePath;
    message.needsMedia = false;
    if (filePath) message.filePath = filePath;

    const cached = msgCache.get(chatMid);
    if (cached) {
      const row = cached.messages.find((x) => String(x.id) === id);
      if (row) {
        row.imagePath = imagePath;
        row.needsMedia = false;
        if (filePath) row.filePath = filePath;
      }
    }

    emitEvent("media_ready", {
      chatMid,
      messageId: id,
      imagePath,
      filePath,
    });
  } catch (e) {
    console.error("[hydrateLiveMedia]", id, e);
    fail();
  }
}

function sentMessagePayload(
  sent:
    | { id?: unknown; createdTime?: unknown; contentType?: unknown }
    | null
    | undefined,
  chatMid: string,
  text: string,
): Json {
  return {
    id: String(sent?.id ?? Date.now()),
    text,
    from: myMid(),
    to: chatMid,
    mine: true,
    createdTime: Number(sent?.createdTime ?? Date.now()),
    contentType: normType(sent?.contentType ?? "NONE"),
    imagePath: null,
    imageUrl: null,
    audioPath: null,
    stickerId: null,
    stickerPackageId: null,
    flex: null,
    durationMs: null,
    needsMedia: false,
  };
}

async function handle(req: Json) {
  const id = (req.id as number | string | null) ?? null;
  const method = String(req.method ?? "");
  const params = (req.params ?? {}) as Json;

  try {
    switch (method) {
      case "ping":
        ok(id, { pong: true, version: "0.2.0" });
        break;
      case "login_qr":
        await commands.loginQr(id);
        break;
      case "login_token":
        await commands.loginToken(id, params.token as string | undefined);
        break;
      case "list_chats":
        await commands.listChats(id, !!params.force);
        break;
      case "react": {
        const messageId = String(params.messageId ?? "");
        const kind = params.kind == null ? null : predefined(params.kind);
        if (!client || !/^\d+$/.test(messageId)) {
          fail(id, "reaction_invalid_message");
          break;
        }
        if (params.kind != null && !kind) {
          fail(id, "reaction_invalid_kind");
          break;
        }
        try {
          const reqSeq = await client.base.getReqseq();
          if (kind) {
            await client.base.talk.react({
              id: BigInt(messageId),
              reaction: kind,
              reqSeq,
            });
          } else {
            await client.base.talk.cancelReaction({
              cancelReactionRequest: { reqSeq, messageId: BigInt(messageId) },
            });
          }
          ok(id, { messageId, kind });
          // Show it now; the SEND_REACTION push echo sets the same state.
          emitEvent("reaction", {
            chatMid: String(params.chatMid ?? ""),
            messageId,
            from: myMid(),
            kind,
          });
        } catch (e) {
          fail(id, e instanceof Error ? e.message : String(e));
        }
        break;
      }
      case "user_profile":
        await userProfile(id, String(params.mid ?? ""));
        break;
      case "mention_members":
        await commands.mentionMembers(id, String(params.chatMid ?? ""));
        break;
      case "fetch_older_messages":
        await commands.fetchOlder(
          id,
          String(params.chatMid ?? ""),
          String(params.beforeId ?? ""),
          Number(params.beforeTime ?? 0),
          params.limit,
          params.hydrate !== false,
        );
        break;
      case "fetch_messages":
        await commands.fetchMessages(
          id,
          String(params.chatMid ?? ""),
          Number(params.limit ?? 50),
          !!params.force,
        );
        void emitReadState(String(params.chatMid ?? ""));
        break;
      case "send_message":
        await commands.sendMessage(
          id,
          String(params.chatMid ?? ""),
          String(params.text ?? ""),
          String(params.replyTo ?? ""),
          params.mentions,
        );
        break;
      case "send_audio":
        await outgoingMedia.sendAudio(
          id,
          String(params.chatMid ?? ""),
          String(params.filePath ?? ""),
          params.durationMs != null ? Number(params.durationMs) : undefined,
        );
        break;
      case "send_media":
        await outgoingMedia.sendMedia(
          id,
          String(params.chatMid ?? ""),
          String(params.filePath ?? ""),
          typeof params.oType === "string" ? params.oType : "auto",
          params.durationMs != null ? Number(params.durationMs) : undefined,
        );
        break;
      case "download_media":
        await outgoingMedia.downloadMedia(
          id,
          String(params.chatMid ?? ""),
          String(params.messageId ?? ""),
        );
        break;
      case "send_sticker":
        await stickers.send(
          id,
          String(params.chatMid ?? ""),
          String(params.stickerId ?? ""),
          String(params.packageId ?? params.stickerPackageId ?? ""),
          typeof params.version === "string" ? params.version : undefined,
        );
        break;
      case "browse_chat": {
        if (!client) {
          fail(id, "not_logged_in");
          break;
        }
        const active = client;
        const page = await browseChat(active.base, params, mediaDir).catch(
          (e) => {
            logLibraryFailure(String(params.kind), e);
            throw e;
          },
        );
        if (active === client) ok(id, page);
        else fail(id, "session_changed");
        break;
      }
      case "flex_image": {
        const path = await cacheFlexImage(params.url);
        ok(id, { path });
        break;
      }
      case "link_preview": {
        const url = String(params.url ?? "");
        ok(id, { queued: true });
        void richText.linkPreview(url).then((p) => {
          if (stdoutAlive) emitEvent("link_preview", p);
        });
        break;
      }
      case "reconnect":
        // Called after resume / network change: pooled connections are dead.
        // Fail what still waits on them and forget the merged requests, so
        // the refresh that follows really goes out again.
        resetLineConnections(true);
        inFlight.clear();
        listener.reconnect();
        ok(id, {});
        break;
      case "list_stickers":
        await stickers.list(id);
        break;
      case "unsend_message": {
        const messageId = String(params.messageId ?? "");
        const chatMid = String(params.chatMid ?? "");
        if (!client) {
          fail(id, "not_logged_in");
          break;
        }
        if (!/^\d{10,}$/.test(messageId)) {
          fail(id, "invalid_message_id");
          break;
        }
        try {
          await client.base.talk.unsendMessage({ messageId });
          ok(id, { messageId });
          // Update right away; the DESTROY_MESSAGE push echo is a no-op then.
          await messageDestroyed({
            type: "DESTROY_MESSAGE",
            params: [chatMid, messageId, ""],
          });
        } catch (e) {
          fail(id, e instanceof Error ? e.message : String(e));
        }
        break;
      }
      case "mark_read":
        await commands.markRead(
          id,
          String(params.chatMid ?? ""),
          String(params.lastMessageId ?? ""),
        );
        break;
      case "call_start":
        calls.setCallAudioDevices(
          typeof params.audioInput === "string" ? params.audioInput : undefined,
          typeof params.audioOutput === "string"
            ? params.audioOutput
            : undefined,
        );
        calls.setCallGains(params.micGain, params.spkGain);
        await calls.doCallStart(id, String(params.mid ?? params.chatMid ?? ""));
        break;
      case "call_answer":
        calls.setCallAudioDevices(
          typeof params.audioInput === "string" ? params.audioInput : undefined,
          typeof params.audioOutput === "string"
            ? params.audioOutput
            : undefined,
        );
        calls.setCallGains(params.micGain, params.spkGain);
        await calls.doCallAnswer(id);
        break;
      case "call_decline":
        await calls.doCallDecline(id);
        break;
      case "call_end":
        await calls.doCallEnd(id);
        break;
      case "call_set_audio": {
        ok(id, calls.updateCallAudio(params));
        break;
      }
      case "send_postback": {
        if (!client) {
          fail(id, "not_logged_in");
          break;
        }
        const chatMid = String(params.chatMid ?? "");
        const messageId = String(params.messageId ?? "");
        const data = String(params.data ?? "");
        const uri = params.uri != null ? String(params.uri) : "";
        try {
          await client.base.talk.sendPostback({
            request: {
              messageId,
              url: uri || `line://postback?data=${encodeURIComponent(data)}`,
              chatMID: chatMid,
              originMID: myMid(),
            },
          });
          ok(id, { sent: true });
        } catch (e) {
          // Fallback: send the data/label as a normal chat message.
          try {
            const text = data || uri || "OK";
            try {
              const chat = await client!.getChat(chatMid);
              await chat.sendMessage(text);
            } catch {
              await client!.base.talk.sendMessage({
                to: chatMid,
                text,
                e2ee: true,
              });
            }
            msgCache.delete(chatMid);
            ok(id, { sent: true, fallback: "message" });
          } catch {
            fail(id, e instanceof Error ? e.message : String(e));
          }
        }
        break;
      }
      case "clear_cache": {
        const kind = String(params.kind ?? "all");
        const wipe = async (dir: string) => {
          try {
            for await (const e of Deno.readDir(dir)) {
              if (e.isFile) {
                try {
                  await Deno.remove(join(dir, e.name));
                } catch { /* ignore */ }
              }
            }
          } catch { /* ignore */ }
        };
        if (kind === "media" || kind === "all") {
          await wipe(mediaDir);
          await wipe(join(mediaDir, "share"));
        }
        if (kind === "stickers" || kind === "all") {
          await wipe(stickerDir);
          await wipe(join(cacheDir, "sticons"));
        }
        if (kind === "link_previews" || kind === "all") {
          await wipe(join(cacheDir, "link-previews"));
        }
        if (kind === "avatars" || kind === "all") await wipe(avatarDir);
        if (kind === "messages" || kind === "all") await wipe(msgDiskDir);
        if (kind === "chats" || kind === "all") {
          try {
            await Deno.remove(chatCachePath);
          } catch { /* ignore */ }
          try {
            await Deno.remove(contactCachePath);
          } catch { /* ignore */ }
          chatCache = null;
          contactIndex.clear();
          friendMids = null;
          contactsAt = 0;
        }
        if (kind === "messages" || kind === "all") msgCache.clear();
        ok(id, { cleared: kind });
        break;
      }
      case "list_friends": {
        await doListFriends(id, !!params.force);
        break;
      }
      case "search_friend": {
        await searchFriend(id, params);
        break;
      }
      case "add_friend": {
        await addFriend(id, params);
        break;
      }
      case "mute_chat": {
        if (!client) {
          fail(id, "not_logged_in");
          break;
        }
        const mid = String(params.mid ?? params.chatMid ?? "");
        const muted = !!params.muted;
        if (!mid.startsWith("u")) {
          fail(id, "mute_dm_only");
          break;
        }
        try {
          await client.base.talk.updateContactSetting({
            reqSeq: await client.base.getReqseq(),
            mid,
            flag: "CONTACT_SETTING_NOTIFICATION_DISABLE",
            value: muted ? "true" : "false",
          });
          const cur = contactIndex.get(mid);
          if (cur) cur.muted = muted;
          else {
            contactIndex.set(mid, {
              name: mid,
              picturePath: null,
              kind: "dm",
              muted,
            });
          }
          await saveDiskContacts();
          if (chatCache) {
            const row = chatCache.chats.find((c) => c.mid === mid);
            if (row) row.muted = muted;
          }
          emitEvent("chat_mute", { mid, muted });
          ok(id, { mid, muted });
        } catch (e) {
          fail(id, e instanceof Error ? e.message : String(e));
        }
        break;
      }
      case "logout":
        cancelBackgroundWork();
        stickers.resetOwnedCache();
        try {
          await clearAuth();
        } catch { /* ignore */ }
        listener.stop();
        client = null;
        listening = false;
        chatCache = null;
        msgCache.clear();
        ok(id, {});
        break;
      default:
        fail(id, `unknown_method:${method}`);
    }
  } catch (e) {
    fail(id, e instanceof Error ? e.message : String(e));
  }
}

await stickers.loadIndex();
await loadDiskContacts();

const bootAuth = await loadAuth();
const bootDevice = await loadAuthDevice();
const needsAndroidRelogin = !!bootAuth && bootDevice === "DESKTOPWIN";

emitEvent("ready", {
  dataDir,
  sidecar: fromFileUrl(import.meta.url),
  hasAuth: !!bootAuth && !needsAndroidRelogin,
  device: needsAndroidRelogin ? "" : bootDevice,
});

// Legacy DESKTOPWIN tokens cannot do reliable PLANET calls (docs require ANDROID*).
if (needsAndroidRelogin) {
  console.error(
    "[auth] DESKTOPWIN session detected — clearing auth. Re-scan QR for ANDROIDSECONDARY (required for voice calls per linejs docs).",
  );
  await clearAuth();
  emitEvent("session_failed", {
    error: "relogin_android_required",
  });
} else if (bootAuth) {
  try {
    const storage = await openProtocolStorage(storagePath);
    const device = bootDevice === "ANDROID" || bootDevice === "ANDROIDSECONDARY"
      ? bootDevice
      : "ANDROIDSECONDARY";
    // Starting right after login or resume, the network may not be up yet;
    // retry for about a minute before sending the user to the login screen.
    client = await restoreWithRetry(
      () =>
        loginWithAuthToken(bootAuth, {
          device,
          version: LINE_VERSION,
          storage,
          legy: LINE_LEGY,
          fetch: lineFetch,
        }),
      (attempt, waitMs, error) => {
        console.error(
          `[boot restore] attempt ${attempt} failed, retrying in ${waitMs} ms:`,
          error instanceof Error ? error.message : String(error),
        );
        emitEvent("listen_down", { retryInMs: waitMs });
      },
    );
    await saveAuth(client.authToken, device);
    const restored = client;
    persistRefreshedTokens(
      restored,
      () => client === restored,
      (token) => saveAuth(token, device),
    );
    const profile = await client.getMyProfile();
    patchE2eeGuards();
    listener.start();
    const payload = await myProfilePayload(profile);
    emitEvent("session", payload);
  } catch (e) {
    console.error("[boot restore]", e);
    emitEvent("session_failed", {
      error: e instanceof Error ? e.message : String(e),
    });
  }
}

const decoder = new TextDecoder();
let buf = "";
for await (const chunk of Deno.stdin.readable) {
  buf += decoder.decode(chunk, { stream: true });
  while (true) {
    const nl = buf.indexOf("\n");
    if (nl < 0) break;
    const line = buf.slice(0, nl).trim();
    buf = buf.slice(nl + 1);
    if (!line) continue;
    try {
      handle(JSON.parse(line) as Json);
    } catch (e) {
      fail(null, `bad_json:${e}`);
    }
  }
}

// stdin closes when the UI exits or crashes. The push listener and timers
// would otherwise keep this process (and its LINE session) alive as an
// orphan, so leave explicitly.
console.error("[sidecar] stdin closed, exiting");
try {
  listener.stop();
} catch { /* ignore */ }
Deno.exit(0);
