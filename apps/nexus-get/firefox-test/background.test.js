// The add-on's decisions, with a stand-in for Firefox. Run: node --test
"use strict";

const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const SOURCE = fs.readFileSync(path.join(__dirname, "../firefox/background.js"), "utf8");
const URL = "http://files.example/big.iso";
// Firefox tells of a download before or after the answer it comes from: seen in
// Firefox ESR, it was before. Every test runs in both orders.
let early = true;
function both(name, run) {
  for (const order of [true, false]) {
    test(`${name} (${order ? "download" : "answer"} first)`, async () => {
      early = order;
      await run();
    });
  }
}
const settle = () => new Promise((done) => setImmediate(done));

function event() {
  const listeners = [];
  return {
    addListener: (f) => listeners.push(f),
    fire: (...args) => listeners.forEach((f) => f(...args)),
  };
}

function firefox({ host = true } = {}) {
  const did = [];
  const posted = [];
  const downloads = new Map();
  let port = null;
  const browser = {
    webRequest: {
      onSendHeaders: event(),
      onHeadersReceived: event(),
      onErrorOccurred: event(),
    },
    runtime: {
      id: "nexus-get@nexusos.org",
      connectNative() {
        port = {
          onMessage: event(),
          onDisconnect: event(),
          postMessage: (m) => posted.push(m),
          disconnect: () => did.push("disconnect"),
        };
        if (!host) setImmediate(() => port.onDisconnect.fire());
        return port;
      },
    },
    downloads: {
      onCreated: event(),
      search: async ({ id }) => [downloads.get(id)].filter(Boolean),
      cancel: async (id) => did.push(`cancel ${id}`),
      erase: async ({ id }) => did.push(`erase ${id}`),
      download: async (o) => did.push(`download ${o.url} ${o.filename} ${JSON.stringify(o.headers)}`),
    },
    browserAction: { onClicked: event(), setBadgeText: ({ text }) => (browser.badge = text) },
  };
  vm.runInNewContext(SOURCE, { browser, setTimeout, Date });
  // A request as Firefox makes it, and the download that comes of it.
  const get = async ({ id = 1, url = URL, size = 80_000_000, method = "GET", incognito = false,
    filename = "/home/p/Downloads/big.iso", status = 200 } = {}) => {
    const requestId = `r${id}`;
    browser.webRequest.onSendHeaders.fire({
      requestId, url, method, incognito,
      requestHeaders: [
        { name: "Cookie", value: "a=1" },
        { name: "Referer", value: "http://files.example/" },
        { name: "User-Agent", value: "Firefox" },
        { name: "X-Other", value: "no" },
      ],
    });
    // Told first, its size is not known yet.
    const item = { id, url, filename, totalBytes: early ? -1 : size, incognito, state: "in_progress" };
    downloads.set(id, item);
    if (early) browser.downloads.onCreated.fire(item);
    browser.webRequest.onHeadersReceived.fire({
      requestId, url, statusCode: status,
      responseHeaders: [{ name: "Content-Length", value: String(size) }],
    });
    if (!early) browser.downloads.onCreated.fire(item);
    await settle();
    return item;
  };
  const say = async (m) => {
    port.onMessage.fire(m);
    await settle();
    await settle();
  };
  return { browser, did, posted, downloads, get, say, die: async () => {
    port.onDisconnect.fire();
    await settle();
  } };
}

async function handedOver(f) {
  await f.get();
  await f.say({ type: "answer", id: 1, boost: true });
  await f.say({ type: "started", id: 1 });
}

both("a large file is handed over, then Firefox's own is stopped", async () => {
  const f = firefox();
  await f.get();
  assert.deepStrictEqual(f.posted.map((m) => m.type), ["ask"]);
  assert.ok(!JSON.stringify(f.posted).includes("a=1"), "no cookie before Boost is there");
  await f.say({ type: "answer", id: 1, boost: true });
  const job = f.posted[1];
  assert.strictEqual(job.type, "get");
  assert.strictEqual(job.url, URL);
  assert.strictEqual(job.path, "/home/p/Downloads/big.iso");
  assert.strictEqual(job.size, 80_000_000);
  assert.strictEqual(job.cookie, "a=1");
  assert.strictEqual(job.userAgent, "Firefox");
  assert.ok(!("X-Other" in job));
  assert.deepStrictEqual(f.did, [], "Firefox goes on until nexus-get has begun");
  await f.say({ type: "started", id: 1 });
  assert.deepStrictEqual(f.did, ["cancel 1", "erase 1"]);
  assert.strictEqual(f.posted[2].type, "taken");
  await f.say({ type: "progress", id: 1, percent: 42 });
  assert.strictEqual(f.browser.badge, "42%");
  await f.say({ type: "done", id: 1 });
  assert.strictEqual(f.browser.badge, "");
  assert.strictEqual(f.did.at(-1), "disconnect");
});

both("left to Firefox: small, POST, private, open with, not 200", async () => {
  for (const what of [
    { size: 49_000_000 },
    { method: "POST" },
    { incognito: true },
    { filename: "/tmp/mozilla_p0/big.iso" },
    { status: 206 },
  ]) {
    const f = firefox();
    await f.get(what);
    assert.deepStrictEqual(f.posted, [], JSON.stringify(what));
    assert.deepStrictEqual(f.did, []);
  }
});

both("Boost off, or refused: Firefox goes on", async () => {
  let f = firefox();
  await f.get();
  await f.say({ type: "answer", id: 1, boost: false });
  assert.deepStrictEqual(f.posted.map((m) => m.type), ["ask"]);
  assert.deepStrictEqual(f.did, ["disconnect"]);
  f = firefox();
  await f.get();
  await f.say({ type: "answer", id: 1, boost: true });
  await f.say({ type: "refused", id: 1 });
  assert.deepStrictEqual(f.did, ["disconnect"]);
});

both("no host: Firefox goes on", async () => {
  const f = firefox({ host: false });
  await f.get();
  await settle();
  assert.deepStrictEqual(f.did, []);
});

both("finished or cancelled before nexus-get began: ours is dropped", async () => {
  for (const change of [{ state: "complete" }, { state: "interrupted", error: "USER_CANCELED" }]) {
    const f = firefox();
    const item = await f.get();
    await f.say({ type: "answer", id: 1, boost: true });
    Object.assign(item, change);
    await f.say({ type: "started", id: 1 });
    assert.strictEqual(f.posted.at(-1).type, "cancel");
    assert.deepStrictEqual(f.did, ["disconnect"]);
  }
});

both("a failure or a host that dies gives the download back to Firefox", async () => {
  for (const end of [(f) => f.say({ type: "failed", id: 1 }), (f) => f.die()]) {
    const f = firefox();
    await handedOver(f);
    await end(f);
    const back = f.did.filter((d) => d.startsWith("download"));
    assert.strictEqual(back.length, 1);
    assert.ok(back[0].startsWith(`download ${URL} big.iso`), back[0]);
    assert.ok(back[0].includes("Referer"));
    // And that one is not taken over again.
    await f.get({ id: 2 });
    assert.strictEqual(f.posted.filter((m) => m.type === "ask").length, 1);
  }
});

both("cancelled by the person in our window: not started again", async () => {
  const f = firefox();
  await handedOver(f);
  await f.say({ type: "cancelled", id: 1 });
  assert.ok(!f.did.some((d) => d.startsWith("download")));
});
