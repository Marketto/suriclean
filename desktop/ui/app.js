/* SuriClean desktop UI (Windows / Linux). Talks to the Rust backend through Tauri. */
(function () {
  const T = window.__TAURI__;
  const invoke = (cmd, args, opts) => T.core.invoke(cmd, args, opts);
  const $ = sel => document.querySelector(sel);
  const esc = s => String(s ?? "").replace(/[&<>"']/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

  // ───────── categories ─────────
  const C = {
    pink: "#FF80A8", coral: "#FF786E", orange: "#FFA85C", lemon: "#FFD14D", mint: "#61D6AD", sky: "#6CB2FF", lilac: "#A88FFA",
  };
  const CATS = [
    { id: "diskMap", icon: "🗺️", color: C.lemon, risk: "careful", act: "digging", view: true },
    { id: "caches", icon: "🌬️", color: C.sky, risk: "safe", act: "sniffing" },
    { id: "logsTemp", icon: "🧾", color: C.lilac, risk: "safe", act: "reading" },
    { id: "systemAreas", icon: "⚙️", color: C.sky, risk: "review", act: "sweeping" },
    { id: "aiTools", icon: "🤖", color: C.pink, risk: "review", act: "hacking" },
    { id: "devCaches", icon: "🔨", color: C.orange, risk: "safe", act: "hacking" },
    { id: "buildDeps", icon: "📦", color: C.mint, risk: "safe", act: "digging" },
    { id: "gitRepos", icon: "🌿", color: C.coral, risk: "review", act: "reading" },
    { id: "duplicates", icon: "👯", color: C.lilac, risk: "review", act: "detective" },
    { id: "bigFiles", icon: "🦖", color: C.pink, risk: "careful", act: "digging" },
    { id: "squeeze", icon: "🗜️", color: C.lilac, risk: "safe", act: "lookout", squeeze: true },
    { id: "installers", icon: "💿", color: C.sky, risk: "safe", act: "lookout" },
    { id: "oldDownloads", icon: "📥", color: C.mint, risk: "review", act: "lookout" },
  ];
  const CAT = Object.fromEntries(CATS.map(c => [c.id, c]));
  /** «Fiato corto» (docs/RISORSE.md): apps that eat CPU or memory. Not a disk zone: it stays out of
      the GB to free and of «scan everything». */
  const BREATH = { id: "breath", icon: "💨", color: C.coral, risk: "review", act: "lookout" };
  const RISK = {};
  const QUIP_COUNTS = {"digging": 4, "detective": 4, "sweeping": 4, "reading": 4, "hacking": 4, "sniffing": 4, "lookout": 3, "sleepy": 1, "celebrating": 1, "idle": 1, "wave": 1};
  const QUIPS = {};
  // ───────── translations ─────────
  const t = (k, ...a) => I18n.t(k, ...a);
  const tp = (k, n, ...a) => I18n.tp(k, n, ...a);
  const nItems = n => tp("web.items", n, n);
  /** Rust messages (and byte counts) → text in the current language. */
  const msg = s => I18n.msg(s, { bytes });
  function localizeItem(it) {
    it._raw ||= { name: it.name, detail: it.detail, badges: it.badges, groupLabel: it.groupLabel };
    it.name = msg(it._raw.name); it.detail = msg(it._raw.detail);
    it.badges = (it._raw.badges || []).map(msg); it.groupLabel = it._raw.groupLabel == null ? null : msg(it._raw.groupLabel);
    return it;
  }
  function localize() {
    CATS.forEach(c => ["title", "sub", "scan", "explain"].forEach(f => c[f] = t(`web.cat.${c.id}.${f}`)));
    ["safe", "review", "careful"].forEach(r => RISK[r] = t(`web.risk.${r}`));
    Object.entries(QUIP_COUNTS).forEach(([act, n]) => QUIPS[act] = Array.from({ length: n }, (_, i) => t(`web.quip.${act}.${i}`)));
    Object.values(S.results || {}).forEach(list => list.forEach(localizeItem));
  }

  const EXT_ICON = { mp4: "🎬", mkv: "🎬", mov: "🎬", avi: "🎬", zip: "📦", rar: "📦", "7z": "📦", gz: "📦", iso: "💿", exe: "⚙️", msi: "⚙️", deb: "📦", rpm: "📦", appimage: "📲", pdf: "📄", jpg: "🖼️", png: "🖼️", mp3: "🎵", wav: "🎵", flac: "🎵" };

  // ───────── state ─────────
  const S = {
    platform: "linux", disk: { total: 0, free: 0 }, results: {}, sel: new Set(), view: null,
    tree: localStorage.getItem("suri.tree") === "1", sort: "size", query: "", expanded: new Set(),
    busy: null, trash: 0, muted: localStorage.getItem("suri.muted") === "1",
    freed: Number(localStorage.getItem("suri.freed") || 0), stepBase: 0, steps: 1,
    sqLevel: store("suri.sqLevel") || "soft", sqTypes: new Set((store("suri.sqTypes") || "pdf,jpg,video").split(",").filter(Boolean)),
    canVideo: null, press: "",
    breath: null, breathDone: new Map(), breathOpen: new Set(), breathOthers: false, breathServices: false,
  };
  function store(k, v) {
    try { if (v === undefined) return localStorage.getItem(k); localStorage.setItem(k, v); } catch (e) { return null; }
  }

  // ───────── format ─────────
  function bytes(b) {
    b = Math.max(0, b || 0);
    const u = ["byte", "KB", "MB", "GB", "TB"]; let i = 0;
    while (b >= 1000 && i < 4) { b /= 1000; i++; }
    return i === 0 ? t("web.fmt.bytes", b) : `${I18n.num(b, 1)} ${u[i]}`;
  }
  const items = id => S.results[id] || [];
  const total = list => list.reduce((a, b) => a + b.size, 0);
  const displayTotal = id => id === "diskMap" ? Math.max(0, ...items(id).map(i => i.size)) : total(items(id));
  // "squeeze" lists files to make lighter, not space to free: it stays out of the totals
  const foundTotal = () => CATS.filter(c => !c.view && !c.squeeze).reduce((a, c) => a + total(items(c.id)), 0);
  const recTotal = () => CATS.filter(c => !c.view && !c.squeeze).reduce((a, c) => a + total(items(c.id).filter(i => i.recommended)), 0);
  const sfx = k => Chiptune.sfx(k);

  function toast(msg) {
    const t = $("#toast");
    t.textContent = msg; t.className = "toast card";
    clearTimeout(toast._t); toast._t = setTimeout(() => t.className = "toast card hidden", 3500);
  }

  // ───────── background ─────────
  function background() {
    const bg = $(".bg"), cols = [C.pink, C.sky, C.lemon, C.lilac, C.mint];
    for (let i = 0; i < 16; i++) {
      const s = document.createElement("span"), r = 12 + (i % 4) * 10;
      s.style.left = `${(Math.sin(i * 12.9898) * .5 + .5) * 100}%`;
      s.style.animationDuration = `${40 + (i % 5) * 12}s`; s.style.animationDelay = `${-i * 7}s`;
      if (i % 3 === 0) { s.className = "star"; s.textContent = "✦"; s.style.color = cols[i % 5]; }
      else { s.style.width = s.style.height = `${r}px`; s.style.background = cols[i % 5]; }
      bg.appendChild(s);
    }
  }

  // ───────── sidebar ─────────
  function level() {
    const gb = S.freed / 1e9;
    const steps = [[1, t("web.level.1"), "🐣"], [5, t("web.level.2"), "🌱"], [20, t("web.level.3"), "👀"], [50, t("web.level.4"), "👑"]];
    let prev = 0;
    for (const [lim, name, e] of steps) { if (gb < lim) return { t: name, e, p: (gb - prev) / (lim - prev), next: t("web.level.next", lim) }; prev = lim; }
    return { t: t("web.level.5"), e: "🌟", p: 1, next: t("web.level.max") };
  }

  function renderSidebar() {
    const lv = level();
    const row = (id, icon, title, color, badge) =>
      `<button class="side-row ${S.view === id ? "sel" : ""}" style="--c:${color}" data-open="${id ?? ""}">
        <span class="ic">${icon}</span><span class="lbl">${esc(title)}</span>${badge ? `<span class="badge">${badge}</span>` : ""}</button>`;
    $("#sidebar").innerHTML = `
      <div class="brand"><div class="suri-mini" id="suri-side"></div><div><h1>SuriClean</h1><small>${esc(t("web.brand.sub"))}</small></div></div>
      ${row(null, "🏡", t("web.side.home"), C.lemon)}
      <div class="section-label">${esc(t("web.side.zones"))}</div>
      <div class="side-list">${CATS.map(c => row(c.id, c.icon, c.title, c.color, S.results[c.id] ? bytes(displayTotal(c.id)) : "")).join("")}
        ${row("breath", BREATH.icon, t("web.breath.title"), BREATH.color, S.breath ? String(breathFlagged().length) : "")}</div>
      <div class="card level" style="--c:${C.mint}"><div class="t">${lv.e} ${lv.t}</div><div class="s">${esc(t("web.side.freed", bytes(S.freed)))}</div>
        <div class="progress" style="width:100%;height:9px;margin:6px 0"><i style="width:${Math.max(4, lv.p * 100)}%"></i></div><div class="s">${lv.next}</div></div>
      ${updatePill()}
      <div class="music-row"><button class="music-toggle" data-act="mute" title="${esc(t(S.muted ? "web.music.paused" : "web.music.on"))}">${S.muted ? "🔇" : "🎵"}</button>
      <span class="sp"></span>${langPicker()}</div>
      <div class="music-row"><button class="legal-link" data-act="legal">⚖️ ${esc(t("legal.link.title"))}</button><span class="sp"></span>
      <button class="legal-link" data-act="share" title="${esc(t("site.share_text"))}">📤 ${esc(t("site.share"))}</button></div>`;
    Suri.setActivity($("#suri-side"), S.busy ? S.busy.act : "idle");
  }

  // ───────── language ─────────
  function langPicker() {
    const cur = I18n.languages.find(l => l.code === I18n.lang);
    const opts = [`<option value="" ${I18n.chosen ? "" : "selected"}>${esc(t("web.lang.auto"))}</option>`]
      .concat(I18n.languages.map(l => `<option value="${l.code}" ${I18n.chosen === l.code ? "selected" : ""}>${esc(l.name)}</option>`));
    return `<label class="lang-row" title="${esc(t("web.lang.title"))}">🌐 <span>${esc(cur ? cur.name : I18n.lang)}</span>
      <select data-lang>${opts.join("")}</select></label>`;
  }

  async function changeLang(code) {
    await I18n.setLang(code || null);
    localize();
    sfx("coin");
    render();
  }

  // ───────── updates ─────────
  // installer names carry the version (SuriClean-1.67-Linux.deb); the old fixed names stay accepted
  const ASSET = { windows: "-Windows-Setup.exe", appimage: "-Linux.AppImage", deb: "-Linux.deb" };
  S.update = null; S.version = "0"; S.kind = "deb";
  S.autoUpdate = localStorage.getItem("suri.autoUpdate") !== "0";

  function newer(a, b) {
    const p = s => String(s).replace(/^v/i, "").split(".").map(x => parseInt(x, 10) || 0);
    const x = p(a), y = p(b);
    for (let i = 0; i < Math.max(x.length, y.length); i++) { const l = x[i] || 0, r = y[i] || 0; if (l !== r) return l > r; }
    return false;
  }

  async function checkUpdate(manual) {
    try {
      const r = await fetch("https://api.github.com/repos/Marketto/suriclean/releases/latest", { headers: { Accept: "application/vnd.github+json" }, cache: "no-store" });
      if (!r.ok) throw new Error(r.status);
      const j = await r.json();
      const v = (j.tag_name || "").replace(/^v/i, "");
      const mine = a => a.name.startsWith("SuriClean-") && a.name.endsWith(ASSET[S.kind]);
      const asset = (j.assets || []).find(a => mine(a) && a.name.includes(v)) || (j.assets || []).find(mine);
      if (newer(v, S.version) && asset) {
        S.update = { version: v, url: asset.browser_download_url };
        renderSidebar();
        if (S.autoUpdate && S.kind !== "deb" && !S.busy && !Object.keys(S.results).length) return installUpdate();
        toast(t("web.upd.available", v));
      } else if (manual) toast(t("web.upd.latest", S.version));
    } catch (e) { if (manual) toast(t("web.upd.offline")); }
  }

  async function installUpdate() {
    if (!S.update || S.busy) return;
    S.steps = 1;
    S.busy = { act: "digging", title: t("web.upd.downloading", S.update.version), detail: t(S.kind === "deb" ? "web.upd.deb_next" : "web.upd.restart"), progress: null, step: 0, found: 0 };
    Chiptune.setMood("cleaning"); showBusy();
    try {
      await invoke("install_update", { url: S.update.url, kind: S.kind });
      if (S.kind === "deb") { S.busy = null; showBusy(); toast(t("web.upd.deb_saved")); }
    } catch (e) { S.busy = null; showBusy(); toast(t("web.upd.failed", msg(String(e)))); }
  }

  function updatePill() {
    if (S.update) return `<button class="btn" style="--c:${C.pink};text-align:left" data-act="update">${esc(t("web.upd.pill", S.update.version))}</button>`;
    return `<div style="display:flex;align-items:center;gap:6px;padding:0 8px"><button class="music-toggle" style="padding:0;opacity:.5;font-size:10.5px" data-act="checkUpdate">${esc(t("web.upd.check", S.version))}</button>
      <label style="margin-left:auto;font-size:10px;font-weight:800;opacity:.6"><input type="checkbox" data-act="autoUpdate" ${S.autoUpdate ? "checked" : ""}> ${esc(t("web.upd.auto"))}</label></div>`;
  }

  // ───────── dashboard ─────────
  function greeting() {
    const pct = S.disk.total ? Math.round((1 - S.disk.free / S.disk.total) * 100) : 0;
    if (!Object.keys(S.results).length) {
      if (pct >= 90) return t("web.greet.full", pct);
      if (pct >= 70) return t("web.greet.mid", pct);
      return t("web.greet.ok", pct);
    }
    return t("web.greet.found", bytes(foundTotal()), bytes(recTotal()));
  }

  function typewrite(el, text) {
    clearInterval(typewrite._t);
    let i = 0; el.textContent = "";
    typewrite._t = setInterval(() => { i++; el.textContent = text.slice(0, i); if (i >= text.length) clearInterval(typewrite._t); }, 18);
  }

  function gauge() {
    const used = S.disk.total ? (S.disk.total - S.disk.free) / S.disk.total : 0;
    const rec = Math.min(recTotal() / (S.disk.total || 1), used);
    const R = 70, L = 2 * Math.PI * R;
    return `<div class="card gauge"><svg viewBox="0 0 168 168">
      <defs><linearGradient id="gg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#FFCCAD"/><stop offset="1" stop-color="#FF80A8"/></linearGradient></defs>
      <circle cx="84" cy="84" r="${R}" fill="none" stroke="rgba(97,214,173,.22)" stroke-width="26"/>
      <circle cx="84" cy="84" r="${R}" fill="none" stroke="url(#gg)" stroke-width="26" stroke-linecap="round" transform="rotate(-90 84 84)" stroke-dasharray="${L}" stroke-dashoffset="${L}" style="transition:stroke-dashoffset 1.3s cubic-bezier(.3,1.2,.5,1)" data-to="${L * (1 - used)}"/>
      <circle cx="84" cy="84" r="${R}" fill="none" stroke="#61D6AD" stroke-width="12" stroke-linecap="round" transform="rotate(${-90 + 360 * (used - rec)} 84 84)" stroke-dasharray="${L * rec} ${L}"/>
      <text x="84" y="88" text-anchor="middle" font-size="34" font-weight="900" fill="#54382B">${Math.round(used * 100)}%</text>
      <text x="84" y="110" text-anchor="middle" font-size="13" font-weight="800" fill="rgba(84,56,43,.5)">${esc(t("web.gauge.full"))}</text></svg>
      <div class="legend"><div><i style="background:#FF80A8"></i>${esc(t("web.gauge.used"))}<b>${bytes(S.disk.total - S.disk.free)}</b></div>
      <div><i style="background:rgba(97,214,173,.4)"></i>${esc(t("web.gauge.free"))}<b>${bytes(S.disk.free)}</b></div>
      <div><i style="background:#61D6AD"></i>${esc(t("web.gauge.rec"))}<b>${recTotal() ? bytes(recTotal()) : "—"}</b></div>
      <div><i style="background:#FFD14D"></i>${esc(t("web.gauge.found"))}<b>${foundTotal() ? bytes(foundTotal()) : "—"}</b></div></div></div>`;
  }

  function renderDashboard() {
    const trashName = t("web.tips.trash");
    $("#main").innerHTML = `<div class="scroll">
      <div class="hero"><div class="suri-hero" id="suri-hero"></div>
        <div style="flex:1"><div class="bubble" id="bubble"></div>
          <div class="hero-actions"><button class="btn big" data-act="scanAll" ${S.busy ? "disabled" : ""}>${esc(t("web.dash.scan"))}</button>
          ${recTotal() ? `<div><div class="big-number">${bytes(recTotal())}</div><div class="small-note">${esc(t("web.dash.rec_note"))}</div></div>` : ""}</div></div></div>
      <div class="row2">${gauge()}
        <div class="card tips"><h3>${esc(t("web.tips.title"))}</h3>
          <div class="tip" style="--c:${C.coral}"><div class="ic">🗑️</div><div class="txt"><b>${esc(trashName)}</b><span>${esc(t("web.tips.trash_note"))}</span></div><div class="val">${bytes(S.trash)}</div>${S.trash ? `<button class="btn" style="--c:${C.coral}" data-act="askEmpty">${esc(t("web.tips.empty"))}</button>` : ""}</div>
          <div class="tip" style="--c:${C.mint}"><div class="ic">🔄</div><div class="txt"><b>${esc(t("web.tips.refresh"))}</b><span>${esc(t("web.tips.refresh_note"))}</span></div><button class="btn" style="--c:${C.mint}" data-act="refresh">${esc(t("web.tips.refresh_btn"))}</button></div>
          ${items("squeeze").length ? `<div class="tip" style="--c:${C.lilac}"><div class="ic">🗜️</div><div class="txt"><b>${esc(t("web.squeeze.tip", nItems(items("squeeze").length)))}</b><span>${esc(t("web.squeeze.tip_note", bytes(total(items("squeeze")))))}</span></div><button class="btn" style="--c:${C.lilac}" data-open="squeeze">${esc(t("web.squeeze.tip_btn"))}</button></div>` : ""}
          ${S.adminDone ? "" : `<div class="tip" style="--c:${C.orange}"><div class="ic">🔑</div><div class="txt"><b>${esc(t("web.tips.admin"))}</b><span>${esc(t("web.tips.admin_note"))}</span></div><button class="btn" style="--c:${C.orange}" data-act="admin">${esc(t("web.tips.admin_btn"))}</button></div>`}
          ${S.platform === "windows" ? `<div class="tip" style="--c:${C.sky}"><div class="ic">🪟</div><div class="txt"><b>${esc(t("web.tips.cleanmgr"))}</b><span>${esc(t("web.tips.cleanmgr_note"))}</span></div><button class="btn" style="--c:${C.sky}" data-act="cleanmgr">${esc(t("web.tips.open"))}</button></div>` :
          `<div class="tip" style="--c:${C.sky}"><div class="ic">🐧</div><div class="txt"><b>${esc(t("web.tips.pkgs"))}</b><span>${esc(t("web.tips.pkgs_note", "\u0000", "\u0001")).replace("\u0000", "<code>sudo apt autoremove && sudo apt clean</code>").replace("\u0001", "<code>flatpak uninstall --unused</code>")}</span></div></div>`}
        </div></div>
      <h2 class="zones">${esc(t("web.dash.zones"))}<small>${esc(t("web.dash.zones_hint"))}</small></h2>
      <div class="grid">${CATS.map(c => {
        const r = S.results[c.id];
        return `<div class="card zone" style="--c:${c.color}" data-open="${c.id}">
          <div class="top"><div class="blob">${c.icon}</div><span class="pill risk-${c.risk}">${RISK[c.risk]}</span></div>
          <h4>${esc(c.title)}</h4><p>${esc(c.sub)}</p>
          <div class="found">${r ? `${bytes(displayTotal(c.id))} <small>${r.length ? `· ${esc(nItems(r.length))}` : esc(t("web.dash.clean_zone"))}</small>` : `<small style="font-size:12.5px">${esc(t("web.dash.unexplored"))}</small>`}</div></div>`;
      }).join("")}${breathCard()}</div></div>`;
    Suri.setActivity($("#suri-hero"), "idle");
    typewrite($("#bubble"), greeting());
    requestAnimationFrame(() => document.querySelectorAll("[data-to]").forEach(c => c.setAttribute("stroke-dashoffset", c.dataset.to)));
  }

  // ───────── detail ─────────
  function sorted(list) {
    let l = list.slice();
    if (S.query) { const q = S.query.toLowerCase(); l = l.filter(i => i.name.toLowerCase().includes(q) || i.detail.toLowerCase().includes(q)); }
    if (S.sort === "size") l.sort((a, b) => b.size - a.size);
    else if (S.sort === "date") l.sort((a, b) => (a.date ?? 0) - (b.date ?? 0));
    else l.sort((a, b) => a.name.localeCompare(b.name, I18n.lang));
    return l;
  }

  function fileIcon(it) {
    const ext = (it.path.split(".").pop() || "").toLowerCase();
    if (it.path.split(/[\\/]/).pop().includes(".") && EXT_ICON[ext]) return EXT_ICON[ext];
    return it.size && !/\.[a-z0-9]{1,5}$/i.test(it.path) ? "📁" : "📄";
  }

  function itemRow(it, max, color, selectable = true) {
    const sel = S.sel.has(it.id);
    return `<div class="item ${sel ? "sel" : ""}" style="--c:${color}" data-item="${it.id}">
      ${selectable ? `<div class="chk">${sel ? "🐾" : ""}</div>` : ""}
      <div class="ficon">${fileIcon(it)}</div>
      <div class="info"><div class="name">${esc(it.name)}${it.risk === "careful" && selectable ? `<span class="pill risk-careful">${esc(RISK.careful)}</span>` : ""}${it.badges.map(b => `<span class="pill">${esc(b)}</span>`).join("")}</div>
      <div class="det" title="${esc(it.detail)}">${esc(it.detail)}</div></div>
      <div class="sz"><b>${it.size || !it.cmd ? bytes(it.size) : "?"}</b><div class="bar"><i style="--w:${Math.max(3, it.size / max * 100)}%"></i></div></div>
      ${it.copyText ? `<button class="rbtn" data-copy="${it.id}" title="${esc(it.copyText)}">📋</button>` : ""}
      <button class="rbtn" data-reveal="${esc(it.path)}" title="${esc(t("web.item.reveal"))}">🔍</button></div>`;
  }

  // tree
  function buildTree(list) {
    const sep = S.platform === "windows" ? "\\" : "/";
    const root = { id: "", name: "", kids: new Map(), item: null };
    for (const it of list) {
      const parts = it.path.split(/[\\/]/).filter(Boolean);
      let node = root, path = S.platform === "windows" ? "" : "";
      parts.forEach((p, i) => {
        path = i === 0 ? (S.platform === "windows" ? p : "/" + p) : path + sep + p;
        if (!node.kids.has(p)) node.kids.set(p, { id: path, name: p, kids: new Map(), item: null });
        node = node.kids.get(p);
      });
      node.item = it;
    }
    const finish = n => {
      n.children = [...n.kids.values()];
      let sum = 0, ids = [], newest = n.item?.date ?? 0;
      n.children.forEach(c => { finish(c); sum += c.size; ids.push(...c.ids); newest = Math.max(newest, c.newest); });
      if (n.item) ids.push(n.item.id);
      n.ids = ids; n.size = n.item ? Math.max(n.item.size, sum) : sum; n.newest = newest;
      const by = { size: (a, b) => b.size - a.size, date: (a, b) => a.newest - b.newest, name: (a, b) => a.name.localeCompare(b.name, I18n.lang) }[S.sort];
      n.children.sort(by);
    };
    finish(root);
    const compress = n => {
      let cur = n;
      while (!cur.item && cur.children.length === 1) { const only = cur.children[0]; only.name = cur.name + sep + only.name; cur = only; }
      cur.children = cur.children.map(compress);
      return cur;
    };
    return root.children.map(compress);
  }

  function treeHTML(list, color, selectable) {
    const roots = buildTree(list);
    const max = Math.max(1, ...roots.map(r => r.size));
    if (!S.expanded.size) roots.forEach(r => { if (r.children.length) { S.expanded.add(r.id); r.children.slice(0, 8).forEach(c => c.children.length && S.expanded.add(c.id)); } });
    const rows = [];
    const walk = (nodes, depth) => nodes.forEach(n => {
      const nsel = n.ids.filter(id => S.sel.has(id)).length, all = nsel === n.ids.length && nsel > 0, part = nsel > 0 && !all;
      const open = S.expanded.has(n.id);
      rows.push(`<div class="item node ${n.item ? "" : "folder"} ${all ? "sel" : ""}" style="--c:${color};margin-left:${depth * 20}px" data-node="${esc(n.id)}">
        ${n.children.length ? `<button class="caret ${open ? "open" : ""}" data-caret="${esc(n.id)}">›</button>` : `<span class="caret"></span>`}
        ${selectable ? `<div class="chk ${all ? "on" : part ? "part" : ""}">${all ? "🐾" : part ? "–" : ""}</div>` : ""}
        <div class="ficon">${n.item && !n.children.length ? fileIcon(n.item) : "📁"}</div>
        <div class="info"><div class="name">${esc(n.item && !n.children.length ? n.item.name : n.name)}
          ${n.item ? n.item.badges.map(b => `<span class="pill">${esc(b)}</span>`).join("") : `<span class="pill">${esc(nItems(n.ids.length))}</span>`}</div></div>
        <div class="sz"><b>${bytes(n.size)}</b><div class="bar"><i style="--w:${Math.max(3, n.size / max * 100)}%"></i></div></div>
        <button class="rbtn" data-open-folder="${esc(n.id)}" title="${esc(t("web.item.open_folder"))}">${n.children.length || !n.item ? "📁" : "🔍"}</button></div>`);
      if (open) walk(n.children, depth + 1);
      S._nodes[n.id] = n;
    });
    S._nodes = {};
    walk(roots, 0);
    return `<div class="tree-tools"><button class="btn" style="--c:${C.sky}" data-act="expandAll">${esc(t("web.tree.expand"))}</button><button class="btn" style="--c:${C.lilac}" data-act="collapseAll">${esc(t("web.tree.collapse"))}</button></div>` + rows.join("");
  }

  /** Squeeze zone: only the kinds chosen with the chips (videos only where the webview can encode them). */
  const sqKind = it => (window.Motore ? Motore.kindOf(it.path) : null);
  const sqVisible = () => items("squeeze").filter(i => S.sqTypes.has(sqKind(i)) && (sqKind(i) !== "video" || S.canVideo));
  const catItems = cat => cat.squeeze ? sqVisible() : items(cat.id);

  function listHTML(cat) {
    const l = sorted(catItems(cat));
    if (!S.results[cat.id]) return `<div class="empty"><div class="suri-empty" data-suri="${cat.act}"></div><h3>${esc(t("web.list.unknown"))}</h3><button class="btn big" style="--c:${cat.color}" data-act="rescan">${esc(t("web.list.explore"))}</button></div>`;
    if (!l.length) return `<div class="empty"><div class="suri-empty" data-suri="celebrating"></div><h3>${esc(t("web.list.empty"))}</h3></div>`;
    const selectable = !cat.view;
    if (S.tree || cat.view) return treeHTML(l, cat.color, selectable);
    const max = Math.max(1, ...l.map(i => i.size));
    if (cat.id === "duplicates") {
      const groups = {};
      l.forEach(i => (groups[i.group ?? -1] ||= []).push(i));
      return Object.values(groups).sort((a, b) => total(b) - total(a)).map(g =>
        `<div class="group" style="--c:${cat.color}"><h5>👯 ${esc(g[0].groupLabel || "")}</h5>${g.sort((a, b) => a.recommended - b.recommended).map(i => itemRow(i, max, cat.color)).join("")}</div>`).join("");
    }
    return l.map(i => itemRow(i, max, cat.color)).join("");
  }

  function footerHTML(cat) {
    if (cat.squeeze) {
      const sel = catItems(cat).filter(i => S.sel.has(i.id));
      return `<div class="footer" style="--c:${cat.color}"><div class="selinfo"><small>${esc(t("web.footer.selected", sel.length))}</small><b>${bytes(total(sel))}</b></div><span class="sp"></span>
      <button class="btn" style="--c:${C.mint}" data-act="selAll">${esc(t("web.footer.all"))}</button>
      <button class="btn" style="--c:${C.lilac}" data-act="selNone">${esc(t("web.footer.none"))}</button>
      <button class="btn big" style="--c:${C.lilac}" data-act="askSqueeze" ${sel.length && !S.busy && window.Motore ? "" : "disabled"}>${esc(t("web.squeeze.go"))}</button></div>`;
    }
    if (cat.view) return `<div class="footer" style="--c:${cat.color}"><span class="hint">${esc(t("web.footer.map_hint"))}</span><span class="sp"></span><b>${esc(t("web.footer.used", bytes(S.disk.total - S.disk.free)))}</b></div>`;
    const sel = items(cat.id).filter(i => S.sel.has(i.id));
    return `<div class="footer" style="--c:${cat.color}"><div class="selinfo"><small>${esc(t("web.footer.selected", sel.length))}</small><b>${bytes(total(sel))}</b></div><span class="sp"></span>
      <button class="btn" style="--c:${C.mint}" data-act="selRec">${esc(t("web.footer.rec"))}</button>
      <button class="btn" style="--c:${C.lilac}" data-act="selAll">${esc(t("web.footer.all"))}</button>
      <button class="btn" style="--c:${C.lilac}" data-act="selNone">${esc(t("web.footer.none"))}</button>
      <button class="btn big" style="--c:${C.coral}" data-act="askClean" ${sel.length && !S.busy ? "" : "disabled"}>${esc(t("web.footer.clean"))}</button></div>`;
  }

  function renderDetail() {
    const cat = CAT[S.view];
    const seg = (key, opts) => `<div class="seg">${opts.map(([v, l]) => `<button class="${S[key] === v ? "on" : ""}" data-seg="${key}" data-val="${v}">${l}</button>`).join("")}</div>`;
    $("#main").innerHTML = `<div class="detail-head" style="--c:${cat.color}">
      <div class="dh-top"><div class="blob">${cat.icon}</div><div><h2>${esc(cat.title)} <span class="pill risk-${cat.risk}">${RISK[cat.risk]}</span></h2><p>${esc(cat.explain)}</p></div><div class="suri-head" id="suri-head"></div></div>
      <div class="controls">
        ${cat.view ? "" : seg("tree", [[false, esc(t("web.detail.list"))], [true, esc(t("web.detail.tree"))]])}
        ${seg("sort", [["size", esc(t("web.sort.size"))], ["date", esc(t("web.sort.date"))], ["name", esc(t("web.sort.name"))]])}
        <label class="search">🔍<input id="q" placeholder="${esc(t("web.detail.search"))}" value="${esc(S.query)}"></label>
        <span class="count" id="count"></span>
        <button class="btn" style="--c:${C.sky}" data-act="rescan" ${S.busy ? "disabled" : ""}>${esc(t("web.detail.rescan"))}</button>
        ${["diskMap", "systemAreas"].includes(cat.id) ? `<button class="btn" style="--c:${C.orange}" data-act="admin" ${S.busy ? "disabled" : ""}>${esc(t("web.detail.admin"))}</button>` : ""}
      </div>${cat.squeeze ? squeezeControls() : ""}</div>
      <div class="list" id="list"></div><div id="footer"></div>`;
    Suri.setActivity($("#suri-head"), cat.act);
    $("#q").addEventListener("input", e => { S.query = e.target.value; renderList(); });
    renderList();
  }

  function renderList() {
    const cat = CAT[S.view]; if (!cat) return;
    const list = $("#list"), top = list.scrollTop;
    list.innerHTML = listHTML(cat);
    list.scrollTop = top;
    list.querySelectorAll("[data-suri]").forEach(el => Suri.setActivity(el, el.dataset.suri));
    $("#footer").innerHTML = footerHTML(cat);
    $("#count").textContent = S.results[cat.id] ? `${nItems(catItems(cat).length)} · ${bytes(cat.squeeze ? total(catItems(cat)) : displayTotal(cat.id))}` : "";
  }

  /** «Condividi»: the system share sheet where the webview has one, otherwise the link is copied. */
  async function share() {
    const url = "https://marketto.github.io/suriclean/";
    try {
      if (navigator.share) { await navigator.share({ title: "SuriClean", text: t("site.share_text"), url }); return; }
    } catch (e) { if (e && e.name === "AbortError") return; }
    try { await navigator.clipboard.writeText(url); toast(t("site.share_copied")); }
    catch (e) { toast(url); }
  }

  function render() {
    renderSidebar();
    if (S.view === "breath") renderBreath(); else if (S.view) renderDetail(); else renderDashboard();
  }

  /** Buttons that show only an emoji: their tooltip becomes the name read by screen readers
      (watched, so it holds for every part of the page drawn later). */
  const labelIconButtons = () => document.querySelectorAll("button[title]:not([aria-label])").forEach(b => b.setAttribute("aria-label", b.title));
  new MutationObserver(labelIconButtons).observe(document.body, { childList: true, subtree: true });

  // ───────── overlays ─────────
  function showBusy() {
    const b = S.busy;
    let ov = $("#busy");
    if (!b) { if (ov) ov.remove(); return; }
    if (!ov) {
      ov = document.createElement("div"); ov.id = "busy"; ov.className = "ov";
      ov.innerHTML = `<div class="card panel"><div class="suri-ov" id="suri-ov"></div><h3 id="b-title"></h3><div class="quip" id="b-quip"></div>
        <div class="progress" id="b-prog"><i></i></div><div class="pdetail" id="b-det"></div><div class="hint" id="b-found"></div><div class="hint" id="b-step"></div>
        <button class="btn" style="--c:${C.lilac}" data-act="cancel">${esc(t("web.cancel"))}</button></div>`;
      $("#overlay").appendChild(ov);
      clearInterval(showBusy._q);
      showBusy._q = setInterval(() => { const q = QUIPS[S.busy?.act] || ["…"]; $("#b-quip") && ($("#b-quip").textContent = q[Math.floor(Date.now() / 2600) % q.length]); }, 400);
    }
    Suri.setActivity($("#suri-ov"), b.act);
    $("#b-title").textContent = b.title;
    $("#b-det").textContent = b.detail || " ";
    const p = $("#b-prog");
    if (b.progress == null) p.classList.add("indet"); else { p.classList.remove("indet"); p.firstElementChild.style.width = `${Math.max(3, b.progress * 100)}%`; }
    $("#b-found").textContent = b.found ? t("web.busy.loot", bytes(b.foundBytes), nItems(b.found)) : "";
    $("#b-step").textContent = S.steps > 1 ? t("web.busy.step", b.step + 1, S.steps) : "";
  }

  function confetti(host) {
    const c = document.createElement("canvas"); c.className = "confetti"; host.appendChild(c);
    const ctx = c.getContext("2d"), cols = [C.pink, C.lemon, C.sky, C.mint, C.lilac, C.coral], t0 = performance.now();
    const draw = now => {
      if (!c.isConnected) return;
      c.width = innerWidth; c.height = innerHeight;
      const t = (now - t0) / 1000;
      for (let i = 0; i < 90; i++) {
        const tt = t - (i * 0.037) % 1.2; if (tt < 0) continue;
        const x = (Math.sin(i * 91.7) * .5 + .5) * c.width + Math.sin(tt * 3 + i) * 30;
        const y = (-20 + tt * (120 + (i * 13) % 90)) % (c.height + 40);
        ctx.save(); ctx.translate(x, y); ctx.rotate(tt * (2 + i % 3)); ctx.fillStyle = cols[i % 6];
        const w = 6 + i % 5, h = (10 + (i * 3) % 6) * Math.max(.15, Math.abs(Math.cos(tt * 4 + i)));
        ctx.fillRect(-w / 2, -h / 2, w, h); ctx.restore();
      }
      requestAnimationFrame(draw);
    };
    requestAnimationFrame(draw);
  }

  function celebrate({ kind, bytes: b, message }) {
    Chiptune.setMood("victory");
    setTimeout(() => Chiptune.getMood() === "victory" && Chiptune.setMood("results"), 3800);
    const ov = document.createElement("div"); ov.className = "ov celebrate"; ov.id = "cele";
    const title = kind === "trashed" ? t(b > 0 ? "web.cele.yatta" : "web.cele.gomen") : t("web.cele.emptied");
    const sub = kind === "trashed" ? (b > 0 ? t("web.cele.trashed", bytes(b)) : t("web.cele.nothing")) : t("web.cele.recovered", bytes(b));
    ov.innerHTML = `<div class="card panel"><div class="suri-ov" id="suri-cele"></div><h3>${esc(title)}</h3><b style="font-size:17px">${esc(sub)}</b>
      ${message ? `<div class="hint">${esc(message)}</div>` : ""}
      ${kind === "trashed" && b > 0 ? `<div class="hint" style="color:#c2453c">${esc(t("web.cele.psst"))}</div>` : ""}
      <div style="display:flex;gap:12px;margin-top:6px">${kind === "trashed" && S.trash > 0 ? `<button class="btn big" style="--c:${C.coral}" data-act="askEmpty">${esc(t("web.cele.empty_btn"))}</button>` : ""}
      <button class="btn big" style="--c:${C.mint}" data-act="closeCele">${esc(t("web.cele.thanks"))}</button></div></div>`;
    $("#overlay").appendChild(ov);
    confetti(ov);
    Suri.setActivity($("#suri-cele"), "celebrating");
  }

  function choiceBox(title, text, choices) {
    const ov = document.createElement("div"); ov.className = "ov confirm";
    ov.innerHTML = `<div class="card panel"><div class="suri-ov" id="suri-conf" style="width:120px;height:142px"></div><h3>${esc(title)}</h3><div class="hint">${esc(text)}</div>
      <div style="display:flex;gap:12px;margin-top:8px;flex-wrap:wrap;justify-content:center"><button class="btn" style="--c:${C.lilac}" data-c="no">${esc(t("web.cancel"))}</button>
      ${choices.map(([l, c], i) => `<button class="btn big" style="--c:${c}" data-c="${i}">${esc(l)}</button>`).join("")}</div></div>`;
    $("#overlay").appendChild(ov);
    Suri.setActivity($("#suri-conf"), "wave");
    ov.addEventListener("click", e => {
      const c = e.target.closest("[data-c]")?.dataset.c;
      if (!c) return;
      ov.remove(); sfx("pop");
      if (c !== "no") choices[Number(c)][2]();
    });
  }

  /// One administrator prompt: SuriClean measures the whole disk and the protected system areas.
  async function adminScan() {
    if (S.busy) return;
    S.steps = 1;
    S.busy = { act: "lookout", title: t("web.admin.title"), detail: t("web.admin.detail"), progress: null, step: 0, found: 0, foundBytes: 0 };
    Chiptune.setMood("scanning"); sfx("whoosh"); showBusy();
    try {
      const res = await invoke("elevated_scan", { categories: ["diskMapFull", "systemAreas"] });
      const stopped = S.busy?.cancelled;
      S.busy = null; showBusy();
      if (stopped) {
        Chiptune.setMood("menu");
      } else {
        if (res.diskMapFull) setResults("diskMap", res.diskMapFull);
        if (res.systemAreas) setResults("systemAreas", res.systemAreas);
        S.adminDone = true;
        Chiptune.setMood("results"); sfx("coin");
        toast(t("web.admin.done"));
      }
    } catch (e) {
      S.busy = null; showBusy();
      Chiptune.setMood("menu"); sfx("error");
      toast(t("web.admin.failed", msg(String(e))));
    }
    await refreshDisk(); render();
  }

  function confirmBox(title, text, okLabel, onOk) {
    const ov = document.createElement("div"); ov.className = "ov confirm";
    ov.innerHTML = `<div class="card panel"><div class="suri-ov" id="suri-conf" style="width:120px;height:142px"></div><h3>${esc(title)}</h3><div class="hint">${esc(text)}</div>
      <div style="display:flex;gap:12px;margin-top:8px"><button class="btn" style="--c:${C.lilac}" data-c="no">${esc(t("web.cancel"))}</button><button class="btn big" style="--c:${C.coral}" data-c="ok">${esc(okLabel)}</button></div></div>`;
    $("#overlay").appendChild(ov);
    Suri.setActivity($("#suri-conf"), "sweeping");
    ov.addEventListener("click", e => {
      const c = e.target.closest("[data-c]")?.dataset.c;
      if (!c) return;
      ov.remove(); sfx("pop");
      if (c === "ok") onOk();
    });
  }

  // ───────── backend actions ─────────
  async function refreshDisk() {
    try { S.disk = await invoke("disk_info"); } catch (e) { console.error(e); }
    try { S.trash = await invoke("trash_size"); } catch (e) { console.error(e); }
  }

  function setResults(id, list) {
    (S.results[id] || []).forEach(i => S.sel.delete(i.id));
    list.forEach(localizeItem);
    S.results[id] = list;
    list.filter(i => i.recommended).forEach(i => S.sel.add(i.id));
  }

  async function runScan(ids) {
    if (S.busy || !ids.length) return;
    S.steps = ids.length;
    S.busy = { act: CAT[ids[0]].act, title: CAT[ids[0]].scan, detail: "", progress: 0, step: 0, found: 0, foundBytes: 0 };
    sfx("whoosh"); render(); showBusy();
    let cancelled = false;
    for (let i = 0; i < ids.length; i++) {
      const c = CAT[ids[i]];
      Chiptune.setMood(c.id === "duplicates" ? "detective" : "scanning");
      Chiptune.setIntensity(i / ids.length);
      Object.assign(S.busy, { act: c.act, title: c.scan, step: i, progress: ids.length > 1 ? i / ids.length : null });
      showBusy(); renderSidebar();
      try {
        const list = await invoke("scan_category", { category: c.id });
        if (S.busy?.cancelled) { cancelled = true; break; }
        setResults(c.id, list);
        S.busy.found += list.length; S.busy.foundBytes += c.view ? 0 : total(list);
        sfx("coin");
      } catch (e) { console.error(e); toast(t("web.scan.error", c.title, msg(String(e)))); }
      if (S.busy?.cancelled) { cancelled = true; break; }
    }
    S.busy = null; showBusy();
    Chiptune.setIntensity(0); Chiptune.setMood(cancelled ? "menu" : "results");
    await refreshDisk(); render();
    if (!cancelled && ids.length > 1) toast(t("web.scan.done", bytes(foundTotal())));
  }

  async function clean(catId) {
    let sel = items(catId).filter(i => S.sel.has(i.id));
    if (catId === "duplicates") {
      const groups = {};
      const all = items(catId);
      all.forEach(i => (groups[i.group] ||= []).push(i));
      // a copy counts as kept only if it is still there (as on Mac and Android)
      let there = all.map(() => true);
      try { there = await invoke("existing", { paths: all.map(i => i.path) }); } catch (e) { console.error(e); }
      const exists = new Map(all.map((i, k) => [i.id, there[k]]));
      const safe = [];
      Object.values(groups).forEach(g => {
        const kept = g.filter(i => !S.sel.has(i.id) && exists.get(i.id));
        if (kept.length) safe.push(...g.filter(i => S.sel.has(i.id)));
        else {
          const spare = g.find(i => !i.recommended && exists.get(i.id)) || g.find(i => exists.get(i.id));
          if (spare) safe.push(...g.filter(i => S.sel.has(i.id) && i.id !== spare.id));
        }
      });
      if (safe.length < sel.length) toast(t("web.clean.kept_one"));
      sel = safe;
    }
    if (!sel.length) return;
    S.steps = 1;
    S.busy = { act: "sweeping", title: tp("web.clean.busy", sel.length, sel.length), detail: "", progress: 0, step: 0, found: 0, foundBytes: 0 };
    Chiptune.setMood("cleaning"); sfx("whoosh"); showBusy();
    let out;
    try {
      out = await invoke("trash_items", { items: sel.map(i => ({ id: i.id, path: i.path, name: i.name, size: i.size, extra: i.extra, copyText: i.copyText, admin: i.admin, cmd: i.cmd })), repoHeader: t("mac.repolog.header") });
    } catch (e) { out = { removed: [], bytes: 0, failed: [msg(String(e))] }; }
    out.failed = (out.failed || []).map(msg);
    const removed = new Set(out.removed);
    Object.keys(S.results).forEach(k => S.results[k] = S.results[k].filter(i => !removed.has(i.id)));
    removed.forEach(id => S.sel.delete(id));
    await invoke("invalidate_index");
    await pruneMissing();
    S.freed += out.bytes; localStorage.setItem("suri.freed", S.freed);
    S.busy = null; showBusy();
    await refreshDisk(); render();
    let note = out.failed.length ? t("web.clean.failed", nItems(out.failed.length), `${out.failed.slice(0, 3).join(", ")}${out.failed.length > 3 ? "…" : ""}`) : "";
    if (out.repoLog) note += `${note ? " · " : ""}${t("web.clean.repo_log")}`;
    celebrate({ kind: catId === "systemAreas" && out.removed.length ? "emptied" : "trashed", bytes: out.bytes, message: note });
  }

  async function emptyTrash() {
    document.querySelector("#cele")?.remove();
    S.busy = { act: "sweeping", title: t("web.empty.title"), detail: "", progress: null, step: 0, found: 0 };
    S.steps = 1; Chiptune.setMood("cleaning"); sfx("whoosh"); showBusy();
    let freed = 0;
    try { freed = await invoke("empty_trash"); } catch (e) { toast(t("web.empty.failed", msg(String(e)))); }
    S.busy = null; showBusy();
    await refreshDisk(); render();
    celebrate({ kind: "emptied", bytes: freed });
  }

  async function pruneMissing() {
    const all = Object.values(S.results).flat();
    if (!all.length) return;
    try {
      const ex = await invoke("existing", { paths: all.map(i => i.path) });
      const gone = new Set(all.filter((_, k) => !ex[k]).map(i => i.id));
      if (!gone.size) return;
      Object.keys(S.results).forEach(k => S.results[k] = S.results[k].filter(i => !gone.has(i.id)));
      gone.forEach(id => S.sel.delete(id));
      await invoke("invalidate_index");
    } catch (e) { console.error(e); }
  }

  function open(id) {
    sfx("pop");
    S.view = id || null; S.query = ""; S.expanded = new Set();
    S.sort = id === "oldDownloads" ? "date" : "size";
    render();
    if (id === "breath") { if (!S.breath && !S.busy) breathSample(); return; }
    if (id && !S.results[id] && !S.busy) runScan([id]);
    if (id === "squeeze" && S.canVideo === null) probeVideo();
  }

  // ───────── «Fiato corto» (docs/RISORSE.md) ─────────
  const BR_FLAG = { cpu: C.coral, mem: C.lilac, grow: C.orange, ghost: C.sky, startup: C.mint, system: "#8a7a8f" };
  const BR_ICON = { cpu: "🔥", mem: "🐘", grow: "📈", ghost: "👻", startup: "🔁", system: "🛡️" };
  const BR_LEVEL = { ok: C.mint, warn: C.lemon, high: C.coral };
  const breathFlagged = () => (S.breath?.groups || []).filter(g => !g.system && g.flags.some(f => f !== "startup"));
  const brKey = g => g.id != null ? String(g.id) : `s:${g.name}:${g.path}`;

  function brPct(v) { v = Math.max(0, v || 0); return t("web.breath.pct", I18n.num(v, v >= 0.05 && v < 10 ? 1 : 0)); }
  function brDur(s) {
    s = Math.max(0, Math.round(s || 0));
    if (s < 60) return t("web.breath.dur.s", s);
    if (s < 3600) return t("web.breath.dur.m", Math.round(s / 60));
    if (s < 48 * 3600) return t("web.breath.dur.h", I18n.num(s / 3600, s < 36000 ? 1 : 0));
    const d = Math.floor(s / 86400);
    return tp("web.breath.dur.d", d, d);
  }
  function brWhen(w) {
    // journalctl short-iso: 2026-12-12T10:00:00+0100 → a date the webview can read
    const d = new Date(String(w || "").replace(/([+-]\d\d)(\d\d)$/, "$1:$2"));
    return isNaN(d) ? String(w || "") : d.toLocaleString(I18n.lang, { dateStyle: "medium", timeStyle: "short" });
  }

  function breathCard() {
    const n = breathFlagged().length;
    const found = !S.breath ? `<small style="font-size:12.5px">${esc(t("web.dash.unexplored"))}</small>`
      : n ? `${n} <small>${esc(tp("web.breath.dash.flagged", n))}</small>` : `😊 <small>${esc(t("web.breath.dash.ok"))}</small>`;
    return `<div class="card zone" style="--c:${BREATH.color}" data-open="breath">
      <div class="top"><div class="blob">${BREATH.icon}</div><span class="pill risk-${BREATH.risk}">${RISK[BREATH.risk]}</span></div>
      <h4>${esc(t("web.breath.title"))}</h4><p>${esc(t("web.breath.sub"))}</p><div class="found">${found}</div></div>`;
  }

  function brButton(id, action, name, color, admin, small) {
    const done = S.breathDone.has(id);
    return `<button class="btn ${small ? "sm" : ""}" style="--c:${color}" data-bract="${action}" data-brid="${id}" data-brname="${esc(name)}" data-bradmin="${admin ? 1 : 0}" ${done || S.busy ? "disabled" : ""}
      title="${esc(t(`web.breath.act.${action}_hint`))}">${admin ? "🔑 " : ""}${esc(t(`web.breath.act.${action}`))}</button>`;
  }

  function brStartupButtons(it, small) {
    return it.actions.map(a => brButton(it.id, a, it.name, a === "enable_startup" ? C.mint : a === "stop_service" ? C.orange : C.lilac, it.admin, small)).join("");
  }

  function brLine(x) {
    let s = x.lKnown ? t("web.breath.line", brDur(x.e), brPct(x.l), brPct(x.w), bytes(x.m)) : t("web.breath.line_nol", brDur(x.e), brPct(x.w), bytes(x.m));
    if (x.g >= 1e6) s += " · " + t("web.breath.grew", bytes(x.g));
    return s;
  }

  function brPills(g) {
    const flags = g.flags.map(f => `<span class="pill" style="--c:${BR_FLAG[f]}" title="${esc(t(`web.breath.why.${f}`))}">${BR_ICON[f]} ${esc(t(`web.breath.flag.${f}`))}</span>`);
    if (g.ports?.length) flags.push(`<span class="pill" style="--c:${C.sky}">${esc(t("web.breath.ports", g.ports.slice(0, 4).join(", ")))}</span>`);
    return flags.join("");
  }

  function brGroup(g) {
    const key = brKey(g), open = S.breathOpen.has(key), done = g.id != null && S.breathDone.get(g.id);
    const main = g.flags.find(f => BR_ICON[f]) || null;
    let acts = "";
    if (!g.system) {
      if (g.actions.includes("close")) acts += brButton(g.id, "close", g.name, C.lilac, false);
      if (g.actions.includes("force")) acts += brButton(g.id, "force", g.name, C.coral, false);
      if (g.service?.id != null) acts += brButton(g.service.id, "stop_service", g.service.name, C.orange, false);
      const st = g.startupId != null && (S.breath.startup || []).find(i => i.id === g.startupId);
      if (st) acts += st.actions.filter(a => a !== "stop_service").map(a => brButton(st.id, a, st.name, a === "enable_startup" ? C.mint : C.sky, st.admin)).join("");
    }
    const why = g.system ? `<div class="det">🛡️ ${esc(t(`web.breath.sys.${g.whySystem || "other"}`))}${g.service ? " · " + esc(t("web.breath.service", g.service.name)) : ""}</div>` : "";
    const procs = open ? `<div class="br-procs">${g.procs.map(p => `<div class="br-proc">
        <span class="pid">${p.pid}</span><div class="info"><div class="name">${esc(p.name)}</div><div class="det" title="${esc(p.cmd)}">${esc(brLine(p))}${p.cmd ? " · " + esc(p.cmd) : ""}</div></div>
        ${p.id != null && !g.system ? brButton(p.id, "close", p.name, C.lilac, false, true) + brButton(p.id, "force", p.name, C.coral, false, true) : ""}</div>`).join("")}</div>` : "";
    return `<div class="br-app ${g.system ? "sys" : ""} ${done ? "done" : ""}" style="--c:${main ? BR_FLAG[main] : "#FFCCAD"}">
      <div class="br-top"><button class="caret ${open ? "open" : ""}" data-brtoggle="${esc(key)}" title="${esc(tp("web.breath.procs", g.procs.length, g.procs.length))}">›</button>
        <div class="ficon">${main ? BR_ICON[main] : "🟢"}</div>
        <div class="info"><div class="name">${esc(g.name)}${brPills(g)}${done ? `<span class="pill" style="--c:${C.mint}">${esc(t(`web.breath.done.${done}`))}</span>` : ""}</div>
          <div class="det" title="${esc(g.path)}">${esc(brLine(g))} · ${esc(tp("web.breath.procs", g.procs.length, g.procs.length))}</div>${why}</div>
        <div class="br-acts">${acts}</div></div>${procs}</div>`;
  }

  function brStartupRow(it) {
    const done = S.breathDone.get(it.id);
    const state = it.enabled ? `<span class="pill" style="--c:${C.mint}">${esc(t("web.breath.st.on"))}</span>`
      : `<span class="pill" style="--c:#8a7a8f">${esc(t(it.bySuri ? "web.breath.st.off_suri" : "web.breath.st.off"))}</span>`;
    return `<div class="br-app ${done ? "done" : ""}" style="--c:${it.enabled ? C.mint : "#c9bfcf"}"><div class="br-top">
      <div class="ficon">${{ autostart: "🚀", userUnit: "⚙️", sysUnit: "🛠️", run: "🔁", runAll: "🔁", folder: "📂", service: "🛠️" }[it.kind] || "🔁"}</div>
      <div class="info"><div class="name">${esc(it.name)}<span class="pill">${esc(t(`web.breath.kind.${it.kind}`))}</span>${state}
        ${it.running ? `<span class="pill" style="--c:${C.orange}">${esc(t("web.breath.st.running"))}</span>` : ""}${it.risk === "review" ? `<span class="pill risk-review">${RISK.review}</span>` : ""}
        ${done ? `<span class="pill" style="--c:${C.mint}">${esc(t(`web.breath.done.${done}`))}</span>` : ""}</div>
        <div class="det" title="${esc(it.detail)}">${esc(it.detail)}</div></div>
      <div class="br-acts">${brStartupButtons(it)}</div></div></div>`;
  }

  function brStatus(b) {
    const p = b.pressure;
    const pText = p.kind === "psi" ? t("web.breath.psi", I18n.num(p.value, 1)) : t("web.breath.avail", brPct(p.value), bytes(b.available));
    const swap = b.swap.total ? t("web.breath.swap_used", bytes(b.swap.used), bytes(b.swap.total)) : t("web.breath.swap_none");
    const o = b.lastOom;
    const oom = !o ? t("web.breath.oom_none") : t(o.source === "windows" ? "web.breath.oom_win" : "web.breath.oom_killed", o.what || "?", brWhen(o.when));
    return `<div class="br-status">
      <div class="card br-stat" style="--c:${BR_LEVEL[p.level]}"><small>${esc(t("web.breath.pressure"))}</small><b><i class="dot"></i>${esc(t(`web.breath.level.${p.level}`))}</b><span>${esc(pText)}</span></div>
      <div class="card br-stat" style="--c:${b.swap.total && b.swap.used / b.swap.total > .9 ? C.coral : C.sky}"><small>${esc(t("web.breath.swap"))}</small><b>${b.swap.total ? brPct(b.swap.used / b.swap.total * 100) : "—"}</b><span>${esc(swap)}</span></div>
      <div class="card br-stat" style="--c:${o ? C.orange : C.mint}"><small>${esc(t("web.breath.oom"))}</small><b>${o ? "💥" : "✓"}</b><span>${esc(oom)}</span></div></div>`;
  }

  function breathBody(b) {
    const user = b.groups.filter(g => !g.system), flagged = breathFlagged(), others = user.filter(g => !flagged.includes(g));
    const sys = b.groups.filter(g => g.system);
    const sec = (title, note, body) => `<div class="br-section"><h3>${title}</h3>${note ? `<div class="hint">${esc(note)}</div>` : ""}${body}</div>`;
    let h = brStatus(b);
    h += sec(esc(t("web.breath.watch")), t("web.breath.watch_note"), flagged.length ? flagged.map(brGroup).join("")
      : `<div class="br-ok"><div class="suri-empty" data-suri="celebrating"></div><b>${esc(t("web.breath.all_ok"))}</b></div>`);
    if (others.length) h += sec(esc(t("web.breath.others")), "", `<button class="btn" style="--c:${C.sky}" data-act="breathOthers">${esc(S.breathOthers ? t("web.breath.hide") : tp("web.breath.show_others", others.length, others.length))}</button>
      ${S.breathOthers ? others.map(brGroup).join("") : ""}`);
    const st = b.startup || [];
    h += sec(`🔁 ${esc(t("web.breath.startup"))}`, t(S.platform === "windows" ? "web.breath.startup_note_win" : "web.breath.startup_note"),
      st.length ? st.map(brStartupRow).join("") : `<div class="hint">${esc(t("web.breath.startup_none"))}</div>`);
    if ((b.services || []).length) h += sec(`🛠️ ${esc(t("web.breath.services"))}`, t("web.breath.services_note"), `<button class="btn" style="--c:${C.orange}" data-act="breathServices">${esc(S.breathServices ? t("web.breath.hide") : tp("web.breath.show_services", b.services.length, b.services.length))}</button>
      ${S.breathServices ? b.services.map(brStartupRow).join("") : ""}`);
    if (sys.length) h += sec(`🛡️ ${esc(t("web.breath.system"))}`, t("web.breath.system_note"), sys.map(brGroup).join(""));
    return h;
  }

  function renderBreath() {
    const b = S.breath, old = $("#list")?.scrollTop || 0;
    $("#main").innerHTML = `<div class="detail-head" style="--c:${BREATH.color}">
      <div class="dh-top"><div class="blob">${BREATH.icon}</div><div><h2>${esc(t("web.breath.title"))} <span class="pill risk-${BREATH.risk}">${RISK[BREATH.risk]}</span></h2><p>${esc(t("web.breath.explain"))}</p></div><div class="suri-head" id="suri-head"></div></div>
      <div class="controls"><button class="btn" style="--c:${C.sky}" data-act="breathRescan" ${S.busy ? "disabled" : ""}>${esc(t("web.breath.again"))}</button>
        <span class="hint">${esc(t("web.breath.again_note", 20))}</span>
        <span class="count">${b ? esc(t("web.breath.measured", I18n.num(b.seconds, 0), b.cores, bytes(b.ram))) : ""}</span></div></div>
      <div class="list" id="list">${b ? breathBody(b) : `<div class="empty"><div class="suri-empty" data-suri="lookout"></div><h3>${esc(t("web.breath.unknown"))}</h3><button class="btn big" style="--c:${BREATH.color}" data-act="breathRescan">${esc(t("web.breath.go"))}</button></div>`}</div>
      <div class="footer" style="--c:${BREATH.color}"><span class="hint">${esc(t("web.breath.footer"))}</span></div>`;
    Suri.setActivity($("#suri-head"), BREATH.act);
    $("#list").querySelectorAll("[data-suri]").forEach(el => Suri.setActivity(el, el.dataset.suri));
    $("#list").scrollTop = old;
  }

  async function breathSample() {
    if (S.busy) return;
    S.steps = 1;
    S.busy = { act: BREATH.act, title: t("web.breath.busy"), detail: "", progress: 0, step: 0, found: 0, foundBytes: 0 };
    Chiptune.setMood("scanning"); sfx("whoosh"); render(); showBusy();
    try {
      const b = await invoke("breath_sample", { seconds: 20 });
      if (!S.busy?.cancelled) { S.breath = b; S.breathDone = new Map(); }
    } catch (e) { if (!S.busy?.cancelled) toast(t("web.breath.failed", msg(String(e)))); }
    const stopped = S.busy?.cancelled;
    S.busy = null; showBusy();
    Chiptune.setMood(stopped ? "menu" : "results");
    if (!stopped) sfx("coin");
    render();
  }

  /** Every action asks first (docs/RISORSE.md «Azioni»); the page only passes the id it was given. */
  function askBreath(d) {
    const id = Number(d.brid), action = d.bract, name = d.brname, admin = d.bradmin === "1";
    const text = t(`web.breath.ask.${action}_text`) + (admin ? " " + t("web.breath.ask.admin") : "");
    confirmBox(t(`web.breath.ask.${action}_title`, name), text, t(`web.breath.act.${action}`), () => doBreath(id, action, name));
  }

  async function doBreath(id, action, name) {
    if (S.busy) return;
    S.steps = 1;
    S.busy = { act: "sweeping", title: t("web.breath.working", name), detail: "", progress: null, step: 0, found: 0, foundBytes: 0 };
    showBusy();
    try {
      const r = await invoke("breath_act", { id, action });
      toast(msg(r.message)); sfx(r.ok ? "coin" : "error");
      if (r.ok) {
        if (r.enabled == null) S.breathDone.set(id, action);
        const it = [...(S.breath?.startup || []), ...(S.breath?.services || [])].find(i => i.id === id);
        if (it && r.enabled != null) {
          it.enabled = r.enabled; it.bySuri = !r.enabled;
          it.actions = it.actions.filter(a => a === "stop_service").concat(r.enabled ? ["disable_startup"] : ["enable_startup"]);
        }
      }
    } catch (e) { sfx("error"); toast(t("web.breath.failed", msg(String(e)))); }
    S.busy = null; showBusy();
    render();
  }

  // ───────── Schiaccia (docs/SCHIACCIA.md) ─────────
  async function probeVideo() {
    S.canVideo = false;
    if (!window.Motore) return;
    try { S.canVideo = await Motore.canVideo(); } catch (e) { S.canVideo = false; }
    if (S.view === "squeeze") renderDetail();
  }

  function squeezeControls() {
    if (!window.Motore) return `<div class="sq-controls"><span class="hint">${esc(t("web.squeeze.no_engine"))}</span></div>`;
    const chip = k => {
      const off = k === "video" && !S.canVideo;
      return `<button class="chip ${S.sqTypes.has(k) && !off ? "on" : ""} ${off ? "off" : ""}" data-sqtype="${k}" title="${off ? esc(t("web.squeeze.video_off")) : ""}">${esc(t(`web.squeeze.type.${k}`))}</button>`;
    };
    const lv = k => `<button class="${S.sqLevel === k ? "on" : ""}" data-sqlevel="${k}">${esc(t(`web.squeeze.level.${k}`))}</button>`;
    return `<div class="sq-controls">
      <span class="sq-label">${esc(t("web.squeeze.types"))}</span>${["pdf", "jpg", "video"].map(chip).join("")}
      <span class="sq-label">${esc(t("web.squeeze.how"))}</span><div class="seg">${Motore.levels.map(lv).join("")}</div>
      <span class="hint">${esc(t(`web.squeeze.level.${S.sqLevel}_note`))}</span>
      <span class="sq-credit">${esc(t("web.squeeze.credit", Motore.version))}</span></div>`;
  }

  /** The object Suri carries: the same one Schiaccia's press shows for this kind (PDF sheet, photo, clapperboard). */
  function sheetSvg(kind) {
    const cls = { pdf: "s-pdf", jpg: "s-jpg", video: "s-vid" }[kind] || "s-pdf";
    const m = (S.press || "").match(new RegExp(`<g class="${cls}">[\\s\\S]*?</g>(?=<g class="s-|</g>)`));
    const g = m ? m[0] : "";
    return `<svg viewBox="168 308 176 100" xmlns="http://www.w3.org/2000/svg"><g stroke="#3b2a4a" stroke-width="10" stroke-linejoin="round" stroke-linecap="round">${g}</g></svg>`;
  }
  const wait = ms => new Promise(r => setTimeout(r, ms));
  const baseName = p => p.split(/[\\/]/).pop();

  function sqOverlay() {
    const ov = document.createElement("div"); ov.className = "ov sq"; ov.id = "sq";
    ov.innerHTML = `<div class="card panel sq-panel"><h3>${esc(t("web.squeeze.title"))}</h3>
      <div class="sq-stage" id="sq-stage"><div class="sq-suri" id="sq-suri"></div><div class="sq-file" id="sq-file"></div>
        <div class="sq-press">${S.press}</div><div class="sq-badge" id="sq-badge"></div></div>
      <div class="pdetail" id="sq-name"> </div><div class="progress" id="sq-prog"><i></i></div>
      <div class="hint" id="sq-count"></div><div class="hint" id="sq-saved"></div>
      <button class="btn" style="--c:${C.lilac}" data-act="sqCancel">${esc(t("web.cancel"))}</button></div>`;
    $("#overlay").appendChild(ov);
    Suri.mount($("#sq-suri"), "lookout");
  }

  function sqUpdate() {
    const q = S.sq; if (!q || !$("#sq")) return;
    $("#sq-name").textContent = q.cur ? `${q.cur.name} · ${q.phase === "work" ? t("web.squeeze.working", Math.round(q.pct)) : q.phase === "save" ? t("web.squeeze.saving") : t("web.squeeze.reading")}` : " ";
    $("#sq-prog").firstElementChild.style.width = `${Math.max(3, ((q.n - 1) + q.pct / 100) / q.N * 100)}%`;
    $("#sq-count").textContent = t("web.squeeze.count", q.n, q.N);
    $("#sq-saved").textContent = q.saved ? t("web.squeeze.saved", bytes(q.saved)) : "";
  }

  /** «Il corriere»: Suri runs the file to the press, which squashes it; the thin file flies off with the saving. */
  async function sqPhase(name, kind, badge) {
    const st = $("#sq-stage"); if (!st) return;
    const sv = $("#sq-suri"), file = $("#sq-file"), b = $("#sq-badge");
    if (name === "run") {
      st.className = "sq-stage"; void st.offsetWidth;
      file.innerHTML = sheetSvg(kind); file.dataset.kind = kind || "pdf"; b.textContent = "";
      Suri.setActivity(sv, "lookout"); st.classList.add("run"); await wait(850);
      st.classList.add("work"); Suri.setActivity(sv, "celebrating");
    } else if (name === "slam") {
      st.classList.remove("work"); st.classList.add("slam"); sfx("whoosh"); await wait(420);
      b.textContent = badge; b.className = "sq-badge good"; st.classList.add("fly"); sfx("coin"); await wait(900);
    } else if (name === "skip") {
      st.classList.remove("work"); b.textContent = badge; b.className = "sq-badge meh"; st.classList.add("skip"); Suri.setActivity(sv, "sleepy"); await wait(900);
    }
  }

  async function squeezeRun(list) {
    if (S.busy || !list.length || !window.Motore) return;
    if (!S.press) { try { S.press = await (await fetch("schiaccia/press.svg")).text(); } catch (e) { S.press = ""; } }
    const ctl = new AbortController();
    S.busy = { act: "lookout", title: t("web.squeeze.title") };
    S.sq = { n: 0, N: list.length, saved: 0, done: 0, same: 0, err: 0, errs: [], ctl, cur: null, pct: 0, phase: "read" };
    Chiptune.setMood("cleaning"); sfx("whoosh"); sqOverlay();
    const doneIds = new Set();
    for (const it of list) {
      if (ctl.signal.aborted) break;
      const q = S.sq; q.n++; q.cur = it; q.pct = 0; q.phase = "read"; sqUpdate();
      const kind = Motore.kindOf(it.path);
      const run = sqPhase("run", kind);
      try {
        const bytes = await invoke("read_bytes", { path: it.path });
        await run;
        q.phase = "work"; sqUpdate();
        const res = await Motore.squeeze(new File([bytes], baseName(it.path)), {
          level: S.sqLevel, signal: ctl.signal, onPct: p => { q.pct = p; sqUpdate(); },
        });
        if (res.status === "done") {
          q.phase = "save"; sqUpdate();
          const out = new Uint8Array(await res.blob.arrayBuffer());
          await invoke("save_squeezed", out, { headers: { "x-path": encodeURIComponent(it.path), "x-name": encodeURIComponent(res.name) } });
          try { await res.release(); } catch (e) { }
          const gain = Math.max(0, it.size - out.length);
          q.saved += gain; q.done++; doneIds.add(it.id);
          await sqPhase("slam", kind, t("web.squeeze.badge", Math.round(gain / it.size * 100)));
        } else if (res.note === "aborted") {
          break;
        } else {
          (res.status === "same" ? q.same++ : (q.err++, q.errs.push(it.name)));
          const nk = `web.squeeze.note.${res.note}`, txt = t(nk);
          await sqPhase("skip", kind, txt === nk ? t("web.squeeze.note.other") : txt);
        }
      } catch (e) {
        console.error("squeeze", it.path, e);
        await run; q.err++; q.errs.push(it.name);
        await sqPhase("skip", kind, msg(String(e)).slice(0, 60));
      }
    }
    const q = S.sq;
    $("#sq")?.remove();
    S.busy = null; S.sq = null;
    // the lighter files replaced the originals: drop them from the list, the index is stale
    S.results.squeeze = (S.results.squeeze || []).filter(i => !doneIds.has(i.id));
    doneIds.forEach(id => S.sel.delete(id));
    await invoke("invalidate_index");
    S.freed += q.saved; store("suri.freed", S.freed);
    await refreshDisk(); render();
    sqCelebrate(q, ctl.signal.aborted);
  }

  function sqCelebrate(q, stopped) {
    Chiptune.setMood(q.done ? "victory" : "menu");
    setTimeout(() => Chiptune.getMood() === "victory" && Chiptune.setMood("results"), 3800);
    const ov = document.createElement("div"); ov.className = "ov celebrate"; ov.id = "cele";
    const fails = q.errs.length ? ` (${q.errs.slice(0, 3).join(", ")}${q.errs.length > 3 ? "…" : ""})` : "";
    ov.innerHTML = `<div class="card panel"><div class="suri-ov" id="suri-cele"></div>
      <h3>${esc(t(q.done ? "web.squeeze.cele_title" : "web.cele.gomen"))}</h3>
      <b style="font-size:17px">${esc(q.done ? t("web.squeeze.cele_sub", bytes(q.saved)) : t("web.squeeze.cele_none"))}</b>
      <div class="hint">${esc(t("web.squeeze.cele_detail", q.done, q.same, q.err) + fails)}${stopped ? " · " + esc(t("web.squeeze.note.aborted")) : ""}</div>
      ${q.done ? `<div class="hint" style="color:#c2453c">${esc(t("web.squeeze.cele_trash"))}</div>` : ""}
      <div style="display:flex;gap:12px;margin-top:6px">${q.done && S.trash > 0 ? `<button class="btn big" style="--c:${C.coral}" data-act="askEmpty">${esc(t("web.cele.empty_btn"))}</button>` : ""}
      <button class="btn big" style="--c:${C.mint}" data-act="closeCele">${esc(t("web.cele.thanks"))}</button></div></div>`;
    $("#overlay").appendChild(ov);
    if (q.done) confetti(ov);
    Suri.setActivity($("#suri-cele"), q.done ? "celebrating" : "sleepy");
  }

  // ───────── events ─────────
  document.addEventListener("click", async e => {
    // nothing works until the terms of use and the privacy policy are accepted (legal/README.md)
    if (window.Legal && !Legal.accepted) return;
    if (e.target.closest(".legal-ov")) return;
    if (!Chiptune.running) { Chiptune.start(); Chiptune.setMuted(S.muted); }
    const tg = e.target;
    const openEl = tg.closest("[data-open]");
    if (openEl) return open(openEl.dataset.open || null);
    const segEl = tg.closest("[data-seg]");
    if (segEl) {
      const k = segEl.dataset.seg, v = segEl.dataset.val;
      S[k] = v === "true" ? true : v === "false" ? false : v;
      if (k === "tree") localStorage.setItem("suri.tree", S.tree ? "1" : "0");
      sfx("pop"); renderDetail(); return;
    }
    const rev = tg.closest("[data-reveal]");
    if (rev) { sfx("pop"); invoke("reveal", { path: rev.dataset.reveal }); return; }
    const of = tg.closest("[data-open-folder]");
    if (of) { sfx("pop"); invoke("open_folder", { path: of.dataset.openFolder }); return; }
    const cp = tg.closest("[data-copy]");
    if (cp) {
      const it = Object.values(S.results).flat().find(i => String(i.id) === cp.dataset.copy);
      if (it?.copyText) { try { await navigator.clipboard.writeText(it.copyText); toast(t("web.copied")); } catch { toast(it.copyText); } }
      sfx("pop"); return;
    }
    const caret = tg.closest("[data-caret]");
    if (caret) { const id = caret.dataset.caret; S.expanded.has(id) ? S.expanded.delete(id) : S.expanded.add(id); sfx("blip"); renderList(); return; }
    const node = tg.closest("[data-node]");
    if (node && S.view) {
      const n = S._nodes[node.dataset.node]; const cat = CAT[S.view];
      if (cat.view) { if (n.children.length) { S.expanded.has(n.id) ? S.expanded.delete(n.id) : S.expanded.add(n.id); renderList(); } return; }
      const all = n.ids.every(id => S.sel.has(id));
      n.ids.forEach(id => all ? S.sel.delete(id) : S.sel.add(id));
      sfx(all ? "pop" : "coin"); renderList(); return;
    }
    const chip = tg.closest("[data-sqtype]");
    if (chip) {
      const k = chip.dataset.sqtype;
      if (k === "video" && !S.canVideo) { toast(t("web.squeeze.video_off")); return; }
      S.sqTypes.has(k) ? S.sqTypes.delete(k) : S.sqTypes.add(k);
      store("suri.sqTypes", [...S.sqTypes].join(","));
      sfx("pop"); renderDetail(); return;
    }
    const lvl = tg.closest("[data-sqlevel]");
    if (lvl) { S.sqLevel = lvl.dataset.sqlevel; store("suri.sqLevel", S.sqLevel); sfx("coin"); renderDetail(); return; }
    const itemEl = tg.closest("[data-item]");
    if (itemEl) { const id = Number(itemEl.dataset.item); S.sel.has(id) ? S.sel.delete(id) : S.sel.add(id); sfx("pop"); renderList(); return; }
    const brAct = tg.closest("[data-bract]");
    if (brAct) { sfx("pop"); askBreath(brAct.dataset); return; }
    const brTog = tg.closest("[data-brtoggle]");
    if (brTog) { const k = brTog.dataset.brtoggle; S.breathOpen.has(k) ? S.breathOpen.delete(k) : S.breathOpen.add(k); sfx("blip"); renderBreath(); return; }
    const act = tg.closest("[data-act]")?.dataset.act;
    if (!act) return;
    const cat = CAT[S.view];
    switch (act) {
      case "scanAll":
        if (S.adminDone) { runScan(CATS.map(c => c.id)); break; }
        sfx("pop");
        choiceBox(t("web.scope.title"), t("web.scope.text"), [
          [t("web.scope.mine"), C.mint, () => runScan(CATS.map(c => c.id))],
          [t("web.scope.all"), C.orange, async () => { await runScan(CATS.map(c => c.id)); adminScan(); }],
        ]);
        break;
      case "admin": adminScan(); break;
      case "rescan": if (cat) { if (["buildDeps", "gitRepos", "duplicates", "bigFiles", "installers", "squeeze"].includes(cat.id)) await invoke("invalidate_index"); runScan([cat.id]); } break;
      case "sqCancel": if (S.sq) { S.sq.ctl.abort(); sfx("error"); $("#sq-name") && ($("#sq-name").textContent = t("web.busy.stopping")); } break;
      case "cancel": if (S.busy) { S.busy.cancelled = true; S.busy.title = t("web.busy.stopping"); showBusy(); invoke("cancel_scan"); sfx("error"); } break;
      case "legal": sfx("pop"); Legal.open("terms"); break;
      case "share": sfx("pop"); share(); break;
      case "mute": S.muted = !S.muted; localStorage.setItem("suri.muted", S.muted ? "1" : "0"); Chiptune.setMuted(S.muted); renderSidebar(); break;
      case "refresh": sfx("pop"); await pruneMissing(); await refreshDisk(); render(); break;
      case "askEmpty": sfx("pop"); confirmBox(t("web.empty.ask_title"), t("web.empty.ask_text", bytes(S.trash)), t("web.empty.ask_ok"), emptyTrash); break;
      case "closeCele": sfx("pop"); document.querySelector("#cele")?.remove(); break;
      case "selRec": items(cat.id).forEach(i => i.recommended ? S.sel.add(i.id) : S.sel.delete(i.id)); sfx("coin"); renderList(); break;
      case "selAll": catItems(cat).forEach(i => S.sel.add(i.id)); sfx("pop"); renderList(); break;
      case "selNone": items(cat.id).forEach(i => S.sel.delete(i.id)); sfx("pop"); renderList(); break;
      case "askSqueeze": {
        const sel = sqVisible().filter(i => S.sel.has(i.id));
        sfx("pop");
        confirmBox(t("web.squeeze.ask_title", nItems(sel.length)), t("web.squeeze.ask_text", t(`web.squeeze.level.${S.sqLevel}`)), t("web.squeeze.ask_ok"), () => squeezeRun(sel));
        break;
      }
      case "askClean": {
        const sel = items(cat.id).filter(i => S.sel.has(i.id));
        sfx("pop");
        if (cat.id === "systemAreas") confirmBox(t("web.clean.sys_title"), t("web.clean.sys_text", nItems(sel.length), bytes(total(sel)), S.platform === "windows" ? "Windows" : "Ubuntu"), t("web.clean.sys_ok"), () => clean(cat.id));
        else confirmBox(t("web.clean.ask_title"), t("web.clean.ask_text", nItems(sel.length), bytes(total(sel))), t("web.clean.ask_ok"), () => clean(cat.id));
        break;
      }
      case "expandAll": { const walk = ns => ns.forEach(n => { if (n.children.length) { S.expanded.add(n.id); walk(n.children); } }); walk(buildTree(items(cat.id))); sfx("pop"); renderList(); break; }
      case "collapseAll": S.expanded = new Set(["__none__"]); sfx("pop"); renderList(); break;
      case "update": installUpdate(); break;
      case "checkUpdate": checkUpdate(true); break;
      case "autoUpdate": S.autoUpdate = tg.checked; localStorage.setItem("suri.autoUpdate", S.autoUpdate ? "1" : "0"); break;
      case "cleanmgr": invoke("open_folder", { path: "cleanmgr.exe" }); break;
      case "breathRescan": breathSample(); break;
      case "breathOthers": S.breathOthers = !S.breathOthers; sfx("pop"); renderBreath(); break;
      case "breathServices": S.breathServices = !S.breathServices; sfx("pop"); renderBreath(); break;
    }
  });

  document.addEventListener("change", e => {
    const sel = e.target.closest && e.target.closest("[data-lang]");
    if (sel) changeLang(sel.value);
  });

  document.addEventListener("mouseover", e => {
    const el = e.target.closest(".btn, .zone, .side-row");
    if (el && el !== document._lastHover) { document._lastHover = el; sfx("blip"); }
  });

  window.addEventListener("focus", async () => { if (!S.busy) { await pruneMissing(); await refreshDisk(); render(); } });

  // ───────── start ─────────
  async function start() {
    background();
    await I18n.init();
    localize();
    try { S.platform = await invoke("platform"); S.version = await invoke("app_version"); S.kind = await invoke("install_kind"); } catch (e) { console.error(e); }
    await refreshDisk();
    render();
    T.event.listen("suri-progress", ev => {
      if (!S.busy) return;
      S.busy.detail = msg(ev.payload.text);
      const p = ev.payload.progress;
      if (p != null) S.busy.progress = S.steps > 1 ? (S.busy.step + Math.min(1, Math.max(0, p))) / S.steps : p;
      showBusy();
    });
    await Legal.ensure();
    setTimeout(() => toast(t("web.music.tap")), 1200);
    setTimeout(() => checkUpdate(false), 4000);
    setInterval(() => checkUpdate(false), 6 * 3600 * 1000);
  }
  start();
})();
