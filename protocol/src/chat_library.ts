import type { Client } from "@evex/linejs";
import { join } from "@std/path";
import { IMAGE_MAX_BYTES } from "./safe_download.ts";

type Row = Record<string, unknown>;
type Base = Client["base"];
const obj = (v: unknown): Row => v && typeof v === "object" ? v as Row : {};
const rows = (v: unknown) => Array.isArray(v) ? v.map(obj) : [];
const str = (v: unknown) =>
  typeof v === "string" || typeof v === "number" ? String(v) : "";

function result(response: unknown) {
  const r = obj(response);
  if (
    (r.code != null && !["0", "200", "SUCCESS", "OK"].includes(str(r.code))) ||
    (!r.result && !r.albums && !r.albumList && !r.feeds && !r.post)
  ) {
    throw new LibraryError(
      "service code " +
        (/^\d{1,9}$/.test(str(r.code)) ? str(r.code) : "unknown"),
    );
  }
  return obj(r.result ?? r);
}

function noteItem(entry: Row) {
  const post = obj(
    entry.post ?? (typeof entry.comment === "object" ? entry.comment : entry),
  );
  const info = obj(post.postInfo ?? post.commentInfo);
  const writer = obj(
    post.writer ?? post.userInfo ?? post.user ?? info.writer ?? entry.writer ??
      post.commentWriter,
  );
  const body = obj(post.contents);
  const attachments = [
    ...rows(body.media ?? post.media),
    ...rows(post.contentsList).map((x) => obj(x.extData)),
  ];
  return {
    id: str(info.postId ?? post.postId ?? post.commentId ?? info.commentId),
    author: str(writer.name ?? writer.displayName ?? post.displayName),
    time: Number(info.createdTime ?? post.createdTime ?? post.createTime ?? 0),
    text: str(
      body.text ?? post.text ?? post.commentText ?? info.commentText ??
        post.comment,
    ),
    images: attachments.filter((m) =>
      m.objectId && ["PHOTO", "IMAGE"].includes(str(m.type).toUpperCase())
    ).map((m) => str(m.objectId)),
  };
}

export function timelinePage(kind: string, response: unknown, cursor: string) {
  const data = result(response);
  if (kind === "post") {
    // Detail responses may wrap the same post in feed or feeds[0].
    const record = obj(
      data.feed ?? rows(data.feeds ?? data.posts ?? data)[0] ?? data,
    );
    const item = noteItem(obj(record.feed ?? record));
    if (!item.id && !item.text && !item.images.length) {
      throw new LibraryError("missing post in detail");
    }
    return { items: [item] };
  }
  const comments = kind === "comments";
  const entries = Array.isArray(data)
    ? data
    : comments
    ? data.comments ?? data.commentList ?? data.items
    : data.posts ?? data.postList ?? data.feeds ?? data.items ?? data.feedList;
  if (!Array.isArray(entries)) {
    throw new LibraryError("unexpected " + kind + " structure");
  }
  const records = rows(entries).map((r) => obj(r.feed ?? r));
  const items = records.map(noteItem);
  const tail = obj(data.nextPage ?? data.pageInfo ?? data.paging);
  const lastRow = records.at(-1);
  const last = obj(obj(lastRow?.post ?? lastRow).postInfo);
  const postId = str(tail.postId ?? last.postId);
  const time = Number(tail.updatedTime ?? last.updatedTime);
  const next = comments
    ? str(data.nextScrollId ?? data.scrollId ?? tail.scrollId)
    : postId && time
    ? JSON.stringify([postId, time])
    : "";
  return {
    items,
    next: items.length && data.hasMore !== false && next !== cursor ? next : "",
  };
}

// Chat notes are served under /ext/note/nt. The Timeline helpers in 3.6.14
// target MyHome (/mh), which can return a profile feed instead of chat notes.
const noteRoot = "/ext/note/nt/api/v57/";
const roomAlbums = "/ext/album/api/v3/albums";
const peers = new WeakMap<Base, Map<string, string>>();

class LibraryError extends Error {}
export function logLibraryFailure(stage: string, e: unknown) {
  // Never log URLs, tokens, room IDs, post text or raw server errors.
  const reason = e instanceof LibraryError
    ? e.message
    : e instanceof SyntaxError
    ? "invalid JSON"
    : e instanceof TypeError
    ? "transport or type error"
    : "request failed";
  console.warn("[library] " + stage + ": " + reason);
}

