// Sajilo home sharing: the web app phones, tablets and TVs open.
// Routes: / (home), /discover, /search, /t/{title} (a show or film), /play/{key} (the player).
"use strict";

const COLORS = ["#e5484d", "#3b82f6", "#10b981", "#f59e0b", "#a855f7", "#ec4899", "#14b8a6", "#64748b"];
const HLS_JS = "https://cdn.jsdelivr.net/npm/hls.js@1/dist/hls.min.js";
const app = document.getElementById("app");
const isApple = /iPhone|iPad|iPod/.test(navigator.userAgent) ||
  (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1) ||
  (/Safari/.test(navigator.userAgent) && !/Chrome|Chromium|Android/.test(navigator.userAgent));

const state = { me: null, items: [], titles: new Map(), loaded: 0, query: "", searchQ: "", discover: null };
let leave = null; // cleanup for the current view
let depth = 0; // pages opened inside the app, so Back never leaves it
let pingTimer = null;

// ---------- helpers ----------

const ICONS = {
  back: '<path d="M15 18l-6-6 6-6"/>',
  search: '<circle cx="11" cy="11" r="7"/><path d="M20 20l-3.5-3.5"/>',
  play: '<path d="M7 4.5v15a1 1 0 0 0 1.5.86l12-7.5a1 1 0 0 0 0-1.72l-12-7.5A1 1 0 0 0 7 4.5z"/>',
  pause: '<rect x="6" y="4" width="4" height="16" rx="1"/><rect x="14" y="4" width="4" height="16" rx="1"/>',
  lock: '<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>',
  rewind: '<path d="M3 12a9 9 0 1 0 3-6.7"/><path d="M3 4v5h5"/>',
  forward: '<path d="M21 12a9 9 0 1 1-3-6.7"/><path d="M21 4v5h-5"/>',
  cc: '<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M10 10.5a2 2 0 1 0 0 3M16 10.5a2 2 0 1 0 0 3"/>',
  sound: '<path d="M11 5L6 9H3v6h3l5 4z"/><path d="M15.5 8.5a5 5 0 0 1 0 7M18.5 5.5a9 9 0 0 1 0 13"/>',
  pip: '<rect x="3" y="5" width="18" height="14" rx="2"/><rect x="12" y="12" width="7" height="5" rx="1"/>',
  full: '<path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/>',
  gear: '<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"/>',
  check: '<path d="M5 12l5 5L20 7"/>',
  home: '<path d="M3 11l9-7 9 7v9a1 1 0 0 1-1 1h-5v-6H9v6H4a1 1 0 0 1-1-1z"/>',
  discover: '<circle cx="12" cy="12" r="9"/><path d="M15.5 8.5l-2 5-5 2 2-5z"/>',
  download: '<path d="M12 4v11M7 10l5 5 5-5M5 20h14"/>',
  wifi: '<path d="M2 8.5a15 15 0 0 1 20 0"/><path d="M5 12a10 10 0 0 1 14 0"/><path d="M8.5 15.5a5 5 0 0 1 7 0"/><circle cx="12" cy="19" r="1"/>',
  people: '<circle cx="9" cy="8" r="3.2"/><path d="M3 20a6 6 0 0 1 12 0"/><circle cx="17" cy="9" r="2.5"/><path d="M16 14.2a5 5 0 0 1 6 4.8"/>',
};

function icon(name, filled) {
  const style = filled ? ' style="fill:currentColor;stroke:none"' : "";
  return `<svg class="i" viewBox="0 0 24 24"${style}>${ICONS[name]}</svg>`;
}

// Builds an element: el("div.class", {attr}, children...).
function el(spec, attrs, ...children) {
  const [tag, ...classes] = spec.split(".");
  const node = document.createElement(tag || "div");
  if (classes.length) node.className = classes.join(" ");
  if (tag === "img") {
    // Pictures fade in when they arrive instead of popping (see app.css).
    node.addEventListener("load", () => node.classList.add("in"));
    node.addEventListener("error", () => node.classList.add("in", "broken"));
  }
  for (const [key, value] of Object.entries(attrs || {})) {
    if (value === undefined || value === null || value === false) continue;
    if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
    else if (key === "html") node.innerHTML = value;
    else if (key === "text") node.textContent = value;
    else if (key === "style") node.style.cssText = value;
    else node.setAttribute(key, value === true ? "" : value);
  }
  for (const child of children.flat()) {
    if (child === null || child === undefined || child === false) continue;
    node.append(child instanceof Node ? child : document.createTextNode(String(child)));
  }
  return node;
}

// Grey shapes where content is about to be, so the page doesn't jump
// when it arrives. `kind`: "rows" (shelves of posters), "title" (a title
// page), "list" (search results).
function skeleton(kind) {
  const posters = (n) => el("div.strip.posters", {}, Array.from({ length: n }, () =>
    el("div.tile", {}, el("div.thumb.poster.sk"), el("div.sk.line.short"))));
  if (kind === "title") {
    return el("div.sk-page", {}, el("div.sk.hero"),
      el("div.sk-pad", {}, el("div.sk.line.big"), el("div.sk.line"), el("div.sk.line.short"),
        Array.from({ length: 5 }, () => el("div.sk-episode", {}, el("div.sk.still"),
          el("div.sk-lines", {}, el("div.sk.line"), el("div.sk.line.short"))))));
  }
  if (kind === "list") return posters(4);
  return el("div.sk-page", {}, [0, 1, 2].map(() => el("section.row", {},
    el("div.sk.line.heading"), posters(6))));
}


function clock(secs) {
  secs = Math.max(0, Math.floor(secs || 0));
  const h = Math.floor(secs / 3600), m = Math.floor((secs % 3600) / 60), s = secs % 60;
  const mm = h ? String(m).padStart(2, "0") : String(m);
  return (h ? h + ":" : "") + mm + ":" + String(s).padStart(2, "0");
}

function minutesLeft(p) {
  const left = Math.max(0, (p.duration_secs || 0) - (p.position_secs || 0));
  const mins = Math.round(left / 60);
  return mins >= 60 ? `${Math.floor(mins / 60)} h ${mins % 60} min left` : `${Math.max(1, mins)} min left`;
}

function toast(text) {
  const t = el("div.toast", { text });
  document.body.append(t);
  setTimeout(() => t.remove(), 3200);
}

class SignedOut extends Error {}

async function api(path, options) {
  const opts = Object.assign({ credentials: "same-origin" }, options || {});
  if (opts.json !== undefined) {
    opts.method = opts.method || "POST";
    opts.body = JSON.stringify(opts.json);
    opts.headers = { "content-type": "application/json" };
    delete opts.json;
  }
  const res = await fetch(path, opts);
  if (res.status === 401) throw new SignedOut();
  if (!res.ok) {
    let message = `Something went wrong (${res.status}).`;
    try { message = (await res.json()).error || message; } catch (_) { /* not JSON */ }
    throw new Error(message);
  }
  return res.status === 204 ? null : res.json();
}

function go(path, replace) {
  if (replace) history.replaceState(null, "", path);
  else { history.pushState(null, "", path); depth += 1; }
  route();
}

function link(path) {
  return (event) => { event.preventDefault(); go(path); };
}

// ---------- library ----------

function progressOf(item) {
  return item.progress || { position_secs: 0, duration_secs: 0, watched: false, last_watched_at: 0 };
}

function fraction(item) {
  const p = progressOf(item);
  if (p.watched) return 1;
  return p.duration_secs > 0 ? Math.min(1, p.position_secs / p.duration_secs) : 0;
}

function finished(item) {
  const p = progressOf(item);
  return p.watched || (p.duration_secs > 0 && p.position_secs >= p.duration_secs * 0.92);
}

function started(item) {
  return progressOf(item).position_secs >= 30 && !finished(item);
}

async function loadLibrary(force) {
  if (!force && state.loaded && Date.now() - state.loaded < 4000) return;
  const data = await api("/api/library");
  state.items = data.items;
  state.loaded = Date.now();
  state.titles = new Map();
  for (const item of state.items) {
    let title = state.titles.get(item.title_id);
    if (!title) {
      title = { id: item.title_id, name: item.title, poster: item.poster, backdrop: item.backdrop,
        overview: item.overview, year: item.year, items: [] };
      state.titles.set(item.title_id, title);
    }
    title.poster = title.poster || item.poster;
    title.backdrop = title.backdrop || item.backdrop;
    title.overview = title.overview || item.overview;
    title.items.push(item);
  }
}

