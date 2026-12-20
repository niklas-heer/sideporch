// Only /_events/* runs this Worker. Pages, docs, images and Pagefind assets
// are served directly as Cloudflare Workers Static Assets.
const site = "https://sideporch.app";
const actions = new Set(["view", "reply", "vote", "demo", "install", "docs", "github"]);
const reply = (status = 204) => new Response(null, { status });

function actionFor(url) {
  const name = /^\/_events\/([a-z]+)\/?$/.exec(url.pathname)?.[1];
  return !url.search && actions.has(name) ? name : null;
}

// Read at most one chunk so a large request cannot fill an unbounded buffer.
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

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    const action = actionFor(url);
    if (!action) return reply(404);
    if (request.method !== "POST") return reply(405);
    const h = request.headers;
    if (url.origin !== site || h.get("origin") !== site) return reply(403);
    if (h.get("sec-fetch-site") !== "same-origin" || h.get("x-site-event") !== "1") return reply(400);
    if (optedOut(h) || /bot|crawler|spider|headless/i.test(h.get("user-agent") ?? "")) return reply();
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