async function readRoom(
  base: Base,
  path: string,
  params: Record<string, string>,
) {
  const album = path === roomAlbums;
  const headers = new Headers(base.request.getHeader("GET"));
  if (album) {
    headers.set("x-line-channeltoken", await base.moa.getAlbumChannelToken());
    headers.set("x-line-chat-id", params.homeId);
  } else {
    await base.timeline.initTimeline();
    for (const [key, value] of Object.entries(base.timeline.timelineHeaders)) {
      if (
        value &&
        !["x-line-access", "accept-encoding"].includes(key.toLowerCase())
      ) headers.set(key, value);
    }
  }
  if (base.profile?.mid) headers.set("x-line-mid", base.profile.mid);
  headers.set("x-lhm", "GET");
  headers.set("accept", "application/json");
  headers.set("content-type", "application/json; charset=UTF-8");
  const response = await base.fetch(
    "https://" + base.endpoint + path + "?" + new URLSearchParams(params),
    {
      method: "POST",
      headers,
      body: album ? "{}" : new Uint8Array(),
      signal: AbortSignal.timeout(10000),
    },
  );
  if (!response.ok) {
    await response.body?.cancel();
    throw new LibraryError("HTTP " + response.status);
  }
  return await response.json();
}

async function sharedHome(base: Base, chat: string, refresh = false) {
  if (!chat.startsWith("u") || !base.profile?.mid) return chat;
  const cached = peers.get(base)?.get(chat);
  if (cached && !refresh) return cached;
  // Read an existing one-to-one notebook only. Never create a group on open.
  const sync = result(
    await readRoom(base, noteRoot + "otoaccount/sync.json", {
      userMid: base.profile.mid,
    }),
  );
  const map = new Map<string, string>();
  for (const row of rows(sync.updated)) {
    const peer = str(row.userMid ?? row.friendMid);
    const group = str(row.groupId ?? row.groupMid);
    if (peer && group) map.set(peer, group);
  }
  peers.set(base, map);
  return map.get(chat) || chat;
}

async function notes(
  base: Base,
  kind: string,
  chat: string,
  id: string,
  cursor: string,
) {
  const [postId, updatedTime] = kind === "notes" && cursor
    ? JSON.parse(cursor)
    : [];
  let homeId = chat;
  try {
    homeId = await sharedHome(base, chat);
  } catch (e) {
    logLibraryFailure("notebook mapping", e);
  }
  const params: Record<string, string> = { homeId };
  let path = "post/list.json";
  if (kind === "notes") {
    params.sourceType = "TALKROOM";
    if (postId) params.postId = postId;
    if (updatedTime) params.updatedTime = String(updatedTime);
  } else if (kind === "post") {
    path = "post/get.json";
    params.postId = id;
  } else {
    path = "comment/getList.json";
    params.contentId = id;
    if (cursor) params.scrollId = cursor;
  }
  try {
    return timelinePage(
      kind,
      await readRoom(base, noteRoot + path, params),
      cursor,
    );
  } catch (e) {
    logLibraryFailure(kind + " room", e);
  }
  // Never display a user's public feed as their private chat notebook.
  if (homeId.startsWith("u")) throw new LibraryError("no shared notebook");
  if (kind === "notes") {
    return timelinePage(
      kind,
      await base.timeline.listPost({ homeId, postId, updatedTime }),
      cursor,
    );
  }
  if (kind === "post") {
    return timelinePage(
      kind,
      await base.timeline.getPost({ homeId, postId: id }),
      cursor,
    );
  }
  if (
    "listComment" in base.timeline &&
    typeof base.timeline.listComment === "function"
  ) {
    return timelinePage(
      kind,
      await base.timeline.listComment({
        homeId,
        contentId: id,
        scrollId: cursor || undefined,
      }),
      cursor,
    );
  }
  throw new LibraryError("comments unavailable");
}