// What to play for a title: the one in progress, else the one after the last finished.
function upNext(title) {
  const items = title.items;
  let best = null;
  for (const item of items) {
    const p = progressOf(item);
    if (p.last_watched_at && (!best || p.last_watched_at > progressOf(best).last_watched_at)) best = item;
  }
  if (!best) return { item: items[0], resume: false };
  if (!finished(best)) return { item: best, resume: started(best) };
  const next = items[items.indexOf(best) + 1];
  return next ? { item: next, resume: false } : null;
}

function lastActivity(title) {
  return Math.max(0, ...title.items.map((i) => progressOf(i).last_watched_at || 0));
}

function nextAfter(item) {
  const title = state.titles.get(item.title_id);
  if (!title) return null;
  return title.items[title.items.indexOf(item) + 1] || null;
}

function posterThumb(title) {
  return el("div.thumb.poster", {},
    title.poster ? el("img", { src: title.poster, alt: "", loading: "lazy" }) : el("div.fallback", { text: title.name }));
}

// ---------- views ----------

function avatar(name, index, small) {
  const node = el(`div.avatar${small ? ".small" : ""}`, { style: `background:${COLORS[(index || 0) % COLORS.length]}` },
    (name || "?").trim().charAt(0).toUpperCase());
  return node;
}

async function signInView() {
  stopPing();
  let data;
  try {
    data = await api("/api/profiles");
  } catch (e) {
    app.replaceChildren(el("div.center", {}, el("p", { text: e.message }), el("button.btn", { onclick: () => route() }, "Try again")));
    return;
  }
  if (data.door && data.door !== "open") { doorView(data); return; }
  const expired = new URLSearchParams(location.search).has("expired");
  const grid = el("div.grid");
  for (const p of data.profiles) {
    const face = avatar(p.name, p.avatar);
    if (p.pin) face.append(el("span.lock", { html: icon("lock") }));
    grid.append(el("button.profile", { onclick: () => (p.pin ? askPin(p) : signIn(p.id, "")) }, face, el("span", { text: p.name })));
  }
  if (data.guest) {
    grid.append(el("button.profile", { onclick: () => signIn("guest", "") },
      el("div.avatar.guest", { html: icon("play") }), el("span", { text: "Guest" })));
  }
  const nobody = !data.profiles.length && !data.guest;
  app.replaceChildren(el("div.who", {},
    el("div.muted", { text: data.server }),
    el("h1", { text: "Who's watching?" }),
    expired ? el("p.banner", { text: "That code has expired. Pick a profile, or scan the new code on the computer." }) : null,
    nobody
      ? el("p.note.muted", { text: "Nobody can sign in here yet. On the computer, scan the code under the phone button, or turn on Guest in Settings › Home sharing." })
      : el("p.note.muted", { text: "Pick your profile to see what you can watch." }),
    grid));
}

function askPin(profile) {
  const input = el("input.field", { type: "password", inputmode: "numeric", autocomplete: "off", placeholder: "PIN", "aria-label": "PIN" });
  const error = el("p.error");
  const back = el("div.sheet-back", { onclick: (e) => { if (e.target === back) back.remove(); } });
  const submit = async () => {
    error.textContent = "";
    try {
      await api("/api/signin", { json: { profile: profile.id, pin: input.value } });
      back.remove();
      afterSignIn();
    } catch (e) {
      error.textContent = e.message;
      input.select();
    }
  };
  input.addEventListener("keydown", (e) => { if (e.key === "Enter") submit(); });
  back.append(el("div.sheet", {},
    el("h2", { text: `${profile.name}'s PIN` }), input, error,
    el("button.btn.wide", { onclick: submit }, "Continue")));
  document.body.append(back);
  setTimeout(() => input.focus(), 50);
}

async function signIn(id, pin) {
  try {
    await api("/api/signin", { json: { profile: id, pin } });
    afterSignIn();
  } catch (e) {
    toast(e.message);
  }
}

function afterSignIn() {
  state.me = null;
  state.loaded = 0;
  const path = location.pathname === "/" ? "/" : location.pathname + location.search;
  go(path.replace(/[?&]expired=1/, ""), true);
}

async function signOut() {
  try { await api("/api/signout", { method: "POST" }); } catch (_) { /* signed out anyway */ }
  state.me = null;
  go("/", true);
}

function accountSheet() {
  const back = el("div.sheet-back", { onclick: (e) => { if (e.target === back) back.remove(); } });
  const tip = isApple
    ? "To open this like an app: tap Share, then Add to Home Screen."
    : "To open this like an app: open the browser menu, then Add to Home screen.";
  back.append(el("div.sheet", {},
    el("div", { style: "display:flex;gap:12px;align-items:center" }, avatar(state.me.name, state.me.avatar, true), el("h2", { text: state.me.name })),
    el("p.muted", { text: tip, style: "margin:0" }),
    el("button.btn.secondary.wide", { onclick: () => { back.remove(); signOut(); } }, "Switch profile")));
  document.body.append(back);
}

function topBar() {
  const me = state.me;
  return el("header.top", {},
    el("div.name", { text: me.server }),
    el("button.icon-btn", { onclick: accountSheet, "aria-label": "Profile" },
      me.guest ? el("div.avatar.small.guest", { html: icon("play") }) : avatar(me.name, me.avatar, true)));
}

function continueCard(title, next) {
  const item = next.item;
  const p = progressOf(item);
  const img = title.backdrop || title.poster;
  return el("a.wide-card", { href: `/play/${item.key}`, onclick: link(`/play/${item.key}`) },
    el("div.thumb.landscape", {},
      img ? el("img", { src: img, alt: "", loading: "lazy" }) : el("div.fallback", { text: title.name }),
      el("span.play-badge", { html: icon("play") }),
      next.resume ? el("div.progress", {}, el("i", { style: `width:${fraction(item) * 100}%` })) : null),
    el("div.card-title", { text: title.name }),
    el("div.card-sub", { text: [item.episode, next.resume && p.duration_secs ? minutesLeft(p) : next.resume ? "" : "Up next"].filter(Boolean).join(" · ") }));
}

async function homeView() {
  if (!state.titles || !state.titles.size) app.replaceChildren(topBar(), skeleton("rows"));
  await loadLibrary();
  startPing();
  const titles = [...state.titles.values()];
  const watching = titles
    .filter((t) => lastActivity(t) > 0)
    .sort((a, b) => lastActivity(b) - lastActivity(a))
    .map((t) => [t, upNext(t)])
    .filter(([, next]) => next);
  const searchInput = el("input", { type: "search", placeholder: "Search", value: state.query, "aria-label": "Search" });
  const grid = el("div.grid-posters");
  const fill = () => {
    const q = state.query.trim().toLowerCase();
    const shown = titles.filter((t) => !q || t.name.toLowerCase().includes(q) ||
      t.items.some((i) => i.episode.toLowerCase().includes(q)));
    grid.replaceChildren(...shown.map((t) => {
      const eps = t.items.length;
      const sub = eps > 1 ? `${eps} episodes` : (t.year ? String(t.year) : "Film");
      return el("a", { href: `/t/${encodeURIComponent(t.id)}`, onclick: link(`/t/${encodeURIComponent(t.id)}`) },
        posterThumb(t), el("div.card-title", { text: t.name }), el("div.card-sub", { text: sub }));
    }));
    if (!shown.length) grid.append(el("div.empty", { text: q ? "Nothing matches that." : "" }));
  };
  searchInput.addEventListener("input", () => { state.query = searchInput.value; fill(); });
  fill();
  const body = [topBar(), el("div.search", { html: icon("search") }, searchInput)];
  const parties = el("div");
  body.push(parties);
  partiesRow().then((row) => { if (row) parties.replaceChildren(row); });
  if (!titles.length) {
    body.push(el("div.empty", { text: state.me.guest
      ? "There's nothing here for guests yet."
      : state.me.browse
        ? "Nothing on the computer yet. Find something in Discover or Search, and it gets it for you."
        : "Nothing to watch yet. Videos you add in Sajilo on the computer show up here." }));
  } else {
    if (watching.length) {
      body.push(el("section.row", {}, el("h2", { text: "Continue watching" }),
        el("div.strip", {}, watching.map(([t, next]) => continueCard(t, next)))));
    }
    body.push(el("section.row", {}, el("h2", { text: "Library" })), grid);
  }
  body.push(tabBar("home"));
  app.replaceChildren(...body);
}

