import { assertEquals } from "@std/assert";
import {
  isConnectionFailure,
  lineFetch,
  resetLineConnections,
} from "../src/line_fetch.ts";

Deno.test("timeouts and network errors count as connection failures", () => {
  assertEquals(
    isConnectionFailure(new DOMException("x", "TimeoutError")),
    true,
  );
  assertEquals(
    isConnectionFailure(new Error("The operation was aborted due to timeout")),
    true,
  );
  assertEquals(isConnectionFailure(new TypeError("fetch failed")), true);
});

Deno.test("server rejections and deliberate aborts do not", () => {
  assertEquals(isConnectionFailure(new Error("Not support E2EE")), false);
  assertEquals(
    isConnectionFailure(new DOMException("stopped", "AbortError")),
    false,
  );
});

Deno.test("the abort signal inside a Request still counts", async () => {
  // linejs passes a finished Request; losing its signal left a push
  // connection on a dead link open forever.
  const realFetch = globalThis.fetch;
  let used: AbortSignal | null | undefined;
  globalThis.fetch = (_input, init) => {
    used = init?.signal;
    return Promise.resolve(new Response(null));
  };
  try {
    const abort = new AbortController();
    await lineFetch(
      new Request("https://line.invalid/", { signal: abort.signal }),
    );
    assertEquals(used?.aborted, false);
    abort.abort();
    assertEquals(used?.aborted, true);
  } finally {
    globalThis.fetch = realFetch;
    resetLineConnections();
  }
});