function albumItem(raw: Row) {
  const a = obj(raw.album ?? raw);
  const count = a.photoCount ?? a.count ?? a.totalCount;
  const cover = obj(a.cover ?? a.thumbnail ?? rows(a.photos)[0]);
  const resource = obj(cover.obsResourceId);
  return {
    id: str(a.albumId ?? a.id),
    text: str(a.title ?? a.name),
    count: count == null ? undefined : Number(count),
    time: Number(a.createTime ?? a.createdTime ?? a.updateTime) || undefined,
    ...(resource.sid !== "v" && (resource.oid || cover.oid)
      ? { cover: str(resource.oid ?? cover.oid) }
      : {}),
  };
}

// Private albums may be indexed by the shared OTO group instead of the
// friend's MID. Carry the resulting chat ID through covers, photos and OBS.
function roomAlbum(raw: Row, chat: string, shared: string, source: string) {
  const nested = obj(raw.album);
  const owner = str(
    nested.chatId ?? raw.chatId ?? nested.homeId ?? raw.homeId ??
      nested.groupId ?? raw.groupId,
  ) || source;
  if (!owner || (owner !== chat && owner !== shared)) return [];
  const item = albumItem(raw);
  return item.id
    ? [{ ...item, ...(owner !== chat ? { roomId: owner } : {}) }]
    : [];
}

async function albums(base: Base, chatId: string, cursor: string) {
  let shared = peers.get(base)?.get(chatId) ?? chatId;
  if (chatId.startsWith("u") && !cursor) {
    try {
      // A notebook/album may have been created on another device since login.
      shared = await sharedHome(base, chatId, true);
    } catch (e) {
      logLibraryFailure("album mapping", e);
    }
  }
  if (!cursor || cursor.startsWith("room:") || cursor.startsWith("peer:")) {
    const token = cursor.slice(5);
    const targets = cursor
      ? [cursor.startsWith("peer:") ? chatId : shared]
      : [...new Set([shared, chatId])];
    for (const homeId of targets) {
      try {
        const raw = await readRoom(base, roomAlbums, {
          homeId,
          ...(token ? { cursor: token } : {}),
        });
        const payload = obj(raw);
        if (
          str(payload.code) === "0" && !payload.result && !payload.albums &&
          !payload.albumList
        ) continue;
        const data = result(raw);
        const entries = Array.isArray(data)
          ? data
          : data.albums ?? data.albumList;
        if (!Array.isArray(entries)) {
          throw new LibraryError("missing album list");
        }
        const items = rows(entries).flatMap((a) =>
          roomAlbum(a, chatId, shared, homeId)
        );
        const next = str(
          data.nextCursor ?? data.cursor ?? obj(data.paging).nextCursor,
        );
        if (items.length || token || next) {
          const prefix = homeId === shared ? "room:" : "peer:";
          return {
            items,
            next: next && next !== token && data.hasMore !== false
              ? prefix + next
              : "",
          };
        }
      } catch (e) {
        logLibraryFailure("room albums", e);
        if (token) throw e;
      }
    }
  }
  let token = /^(room|peer):/.test(cursor) ? "" : cursor;
  const seen = new Set<string>();
  do {
    seen.add(token);
    const page = (await base.moa.getAlbums({ cursor: token })).result;
    if (!page?.albums) throw new LibraryError("missing account albums");
    const items = page.albums.flatMap((a) =>
      roomAlbum(obj(a), chatId, shared, "")
    );
    token = page.hasMore === false
      ? ""
      : page.nextCursor || page.cursor || str(obj(obj(page).paging).nextCursor);
    if (seen.has(token)) token = "";
    if (!items.length && !token) {
      console.warn(
        "[library] album search finished with no matches on last page; shared mapping=" +
          (shared !== chatId),
      );
    }
    if (items.length || !token || seen.size >= 5) return { items, next: token };
  } while (token);
  return { items: [], next: "" };
}

