import { assertEquals } from "@std/assert";
import { extractFlex, extractRich, flexImageUrl } from "../src/flex.ts";
import { createMessageView } from "../src/message_view.ts";

Deno.test("image-only Flex body preserves each article's click target", () => {
  const action = (n: number) => ({
    type: "uri",
    uri: `https://example.com/article/${n}`,
  });
  const flex = extractFlex({
    ALT_TEXT: "News digest",
    FLEX_JSON: JSON.stringify({
      type: "bubble",
      body: {
        type: "box",
        layout: "vertical",
        contents: [
          {
            type: "image",
            url: "https://cdn.maac.app/news.png",
            size: "full",
            aspectRatio: "1040:1800",
          },
          ...Array.from({ length: 8 }, (_, i) => ({
            type: "box",
            position: "absolute",
            offsetTop: `${Math.floor(i / 2) * 25}.00%`,
            offsetStart: `${(i % 2) * 50}.00%`,
            width: "50%",
            height: "25.00%",
            action: action(i),
          })),
        ],
      },
      footer: {
        contents: [{
          type: "image",
          url: "https://cdn.maac.app/pixel.png",
          size: "0px",
        }],
      },
    }),
  });
  assertEquals(flex?.images.length, 1);
  const image = flex?.images[0];
  assertEquals(image?.ratio, [1040, 1800]);
  assertEquals(image?.regions.length, 8);
  assertEquals(image?.regions[1].rect, [5000, 0, 5000, 2500]);
  assertEquals(image?.regions[7].rect, [5000, 7500, 5000, 2500]);
  assertEquals(image?.regions[7].action.uri, "https://example.com/article/7");
  assertEquals(flex?.actions.length, 8);
});

Deno.test("unsupported media and invalid hotspot geometry keep fallback links", () => {
  for (
    const url of [
      "http://cdn.maac.app/news.png",
      "https://cdn.maac.app.example.org/news.png",
      "https://cdn.maac.app:9999/news.png",
      "https://user@cdn.maac.app/news.png",
      "https://127.0.0.1/news.png",
    ]
  ) {
    assertEquals(flexImageUrl(url), null);
  }
  const flex = extractFlex({
    FLEX_JSON: JSON.stringify({
      type: "bubble",
      hero: {
        type: "image",
        url: "https://cdn.maac.app/pixel.png",
        size: "0px",
      },
      body: {
        type: "box",
        layout: "vertical",
        contents: [
          { type: "image", url: "https://scdn.line-apps.com/news.png" },
          {
            type: "box",
            position: "absolute",
            offsetStart: "95%",
            width: "25%",
            height: "20%",
            action: { type: "uri", uri: "https://example.com/article" },
          },
        ],
      },
    }),
  });
  assertEquals(flex?.images.length, 1);
  assertEquals(flex?.images[0].regions, []);
  assertEquals(flex?.actions[0].uri, "https://example.com/article");
});

Deno.test("carousel cards retain their nested hero, labels and matching action", () => {
  const cards = Array.from({ length: 8 }, (_, index) => {
    const uri = `https://example.com/offer/${index}`;
    return {
      type: "bubble",
      action: { type: "uri", uri },
      hero: {
        type: "box",
        contents: [{
          type: "box",
          contents: [{
            type: "image",
            url: `https://card-type-message.line-scdn.net/travel/${index}.jpg`,
            aspectRatio: "1.54:1",
          }],
        }],
      },
      body: {
        type: "box",
        contents: [{ type: "text", text: `Offer ${index}` }],
      },
      footer: {
        type: "box",
        contents: [{
          type: "button",
          action: { type: "uri", uri, label: "See the deal" },
        }],
      },
    };
  });
  const card = extractFlex({
    ALT_TEXT: "Travel offers",
    FLEX_JSON: JSON.stringify({ type: "carousel", contents: cards }),
  });
  assertEquals(card?.pages?.length, 8);
  assertEquals(card?.pages?.[7].altText, "Offer 7");
  assertEquals(card?.pages?.[7].images[0].ratio, [10000, 6494]);
  assertEquals(card?.pages?.[7].actions.length, 1);
  assertEquals(card?.pages?.[7].actions[0].label, "See the deal");
  assertEquals(
    card?.pages?.[7].images[0].regions[0].action.uri,
    "https://example.com/offer/7",
  );
});

Deno.test("Rich markup maps canvas areas to the corresponding article links", () => {
  const meta = {
    ALT_TEXT: "Sports reports",
    DOWNLOAD_URL: "https://manager.line-scdn.net/sports",
    MARKUP_JSON: JSON.stringify({
      canvas: { width: 1040, height: 1040, initialScene: "scene1" },
      images: { image1: { x: 0, y: 0, w: 1040, h: 1040 } },
      actions: {
        lead: { type: "web", params: { linkUri: "https://example.com/live" } },
        second: {
          type: "web",
          params: { linkUri: "https://example.com/sports" },
        },
        unsafe: { type: "web", params: { linkUri: "file:///etc/passwd" } },
      },
      scenes: {
        scene1: {
          draws: [{ x: 0, y: 0, w: 1040, h: 1040, image: "image1" }],
          listeners: [
            { type: "touch", action: "lead", params: [0, 0, 1040, 520] },
            { type: "touch", action: "second", params: [0, 520, 1040, 520] },
            { type: "touch", action: "unsafe", params: [0, 0, 1040, 1040] },
          ],
        },
      },
    }),
  };
  const card = extractRich(meta);
  assertEquals(card?.images.length, 1);
  assertEquals(card?.images[0].regions.map((region) => region.rect), [[
    0,
    0,
    10000,
    5000,
  ], [0, 5000, 10000, 5000]]);
  assertEquals(
    card?.images[0].regions[1].action.uri,
    "https://example.com/sports",
  );
  assertEquals(card?.actions.length, 2);
  const unsupported = JSON.parse(meta.MARKUP_JSON);
  unsupported.scenes.scene1.draws.push({
    x: 0,
    y: 0,
    w: 10,
    h: 10,
    image: "image1",
  });
  const fallback = extractRich({
    ...meta,
    MARKUP_JSON: JSON.stringify(unsupported),
  });
  assertEquals(fallback?.images, []);
  assertEquals(fallback?.actions.length, 2);
});

Deno.test("history sends cached paths for the initial card without hydrating other pages", async () => {
  const cover = "https://cdn.maac.app/cover.png";
  const missing = "https://cdn.maac.app/missing.png";
  const next = "https://cdn.maac.app/next.png";
  const seen: string[] = [];
  const view = createMessageView({
    normType: String,
    existingFullImage: () => Promise.resolve(null),
    existingImage: () => Promise.resolve(null),
    existingFlexImage: (url) => {
      seen.push(url);
      return Promise.resolve(url === cover ? "/cache/flex-cover.img" : null);
    },
    mediaDest: String,
    thumbDest: String,
    isValidAudioFile: () => Promise.resolve(false),
    uiMediaPath: () => Promise.resolve(null),
    stickerDir: "/cache",
  });
  const [ready, legacy] = await view.forUiMessages([{
    id: "1",
    contentType: "FLEX",
    flex: {
      pages: [
        { images: [{ url: cover }, { url: missing }] },
        { images: [{ url: next }] },
      ],
    },
  }, {
    id: "2",
    contentType: "FLEX",
    flex: { altText: "Older card", actions: [] },
  }]);
  assertEquals(ready.flexImagePaths, { [cover]: "/cache/flex-cover.img" });
  assertEquals(legacy.flexImagePaths, {});
  assertEquals(seen, [cover, missing]);
});
