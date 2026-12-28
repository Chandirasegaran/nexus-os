// Hands large downloads to nexus-get (docs/downloads.md).
//
// The rule: Firefox's own download is cancelled only after nexus-get has begun
// its own, and is started again if that one fails. Nothing is stored, nothing
// is logged, and private windows are not looked at.
"use strict";

const HOST = "org.nexusos.get";
// From about 50 MB.
const LARGE = 50_000_000;
// How long what was sent with a request waits for its download to show up.
const KEPT = 300_000;
// And how long a download waits for its answer: Firefox often tells of the
// download first.
const LATE = 10_000;
const WEB = { urls: ["http://*/*", "https://*/*"], types: ["main_frame", "sub_frame", "other"] };
const SENT = {
  cookie: "cookie",
  authorization: "authorization",
  referer: "referer",
  "user-agent": "userAgent",
  "accept-language": "acceptLanguage",
};

const sent = new Map(); // request id -> headers of a GET that runs
const large = new Map(); // address -> headers and size of a large answer
const waiting = new Map(); // address -> download whose answer we have not heard of
const jobs = new Map(); // Firefox's download id -> job
const again = new Set(); // addresses we gave back to Firefox
let port = null;

// What Firefox itself sent: the right cookies, container and referrer.
browser.webRequest.onSendHeaders.addListener(
  (request) => {
    sent.delete(request.requestId);
    if (request.method !== "GET" || request.incognito) return;
    const headers = {};
    for (const { name, value } of request.requestHeaders) {
      const key = SENT[name.toLowerCase()];
      if (key) headers[key] = value;
    }
    sent.set(request.requestId, headers);
  },
  WEB,
  ["requestHeaders"],
);

browser.webRequest.onHeadersReceived.addListener(
  (answer) => {
    const headers = sent.get(answer.requestId);
    // A redirect sends again, to the next address.
    if (answer.statusCode >= 300 && answer.statusCode < 400) return;
    sent.delete(answer.requestId);
    large.delete(answer.url);
    if (!headers || answer.statusCode !== 200) return;
    const value = (wanted) =>
      answer.responseHeaders.find((h) => h.name.toLowerCase() === wanted)?.value;
    const size = Number(value("content-length"));
    if (!(size >= LARGE) || value("content-encoding")) return;
    large.set(answer.url, { headers, size, at: Date.now() });
    const early = waiting.get(answer.url);
    waiting.delete(answer.url);
    if (early && Date.now() - early.at <= LATE) consider(early.item);
    for (const [url, one] of large) {
      if (large.size <= 20 && Date.now() - one.at <= KEPT) break;
      large.delete(url);
    }
  },
  WEB,
  ["responseHeaders"],
);

browser.webRequest.onErrorOccurred.addListener((request) => sent.delete(request.requestId), WEB);

function connect() {
  if (port) return port;
  const opened = browser.runtime.connectNative(HOST);
  port = opened;
  opened.onMessage.addListener(heard);
  // No host, or it died. What it had taken over, Firefox downloads itself.
  opened.onDisconnect.addListener(() => {
    if (port !== opened) return;
    port = null;
    for (const job of [...jobs.values()]) {
      if (job.state === "taken") giveBack(job);
      drop(job);
    }
  });
  return port;
}

function post(message) {
  try {
    connect().postMessage(message);
    return true;
  } catch {
    return false;
  }
}

function drop(job) {
  jobs.delete(job.item.id);
  badge();
  if (jobs.size === 0 && port) {
    port.disconnect();
    port = null;
  }
}

function badge() {
  let done = 0;
  let all = 0;
  for (const job of jobs.values()) {
    if (job.state !== "taken") continue;
    done += (job.size * (job.percent || 0)) / 100;
    all += job.size;
  }
  browser.browserAction.setBadgeText({ text: all ? `${Math.floor((done * 100) / all)}%` : "" });
}

browser.downloads.onCreated.addListener((item) => {
  if (item.incognito || item.byExtensionId === browser.runtime.id) return;
  if (large.has(item.url)) {
    consider(item);
    return;
  }
  waiting.delete(item.url);
  waiting.set(item.url, { item, at: Date.now() });
  for (const [url, one] of waiting) {
    if (waiting.size <= 20 && Date.now() - one.at <= LATE) break;
    waiting.delete(url);
  }
});