export async function browseChat(base: Base, p: Row, dir: string) {
  const chatId = str(p.chat),
    id = str(p.id),
    cursor = str(p.cursor),
    kind = str(p.kind);
  if (!chatId) throw Error("Missing chat");
  if (kind === "albums") return await albums(base, chatId, cursor);
  if (kind === "cover") {
    let oid = str(p.oid);
    if (!oid) {
      const page =
        (await base.moa.getPhotos({ chatId, albumId: id, pageSize: 3 })).result;
      const first = page?.photos.find((x) =>
        x.obsResourceId?.sid !== "v" && x.resourceType !== "VIDEO"
      );
      oid = str(first?.obsResourceId?.oid ?? first?.oid);
    }
    if (!oid) return {};
    return await fetchMedia(base, dir, chatId, id, oid, false, "photos");
  }
  if (kind === "photos") {
    const page =
      (await base.moa.getPhotos({ chatId, albumId: id, cursor, pageSize: 9 }))
        .result;
    if (!page?.photos) throw Error("Missing photos");
    return {
      items: page.photos.map((photo) => ({
        oid: photo.obsResourceId?.oid ?? photo.oid,
        video: photo.obsResourceId?.sid === "v" ||
          photo.resourceType === "VIDEO",
      })).filter((x) => x.oid),
      next: page.nextCursor !== cursor ? page.nextCursor : "",
    };
  }
  if (kind === "media") {
    return await fetchMedia(
      base,
      dir,
      chatId,
      id,
      str(p.oid),
      !!p.video,
      str(p.source),
    );
  }
  if (["notes", "post", "comments"].includes(kind)) {
    return await notes(base, kind, chatId, id, cursor);
  }
  throw Error("Unsupported library request");
}

// Same OBS routes as MoaService.downloadPhoto and Timeline, with the app's
// streaming size limit instead of buffering an unbounded response.
async function fetchMedia(
  base: Base,
  dir: string,
  chatId: string,
  id: string,
  oid: string,
  video: boolean,
  source: string,
) {
  if (!oid || oid === "." || oid === "..") throw Error("Invalid object");
  const album = source === "photos";
  if (!id || (!album && !["post", "comments"].includes(source))) {
    throw Error("Invalid media source");
  }
  const key = await crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(
      JSON.stringify([base.profile?.mid, source, chatId, id, oid, video]),
    ),
  );
  const path = join(
    dir,
    "library-" +
      Array.from(new Uint8Array(key), (b) => b.toString(16).padStart(2, "0"))
        .join("") +
      (video ? ".mp4" : ".jpg"),
  );
  try {
    if ((await Deno.stat(path)).size) return { path };
  } catch (e) {
    if (!(e instanceof Deno.errors.NotFound)) throw e;
  }
  // Leave time for the reply before the Rust sidecar's 30-second deadline.
  const signal = AbortSignal.timeout(27000);
  const headers = new Headers(base.request.getHeader("GET"));
  let response: Response;
  if (album) {
    headers.set("X-Line-ChannelToken", await base.moa.getAlbumChannelToken());
    headers.set("X-Line-Album", id);
    headers.set("X-Line-Mid", chatId);
    response = await base.fetch(
      "https://" + base.endpoint + "/oa/r/album/" + (video ? "v" : "a") + "/" +
        encodeURIComponent(oid),
      {
        method: "POST",
        headers,
        body: new Uint8Array(),
        signal,
      },
    );
  } else {
    await base.timeline.initTimeline();
    headers.set(
      "X-Line-ChannelToken",
      String(base.timeline.timelineHeaders["x-line-channeltoken"]),
    );
    response = await base.fetch(
      "https://obs.line-apps.com/r/myhome/" +
        (source === "comments" ? "cmt" : "h") + "/" + encodeURIComponent(oid),
      { headers, signal },
    );
  }
  if (
    !response.ok || /text|json/.test(response.headers.get("content-type") ?? "")
  ) {
    await response.body?.cancel();
    throw Error("Media unavailable");
  }
  if (!response.body) throw Error("Missing media");
  // Stream to a private file so a video never occupies its full size in RAM.
  let size = 0;
  const limit = video ? 256 * 1024 * 1024 : IMAGE_MAX_BYTES;
  const stream = response.body.pipeThrough(
    new TransformStream<Uint8Array, Uint8Array>({
      transform(chunk, controller) {
        size += chunk.byteLength;
        if (size > limit) throw Error("Media too large");
        controller.enqueue(chunk);
      },
    }),
  );
  const tmp = await Deno.makeTempFile({ dir });
  try {
    await Deno.writeFile(tmp, stream, { signal });
    if (!size) throw Error("Empty media");
    await Deno.rename(tmp, path);
  } finally {
    await Deno.remove(tmp).catch(() => {});
  }
  return { path };
}