async function titleView(id) {
  await loadLibrary();
  startPing();
  const title = state.titles.get(id);
  if (!title) {
    app.replaceChildren(el("div.center", {}, el("p", { text: "That isn't here any more." }),
      el("button.btn", { onclick: () => go("/") }, "Back to the library")));
    return;
  }
  const seasons = [...new Set(title.items.map((i) => i.season).filter((s) => s !== null && s !== undefined))];
  const next = upNext(title);
  const current = next ? next.item : title.items[0];
  let season = current && current.season !== null ? current.season : seasons[0];
  const list = el("div.episodes");
  const chips = el("div.chips");
  const fill = () => {
    chips.replaceChildren(...seasons.map((s) => el(`button.chip${s === season ? ".on" : ""}`,
      { onclick: () => { season = s; fill(); } }, `Season ${s}`)));
    const shown = seasons.length > 1 ? title.items.filter((i) => i.season === season || i.season === null) : title.items;
    list.replaceChildren(...shown.map((item) => {
      const f = fraction(item);
      return el("button.episode", { onclick: () => go(`/play/${item.key}`) },
        el("span.num", { text: item.number !== null && item.number !== undefined ? String(item.number) : "•" }),
        el("span.body", {},
          el("div.t", { text: item.episode || title.name }),
          f > 0 && f < 1 ? el("div.bar", {}, el("i", { style: `width:${f * 100}%` })) : null),
        finished(item) ? el("span.done", { html: icon("check") }) : null);
    }));
  };
  fill();
  const img = title.backdrop || title.poster;
  let label = "Play";
  if (next && next.resume) label = `Resume ${next.item.episode ? next.item.episode.split(" · ")[0] : ""}`.trim();
  else if (next && title.items.length > 1) label = `Play ${next.item.episode.split(" · ")[0]}`;
  const overview = title.overview ? el("p.overview", { text: title.overview, onclick: (e) => e.currentTarget.classList.toggle("open") }) : null;
  app.replaceChildren(
    el("div.hero", {},
      el("div.bg", { style: img ? `background-image:url("${img.replace(/"/g, "%22")}")` : "" }),
      el("button.icon-btn.back", { onclick: () => (depth > 0 ? history.back() : go("/", true)), html: icon("back"), "aria-label": "Back" }),
      el("div.info", {}, posterThumb(title),
        el("div", {}, el("h1", { text: title.name }),
          el("div.muted", { text: [title.year, title.items.length > 1 ? `${title.items.length} episodes` : null].filter(Boolean).join(" · ") })))),
    overview,
    el("div.actions", {}, el("button.btn.wide", { onclick: () => go(`/play/${current.key}`) },
      el("span", { html: icon("play", true) }), label)),
    title.items.length > 1 && seasons.length > 1 ? chips : null,
    title.items.length > 1 ? list : null);
}

// ---------- joining ----------

// The computer asks before new devices join: ask, then wait for its answer.
function doorView(data) {
  stopPing();
  let timer = null;
  const body = el("div.who");
  const draw = (door) => {
    const head = [el("div.muted", { text: data.server }), el("h1", { text: door === "denied" ? "This device is blocked" : "Ask to join" })];
    if (door === "ask") {
      body.replaceChildren(...head,
        el("p.note.muted", { text: "This computer asks before new devices join. Whoever is at it sees your request pop up." }),
        el("button.btn", { onclick: ask }, "Ask to join"),
        el("p.note.muted.small", { text: "Or scan the code on the computer's screen to come straight in." }));
    } else if (door === "waiting") {
      body.replaceChildren(...head,
        el("div.spinner.inline"),
        el("p.note.muted", { text: "Waiting for someone at the computer to allow this device…" }));
    } else {
      body.replaceChildren(...head,
        el("p.note.muted", { text: "The computer turned this device away. Someone there can unblock it in Settings, Home sharing, or you can scan the code on its screen." }),
        el("button.btn.secondary", { onclick: () => route() }, "Check again"));
    }
  };
  async function ask() {
    try {
      const r = await api("/api/knock", { method: "POST" });
      draw(r.door);
      if (r.door === "open") { route(); return; }
      poll();
    } catch (e) { toast(e.message); }
  }
  function poll() {
    clearInterval(timer);
    timer = setInterval(async () => {
      try {
        const r = await api("/api/profiles");
        if (r.door === "open") { clearInterval(timer); route(); }
        else if (r.door !== "waiting") { clearInterval(timer); draw(r.door); }
      } catch (_) { /* tries again */ }
    }, 2000);
  }
  leave = () => clearInterval(timer);
  draw(data.door);
  if (data.door === "waiting") poll();
  app.replaceChildren(body);
}

// ---------- browsing ----------

function tabBar(active) {
  if (!state.me.browse) return null;
  const tab = (path, name, label) => el(`a.tab${active === name ? ".on" : ""}`,
    { href: path, onclick: (e) => { e.preventDefault(); if (active !== name) go(path, true); } },
    el("span", { html: icon(name) }), el("span", { text: label }));
  return el("nav.tabs", {}, tab("/", "home", "Home"), tab("/discover", "discover", "Discover"), tab("/search", "search", "Search"));
}

function cardTile(c) {
  const href = `/t/${encodeURIComponent(c.id)}`;
  const sub = [c.year, c.kind === "movie" ? "Film" : "Series", c.rating ? `★ ${c.rating.toFixed(1)}` : null].filter(Boolean).join(" · ");
  return el("a.tile", { href, onclick: link(href) },
    posterThumb({ name: c.name, poster: c.poster }),
    el("div.card-title", { text: c.name }), el("div.card-sub", { text: sub }));
}

async function discoverView() {
  startPing();
  const rows = el("div");
  app.replaceChildren(topBar(), rows, tabBar("discover"));
  rows.append(skeleton("rows"));
  const data = state.discover && Date.now() - state.discover.at < 10 * 60 * 1000
    ? state.discover.data
    : await api("/api/discover");
  state.discover = { at: Date.now(), data };
  if (!data.rows.length) {
    rows.replaceChildren(el("div.empty", { text: "Couldn't load anything to discover. Check the computer's internet connection." }));
    return;
  }
  rows.replaceChildren(...data.rows.map((r) => el("section.row", {},
    el("h2", { text: r.heading }),
    el("div.strip.posters", {}, r.cards.map(cardTile)))));
}

async function searchView() {
  await loadLibrary();
  startPing();
  const input = el("input", { type: "search", placeholder: "Shows and films", value: state.searchQ || "", "aria-label": "Search", enterkeyhint: "search" });
  const mine = el("div");
  const online = el("div");
  let timer = null, asked = 0;
  const fill = () => {
    const q = input.value.trim();
    state.searchQ = input.value;
    const low = q.toLowerCase();
    const have = q ? [...state.titles.values()].filter((t) => t.name.toLowerCase().includes(low)) : [];
    mine.replaceChildren(...(have.length ? [el("h2", { text: "On the computer" }),
      el("div.grid-posters", {}, have.map((t) => {
        const href = `/t/${encodeURIComponent(t.id)}`;
        return el("a", { href, onclick: link(href) }, posterThumb(t), el("div.card-title", { text: t.name }));
      }))] : []));
    clearTimeout(timer);
    if (q.length < 2) { online.replaceChildren(); return; }
    online.replaceChildren(skeleton("list"));
    timer = setTimeout(async () => {
      const mineAsk = ++asked;
      try {
        const r = await api(`/api/search?q=${encodeURIComponent(q)}`);
        if (mineAsk !== asked) return;
        state.searchResults = { q, results: r.results };
        online.replaceChildren(...(r.results.length
          ? [el("h2", { text: "Everywhere" }), el("div.grid-posters", {}, r.results.map(cardTile))]
          : [el("div.empty", { text: "Nothing found." })]));
      } catch (e) {
        if (mineAsk === asked) online.replaceChildren(el("div.empty", { text: e.message }));
      }
    }, 350);
  };
  input.addEventListener("input", fill);
  app.replaceChildren(topBar(), el("div.search", { html: icon("search") }, input), el("div.results", {}, mine, online), tabBar("search"));
  fill();
  if (!input.value) setTimeout(() => input.focus(), 50);
}

function epLabel(e) {
  if (e.season === null || e.season === undefined) return e.name;
  const code = e.season === 0 ? `Special ${e.number}` : `S${e.season} E${e.number}`;
  return e.name ? `${code} · ${e.name}` : code;
}

