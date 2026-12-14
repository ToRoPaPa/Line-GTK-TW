import { assertEquals } from "@std/assert";
import { postNotification } from "../src/messages.ts";

const album = { serviceType: "AB", locKey: "BA", albumName: "旅行" };

Deno.test("album created on another device uses the actor and album name", () => {
  assertEquals(postNotification(album, "POSTNOTIFICATION", true, "", "zh_tw"), {
    contentType: "ALBUM_CREATED",
    text: "你建立了相簿「旅行」",
  });
  assertEquals(
    postNotification(album, "", false, "Alex", "zh-TW").text,
    "Alex建立了相簿「旅行」",
  );
  assertEquals(
    postNotification({ ...album, albumName: "" }, "", true, "", "en").text,
    "You created an album",
  );
});
Deno.test("unknown notification types never claim an album was created", () => {
  assertEquals(
    postNotification(
      { serviceType: "AB", locKey: "other" },
      "[POSTNOTIFICATION]",
      true,
      "",
      "zh_tw",
    ).text,
    "相簿更新",
  );
  assertEquals(
    postNotification({ locKey: "BA" }, "POSTNOTIFICATION", false, "", "zh_tw")
      .text,
    "相簿或記事本通知",
  );
  assertEquals(
    postNotification(
      { ALT_TEXT: "記事已更新" },
      "POSTNOTIFICATION",
      false,
      "",
      "zh_tw",
    ).text,
    "記事已更新",
  );
  assertEquals(
    postNotification({}, "custom notice", false, "", "en").text,
    "custom notice",
  );
});
