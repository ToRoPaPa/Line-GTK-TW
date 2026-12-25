import type { Client, TalkMessage } from "@evex/linejs";
import * as calls from "./calls.ts";

type Json = Record<string, unknown>;

export type ListenerRuntime = {
  getClient: () => Client | null;
  isListening: () => boolean;
  setListening: (listening: boolean) => void;
  invalidateMessages: (chatMid: string) => void;
  summarizeTalkMessage: (
    message: TalkMessage,
    opts?: { withMedia?: boolean },
  ) => Promise<Json>;
  storeBoxCursor: (
    mid: string,
    value?: { messageId?: unknown; deliveredTime?: unknown } | null,
  ) => void;
  upsertChatFromMessage: (message: Json) => Promise<void>;
  hydrateLiveMedia: (
    message: TalkMessage,
    summary: Json,
    chatMid: string,
  ) => Promise<void>;
  upsertChatFromContact: (mid: string) => Promise<void>;
  /** Every push operation, for features that only need the op itself. */
  onOperation: (op: {
    type?: unknown;
    param1?: unknown;
    param2?: unknown;
    param3?: unknown;
  }) => void;
  /** A message was unsent (by us on any device, or by someone else). */
  onMessageDestroyed: (op: {
    type: string;
    params: string[];
    silent?: boolean;
  }) => Promise<void>;
  /** Called after the push loop is re-opened (not on the first start). */
  onReconnected: () => void;
  /** Adds sender name / avatar for group messages. */
  decorateMessages: (messages: Json[]) => Promise<Json[]>;
  /** Stop using the pooled connections; the next request opens new ones. */
  resetConnections: () => void;
  emitEvent: (event: string, payload?: Json) => void;
};

/** Reconnect backoff: 5 s doubling to 5 min, ±20 % jitter. */
const BACKOFF_MIN_MS = 5_000;
const BACKOFF_MAX_MS = 5 * 60_000;
/** A session that stayed up this long resets the backoff. */
const HEALTHY_AFTER_MS = 2 * 60_000;
/** No ping or operation for this long: the push connection is dead. */
const SILENT_RECONNECT_MS = 150_000;
/** linejs's push loop can take this long to notice that it was stopped. */
const LOOP_END_WAIT_MS = 8_000;