// A title's page with every episode, for profiles that may get new ones.
async function fullTitleView(id) {
  startPing();
  app.replaceChildren(skeleton("title"));
  let page;
  try {
    page = await api(`/api/title/${encodeURIComponent(id)}`);
  } catch (e) {
    if (e instanceof SignedOut) throw e;
    if (state.titles.has(id)) { await titleView(id); return; }
    throw e;
  }
  const eps = page.episodes;
  const watchable = (e) => e.item;
  const seasons = [...new Set(eps.map((e) => e.season).filter((s) => s !== null && s !== undefined))];
  // Where to start: the episode in progress, else after the last finished, else the first out.
  let current = null;
  let last = null;
  for (const e of eps) {
    const p = e.progress;
    if (p && p.last_watched_at && (!last || p.last_watched_at > last.progress.last_watched_at)) last = e;
  }
  if (last) {
    const done = last.progress.watched || (last.progress.duration_secs && last.progress.position_secs >= last.progress.duration_secs * 0.92);
    current = done ? eps.slice(eps.indexOf(last) + 1).find((e) => !e.upcoming && e.season !== 0) || last : last;
  }
  current = current || eps.find((e) => !e.upcoming && e.season !== 0) || eps[0];
  let season = current && current.season !== null && current.season !== undefined ? current.season : seasons[0];
  const timers = [];
  leave = () => timers.forEach(clearInterval);

  const list = el("div.episodes");
  const chips = el("div.chips");
  const mainBtn = el("button.btn.wide");

  function playOrGet(e, row) {
    if (e.item) { go(`/play/${e.item}`); return; }
    if (page.blocked) { toast("That isn't for this profile."); return; }
    if (e.upcoming) return;
    getEpisode(e, row);
  }

  async function getEpisode(e, row) {
    e.want = "finding";
    paint(row, e);
    if (e === current) paintMain();
    try {
      await api("/api/get", { json: { id: page.id, key: e.key } });
    } catch (err) {
      e.want = "failed";
      paint(row, e);
      if (e === current) paintMain();
      toast(err.message);
      return;
    }
    watch(e, row, true);
  }

  // Polls until the computer has the episode; plays it if asked to.
  function watch(e, row, thenPlay) {
    const t = setInterval(async () => {
      try {
        const r = await api(`/api/want?id=${encodeURIComponent(page.id)}&key=${encodeURIComponent(e.key)}`);
        if (r.state === "ready") {
          clearInterval(t);
          e.item = r.item;
          e.want = null;
          paint(row, e);
          if (e === current) paintMain();
          state.loaded = 0;
          if (thenPlay && location.pathname === `/t/${encodeURIComponent(page.id)}`) go(`/play/${r.item}`);
        } else if (r.state === "failed" || r.state === "none") {
          clearInterval(t);
          e.want = "failed";
          paint(row, e);
          if (e === current) paintMain();
        }
      } catch (_) { /* tries again */ }
    }, 2500);
    timers.push(t);
  }

  function status(e) {
    if (e.item) {
      const p = e.progress;
      if (p && p.duration_secs && p.position_secs >= 30 && !p.watched && p.position_secs < p.duration_secs * 0.92) return minutesLeft(p);
      return "";
    }
    if (e.want === "finding") return "Getting it on the computer…";
    if (e.want === "failed") return "No stream found. Tap to try again.";
    if (e.upcoming) return e.aired ? `Coming ${e.aired}` : "Not out yet";
    return "";
  }

  function paint(row, e) {
    if (!row) return;
    const p = e.progress;
    const f = p ? (p.watched ? 1 : p.duration_secs ? Math.min(1, p.position_secs / p.duration_secs) : 0) : 0;
    const side = e.item
      ? (p && p.watched ? el("span.done", { html: icon("check") }) : el("span.go", { html: icon("play", true) }))
      : e.want === "finding" ? el("span.go", {}, el("div.spinner.tiny"))
        : e.upcoming ? null : el("span.go.get", { html: icon("download") });
    row.classList.toggle("muted-row", !!e.upcoming && !e.item);
    row.replaceChildren(
      e.still ? el("div.still", {}, el("img", { src: e.still, alt: "", loading: "lazy" })) : el("span.num", { text: e.number !== null && e.number !== undefined ? String(e.number) : "•" }),
      el("span.body", {},
        el("div.t", { text: e.season === null || e.season === undefined ? e.name : (e.name || `Episode ${e.number}`) }),
        el("div.s", { text: [e.season !== null && e.season !== undefined ? (e.season === 0 ? "Special" : `E${e.number}`) : null, status(e)].filter(Boolean).join(" · ") }),
        f > 0 && f < 1 ? el("div.bar", {}, el("i", { style: `width:${f * 100}%` })) : null),
      side);
  }

  function paintMain() {
    if (!current) { mainBtn.classList.add("hidden"); return; }
    const p = current.progress;
    const resume = current.item && p && p.position_secs >= 30 && !p.watched;
    const code = current.season !== null && current.season !== undefined ? epLabel(current).split(" · ")[0] : "";
    let label;
    if (current.want === "finding") label = "Getting it ready…";
    else if (current.item) label = `${resume ? "Resume" : "Play"} ${code}`.trim();
    else if (current.upcoming) label = "Not out yet";
    else label = `Get & play ${code}`.trim();
    mainBtn.disabled = current.want === "finding" || (!current.item && current.upcoming);
    mainBtn.replaceChildren(el("span", { html: current.want === "finding" ? "" : icon("play", true) }), label);
  }
  mainBtn.addEventListener("click", () => {
    const row = list.querySelector(`[data-key="${CSS.escape(current.key)}"]`);
    playOrGet(current, row);
  });

  const rows = new Map();
  const fill = () => {
    chips.replaceChildren(...seasons.map((s) => el(`button.chip${s === season ? ".on" : ""}`,
      { onclick: () => { season = s; fill(); } }, s === 0 ? "Specials" : `Season ${s}`)));
    const shown = seasons.length > 1 ? eps.filter((e) => e.season === season || e.season === null || e.season === undefined) : eps;
    list.replaceChildren(...shown.map((e) => {
      const row = el("button.episode", { "data-key": e.key, onclick: () => playOrGet(e, row) });
      rows.set(e.key, row);
      paint(row, e);
      return row;
    }));
  };
  fill();
  paintMain();
  for (const e of eps) if (e.want === "finding") watch(e, rows.get(e.key), false);

  const img = page.backdrop || page.poster;
  const facts = [page.year, page.certification, page.rating ? `★ ${page.rating.toFixed(1)}` : null,
    page.kind === "movie" ? "Film" : `${seasons.filter((s) => s > 0).length || 1} season${seasons.filter((s) => s > 0).length === 1 ? "" : "s"}`].filter(Boolean);
  app.replaceChildren(
    el("div.hero", {},
      el("div.bg", { style: img ? `background-image:url("${img.replace(/"/g, "%22")}")` : "" }),
      el("button.icon-btn.back", { onclick: () => (depth > 0 ? history.back() : go("/", true)), html: icon("back"), "aria-label": "Back" }),
      el("div.info", {}, posterThumb({ name: page.name, poster: page.poster }),
        el("div", {}, el("h1", { text: page.name }), el("div.muted", { text: facts.join(" · ") }),
          page.genres.length ? el("div.muted.small", { text: page.genres.slice(0, 3).join(", ") }) : null))),
    page.overview ? el("p.overview", { text: page.overview, onclick: (e) => e.currentTarget.classList.toggle("open") }) : null,
    page.blocked ? el("p.banner", { text: "This isn't rated for Kids profiles." }) : null,
    el("div.actions", {}, mainBtn),
    page.kind !== "movie" && seasons.length > 1 ? chips : null,
    page.kind !== "movie" ? list : null);
}

// ---------- watch together ----------

async function partiesRow() {
  let data;
  try { data = await api("/api/parties"); } catch (_) { return null; }
  const open = data.parties.filter((p) => !p.mine);
  if (!open.length) return null;
  return el("section.row", {}, el("h2", { text: "Watch together" }),
    el("div.parties", {}, open.map((p) => el("button.party-card", { onclick: () => go(`/play/${p.key}?party=${p.id}`) },
      el("div.faces", {}, p.members.slice(0, 4).map((m, i) => avatar(m.name, i, true))),
      el("div.body", {},
        el("b", { text: p.label }),
        el("div.muted.small", { text: `${p.host} and ${p.members.length - 1 || "no one else"} · ${p.paused ? "paused" : "playing"} at ${clock(p.expected_secs)}`.replace(" and no one else", "") })),
      el("span.btn.small", { text: "Join" })))));
}

// ---------- player ----------

