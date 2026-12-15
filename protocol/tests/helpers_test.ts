import { assertEquals } from "@std/assert";
import { contactKind, picturePathOf, profileUrl } from "../src/contacts.ts";
import {
  coerceI64,
  formatCallHistory,
  isMediaType,
  normalizeRaw,
} from "../src/messages.ts";

Deno.test("message normalization supplies metadata", () => {
  assertEquals(normalizeRaw({ text: "hello" }), {
    text: "hello",
    contentMetadata: {},
  });
  assertEquals(isMediaType("IMAGE"), true);
  assertEquals(isMediaType("NONE"), false);
});

Deno.test("call history expresses elapsed time without raw result codes", () => {
  assertEquals(
    formatCallHistory("Call History : 56000 millisecs, Result: 16", "zh_tw"),
    "通話時間 0:56",
  );
  assertEquals(
    formatCallHistory("Call History : 3662000 millisecs, Result: 16", "en"),
    "Call duration 1:01:02",
  );
  assertEquals(
    formatCallHistory("[CALL]", "en", "63000"),
    "Call duration 1:03",
  );
  assertEquals(
    formatCallHistory("Call History : 0 millisecs, Result: 77", "zh-TW"),
    "通話紀錄",
  );
  assertEquals(formatCallHistory("Missed call", "en", "0"), "Missed call");
});

Deno.test("thrift integer coercion preserves large identifiers", () => {
  assertEquals(coerceI64("42"), 42);
  assertEquals(coerceI64("9007199254740993"), 9007199254740993n);
});

Deno.test("contact picture helpers normalize LINE paths", () => {
  assertEquals(picturePathOf({ pictureStatus: "/abc" }), "/abc");
  assertEquals(profileUrl("/abc"), "https://profile.line-scdn.net/abc");
  assertEquals(
    profileUrl("https://example.test/photo"),
    "https://example.test/photo",
  );
});

Deno.test("official accounts can use an ordinary MID contact type", () => {
  assertEquals(contactKind("u1", { type: "MID", attributes: 32 }), "bot");
  assertEquals(contactKind("u1", { type: "MID", capableBuddy: true }), "bot");
  assertEquals(contactKind("u1", { type: "MID", attributes: 33 }), "bot");
  assertEquals(contactKind("u1", { type: "PROMOTION_BOT" }), "bot");
  assertEquals(contactKind("u1", { type: "QRCODE", attributes: 0 }), "dm");
  assertEquals(contactKind("u1", { type: "MID" }, "bot"), "bot");
  assertEquals(contactKind("c1", { attributes: 32 }), "group");
  assertEquals(contactKind("r1"), "group");
});
