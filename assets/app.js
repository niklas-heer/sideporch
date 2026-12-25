// Sideporch's only page script. Pages work without it; it adds live
// updates, sending without a page reload, reactions in place, the emoji
// picker, push notifications, local times, drafts and copy buttons.
"use strict";

(() => {
  const app = document.getElementById("app");
  document.documentElement.dataset.script = "";
  // Touch keyboards: Enter makes a new line instead of sending.
  const touch = matchMedia("(pointer: coarse)").matches;
  const GROUP_WINDOW_MS = 5 * 60 * 1000;
  const timeFormat = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" });
  const dateFormat = new Intl.DateTimeFormat(undefined, { dateStyle: "medium" });
  const fullFormat = new Intl.DateTimeFormat(undefined, { dateStyle: "full", timeStyle: "short" });
  const dateTimeFormat = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
  const dayFormat = new Intl.DateTimeFormat(undefined, { weekday: "long", month: "long", day: "numeric" });
  const dayYearFormat = new Intl.DateTimeFormat(undefined, { weekday: "long", month: "long", day: "numeric", year: "numeric" });

  // Sign-up forms carry a proof-of-work challenge: find a nonce whose
  // SHA-256 of "challenge:nonce" starts with enough zero bits. A moment of
  // work for a person, a real cost for bots signing up by the thousand.
  const K = new Uint32Array([
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
  ]);
  // The first word of SHA-256 over ASCII `text`, enough to count zero bits
  // up to 32.
  function sha256FirstWord(text) {
    const length = text.length;
    const blocks = ((length + 9 + 63) >> 6) << 4;
    const words = new Uint32Array(blocks);
    for (let i = 0; i < length; i++) words[i >> 2] |= text.charCodeAt(i) << (24 - (i & 3) * 8);
    words[length >> 2] |= 0x80 << (24 - (length & 3) * 8);
    words[blocks - 1] = length * 8;
    const h = new Uint32Array([0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]);
    const w = new Uint32Array(64);
    for (let block = 0; block < blocks; block += 16) {
      for (let i = 0; i < 16; i++) w[i] = words[block + i];
      for (let i = 16; i < 64; i++) {
        const a = w[i - 15], b = w[i - 2];
        const s0 = ((a >>> 7) | (a << 25)) ^ ((a >>> 18) | (a << 14)) ^ (a >>> 3);
        const s1 = ((b >>> 17) | (b << 15)) ^ ((b >>> 19) | (b << 13)) ^ (b >>> 10);
        w[i] = w[i - 16] + s0 + w[i - 7] + s1;
      }
      let [a, b, c, d, e, f, g, hh] = h;
      for (let i = 0; i < 64; i++) {
        const S1 = ((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7));
        const t1 = (hh + S1 + ((e & f) ^ (~e & g)) + K[i] + w[i]) | 0;
        const S0 = ((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10));
        const t2 = (S0 + ((a & b) ^ (a & c) ^ (b & c))) | 0;
        hh = g; g = f; f = e; e = (d + t1) | 0; d = c; c = b; b = a; a = (t1 + t2) | 0;
      }
      h[0] += a; h[1] += b; h[2] += c; h[3] += d; h[4] += e; h[5] += f; h[6] += g; h[7] += hh;
    }
    return h[0];
  }
  for (const form of document.querySelectorAll("form[data-proof]")) {
    const challenge = form.dataset.proof;
    const bits = Number(form.dataset.proofBits);
    const status = form.querySelector("[data-proof-status]");
    let nonce = 0;
    let solved = false;
    let submitWhenSolved = false;
    const work = () => {
      const until = performance.now() + 30;
      while (performance.now() < until) {
        for (let i = 0; i < 2000; i++, nonce++) {
          if (Math.clz32(sha256FirstWord(`${challenge}:${nonce}`)) >= bits) {
            form.elements.proof.value = String(nonce);
            solved = true;
            if (status) status.textContent = "";
            if (submitWhenSolved) form.requestSubmit();
            return;
          }
        }
      }
      setTimeout(work, 0);
    };
    work();
    form.addEventListener("submit", (event) => {
      if (solved) return;
      event.preventDefault();
      submitWhenSolved = true;
      if (status) status.textContent = "Checking that you're not a bot…";
    });
  }

  // Hover cards: pointing at a name or picture in chat, or tabbing to a
  // name, shows who that is. Touch screens follow the link instead.
  const cardBox = document.createElement("div");
  cardBox.className = "person-card";
  cardBox.hidden = true;
  document.body.append(cardBox);
  const cards = new Map();
  let cardTimer = 0;
  let cardAnchor = null;
  function loadCard(id) {
    if (!cards.has(id)) cards.set(id, fetch(`/people/${id}/card`).then((response) => (response.ok ? response.text() : "")).catch(() => ""));
    return cards.get(id);
  }
  function placeCard(anchor) {
    const box = anchor.getBoundingClientRect();
    const width = cardBox.offsetWidth;
    const height = cardBox.offsetHeight;
    cardBox.style.left = `${Math.max(8, Math.min(box.left, innerWidth - width - 8))}px`;
    const below = box.bottom + 6;
    cardBox.style.top = `${below + height > innerHeight - 8 ? Math.max(8, box.top - height - 6) : below}px`;
  }
  function showCard(anchor) {
    clearTimeout(cardTimer);
    cardAnchor = anchor;
    cardTimer = setTimeout(async () => {
      const html = await loadCard(anchor.dataset.personCard);
      if (!html || cardAnchor !== anchor) return;
      cardBox.innerHTML = html;
      cardBox.hidden = false;
      placeCard(anchor);
    }, 350);
  }
  function hideCard(delay = 200) {
    clearTimeout(cardTimer);
    cardTimer = setTimeout(() => {
      if (cardBox.matches(":hover") || cardBox.contains(document.activeElement)) return;
      cardBox.hidden = true;
      cardAnchor = null;
    }, delay);
  }
  document.addEventListener("pointerover", (event) => {
    if (event.pointerType !== "mouse") return;
    const anchor = event.target.closest?.("[data-person-card]");
    if (anchor && anchor !== cardAnchor) showCard(anchor);
  });
  document.addEventListener("pointerout", (event) => {
    const anchor = event.target.closest?.("[data-person-card]");
    if (anchor && !anchor.contains(event.relatedTarget)) hideCard();
  });
  cardBox.addEventListener("pointerleave", () => hideCard());
  document.addEventListener("focusin", (event) => {
    const anchor = event.target.closest?.("a[data-person-card]:not([tabindex='-1'])");
    if (anchor) showCard(anchor);
    else if (!cardBox.contains(event.target)) hideCard(0);
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && !cardBox.hidden) {
      cardBox.hidden = true;
      cardAnchor = null;
    }
  });
  document.addEventListener("scroll", () => {
    if (!cardBox.hidden) hideCard(0);
  }, true);

  // The note about a new trust level goes away without leaving the page.
  for (const note of document.querySelectorAll("form[data-level-up]")) {
    note.addEventListener("submit", (event) => {
      event.preventDefault();
      fetch(note.action, { method: "POST", headers: { "x-sideporch-fetch": "1" } }).finally(() => note.remove());
    });
  }

  function localizeTimes(root) {
    for (const time of root.querySelectorAll("time[datetime]")) {
      const date = new Date(time.getAttribute("datetime"));
      if (Number.isNaN(date.getTime())) continue;
      const format = { date: dateFormat, datetime: dateTimeFormat }[time.dataset.format] || timeFormat;
      time.textContent = format.format(date);
      time.title = fullFormat.format(date);
    }
  }

  // Mermaid is large, so it loads only when a page shows a diagram.
  let mermaid = null;
  // A diagram can name pictures and styles to load from other sites, which
  // would tell them who reads the message. Such a diagram stays text.
  const loadsElsewhere = /<\s*(?:img|image|link|style|iframe|video|audio|object|embed)\b|\bimg\s*:|url\s*\(|@import|themeCSS/i;
  function drawDiagrams(root) {
    const blocks = [...root.querySelectorAll("pre.mermaid:not([data-processed])")].filter((block) => !loadsElsewhere.test(block.textContent));
    if (blocks.length === 0) return;
    mermaid ||= new Promise((resolve, reject) => {
      const script = document.createElement("script");
      script.src = "/assets/mermaid.js?v=12.0.0";
      script.onload = () => {
        const dark = document.documentElement.classList.contains("dark");
        globalThis.mermaid.initialize({ startOnLoad: false, securityLevel: "strict", theme: dark ? "dark" : "neutral" });
        resolve(globalThis.mermaid);
      };
      script.onerror = reject;
      document.head.append(script);
    });
    mermaid
      .then((library) => library.run({ nodes: blocks, suppressErrors: true }))
      .catch((error) => console.warn("sideporch: diagrams unavailable", error));
  }

  function scrollToEnd(scroller) {
    if (scroller) scroller.scrollTop = scroller.scrollHeight;
  }

  // A message's toolbar shows under the pointer, and for keyboard focus
  // inside the message. A click leaves focus behind too (on a reaction, a
  // link, or the toolbar button a closed picker hands it back to), which
  // must not keep the toolbar open: base.css reads this mark, set while a
  // pointer is in use and cleared when Tab moves focus.
  document.addEventListener("pointerdown", () => (document.documentElement.dataset.pointer = ""), true);
  document.addEventListener(
    "keydown",
    (event) => {
      if (event.key === "Tab" || event.target.matches?.("li[data-message-id]")) delete document.documentElement.dataset.pointer;
    },
    true,
  );
  // While a toolbar button's picker or menu is open, the button says so
  // and its toolbar stays (base.css): closing hands focus back to the
  // button, which has to be there to take it.
  const openers = new Map();
  function markOpener(popover, trigger) {
    if (!openers.has(popover)) {
      popover.addEventListener("toggle", (event) => {
        if (event.newState !== "closed" || popover.matches(":popover-open")) return;
        openers.get(popover)?.removeAttribute("aria-expanded");
        openers.set(popover, null);
      });
    }
    openers.get(popover)?.removeAttribute("aria-expanded");
    openers.set(popover, trigger);
    trigger.setAttribute("aria-expanded", "true");
  }

  function nearEnd(scroller) {
    return !scroller || scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 120;
  }

  // A list that shows its end keeps showing it when something in it changes
  // height in place: a poll gaining votes, an edit, a link preview, new
  // reactions, a picture loading, or the composer below growing. Scrolling
  // up lets go of the end, as it does for new messages.
  function keepAtEnd(scroller) {
    if (!scroller || !("ResizeObserver" in window)) return;
    let atEnd = nearEnd(scroller);
    scroller.addEventListener("scroll", () => (atEnd = nearEnd(scroller)), { passive: true });
    const observer = new ResizeObserver(() => {
      if (atEnd) scrollToEnd(scroller);
    });
    observer.observe(scroller);
    for (const child of scroller.children) observer.observe(child);
  }

  // The day a moment falls on here, as YYYY-MM-DD.
  function dayOf(ms) {
    const date = new Date(ms);
    return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
  }

  // "Today", "Yesterday", or the date, with its year when that isn't this one.
  function dayLabel(ms) {
    const day = new Date(ms);
    day.setHours(0, 0, 0, 0);
    const today = new Date();
    today.setHours(0, 0, 0, 0);
    // Rounded, because a day with a clock change isn't 24 hours long.
    const ago = Math.round((today - day) / 86400000);
    if (ago === 0) return "Today";
    if (ago === 1) return "Yesterday";
    return (day.getFullYear() === today.getFullYear() ? dayFormat : dayYearFormat).format(day);
  }

  // Puts a divider above the first message of each day in a scroller's
  // lists and removes the ones no longer needed. The server draws them in
  // the time zone it last heard of; this uses the browser's, like the times
  // next to messages, and runs again when messages come or go.
  function markDays(scroller) {
    const template = document.getElementById("day-divider");
    if (!scroller || !template) return;
    const unused = new Set(scroller.querySelectorAll("ol > li[data-day]"));
    let previous = null;
    for (const item of scroller.querySelectorAll("ol > li[data-message-id]")) {
      const created = Number(item.dataset.created);
      const day = dayOf(created);
      if (day !== previous) {
        let divider = item.previousElementSibling;
        if (!divider?.matches("li[data-day]")) {
          divider = template.content.firstElementChild.cloneNode(true);
          item.before(divider);
        }
        unused.delete(divider);
        divider.dataset.day = day;
        const label = divider.querySelector("[data-day-label]");
        const text = dayLabel(created);
        if (label.textContent !== text) label.textContent = text;
      }
      previous = day;
    }
    for (const divider of unused) divider.remove();
  }
  function markAllDays() {
    markDays(document.getElementById("scroller"));
    markDays(document.getElementById("thread-scroller"));
  }

  // A send's id, which the server keeps so a retried send is stored once.
  // Random hex, because crypto.randomUUID is missing on plain-http pages.
  function newSendId() {
    return [...crypto.getRandomValues(new Uint8Array(16))].map((byte) => byte.toString(16).padStart(2, "0")).join("");
  }

  // The wait before retry number `attempt` (from 0): exponential, capped, with jitter.
  function backoff(attempt, cap) {
    return Math.min(cap, 1000 * 2 ** attempt) * (0.5 + Math.random() / 2);
  }

  // Posts `body`. A message may be retried only after a network failure or
  // a 5xx answer, so this sends the same body and id again, with backoff,
  // until there is a definitive answer or it gives up. Answers below 500
  // are final, whatever they say. Resolves to the last response, or null.
  const SEND_ATTEMPTS = 4;
  async function postUntilAnswered(url, body, retried) {
    for (let attempt = 0; ; attempt += 1) {
      const response = await fetch(url, { method: "POST", headers: { "x-sideporch-fetch": "1" }, body }).catch(() => null);
      if ((response && response.status < 500) || !retried || attempt + 1 >= SEND_ATTEMPTS) return response;
      await new Promise((resolve) => setTimeout(resolve, backoff(attempt, 8000)));
    }
  }

  // Groups consecutive messages by author within a day, as the server does
  // when it renders a list.
  function regroup(list) {
    let previous = null;
    for (const item of list.children) {
      // Day dividers sit between the messages.
      if (item.dataset.messageId === undefined) continue;
      // A quote belongs right under its author's name.
      const grouped =
        previous !== null &&
        item.dataset.quotes === undefined &&
        previous.dataset.author === item.dataset.author &&
        Number(item.dataset.created) - Number(previous.dataset.created) < GROUP_WINDOW_MS &&
        dayOf(Number(item.dataset.created)) === dayOf(Number(previous.dataset.created));
      if (grouped) item.dataset.compact = "";
      else delete item.dataset.compact;
      previous = item;
    }
  }

  // Places server-rendered messages in id order. A message already on the
  // page is left alone, so one that arrives both live and in a catch-up
  // appears once.
  function appendMessages(list, htmls, scroller) {
    const follow = nearEnd(scroller);
    const added = htmls.map((html) => placeMessage(list, html)).filter(Boolean);
    if (added.length === 0) return;
    markDays(scroller);
    regroup(list);
    keepTabStop(scroller);
    if (follow) scrollToEnd(scroller);
    announce(added);
  }
  function placeMessage(list, html) {
    const template = document.createElement("template");
    template.innerHTML = html.trim();
    const item = template.content.firstElementChild;
    if (!item || document.getElementById(item.id)) return null;
    localizeTimes(item);
    markOwnReactions(item);
    drawDiagrams(item);
    // New messages come last; a catch-up can add one older than a live one.
    // Day dividers are skipped here and put right by markDays.
    let before = list.lastElementChild;
    while (before && (before.dataset.messageId === undefined || Number(before.dataset.messageId) > Number(item.dataset.messageId))) {
      before = before.previousElementSibling;
    }
    if (before) before.after(item);
    else list.prepend(item);
    return item;
  }

  // Tells a screen reader what others wrote in the open conversation.
  // Several at once are only counted.
  let announcer = null;
  function announce(items) {
    const others = items.filter((item) => item.dataset.user !== app?.dataset.me);
    if (!announcer || others.length === 0) return;
    const line = document.createElement("p");
    if (others.length > 3) {
      line.textContent = `${others.length} new messages`;
    } else {
      line.textContent = others
        .map((item) => {
          const said = item.querySelector("[data-body]")?.textContent.replace(/\s+/g, " ").trim().slice(0, 300);
          return `${item.querySelector("[data-name]")?.textContent ?? "Someone"}: ${said || "shared something"}`;
        })
        .join("\n");
    }
    announcer.append(line);
    while (announcer.children.length > 10) announcer.firstElementChild.remove();
  }

  // Each conversation is one stop for the Tab key: the message last focused
  // with the arrow keys, or else the newest. From a message, Tab goes on to
  // its links and toolbar.
  function keepTabStop(scroller) {
    if (!scroller) return;
    const stops = scroller.querySelectorAll('li[data-message-id][tabindex="0"]');
    if (stops.length === 1 && stops[0].contains(document.activeElement)) return;
    for (const stop of stops) stop.removeAttribute("tabindex");
    [...scroller.querySelectorAll("li[data-message-id]")].at(-1)?.setAttribute("tabindex", "0");
  }
  function focusMessage(scroller, item) {
    for (const stop of scroller.querySelectorAll('li[data-message-id][tabindex="0"]')) stop.removeAttribute("tabindex");
    item.tabIndex = 0;
    item.focus({ preventScroll: true });
    item.scrollIntoView({ block: "nearest" });
  }
  function setupMessageKeys(scroller) {
    if (!scroller) return;
    keepTabStop(scroller);
    scroller.addEventListener("keydown", (event) => {
      const item = event.target;
      if (event.defaultPrevented || event.altKey || event.metaKey || event.ctrlKey || event.shiftKey) return;
      if (!item.matches?.("li[data-message-id]")) {
        // Escape goes from a message's buttons back to the message.
        const inside = event.key === "Escape" && !document.querySelector(":popover-open") && item.closest?.(".message-tools")?.closest("li[data-message-id]");
        if (inside) {
          event.preventDefault();
          event.stopPropagation();
          focusMessage(scroller, inside);
        }
        return;
      }
      const items = [...scroller.querySelectorAll("li[data-message-id]")];
      const at = items.indexOf(item);
      const next = { ArrowUp: items[at - 1], ArrowDown: items[at + 1], Home: items[0], End: items.at(-1) }[event.key];
      if (next) {
        event.preventDefault();
        focusMessage(scroller, next);
      } else if (event.key === "Enter") {
        event.preventDefault();
        item.querySelector(".message-tools [data-actions]")?.click();
      }
    });
  }

  // Reactions and polls are rendered once for everyone; mark the viewer's
  // own reactions, votes and ranking, and offer to end their own polls.
  function markOwnReactions(root) {
    const me = app?.dataset.me;
    for (const button of root.querySelectorAll("[data-users]")) {
      const mine = button.dataset.users.split(",").includes(me);
      button.setAttribute("aria-pressed", mine ? "true" : "false");
    }
    for (const form of root.querySelectorAll("form[data-rank-form]")) {
      let ranking = [];
      try {
        ranking = JSON.parse(form.dataset.ballots || "{}")[me] || [];
      } catch {}
      for (const select of form.querySelectorAll("select")) {
        const option = Number(select.name.slice(1));
        const place = ranking.indexOf(option);
        select.value = place === -1 ? "" : String(place + 1);
      }
      const save = form.querySelector("[data-rank-save]");
      if (save) save.hidden = true;
    }
    for (const close of root.querySelectorAll("form[data-poll-close]")) {
      close.hidden = !(close.dataset.pollClose === me || app?.dataset.admin !== undefined);
    }
  }

  // Ranks save as soon as they change. Giving an option a rank another
  // option has swaps the two, so every rank stays unique.
  document.addEventListener("focusin", (event) => {
    const select = event.target.closest("form[data-rank-form] select");
    if (select) select.dataset.previous = select.value;
  });
  document.addEventListener("change", (event) => {
    const select = event.target.closest("form[data-rank-form] select");
    if (!select) return;
    const form = select.form;
    const previous = select.dataset.previous ?? "";
    if (select.value) {
      for (const other of form.querySelectorAll("select")) {
        if (other !== select && other.value === select.value) other.value = previous;
      }
    }
    select.dataset.previous = select.value;
    fetch(form.action, { method: "POST", headers: { "x-sideporch-fetch": "1" }, body: new URLSearchParams(new FormData(form)) })
      .then((response) => {
        if (!response.ok) toast("Your ranking wasn't saved. Try again.");
      })
      .catch(() => toast("Your ranking wasn't saved. Check your connection."));
  });

  // Why the server refused something, from the page it answers with.
  const refusalIn = (page) => new DOMParser().parseFromString(page, "text/html").querySelector("main p, p")?.textContent ?? "";

  // The poll form posts in the background and closes when the poll is up.
  document.addEventListener("submit", async (event) => {
    const form = event.target.closest("form[data-poll-form]");
    if (!form) return;
    event.preventDefault();
    const error = form.querySelector("[data-poll-error]");
    const body = new URLSearchParams(new FormData(form));
    const reply = replies.get(composerFor(form.elements.parent_id?.value));
    body.set("quote_id", reply?.id() ?? "");
    const response = await fetch(form.action, {
      method: "POST",
      headers: { "x-sideporch-fetch": "1" },
      body,
    }).catch(() => null);
    if (response?.ok) {
      reply?.sent(body.get("quote_id"));
      form.reset();
      error.classList.add("hidden");
      form.closest("[popover]")?.hidePopover();
      return;
    }
    const page = response ? await response.text() : "";
    const message = refusalIn(page);
    error.textContent = response ? message || "That poll didn't work. Check it and try again." : "That didn't work. Check your connection.";
    error.classList.remove("hidden");
  });

  function replaceReactions(messageId, html) {
    const current = document.getElementById(`reactions-${messageId}`);
    if (!current) return;
    const template = document.createElement("template");
    template.innerHTML = html.trim();
    const next = template.content.firstElementChild;
    if (!next) return;
    markOwnReactions(next);
    current.replaceWith(next);
  }

  function replyLabel(count) {
    return count === 1 ? "1 reply" : `${count} replies`;
  }

  function updateReplyCount(parentId, count) {
    if (count === null || count === undefined) return;
    if (app.dataset.thread === String(parentId)) {
      const label = document.getElementById("thread-count");
      if (label) label.textContent = replyLabel(count);
    }
    const link = document.querySelector(`[data-reply-count="${parentId}"]`);
    if (!link) return;
    link.classList.toggle("hidden", count === 0);
    link.classList.toggle("inline-flex", count > 0);
    const label = link.querySelector("span");
    if (label) label.textContent = replyLabel(count);
  }

  // Every copy of a message on the page: the channel list and, for the
  // first message of an open thread, the thread panel.
  function messageCopies(id) {
    return [...document.querySelectorAll(`li[id="m${id}"]`)];
  }

  // Updates to messages that are being edited here, shown once that ends.
  const heldBack = new WeakMap();
  function replaceMessage(id, html) {
    for (const current of messageCopies(id)) {
      // Leave a message alone while someone edits it here.
      if (current.querySelector("form[data-edit]")) {
        heldBack.set(current, html);
        continue;
      }
      const template = document.createElement("template");
      template.innerHTML = html.trim();
      const next = template.content.firstElementChild;
      if (!next) return;
      if (current.dataset.compact !== undefined) next.dataset.compact = "";
      // Saved is personal, and live updates are rendered for everyone.
      if (current.dataset.saved !== undefined) next.dataset.saved = "";
      if (current.closest("aside") && !current.closest("#replies")) {
        next.querySelector("[data-reply-count]")?.remove();
        next.querySelector("[data-open-thread]")?.remove();
      }
      if (current.dataset.found !== undefined) next.dataset.found = "";
      // What the reader opened stays open, like a poll's "How the votes moved".
      const fresh = next.querySelectorAll("details");
      current.querySelectorAll("details").forEach((details, index) => {
        if (details.open && fresh[index]) fresh[index].open = true;
      });
      localizeTimes(next);
      markOwnReactions(next);
      drawDiagrams(next);
      const videos = [...current.querySelectorAll("[data-video]")];
      if (current.tabIndex === 0) next.tabIndex = 0;
      // Focus stays on the message, or on the same part of it.
      const parts = "a, button, summary, input, select";
      const focused = current.contains(document.activeElement);
      const part = [...current.querySelectorAll(parts)].indexOf(document.activeElement);
      current.replaceWith(next);
      if (focused) {
        const target = next.querySelectorAll(parts)[part] ?? next;
        if (target === next) next.tabIndex = 0;
        target.focus({ preventScroll: true });
      }
      // The same player moves over, so a reaction or edit doesn't stop it.
      for (const video of videos) {
        const source = video.querySelector("video").getAttribute("src");
        next.querySelector(`[data-video] video[src="${source}"]`)?.closest("[data-video]").replaceWith(video);
      }
    }
  }

  // Shows what the replies quoting message `id` say now: its new text, or
  // that it was deleted.
  function replaceQuotes(id, html) {
    if (!html) return;
    const template = document.createElement("template");
    template.innerHTML = html.trim();
    for (const current of document.querySelectorAll(`[data-quote="${id}"]`)) {
      current.replaceWith(template.content.firstElementChild.cloneNode(true));
    }
  }

  // Scrolls to a message and marks it for a moment. A mark that doesn't
  // move, so it also works for people who turned animations off.
  let foundTimer = 0;
  function showFound(item, { block = "center", stay = false } = {}) {
    clearTimeout(foundTimer);
    for (const other of document.querySelectorAll("li[data-found]")) delete other.dataset.found;
    if (!item) return;
    item.dataset.found = "";
    item.scrollIntoView({ block });
    // By id: a live update may have replaced the element meanwhile.
    if (!stay) foundTimer = setTimeout(() => messageCopies(item.dataset.messageId).forEach((copy) => delete copy.dataset.found), 3000);
  }

  // A quote goes to its original when that is on the page. Otherwise the
  // link opens the conversation around it.
  document.addEventListener("click", (event) => {
    const link = event.target.closest?.("a[data-quote]");
    if (!link || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const target = link.closest("#scroller, #thread-scroller")?.querySelector(`li[id="m${link.dataset.quote}"]`);
    if (!target) return;
    event.preventDefault();
    showFound(target);
    // From the keyboard or a screen reader, reading goes on from there.
    if (event.detail === 0) {
      target.tabIndex = -1;
      target.focus({ preventScroll: true });
    }
  });

  // Phones record formats that not every browser can play. A video without
  // a picture says so instead of staying black.
  function checkVideo(video) {
    const problem = video.closest("[data-video]")?.querySelector("[data-video-problem]");
    if (!problem || !(video.error || (video.readyState > 0 && video.videoWidth === 0))) return;
    problem.hidden = false;
    video.hidden = true;
  }
  for (const type of ["error", "loadedmetadata"]) {
    document.addEventListener(type, (event) => {
      if (event.target instanceof HTMLVideoElement) checkVideo(event.target);
    }, true);
  }

  function removeMessage(event) {
    for (const reply of replies.values()) reply.removed(event.id);
    if (app.dataset.thread === String(event.id)) {
      location.href = `/c/${event.channel_id}`;
      return;
    }
    for (const current of messageCopies(event.id)) {
      const next = current.nextElementSibling;
      // The next message loses its shared header if it relied on this one.
      if (next?.dataset.compact !== undefined && current.dataset.compact === undefined) delete next.dataset.compact;
      current.remove();
    }
    // A day whose only message this was loses its divider.
    markAllDays();
    for (const id of ["scroller", "thread-scroller"]) keepTabStop(document.getElementById(id));
    if (event.parent_id !== null) updateReplyCount(event.parent_id, event.reply_count);
  }

  // What each composer on this page is answering (see setupReply).
  const replies = new Map();

  // Who is writing, per composer on this page.
  const typists = new Map();
  function composerFor(parentId) {
    return [...document.querySelectorAll("form[data-composer]")].find(
      (form) => (form.elements.parent_id?.value ?? "") === String(parentId ?? ""),
    );
  }
  function typingDots() {
    const dots = document.createElement("span");
    dots.className = "typing-dots";
    dots.setAttribute("aria-hidden", "true");
    dots.append(...[0, 1, 2].map(() => document.createElement("i")));
    return dots;
  }
  function renderTyping(form) {
    const label = form.querySelector("[data-typing]");
    if (!label) return;
    const names = [...(typists.get(form)?.values() ?? [])].map((person) => person.name);
    if (names.length === 0) {
      label.replaceChildren();
      return;
    }
    label.replaceChildren(
      typingDots(),
      names.length === 1 ? `${names[0]} is typing…` :
      names.length === 2 ? `${names[0]} and ${names[1]} are typing…` :
      "Several people are typing…",
    );
  }
  // Direct conversations that aren't open show typing in the sidebar.
  const sidebarTypists = new Map();
  function markSidebarTyping(channelId, userId, stopped) {
    const key = `${channelId}:${userId}`;
    clearTimeout(sidebarTypists.get(key));
    sidebarTypists.delete(key);
    const refresh = () => document.querySelector(`[data-channel-link="${channelId}"]`)
      ?.toggleAttribute("data-typing", [...sidebarTypists.keys()].some((other) => other.startsWith(`${channelId}:`)));
    if (!stopped) {
      sidebarTypists.set(key, setTimeout(() => {
        sidebarTypists.delete(key);
        refresh();
      }, 5000));
    }
    refresh();
  }
  function showTyping(event) {
    if (String(event.user_id) === app?.dataset.me) return;
    if (app?.dataset.channel !== String(event.channel_id)) {
      markSidebarTyping(event.channel_id, event.user_id, event.stopped);
      return;
    }
    if (event.stopped) {
      stopTyping(event.user_id, event.parent_id);
      return;
    }
    const form = composerFor(event.parent_id);
    if (!form) return;
    const people = typists.get(form) ?? new Map();
    typists.set(form, people);
    clearTimeout(people.get(event.user_id)?.timer);
    const timer = setTimeout(() => {
      people.delete(event.user_id);
      renderTyping(form);
    }, 5000);
    people.set(event.user_id, { name: event.name, timer });
    renderTyping(form);
  }
  function stopTyping(author, parentId) {
    const form = composerFor(parentId);
    const people = form && typists.get(form);
    const id = Number(String(author).replace(/^u:/, ""));
    if (!people?.has(id)) return;
    clearTimeout(people.get(id).timer);
    people.delete(id);
    renderTyping(form);
  }

  function handleEvent(event, socket) {
    // This page fell behind and missed events.
    if (event.type === "resync") {
      catchUp();
      return;
    }
    if (event.type === "typing") {
      showTyping(event);
      return;
    }
    if (event.type === "message" && event.activity?.includes(Number(app?.dataset.me)) && location.pathname !== "/activity") {
      const activity = document.querySelector('a[data-nav-link][href="/activity"]');
      if (activity) activity.dataset.unread = "";
    }
    if (event.type === "reactions") {
      replaceReactions(event.message_id, event.html);
      return;
    }
    if (event.type === "message_changed") {
      replaceMessage(event.id, event.html);
      replaceQuotes(event.id, event.quote);
      for (const reply of replies.values()) reply.changed(event.id);
      return;
    }
    if (event.type === "message_deleted") {
      removeMessage(event);
      replaceQuotes(event.id, event.quote);
      return;
    }
    if (event.type === "sound") {
      soundFor(event).catch((error) => console.warn("sideporch: no sound", error));
      return;
    }
    if (event.type !== "message") return;
    const here = app && app.dataset.channel === String(event.channel_id);
    // A notice with no markup for the open channel: fetch what it missed instead.
    if (here && event.html === undefined) {
      catchUp();
      return;
    }
    if (here) stopTyping(event.author, event.parent_id);
    else if (String(event.author).startsWith("u:")) markSidebarTyping(event.channel_id, event.author.slice(2), true);
    if (!here) {
      const link = document.querySelector(`[data-channel-link="${event.channel_id}"]`);
      if (link && link.dataset.muted === undefined && event.author !== `u:${app?.dataset.me}`) {
        link.dataset.unread = "";
        showUnread();
      }
      return;
    }
    if (event.parent_id === null) {
      const list = document.getElementById("messages");
      // A page of older messages doesn't lead up to this one, so its link to
      // the newest says that there is more.
      if (showsHistory()) {
        const link = document.querySelector("[data-newest]");
        if (link) link.textContent = "New messages: jump to the newest";
      } else if (list) {
        appendMessages(list, [event.html], document.getElementById("scroller"));
      }
    } else {
      if (app.dataset.thread === String(event.parent_id)) {
        const list = document.getElementById("replies");
        if (list) appendMessages(list, [event.html], document.getElementById("thread-scroller"));
      }
      updateReplyCount(event.parent_id, event.reply_count);
    }
    if (document.visibilityState === "visible") {
      if (socket.readyState === WebSocket.OPEN) sendRead(socket, event.id);
    } else if (event.author !== `u:${app.dataset.me}`) {
      missedHere = true;
      showUnread();
    }
  }

  // Notification sounds. The server says when a message deserves one (see
  // sounds.rs); here one tab plays it. Each sound is a few tones: when it
  // starts, the pitch it glides from and to, its length and its loudness.
  const SOUNDS = {
    chime: [
      { at: 0, from: 784, to: 784, length: 0.5, gain: 0.2 },
      { at: 0.13, from: 1175, to: 1175, length: 0.8, gain: 0.2 },
      { at: 0.13, from: 2350, to: 2350, length: 0.4, gain: 0.04 },
    ],
    knock: [
      { at: 0, from: 420, to: 190, length: 0.12, gain: 0.5 },
      { at: 0.15, from: 380, to: 170, length: 0.14, gain: 0.4 },
    ],
    drop: [
      { at: 0, from: 440, to: 1050, length: 0.16, gain: 0.3 },
      { at: 0.12, from: 620, to: 1400, length: 0.16, gain: 0.12 },
    ],
  };
  let speaker = null;
  let speakerRest = 0;
  // Whether audio runs now. Browsers refuse until the page got a click or
  // key press; then a sound is skipped, never saved up.
  async function speakerReady() {
    if (!window.AudioContext || navigator.userActivation?.hasBeenActive === false) return false;
    speaker ??= new AudioContext();
    clearTimeout(speakerRest);
    if (speaker.state !== "running") {
      await Promise.race([speaker.resume().catch(() => {}), new Promise((resolve) => setTimeout(resolve, 500))]);
    }
    return speaker.state === "running";
  }
  // An idle context keeps the audio device awake.
  function restSpeaker(seconds) {
    clearTimeout(speakerRest);
    speakerRest = setTimeout(() => speaker?.suspend().catch(() => {}), seconds * 1000);
  }
  function playSound(name) {
    const start = speaker.currentTime + 0.02;
    for (const { at, from, to, length, gain } of SOUNDS[name] ?? SOUNDS.chime) {
      const tone = new OscillatorNode(speaker, { frequency: from });
      const volume = new GainNode(speaker, { gain: 0 });
      const begin = start + at;
      tone.frequency.setValueAtTime(from, begin);
      tone.frequency.exponentialRampToValueAtTime(to, begin + Math.min(0.09, length));
      volume.gain.setValueAtTime(0.0001, begin);
      volume.gain.exponentialRampToValueAtTime(gain, begin + 0.006);
      volume.gain.exponentialRampToValueAtTime(0.0001, begin + length);
      tone.connect(volume).connect(speaker.destination);
      tone.start(begin);
      tone.stop(begin + length);
    }
    restSpeaker(2);
  }

  // Safari only lets a page make sounds later if audio first started
  // during a click or key press.
  function unlockSpeaker() {
    const events = ["click", "keydown"];
    const unlock = () => {
      speakerReady()
        .then((ready) => {
          if (!ready) return;
          restSpeaker(1);
          for (const type of events) document.removeEventListener(type, unlock, true);
        })
        .catch(() => {});
    };
    for (const type of events) document.addEventListener(type, unlock, true);
  }

  // Messages arriving in quick succession sound once: the next sound waits
  // for a pause of 5 seconds, or 30 seconds since the last one.
  // Shared by every tab, as is the newest message that was considered.
  function claimSound(id) {
    const now = Date.now();
    let last = {};
    try {
      last = JSON.parse(localStorage.getItem("sideporch:sound")) ?? {};
    } catch {
      // Nothing usable stored: play.
    }
    const since = (time) => (time <= now ? now - time : Infinity);
    // Another tab had this message, or this tab slept and is catching up.
    if (id <= last.id && since(last.heard) < 600000) return false;
    const play = !(since(last.heard) < 5000 && since(last.played) < 30000);
    try {
      localStorage.setItem("sideporch:sound", JSON.stringify({ id, heard: now, played: play ? now : last.played }));
    } catch {
      // Without storage, tabs can't agree; sounding twice beats never.
    }
    return play;
  }

  async function soundFor(event) {
    // The system already makes a sound for the push notification.
    if (event.pushed) {
      const worker = await navigator.serviceWorker?.getRegistration();
      if (await worker?.pushManager?.getSubscription()) return;
    }
    if (!(await speakerReady())) return;
    restSpeaker(2);
    if (!navigator.locks) {
      // Plain http: tabs take turns by chance.
      await new Promise((resolve) => setTimeout(resolve, Math.random() * 200));
      if (claimSound(event.id)) playSound(event.sound);
      return;
    }
    // The tab that gets the lock holds it until the others have seen this
    // message too.
    await navigator.locks.request("sideporch:sound", { ifAvailable: true }, async (lock) => {
      if (!lock || !claimSound(event.id)) return;
      playSound(event.sound);
      await new Promise((resolve) => setTimeout(resolve, 1000));
    });
  }

  function setupSoundPreviews() {
    for (const button of document.querySelectorAll("[data-sound-preview]")) {
      button.hidden = false;
      button.addEventListener("click", async () => {
        if (await speakerReady()) playSound(button.dataset.soundPreview);
      });
    }
  }

  // Live updates. A dropped connection is retried with exponential backoff
  // and jitter while "Reconnecting…" shows. When it returns, the page
  // catches up in place (see catchUp) rather than reloading.
  let liveSocket = null;
  let liveAttempts = 0;
  let missedSince = false;
  let reconnecting = null;
  function showReconnecting(shown) {
    if (!shown) {
      reconnecting?.remove();
      reconnecting = null;
      return;
    }
    if (reconnecting) return;
    reconnecting = document.createElement("p");
    reconnecting.setAttribute("role", "status");
    reconnecting.className = "fixed bottom-4 left-4 z-50 rounded-full bg-floor px-3 py-1 text-xs text-haint-2";
    reconnecting.textContent = "Reconnecting…";
    document.body.append(reconnecting);
  }

  // Whether the page shows older messages, with more after them that aren't
  // on it.
  const showsHistory = () => document.getElementById("scroller")?.dataset.history !== undefined;

  // The newest message listed in `root`.
  const newest = (root) => Math.max(0, ...[...root.children].map((item) => Number(item.dataset.messageId) || 0));

  // Reports what's on screen as read, with the open thread if there is one.
  // `heard` is a message that just arrived, perhaps in a thread that isn't
  // open. A phone shows a thread without the channel, and a page of older
  // messages lacks the new ones: neither reads the channel.
  function sendRead(socket, heard = 0) {
    const channel = app?.dataset.channel;
    const list = document.getElementById("messages");
    if (!channel || !list) return;
    const threadList = app.dataset.thread ? document.getElementById("replies") : null;
    const thread = threadList ? Number(app.dataset.thread) : undefined;
    let last;
    if (document.getElementById("scroller")?.offsetParent && !showsHistory()) {
      // A reply can be the channel's newest message.
      last = Math.max(heard, newest(list), threadList ? newest(threadList) : 0);
    }
    if (!last && !thread) return;
    socket.send(JSON.stringify({ type: "read", channel_id: Number(channel), message_id: last || undefined, thread_id: thread }));
  }

  // Messages someone was writing here stay on this device until they are
  // sent, and go when they sign out.
  function forgetDrafts() {
    for (const key of Object.keys(localStorage)) {
      if (key.startsWith("sideporch:draft:") || key.startsWith("sideporch:reply:")) localStorage.removeItem(key);
    }
  }
  function signedOut() {
    forgetDrafts();
    location.reload();
  }
  document.addEventListener("submit", (event) => {
    if (event.target.getAttribute("action") === "/logout") forgetDrafts();
  });

  function connect() {
    const protocol = location.protocol === "https:" ? "wss:" : "ws:";
    const socket = new WebSocket(`${protocol}//${location.host}/ws`);
    let opened = false;
    liveSocket = socket;
    const sendVisibility = () => {
      if (socket.readyState === WebSocket.OPEN) {
        const visible = document.visibilityState === "visible";
        socket.send(JSON.stringify({ type: "visibility", visible }));
        // Coming back to the tab reads what arrived while it was hidden.
        if (visible) {
          sendRead(socket);
          missedHere = false;
          showUnread();
        }
      }
    };
    const sendFocus = () => {
      if (socket.readyState === WebSocket.OPEN) {
        socket.send(JSON.stringify({ type: "focus", focused: document.hasFocus() }));
      }
    };
    socket.addEventListener("open", () => {
      opened = true;
      sendVisibility();
      sendFocus();
      // Only the channel on screen needs messages in full.
      socket.send(JSON.stringify({ type: "view", channel_id: app?.dataset.channel ? Number(app.dataset.channel) : null }));
      // Reminders and scheduled messages read times in this zone.
      const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
      if (zone) socket.send(JSON.stringify({ type: "timezone", name: zone }));
      if (!missedSince) liveAttempts = 0;
      else catchUp();
    });
    document.addEventListener("visibilitychange", sendVisibility);
    window.addEventListener("focus", sendFocus);
    window.addEventListener("blur", sendFocus);
    socket.addEventListener("message", (message) => {
      try {
        handleEvent(JSON.parse(message.data), socket);
      } catch (error) {
        console.error("sideporch: bad event", error);
      }
    });
    socket.addEventListener("close", (event) => {
      document.removeEventListener("visibilitychange", sendVisibility);
      window.removeEventListener("focus", sendFocus);
      window.removeEventListener("blur", sendFocus);
      // Signed out, here or elsewhere: this page may not stay on screen.
      if (event.code === 4401) {
        signedOut();
        return;
      }
      // Signed out while disconnected: the server refuses the connection,
      // and only answers a request with why.
      if (!opened) {
        fetch("/sidebar", { redirect: "manual", cache: "no-store" })
          .then((response) => (response.type === "opaqueredirect" || response.status === 401) && signedOut())
          .catch(() => {});
      }
      missedSince = true;
      showReconnecting(true);
      setTimeout(connect, backoff(liveAttempts, 30000));
      liveAttempts += 1;
    });
  }

  // Catching up runs one at a time; a request that comes meanwhile runs after.
  let catchingUp = null;
  let catchUpAgain = false;
  function catchUp() {
    if (catchingUp) {
      catchUpAgain = true;
      return;
    }
    catchingUp = runCatchUp()
      .catch(() => {
        // Try the connection again; its next open catches up again.
        if (liveSocket?.readyState === WebSocket.OPEN) liveSocket.close();
      })
      .finally(() => {
        catchingUp = null;
        if (catchUpAgain) {
          catchUpAgain = false;
          catchUp();
        }
      });
  }

  // After a dropped connection: fetches the messages a channel or open
  // thread gained, refreshes the ones on screen (edits, deletions, reactions,
  // reply counts), and patches the sidebar's unread marks. The page reloads
  // only when it can't get everything. Pages without messages may hold a
  // form someone is filling in, so only their sidebar changes.
  const REFRESH_AT_ONCE = 500;
  async function runCatchUp() {
    const channel = app?.dataset.channel;
    const list = document.getElementById("messages");
    const freshSidebar = () =>
      fetch(channel ? `/sidebar?channel=${channel}` : "/sidebar", { cache: "no-store" }).then((response) => (response.ok ? response.text() : null));
    if (!channel || !list) {
      const html = await freshSidebar();
      if (html) patchSidebar(html);
      caughtUp();
      return;
    }
    const thread = app.dataset.thread;
    const threadList = document.getElementById("replies");
    const threadOpen = Boolean(thread) && Boolean(threadList);
    const json = (response) => {
      // The channel is gone or closed to this person: reloading shows why,
      // where retrying would say "Reconnecting…" forever.
      if (response.status === 403 || response.status === 404) {
        location.reload();
        return new Promise(() => {});
      }
      if (!response.ok) throw new Error(`catch-up failed with ${response.status}`);
      return response.json();
    };
    const since = (after, threadId) => {
      const query = new URLSearchParams({ after: String(after) });
      if (threadId) query.set("thread", threadId);
      return fetch(`/c/${channel}/since?${query}`, { cache: "no-store" }).then(json);
    };
    const loaded = [...new Set([...list.children, ...(threadOpen ? threadList.children : [])].map((item) => Number(item.dataset.messageId)).filter(Boolean))];
    const refresh = async () => {
      const all = { messages: [], gone: [] };
      for (let from = 0; from < loaded.length; from += REFRESH_AT_ONCE) {
        const part = await fetch(`/c/${channel}/messages/refresh`, {
          method: "POST",
          headers: { "content-type": "application/json", "x-sideporch-fetch": "1" },
          body: JSON.stringify({ ids: loaded.slice(from, from + REFRESH_AT_ONCE) }),
        }).then(json);
        all.messages.push(...part.messages);
        all.gone.push(...part.gone);
      }
      return all;
    };
    const [main, inThread, refreshed, sidebarHtml] = await Promise.all([
      showsHistory() ? { messages: [], complete: true } : since(newest(list), null),
      threadOpen ? since(newest(threadList), thread) : null,
      refresh(),
      freshSidebar(),
    ]);
    // Too many to fetch in one go: the page reloads to show them all.
    if (!main.complete || (inThread && !inThread.complete)) {
      location.reload();
      return;
    }

    for (const message of refreshed.messages) replaceMessage(message.id, message.html);
    for (const id of refreshed.gone) removeMessage({ id, channel_id: Number(channel), parent_id: null, reply_count: null });
    const htmls = (caught) => caught.messages.map((message) => message.html);
    appendMessages(list, htmls(main), document.getElementById("scroller"));
    regroup(list);
    if (threadOpen) {
      appendMessages(threadList, htmls(inThread), document.getElementById("thread-scroller"));
      regroup(threadList);
      // The thread page shows every reply, so its count is what is listed.
      updateReplyCount(Number(thread), [...threadList.children].filter((item) => item.dataset.messageId).length);
    }
    for (const reply of replies.values()) reply.check();
    if (sidebarHtml) patchSidebar(sidebarHtml);
    caughtUp();
  }
  function caughtUp() {
    showUnread();
    liveAttempts = 0;
    if (liveSocket?.readyState === WebSocket.OPEN) {
      missedSince = false;
      showReconnecting(false);
      if (document.visibilityState === "visible") sendRead(liveSocket);
    }
  }

  // Copies unread and muted marks from a fresh sidebar onto this page's,
  // leaving the rest alone, so focus and typing in it survive.
  function patchSidebar(html) {
    const fresh = new DOMParser().parseFromString(html, "text/html");
    // A conversation started while away has no link here to mark: take the
    // fresh lists whole, since only the server knows where it belongs. The
    // search box and account menu around them keep their listeners.
    const currentLists = document.querySelector("[data-sidebar-lists]");
    const freshLists = fresh.querySelector("[data-sidebar-lists]");
    const isMissing = (link) => !currentLists?.querySelector(`[data-channel-link="${link.dataset.channelLink}"]`);
    if (currentLists && freshLists && [...freshLists.querySelectorAll("[data-channel-link]")].some(isMissing)) {
      currentLists.innerHTML = freshLists.innerHTML;
      return;
    }
    const copyMarks = (next, current) => {
      if (!current) return;
      for (const name of ["data-unread", "data-muted"]) {
        if (next.hasAttribute(name)) current.setAttribute(name, "");
        else current.removeAttribute(name);
      }
    };
    for (const next of fresh.querySelectorAll("[data-channel-link]")) {
      copyMarks(next, document.querySelector(`[data-channel-link="${next.dataset.channelLink}"]`));
    }
    for (const next of fresh.querySelectorAll("[data-nav-link]")) {
      copyMarks(next, document.querySelector(`a[data-nav-link][href="${next.getAttribute("href")}"]`));
    }
  }

  // Suggests slash commands while the message is just `/name`.
  let commandList = null;
  function setupCommandSuggestions(form, textarea) {
    const box = document.createElement("ul");
    box.className = "absolute bottom-full left-4 z-10 mb-2 hidden w-full max-w-md overflow-hidden rounded-xl border border-line bg-white py-1 shadow-xl dark:border-night-line dark:bg-night-2";
    box.setAttribute("role", "listbox");
    form.classList.add("relative");
    form.append(box);
    let matches = [];
    let chosen = 0;
    const close = () => {
      box.classList.add("hidden");
      matches = [];
    };
    const render = () => {
      box.replaceChildren(
        ...matches.map((command, index) => {
          const item = document.createElement("li");
          item.setAttribute("role", "option");
          item.setAttribute("aria-selected", index === chosen ? "true" : "false");
          item.className = "cursor-pointer px-3 py-1.5 text-sm aria-selected:bg-haint-2 dark:aria-selected:bg-floor-2";
          const name = document.createElement("span");
          name.className = "font-mono font-semibold";
          name.textContent = `/${command.name}${command.usage ? ` ${command.usage}` : ""}`;
          const about = document.createElement("span");
          about.className = "ml-2 text-muted dark:text-haint";
          about.textContent = command.description;
          item.append(name, about);
          item.addEventListener("mousedown", (event) => {
            event.preventDefault();
            chosen = index;
            accept();
          });
          return item;
        }),
      );
      box.classList.toggle("hidden", matches.length === 0);
    };
    const accept = () => {
      const command = matches[chosen];
      if (!command) return;
      textarea.value = `/${command.name} `;
      textarea.dispatchEvent(new Event("input"));
      close();
    };
    textarea.addEventListener("input", async () => {
      const typed = /^\/([a-z0-9_-]*)$/i.exec(textarea.value);
      if (!typed) return close();
      commandList ||= fetch("/commands").then((response) => (response.ok ? response.json() : []));
      const all = await commandList.catch(() => []);
      matches = all.filter((command) => command.name.startsWith(typed[1].toLowerCase())).slice(0, 8);
      chosen = 0;
      render();
    });
    textarea.addEventListener("blur", () => setTimeout(close, 150));
    return {
      handleKey(event) {
        if (matches.length === 0) return false;
        if (event.key === "ArrowDown" || event.key === "ArrowUp") {
          event.preventDefault();
          chosen = (chosen + (event.key === "ArrowDown" ? 1 : matches.length - 1)) % matches.length;
          render();
          return true;
        }
        if (event.key === "Tab" || (event.key === "Enter" && !event.shiftKey)) {
          event.preventDefault();
          accept();
          return true;
        }
        if (event.key === "Escape") {
          close();
          return true;
        }
        return false;
      },
    };
  }

  // GIF search, shared by every composer on the page.
  const gifPicker = document.getElementById("gif-picker");
  let gifForm = null;
  let gifTimer = 0;
  // KLIPY's terms want searches and media loads to come from the browser,
  // so its Tenor-style API is called from here rather than the server.
  async function klipyGifs(query) {
    const { klipyKey: key, klipyFilter: filter } = gifPicker.dataset;
    const params = new URLSearchParams({ key, client_key: "sideporch", limit: "24", media_filter: "gif,tinygif", contentfilter: filter });
    if (query.trim()) params.set("q", query.trim());
    const response = await fetch(`https://api.klipy.com/v2/${query.trim() ? "search" : "featured"}?${params}`, { referrerPolicy: "no-referrer" });
    if (!response.ok) throw new Error(`KLIPY answered ${response.status}`);
    const { results = [] } = await response.json();
    return results.flatMap((result) => {
      const preview = result.media_formats?.tinygif ?? result.media_formats?.gif;
      const full = result.media_formats?.gif ?? preview;
      if (!preview?.url || !full?.url) return [];
      const [width, height] = full.dims ?? [0, 0];
      const [previewWidth, previewHeight] = preview.dims ?? [0, 0];
      return [{
        id: String(result.id),
        title: result.content_description || result.title || "GIF",
        preview: preview.url,
        width: previewWidth,
        height: previewHeight,
        send: { gif_url: full.url, gif_title: result.content_description || result.title || "GIF", gif_width: String(width), gif_height: String(height) },
      }];
    });
  }
  async function searchGifs() {
    const results = gifPicker.querySelector("[data-gif-results]");
    const status = gifPicker.querySelector("[data-gif-status]");
    const query = gifPicker.querySelector("[data-gif-search]").value;
    status.textContent = "Loading…";
    try {
      let gifs;
      if (gifPicker.dataset.provider === "klipy") {
        gifs = await klipyGifs(query);
      } else {
        const response = await fetch(`/gifs?q=${encodeURIComponent(query)}`);
        if (!response.ok) throw new Error(await response.text());
        ({ results: gifs } = await response.json());
      }
      results.replaceChildren(
        ...gifs.map((gif) => {
          const button = document.createElement("button");
          button.type = "button";
          button.className = "overflow-hidden rounded-lg bg-screen hover:ring-2 hover:ring-floor-3 dark:bg-night";
          button.title = gif.title;
          const image = document.createElement("img");
          image.src = gif.preview;
          image.alt = gif.title;
          image.loading = "lazy";
          image.referrerPolicy = "no-referrer";
          image.className = "h-auto w-full";
          if (gif.width && gif.height) {
            image.width = gif.width;
            image.height = gif.height;
          }
          button.append(image);
          button.addEventListener("click", () => sendGif(gif.id, gif.send));
          return button;
        }),
      );
      const empty = gifPicker.dataset.provider === "local" && !query ? "The library is empty. Add GIFs below." : "No GIFs found.";
      status.textContent = gifs.length ? "" : empty;
    } catch {
      status.textContent = "GIF search is unavailable right now.";
    }
  }
  function openGifs(form, trigger) {
    if (!gifPicker?.showPopover) return;
    gifForm = form;
    gifPicker.showPopover();
    const box = trigger.getBoundingClientRect();
    gifPicker.style.left = `${Math.max(8, Math.min(box.left, innerWidth - gifPicker.offsetWidth - 8))}px`;
    // Anchor the bottom edge, so the picker grows upward as results arrive.
    gifPicker.style.bottom = `${Math.max(8, innerHeight - box.top + 8)}px`;
    const search = gifPicker.querySelector("[data-gif-search]");
    search.focus();
    if (!gifPicker.dataset.loaded) {
      gifPicker.dataset.loaded = "1";
      search.addEventListener("input", () => {
        clearTimeout(gifTimer);
        gifTimer = setTimeout(searchGifs, 300);
      });
      searchGifs();
    }
  }
  let pendingGif = null;
  async function sendGif(id, extra = {}) {
    if (!gifForm) return;
    gifPicker.hidePopover();
    const body = new URLSearchParams({ ...extra, gif: id });
    const parent = gifForm.elements.parent_id?.value;
    if (parent) body.set("parent_id", parent);
    const reply = replies.get(gifForm);
    const quoted = reply?.id() ?? "";
    body.set("quote_id", quoted);
    // The same GIF to the same place keeps its id until it is answered.
    const signature = `${id}:${parent ?? ""}:${quoted}`;
    if (pendingGif?.signature !== signature) pendingGif = { id: newSendId(), signature };
    body.set("client_nonce", pendingGif.id);
    const response = await postUntilAnswered(gifForm.action, body, true);
    if (response && response.status < 500) pendingGif = null;
    if (!response || !response.ok) {
      const error = gifForm.querySelector("[data-composer-error]");
      error.textContent = "The GIF wasn't sent. Try again.";
      error.classList.remove("hidden");
      return;
    }
    reply?.sent(quoted);
    leaveHistory(gifForm);
  }

  // Pages marked with data-refresh reload their content every few seconds.
  const refreshing = document.querySelector("[data-refresh]");
  if (refreshing) {
    setInterval(async () => {
      if (document.visibilityState !== "visible") return;
      const response = await fetch(location.href).catch(() => null);
      if (!response?.ok) return;
      const next = new DOMParser().parseFromString(await response.text(), "text/html").getElementById(refreshing.id);
      if (next) {
        refreshing.innerHTML = next.innerHTML;
        localizeTimes(refreshing);
      }
    }, Number(refreshing.dataset.refresh) * 1000);
  }

  // What was just sent in a channel is at its end, not on a page of its
  // history.
  function leaveHistory(form) {
    if (!form.elements.parent_id && showsHistory()) location.href = `/c/${app.dataset.channel}`;
  }

  // The bar above a message box that says what the message answers. The
  // form carries its id; the text comes from the server, which is asked
  // again after a reload or a change. Kept with the draft.
  function setupReply(form, textarea) {
    const field = form.elements.quote_id;
    const bar = form.querySelector("[data-reply-bar]");
    const label = bar.querySelector("[data-reply-label]");
    const author = bar.querySelector("[data-reply-author]");
    const text = bar.querySelector("[data-reply-text]");
    const status = form.querySelector("[data-reply-status]");
    const thread = form.elements.parent_id?.value;
    const key = `sideporch:reply:${app?.dataset.me}:${form.action}:${thread ?? ""}`;
    const scroller = document.getElementById(thread ? "thread-scroller" : "scroller");
    let current = null;

    const show = (next) => {
      current = next;
      field.value = next?.id ?? "";
      label.textContent = next ? "Replying to " : "";
      author.textContent = next?.author ?? "";
      text.textContent = next?.text ?? "";
      bar.hidden = !next;
      if (next) localStorage.setItem(key, JSON.stringify(next));
      else localStorage.removeItem(key);
    };
    const lost = () => {
      show(null);
      toast("The message you were replying to was deleted.");
    };
    // Asks what the quote shows now. An id can be given out again after a
    // deletion, so the time has to match as well.
    const check = async () => {
      const asked = current;
      if (!asked) return;
      const response = await fetch(`/c/${app.dataset.channel}/m/${asked.id}/quote`, { cache: "no-store" }).catch(() => null);
      if (current !== asked) return;
      if (response?.status === 404) return lost();
      if (!response?.ok) return;
      const fresh = await response.json();
      if (current !== asked) return;
      if (asked.created_at && fresh.created_at !== asked.created_at) return lost();
      show(fresh);
    };
    const pick = (item) => {
      const next = {
        id: Number(item.dataset.messageId),
        created_at: Number(item.dataset.created),
        author: item.querySelector("[data-name]")?.textContent ?? "",
        text: item.querySelector("[data-body]")?.innerText.replace(/\s+/g, " ").trim().slice(0, 200) ?? "",
      };
      show(next);
      check();
      return next;
    };
    const cancel = () => {
      show(null);
      showFound(null);
      textarea.focus();
      status.textContent = "Reply cancelled";
    };
    // Shift with Up or Down picks the message to answer: first the last one
    // from someone else, then its neighbours.
    const step = (direction) => {
      const items = [...(scroller?.querySelectorAll("li[data-message-id]:not([data-deleted])") ?? [])];
      const at = items.findIndex((item) => item.dataset.messageId === field.value);
      let next = items[at + direction];
      if (at === -1) {
        if (direction > 0) return;
        next = items.findLast((item) => item.dataset.user !== app?.dataset.me) ?? items.at(-1);
      }
      if (!next) {
        if (at !== -1 && direction > 0) cancel();
        return;
      }
      const picked = pick(next);
      showFound(next, { block: "nearest", stay: true });
      status.textContent = `Replying to ${picked.author}: ${picked.text}`;
    };

    bar.querySelector("[data-reply-cancel]").addEventListener("click", (event) => {
      event.preventDefault();
      cancel();
    });
    form.addEventListener("keydown", (event) => {
      if (event.key === "Escape" && current && !document.querySelector(":popover-open")) {
        // Another Escape closes the thread.
        event.preventDefault();
        event.stopPropagation();
        cancel();
      }
    });
    textarea.addEventListener("keydown", (event) => {
      if (event.defaultPrevented || textarea.value || !event.shiftKey || event.altKey || event.metaKey || event.ctrlKey) return;
      if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
      event.preventDefault();
      step(event.key === "ArrowUp" ? -1 : 1);
    });

    replies.set(form, {
      id: () => field.value,
      start: (item) => {
        pick(item);
        textarea.focus();
      },
      // Clears the reply that went out, unless another was picked since.
      sent: (id) => {
        if (field.value !== String(id)) return;
        show(null);
        showFound(null);
      },
      removed: (id) => field.value === String(id) && lost(),
      changed: (id) => field.value === String(id) && check(),
      check,
    });

    // A page opened to answer a message has it filled in already.
    if (bar.dataset.replyTo) {
      show({ id: Number(bar.dataset.replyTo), author: author.textContent, text: text.textContent });
      const address = new URL(location.href);
      address.searchParams.delete("reply");
      address.hash = "";
      history.replaceState(history.state, "", address);
    } else {
      let kept = null;
      try {
        kept = JSON.parse(localStorage.getItem(key));
      } catch {}
      show(kept?.id ? kept : null);
    }
    check();
  }

  // The composer of the conversation a message is shown in, if there is one.
  function composerOf(item) {
    const scroller = item.closest("#scroller, #thread-scroller");
    return scroller && composerFor(scroller.id === "thread-scroller" ? app.dataset.thread : null);
  }
  function replyTo(item) {
    const reply = replies.get(composerOf(item));
    reply?.start(item);
    return Boolean(reply);
  }
  document.addEventListener("click", (event) => {
    const link = event.target.closest?.("a[data-reply]");
    if (!link || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    if (replyTo(link.closest("li[data-message-id]"))) event.preventDefault();
  });

  function setupComposer(form) {
    const textarea = form.querySelector("textarea");
    const button = form.querySelector("button[type=submit]");
    const error = form.querySelector("[data-composer-error]");
    const fileInput = form.querySelector("input[type=file]");
    const fileList = form.querySelector("[data-file-list]");
    const draftKey = `sideporch:draft:${app?.dataset.me}:${form.action}:${form.elements.parent_id?.value ?? ""}`;
    textarea.enterKeyHint = touch ? "enter" : "send";
    textarea.value = localStorage.getItem(draftKey) ?? "";
    const keepDraft = () => {
      if (textarea.value) localStorage.setItem(draftKey, textarea.value);
      else localStorage.removeItem(draftKey);
    };

    const resize = () => {
      textarea.style.height = "auto";
      textarea.style.height = `${textarea.scrollHeight}px`;
    };
    resize();

    let typingSent = 0;
    let pendingSend = null;
    textarea.addEventListener("input", () => {
      resize();
      keepDraft();
      const text = textarea.value.trim();
      const typing = text && !text.startsWith("/");
      const due = typing ? Date.now() - typingSent > 3000 : typingSent > 0;
      if (due && liveSocket?.readyState === WebSocket.OPEN) {
        typingSent = typing ? Date.now() : 0;
        const parent = form.elements.parent_id?.value;
        liveSocket.send(JSON.stringify({
          type: "typing",
          channel_id: Number(app.dataset.channel),
          parent_id: parent ? Number(parent) : null,
          stopped: !typing,
        }));
      }
    });
    const setFiles = (files) => {
      const transfer = new DataTransfer();
      for (const file of files) transfer.items.add(file);
      fileInput.files = transfer.files;
      showFiles();
    };
    const showFiles = () => {
      for (const preview of fileList.querySelectorAll("img")) URL.revokeObjectURL(preview.src);
      fileList.replaceChildren(
        ...[...fileInput.files].map((file, index) => {
          const item = document.createElement("li");
          item.className = "flex items-center gap-1.5 rounded-md bg-screen px-2 py-0.5 dark:bg-night-2";
          if (file.type.startsWith("image/")) {
            const preview = document.createElement("img");
            preview.src = URL.createObjectURL(file);
            preview.alt = "";
            preview.className = "h-8 w-8 rounded object-cover";
            item.append(preview);
          }
          const name = document.createElement("span");
          name.className = "max-w-56 truncate";
          name.textContent = file.name;
          const remove = document.createElement("button");
          remove.type = "button";
          remove.className = "-mr-1 rounded px-1 text-muted hover:bg-white hover:text-ink dark:text-haint dark:hover:bg-night";
          remove.title = "Remove";
          remove.setAttribute("aria-label", `Remove ${file.name}`);
          remove.textContent = "×";
          remove.addEventListener("click", () => {
            setFiles([...fileInput.files].filter((_, other) => other !== index));
            (fileList.querySelectorAll("button")[index] ?? fileList.querySelector("li:last-child button") ?? textarea).focus();
          });
          item.append(name, remove);
          return item;
        }),
      );
      fileList.classList.toggle("hidden", fileInput.files.length === 0);
      fileList.classList.toggle("flex", fileInput.files.length > 0);
    };
    fileInput?.addEventListener("change", showFiles);

    // Pasted or dropped files join the attachments.
    const addFiles = (files) => {
      if (!fileInput || files.length === 0) return false;
      setFiles([...fileInput.files, ...files]);
      return true;
    };
    textarea.addEventListener("paste", (event) => {
      const files = [...(event.clipboardData?.files ?? [])];
      if (addFiles(files)) event.preventDefault();
    });
    form.addEventListener("dragover", (event) => {
      if (event.dataTransfer?.types.includes("Files")) event.preventDefault();
    });
    form.addEventListener("drop", (event) => {
      const files = [...(event.dataTransfer?.files ?? [])];
      if (addFiles(files)) event.preventDefault();
    });
    form.querySelector("[data-gif-button]")?.addEventListener("click", (event) => openGifs(form, event.currentTarget));
    const emojiButton = form.querySelector("[data-emoji-button]");
    if (emojiButton && openEmojiFor) {
      emojiButton.hidden = false;
      emojiButton.addEventListener("click", () => openEmojiFor(textarea, emojiButton));
    }
    const scheduleButton = form.querySelector("[data-schedule-button]");
    if (scheduleButton) {
      scheduleButton.hidden = false;
      scheduleButton.addEventListener("click", (event) => openSchedule(form, event.currentTarget));
    }

    const suggestions = setupCommandSuggestions(form, textarea);
    textarea.addEventListener("keydown", (event) => {
      if (suggestions.handleKey(event)) {
        // Escape closed the suggestions and nothing else.
        event.stopPropagation();
        return;
      }
      // Up in an empty composer edits your last message here.
      if (event.key === "ArrowUp" && !textarea.value && !event.shiftKey && !event.altKey && !event.metaKey && !event.ctrlKey) {
        const list = document.getElementById(form.elements.parent_id ? "replies" : "messages");
        const mine = [...(list?.querySelectorAll(`li[data-user="${app?.dataset.me}"]:not([data-deleted])`) ?? [])].pop();
        if (mine && stillEditable(mine)) {
          event.preventDefault();
          startEdit(mine);
          return;
        }
      }
      // On phones, Enter starts a new line and the Send button sends.
      if (event.key === "Enter" && !event.shiftKey && !event.isComposing && !touch) {
        event.preventDefault();
        form.requestSubmit();
      }
    });

    setupReply(form, textarea);

    form.addEventListener("submit", async (event) => {
      event.preventDefault();
      const quoted = form.elements.quote_id.value;
      const scheduled = Boolean(form.elements.send_at);
      const hasFiles = fileInput && fileInput.files.length > 0;
      if ((!textarea.value.trim() && !hasFiles) || button.disabled) return;
      button.disabled = true;
      error.classList.add("hidden");
      // A message keeps one id until it is answered, so a retry the server
      // already stored is not stored twice. A new id starts when the text,
      // files or what it answers change. Slash commands act when run, so they are not retried;
      // nor are scheduled sends, which keep no id to recognise a repeat by.
      const retried = !textarea.value.trim().startsWith("/") && !scheduled;
      const fileKey = (file) => JSON.stringify([file.name, file.size, file.lastModified]);
      const sent = { text: textarea.value, files: fileInput ? [...fileInput.files].map(fileKey) : [] };
      const signature = JSON.stringify([sent.text, quoted, sent.files]);
      if (pendingSend?.signature !== signature) pendingSend = { id: newSendId(), signature };
      const body = hasFiles ? new FormData(form) : new URLSearchParams(new FormData(form));
      if (retried) body.set("client_nonce", pendingSend.id);
      // Still sending after a moment: show it, subtly.
      const slow = setTimeout(() => {
        textarea.style.opacity = "0.6";
        textarea.setAttribute("aria-busy", "true");
      }, 400);
      try {
        const response = await postUntilAnswered(form.action, body, retried);
        // Unanswered: the text stays, and a resend reuses the id.
        if (!response || response.status >= 500) throw new Error("Your message wasn't sent. Check your connection and try again.");
        pendingSend = null;
        if (!response.ok) {
          if (response.status === 413) throw new Error("Those files are too large.");
          throw new Error(response.status === 400 ? refusalIn(await response.text()) : "");
        }
        // A slash command answers privately instead of posting.
        let posted = true;
        if (response.headers.get("content-type")?.includes("application/json")) {
          posted = false;
          const { ephemeral = [] } = await response.json();
          const thread = form.elements.parent_id?.value;
          const list = document.getElementById(thread ? "replies" : "messages");
          const scroller = document.getElementById(thread ? "thread-scroller" : "scroller");
          for (const html of ephemeral) {
            const template = document.createElement("template");
            template.innerHTML = html.trim();
            if (list && template.content.firstElementChild) list.append(template.content.firstElementChild);
          }
          scrollToEnd(scroller);
        }
        // Only what was sent leaves the box: the next message may have
        // been started, or a file added, while this one was on its way.
        if (textarea.value.startsWith(sent.text)) textarea.value = textarea.value.slice(sent.text.length).trimStart();
        if (fileInput) setFiles([...fileInput.files].filter((file) => !sent.files.includes(fileKey(file))));
        keepDraft();
        resize();
        // The answer to a command leaves the reply for the message to come.
        if (posted || scheduled) replies.get(form).sent(quoted);
        if (posted) leaveHistory(form);
      } catch (failure) {
        error.textContent = failure.message || "Your message wasn't sent. Check your connection and try again.";
        error.classList.remove("hidden");
      } finally {
        clearTimeout(slow);
        textarea.style.opacity = "";
        textarea.removeAttribute("aria-busy");
        button.disabled = false;
        textarea.focus();
      }
    });
  }

  async function sendReaction(channelId, messageId, emoji) {
    await fetch(`/c/${channelId}/m/${messageId}/reactions`, {
      method: "POST",
      headers: { "x-sideporch-fetch": "1" },
      body: new URLSearchParams({ emoji }),
    });
  }

  // Poll votes and automation buttons post in the background; the live
  // update redraws the message.
  document.addEventListener("submit", (event) => {
    const form = event.target.closest("form[data-background]");
    if (!form) return;
    event.preventDefault();
    fetch(form.action, { method: "POST", headers: { "x-sideporch-fetch": "1" }, body: new URLSearchParams(new FormData(form)) })
      .then((response) => {
        if (!response.ok) toast("That didn't work. Try again.");
      })
      .catch(() => toast("That didn't work. Check your connection."));
  });

  // Reaction chips toggle in the background; the live update redraws them.
  function setupReactions() {
    document.addEventListener("submit", (event) => {
      const form = event.target.closest("form[data-reaction-form]");
      if (!form) return;
      event.preventDefault();
      const emoji = event.submitter?.value;
      const [, channelId, messageId] = form.action.match(/\/c\/(\d+)\/m\/(\d+)\//) ?? [];
      if (emoji && channelId) sendReaction(channelId, messageId, emoji);
    });

    const picker = document.getElementById("emoji-picker");
    if (!picker || !picker.showPopover) return;
    const search = picker.querySelector("[data-emoji-search]");
    const scroll = picker.querySelector("[data-emoji-scroll]");
    const empty = picker.querySelector("[data-emoji-empty]");
    const count = picker.querySelector("[data-emoji-count]");
    let catalog = null;
    picker.tabIndex = -1;

    // Tab reaches the emoji as one stop; arrow keys move between them.
    let stop = null;
    const moveStop = (button) => {
      if (stop) stop.tabIndex = -1;
      stop = button ?? null;
      if (stop) stop.tabIndex = 0;
    };
    const shownEmoji = () => [...picker.querySelectorAll("[data-emoji]")].filter((button) => !button.hidden && !button.closest("[hidden]"));
    for (const button of picker.querySelectorAll("[data-emoji]")) button.tabIndex = -1;

    // All standard emoji, loaded once, the first time the picker opens.
    const loadCatalog = () => {
      catalog ||= fetch(`/assets/emoji.json?v=${document.documentElement.dataset.assets || ""}`)
        .then((response) => response.json())
        .then(({ categories }) => {
          const holder = picker.querySelector("[data-emoji-catalog]");
          const tabs = picker.querySelector("[data-emoji-tabs]");
          for (const [index, category] of categories.entries()) {
            const section = document.createElement("section");
            section.dataset.pickerSection = "";
            section.id = `emoji-category-${index}`;
            const heading = document.createElement("h3");
            heading.className = "sticky top-0 z-[1] bg-white px-1 py-1 text-xs font-semibold text-muted dark:bg-night-2 dark:text-haint";
            heading.textContent = category.name;
            const grid = document.createElement("div");
            grid.className = "grid grid-cols-8 gap-0.5";
            for (const [name, glyph, keywords] of category.emoji) {
              const button = document.createElement("button");
              button.type = "button";
              button.tabIndex = -1;
              button.dataset.emoji = name;
              button.dataset.keywords = `${name} ${keywords}`.toLowerCase();
              button.title = `:${name}:`;
              button.setAttribute("aria-label", name.replace(/_/g, " "));
              button.className = "flex h-8 scroll-mt-8 items-center justify-center rounded-md text-xl outline-offset-[-2px] hover:bg-screen dark:hover:bg-night";
              button.textContent = glyph;
              grid.append(button);
            }
            section.append(heading, grid);
            holder.append(section);
            const tab = document.createElement("button");
            tab.type = "button";
            tab.title = category.name;
            tab.setAttribute("aria-label", category.name);
            tab.className = "rounded-md px-1 hover:bg-screen dark:hover:bg-night";
            tab.textContent = category.emoji[0]?.[1] ?? "•";
            tab.addEventListener("click", () => {
              search.value = "";
              filter();
              section.scrollIntoView({ block: "start" });
            });
            tabs.append(tab);
          }
        })
        .catch((error) => console.warn("sideporch: emoji unavailable", error));
      return catalog;
    };

    const filter = () => {
      const query = search.value.trim().toLowerCase().replace(/^:|:$/g, "");
      let shown = 0;
      for (const section of picker.querySelectorAll("[data-picker-section]")) {
        let visible = 0;
        for (const button of section.querySelectorAll("[data-emoji]")) {
          const match = !query || (button.dataset.keywords || button.dataset.emoji).includes(query);
          button.hidden = !match;
          if (match) visible += 1;
        }
        section.hidden = visible === 0;
        shown += visible;
      }
      empty.hidden = shown > 0;
      if (count) count.textContent = query ? `${shown} emoji found` : "";
      moveStop(shownEmoji()[0]);
    };
    search.addEventListener("input", filter);
    search.addEventListener("keydown", (event) => {
      if (event.key === "ArrowDown" && stop) {
        event.preventDefault();
        stop.focus();
      }
      if (event.key !== "Enter") return;
      event.preventDefault();
      shownEmoji()[0]?.click();
    });
    scroll.addEventListener("keydown", (event) => {
      const from = event.target.closest("[data-emoji]");
      if (!from || !event.key.startsWith("Arrow")) return;
      event.preventDefault();
      const shown = shownEmoji();
      const at = shown.indexOf(from);
      const step = event.key === "ArrowDown" || event.key === "ArrowRight" ? 1 : -1;
      let to = shown[at + step];
      if (event.key === "ArrowUp" || event.key === "ArrowDown") {
        // The nearest one in the next row, which may be another section's.
        const { top, left } = from.getBoundingClientRect();
        const away = (button) => Math.abs(button.getBoundingClientRect().left - left);
        let index = at + step;
        while (shown[index] && shown[index].getBoundingClientRect().top === top) index += step;
        const row = shown[index]?.getBoundingClientRect().top;
        to = shown[index];
        for (; shown[index]?.getBoundingClientRect().top === row && to; index += step) {
          if (away(shown[index]) < away(to)) to = shown[index];
        }
      }
      if (to) {
        moveStop(to);
        to.focus();
      } else if (step < 0) {
        search.focus();
      }
    });

    // What happens with the chosen emoji's button, and where the picker sits.
    let choose = () => {};
    let place = () => {};
    const open = (trigger, onChoice, onPlace) => {
      choose = onChoice;
      place = onPlace;
      search.value = "";
      filter();
      scroll.scrollTop = 0;
      picker.style.cssText = "";
      markOpener(picker, trigger);
      picker.showPopover();
      loadCatalog().then(filter);
      place();
    };
    window.addEventListener("resize", () => picker.matches(":popover-open") && place());

    document.addEventListener("click", (event) => {
      const trigger = event.target.closest("a[data-react]");
      if (!trigger) return;
      event.preventDefault();
      const message = trigger.dataset.react;
      open(trigger, (choice) => sendReaction(app.dataset.channel, message, choice.dataset.emoji), () => {
        const box = trigger.getBoundingClientRect();
        const top = Math.min(box.bottom + 6, innerHeight - picker.offsetHeight - 8);
        const left = Math.max(8, Math.min(box.right - picker.offsetWidth, innerWidth - picker.offsetWidth - 8));
        picker.style.top = `${Math.max(8, top)}px`;
        picker.style.left = `${left}px`;
      });
      search.focus();
    });
    picker.addEventListener("click", (event) => {
      const choice = event.target.closest("[data-emoji]");
      if (!choice) return;
      picker.hidePopover();
      choose(choice);
    });

    openEmojiFor = (textarea, trigger) => {
      // Escape gives the focus back to the button.
      trigger.focus();
      open(trigger, (choice) => insertEmoji(textarea, choice), () => {
        const box = trigger.getBoundingClientRect();
        // Clear of the text, which may be on the row above the button.
        const top = Math.min(box.top, textarea.getBoundingClientRect().top);
        const above = top - 16;
        const below = innerHeight - box.bottom - 16;
        const up = above >= 320 || above >= below;
        // Anchored on the button's side, so it doesn't move as it fills.
        picker.style.bottom = up ? `${innerHeight - top + 8}px` : "auto";
        picker.style.top = up ? "auto" : `${box.bottom + 8}px`;
        picker.style.maxHeight = `min(26rem, ${Math.max(160, up ? above : below)}px)`;
        picker.style.left = `${Math.max(8, Math.min(box.left, innerWidth - picker.offsetWidth - 8))}px`;
      });
      // Focusing the search field on a phone would bring up the keyboard
      // over the emoji.
      (touch ? picker : search).focus();
    };
  }

  // Opens the emoji picker for a text field, once setupReactions has it.
  let openEmojiFor = null;

  // Puts an emoji where the caret is, or over the selected text, as if
  // typed: undo takes it back out. Custom emoji go in as `:name:`.
  function insertEmoji(textarea, choice) {
    if (!textarea.isConnected) return;
    const text = choice.querySelector("img") ? `:${choice.dataset.emoji}:` : choice.textContent.trim();
    textarea.focus();
    if (document.execCommand("insertText", false, text)) return;
    textarea.setRangeText(text, textarea.selectionStart, textarea.selectionEnd, "end");
    textarea.dispatchEvent(new Event("input", { bubbles: true }));
  }

  // A message's menu: edit, pin, save, copy a link and delete, in place.
  // Without JavaScript the same link opens a page with these actions.
  const messageMenu = document.createElement("div");
  messageMenu.id = "message-menu";
  messageMenu.setAttribute("popover", "");
  messageMenu.className = "m-0 w-56 rounded-xl border border-line bg-white py-1 text-sm shadow-xl dark:border-night-line dark:bg-night-2 dark:text-haint-2";
  document.body.append(messageMenu);

  const post = (url, fields = {}) =>
    fetch(url, { method: "POST", headers: { "x-sideporch-fetch": "1" }, body: new URLSearchParams(fields) });

  function openMessageMenu(trigger, extraEntries = []) {
    const item = trigger.closest("li[data-message-id]");
    if (!item || !messageMenu.showPopover) return false;
    const base = `/c/${item.dataset.channelId}/m/${item.dataset.messageId}`;
    const mine = item.dataset.user === app?.dataset.me;
    const moderator = app?.dataset.moderator !== undefined;
    const deleted = item.dataset.deleted !== undefined;
    const entries = [];
    const answer = item.querySelector(".message-tools [data-reply]");
    if (answer && !item.closest("[data-no-reply]")) {
      entries.push(["Reply", () => replyTo(item) || (location.href = answer.href)]);
    }
    const thread = item.querySelector(".message-tools [data-open-thread]");
    if (thread && !deleted) entries.push(["Reply in thread", () => (location.href = thread.href)]);
    if (mine && !deleted && stillEditable(item)) entries.push(["Edit message", () => startEdit(item)]);
    if (!deleted) {
      entries.push([item.dataset.pinned !== undefined ? "Unpin" : "Pin to channel", () => post(`${base}/pin`)]);
      entries.push([
        item.dataset.saved !== undefined ? "Remove from saved" : "Save for later",
        async () => {
          const response = await post(`${base}/save`);
          if (!response.ok) return;
          const { saved } = await response.json();
          for (const copy of messageCopies(item.dataset.messageId)) {
            if (saved) copy.dataset.saved = "";
            else delete copy.dataset.saved;
          }
        },
      ]);
    }
    entries.push(...extraEntries.map((entry) => entry(item, base)).filter(Boolean));
    entries.push(["Copy link", () => navigator.clipboard?.writeText(`${location.origin}${base}`)]);
    if (!mine && !deleted && item.dataset.user) {
      entries.push([
        "Report message",
        async () => {
          const reason = prompt("What's wrong with this message? Moderators will look at it.");
          if (reason === null) return;
          const response = await post(`${base}/report`, { reason });
          toast(response.ok ? "Thanks. Moderators will look at it." : "That report didn't go through. Try again.");
        },
      ]);
    }
    if ((mine || moderator) && !deleted) {
      entries.push([
        "Delete message",
        async () => {
          if (confirm("Delete this message? This can't be undone.")) await post(`${base}/delete`);
        },
        "text-red-700 dark:text-red-300",
      ]);
    }
    messageMenu.replaceChildren(
      ...entries.map(([label, run, tone = ""]) => {
        const button = document.createElement("button");
        button.type = "button";
        button.className = `block w-full px-3 py-1.5 text-left hover:bg-screen dark:hover:bg-night ${tone}`;
        button.textContent = label;
        button.addEventListener("click", () => {
          messageMenu.hidePopover();
          run();
        });
        return button;
      }),
    );
    markOpener(messageMenu, trigger);
    messageMenu.showPopover();
    const box = trigger.getBoundingClientRect();
    messageMenu.style.top = `${Math.max(8, Math.min(box.bottom + 4, innerHeight - messageMenu.offsetHeight - 8))}px`;
    messageMenu.style.left = `${Math.max(8, Math.min(box.right - messageMenu.offsetWidth, innerWidth - messageMenu.offsetWidth - 8))}px`;
    messageMenu.querySelector("button")?.focus();
    return true;
  }
  function toast(text) {
    const note = document.createElement("p");
    note.setAttribute("role", "status");
    note.className = "fixed bottom-6 left-1/2 z-50 -translate-x-1/2 rounded-xl bg-floor px-4 py-2 text-sm text-white shadow-xl";
    note.textContent = text;
    document.body.append(note);
    setTimeout(() => note.remove(), 4000);
  }
  async function remindAbout(base, when) {
    const response = await post(`${base}/remind`, { when });
    if (!response.ok) return toast("That reminder didn't work. Try again.");
    const { at } = await response.json();
    toast(`I'll remind you ${at}, in your notes to self.`);
  }
  // Reading aloud: the server's voice when it has one, else the device's.
  let reading = null;
  function stopReading() {
    reading?.audio?.pause();
    if (reading?.device) speechSynthesis.cancel();
    reading = null;
  }
  function readOnDevice(item) {
    if (!("speechSynthesis" in window)) return toast("This browser can't read aloud.");
    const text = item.querySelector("[data-body]")?.innerText?.trim();
    if (!text) return;
    const utterance = new SpeechSynthesisUtterance(text);
    utterance.onend = () => (reading = null);
    reading = { id: item.dataset.messageId, device: true };
    speechSynthesis.speak(utterance);
  }
  function readAloud(item, base) {
    stopReading();
    if (app?.dataset.voice !== "server") return readOnDevice(item);
    const audio = new Audio(`${base}/speech`);
    reading = { id: item.dataset.messageId, audio };
    audio.onended = () => (reading = null);
    audio.onerror = () => {
      toast("The server's voice didn't work; this device reads it instead.");
      readOnDevice(item);
    };
    toast("Reading aloud…");
    audio.play().catch(() => {});
  }
  const menuExtras = [
    (item, base) => {
      if (item.dataset.deleted !== undefined || !item.querySelector("[data-body]")) return null;
      return reading?.id === item.dataset.messageId ? ["Stop reading", stopReading] : ["Read aloud", () => readAloud(item, base)];
    },
    (item, base) => (item.dataset.deleted === undefined ? ["Remind me in 1 hour", () => remindAbout(base, "in 1 hour")] : null),
    (item, base) => (item.dataset.deleted === undefined ? ["Remind me tomorrow", () => remindAbout(base, "tomorrow")] : null),
    (item, base) =>
      item.querySelector("[data-preview]") && (item.dataset.user === app?.dataset.me || app?.dataset.admin !== undefined)
        ? ["Remove preview", () => post(`${base}/preview/remove`)]
        : null,
  ];

  // Send later: presets and a date and time, from the clock next to Send.
  const schedulePicker = document.createElement("div");
  schedulePicker.id = "schedule-picker";
  schedulePicker.setAttribute("popover", "");
  schedulePicker.className = "m-0 w-64 rounded-xl border border-line bg-white p-2 text-sm shadow-xl dark:border-night-line dark:bg-night-2 dark:text-haint-2";
  document.body.append(schedulePicker);
  function openSchedule(form, trigger) {
    if (!schedulePicker.showPopover) return;
    const textarea = form.querySelector("textarea");
    const error = form.querySelector("[data-composer-error]");
    const send = (when) => {
      schedulePicker.hidePopover();
      if (!textarea.value.trim()) {
        error.textContent = "Write the message first, then pick when to send it.";
        error.classList.remove("hidden");
        return;
      }
      const field = document.createElement("input");
      field.type = "hidden";
      field.name = "send_at";
      field.value = when;
      form.append(field);
      form.requestSubmit();
      field.remove();
    };
    const heading = document.createElement("p");
    heading.className = "px-2 pb-1 pt-1 text-xs font-semibold text-muted dark:text-haint";
    heading.textContent = "Send later";
    const presets = [
      ["In 1 hour", "in 1 hour"],
      ["Tomorrow at 9:00", "tomorrow at 9:00"],
      ["Monday at 9:00", "monday at 9:00"],
    ].map(([label, when]) => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "block w-full rounded-lg px-2 py-1.5 text-left hover:bg-screen dark:hover:bg-night";
      button.textContent = label;
      button.addEventListener("click", () => send(when));
      return button;
    });
    const custom = document.createElement("form");
    custom.className = "mt-1 flex gap-1 border-t border-line px-1 pt-2 dark:border-night-line";
    const input = document.createElement("input");
    input.type = "datetime-local";
    input.required = true;
    input.className = "field min-w-0 flex-1 py-1 text-sm";
    input.setAttribute("aria-label", "Date and time");
    const pick = document.createElement("button");
    pick.type = "submit";
    pick.className = "btn px-2 py-1 text-xs";
    pick.textContent = "Schedule";
    custom.append(input, pick);
    custom.addEventListener("submit", (event) => {
      event.preventDefault();
      send(input.value);
    });
    schedulePicker.replaceChildren(heading, ...presets, custom);
    schedulePicker.showPopover();
    const box = trigger.getBoundingClientRect();
    schedulePicker.style.left = `${Math.max(8, Math.min(box.right - schedulePicker.offsetWidth, innerWidth - schedulePicker.offsetWidth - 8))}px`;
    schedulePicker.style.bottom = `${Math.max(8, innerHeight - box.top + 8)}px`;
  }
  document.addEventListener("click", (event) => {
    const trigger = event.target.closest("a[data-actions]");
    if (trigger && openMessageMenu(trigger, menuExtras)) event.preventDefault();
  });

  // Admins can limit how long messages stay editable.
  function stillEditable(item) {
    const minutes = Number(document.querySelector("[data-edit-minutes]")?.dataset.editMinutes || 0);
    return !minutes || Date.now() - Number(item.dataset.created) <= minutes * 60000;
  }

  // Edits a message in place: Enter saves, Escape cancels.
  async function startEdit(item) {
    if (item.querySelector("form[data-edit]")) return;
    const base = `/c/${item.dataset.channelId}/m/${item.dataset.messageId}`;
    const response = await fetch(`${base}/source`);
    if (!response.ok) return;
    const { body } = await response.json();
    const content = item.querySelector("[data-body]");
    const form = document.createElement("form");
    form.dataset.edit = "";
    form.className = "my-1";
    const textarea = document.createElement("textarea");
    textarea.className = "field min-h-20 text-sm";
    textarea.value = body;
    textarea.setAttribute("aria-label", "Edit message");
    const row = document.createElement("div");
    row.className = "mt-1 flex items-center gap-2 text-xs text-muted dark:text-haint";
    const hint = document.createElement("span");
    hint.textContent = "Enter to save, Escape to cancel";
    const cancel = document.createElement("button");
    cancel.type = "button";
    cancel.className = "btn-quiet ml-auto px-2 py-1 text-xs";
    cancel.textContent = "Cancel";
    const save = document.createElement("button");
    save.type = "submit";
    save.className = "btn px-2 py-1 text-xs";
    save.textContent = "Save";
    row.append(hint, cancel, save);
    const smiley = document.querySelector("[data-emoji-button] svg, a[data-react] svg")?.cloneNode(true);
    if (openEmojiFor && smiley) {
      const emoji = document.createElement("button");
      emoji.type = "button";
      emoji.className = "-ml-1.5 shrink-0 rounded-lg p-1.5 hover:bg-screen hover:text-ink dark:hover:bg-night";
      emoji.title = "Add emoji";
      emoji.setAttribute("aria-label", "Add emoji");
      emoji.setAttribute("aria-haspopup", "dialog");
      smiley.setAttribute("class", "h-5 w-5");
      emoji.append(smiley);
      emoji.addEventListener("click", () => openEmojiFor(textarea, emoji));
      row.prepend(emoji);
    }
    form.append(textarea, row);
    const close = () => {
      form.remove();
      if (content) content.hidden = false;
      const missed = heldBack.get(item);
      if (missed) replaceMessage(item.dataset.messageId, missed);
    };
    if (content) {
      content.hidden = true;
      content.after(form);
    } else {
      item.querySelector(".min-w-0.flex-1")?.append(form);
    }
    textarea.focus();
    textarea.setSelectionRange(textarea.value.length, textarea.value.length);
    cancel.addEventListener("click", close);
    textarea.addEventListener("keydown", (event) => {
      if (event.key === "Escape") {
        event.preventDefault();
        close();
      } else if (event.key === "Enter" && !event.shiftKey && !event.isComposing && !touch) {
        event.preventDefault();
        form.requestSubmit();
      }
    });
    form.addEventListener("submit", async (event) => {
      event.preventDefault();
      if (!textarea.value.trim()) return;
      const answer = await post(`${base}/edit`, { body: textarea.value });
      if (answer.ok) {
        close();
      } else {
        hint.textContent = (await answer.text()).slice(0, 200) || "Couldn't save. Try again.";
        hint.className = "text-red-700 dark:text-red-300";
      }
    });
  }

  // Trying on themes: the page takes a theme or mode as soon as it is picked.
  const themePicker = document.querySelector("[data-theme-picker]");
  if (themePicker) {
    const root = document.documentElement;
    const systemDark = matchMedia("(prefers-color-scheme: dark)");
    themePicker.addEventListener("change", () => {
      const theme = themePicker.querySelector("input[name=theme]:checked");
      const mode = themePicker.querySelector("input[name=appearance]:checked")?.value || root.dataset.appearance;
      if (theme?.value) root.dataset.theme = theme.value;
      const hasLight = theme?.dataset.light !== "false";
      const hasDark = theme?.dataset.dark !== "false";
      const dark = !hasLight || (hasDark && (mode === "dark" || (mode === "system" && systemDark.matches)));
      root.classList.toggle("dark", dark);
    });
  }

  // Keyboard shortcuts: Cmd/Ctrl+K jumps anywhere, Alt+Up/Down moves
  // between channels (with Shift, unread ones), Escape closes a thread,
  // and Cmd/Ctrl+/ lists them all.
  function popoverPanel(id, className) {
    const panel = document.createElement("div");
    panel.id = id;
    panel.setAttribute("popover", "");
    panel.className = className;
    document.body.append(panel);
    return panel;
  }
  const switcher = popoverPanel(
    "switcher",
    "mx-auto mt-[12vh] w-[32rem] max-w-[92vw] overflow-hidden rounded-xl border border-line bg-white shadow-2xl dark:border-night-line dark:bg-night-2 dark:text-haint-2",
  );
  function openSwitcher() {
    if (!switcher.showPopover) return;
    const places = [...document.querySelectorAll("nav a[data-channel-link], nav a[data-nav-link]")].map((link) => ({
      label: link.textContent.trim(),
      href: link.getAttribute("href"),
      unread: link.dataset.unread !== undefined,
    }));
    places.push({ label: "Browse channels", href: "/channels/browse" }, { label: "People", href: "/people" });
    const input = document.createElement("input");
    input.type = "search";
    input.placeholder = "Jump to a channel, person or page";
    input.setAttribute("aria-label", input.placeholder);
    input.className = "w-full border-b border-line bg-transparent px-4 py-3 outline-hidden dark:border-night-line";
    const list = document.createElement("ul");
    list.className = "max-h-80 overflow-y-auto py-1";
    list.setAttribute("role", "listbox");
    let matches = [];
    let chosen = 0;
    const render = () => {
      const query = input.value.trim().toLowerCase();
      matches = places.filter((place) => place.label.toLowerCase().includes(query)).slice(0, 12);
      if (query) matches.push({ label: `Search messages for “${input.value.trim()}”`, href: `/search?q=${encodeURIComponent(input.value.trim())}` });
      chosen = Math.min(chosen, Math.max(0, matches.length - 1));
      list.replaceChildren(
        ...matches.map((place, index) => {
          const item = document.createElement("li");
          item.setAttribute("role", "option");
          item.setAttribute("aria-selected", index === chosen ? "true" : "false");
          item.className = "cursor-pointer px-4 py-1.5 aria-selected:bg-haint-2 dark:aria-selected:bg-floor-2";
          item.textContent = place.label;
          if (place.unread) item.classList.add("font-bold");
          item.addEventListener("mousedown", (event) => {
            event.preventDefault();
            location.href = place.href;
          });
          return item;
        }),
      );
    };
    input.addEventListener("input", () => {
      chosen = 0;
      render();
    });
    input.addEventListener("keydown", (event) => {
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        chosen = (chosen + (event.key === "ArrowDown" ? 1 : matches.length - 1)) % Math.max(1, matches.length);
        render();
      } else if (event.key === "Enter" && matches[chosen]) {
        event.preventDefault();
        location.href = matches[chosen].href;
      }
    });
    switcher.replaceChildren(input, list);
    render();
    switcher.showPopover();
    input.focus();
  }

  const shortcutHelp = popoverPanel(
    "shortcuts",
    "mx-auto mt-[12vh] w-[28rem] max-w-[92vw] rounded-xl border border-line bg-white p-5 shadow-2xl dark:border-night-line dark:bg-night-2 dark:text-haint-2",
  );
  function openShortcuts() {
    if (!shortcutHelp.showPopover) return;
    const mod = /Mac|iPhone|iPad/.test(navigator.platform) ? "⌘" : "Ctrl";
    const rows = [
      [`${mod} K`, "Jump to a channel, person or page"],
      ["Alt ↑ / ↓", "Previous or next channel"],
      ["Alt Shift ↑ / ↓", "Previous or next unread channel"],
      ["↑", "Edit your last message (in an empty composer)"],
      ["Shift ↑ / ↓", "Pick a message to reply to (in an empty composer)"],
      ["Enter / Shift Enter", "Send / new line"],
      ["Tab, then ↑ / ↓", "Move through the messages"],
      ["Enter on a message", "Edit, pin, save, copy a link and more"],
      ["Escape", "Cancel a reply, or close the thread"],
      [`${mod} /`, "Show these shortcuts"],
    ];
    const heading = document.createElement("h2");
    heading.className = "mb-3 text-lg font-bold";
    heading.textContent = "Keyboard shortcuts";
    const table = document.createElement("dl");
    table.className = "grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 text-sm";
    for (const [keys, what] of rows) {
      const term = document.createElement("dt");
      term.className = "font-mono font-semibold";
      term.textContent = keys;
      const description = document.createElement("dd");
      description.textContent = what;
      table.append(term, description);
    }
    shortcutHelp.replaceChildren(heading, table);
    shortcutHelp.showPopover();
  }

  function moveChannel(step, unreadOnly) {
    const links = [...document.querySelectorAll("nav a[data-channel-link]")];
    if (links.length === 0) return;
    const current = links.findIndex((link) => link.getAttribute("aria-current") === "page");
    for (let offset = 1; offset <= links.length; offset += 1) {
      const index = (current + step * offset + links.length * offset) % links.length;
      const link = links[index];
      if (!unreadOnly || link.dataset.unread !== undefined) {
        location.href = link.getAttribute("href");
        return;
      }
    }
  }

  document.addEventListener("keydown", (event) => {
    const mod = event.metaKey || event.ctrlKey;
    const key = event.key.toLowerCase();
    if (mod && key === "k") {
      event.preventDefault();
      openSwitcher();
    } else if (mod && key === "/") {
      event.preventDefault();
      openShortcuts();
    } else if (event.altKey && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
      event.preventDefault();
      moveChannel(event.key === "ArrowUp" ? -1 : 1, event.shiftKey);
    } else if (event.key === "Escape" && app?.dataset.thread && !document.querySelector(":popover-open") && !event.target.closest?.("form[data-edit]")) {
      const textarea = event.target.closest?.("form[data-composer]")?.querySelector("textarea");
      if (!textarea?.value) location.href = `/c/${app.dataset.channel}`;
    }
  });

  // Nudges people towards a good phone setup: on iPhone and iPad, adding
  // Sideporch to the home screen (the only way to get notifications there);
  // elsewhere, installing it or turning notifications on. Each hint can be
  // dismissed for good on this device.
  function setupInstallHint() {
    const card = document.querySelector("[data-install]");
    if (!card) return;
    const text = card.querySelector("[data-install-text]");
    const action = card.querySelector("[data-install-action]");
    const standalone = matchMedia("(display-mode: standalone)").matches || navigator.standalone === true;
    const iPad = navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1;
    const iOS = /iPhone|iPad|iPod/.test(navigator.userAgent) || iPad;
    const show = (key, message, label, run) => {
      if (localStorage.getItem(`sideporch:hint:${key}`)) return;
      text.textContent = message;
      action.hidden = !label;
      action.textContent = label || "";
      action.onclick = () => {
        card.hidden = true;
        run();
      };
      card.querySelector("[data-install-dismiss]").onclick = () => {
        localStorage.setItem(`sideporch:hint:${key}`, "1");
        card.hidden = true;
      };
      card.hidden = false;
    };
    if (iOS && !standalone) {
      const device = /iPad/.test(navigator.userAgent) || iPad ? "iPad" : "iPhone";
      show("ios", `To get notifications on this ${device}, tap Share, then Add to Home Screen, and open Sideporch from there.`);
      return;
    }
    if ("PushManager" in window && window.Notification?.permission === "default" && (standalone || matchMedia("(pointer: coarse)").matches)) {
      show("notifications", "Turn on notifications to hear about direct messages, mentions and replies.", "Turn on", () =>
        document.querySelector("[data-push-toggle]")?.click(),
      );
    }
    addEventListener("beforeinstallprompt", (event) => {
      event.preventDefault();
      show("install", "Install Sideporch to open it like an app, in its own window.", "Install", async () => {
        event.prompt();
        await event.userChoice.catch(() => null);
      });
    });
  }

  // The tab's title and the app icon show how many conversations are
  // unread, and opening one clears its notifications.
  const pageTitle = document.title;
  // Whether something arrived in the open conversation while hidden.
  let missedHere = false;
  function showUnread() {
    if (!app) return;
    const unread = document.querySelectorAll("nav a[data-channel-link][data-unread]").length + (missedHere ? 1 : 0);
    document.title = unread > 0 ? `(${unread}) ${pageTitle}` : pageTitle;
    if (!("setAppBadge" in navigator)) return;
    (unread > 0 ? navigator.setAppBadge(unread) : navigator.clearAppBadge()).catch(() => {});
  }
  async function clearNotifications() {
    if (!app?.dataset.channel || document.visibilityState !== "visible" || !navigator.serviceWorker) return;
    const registration = await navigator.serviceWorker.getRegistration();
    const shown = (await registration?.getNotifications({ tag: `channel-${app.dataset.channel}` })) ?? [];
    for (const notification of shown) notification.close();
  }

  function base64UrlToBytes(text) {
    const base64 = (text + "===".slice((text.length + 3) % 4)).replace(/-/g, "+").replace(/_/g, "/");
    return Uint8Array.from(atob(base64), (char) => char.charCodeAt(0));
  }

  // The bell in the sidebar turns push notifications on and off for this
  // browser. On iPhone and iPad this needs Sideporch added to the home screen.
  const PUSH_TOLD = "sideporch:push-told";
  async function setupPush() {
    // Without the app around it, this is a page for people who are signed out.
    if (!app) sessionStorage.removeItem(PUSH_TOLD);
    if (!("serviceWorker" in navigator)) return;
    // The worker also shows the offline page, so register it everywhere.
    const registration = await navigator.serviceWorker.register("/sw.js");
    const toggle = document.querySelector("[data-push-toggle]");
    if (!toggle || !("PushManager" in window) || !window.Notification) return;
    const show = (subscribed) => {
      toggle.setAttribute("aria-pressed", subscribed ? "true" : "false");
      const state = toggle.querySelector("[data-push-state]");
      if (state) state.textContent = subscribed ? "On" : "Off";
    };
    const post = (url, subscription) =>
      fetch(url, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(subscription) });
    const current = await registration.pushManager.getSubscription();
    show(Boolean(current));
    toggle.hidden = false;
    // The server forgets a subscription when its session ends, so tell it
    // again, once per tab and sign-in.
    if (current && sessionStorage.getItem(PUSH_TOLD) === null) {
      const response = await post("/push/subscriptions", current.toJSON());
      if (response.ok) sessionStorage.setItem(PUSH_TOLD, "1");
    }
    toggle.addEventListener("click", async () => {
      const existing = await registration.pushManager.getSubscription();
      if (existing) {
        await post("/push/unsubscribe", existing.toJSON());
        await existing.unsubscribe();
        show(false);
        return;
      }
      if ((await Notification.requestPermission()) !== "granted") return;
      const key = await (await fetch("/push/key")).text();
      const subscription = await registration.pushManager.subscribe({
        userVisibleOnly: true,
        applicationServerKey: base64UrlToBytes(key),
      });
      const response = await post("/push/subscriptions", subscription.toJSON());
      show(response.ok);
    });
  }

  // The account menu closes on a click elsewhere or Escape.
  const accountMenu = document.querySelector("[data-account-menu]");
  if (accountMenu) {
    document.addEventListener("click", (event) => {
      if (accountMenu.open && !accountMenu.contains(event.target)) accountMenu.open = false;
    });
    accountMenu.addEventListener("keydown", (event) => {
      if (event.key === "Escape" && accountMenu.open) {
        accountMenu.open = false;
        accountMenu.querySelector("summary")?.focus();
      }
    });
  }

  function setupCopyButtons() {
    for (const button of document.querySelectorAll("[data-copy]")) {
      button.addEventListener("click", async () => {
        const label = button.querySelector("[data-copy-label]");
        try {
          await navigator.clipboard.writeText(button.dataset.copy);
          if (label) label.textContent = "Copied";
        } catch {
          if (label) label.textContent = "Select and copy";
        }
        setTimeout(() => label && (label.textContent = "Copy"), 2000);
      });
    }
  }

  // Matching channels, people and messages under the sidebar's search box,
  // while typing. Enter without a choice opens the full results.
  function setupQuickSearch() {
    const form = document.querySelector("form[data-quick-search]");
    const input = form?.querySelector("input[name=q]");
    const list = form?.querySelector("#quick-results");
    if (!input || !list) return;
    let timer = 0;
    let active = -1;
    let latest = 0;
    const items = () => [...list.querySelectorAll("[role=option]")];
    const close = () => {
      list.hidden = true;
      input.setAttribute("aria-expanded", "false");
      active = -1;
    };
    const highlight = (index) => {
      const options = items();
      active = Math.max(-1, Math.min(index, options.length - 1));
      options.forEach((option, i) => option.setAttribute("aria-selected", i === active ? "true" : "false"));
      options[active]?.scrollIntoView({ block: "nearest" });
    };
    const kinds = { channel: "Channel", person: "Person", message: "Message" };
    const show = (data) => {
      list.replaceChildren();
      if (data.corrected) {
        const note = document.createElement("li");
        note.className = "px-3 py-1 text-xs text-muted";
        note.textContent = `Showing results for “${data.corrected}”`;
        list.append(note);
      }
      for (const item of data.items) {
        const option = document.createElement("li");
        option.setAttribute("role", "option");
        option.setAttribute("aria-selected", "false");
        const link = document.createElement("a");
        link.href = item.href;
        link.tabIndex = -1;
        link.className = "block rounded-lg px-3 py-1.5 hover:bg-screen dark:hover:bg-night";
        const label = document.createElement("span");
        label.className = "block truncate text-sm font-semibold";
        label.textContent = item.label;
        const detail = document.createElement("span");
        detail.className = "block truncate text-xs text-muted";
        detail.textContent = [kinds[item.kind], item.detail].filter(Boolean).join(" · ");
        link.append(label, detail);
        option.append(link);
        list.append(option);
      }
      const all = document.createElement("li");
      all.setAttribute("role", "option");
      all.setAttribute("aria-selected", "false");
      const link = document.createElement("a");
      link.href = `/search?q=${encodeURIComponent(input.value)}`;
      link.tabIndex = -1;
      link.className = "block rounded-lg px-3 py-1.5 text-sm font-semibold text-floor-3 hover:bg-screen dark:text-haint dark:hover:bg-night";
      link.textContent = data.items.length ? "All results" : "Search everything";
      all.append(link);
      list.append(all);
      list.hidden = false;
      input.setAttribute("aria-expanded", "true");
      active = -1;
    };
    input.addEventListener("input", () => {
      clearTimeout(timer);
      const text = input.value.trim();
      if (text.length < 2) return close();
      timer = setTimeout(async () => {
        const request = ++latest;
        const response = await fetch(`/search/suggest?q=${encodeURIComponent(text)}`).catch(() => null);
        if (!response?.ok || request !== latest) return;
        show(await response.json());
      }, 150);
    });
    input.addEventListener("keydown", (event) => {
      if (list.hidden) return;
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        highlight(active + (event.key === "ArrowDown" ? 1 : -1));
      } else if (event.key === "Enter" && active >= 0) {
        event.preventDefault();
        items()[active]?.querySelector("a")?.click();
      } else if (event.key === "Escape") {
        close();
      }
    });
    input.addEventListener("blur", () => setTimeout(close, 150));
  }

  // Passkeys. The server speaks base64url; WebAuthn speaks ArrayBuffers.
  const fromBase64 = (text) => {
    const padded = text.replace(/-/g, "+").replace(/_/g, "/") + "=".repeat((4 - (text.length % 4)) % 4);
    return Uint8Array.from(atob(padded), (c) => c.charCodeAt(0));
  };
  const toBase64 = (buffer) =>
    btoa(String.fromCharCode(...new Uint8Array(buffer)))
      .replace(/\+/g, "-")
      .replace(/\//g, "_")
      .replace(/=+$/, "");
  const postJson = (url, body) =>
    fetch(url, { method: "POST", headers: { "content-type": "application/json", "x-sideporch-fetch": "1" }, body: JSON.stringify(body) });
  // Error pages carry their message in the first paragraph.
  const errorText = async (response) => {
    const page = await response.text();
    return new DOMParser().parseFromString(page, "text/html").querySelector("main p, p")?.textContent || "That didn't work. Try again.";
  };
  const showPasskeyError = (text) => {
    const error = document.querySelector("[data-passkey-error]");
    if (!error) return toast(text);
    error.textContent = text;
    error.classList.remove("hidden");
  };
  // Cancelling the browser's prompt isn't an error worth showing.
  const passkeyFailed = (error) => {
    if (error?.name === "AbortError" || error?.name === "NotAllowedError") return;
    showPasskeyError(error?.message || "The passkey didn't work. Try again.");
  };

  async function addPasskey() {
    try {
      const started = await postJson("/webauthn/register/options", {});
      if (!started.ok) throw new Error(await errorText(started));
      const options = await started.json();
      const publicKey = options.publicKey;
      publicKey.challenge = fromBase64(publicKey.challenge);
      publicKey.user.id = fromBase64(publicKey.user.id);
      publicKey.excludeCredentials = publicKey.excludeCredentials.map((known) => ({ ...known, id: fromBase64(known.id) }));
      const credential = await navigator.credentials.create({ publicKey });
      const response = credential.response;
      const name = prompt("Name this passkey, so you recognize it later (like “Work laptop”):", "") ?? "";
      const result = await postJson("/webauthn/register", {
        ceremony: options.ceremony,
        id: toBase64(credential.rawId),
        clientDataJSON: toBase64(response.clientDataJSON),
        authenticatorData: toBase64(response.getAuthenticatorData()),
        publicKey: toBase64(response.getPublicKey()),
        publicKeyAlgorithm: response.getPublicKeyAlgorithm(),
        transports: response.getTransports?.() ?? [],
        name,
      });
      if (!result.ok) throw new Error(await errorText(result));
      location.href = (await result.json()).redirect;
    } catch (error) {
      passkeyFailed(error);
    }
  }

  // A new account with a passkey instead of a password: make the passkey
  // for this form, name and username, then send the form with it.
  async function createAccountWithPasskey(form) {
    const password = form.elements.password;
    // Everything but the password must be filled in first, like the rules.
    password.required = false;
    const valid = form.reportValidity();
    password.required = true;
    if (!valid) return;
    try {
      const started = await postJson("/webauthn/create/options", {
        form: new URL(form.action).pathname,
        display_name: form.elements.display_name.value,
        username: form.elements.username.value,
        setup_code: form.elements.setup_code?.value ?? "",
      });
      if (!started.ok) throw new Error(await errorText(started));
      const options = await started.json();
      const publicKey = options.publicKey;
      publicKey.challenge = fromBase64(publicKey.challenge);
      publicKey.user.id = fromBase64(publicKey.user.id);
      const credential = await navigator.credentials.create({ publicKey });
      const response = credential.response;
      form.elements.passkey.value = JSON.stringify({
        ceremony: options.ceremony,
        id: toBase64(credential.rawId),
        clientDataJSON: toBase64(response.clientDataJSON),
        authenticatorData: toBase64(response.getAuthenticatorData()),
        publicKey: toBase64(response.getPublicKey()),
        publicKeyAlgorithm: response.getPublicKeyAlgorithm(),
        transports: response.getTransports?.() ?? [],
      });
      password.value = "";
      password.required = false;
      form.requestSubmit();
    } catch (error) {
      passkeyFailed(error);
    }
  }

  let passkeyWaiting = null;
  async function signInWithPasskey(next, mediation) {
    passkeyWaiting?.abort();
    const controller = new AbortController();
    passkeyWaiting = controller;
    try {
      const started = await postJson("/webauthn/login/options", {});
      if (!started.ok) throw new Error(await errorText(started));
      const options = await started.json();
      const publicKey = options.publicKey;
      publicKey.challenge = fromBase64(publicKey.challenge);
      publicKey.allowCredentials = publicKey.allowCredentials.map((known) => ({ ...known, id: fromBase64(known.id) }));
      const credential = await navigator.credentials.get({ publicKey, mediation, signal: controller.signal });
      const response = credential.response;
      const result = await postJson("/webauthn/login", {
        ceremony: options.ceremony,
        id: toBase64(credential.rawId),
        clientDataJSON: toBase64(response.clientDataJSON),
        authenticatorData: toBase64(response.authenticatorData),
        signature: toBase64(response.signature),
        next: next || "",
      });
      if (!result.ok) throw new Error(await errorText(result));
      location.href = (await result.json()).redirect;
    } catch (error) {
      if (mediation !== "conditional") passkeyFailed(error);
    }
  }

  // Dictation: record in the browser, convert to 16 kHz WAV, and let the
  // server's speech model write it down.
  async function toWav16k(blob) {
    const context = new AudioContext();
    const decoded = await context.decodeAudioData(await blob.arrayBuffer());
    context.close();
    const offline = new OfflineAudioContext(1, Math.max(1, Math.ceil(decoded.duration * 16000)), 16000);
    const source = offline.createBufferSource();
    source.buffer = decoded;
    source.connect(offline.destination);
    source.start();
    const samples = (await offline.startRendering()).getChannelData(0);
    const buffer = new ArrayBuffer(44 + samples.length * 2);
    const view = new DataView(buffer);
    const text = (offset, value) => [...value].forEach((c, i) => view.setUint8(offset + i, c.charCodeAt(0)));
    text(0, "RIFF");
    view.setUint32(4, 36 + samples.length * 2, true);
    text(8, "WAVEfmt ");
    view.setUint32(16, 16, true);
    view.setUint16(20, 1, true);
    view.setUint16(22, 1, true);
    view.setUint32(24, 16000, true);
    view.setUint32(28, 32000, true);
    view.setUint16(32, 2, true);
    view.setUint16(34, 16, true);
    text(36, "data");
    view.setUint32(40, samples.length * 2, true);
    samples.forEach((sample, i) => view.setInt16(44 + i * 2, Math.max(-1, Math.min(1, sample)) * 0x7fff, true));
    return buffer;
  }

  function setupDictation(form) {
    const button = form.querySelector("[data-dictate]");
    const textarea = form.querySelector("textarea");
    if (!button || !textarea || !navigator.mediaDevices?.getUserMedia || !window.MediaRecorder) return;
    button.hidden = false;
    let recorder = null;
    let limit = 0;
    button.addEventListener("click", async () => {
      if (recorder) return recorder.stop();
      let stream;
      try {
        stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      } catch {
        return toast("Sideporch can't use the microphone. Allow it for this site to dictate.");
      }
      const chunks = [];
      recorder = new MediaRecorder(stream);
      recorder.ondataavailable = (event) => chunks.push(event.data);
      recorder.onstop = async () => {
        clearTimeout(limit);
        stream.getTracks().forEach((track) => track.stop());
        recorder = null;
        button.setAttribute("aria-pressed", "false");
        button.disabled = true;
        button.title = "Writing it down…";
        try {
          const wav = await toWav16k(new Blob(chunks, { type: chunks[0]?.type }));
          const response = await fetch("/speech/transcribe", {
            method: "POST",
            headers: { "content-type": "audio/wav", "x-sideporch-fetch": "1" },
            body: wav,
          });
          if (!response.ok) throw new Error(await errorText(response));
          const { text } = await response.json();
          if (text) {
            const before = textarea.value.slice(0, textarea.selectionStart);
            const after = textarea.value.slice(textarea.selectionEnd);
            const spaced = (before && !/\s$/.test(before) ? " " : "") + text;
            textarea.value = before + spaced + after;
            textarea.selectionStart = textarea.selectionEnd = before.length + spaced.length;
            textarea.dispatchEvent(new Event("input", { bubbles: true }));
            textarea.focus();
          } else {
            toast("No words heard. Try again a little closer to the microphone.");
          }
        } catch (error) {
          toast(error.message || "Dictation didn't work. Try again.");
        } finally {
          button.disabled = false;
          button.title = "Dictate";
        }
      };
      recorder.start();
      button.setAttribute("aria-pressed", "true");
      button.title = "Stop and write it down";
      toast("Listening. Press the microphone again when you're done.");
      limit = setTimeout(() => recorder?.stop(), 120_000);
    });
  }

  function setupPasskeys() {
    const supported = Boolean(window.PublicKeyCredential && navigator.credentials && isSecureContext);
    for (const note of document.querySelectorAll("[data-passkey-unsupported]")) note.hidden = supported;
    if (!supported) return;
    for (const area of document.querySelectorAll("[data-passkey-area]")) area.hidden = false;
    for (const button of document.querySelectorAll("[data-passkey-add]")) {
      button.hidden = false;
      button.addEventListener("click", addPasskey);
    }
    // Browsers only make passkeys for names, not IP addresses.
    const byName = !/^[\d.]+$|:/.test(location.hostname);
    for (const area of document.querySelectorAll("[data-passkey-create-area]")) {
      if (!byName) continue;
      const form = area.closest("form");
      area.hidden = false;
      area.querySelector("[data-passkey-create]").addEventListener("click", () => createAccountWithPasskey(form));
      // The passkey leads; the password stays as the quieter way.
      const submit = form.querySelector("[data-password-submit]");
      if (submit) submit.className = "btn-quiet mt-2 w-full";
    }
    const buttons = document.querySelectorAll("[data-passkey-login]");
    for (const button of buttons) {
      button.addEventListener("click", () => signInWithPasskey(button.dataset.next));
    }
    // On the login form, offer passkeys in the username field's autofill.
    const username = document.querySelector('input[autocomplete~="webauthn"]');
    if (username && PublicKeyCredential.isConditionalMediationAvailable) {
      PublicKeyCredential.isConditionalMediationAvailable().then((available) => {
        if (available) signInWithPasskey(buttons[0]?.dataset.next, "conditional");
      });
    }
  }

  // The speech admin page follows downloads until they finish.
  const speechAdmin = document.querySelector("[data-speech-admin][data-downloading]");
  if (speechAdmin) {
    const poll = setInterval(async () => {
      const response = await fetch("/admin/speech/status").catch(() => null);
      if (!response?.ok) return;
      const { models } = await response.json();
      let running = false;
      for (const model of models) {
        running ||= model.running;
        const card = speechAdmin.querySelector(`[data-model="${model.key}"]`);
        const bar = card?.querySelector("[data-progress]");
        if (bar) bar.value = model.received;
        const label = card?.querySelector("[data-progress-text]");
        if (label) label.textContent = `Downloading, ${Math.ceil(model.received / 1048576)} of ${Math.ceil(model.total / 1048576)} MB`;
      }
      if (!running) {
        clearInterval(poll);
        location.reload();
      }
    }, 1500);
  }

  for (const link of document.querySelectorAll("a[data-nav-link]")) {
    if (link.pathname === location.pathname) link.setAttribute("aria-current", "page");
  }
  document.querySelectorAll("[data-video] video").forEach(checkVideo);
  localizeTimes(document);
  markOwnReactions(document);
  drawDiagrams(document);
  setupCopyButtons();
  setupPasskeys();
  setupQuickSearch();
  setupReactions();
  setupSoundPreviews();
  if (app?.dataset.sounds !== undefined) unlockSpeaker();
  setupPush().catch((error) => console.warn("sideporch: notifications unavailable", error));
  setupInstallHint();
  showUnread();
  clearNotifications().catch(() => {});
  document.addEventListener("visibilitychange", () => clearNotifications().catch(() => {}));
  if (gifPicker) {
    for (const button of document.querySelectorAll("[data-gif-button]")) button.hidden = false;
  }
  document.querySelectorAll("form[data-composer]").forEach(setupComposer);
  document.querySelectorAll("form[data-composer]").forEach(setupDictation);
  markAllDays();
  for (const id of ["messages", "replies"]) {
    const list = document.getElementById(id);
    if (list) regroup(list);
  }
  if (document.getElementById("messages")) {
    announcer = document.createElement("div");
    announcer.className = "sr-only";
    announcer.setAttribute("role", "log");
    announcer.setAttribute("aria-label", "New messages");
    document.body.append(announcer);
    for (const id of ["scroller", "thread-scroller"]) setupMessageKeys(document.getElementById(id));
  }
  // "Today" turns into "Yesterday" at midnight.
  if (document.getElementById("day-divider")) {
    const untilTomorrow = () => new Date().setHours(24, 0, 1, 0) - Date.now();
    const atMidnight = () => {
      markAllDays();
      setTimeout(atMidnight, untilTomorrow());
    };
    setTimeout(atMidnight, untilTomorrow());
  }
  // A link to a message shows it; otherwise a conversation starts at its end.
  const linked = /^#m\d+$/.test(location.hash) ? messageCopies(location.hash.slice(2)).findLast((item) => item.offsetParent) : null;
  for (const id of ["scroller", "thread-scroller"]) {
    const scroller = document.getElementById(id);
    if (scroller?.contains(linked)) showFound(linked);
    else scrollToEnd(scroller);
    keepAtEnd(scroller);
  }
  if (app) {
    connect();
    const composer = document.querySelector(app.dataset.thread ? "aside form[data-composer] textarea" : "form[data-composer] textarea");
    if (composer && matchMedia("(pointer: fine)").matches) composer.focus();
  }
})();
