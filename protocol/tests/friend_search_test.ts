import { assertEquals, assertRejects } from "@std/assert";
import {
  addFoundFriend,
  findFriend,
  type FriendApi,
  friendErrorCode,
  FriendSearchError,
  normalizePhone,
  normalizeSearchId,
  relationOf,
} from "../src/friend_search.ts";

Deno.test("phone numbers become E.164", () => {
  for (
    const [input, code, expected] of [
      ["0912-345-678", "886", "+886912345678"],
      ["912 345 678", "+886", "+886912345678"],
      ["０９１２３４５６７８", "886", "+886912345678"],
      ["+66 81 429 8575", "886", "+66814298575"],
      ["0066814298575", "886", "+66814298575"],
      ["(02) 2345-6789", "886", "+886223456789"],
      ["0912345678", "", null],
      ["12", "886", null],
      ["ruby123", "886", null],
      ["", "886", null],
    ] as const
  ) assertEquals(normalizePhone(input, code), expected, input);
});

Deno.test("search ids keep the official account prefix", () => {
  assertEquals(normalizeSearchId(" @livecast "), "@livecast");
  assertEquals(normalizeSearchId("some.id_1"), "some.id_1");
  assertEquals(normalizeSearchId("two words"), null);
  assertEquals(normalizeSearchId("  "), null);
});

Deno.test("relation comes from the contact status", () => {
  assertEquals(relationOf({ mid: "u1", status: 1 }, "u1"), "self");
  assertEquals(relationOf({ mid: "u2", status: "FRIEND" }, "u1"), "friend");
  assertEquals(relationOf({ mid: "u2", status: 2 }, "u1"), "blocked");
  assertEquals(relationOf({ mid: "u2", status: 0 }, "u1"), "none");
  assertEquals(relationOf({ mid: "u2" }, undefined), "none");
});

const lineError = (data: unknown) => Object.assign(new Error("raw"), { data });

Deno.test("LINE errors map to codes the UI translates", () => {
  for (
    const [data, expected] of [
      [{ code: "NOT_FOUND", reason: "Cannot find: x" }, "friend_not_found"],
      [{ code: 4 }, "friend_rate_limited"],
      [{ code: "SYSTEM_ERROR", reason: "x" }, "SYSTEM_ERROR"],
      [
        { be: { rejectionReason: "INVALID_TARGET_USER" } },
        "friend_not_allowed",
      ],
      [{ be: { rejectionReason: 3 } }, "friend_too_many"],
      [{ be: { rejectionReason: "NEW_REASON" } }, "NEW_REASON"],
    ] as const
  ) assertEquals(friendErrorCode(lineError(data)), expected);
  assertEquals(friendErrorCode(new Error("fetch failed")), "fetch failed");
  assertEquals(
    friendErrorCode(new FriendSearchError("friend_bad_id")),
    "friend_bad_id",
  );
});

Deno.test("searching never adds, and adding sends what was searched", async () => {
  const calls: unknown[] = [];
  let phones: Record<string, unknown> = {};
  const api = {
    talk: {
      findContactByUserid: (o: { searchId: string }) => {
        calls.push(["id", o]);
        return o.searchId.length > 20
          ? Promise.reject(lineError({ code: "ILLEGAL_ARGUMENT" }))
          : Promise.resolve({ mid: "u2" });
      },
      findContactsByPhone: (o: unknown) => {
        calls.push(["phone", o]);
        return Promise.resolve(phones);
      },
    },
    relation: {
      addFriendByMid: (o: unknown) => {
        calls.push(["add", o]);
        return Promise.resolve();
      },
    },
  } as unknown as FriendApi;
  const fails = (by: "id" | "phone", input: string, code: string) =>
    assertRejects(
      () => findFriend(api, by, input, "886"),
      FriendSearchError,
      code,
    );

  // The parameter must be `searchId`; LINE never saw the old `userid`.
  const found = await findFriend(api, "id", "@shop", "");
  assertEquals(calls.splice(0), [["id", { searchId: "@shop" }]]);
  await fails("id", "far-too-long-to-be-an-id", "friend_bad_id");
  calls.length = 0;

  await fails("phone", "abc", "friend_bad_phone");
  assertEquals(calls, []);
  await fails("phone", "0912345678", "friend_not_found");
  assertEquals(calls.splice(0), [["phone", { phones: ["+886912345678"] }]]);
  phones = { "+886912345678": { mid: "u3" } };
  const byPhone = await findFriend(api, "phone", "0912345678", "886");
  assertEquals(byPhone.contact.mid, "u3");
  calls.length = 0;

  await addFoundFriend(api, "id", "u2", found.query);
  assertEquals(calls, [["add", {
    mid: "u2",
    reference: '{"screen":"friendAdd:idSearch","spec":"native"}',
    trackingMetaType: 3,
    trackingMetaHint: "@shop",
  }]]);
});
