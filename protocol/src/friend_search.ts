import type { Client } from "@evex/linejs";
import type { Contact } from "@evex/linejs-types";

export type FriendSearchBy = "id" | "phone";
export type FriendRelation = "self" | "friend" | "blocked" | "none";

/** Errors the UI has its own text for; anything else is shown as is. */
export class FriendSearchError extends Error {}

type Base = Client["base"];
/** Just the calls used here, so tests can stand in for the client. */
export type FriendApi = {
  talk: Pick<Base["talk"], "findContactByUserid" | "findContactsByPhone">;
  relation: Pick<Base["relation"], "addFriendByMid">;
};
type Found = {
  mid?: unknown;
  status?: unknown;
};

/**
 * E.164 form of a typed phone number, e.g. `0912-345-678` with country code
 * `886` becomes `+886912345678`. A number that already starts with `+` or
 * `00` carries its own country code. Null when it cannot be a phone number.
 */
export function normalizePhone(
  input: string,
  countryCode: string,
): string | null {
  // Full-width digits and plus signs are common with a CJK input method.
  const text = input.normalize("NFKC").trim();
  if (!/^\+?[\d\s().-]+$/.test(text)) return null;
  const digits = text.replace(/\D/g, "");
  const code = countryCode.normalize("NFKC").replace(/\D/g, "");
  let number: string;
  if (text.startsWith("+")) number = digits;
  else if (digits.startsWith("00")) number = digits.slice(2);
  else if (!code) return null;
  else number = code + digits.replace(/^0/, "");
  return /^[1-9]\d{6,14}$/.test(number) ? `+${number}` : null;
}

/** LINE IDs keep their leading `@`: that is how official accounts are found. */
export function normalizeSearchId(input: string): string | null {
  const id = input.normalize("NFKC").trim();
  return id && id.length <= 64 && !/\s/.test(id) ? id : null;
}

export function relationOf(
  contact: Found,
  selfMid: string | undefined,
): FriendRelation {
  if (selfMid && contact.mid === selfMid) return "self";
  switch (contact.status) {
    case 1:
    case "FRIEND":
      return "friend";
    case 2:
    case "FRIEND_BLOCKED":
    case 4:
    case "RECOMMEND_BLOCKED":
      return "blocked";
    default:
      return "none";
  }
}

const ERROR_CODES: Record<string, string> = {
  // TalkException codes from the search
  "5": "friend_not_found",
  NOT_FOUND: "friend_not_found",
  "9": "friend_not_found",
  INVALID_MID: "friend_not_found",
  "4": "friend_rate_limited",
  EXCESSIVE_ACCESS: "friend_rate_limited",
};

const REJECTIONS: Record<string, string> = {
  // Reasons addFriendByMid gives
  "1": "friend_not_allowed",
  INVALID_TARGET_USER: "friend_not_allowed",
  "2": "friend_age_check",
  AGE_VALIDATION: "friend_age_check",
  "3": "friend_too_many",
  TOO_MANY_FRIENDS: "friend_too_many",
  "4": "friend_rate_limited",
  TOO_MANY_REQUESTS: "friend_rate_limited",
};

/** Turn a LINE error into a short code the UI can translate. */
export function friendErrorCode(error: unknown): string {
  if (error instanceof FriendSearchError) return error.message;
  const data = (error as { data?: Record<string, unknown> } | null)?.data;
  const rejection = (data?.be as { rejectionReason?: unknown } | undefined)
    ?.rejectionReason;
  if (rejection != null) {
    return REJECTIONS[String(rejection)] ?? String(rejection);
  }
  const code = String(data?.code ?? "");
  if (ERROR_CODES[code]) return ERROR_CODES[code];
  // The reason can repeat the ID that was typed, so prefer the code.
  return code || (error instanceof Error ? error.message : String(error));
}

/**
 * Look someone up without adding them.
 *
 * Uses the older Talk calls on purpose: LINE answers the newer
 * findContactBySearchIdOrTicketV3 and findContactByPhoneV3 with
 * NOT_AUTHORIZED_DEVICE for a secondary device, which is what we sign in as.
 */
export async function findFriend(
  api: FriendApi,
  by: FriendSearchBy,
  input: string,
  countryCode: string,
): Promise<{ query: string; contact: Contact }> {
  if (by === "phone") {
    const phone = normalizePhone(input, countryCode);
    if (!phone) throw new FriendSearchError("friend_bad_phone");
    const found = await api.talk.findContactsByPhone({ phones: [phone] });
    const contact = Object.values(found ?? {}).find((c) => c?.mid);
    if (!contact) throw new FriendSearchError("friend_not_found");
    return { query: phone, contact };
  }
  const searchId = normalizeSearchId(input);
  if (!searchId) throw new FriendSearchError("friend_bad_id");
  try {
    const contact = await api.talk.findContactByUserid({ searchId });
    if (!contact?.mid) throw new FriendSearchError("friend_not_found");
    return { query: searchId, contact };
  } catch (e) {
    // "userid is invalid": not something that can be a LINE ID.
    const code = (e as { data?: { code?: unknown } })?.data?.code;
    if (code === "ILLEGAL_ARGUMENT" || code === 0) {
      throw new FriendSearchError("friend_bad_id");
    }
    throw e;
  }
}

/** Add someone found by `findFriend`, the way the LINE app reports it. */
export async function addFoundFriend(
  api: FriendApi,
  by: FriendSearchBy,
  mid: string,
  query: string,
) {
  const phone = by === "phone";
  await api.relation.addFriendByMid({
    mid,
    reference: JSON.stringify({
      screen: phone ? "friendAdd:phoneSearch" : "friendAdd:idSearch",
      spec: "native",
    }),
    trackingMetaType: phone ? 2 : 3,
    trackingMetaHint: query,
  });
}