function caps() {
  const probe = document.createElement("video");
  const mse = window.ManagedMediaSource || window.MediaSource;
  const can = (type) => {
    try {
      if (mse && mse.isTypeSupported && mse.isTypeSupported(type)) return true;
    } catch (_) { /* old browser */ }
    return probe.canPlayType(type) !== "";
  };
  // Some phones say they play HEVC and then show nothing: once that
  // happened here, ask the computer to convert instead.
  const noHevc = localStorage.getItem("noHevc") === "1";
  return {
    hevc: !noHevc && can('video/mp4; codecs="hvc1.1.6.L120.90"'),
    hevc10: !noHevc && can('video/mp4; codecs="hvc1.2.4.L120.90"'),
    saver: localStorage.getItem("saver") === "1",
  };
}

function useNative(video) {
  return isApple && video.canPlayType("application/vnd.apple.mpegurl") !== "";
}

let hlsLoading = null;
function loadHls() {
  if (window.Hls) return Promise.resolve();
  if (!hlsLoading) {
    hlsLoading = new Promise((resolve, reject) => {
      const s = el("script", { src: HLS_JS });
      s.onload = resolve;
      s.onerror = () => { hlsLoading = null; reject(new Error("The player needs the internet once to load. Check this phone's connection.")); };
      document.head.append(s);
    });
  }
  return hlsLoading;
}

function parseVtt(text) {
  const cues = [];
  const toSecs = (t) => {
    const parts = t.trim().split(":").map(parseFloat);
    return parts.length === 3 ? parts[0] * 3600 + parts[1] * 60 + parts[2] : parts[0] * 60 + parts[1];
  };
  for (const block of text.replace(/\r/g, "").split(/\n\n+/)) {
    const lines = block.split("\n");
    const at = lines.findIndex((l) => l.includes("-->"));
    if (at < 0) continue;
    const [from, rest] = lines[at].split("-->");
    const to = rest.trim().split(/\s+/)[0];
    const words = lines.slice(at + 1).join("\n").replace(/<[^>]+>/g, "").trim();
    if (words) cues.push({ start: toSecs(from), end: toSecs(to), text: words });
  }
  return cues;
}

