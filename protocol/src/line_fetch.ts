/**
 * The HTTP transport for LINE requests, with a connection pool we can throw
 * away. A pooled HTTP/2 connection can die without anyone noticing (suspend,
 * a network change, a NAT entry that expired while idle); every request on it
 * then hangs until linejs's 30 s timeout. So the pool is replaced:
 * - on resume and network changes (`resetLineConnections`, from reconnect),
 * - as soon as any request on it times out or fails at the network level,
 * and idle connections are not kept for long.
 */

let client: Deno.HttpClient | null = null;
/** Requests on the current pool, so a reset can fail them at once. */
const inflight = new Set<AbortController>();

function current(): Deno.HttpClient {
  client ??= Deno.createHttpClient({ poolIdleTimeout: 60_000 });
  return client;
}

/**
 * Drop every pooled connection. With `abortInFlight` (resume, network
 * change) the requests still waiting on them fail now instead of after their
 * 30 s timeout, so the refresh that follows is not stuck behind them.
 */
export function resetLineConnections(abortInFlight = false) {
  const old = client;
  client = null;
  if (abortInFlight) {
    for (const ac of inflight) {
      ac.abort(new Error("connection reset after network change"));
    }
    inflight.clear();
  }
  try {
    old?.close();
  } catch { /* already closed */ }
}

/** A timeout or network failure, not a deliberate abort or an HTTP error. */
export function isConnectionFailure(error: unknown): boolean {
  const name = (error as { name?: string })?.name ?? "";
  const text = `${error instanceof Error ? error.message : String(error)} ${
    String((error as { cause?: unknown })?.cause ?? "")
  }`;
  return name === "TimeoutError" ||
    /aborted due to timeout|fetch failed|error sending request|connection (reset|refused|closed)|broken pipe|dns error|timed? ?out/i
      .test(text);
}

function dropIfStale(used: Deno.HttpClient, error: unknown) {
  if (client === used && isConnectionFailure(error)) {
    console.error("[net] request failed on a pooled connection; reconnecting");
    resetLineConnections();
  }
}

/** linejs `fetch` option: fetch through the resettable pool. */
export async function lineFetch(
  input: RequestInfo | URL,
  init?: RequestInit,
): Promise<Response> {
  const used = current();
  const ac = new AbortController();
  inflight.add(ac);
  // linejs hands over a finished Request with its timeout or abort signal
  // inside. The `signal` below replaces that one, so it has to be merged in:
  // without it a push connection on a dead link could never be closed.
  const outer = init?.signal ??
    (input instanceof Request ? input.signal : null);
  const signal = outer ? AbortSignal.any([outer, ac.signal]) : ac.signal;
  let res: Response;
  try {
    res = await fetch(input, { ...init, signal, client: used } as RequestInit);
  } catch (error) {
    inflight.delete(ac);
    dropIfStale(used, error);
    throw error;
  }
  if (!res.body) {
    inflight.delete(ac);
    return res;
  }
  // A timeout can also hit while the body streams in; watch that too.
  const reader = res.body.getReader();
  const body = new ReadableStream<Uint8Array>({
    async pull(controller) {
      try {
        const { done, value } = await reader.read();
        if (done) {
          inflight.delete(ac);
          controller.close();
        } else controller.enqueue(value);
      } catch (error) {
        inflight.delete(ac);
        dropIfStale(used, error);
        controller.error(error);
      }
    },
    cancel(reason) {
      inflight.delete(ac);
      return reader.cancel(reason);
    },
  });
  return new Response(body, {
    status: res.status,
    statusText: res.statusText,
    headers: res.headers,
  });
}
