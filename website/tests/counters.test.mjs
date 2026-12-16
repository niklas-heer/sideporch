import test from "node:test";
import assert from "node:assert/strict";
import { config } from "../middleware.js";
import worker, { relay } from "../counters/relay.mjs";

const origin = "https://sideporch.app";
const receiver = "https://sideporch-counts.niklas-heer.workers.dev";
const names = ["view", "reply", "vote", "demo", "install", "docs", "github"];
function request(action, headers = {}, body, host = origin) {
  return new Request(`${host}/_events/${action}/`, {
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

test("Vercel forwards only the action to the matching Worker binding", async () => {
  assert.equal(config.matcher, "/_events/:path*");
  const recorded = [];
  for (const name of names) {
    const response = await relay(request(name), (url, init) => {
      assert.equal(url, receiver + "/_events/" + name);
      assert.equal(init.redirect, "error");
      assert.equal(init.body, undefined);
      assert.deepEqual(init.headers, { "X-Sideporch-Event": "1" });
      return worker.fetch(new Request(url, init), {
        EVENT_LIMIT: { limit: async ({ key }) => ({ success: key === name }) },
        COUNTERS: { record: async value => Boolean(recorded.push(value)) },
      });
    });
    assert.equal(response.status, 204);
  }
  assert.deepEqual(recorded, names);
});

test("check the public Host, privacy headers and real stream contents", async () => {
  let sends = 0;
  const send = async () => {
    sends++;
    return new Response(null, { status: 204 });
  };
  const host = "sideporch.app";
  const proxy = "http://localhost:3000";
  const stream = new ReadableStream({ start(c) { c.close(); } });
  assert.equal((await relay(request("reply", { host }, stream, proxy), send)).status, 204);
  assert.equal(sends, 1);
  for (const invalid of [
    request("unknown"), request("view?reply=private"),
    request("demo", {}, undefined, "https://preview.example"),
    request("view", { origin: "https://evil.example" }),
    request("view", { host: "preview.example" }),
    request("view", { "x-forwarded-host": host }, undefined, proxy),
    request("reply", { "sec-fetch-site": "cross-site" }),
    request("vote", { "x-site-event": "" }),
    request("reply", { "user-agent": "HeadlessChrome" }),
    request("reply", { dnt: "1" }), request("vote", { "sec-gpc": "1" }),
    request("install", { "content-length": "0" }, "text"),
    request("install", {}, "text"), new Request(origin + "/_events/view/"),
  ]) await relay(invalid, send);
  assert.equal(sends, 1);
  assert.equal((await relay(request("vote"), async () => { throw Error("offline"); })).status, 503);
});

test("the public receiver enforces the marker, origin, empty body and rate limit", async () => {
  const marker = { "x-sideporch-event": "1" };
  const url = receiver + "/_events/view";
  const post = (headers = {}, body) => new Request(url, { method: "POST", headers: { ...marker, ...headers }, body });
  let limited = 0;
  let writes = 0;
  const env = {
    EVENT_LIMIT: { limit: async () => ({ success: ++limited > 1 }) },
    COUNTERS: { record: async () => { writes++; return false; } },
  };
  for (const invalid of [
    new Request(url), new Request(url + "?query", { method: "POST", headers: marker }),
    new Request(url, { method: "POST" }), post({ origin }), post({}, "text"),
    post({ dnt: "1" }), post({ "sec-gpc": "1" }),
  ]) await worker.fetch(invalid, env);
  assert.equal(limited, 0);
  assert.equal((await worker.fetch(post(), env)).status, 204);
  assert.equal(writes, 0);
  assert.equal((await worker.fetch(post(), env)).status, 503);
  assert.equal(writes, 1);
});
