// Only this homepage counts actions. Nothing in a reply or ballot enters a request.
const sent = new Set();
function count(action) {
  if (
    location.origin !== "https://sideporch.app" ||
    navigator.webdriver || navigator.globalPrivacyControl || navigator.doNotTrack === "1" ||
    document.visibilityState !== "visible" || sent.has(action)
  ) return;
  sent.add(action);
  // The Worker answers with or without the final slash.
  fetch(`/_events/${action}/`, {
    method: "POST",
    headers: { "X-Site-Event": "1" },
    credentials: "omit",
    referrerPolicy: "no-referrer",
    redirect: "error",
    keepalive: true,
  }).catch(() => {});
}

const chat = document.querySelector("#try");
const status = chat.querySelector("[role=status]");
const reset = chat.querySelector("#reset-chat");

// Thread replies are text nodes. The composer has no form, action or storage.
const threads = [...chat.querySelectorAll(".thread")].map(thread => {
  const author = thread.closest(".msg").querySelector(".who").firstChild.textContent.trim();
  const replies = thread.querySelector("ol");
  const originalCount = replies.children.length;
  const label = thread.querySelector("summary span");
  const update = () => {
    const n = replies.children.length;
    label.textContent = n + (n === 1 ? " reply" : " replies");
  };

  thread.append(chat.querySelector("#composer").content.cloneNode(true));
  const input = thread.querySelector("textarea");
  const button = thread.querySelector("button");
  input.setAttribute("aria-label", `Reply to ${author}`);
  input.addEventListener("input", () => { button.disabled = !input.value.trim(); });
  input.addEventListener("keydown", event => {
    if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
      event.preventDefault();
      button.click();
    }
  });
  button.addEventListener("click", () => {
    const text = input.value.trim();
    if (!text) return;
    const message = document.createElement("li");
    const name = document.createElement("b");
    name.textContent = "You";
    message.append(name, " ", text);
    replies.append(message);
    update();
    replies.scrollTop = replies.scrollHeight;
    input.value = "";
    button.disabled = true;
    input.focus();
    status.textContent = `Reply added to ${author}’s thread. ${label.textContent}.`;
    count("reply");
  });

  return () => {
    thread.open = false;
    while (replies.children.length > originalCount) replies.lastChild.remove();
    input.value = "";
    button.disabled = true;
    update();
  };
});

const ballot = chat.querySelector("#ballot");
const options = [...ballot.querySelectorAll(".option")];
const names = options.map(option => option.textContent);
const vote = ballot.querySelector("#vote");
const order = [];
const result = chat.querySelector("#result");
const verdict = result.querySelector(".verdict");
const bars = result.querySelector(".bars");
const change = result.querySelector("#change");

function showRanks() {
  options.forEach((option, i) => {
    const rank = order.indexOf(i) + 1;
    option.querySelector(".rank").textContent = rank || "";
    option.setAttribute("aria-pressed", String(Boolean(rank)));
    option.setAttribute("aria-label", rank ? `${names[i]}, rank ${rank}` : names[i]);
  });
  vote.disabled = order.length === 0;
}

options.forEach((option, i) => {
  option.addEventListener("click", () => {
    if (order.includes(i)) order.splice(order.indexOf(i), 1);
    else order.push(i);
    showRanks();
    status.textContent = order.length
      ? "Your ranking. " + order.map(index => names[index]).join(", ")
      : "Ranking cleared.";
  });
});

vote.addEventListener("click", () => {
  // For these ten sample ballots plus any one visitor, the first round
  // always eliminates Taco truck. As in src/polls.rs, a partial ranking
  // without a surviving option drops out of the next round.
  const ballots = [[0], [0], [0], [0], [1], [1], [1], [1], [2, 0], [2, 1], order];
  const first = names.map((_, i) => ballots.filter(row => row[0] === i).length);
  const last = [0, 1].map(i => ballots.filter(row => row.find(choice => choice !== 2) === i).length);
  const winner = last[0] === last[1] ? -1 : Number(last[1] > last[0]);
  verdict.textContent = winner === -1
    ? "Ramen and pizza tie in round 2"
    : `${names[winner]} wins in round 2`;

  bars.replaceChildren();
  last.forEach((votes, i) => {
    const row = document.createElement("li");
    const tally = document.createElement("b");
    tally.textContent = `${first[i]} → ${votes}`;
    row.style.setProperty("--share", `${100 * votes / (last[0] + last[1])}%`);
    row.classList.toggle("winner", i === winner);
    row.append(names[i], tally);
    bars.append(row);
  });
  chat.querySelector("#transfer").textContent =
    `Taco truck dropped out with ${first[2]} votes. One moved to ramen and one to pizza. ` +
    (order[0] !== 2 ? "Your first choice stayed in."
      : order.length > 1 ? `Yours went to ${names[order[1]]}.` : "You had no second choice.");
  ballot.hidden = true;
  result.hidden = false;
  verdict.focus({ preventScroll: true });
  count("vote");
});

change.addEventListener("click", () => {
  result.hidden = true;
  ballot.hidden = false;
  options[0].focus({ preventScroll: true });
});

reset.addEventListener("click", () => {
  for (const clear of threads) clear();
  order.length = 0;
  showRanks();
  ballot.hidden = false;
  result.hidden = true;
  status.textContent = "Sample chat reset.";
});

showRanks();
reset.hidden = false;
ballot.hidden = false;

document.addEventListener("click", event => {
  const link = event.target.closest("a");
  if (!link) return;
  if (link.origin === "https://sideporch-demo.fly.dev") count("demo");
  else if (link.origin === "https://github.com" && link.pathname.startsWith("/niklas-heer/sideporch")) count("github");
  else if (link.origin === location.origin) {
    if (link.hash === "#install" || link.pathname === "/docs/get-started/install/") count("install");
    else if (link.pathname.startsWith("/docs/")) count("docs");
  }
});
// Both install commands have a copy button (site.js sends the event).
document.addEventListener("copied", () => count("install"));
document.addEventListener("visibilitychange", () => count("view"));
count("view");