async function playerView(key) {
  await loadLibrary();
  const item = state.items.find((i) => i.key === key);
  if (!item) {
    app.replaceChildren(el("div.center", {}, el("p", { text: "That video isn't here any more." }),
      el("button.btn", { onclick: () => go("/") }, "Back to the library")));
    return;
  }
  stopPing();
  const params = new URLSearchParams(location.search);
  const p = progressOf(item);
  let startAt = params.has("at") ? parseFloat(params.get("at")) || 0 : (started(item) ? Math.max(0, p.position_secs - 5) : 0);

  const P = { offset: 0, duration: p.duration_secs || 0, job: null, hls: null, audio: [], audioIndex: null,
    subs: [], sub: localStorage.getItem("sub") || "", track: null, cueKeys: new Set(), subTimer: null,
    reportTimer: null, hideTimer: null, restarting: false, nextTimer: null, dead: false, lastReport: 0, wantPlay: true,
    party: null, partyInfo: null, partyTimer: null, remotePaused: null, lastRestart: 0,
    selfPaused: false, rtt: 0, nudging: false, ledToast: false };
  if (params.has("party")) {
    try {
      const joined = await api(`/api/party/${encodeURIComponent(params.get("party"))}/join`, { method: "POST" });
      P.party = joined.id;
      P.partyInfo = joined;
      P.remotePaused = joined.paused;
      startAt = joined.expected_secs;
      if (joined.paused) toast("You're in the watch party. It starts when someone presses play.");
    } catch (e) {
      if (e instanceof SignedOut) throw e;
      toast(e.message);
    }
  }

  const video = el("video", { playsinline: true, "webkit-playsinline": true, preload: "auto", "x-webkit-airplay": "allow" });
  const statusMsg = el("div.msg", { text: "Getting the video ready…" });
  const spinner = el("div.spinner");
  const retry = el("button.btn.hidden", { onclick: () => begin(absolute()) }, "Try again");
  const status = el("div.status", {}, spinner, statusMsg, retry);
  const playBtn = el("button.big", { html: icon("play"), "aria-label": "Play" });
  const done = el("div.done"), ready = el("div.ready"), knob = el("div.knob");
  const seek = el("div.seek", {}, el("div.track"), ready, done, knob);
  const timeNow = el("span", { text: clock(startAt) }), timeEnd = el("span", { text: P.duration ? clock(P.duration) : "--:--" });
  const flashL = el("div.flash.left", { text: "−10" }), flashR = el("div.flash.right", { text: "+10" });
  const menuHost = el("div");
  const ccBtn = el("button.icon-btn", { html: icon("cc"), "aria-label": "Subtitles" });
  const soundBtn = el("button.icon-btn", { html: icon("sound"), "aria-label": "Sound" });
  const gearBtn = el("button.icon-btn", { html: icon("gear"), "aria-label": "Quality" });
  const partyBtn = el("button.icon-btn.party-btn", { html: icon("people"), "aria-label": "Watch together" });
  const pipBtn = el("button.icon-btn", { html: icon("pip"), "aria-label": "Picture in picture" });
  const fullBtn = el("button.icon-btn", { html: icon("full"), "aria-label": "Full screen" });
  const nextUpHost = el("div");
  const backBtn = el("button.icon-btn", { html: icon("back"), "aria-label": "Back" });
  const layer = el("div.layer", {},
    el("div.bar-top", {}, backBtn,
      el("div.label", {}, el("b", { text: item.title }), item.episode ? el("span", { text: item.episode }) : null),
      partyBtn, ccBtn, soundBtn, gearBtn),
    el("div.middle", {},
      el("button.skip", { html: icon("rewind") + "<span>10</span>", onclick: (e) => { e.stopPropagation(); jump(-10); } }),
      playBtn,
      el("button.skip", { html: icon("forward") + "<span>10</span>", onclick: (e) => { e.stopPropagation(); jump(10); } })),
    el("div.bar-bottom", {}, seek, el("div.times", {}, timeNow, el("div.tools", {}, pipBtn, fullBtn), timeEnd)));
  const root = el("div.player", {}, video, status, flashL, flashR, layer, menuHost, nextUpHost);
  app.replaceChildren(root);
  const pipOk = (document.pictureInPictureEnabled && !video.disablePictureInPicture) || typeof video.webkitSetPresentationMode === "function";
  pipBtn.classList.toggle("hidden", !pipOk);
  ccBtn.classList.add("hidden");
  soundBtn.classList.add("hidden");

  const absolute = () => P.offset + (video.currentTime || 0);
  const readyEnd = () => {
    const r = video.seekable.length ? video.seekable.end(video.seekable.length - 1) : 0;
    const b = video.buffered.length ? video.buffered.end(video.buffered.length - 1) : 0;
    return Math.max(r, b);
  };

  function showStatus(text, failed) {
    status.classList.remove("hidden");
    statusMsg.textContent = text;
    spinner.classList.toggle("hidden", !!failed);
    retry.classList.toggle("hidden", !failed);
  }
  function hideStatus() { status.classList.add("hidden"); }

  function draw() {
    const at = absolute();
    const total = P.duration || 0;
    timeNow.textContent = clock(at);
    timeEnd.textContent = total ? "-" + clock(total - at) : "--:--";
    const pct = total ? Math.min(100, (at / total) * 100) : 0;
    if (!seek.classList.contains("dragging")) {
      done.style.width = pct + "%";
      knob.style.left = pct + "%";
    }
    ready.style.width = total ? Math.min(100, ((P.offset + readyEnd()) / total) * 100) + "%" : "0%";
    playBtn.innerHTML = video.paused ? icon("play") : icon("pause");
    if ("mediaSession" in navigator && total && navigator.mediaSession.setPositionState) {
      try { navigator.mediaSession.setPositionState({ duration: total, position: Math.min(at, total), playbackRate: 1 }); } catch (_) { /* not ready */ }
    }
  }

  function poke() {
    root.classList.remove("idle");
    clearTimeout(P.hideTimer);
    P.hideTimer = setTimeout(() => { if (!video.paused && !menuHost.firstChild) root.classList.add("idle"); }, 3200);
  }

  function report(force) {
    if (!P.job || P.restarting) return;
    const now = Date.now();
    if (!force && now - P.lastReport < 4500) return;
    P.lastReport = now;
    const body = JSON.stringify({ position_secs: absolute(), duration_secs: P.duration, paused: video.paused });
    if (force === "beacon" && navigator.sendBeacon) {
      navigator.sendBeacon(`/api/played/${key}`, new Blob([body], { type: "application/json" }));
      return;
    }
    fetch(`/api/played/${key}`, { method: "POST", credentials: "same-origin", headers: { "content-type": "application/json" }, body })
      .then((r) => { if (r.status === 401) go("/", true); })
      .catch(() => { /* next report retries */ });
  }

  async function attach(src) {
    if (P.hls) { P.hls.destroy(); P.hls = null; }
    if (useNative(video)) {
      video.src = src;
      return;
    }
    await loadHls();
    if (!window.Hls.isSupported()) {
      video.src = src;
      return;
    }
    const hls = new window.Hls({ startPosition: 0, maxBufferLength: 40, backBufferLength: 60,
      manifestLoadingTimeOut: 95000, manifestLoadingMaxRetry: 2, fragLoadingTimeOut: 40000, levelLoadingTimeOut: 40000 });
    P.hls = hls;
    hls.on(window.Hls.Events.FRAG_BUFFERED, () => { P.gotData = true; });
    hls.on(window.Hls.Events.ERROR, (_, data) => {
      if (!data.fatal || P.dead) return;
      if (data.type === window.Hls.ErrorTypes.MEDIA_ERROR) {
        if (P.mediaErrors++ >= 1 && P.sentHevc && !P.converting) { convertInstead(); return; }
        hls.recoverMediaError();
      } else {
        const text = data.response && data.response.code === 500 ? "The computer couldn't convert this video." : "Lost the connection to the computer.";
        showStatus(text, true);
      }
    });
    hls.loadSource(src);
    hls.attachMedia(video);
  }

  // The picture didn't start though the video arrived: this phone can't
  // play HEVC after all. Convert from here on, on this phone for good.
  function convertInstead() {
    localStorage.setItem("noHevc", "1");
    toast("Converting this video so your phone can play it.");
    begin(absolute(), !P.wantPlay);
  }

  // Watches a start: says what's taking long, and falls back to
  // converting when the picture never comes.
  function watchStart(at) {
    clearInterval(P.startWatch);
    const since = Date.now();
    P.startWatch = setInterval(() => {
      if (P.dead || video.readyState >= 2) { clearInterval(P.startWatch); return; }
      const secs = (Date.now() - since) / 1000;
      const arrived = P.gotData || video.buffered.length > 0;
      if (arrived && secs > 20 && P.sentHevc && !P.converting) {
        clearInterval(P.startWatch);
        convertInstead();
      } else if (secs > 15 && !arrived) {
        statusMsg.textContent = P.converting
          ? "Still converting. The computer may also be downloading the start of this video; it plays as soon as enough has arrived."
          : "Still getting it: the computer is downloading the start of this video. It plays as soon as enough has arrived.";
      }
    }, 2000);
  }

  async function begin(at, keepPaused) {
    P.restarting = true;
    P.wantPlay = !keepPaused;
    showStatus("Getting the video ready…");
    clearNextUp();
    let started;
    try {
      const c = caps();
      P.sentHevc = c.hevc || c.hevc10;
      P.gotData = false;
      P.mediaErrors = 0;
      started = await api(`/api/start/${key}`, { json: { at, hevc: c.hevc, hevc10: c.hevc10, saver: c.saver, audio: P.audioIndex } });
    } catch (e) {
      if (e instanceof SignedOut) { go("/", true); return; }
      showStatus(e.message, true);
      P.restarting = false;
      return;
    }
    if (P.dead) return;
    P.job = started.job;
    P.offset = started.offset_secs;
    P.duration = started.duration_secs || P.duration;
    P.audio = started.audio || [];
    P.audioIndex = started.audio_index;
    P.subs = started.subtitles || [];
    ccBtn.classList.toggle("hidden", !P.subs.length);
    soundBtn.classList.toggle("hidden", P.audio.length < 2);
    P.converting = !!started.converting;
    if (started.converting) statusMsg.textContent = "Converting this video for your phone. It starts in a few seconds…";
    watchStart(at);
    resetSubtitles();
    try {
      await attach(`/hls/${P.job}/index.m3u8`);
    } catch (e) {
      showStatus(e.message, true);
    }
    P.restarting = false;
    setMediaSession();
  }

  function jump(delta) {
    const target = Math.max(0, Math.min(absolute() + delta, (P.duration || Infinity) - 1));
    seekTo(target);
    const f = delta < 0 ? flashL : flashR;
    f.classList.add("show");
    setTimeout(() => f.classList.remove("show"), 350);
  }

  // `fromGroup`: the watch party moved; don't tell it back.
  function seekTo(target, fromGroup) {
    const rel = target - P.offset;
    if (rel >= 0 && rel <= readyEnd() - 0.5) {
      video.currentTime = rel;
    } else {
      // Not converted yet: start converting from there.
      P.lastRestart = Date.now();
      begin(target, video.paused && !P.wantPlay);
    }
    report(true);
    if (!fromGroup) partySend();
  }

  // ----- watch together -----
  function paintParty() {
    const n = P.partyInfo ? P.partyInfo.members.length : 0;
    partyBtn.classList.toggle("on", !!P.party);
    partyBtn.innerHTML = icon("people") + (P.party && n ? `<span class="count">${n}</span>` : "");
  }

  // Whether this device's pause, play and seek go to the whole party.
  function canSteer() {
    const info = P.partyInfo;
    return !!info && (info.together || info.host_me);
  }

  function partySend() {
    if (!P.party || P.restarting) return;
    if (!canSteer()) {
      if (!P.ledToast) { P.ledToast = true; toast(`${P.partyInfo.host} leads this party: your pause is just yours.`); }
      return;
    }
    const paused = video.paused && !P.restarting;
    P.remotePaused = paused;
    api(`/api/party/${P.party}`, { json: { position_secs: absolute(), paused } })
      .then((st) => { P.partyInfo = st; paintParty(); })
      .catch(() => {});
  }

  // How far apart devices may drift before catching up (seconds). People
  // in one room hear an echo past about a quarter second, so "together"
  // holds within that; a host-led party is looser. Small gaps close by
  // playing a little faster or slower (pitch kept), which never stalls;
  // only big ones seek, since a seek rebuffers.
  const SYNC = { tight: 0.25, loose: 1, settle: 0.08, nudgeUpTo: 4, maxRate: 0.08 };

  function setRate(rate) {
    if (Math.abs(video.playbackRate - rate) > 0.001) video.playbackRate = rate;
  }

  function applyParty(st) {
    P.partyInfo = st;
    paintParty();
    if (P.restarting || P.dead) return;
    P.remotePaused = st.paused;
    if (!st.together && !st.host_me && P.selfPaused) { setRate(1); return; }
    // The answer took time to come back: the group has moved on by half of it.
    const want = st.paused ? st.expected_secs : st.expected_secs + P.rtt / 2000;
    const drift = absolute() - want;
    const gap = Math.abs(drift);
    // Restarts (a seek past what's converted) follow the group's play state,
    // or a paused group would start playing again when the video comes back.
    P.wantPlay = !st.paused;
    if (st.paused && !video.paused) video.pause();
    const converted = want - P.offset >= 0 && want - P.offset <= readyEnd() - 0.5;
    const canSeek = converted || Date.now() - P.lastRestart > 15000;
    if (st.paused) {
      setRate(1);
      P.nudging = false;
      if (gap > SYNC.tight && canSeek) seekTo(want, true);
      return;
    }
    const limit = st.together ? SYNC.tight : SYNC.loose;
    if (gap > SYNC.nudgeUpTo || (!converted && gap > 10)) {
      setRate(1);
      P.nudging = false;
      if (canSeek) seekTo(want, true);
    } else if (gap > limit || (P.nudging && gap > SYNC.settle)) {
      // Ahead: a touch slower; behind: a touch faster.
      P.nudging = true;
      const step = Math.min(SYNC.maxRate, 0.02 + gap * 0.03);
      setRate(drift > 0 ? 1 - step : 1 + step);
    } else {
      P.nudging = false;
      setRate(1);
    }
    if (video.paused) video.play().catch(() => { showStatus("Tap play to join in.", false); spinner.classList.add("hidden"); });
  }

  async function partyTick() {
    if (!P.party || P.dead) return;
    const sent = performance.now();
    try {
      const st = await api(`/api/party/${P.party}`);
      const rtt = performance.now() - sent;
      P.rtt = P.rtt ? P.rtt * 0.7 + rtt * 0.3 : rtt;
      applyParty(st);
    } catch (e) {
      if (e instanceof SignedOut) return;
      endParty("The watch party ended.");
    }
  }

  function endParty(message) {
    clearInterval(P.partyTimer);
    if (P.party) navigator.sendBeacon(`/api/party/${P.party}/leave`);
    P.party = null;
    P.partyInfo = null;
    P.selfPaused = false;
    setRate(1);
    paintParty();
    if (message) toast(message);
  }

  function startPartyLoop() {
    clearInterval(P.partyTimer);
    // Held tight: check every second; host-led: every two.
    const every = P.partyInfo && P.partyInfo.together === false ? 2000 : 1000;
    P.partyTimer = setInterval(partyTick, every);
    P.partyEvery = every;
    paintParty();
  }

  async function startParty() {
    try {
      const together = localStorage.getItem("partyTogether") !== "0";
      const st = await api("/api/party", { json: { key, position_secs: absolute(), paused: video.paused, together } });
      P.party = st.id;
      P.partyInfo = st;
      P.remotePaused = st.paused;
      startPartyLoop();
      partySheet();
    } catch (e) { toast(e.message); }
  }

  const LAN_NOTE = "Watch parties work only on this Wi-Fi for now: everyone must be on the same network as the computer.";

  function togetherRow(on, enabled, onChange) {
    const input = el("input", { type: "checkbox" });
    input.checked = on;
    input.disabled = !enabled;
    input.addEventListener("change", () => onChange(input.checked));
    return el("label.toggle-row" + (enabled ? "" : ".off"), {},
      el("div", {}, el("b", { text: "Everyone pauses together" }),
        el("div.muted.small", { text: on
          ? "Anyone's pause, play or skip is for everyone, held within a quarter second."
          : "The host leads; others can pause just for themselves and catch up after." })),
      el("span.switch", {}, input, el("span.slider")));
  }

  function partySheet() {
    document.querySelectorAll(".sheet-back").forEach((n) => n.remove());
    const back = el("div.sheet-back", { onclick: (e) => { if (e.target === back) back.remove(); } });
    const sheet = el("div.sheet");
    const lan = el("div.lan-note", {}, el("span", { html: icon("wifi") }), el("span", { text: LAN_NOTE }));
    if (!P.party) {
      let together = localStorage.getItem("partyTogether") !== "0";
      const row = () => togetherRow(together, true, (on) => {
        together = on;
        localStorage.setItem("partyTogether", on ? "1" : "0");
        holder.replaceChildren(row());
      });
      const holder = el("div", {}, row());
      sheet.append(el("div.grabber"), el("h2", { text: "Watch together" }),
        el("p.muted", { text: "Start a watch party, and others can join from their home page." }),
        holder, lan,
        el("button.btn.wide", { onclick: () => { back.remove(); startParty(); } }, el("span", { html: icon("people") }), "Start a watch party"));
    } else {
      const info = P.partyInfo || { members: [] };
      const host = info.host_me;
      const holder = el("div");
      const paint = () => holder.replaceChildren(togetherRow(info.together !== false, host, async (on) => {
        try {
          const st = await api(`/api/party/${P.party}`, { json: { together: on } });
          Object.assign(info, st);
          P.partyInfo = st;
          localStorage.setItem("partyTogether", on ? "1" : "0");
          if (P.partyEvery !== (on ? 1000 : 2000)) startPartyLoop();
        } catch (e) { toast(e.message); }
        paint();
      }));
      paint();
      sheet.append(el("div.grabber"), el("h2", {}, "Watch party ", el("span.code", { text: info.id || P.party })),
        el("p.muted", { text: host ? "You're the host. Others join from the Watch together row on their home page."
          : `${info.host} is the host.` }),
        el("div.members", {}, info.members.map((m, i) => el("div.member", {}, avatar(m.name, i, true),
          el("div", {}, el("b", { text: m.name + (m.name === info.host ? " · host" : "") }), el("div.muted.small", { text: m.device })))) ),
        holder, lan,
        el("button.btn.secondary.wide", { onclick: () => { back.remove(); endParty(); } }, "Leave the party"));
    }
    back.append(sheet);
    document.body.append(back);
  }
  partyBtn.addEventListener("click", (e) => { e.stopPropagation(); partySheet(); });
  if (P.party) startPartyLoop(); else paintParty();

  // ----- subtitles -----
  function resetSubtitles() {
    clearInterval(P.subTimer);
    P.cueKeys = new Set();
    if (!P.track) {
      P.track = video.addTextTrack("subtitles", "Subtitles", "und");
    }
    if (P.track.cues) for (const cue of [...P.track.cues]) P.track.removeCue(cue);
    const chosen = P.subs.find((s) => String(s.index) === P.sub);
    P.track.mode = chosen ? "showing" : "disabled";
    if (chosen) {
      const pull = () => fetchSubs(chosen.index);
      pull();
      P.subTimer = setInterval(pull, 6000);
    }
  }

  async function fetchSubs(index) {
    const job = P.job;
    try {
      const res = await fetch(`/hls/${job}/sub${index}.vtt`, { credentials: "same-origin" });
      if (!res.ok || job !== P.job) return;
      const Cue = window.VTTCue || window.TextTrackCue;
      for (const cue of parseVtt(await res.text())) {
        const k = cue.start.toFixed(2) + cue.text;
        if (P.cueKeys.has(k)) continue;
        P.cueKeys.add(k);
        try { P.track.addCue(new Cue(cue.start, cue.end, cue.text)); } catch (_) { /* bad cue */ }
      }
    } catch (_) { /* tries again soon */ }
  }

  // ----- menus -----
  function openMenu(sections) {
    if (menuHost.firstChild) { menuHost.replaceChildren(); return; }
    const menu = el("div.menu");
    for (const s of sections) {
      menu.append(el("h3", { text: s.title }));
      for (const o of s.options) {
        menu.append(el("button", { onclick: () => { menuHost.replaceChildren(); o.pick(); } },
          el("span.tick", { html: o.on ? icon("check") : "" }), el("span", { text: o.label })));
      }
    }
    menuHost.replaceChildren(menu);
    poke();
  }

  ccBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    openMenu([{ title: "Subtitles", options: [
      { label: "Off", on: !P.subs.some((s) => String(s.index) === P.sub), pick: () => { P.sub = ""; localStorage.setItem("sub", ""); resetSubtitles(); } },
      ...P.subs.map((s) => ({ label: s.label, on: String(s.index) === P.sub,
        pick: () => { P.sub = String(s.index); localStorage.setItem("sub", P.sub); resetSubtitles(); } })),
    ] }]);
  });
  soundBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    openMenu([{ title: "Sound", options: P.audio.map((a) => ({ label: a.label, on: a.index === P.audioIndex,
      pick: () => { if (a.index !== P.audioIndex) { P.audioIndex = a.index; begin(absolute(), video.paused); } } })) }]);
  });
  gearBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    const saver = localStorage.getItem("saver") === "1";
    const set = (on) => () => { if (on !== saver) { localStorage.setItem("saver", on ? "1" : "0"); begin(absolute(), video.paused); } };
    openMenu([{ title: "Quality", options: [
      { label: "Best", on: !saver, pick: set(false) },
      { label: "Data saver (720p)", on: saver, pick: set(true) },
    ] }]);
  });

  // ----- next episode -----
  function clearNextUp() { clearInterval(P.nextTimer); nextUpHost.replaceChildren(); }
  function offerNext() {
    if (P.party) return;
    const next = nextAfter(item);
    if (!next || nextUpHost.firstChild) return;
    let left = 10;
    const count = el("span", { text: `in ${left} s` });
    nextUpHost.replaceChildren(el("div.next-up", {},
      el("div", {}, el("div.muted", {}, "Next episode ", count), el("b", { text: next.episode || next.title })),
      el("div.row-btns", {},
        el("button.btn.secondary", { onclick: (e) => { e.stopPropagation(); clearNextUp(); } }, "Cancel"),
        el("button.btn", { onclick: (e) => { e.stopPropagation(); go(`/play/${next.key}`, true); } }, "Play now"))));
    P.nextTimer = setInterval(() => {
      left -= 1;
      count.textContent = `in ${left} s`;
      if (left <= 0) { clearNextUp(); go(`/play/${next.key}`, true); }
    }, 1000);
  }

  // ----- media session -----
  function setMediaSession() {
    if (!("mediaSession" in navigator)) return;
    const art = item.poster ? [{ src: item.poster, sizes: "500x750" }] : [];
    navigator.mediaSession.metadata = new window.MediaMetadata({ title: item.episode || item.title, artist: item.title, album: state.me ? state.me.server : "Sajilo", artwork: art });
    const on = (action, fn) => { try { navigator.mediaSession.setActionHandler(action, fn); } catch (_) { /* unsupported */ } };
    on("play", () => video.play());
    on("pause", () => video.pause());
    on("seekbackward", () => jump(-10));
    on("seekforward", () => jump(10));
    on("seekto", (d) => seekTo(d.seekTime));
    const next = nextAfter(item);
    on("nexttrack", next ? () => go(`/play/${next.key}`, true) : null);
  }

  // ----- events -----
  video.addEventListener("loadedmetadata", () => {
    if (video.currentTime > 1) video.currentTime = 0;
    if (P.wantPlay) {
      video.play().catch(() => { hideStatus(); draw(); });
    } else {
      hideStatus();
    }
  });
  video.addEventListener("playing", () => { hideStatus(); poke(); draw(); });
  video.addEventListener("waiting", () => { if (!P.restarting) showStatus("Loading…"); });
  video.addEventListener("pause", () => {
    draw(); report(true); root.classList.remove("idle");
    if (P.party && !P.restarting && P.remotePaused !== true) {
      if (canSteer()) partySend(); else { P.selfPaused = true; setRate(1); partySend(); }
    }
  });
  video.addEventListener("play", () => {
    P.wantPlay = true; draw();
    if (P.party && !P.restarting) {
      if (canSteer()) { if (P.remotePaused !== false) partySend(); }
      else if (P.selfPaused) { P.selfPaused = false; partyTick(); }
    }
  });
  video.addEventListener("timeupdate", () => {
    draw();
    report(false);
    if (P.duration && P.duration - absolute() < 25 && absolute() > 60) offerNext();
  });
  video.addEventListener("ended", () => { report(true); offerNext(); });
  video.addEventListener("error", () => {
    if (P.dead || P.restarting) return;
    if (P.sentHevc && !P.converting) { convertInstead(); return; }
    showStatus("This phone couldn't play the video. Try Data saver in the quality menu.", true);
  });

  playBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    if (video.paused) video.play().catch(() => {}); else video.pause();
  });
  backBtn.addEventListener("click", (e) => { e.stopPropagation(); close(); });

  // Tap shows or hides the controls; a double tap on either side skips 10 s.
  let lastTap = 0, tapTimer = null;
  root.addEventListener("click", (e) => {
    if (e.target.closest(".menu, .next-up, button, .seek")) return;
    if (menuHost.firstChild) { menuHost.replaceChildren(); return; }
    const now = Date.now();
    const third = root.clientWidth / 3;
    if (now - lastTap < 300) {
      clearTimeout(tapTimer);
      if (e.clientX < third) jump(-10);
      else if (e.clientX > third * 2) jump(10);
      lastTap = 0;
      return;
    }
    lastTap = now;
    tapTimer = setTimeout(() => {
      if (root.classList.contains("idle")) poke(); else if (!video.paused) root.classList.add("idle");
    }, 280);
  });
  root.addEventListener("mousemove", poke);

  // Dragging the seek bar.
  const seekAt = (e) => {
    const r = seek.getBoundingClientRect();
    const x = (e.touches ? e.touches[0].clientX : e.clientX) - r.left;
    return Math.max(0, Math.min(1, x / r.width));
  };
  let dragFrac = null;
  const dragMove = (e) => {
    if (dragFrac === null) return;
    dragFrac = seekAt(e);
    done.style.width = knob.style.left = dragFrac * 100 + "%";
    timeNow.textContent = clock(dragFrac * P.duration);
    poke();
  };
  const dragEnd = () => {
    if (dragFrac === null) return;
    seek.classList.remove("dragging");
    const target = dragFrac * P.duration;
    dragFrac = null;
    if (P.duration) seekTo(target);
  };
  seek.addEventListener("pointerdown", (e) => {
    e.stopPropagation();
    dragFrac = seekAt(e);
    seek.classList.add("dragging");
    seek.setPointerCapture(e.pointerId);
    dragMove(e);
  });
  seek.addEventListener("pointermove", dragMove);
  seek.addEventListener("pointerup", dragEnd);
  seek.addEventListener("pointercancel", dragEnd);

  pipBtn.addEventListener("click", async (e) => {
    e.stopPropagation();
    try {
      if (typeof video.webkitSetPresentationMode === "function" && !document.pictureInPictureEnabled) {
        video.webkitSetPresentationMode(video.webkitPresentationMode === "picture-in-picture" ? "inline" : "picture-in-picture");
      } else if (document.pictureInPictureElement) {
        await document.exitPictureInPicture();
      } else {
        await video.requestPictureInPicture();
      }
    } catch (_) { toast("Picture in picture isn't available here."); }
  });
  fullBtn.addEventListener("click", async (e) => {
    e.stopPropagation();
    if (document.fullscreenElement) { document.exitFullscreen(); return; }
    if (root.requestFullscreen) {
      try {
        await root.requestFullscreen({ navigationUI: "hide" });
        if (screen.orientation && screen.orientation.lock) screen.orientation.lock("landscape").catch(() => {});
      } catch (_) { if (video.webkitEnterFullscreen) video.webkitEnterFullscreen(); }
    } else if (video.webkitEnterFullscreen) {
      video.webkitEnterFullscreen();
    }
  });

  const onKey = (e) => {
    if (e.key === " " || e.key === "k") { e.preventDefault(); playBtn.click(); }
    else if (e.key === "ArrowLeft") jump(-10);
    else if (e.key === "ArrowRight") jump(10);
    else if (e.key === "f") fullBtn.click();
    else if (e.key === "Escape" && !document.fullscreenElement) close();
  };
  document.addEventListener("keydown", onKey);
  const onHide = () => { if (document.visibilityState === "hidden") report("beacon"); };
  document.addEventListener("visibilitychange", onHide);
  P.reportTimer = setInterval(() => { if (video.paused) report(true); }, 15000);

  function close() {
    if (depth > 0) history.back();
    else go(`/t/${encodeURIComponent(item.title_id)}`, true);
  }

  leave = () => {
    report("beacon");
    P.dead = true;
    clearInterval(P.subTimer);
    clearInterval(P.reportTimer);
    clearTimeout(P.hideTimer);
    clearNextUp();
    endParty();
    document.removeEventListener("keydown", onKey);
    document.removeEventListener("visibilitychange", onHide);
    if (P.hls) P.hls.destroy();
    video.removeAttribute("src");
    video.load();
    if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
    state.loaded = 0;
  };

  // Joining a paused party: wait paused with everyone, don't start it.
  begin(startAt, !!P.party && P.remotePaused === true);
}