export function createListener(runtime: ListenerRuntime) {
  const {
    summarizeTalkMessage,
    storeBoxCursor,
    upsertChatFromMessage,
    hydrateLiveMedia,
    upsertChatFromContact,
    onMessageDestroyed,
    onOperation,
    emitEvent,
  } = runtime;

  const wired = new WeakSet<Client>();
  let abort: AbortController | null = null;
  let restartTimer: ReturnType<typeof setTimeout> | null = null;
  let backoffMs = BACKOFF_MIN_MS;
  let startedAt = 0;
  let stopped = true;
  let openedOnce = false;
  /** Last sign of life on the push connection: a ping or an operation. */
  let lastAlive = 0;
  let pingedSinceOpen = false;
  /** One reported push error per connection attempt is enough for the log. */
  let errorLogged = false;

  // linejs only reports a push connection that fails. One that goes quiet
  // (half-open after sleep, or closed by an overlapping reconnect) leaves the
  // pusher waiting forever and no new messages arrive. The server pings
  // every 30 s, so a long silence means the connection is dead: reopen it.
  setInterval(() => {
    if (stopped || !abort || restartTimer !== null || !lastAlive) return;
    const quiet = Date.now() - lastAlive;
    if (quiet < SILENT_RECONNECT_MS) return;
    console.error(
      `[listen] push silent for ${Math.round(quiet / 1000)} s — reconnecting`,
    );
    // The connection it shares with other requests is most likely dead too.
    runtime.resetConnections();
    scheduleRestart(1_000);
  }, 30_000);

  function attachHandlers(client: Client) {
    if (wired.has(client)) return;
    wired.add(client);

    // Count server pings as signs of life (see the watchdog above).
    const push = (client.base as unknown as {
      push?: { onPingCallback?: (id: number) => void };
    }).push;
    const onPing = push?.onPingCallback;
    if (push && typeof onPing === "function") {
      push.onPingCallback = (id: number) => {
        lastAlive = Date.now();
        if (!pingedSinceOpen) {
          pingedSinceOpen = true;
          console.error("[listen] push alive (first ping)");
        }
        return onPing(id);
      };
    }

    // Group/room messages belong to the group (`to`), not the sender.
    const peerOf = (message: Json) => {
      const to = String(message.to ?? "");
      return to.startsWith("c") || to.startsWith("r") || message.mine
        ? to
        : String(message.from);
    };
    // LINE unsends by rewriting the message (UNSENT=true, no content), which
    // reaches us as an edit, or as a message when we were offline.
    const reportUnsent = (message: Json) =>
      onMessageDestroyed({
        type: message.mine ? "DESTROY_MESSAGE" : "NOTIFIED_DESTROY_MESSAGE",
        params: [peerOf(message), String(message.id ?? ""), ""],
        silent: message.silentlyUnsent === true,
      });

    client.on("message:edit", async (msg) => {
      try {
        const message = await summarizeTalkMessage(msg as TalkMessage, {
          withMedia: false,
        });
        if (message.unsent) {
          await reportUnsent(message);
          return;
        }
        const peer = peerOf(message);
        runtime.invalidateMessages(peer);
        emitEvent("message_edited", {
          chatMid: peer,
          messageId: String(message.id ?? ""),
        });
      } catch (e) {
        console.error("[listen edit]", e);
      }
    });

    client.on("message", async (msg) => {
      try {
        const tm = msg as TalkMessage;
        const message = await summarizeTalkMessage(tm, { withMedia: false });
        if (message.unsent) {
          await reportUnsent(message);
          return;
        }
        const peer = peerOf(message);
        runtime.invalidateMessages(peer);
        // Advance box cursor so later refetch can see this message.
        storeBoxCursor(peer, {
          messageId: message.id,
          deliveredTime: message.createdTime,
        });
        const [decorated] = await runtime.decorateMessages([
          { ...message, imagePath: null },
        ]);
        emitEvent("message", { message: decorated });
        await upsertChatFromMessage(message);
        if (message.needsMedia) {
          // Use the live TalkMessage.getData path — history refetch often misses
          // brand-new messages and left bubbles on "Image unavailable" until restart.
          void hydrateLiveMedia(tm, message, peer);
        }
      } catch (e) {
        console.error("[listen message]", e);
      }
    });

    client.on("event", (op: {
      type?: string | number;
      param1?: string;
      param2?: string;
      param3?: string;
    }) => {
      lastAlive = Date.now();
      try {
        const type = String(op?.type ?? "");
        onOperation(op);
        if (
          type === "DESTROY_MESSAGE" || type === "NOTIFIED_DESTROY_MESSAGE"
        ) {
          void onMessageDestroyed({
            type,
            params: [op.param1, op.param2, op.param3].map((p) =>
              String(p ?? "")
            ),
          });
        } else if (type === "NOTIFIED_READ_MESSAGE") {
          emitEvent("read_receipt", {
            chatMid: String(op.param1 ?? ""),
            userMid: String(op.param2 ?? ""),
            messageId: String(op.param3 ?? ""),
          });
        } else if (
          type.includes("ADD_CONTACT") ||
          type.includes("ACCEPT_CONTACT") ||
          type.includes("FRIEND_REQUEST") ||
          type === "NOTIFIED_UPDATE_PROFILE"
        ) {
          const mid = String(op.param1 ?? op.param2 ?? "");
          if (mid) void upsertChatFromContact(mid);
        }
      } catch (e) {
        console.error("[listen event]", e);
      }
    });

    client.on("call:incoming", calls.handleIncomingCall);
    client.on("call:cancel", calls.handleCallCancel);

    // linejs ends its push loop for good when re-initialising the connection
    // fails (e.g. network down after sleep). It only reports that via a log
    // event, so watch for it and restart the loop ourselves.
    client.base.on("log", (entry: { type?: string; data?: unknown }) => {
      if (client !== runtime.getClient() || stopped) return;
      if (entry?.type?.startsWith("LegyPusherError") && !errorLogged) {
        errorLogged = true;
        const error = (entry.data as { error?: unknown } | undefined)?.error;
        console.error(
          "[listen] push error:",
          error instanceof Error ? error.message : String(error),
        );
      }
      if (entry?.type === "LegyPusherError_cannot_init") {
        console.error("[listen] push init failed — listener is down");
        scheduleRestart();
      }
    });
  }

  function clearTimer() {
    if (restartTimer !== null) {
      clearTimeout(restartTimer);
      restartTimer = null;
    }
  }

  function openPush(client: Client) {
    abort = new AbortController();
    startedAt = Date.now();
    lastAlive = startedAt;
    pingedSinceOpen = false;
    errorLogged = false;
    runtime.setListening(true);
    client.listen({ talk: true, square: false, signal: abort.signal });
    emitEvent("listening");
    // After a long gap LINE answers the push sync with a full-sync marker and
    // linejs just jumps the revision, so missed messages never arrive as
    // events. Re-sync chats/messages explicitly on every reconnect.
    if (openedOnce) runtime.onReconnected();
    openedOnce = true;
  }

  function closePush() {
    if (abort) {
      try {
        abort.abort();
      } catch { /* ignore */ }
      abort = null;
    }
    runtime.setListening(false);
  }

  function scheduleRestart(delayMs?: number) {
    if (stopped || restartTimer !== null) return;
    closePush();
    if (Date.now() - startedAt > HEALTHY_AFTER_MS) backoffMs = BACKOFF_MIN_MS;
    const base = delayMs ?? backoffMs;
    const wait = Math.round(base * (0.8 + Math.random() * 0.4));
    if (delayMs === undefined) {
      backoffMs = Math.min(backoffMs * 2, BACKOFF_MAX_MS);
    }
    emitEvent("listen_down", { retryInMs: wait });
    console.error(`[listen] reconnecting in ${Math.round(wait / 1000)} s`);
    const reopenAt = Date.now() + wait;
    const reopen = () => {
      restartTimer = null;
      const client = runtime.getClient();
      if (!client || stopped) return;
      // While the previous push loop is still ending, linejs ignores a new
      // `listen` without a word and no messages arrive. Wait for it.
      const poll = client.base.poll;
      if (poll.islisten) {
        if (Date.now() - reopenAt < LOOP_END_WAIT_MS) {
          restartTimer = setTimeout(reopen, 250);
          return;
        }
        console.error("[listen] old push loop did not end; starting anew");
        poll.islisten = false;
      }
      openPush(client);
    };
    restartTimer = setTimeout(reopen, wait);
  }

  function startListen() {
    const client = runtime.getClient();
    if (!client) return;
    stopped = false;
    attachHandlers(client);
    if (runtime.isListening() || restartTimer !== null) return;
    openPush(client);
  }

  /** Network came back / system resumed: reconnect now, reset backoff. */
  function reconnectNow() {
    if (stopped || !runtime.getClient()) return;
    clearTimer();
    backoffMs = BACKOFF_MIN_MS;
    // Give the old loop a moment to see the abort before renewing streams.
    scheduleRestart(1_000);
  }

  function stopListen() {
    stopped = true;
    openedOnce = false;
    clearTimer();
    closePush();
    backoffMs = BACKOFF_MIN_MS;
  }

  return { start: startListen, stop: stopListen, reconnect: reconnectNow };
}