// A download, and the large answer it comes from.
function consider(item) {
  const request = large.get(item.url);
  large.delete(item.url);
  if (again.delete(item.url) || Date.now() - request.at > KEPT) return;
  // "Open with": Firefox opens its own copy from its temporary folder.
  if (/^\/(var\/)?tmp\/mozilla/.test(item.filename)) return;
  const size = item.totalBytes > 0 ? item.totalBytes : request.size;
  const job = { item, size, headers: request.headers, state: "asking" };
  jobs.set(item.id, job);
  // Cookies leave only when Boost shares two lines now.
  if (!post({ type: "ask", id: item.id })) drop(job);
}

function heard(message) {
  const job = jobs.get(message.id);
  if (!job) return;
  switch (message.type) {
    case "answer":
      if (job.state !== "asking") break;
      if (!message.boost) {
        drop(job);
        break;
      }
      job.state = "starting";
      job.referer = job.headers.referer;
      post({
        ...job.headers,
        type: "get",
        id: message.id,
        url: job.item.url,
        path: job.item.filename,
        size: job.size,
      });
      delete job.headers;
      break;
    case "started":
      if (job.state === "starting") takeOver(job);
      break;
    case "progress":
      job.percent = message.percent;
      badge();
      break;
    case "failed":
      if (job.state === "taking") {
        job.failed = true;
        break;
      }
      if (job.state === "taken") giveBack(job);
      drop(job);
      break;
    case "refused":
    case "done":
    case "cancelled":
      drop(job);
      break;
  }
}

// nexus-get has begun: stop Firefox's own download.
async function takeOver(job) {
  const id = job.item.id;
  job.state = "taking";
  let mine = false;
  try {
    const [now] = await browser.downloads.search({ id });
    // Finished first, or the person cancelled it: then ours is not wanted.
    if (now && now.state !== "complete" && now.error !== "USER_CANCELED") {
      await browser.downloads.cancel(id);
      mine = true;
    }
  } catch {
    // It could not be cancelled, so Firefox keeps it.
  }
  if (!mine) {
    if (jobs.get(id) === job) {
      post({ type: "cancel", id });
      drop(job);
    }
    return;
  }
  // The host may have gone, or failed, while Firefox was stopping.
  if (jobs.get(id) !== job || job.failed) {
    giveBack(job);
    drop(job);
  } else {
    job.state = "taken";
    post({ type: "taken", id });
    badge();
  }
  await browser.downloads.erase({ id }).catch(() => {});
}

// Firefox downloads it from the start, as if we had not been there.
async function giveBack(job) {
  const { url, filename, cookieStoreId } = job.item;
  again.add(url);
  const options = { url, conflictAction: "uniquify", saveAs: false };
  if (job.referer) options.headers = [{ name: "Referer", value: job.referer }];
  if (cookieStoreId && cookieStoreId !== "firefox-default") options.cookieStoreId = cookieStoreId;
  const name = filename.split("/").pop();
  try {
    await browser.downloads.download({ ...options, filename: name });
  } catch {
    // A name Firefox does not take: it chooses one.
    await browser.downloads.download(options).catch(() => {
      browser.browserAction.setBadgeText({ text: "!" });
    });
  }
}

browser.browserAction.onClicked.addListener(() => {
  if (!post({ type: "show" })) return;
  // Long enough for the window to be opened.
  setTimeout(() => {
    if (jobs.size === 0 && port) {
      port.disconnect();
      port = null;
    }
  }, 5000);
});

// Test branch only.
const nx = (...a) => { dump(`NXDBG ${a.join(" ")}\n`); };
function dump(t) { console.error(t); }
nx("loaded");
browser.webRequest.onHeadersReceived.addListener((d) => nx("head", d.statusCode, d.type, d.url, "len", d.responseHeaders.filter((h) => /length|encoding/i.test(h.name)).map((h) => h.value)), WEB, ["responseHeaders"]);
browser.downloads.onCreated.addListener((i) => nx("created", i.url, i.filename, i.totalBytes, "large", large.size, "jobs", jobs.size));
browser.downloads.onChanged.addListener((i) => nx("changed", JSON.stringify(i)));