// ---------- keeping in touch ----------

function startPing() {
  if (pingTimer) return;
  const ping = () => fetch("/api/ping", { method: "POST", credentials: "same-origin" })
    .then((r) => { if (r.status === 401) { stopPing(); route(); } })
    .catch(() => {});
  ping();
  pingTimer = setInterval(ping, 15000);
}

function stopPing() {
  clearInterval(pingTimer);
  pingTimer = null;
}

// ---------- routing ----------

async function route() {
  if (leave) { const l = leave; leave = null; l(); }
  document.querySelectorAll(".sheet-back").forEach((n) => n.remove());
  const path = location.pathname;
  try {
    if (!state.me) state.me = await api("/api/me");
    let m;
    if ((m = path.match(/^\/play\/([0-9a-f]{16})$/))) await playerView(m[1]);
    else if ((m = path.match(/^\/t\/(.+)$/))) {
      const id = decodeURIComponent(m[1]);
      if (state.me.browse) await fullTitleView(id); else await titleView(id);
    } else if (path === "/discover" && state.me.browse) await discoverView();
    else if (path === "/search" && state.me.browse) await searchView();
    else await homeView();
    if (!path.startsWith("/play/")) window.scrollTo(0, 0);
  } catch (e) {
    if (e instanceof SignedOut) {
      state.me = null;
      await signInView();
      return;
    }
    app.replaceChildren(el("div.center", {}, el("p", { text: e.message || "Couldn't reach the computer." }),
      el("button.btn", { onclick: () => route() }, "Try again")));
  }
}

window.addEventListener("popstate", () => { depth = Math.max(0, depth - 1); route(); });
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "visible" && !location.pathname.startsWith("/play/") && state.me) {
    loadLibrary(true).then(() => { if (!location.pathname.startsWith("/play/")) route(); }).catch(() => {});
  }
});
route();
