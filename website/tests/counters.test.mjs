import test from "node:test";
import assert from "node:assert/strict";
import worker from "../worker.mjs";

const origin = "https://sideporch.app";
const names = ["view", "reply", "vote", "demo", "install", "docs", "github"];

function request(action, headers = {}, body, host = origin, slash = "/") {
  return new Request(`${host}/_events/${action}${slash}`, {
    method: "POST",
    headers: {
      origin,
      "sec-fetch-site": "same-origin",
      "x-site-event": "1",
      cookie: "private=example",
      "x-forwarded-for": "192.0.2.1",
      ...headers,
    },
    body,
    duplex: "half",
  });
}

test("Worker records each valid action through the private SideporchMetrics binding", async () => {
  const recorded = [];
  for (const name of names) {
    const response = await worker.fetch(request(name), {
      EVENT_LIMIT: { limit: async ({ key }) => ({ success: key === name }) },
      COUNTERS: { record: async value => Boolean(recorded.push(value)) },
    });
    assert.equal(response.status, 204);
  }
  assert.deepEqual(recorded, names);
});

test("Worker enforces origin, headers, privacy opt-outs, empty body and rate limit", async () => {
  let writes = 0;
  const env = {
    EVENT_LIMIT: { limit: async () => ({ success: true }) },
    COUNTERS: { record: async () => { writes++; return true; } },
  };
  const emptyStream = new ReadableStream({ start(c) { c.close(); } });
  assert.equal((await worker.fetch(request("reply", {}, emptyStream), env)).status, 204);
  assert.equal(writes, 1);
  // Also accept path without trailing slash.
  assert.equal((await worker.fetch(request("vote", {}, undefined, origin, ""), env)).status, 204);
  assert.equal(writes, 2);

  assert.equal((await worker.fetch(request("unknown"), env)).status, 404);
  assert.equal((await worker.fetch(request("view?reply=private"), env)).status, 404);
  assert.equal((await worker.fetch(new Request(origin + "/_events/view/"), env)).status, 405);
  assert.equal((await worker.fetch(request("demo", {}, undefined, "https://preview.example"), env)).status, 403);
  assert.equal((await worker.fetch(request("view", { origin: "https://evil.example" }), env)).status, 403);
  assert.equal((await worker.fetch(request("reply", { "sec-fetch-site": "cross-site" }), env)).status, 400);
  assert.equal((await worker.fetch(request("vote", { "x-site-event": "" }), env)).status, 400);
  assert.equal((await worker.fetch(request("install", { "content-length": "0" }, "text"), env)).status, 400);
  assert.equal((await worker.fetch(request("install", {}, "text"), env)).status, 400);

  for (const skipped of [
    request("reply", { "user-agent": "HeadlessChrome" }),
    request("reply", { dnt: "1" }),
    request("vote", { "sec-gpc": "1" }),
  ]) {
    assert.equal((await worker.fetch(skipped, env)).status, 204);
  }
  assert.equal(writes, 2);

  // Rate-limited requests return 204 without writing.
  assert.equal((await worker.fetch(request("view"), {
    EVENT_LIMIT: { limit: async () => ({ success: false }) },
    COUNTERS: { record: async () => { writes++; return true; } },
  })).status, 204);
  assert.equal(writes, 2);

  // Binding failure returns 503.
  assert.equal((await worker.fetch(request("vote"), {
    EVENT_LIMIT: { limit: async () => ({ success: true }) },
    COUNTERS: { record: async () => false },
  })).status, 503);
  assert.equal((await worker.fetch(request("vote"), {
    EVENT_LIMIT: { limit: async () => { throw Error("offline"); } },
    COUNTERS: { record: async () => true },
  })).status, 503);
});
