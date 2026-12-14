import { assertEquals, assertRejects, assertThrows } from "@std/assert";
import { browseChat, timelinePage } from "../src/chat_library.ts";

function fake(base: unknown) {
  return base as Parameters<typeof browseChat>[0];
}

Deno.test("albums skip unrelated rooms and keep the next account cursor", async () => {
  const calls: string[] = [];
  const base = fake({
    moa: {
      getAlbums({ cursor }: { cursor: string }) {
        calls.push(cursor);
        return {
          result: {
            albums: [
              { albumId: "other", chatId: "c2" },
              ...(cursor
                ? [{
                  albumId: "12",
                  chatId: "c1",
                  title: "Trip",
                  photoCount: 3,
                }]
                : []),
            ],
            nextCursor: cursor ? "more" : "page2",
          },
        };
      },
    },
  });
  const page = await browseChat(base, { kind: "albums", chat: "c1" }, "");
  assertEquals(calls, ["", "page2"]);
  assertEquals(page, {
    items: [{ id: "12", text: "Trip", count: 3, time: undefined }],
    next: "more",
  });
});
Deno.test("a repeating album cursor cannot loop", async () => {
  const base = fake({
    moa: { getAlbums: () => ({ result: { albums: [], nextCursor: "same" } }) },
  });
  assertEquals(
    await browseChat(base, { kind: "albums", chat: "c1", cursor: "same" }, ""),
    { items: [], next: "" },
  );
});
Deno.test("photos carry the room, album, and video resource type", async () => {
  const base = fake({
    moa: {
      getPhotos(params: unknown) {
        assertEquals(params, {
          chatId: "c1",
          albumId: "123",
          cursor: "next",
          pageSize: 9,
        });
        return {
          result: {
            photos: [{ obsResourceId: { oid: "abc", sid: "v" } }, {
              oid: "xyz",
            }],
            nextCursor: "end",
          },
        };
      },
    },
  });
  assertEquals(
    await browseChat(base, {
      kind: "photos",
      chat: "c1",
      id: "123",
      cursor: "next",
    }, ""),
    {
      items: [{ oid: "abc", video: true }, { oid: "xyz", video: false }],
      next: "end",
    },
  );
});
Deno.test("notes preserve IDs, text and pictures; page by time and ID", () => {
  const post = {
    postInfo: {
      postId: "999999999999999999",
      updatedTime: 42,
      createdTime: 40,
    },
    writer: { name: "小明" },
    contents: { text: "試試看", media: [{ objectId: "obj", type: "PHOTO" }] },
  };
  const response = { code: 0, result: { posts: [{ post }] } };
  const first = timelinePage("notes", response, "");
  assertEquals(first.items, [{
    id: post.postInfo.postId,
    author: "小明",
    time: 40,
    text: "試試看",
    images: ["obj"],
  }]);
  assertEquals(first.next, JSON.stringify([post.postInfo.postId, 42]));
  assertEquals(timelinePage("notes", response, first.next!).next, "");
  assertEquals(
    timelinePage("post", { result: { post } }, "").items,
    first.items,
  );
});
Deno.test("comments use the post ID and scroll ID", async () => {
  const base = fake({
    timeline: {
      listComment(options: unknown) {
        assertEquals(options, {
          homeId: "c1",
          contentId: "p1",
          scrollId: "next",
        });
        return {
          result: {
            comments: [{ commentText: "Hi", writer: { name: "Alice" } }],
            scrollId: "last",
          },
        };
      },
    },
  });
  assertEquals(
    await browseChat(base, {
      kind: "comments",
      chat: "c1",
      id: "p1",
      cursor: "next",
    }, ""),
    {
      items: [{ text: "Hi", id: "", author: "Alice", images: [], time: 0 }],
      next: "last",
    },
  );
});
Deno.test("errors are distinct from empty lists", async () => {
  assertThrows(() =>
    timelinePage("notes", { code: 403, result: { posts: [] } }, "")
  );
  assertThrows(() => timelinePage("notes", { result: {} }, ""));
  assertEquals(timelinePage("notes", { result: { posts: [] } }, "").items, []);
  await assertRejects(() => browseChat(fake({}), { kind: "albums" }, ""));
});
Deno.test("album media uses private local cache and rejects error pages", async () => {
  const dir = await Deno.makeTempDir();
  try {
    let calls = 0;
    const base = fake({
      endpoint: "example.invalid",
      request: { getHeader: () => ({}) },
      moa: { getAlbumChannelToken: () => "test" },
      fetch(url: string, { headers }: { headers: Headers }) {
        calls++;
        assertEquals(headers.get("X-Line-Chat-Id"), null);
        assertEquals(headers.get("X-Line-Mid"), "c1");
        assertEquals(headers.get("X-Line-Album"), "a1");
        if (url.endsWith("bad")) return new Response("failed", { status: 404 });
        return new Response(new Uint8Array([1, 2, 3]));
      },
    });
    const params = {
      kind: "media",
      source: "photos",
      chat: "c1",
      id: "a1",
      oid: "photo",
    };
    const first = await browseChat(base, params, dir);
    assertEquals(await browseChat(base, params, dir), first);
    assertEquals(calls, 1);
    await assertRejects(() => browseChat(base, { ...params, oid: "bad" }, dir));
    await assertRejects(() => browseChat(base, { ...params, oid: ".." }, dir));
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
});

function roomClient(handler: (url: URL) => unknown) {
  return fake({
    endpoint: "example.invalid",
    profile: { mid: "self" },
    request: {
      getHeader: () => ({
        "x-line-access": "session",
        accept: "application/x-thrift",
      }),
    },
    timeline: {
      initTimeline: () => {},
      timelineHeaders: { "x-line-channeltoken": "timeline" },
    },
    moa: { getAlbumChannelToken: () => "album" },
    fetch(input: string, init: RequestInit) {
      const url = new URL(input);
      const headers = new Headers(init.headers);
      assertEquals(init.method, "POST");
      assertEquals(headers.get("x-lhm"), "GET");
      assertEquals(headers.get("accept"), "application/json");
      assertEquals(
        headers.get("x-line-channeltoken"),
        url.pathname.includes("/album/") ? "album" : "timeline",
      );
      return Response.json(handler(url));
    },
  });
}

Deno.test("private notes use a shared notebook and never a public profile", async () => {
  const paths: string[] = [];
  const base = roomClient((url) => {
    paths.push(url.pathname);
    if (url.pathname.endsWith("/sync.json")) {
      assertEquals(url.searchParams.get("userMid"), "self");
      return {
        code: 0,
        result: { updated: [{ userMid: "u1", groupId: "cShared" }] },
      };
    }
    assertEquals(url.searchParams.get("homeId"), "cShared");
    if (url.pathname.endsWith("list.json")) {
      assertEquals(url.searchParams.get("sourceType"), "TALKROOM");
      return {
        code: "SUCCESS",
        result: {
          feeds: [{
            post: { postInfo: { postId: "42" }, contents: { text: "shared" } },
          }],
        },
      };
    }
    assertEquals(url.searchParams.get("contentId"), "42");
    return { result: { comments: [] } };
  });
  const page = await browseChat(base, { kind: "notes", chat: "u1" }, "");
  assertEquals(page, {
    items: [{ id: "42", text: "shared", author: "", images: [], time: 0 }],
    next: "",
  });
  await browseChat(base, { kind: "comments", chat: "u1", id: "42" }, "");
  assertEquals(paths, [
    "/ext/note/nt/api/v57/otoaccount/sync.json",
    "/ext/note/nt/api/v57/post/list.json",
    "/ext/note/nt/api/v57/comment/getList.json",
  ]);
});
Deno.test("per-room albums page past recent results and ignore other rooms", async () => {
  const base = roomClient((url) => {
    assertEquals(url.pathname, "/ext/album/api/v3/albums");
    assertEquals(url.searchParams.get("homeId"), "c1");
    const older = url.searchParams.get("cursor") === "older";
    return {
      code: 0,
      result: {
        albums: older
          ? [{ id: 10, name: "2018", count: 4, thumbnail: { oid: "cover1" } }, {
            id: 20,
            chatId: "other",
          }]
          : [{ albumId: 11, title: "2026" }],
        nextCursor: "older",
      },
    };
  });
  const first = await browseChat(base, { kind: "albums", chat: "c1" }, "");
  if (!("next" in first)) throw Error("Missing album cursor");
  assertEquals(first?.next, "room:older");
  const second = await browseChat(base, {
    kind: "albums",
    chat: "c1",
    cursor: first?.next,
  }, "");
  assertEquals(second, {
    items: [{
      id: "10",
      text: "2018",
      count: 4,
      time: undefined,
      cover: "cover1",
    }],
    next: "",
  });
});
Deno.test("room post reads accept nested content and fail closed on invalid responses", async () => {
  const base = roomClient((url) => {
    assertEquals(url.pathname, "/ext/note/nt/api/v57/post/get.json");
    assertEquals(url.searchParams.get("postId"), "post1");
    return {
      code: 0,
      result: {
        post: { postInfo: { postId: "post1" }, contents: { text: "長文" } },
      },
    };
  });
  assertEquals(
    await browseChat(base, { kind: "post", id: "post1", chat: "c1" }, ""),
    { items: [{ id: "post1", text: "長文", time: 0, author: "", images: [] }] },
  );
  await assertRejects(() =>
    browseChat(
      roomClient(() => ({ code: 403 })),
      { kind: "notes", chat: "u2" },
      "",
    )
  );
});

Deno.test("note detail accepts a feed envelope and preserves post text", () => {
  const post = { postInfo: { postId: "01" }, contents: { text: "full note" } };
  for (
    const result of [{ feed: { post } }, { feeds: [{ post }] }, {
      posts: [post],
    }]
  ) {
    const page = timelinePage("post", { result, code: 0 }, "");
    assertEquals(page.items[0].text, "full note");
    assertEquals(page.items[0].id, "01");
  }
});

Deno.test("private room uses shared group for album list and downstream photos", async () => {
  const base = roomClient((url) => {
    if (url.pathname.endsWith("sync.json")) {
      return {
        result: { updated: [{ userMid: "uPeer", groupId: "cShared" }] },
      };
    }
    assertEquals(url.searchParams.get("homeId"), "cShared");
    return {
      code: 0,
      albums: [{ id: "old", name: "Trip", chatId: "cShared" }, {
        id: "no",
        chatId: "different",
      }],
    };
  });
  const page = await browseChat(base, { kind: "albums", chat: "uPeer" }, "");
  assertEquals(page, {
    items: [{
      id: "old",
      text: "Trip",
      roomId: "cShared",
      count: undefined,
      time: undefined,
    }],
    next: "",
  });
});

Deno.test("fresh OTO mapping picks up a phone-created album on reopen", async () => {
  let syncs = 0;
  const base = roomClient((url) => {
    if (url.pathname.endsWith("sync.json")) {
      syncs++;
      return {
        result: {
          updated: [{
            userMid: "uTestFriend",
            groupId: syncs === 1 ? "cFirst" : "cNew",
          }],
        },
      };
    }
    return { code: 0, result: null };
  });
  Object.assign(base.moa, {
    getAlbums: () => ({
      result: {
        albums: [
          { albumId: "recent", chatId: "cNew", title: "New" },
          { albumId: "other", chatId: "cUnrelated", title: "Other" },
        ],
      },
    }),
  });
  const query = { kind: "albums", chat: "uTestFriend" };
  assertEquals(await browseChat(base, query, ""), { items: [], next: "" });
  assertEquals(await browseChat(base, query, ""), {
    items: [{
      id: "recent",
      roomId: "cNew",
      text: "New",
      count: undefined,
      time: undefined,
    }],
    next: "",
  });
  assertEquals(syncs, 2);
});

Deno.test("direct peer indexed albums still work when shared ID returns no data", async () => {
  const base = roomClient((url) => {
    if (url.pathname.endsWith("sync.json")) {
      return { result: { updated: [{ userMid: "u1", groupId: "cShared" }] } };
    }
    if (url.searchParams.get("homeId") === "cShared") {
      return { code: 0, result: null };
    }
    return {
      code: 0,
      result: { albums: [{ albumId: "a", chatId: "u1", title: "direct" }] },
    };
  });
  assertEquals(await browseChat(base, { kind: "albums", chat: "u1" }, ""), {
    items: [{ id: "a", text: "direct", count: undefined, time: undefined }],
    next: "",
  });
});
