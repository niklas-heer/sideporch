const site = "https://sideporch.app";
const receiver = "https://sideporch-counts.niklas-heer.workers.dev";
const actions = new Set(["view", "reply", "vote", "demo", "install", "docs", "github"]);
const reply = (status = 204) => new Response(null, { status });

function actionFor(url) {
  const name = /^\/_events\/([a-z]+)\/?$/.exec(url.pathname)?.[1];
  return !url.search && actions.has(name) ? name : null;
}

// A proxy can remove Content-Length yet present an empty stream. Read at
// most one chunk so a large request cannot make us buffer its contents.
async function empty(request) {
  const length = request.headers.get("content-length");
  if (length !== null && length !== "0") return false;
  if (!request.body) return true;
  const reader = request.body.getReader();
  if ((await reader.read()).done) return true;
  void reader.cancel().catch(() => {});
  return false;
}

function optedOut(headers) {
  return headers.get("dnt") === "1" || headers.get("sec-gpc") === "1";
}

export async function relay(request, send = fetch) {
  const url = new URL(request.url);
  const action = actionFor(url);
  if (!action) return reply(404);
  if (request.method !== "POST") return reply(405);
  const h = request.headers;
  // Vercel can supply an internal URL. Compare Origin with the exact
  // public host. Do not rely on client-provided forwarding headers.
  const origin = h.has("host") ? `https://${h.get("host")}` : url.origin;
  if (origin !== site || h.get("origin") !== site) return reply(403);
  if (h.get("sec-fetch-site") !== "same-origin" || h.get("x-site-event") !== "1") return reply(400);
  if (optedOut(h) || /bot|crawler|spider|headless/i.test(h.get("user-agent") ?? "")) return reply();
  try {
    if (!(await empty(request))) return reply(400);
    // Construct a fresh request. Never pass through headers, cookies or IP.
    const response = await send(`${receiver}/_events/${action}`, {
      method: "POST",
      headers: { "X-Sideporch-Event": "1" },
      redirect: "error",
      signal: AbortSignal.timeout(2500),
    });
    return reply(response.status === 204 ? 204 : 503);
  } catch {
    return reply(503);
  }
}

// The marker blocks ordinary browser forms, but is public. Counts are estimates.
export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    const action = actionFor(url);
    if (url.origin !== receiver || !action) return reply(404);
    if (request.method !== "POST") return reply(405);
    const h = request.headers;
    if (h.get("x-sideporch-event") !== "1" || h.has("origin")) return reply(403);
    if (optedOut(h)) return reply();
    try {
      if (!(await empty(request))) return reply(400);
      const { success } = await env.EVENT_LIMIT.limit({ key: action });
      if (!success || await env.COUNTERS.record(action)) return reply();
    } catch {
      return reply(503);
    }
    return reply(503);
  },
};
