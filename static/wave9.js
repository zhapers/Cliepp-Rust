"use strict";
/* Wave 9 frontend terintegrasi backend persis (rust/ROUTES.md):
   GET/POST /api/library/folders, PATCH/DELETE /api/library/folders/{fid},
   GET /api/library/search?q=&folder_id=&favorite=&trashed=&sort=&limit=&offset=,
   PUT /api/library/projects/{pid}/folder, POST .../favorite|trash|restore,
   PUT /api/library/projects/{pid}/clips/{cid}/folder, POST .../favorite|trash|restore,
   GET/PUT/DELETE /api/projects/{pid}/clips/{cid}/cut-ranges (tandai = PUT draft),
   POST .../cut-ranges/apply (terapkan), GET /api/projects/{pid}/waveform?n=&start=&end=.
   Fallback lokal (localStorage + PATCH cuts lama untuk undo sesi) HANYA
   bila backend gagal; status UI menyebut mode apa adanya. */
(() => {
  const $ = (s, r = document) => r.querySelector(s);
  const $$ = (s, r = document) => [...r.querySelectorAll(s)];
  const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
  const fmt = (t) => { t = Math.max(0, t || 0); return Math.floor(t / 60) + ":" + String(Math.floor(t % 60)).padStart(2, "0"); };
  async function req(path, opts = {}) {
    if (typeof api === "function") return api(path, opts);
    const r = await fetch(path, { method: opts.method || "GET", headers: opts.json !== undefined ? { "Content-Type": "application/json" } : undefined, body: opts.json !== undefined ? JSON.stringify(opts.json) : undefined });
    if (!r.ok) throw new Error(path + " " + r.status);
    return r.json().catch(() => ({}));
  }
  const route = () => {
    const m = location.hash.match(/^#\/p\/([a-z0-9]{6,16})(?:\/edit\/([a-z0-9]{6,16}))?/);
    return m ? { pid: m[1], cid: m[2] || "" } : { pid: "", cid: "" };
  };

  /* ---------- library state ----------
     meta clip: Map "pid:cid" -> {favorite, trashed, folder_id, effective_folder_id}
     meta project: Map pid -> {favorite, trashed, folder_id}
     Server = sumber kebenaran saat libRemote; localStorage cermin fallback. */
  const LS = "cliepp.wave9.library";
  let lib = { folders: [], fav: {}, trash: {}, assign: {}, favP: {}, trashP: {}, assignP: {} };
  try { lib = { ...lib, ...(JSON.parse(localStorage.getItem(LS) || "{}")) }; } catch {}
  let folders = Array.isArray(lib.folders) ? lib.folders : [];
  const meta = new Map(), projMeta = new Map();
  for (const k of new Set([...Object.keys(lib.fav), ...Object.keys(lib.trash), ...Object.keys(lib.assign)]))
    meta.set(k, { favorite: !!lib.fav[k], trashed: !!lib.trash[k], folder_id: lib.assign[k] || null, effective_folder_id: lib.assign[k] || null });
  for (const k of new Set([...Object.keys(lib.favP), ...Object.keys(lib.trashP), ...Object.keys(lib.assignP)]))
    projMeta.set(k, { favorite: !!lib.favP[k], trashed: !!lib.trashP[k], folder_id: lib.assignP[k] || null });
  let libRemote = false, libView = "all", libFolder = "", libQuery = "";
  let searchHits = null, searchProjects = null, searchTotals = null, recentOrder = null;
  const key = (cid) => route().pid + ":" + cid;
  const cm = (k) => meta.get(k) || { favorite: false, trashed: false, folder_id: null, effective_folder_id: null };
  const pm = (pid) => projMeta.get(pid) || { favorite: false, trashed: false, folder_id: null };
  function saveLib() {
    lib = { folders, fav: {}, trash: {}, assign: {}, favP: {}, trashP: {}, assignP: {} };
    for (const [k, m] of meta) { if (m.favorite) lib.fav[k] = 1; if (m.trashed) lib.trash[k] = 1; if (m.folder_id) lib.assign[k] = m.folder_id; }
    for (const [k, m] of projMeta) { if (m.favorite) lib.favP[k] = 1; if (m.trashed) lib.trashP[k] = 1; if (m.folder_id) lib.assignP[k] = m.folder_id; }
    try { localStorage.setItem(LS, JSON.stringify(lib)); } catch {}
  }
  function paintLibStatus() {
    const el = $(".w9-lib .w9-status");
    if (!el) return;
    let msg = libRemote
      ? "Library tersinkron ke server."
      : "Mode lokal: backend library gagal dihubungi, folder/favorit/sampah disimpan di perangkat ini.";
    if (libRemote && libQuery && searchTotals)
      msg += ` Hasil cari: ${searchTotals.clips} clip, ${searchTotals.projects} project.`;
    el.textContent = msg;
  }
  /* Panggilan mutasi: optimistis sudah diterapkan pemanggil; sukses =
     parsing balasan server, gagal = tetap lokal + status jujur. */
  async function libCall(path, opts, applyReply) {
    try {
      const reply = await req(path, opts);
      libRemote = true;
      if (applyReply) applyReply(reply || {});
      saveLib();
      return reply;
    } catch {
      libRemote = false; saveLib(); paintLibStatus(); applyFilter();
      return null;
    }
  }
  const applyClipReply = (k) => (r) => {
    const m = { ...cm(k) };
    if ("favorite" in r) m.favorite = !!r.favorite;
    if ("trashed_at" in r) m.trashed = !!r.trashed_at;
    if ("folder_id" in r) { m.folder_id = r.folder_id || null; m.effective_folder_id = r.folder_id || pm(k.split(":")[0]).folder_id || null; }
    meta.set(k, m); paintLibStatus(); applyFilter();
  };
  const applyProjReply = (pid) => (r) => {
    const m = { ...pm(pid) };
    if ("favorite" in r) m.favorite = !!r.favorite;
    if ("trashed_at" in r) m.trashed = !!r.trashed_at;
    if ("folder_id" in r) m.folder_id = r.folder_id || null;
    projMeta.set(pid, m); paintLibStatus(); applyFilter();
  };
  /* Search terpaginasi: limit maks 200 per koleksi di backend. */
  // Streaming per halaman: baris mentah tidak ditahan semua di memori,
  // pemanggil mengekstrak meta/kunci saja lewat onPage.
  async function fetchSearch(params, onPage) {
    let offset = 0, totalClips = 0, totalProjects = 0, seenClips = 0, seenProjects = 0;
    for (let page = 0; page < 50; page++) {
      const qs = new URLSearchParams({ ...params, limit: "200", offset: String(offset) });
      const d = await req("/api/library/search?" + qs);
      const clips = d.clips || [], projects = d.projects || [];
      seenClips += clips.length; seenProjects += projects.length;
      totalClips = d.total_clips ?? seenClips;
      totalProjects = d.total_projects ?? seenProjects;
      if (onPage) onPage(clips, projects);
      offset += 200;
      if (seenClips >= totalClips && seenProjects >= totalProjects) break;
      if (!clips.length && !projects.length) break;
    }
    return { totalClips, totalProjects };
  }
  async function loadFolders() {
    const d = await req("/api/library/folders");
    folders = (d.folders || []).map((f) => ({
      id: String(f.id), name: String(f.name),
      clip_count: f.clip_count, project_count: f.project_count,
    }));
  }
  async function loadLibRemote() {
    try {
      await loadFolders();
      meta.clear(); projMeta.clear();
      await fetchSearch({ q: "", trashed: "all", sort: "recent" }, (clips, projects) => {
        for (const c of clips)
          meta.set(c.project_id + ":" + c.id, {
            favorite: !!c.favorite, trashed: !!c.trashed_at,
            folder_id: c.folder_id || null,
            effective_folder_id: c.effective_folder_id || c.folder_id || null,
          });
        for (const p of projects)
          projMeta.set(p.id, { favorite: !!p.favorite, trashed: !!p.trashed_at, folder_id: p.folder_id || null });
      });
      libRemote = true; saveLib();
    } catch { libRemote = false; }
    paintLibStatus(); applyFilter();
  }
  let searchSeq = 0, searchTimer = 0;
  async function refreshSearch() {
    if (!libRemote && !libQuery) { searchHits = null; searchProjects = null; searchTotals = null; recentOrder = null; return; }
    const seq = ++searchSeq;
    const params = {
      q: libQuery,
      trashed: libView === "trash" ? "1" : "0",
      sort: libView === "recent" ? "recent" : "name",
    };
    if (libFolder) params.folder_id = libFolder;
    if (libView === "fav") params.favorite = "1";
    try {
      const hits = new Set(), hitProjects = new Set(), order = new Map();
      const d = await fetchSearch(params, (clips, projects) => {
        for (const c of clips) { const k = c.project_id + ":" + c.id; hits.add(k); if (!order.has(k)) order.set(k, order.size); }
        for (const p of projects) hitProjects.add(p.id);
      });
      if (seq !== searchSeq) return;
      libRemote = true;
      searchHits = hits;
      searchProjects = hitProjects;
      searchTotals = { clips: d.totalClips, projects: d.totalProjects };
      recentOrder = order;
    } catch {
      if (seq !== searchSeq) return;
      libRemote = false; searchHits = null; searchProjects = null; searchTotals = null; recentOrder = null;
    }
    paintLibStatus(); applyFilter();
  }
  const queueSearch = () => { clearTimeout(searchTimer); searchTimer = setTimeout(refreshSearch, 250); };

  function injectSearch() {
    const bar = $(".topbar");
    if (!bar || $(".w9-search", bar)) return;
    const input = document.createElement("input");
    input.className = "w9-search"; input.type = "search";
    input.placeholder = "Cari clip, project, kata di transkrip…";
    input.setAttribute("aria-label", "Cari clip, project, atau kata di transkrip");
    input.addEventListener("input", () => { libQuery = input.value.trim().toLowerCase(); applyFilter(); queueSearch(); });
    bar.insertBefore(input, $("#tb-mid", bar) || null);
  }

  function injectLibrary() {
    const box = $("#studio-clips");
    if (!box || $(".w9-lib", box)) { applyFilter(); return; }
    const nav = document.createElement("section");
    nav.className = "w9-lib"; nav.setAttribute("aria-label", "Library");
    nav.innerHTML = `<h3>Library</h3><div class="w9-nav" data-w9="views"></div>
      <h3>Folder</h3><div class="w9-nav" data-w9="folders"></div>
      <p class="w9-status" role="status"></p>`;
    box.prepend(nav);
    paintLib(); paintLibStatus();
  }
  let libSig = "";
  function paintLib() {
    const views = $('[data-w9="views"]'), foldersEl = $('[data-w9="folders"]');
    if (!views || !foldersEl) return;
    const sig = [libView, libFolder, libRemote, JSON.stringify(folders),
      JSON.stringify([...meta]), $$("#studio-clips [data-cid]").length].join("|");
    if (sig === libSig && views.innerHTML) return;
    libSig = sig;
    const cards = $$("#studio-clips [data-cid]");
    const n = (f) => cards.filter((c) => f(cm(key(c.dataset.cid)))).length;
    const defs = [["all", "Semua clip", n((m) => !m.trashed)],
      ["fav", "Favorit", n((m) => m.favorite && !m.trashed)],
      ["recent", "Terbaru", n((m) => !m.trashed)],
      ["trash", "Sampah", n((m) => m.trashed)]];
    views.innerHTML = defs.map(([v, label, c]) =>
      `<button type="button" data-view="${v}" class="${libView === v && !libFolder ? "on" : ""}" aria-pressed="${libView === v && !libFolder}">${label}<small>${c}</small></button>`).join("");
    foldersEl.innerHTML = folders.map((f) => {
      const count = libRemote && typeof f.clip_count === "number"
        ? f.clip_count : n((m) => m.effective_folder_id === f.id && !m.trashed);
      return `<div class="w9-folder-row"><button type="button" data-folder="${esc(f.id)}" class="${libFolder === f.id ? "on" : ""}" aria-pressed="${libFolder === f.id}">${esc(f.name)}<small>${count}</small></button><button type="button" class="w9-folder-act" data-renamefolder="${esc(f.id)}" aria-label="Ganti nama folder ${esc(f.name)}" title="Ganti nama">✎</button><button type="button" class="w9-folder-act" data-deletefolder="${esc(f.id)}" aria-label="Hapus folder ${esc(f.name)}" title="Hapus folder (clip tidak ikut terhapus)">×</button></div>`;
    }).join("") + `<button type="button" data-newfolder="1">+ Folder baru</button>`;
    views.onclick = (e) => {
      const b = e.target.closest("[data-view]"); if (!b) return;
      libView = b.dataset.view; libFolder = ""; paintLib(); applyFilter(); refreshSearch();
    };
    foldersEl.onclick = async (e) => {
      const askName = async (title, value) => typeof ask === "function"
        ? ask({ title, input: true, value: value || "", ok: "Simpan" }).catch(() => null)
        : prompt(title, value || "");
      if (e.target.closest("[data-newfolder]")) {
        const name = await askName("Folder baru");
        if (!name || !String(name).trim()) return;
        const clean = String(name).trim();
        const reply = await libCall("/api/library/folders", { method: "POST", json: { name: clean } });
        if (reply?.folder) folders.push({ id: String(reply.folder.id), name: String(reply.folder.name), clip_count: 0, project_count: 0 });
        else if (!reply) folders.push({ id: "f" + Date.now().toString(36), name: clean });
        saveLib(); paintLib(); applyFilter(); paintLibStatus();
        return;
      }
      const renameBtn = e.target.closest("[data-renamefolder]");
      if (renameBtn) {
        const f = folders.find((x) => x.id === renameBtn.dataset.renamefolder); if (!f) return;
        const name = await askName("Ganti nama folder", f.name);
        if (!name || !String(name).trim() || String(name).trim() === f.name) return;
        const clean = String(name).trim();
        const reply = await libCall(`/api/library/folders/${f.id}`, { method: "PATCH", json: { name: clean } });
        f.name = reply?.folder ? String(reply.folder.name) : clean;
        saveLib(); paintLib(); applyFilter(); paintLibStatus();
        return;
      }
      const deleteBtn = e.target.closest("[data-deletefolder]");
      if (deleteBtn) {
        const f = folders.find((x) => x.id === deleteBtn.dataset.deletefolder); if (!f) return;
        const ok = typeof ask === "function"
          ? await ask({ title: "Hapus folder", text: `Folder "${f.name}" dihapus; project/clip di dalamnya tidak ikut terhapus, hanya lepas dari folder.`, ok: "Hapus", danger: true }).catch(() => null)
          : confirm(`Hapus folder "${f.name}"? Clip tidak ikut terhapus.`);
        if (!ok) return;
        await libCall(`/api/library/folders/${f.id}`, { method: "DELETE" });
        folders = folders.filter((x) => x.id !== f.id);
        for (const m of meta.values()) {
          if (m.folder_id === f.id) m.folder_id = null;
          if (m.effective_folder_id === f.id) m.effective_folder_id = m.folder_id;
        }
        for (const m of projMeta.values()) if (m.folder_id === f.id) m.folder_id = null;
        if (libFolder === f.id) libFolder = "";
        saveLib(); paintLib(); applyFilter(); paintLibStatus(); refreshSearch();
        return;
      }
      const b = e.target.closest("[data-folder]");
      if (b) { libFolder = libFolder === b.dataset.folder ? "" : b.dataset.folder; paintLib(); applyFilter(); refreshSearch(); }
    };
  }
  const STAR = '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 1.5l2 4.1 4.5.7-3.3 3.1.8 4.5L8 11.8l-4 2.1.8-4.5L1.5 6.3 6 5.6z"/></svg>';
  function cardTools(card, getM, onFav, onTrash, onFolder) {
    let tools = $(".w9-card-tools", card);
    if (!tools) {
      tools = document.createElement("div"); tools.className = "w9-card-tools";
      tools.innerHTML = `<button type="button" data-w9fav aria-label="Favorit" title="Favorit">${STAR}</button>
        <select data-w9folder aria-label="Folder"></select>
        <button type="button" data-w9trash aria-label="Pindah ke sampah / pulihkan" title="Sampah / pulihkan"><svg aria-hidden="true"><use href="#bi-trash"/></svg></button>`;
      card.append(tools);
      tools.addEventListener("click", (e) => e.stopPropagation());
      $("[data-w9fav]", tools).onclick = onFav;
      $("[data-w9trash]", tools).onclick = onTrash;
      $("[data-w9folder]", tools).onchange = (e) => onFolder(e.target.value || null);
    }
    const m = getM();
    $("[data-w9fav]", tools).classList.toggle("on", !!m.favorite);
    $("[data-w9trash]", tools).classList.toggle("on", !!m.trashed);
    const sel = $("[data-w9folder]", tools);
    const want = `<option value="">Tanpa folder</option>` + folders.map((f) => `<option value="${esc(f.id)}">${esc(f.name)}</option>`).join("");
    if (sel.innerHTML !== want) sel.innerHTML = want;
    sel.value = m.effective_folder_id || m.folder_id || "";
    return tools;
  }
  function decorateCards() {
    const pid = route().pid;
    for (const card of $$("#studio-clips [data-cid]")) {
      const cid = card.dataset.cid, k = key(cid);
      cardTools(card, () => cm(k),
        () => {
          const m = { ...cm(k), favorite: !cm(k).favorite }; meta.set(k, m); saveLib(); paintLib(); applyFilter();
          libCall(`/api/library/projects/${pid}/clips/${cid}/favorite`,
            { method: "POST", json: { favorite: m.favorite } }, applyClipReply(k));
        },
        () => {
          const m = { ...cm(k), trashed: !cm(k).trashed }; meta.set(k, m); saveLib(); paintLib(); applyFilter();
          libCall(`/api/library/projects/${pid}/clips/${cid}/${m.trashed ? "trash" : "restore"}`,
            { method: "POST", json: {} }, applyClipReply(k));
        },
        (folderId) => {
          const m = { ...cm(k), folder_id: folderId, effective_folder_id: folderId || pm(pid).folder_id || null };
          meta.set(k, m); saveLib(); paintLib(); applyFilter();
          libCall(`/api/library/projects/${pid}/clips/${cid}/folder`,
            { method: "PUT", json: { folder_id: folderId } }, applyClipReply(k));
        });
    }
    for (const card of $$("[data-pid]")) {
      const ppid = card.dataset.pid;
      cardTools(card, () => pm(ppid),
        () => {
          const m = { ...pm(ppid), favorite: !pm(ppid).favorite }; projMeta.set(ppid, m); saveLib(); applyFilter();
          libCall(`/api/library/projects/${ppid}/favorite`,
            { method: "POST", json: { favorite: m.favorite } }, applyProjReply(ppid));
        },
        () => {
          const m = { ...pm(ppid), trashed: !pm(ppid).trashed }; projMeta.set(ppid, m); saveLib(); applyFilter();
          libCall(`/api/library/projects/${ppid}/${m.trashed ? "trash" : "restore"}`,
            { method: "POST", json: {} }, applyProjReply(ppid));
        },
        (folderId) => {
          const m = { ...pm(ppid), folder_id: folderId }; projMeta.set(ppid, m); saveLib(); applyFilter();
          libCall(`/api/library/projects/${ppid}/folder`,
            { method: "PUT", json: { folder_id: folderId } }, applyProjReply(ppid));
        });
    }
  }
  function applyFilter() {
    decorateCards();
    const cards = $$("#studio-clips [data-cid]");
    cards.forEach((card, i) => {
      const k = key(card.dataset.cid), m = cm(k);
      let show = libView === "trash" ? m.trashed : !m.trashed;
      if (libView === "fav" && !m.favorite) show = false;
      if (libFolder && m.effective_folder_id !== libFolder) show = false;
      if (libQuery) {
        if (searchHits) { if (!searchHits.has(k)) show = false; }
        else if (!card.textContent.toLowerCase().includes(libQuery)
          && !(wordCache.text || "").includes(libQuery)) show = false;
      }
      card.classList.toggle("w9-hide", !show);
      card.style.order = libView === "recent"
        ? String(recentOrder?.has(k) ? recentOrder.get(k) : cards.length - i) : "";
    });
    for (const p of $$("[data-pid]")) {
      let show = true;
      if (libQuery) {
        if (searchProjects) show = searchProjects.has(p.dataset.pid);
        else show = p.textContent.toLowerCase().includes(libQuery);
      }
      p.classList.toggle("w9-hide", !show);
    }
    paintLibCountsOnly();
  }
  let painting = false;
  function paintLibCountsOnly() { if (!painting && $('[data-w9="views"]')) { painting = true; paintLib(); painting = false; } }

  /* ---------- transcript + timeline strip ---------- */
  const wordCache = { id: "", words: [], clip: null, text: "" };
  let wordLimit = 600;
  let trOnUp = null, dragRaf = 0, dragIdx = -1;
  let pending = new Set(), anchor = -1, undoStack = [], appliedCuts = [], draftRanges = [], hasTimeline = false;
  const mergeRanges = (ranges) => {
    const out = [];
    for (const [a, b] of ranges.filter(([a, b]) => b > a).sort((x, y) => x[0] - y[0])) {
      const last = out[out.length - 1];
      if (last && a <= last[1]) last[1] = Math.max(last[1], b); else out.push([a, b]);
    }
    return out;
  };
  const inCuts = (w, cuts) => cuts.some(([a, b]) => w.s < b && w.e > a);
  const parseRanges = (list) => (Array.isArray(list) ? list : [])
    .map((r) => Array.isArray(r) ? [Number(r[0]), Number(r[1])] : [Number(r?.start), Number(r?.end)])
    .filter(([a, b]) => Number.isFinite(a) && Number.isFinite(b) && b > a);
  const cutRangesPath = () => { const { pid, cid } = route(); return `/api/projects/${pid}/clips/${cid}/cut-ranges`; };
  function adoptCutReply(d) {
    if (!d) return;
    draftRanges = parseRanges(d.draft);
    if (Array.isArray(d.cuts)) appliedCuts = mergeRanges(parseRanges(d.cuts));
    if ("has_timeline" in d) hasTimeline = !!d.has_timeline;
  }
  async function loadClipWords(pid, cid) {
    const id = pid + ":" + cid;
    if (wordCache.id === id) return wordCache;
    const [project, wordsData, cutData] = await Promise.all([
      req("/api/projects/" + pid),
      req("/api/projects/" + pid + "/words").catch(() => ({ words: [] })),
      req(`/api/projects/${pid}/clips/${cid}/cut-ranges`).catch(() => null),
    ]);
    const clip = (project.clips || []).find((c) => c.id === cid) || null;
    let words = (wordsData.words || []).filter((w) => clip && w.e > clip.start && w.s < clip.end);
    if (!words.length && clip?.words) { // fallback data lama per-clip
      const list = Object.values(clip.words).find(Array.isArray) || [];
      words = list.filter((w) => w.e > clip.start && w.s < clip.end);
    }
    wordLimit = 600;
    Object.assign(wordCache, { id, clip, words, text: words.map((w) => w.w || w.text || "").join(" ").toLowerCase() });
    appliedCuts = mergeRanges(parseRanges(clip?.cuts));
    draftRanges = []; hasTimeline = false;
    if (cutData) adoptCutReply(cutData); // draft/cuts server menang dari data project
    pending = new Set(words.map((w, i) => inCuts(w, draftRanges) ? i : -1).filter((i) => i >= 0));
    undoStack = [];
    return wordCache;
  }
  function paintWords() {
    const box = $(".w9-words"); if (!box) return;
    const { words } = wordCache;
    if (!words.length) { box.innerHTML = '<span class="hint">Belum ada transkrip di rentang klip ini. Jalankan analisis / caption otomatis dulu.</span>'; }
    else {
      let html = "", spk = null;
      words.slice(0, wordLimit).forEach((w, i) => {
        const sp = w.sp ?? w.speaker ?? 1;
        if (sp !== spk) { spk = sp; html += `<span class="spk s${Number(sp) % 2 ? 1 : 2}">PEMBICARA ${esc(sp)}</span>`; }
        const cls = pending.has(i) ? "sel" : inCuts(w, appliedCuts) ? "cut" : "";
        html += `<span class="w9-w ${cls}" data-w9i="${i}" tabindex="0" role="button" aria-pressed="${pending.has(i)}" title="${fmt(w.s - (wordCache.clip?.start || 0))} · klik: lompat+pilih · shift+klik: rentang · klik kanan: tandai potong">${esc(w.w || w.text || "")}</span> `;
      });
      if (words.length > wordLimit)
        html += `<button type="button" class="btn small" data-w9more="1">Tampilkan lagi (${words.length - wordLimit} kata)</button>`;
      box.innerHTML = html;
    }
    const n = pending.size;
    const mark = $("[data-w9mark]"); if (mark) { mark.disabled = !n; mark.textContent = n ? `Tandai potongan (${n} kata)` : "Tandai potongan"; }
    const apply = $("[data-w9apply]"); if (apply) apply.disabled = !n && !draftRanges.length;
    const undo = $("[data-w9undo]"); if (undo) undo.disabled = !undoStack.length;
    paintStrip();
  }
  function trStatus(msg) { const el = $(".w9-tr .w9-status"); if (el) el.textContent = msg; }
  const pendingRanges = () => mergeRanges([...pending].map((i) => wordCache.words[i]).filter(Boolean).map((w) => [w.s, w.e]));
  /* Tandai = PUT draft saja; belum memengaruhi export. */
  async function markDraft() {
    const ranges = pendingRanges();
    if (!ranges.length) return null;
    try {
      const d = await req(cutRangesPath(), { method: "PUT", json: { ranges } });
      adoptCutReply(d);
      return { remote: true, kept: d?.kept_seconds };
    } catch (e) {
      draftRanges = ranges; // fallback lokal, status pemanggil jujur
      return { remote: false, error: e };
    }
  }
  async function injectTranscript() {
    const right = $(".ed-right"), { pid, cid } = route();
    if (!right || !cid || $(".w9-tr", right)) return;
    const sec = document.createElement("details");
    sec.className = "w9-tr"; sec.dataset.w9key = pid + ":" + cid; sec.setAttribute("aria-label", "Transkrip, edit sama dengan potong");
    sec.innerHTML = `<summary>Transkrip — edit = potong</summary>
      <div class="w9-tr-body">
      <p class="hint">Klik kata untuk lompat ke detiknya. Pilih kata (shift+klik / seret / klik kanan), tandai dulu sebagai draft, lalu terapkan — kata tercoret tidak ikut export setelah diterapkan.</p>
      <div class="w9-words" aria-live="off">Memuat transkrip…</div>
      <div class="row"><button type="button" class="btn ghost small" data-w9mark disabled>Tandai potongan</button>
      <button type="button" class="btn primary small" data-w9apply disabled>Terapkan potongan</button>
      <button type="button" class="btn ghost small" data-w9undo disabled>Urungkan potongan</button>
      <button type="button" class="btn ghost small" data-w9clear>Batal pilihan</button>
      <button type="button" class="btn ghost small" data-w9cap>Caption otomatis</button></div>
      <p class="w9-status" role="status"></p></div>`;
    right.append(sec);
    try { await loadClipWords(pid, cid); } catch (e) { trStatus("Transkrip gagal dimuat: " + e.message); }
    if (!sec.isConnected) return;
    paintWords();
    if (draftRanges.length)
      trStatus(`Draft potongan tersimpan di server (${draftRanges.length} rentang) — belum diterapkan, belum memengaruhi export.`);
    else if (hasTimeline)
      trStatus("Klip ini memakai timeline: draft bisa ditandai, tapi terapkan ditolak server sampai timeline dihapus.");
    const wordsBox = $(".w9-words", sec);
    const pick = (i, extend) => {
      if (extend && anchor >= 0) { pending = new Set(); for (let j = Math.min(anchor, i); j <= Math.max(anchor, i); j++) pending.add(j); }
      else { anchor = i; pending.has(i) && pending.size === 1 ? pending.clear() : pending = new Set([i]); }
      paintWords();
    };
    wordsBox.addEventListener("click", (e) => {
      if (e.target.closest("[data-w9more]")) { wordLimit += 600; paintWords(); return; }
      const el = e.target.closest("[data-w9i]"); if (!el) return;
      const i = Number(el.dataset.w9i), w = wordCache.words[i];
      const video = $('video[data-el="video"]');
      if (video && w) video.currentTime = w.s;
      pick(i, e.shiftKey);
    });
    wordsBox.addEventListener("contextmenu", (e) => {
      const el = e.target.closest("[data-w9i]"); if (!el) return;
      e.preventDefault();
      const i = Number(el.dataset.w9i);
      pending.has(i) ? pending.delete(i) : pending.add(i); anchor = i; paintWords();
    });
    let dragging = false;
    wordsBox.addEventListener("pointerdown", (e) => { if (e.target.closest("[data-w9i]")) dragging = true; });
    wordsBox.addEventListener("pointerover", (e) => {
      const el = e.target.closest("[data-w9i]");
      if (dragging && el && anchor >= 0) {
        dragIdx = Number(el.dataset.w9i);
        if (!dragRaf) dragRaf = requestAnimationFrame(() => { dragRaf = 0; pick(dragIdx, true); });
      }
    });
    if (trOnUp) removeEventListener("pointerup", trOnUp);
    trOnUp = () => dragging = false;
    addEventListener("pointerup", trOnUp);
    $("[data-w9clear]", sec).onclick = async () => {
      pending.clear();
      if (draftRanges.length) {
        try { adoptCutReply(await req(cutRangesPath(), { method: "DELETE" })); trStatus("Pilihan dibatalkan, draft di server dibuang. Potongan terapan utuh."); }
        catch { draftRanges = []; trStatus("Pilihan dibatalkan lokal; backend gagal dihubungi, draft server belum tentu terbuang."); }
      }
      paintWords();
    };
    $("[data-w9cap]", sec).onclick = () => {
      const old = $('[data-el="wfill"]');
      if (old) { old.click(); trStatus("Caption otomatis dijalankan dari kontrol lama."); }
      else trStatus("Caption otomatis belum tersedia di tampilan ini; buka tab Kata.");
    };
    $("[data-w9mark]", sec).onclick = async () => {
      const marked = await markDraft();
      if (!marked) return;
      paintWords();
      trStatus(marked.remote
        ? `Draft tersimpan di server (${draftRanges.length} rentang) — belum diterapkan, belum memengaruhi export.`
        : "Mode lokal: backend cut-ranges gagal dihubungi, tanda hanya di sesi ini. Terapkan akan mencoba jalur lama.");
    };
    $("[data-w9apply]", sec).onclick = async () => {
      if (!pending.size && !draftRanges.length) return;
      const prev = appliedCuts.map((c) => [...c]);
      let marked = null;
      if (pending.size) marked = await markDraft(); // tandai dulu (PUT draft)
      if (marked && !marked.remote) {
        // Backend cut-ranges gagal: fallback PATCH cuts lama, status jujur.
        const next = mergeRanges([...appliedCuts, ...draftRanges]);
        try {
          await req(`/api/projects/${pid}/clips/${cid}`, { method: "PATCH", json: { cuts: next } });
          undoStack.push(prev); appliedCuts = next; draftRanges = []; pending.clear(); paintWords();
          trStatus("Backend cut-ranges gagal; potongan diterapkan lewat PATCH lama.");
        } catch (e) { trStatus("Gagal menerapkan potongan: " + e.message); }
        return;
      }
      try {
        const d = await req(cutRangesPath() + "/apply", { method: "POST", json: {} });
        adoptCutReply(d);
        undoStack.push(prev); pending.clear(); paintWords();
        const kept = typeof d?.kept_seconds === "number" ? fmt(d.kept_seconds)
          : fmt((wordCache.clip.end - wordCache.clip.start) - appliedCuts.reduce((s, [a, b]) => s + b - a, 0));
        trStatus(`Potongan diterapkan. Durasi akhir ±${kept}.` +
          (d?.removed_splits ? ` ${d.removed_splits} split di dalam potongan dibuang.` : "") +
          " Buka ulang klip agar timeline lama ikut sinkron.");
      } catch (e) {
        paintWords();
        trStatus("Gagal menerapkan potongan: " + e.message + " Draft tetap tersimpan.");
      }
    };
    $("[data-w9undo]", sec).onclick = async () => {
      const prev = undoStack[undoStack.length - 1]; if (!prev) return;
      // Undo sesi: backend cut-ranges tidak punya un-apply (apply menggabung),
      // jadi pulihkan cuts persis lewat PATCH lama.
      try {
        await req(`/api/projects/${pid}/clips/${cid}`, { method: "PATCH", json: { cuts: prev } });
        undoStack.pop(); appliedCuts = prev; pending.clear(); paintWords(); trStatus("Potongan diurungkan.");
      } catch (e) { trStatus("Gagal mengurungkan: " + e.message); }
    };
  }

  let peaks = null, peaksFor = "";
  async function loadPeaks(pid, cid) {
    if (peaksFor === pid + ":" + cid) return peaks;
    peaksFor = pid + ":" + cid; peaks = null;
    const clip = wordCache.clip;
    if (!clip) return peaks;
    const qs = new URLSearchParams({ n: "160", start: String(clip.start), end: String(clip.end) });
    try {
      const d = await req(`/api/projects/${pid}/waveform?` + qs);
      const a = d?.peaks;
      peaks = Array.isArray(a) && a.length ? a.map((v) => Math.min(1, Math.abs(Number(v) || 0))) : null;
    } catch { peaks = null; }
    return peaks;
  }
  function paintStrip() {
    const strip = $(".w9-tl"); if (!strip || !wordCache.clip) return;
    const { clip, words } = wordCache, len = Math.max(0.1, clip.end - clip.start);
    const pct = (t) => ((t - clip.start) / len * 100).toFixed(3) + "%";
    const wid = (a, b) => Math.max(0.4, (b - a) / len * 100).toFixed(3) + "%";
    let segs = "", cur = clip.start;
    for (const [a, b] of appliedCuts) {
      if (a > cur) segs += `<div class="w9-seg video" style="left:${pct(cur)};width:${wid(cur, a)}">${esc(clip.title || "video")}</div>`;
      segs += `<div class="w9-seg cutseg" style="left:${pct(Math.max(a, clip.start))};width:${wid(Math.max(a, clip.start), Math.min(b, clip.end))}">dipotong</div>`;
      cur = Math.max(cur, b);
    }
    if (cur < clip.end) segs += `<div class="w9-seg video" style="left:${pct(cur)};width:${wid(cur, clip.end)}">${esc(clip.title || "video")}</div>`;
    $('[data-w9lane="video"]', strip).innerHTML = segs + '<div class="w9-playhead"></div>';
    $('[data-w9lane="cap"]', strip).innerHTML = words.map((w, i) =>
      `<div class="w9-seg cap ${pending.has(i) ? "sel" : ""}" data-w9cap="${i}" style="left:${pct(w.s)};width:${wid(w.s, w.e)}" title="${esc(w.w || "")}">${esc(w.w || w.text || "")}</div>`).join("")
      + '<div class="w9-playhead"></div>';
    const bars = peaks || Array.from({ length: 110 }, (_, i) => 0.18 + Math.abs(Math.sin(i * 0.55)) * 0.7);
    $('[data-w9lane="wave"]', strip).innerHTML =
      `<div class="w9-wave">${bars.map((v) => `<i style="height:${Math.max(8, v * 100)}%"></i>`).join("")}</div><div class="w9-playhead"></div>`;
    $('[data-w9="tlmeta"]', strip).textContent =
      `Durasi akhir ${fmt(len - appliedCuts.reduce((s, [a, b]) => s + Math.max(0, Math.min(b, clip.end) - Math.max(a, clip.start)), 0))} · ${appliedCuts.length} potongan dibuang` + (peaks ? "" : " · waveform contoh (backend waveform gagal)");
    $('[data-w9="ruler"]', strip).innerHTML = [0, .25, .5, .75, 1].map((f) => `<span>${fmt(len * f)}</span>`).join("");
  }
  async function injectStrip() {
    const tl = $(".ed-tl"), { pid, cid } = route();
    if (!tl || !cid || $(".w9-tl", tl)) return;
    const sec = document.createElement("section");
    sec.className = "w9-tl"; sec.dataset.w9key = pid + ":" + cid; sec.setAttribute("aria-label", "Timeline kata");
    sec.innerHTML = `<div class="w9-tl-head"><b>Timeline</b><label>Zoom <input type="range" min="1" max="4" step="0.1" value="1" data-w9zoom aria-label="Zoom timeline kata"></label>
      <span>Potong di playhead <kbd>S</kbd></span><span class="grow"></span><span data-w9="tlmeta"></span></div>
      <div class="w9-tl-scroll"><div class="w9-tracks">
      <div class="w9-track-label">Video</div><div class="w9-lane" data-w9lane="video"></div>
      <div class="w9-track-label">Caption</div><div class="w9-lane small" data-w9lane="cap"></div>
      <div class="w9-track-label">Audio</div><div class="w9-lane small" data-w9lane="wave"></div>
      <div class="w9-ruler" data-w9="ruler"></div></div></div>`;
    tl.prepend(sec);
    try { await loadClipWords(pid, cid); await loadPeaks(pid, cid); } catch {}
    if (!sec.isConnected) return;
    paintStrip();
    $("[data-w9zoom]", sec).oninput = (e) => { $(".w9-tracks", sec).style.width = (Number(e.target.value) * 100) + "%"; };
    sec.addEventListener("click", (e) => {
      const lane = e.target.closest(".w9-lane"); if (!lane || !wordCache.clip) return;
      const r = lane.getBoundingClientRect(), f = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
      const video = $('video[data-el="video"]');
      if (video) video.currentTime = wordCache.clip.start + f * (wordCache.clip.end - wordCache.clip.start);
    });
  }
  let ticker = 0;
  function startTicker() {
    if (ticker) return;
    ticker = setInterval(() => {
      const video = $('video[data-el="video"]'), clip = wordCache.clip;
      if (!video || !clip) return;
      const f = Math.min(1, Math.max(0, (video.currentTime - clip.start) / Math.max(0.1, clip.end - clip.start)));
      for (const ph of $$(".w9-playhead")) ph.style.left = (f * 100) + "%";
      const now = wordCache.words.findIndex((w) => video.currentTime >= w.s && video.currentTime < w.e);
      $$(".w9-w").forEach((el, i) => el.classList.toggle("now", i === now));
      $$("[data-w9cap]").forEach((el, i) => el.classList.toggle("now", i === now));
    }, 200);
  }
  function stopTicker() { if (ticker) { clearInterval(ticker); ticker = 0; } }
  addEventListener("pointerup", () => { if (dragRaf) { cancelAnimationFrame(dragRaf); dragRaf = 0; } });

  /* ---------- mount watcher (view diganti router lama) ---------- */
  let queued = false;
  function scan() {
    if (queued) return; queued = true;
    requestAnimationFrame(() => {
      queued = false;
      const { pid, cid } = route(), k = pid + ":" + cid;
      for (const el of $$(".w9-tr,.w9-tl")) if (cid && el.dataset.w9key !== k) {
        if (el.classList.contains("w9-tr") && trOnUp) { removeEventListener("pointerup", trOnUp); trOnUp = null; }
        el.remove();
      }
      if (cid && $(".w9-tr")) startTicker(); else stopTicker();
      // injectStrip dimatikan: timeline lama (editor.js) dipakai, keputusan Sul 2027-01-01.
      injectSearch(); injectLibrary(); injectTranscript(); applyFilter();
    });
  }
  new MutationObserver(scan).observe(document.body, { childList: true, subtree: true });
  addEventListener("hashchange", () => {
    wordCache.id = ""; wordCache.words = []; wordCache.clip = null; wordCache.text = "";
    peaksFor = ""; peaks = null; pending = new Set(); undoStack = [];
    stopTicker(); scan();
  });
  loadLibRemote(); scan();
})();
