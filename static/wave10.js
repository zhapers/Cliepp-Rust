"use strict";
/* Wave 10 instant clip (opt-in, default mati).
   Kontrak backend:
     GET  /api/instant/status   -> {enabled,state,indicator_visible,hotkey,
       buffer_seconds,buffered_seconds,buffered_bytes,ram_cap_mb,
       cpu_cap_percent,dropped_segments,last_saved,error,capture_backend,
       encoder,settings:{...}}
     PUT  /api/instant/settings body settings penuh -> status
     POST /api/instant/start|stop|save -> status / hasil simpan
   Settings: enabled,tray,autostart,hotkey,buffer_seconds,ram_cap_mb,
     cpu_cap_percent,fps,bitrate_kbps,capture_system_audio,capture_mic,encoder.
   Injeksi: tombol nav data-settings="instant" + panel ke template pengaturan
   (handler nav generik views.js yang men-toggle panel), pill indikator fixed
   yang selalu terlihat selama armed/merekam, chip status di header.
   Poll 2 detik hanya saat panel terbuka atau indikator aktif; berhenti saat
   tab hidden. String sumber Bahasa Indonesia; data-i18n + kamus EN di bawah. */
(() => {
  const $ = (s, r = document) => r.querySelector(s);
  const esc = (s) => String(s ?? "").replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  const EN = (window.UI_LANG || document.documentElement.lang || "id") === "en";
  const I18N = {
    title: ["Instant Clip", "Instant Clip"],
    sub: ["Buffer layar berjalan di background; tekan hotkey untuk menyimpan detik terakhir jadi clip.",
      "A background screen buffer; press the hotkey to save the last seconds as a clip."],
    off: ["Mati", "Off"], armed: ["Siaga", "Armed"], recording: ["Merekam", "Recording"],
    saving: ["Menyimpan…", "Saving…"], error: ["Error", "Error"], unknown: ["Tidak diketahui", "Unknown"],
    optin: ["Aktifkan Instant Clip", "Enable Instant Clip"],
    optinHint: ["Opt-in: mati secara bawaan. Selama aktif, layar terus direkam ke buffer di RAM dan indikator rekam selalu terlihat — tidak bisa disembunyikan.",
      "Opt-in: off by default. While active, your screen is continuously recorded into a RAM buffer and the recording indicator stays visible — it cannot be hidden."],
    warnTitle: ["Perekam background — baca dulu", "Background recorder — read first"],
    warn1: ["Saat aktif, Cliepp merekam layar (dan audio yang dipilih) terus-menerus ke buffer, juga saat jendela tidak fokus. Clip hanya ditulis ke disk saat kamu menekan hotkey / tombol simpan.",
      "While active, Cliepp continuously records the screen (and chosen audio) into a buffer, even when the window is unfocused. A clip is only written to disk when you press the hotkey / save button."],
    warn2: ["Tray dan autostart adalah pilihan terpisah di bawah, keduanya mati secara bawaan. Autostart membuat Cliepp ikut menyala saat Windows login; tray membuat app tetap berjalan di system tray saat jendela ditutup.",
      "Tray and autostart are separate choices below, both off by default. Autostart launches Cliepp when Windows logs in; tray keeps the app running in the system tray when the window is closed."],
    warn3: ["Matikan toggle di atas lalu Simpan untuk menghentikan perekaman background sepenuhnya.",
      "Turn the toggle above off and Save to stop background recording completely."],
    hotkey: ["Hotkey simpan clip", "Save-clip hotkey"],
    hotkeyHint: ["Klik “Rekam tombol”, lalu tekan kombinasi tombol. Esc untuk batal.",
      "Click “Capture key”, then press a key combination. Esc to cancel."],
    capture: ["Rekam tombol", "Capture key"], capturing: ["Tekan tombol…", "Press a key…"],
    buffer: ["Panjang buffer", "Buffer length"], seconds: ["detik", "sec"],
    ram: ["Batas RAM buffer", "Buffer RAM cap"], cpu: ["Batas CPU", "CPU cap"],
    fps: ["FPS tangkapan", "Capture FPS"], bitrate: ["Bitrate video", "Video bitrate"],
    encoder: ["Encoder", "Encoder"],
    encAuto: ["Otomatis (disarankan)", "Automatic (recommended)"],
    encNvenc: ["NVENC (NVIDIA)", "NVENC (NVIDIA)"], encQsv: ["Quick Sync (Intel)", "Quick Sync (Intel)"],
    encAmf: ["AMF (AMD)", "AMF (AMD)"], encX264: ["libx264 (CPU)", "libx264 (CPU)"],
    sysAudio: ["Audio sistem", "System audio"],
    sysAudioHint: ["Ikut merekam suara dari speaker/headphone.", "Also record sound from speakers/headphones."],
    mic: ["Mikrofon", "Microphone"],
    micHint: ["Ikut merekam suara mikrofon. Mati secara bawaan.", "Also record your microphone. Off by default."],
    tray: ["Jalan di system tray", "Run in system tray"],
    trayHint: ["App tetap berjalan (dan buffer tetap merekam) saat jendela ditutup. Hanya bila kamu centang sendiri.",
      "The app keeps running (and the buffer keeps recording) when the window is closed. Only if you check this yourself."],
    autostart: ["Mulai saat Windows login", "Start at Windows login"],
    autostartHint: ["Cliepp menyala otomatis tiap login Windows. Hanya bila kamu centang sendiri; bisa dimatikan lagi di sini.",
      "Cliepp launches automatically at every Windows login. Only if you check this yourself; you can turn it off here again."],
    save: ["Simpan pengaturan", "Save settings"], start: ["Mulai", "Start"],
    stop: ["Berhenti", "Stop"], saveClip: ["Simpan clip sekarang", "Save clip now"],
    dirty: ["Ada perubahan belum disimpan", "Unsaved changes"],
    stState: ["Status", "State"], stBuffered: ["Buffer terisi", "Buffered"],
    stDropped: ["Segmen terbuang", "Dropped segments"], stBackend: ["Backend tangkapan", "Capture backend"],
    stEncoder: ["Encoder aktif", "Active encoder"], stCaps: ["Batas RAM / CPU", "RAM / CPU caps"],
    stHotkey: ["Hotkey aktif", "Active hotkey"], stLast: ["Clip terakhir disimpan", "Last saved clip"],
    stError: ["Error terakhir", "Last error"], none: ["—", "—"],
    msgSaved: ["Pengaturan Instant Clip tersimpan.", "Instant Clip settings saved."],
    msgStarted: ["Instant Clip mulai merekam buffer.", "Instant Clip started buffering."],
    msgStopped: ["Instant Clip berhenti.", "Instant Clip stopped."],
    msgClip: ["Clip disimpan", "Clip saved"],
    msgEnableFirst: ["Aktifkan toggle Instant Clip lalu Simpan dulu sebelum Mulai.",
      "Enable the Instant Clip toggle and Save before starting."],
    msgBadNum: ["Periksa angka: buffer 5–600 detik, RAM 64–8192 MB, CPU 1–100%, FPS 1–120, bitrate 500–50000 kbps.",
      "Check the numbers: buffer 5–600 sec, RAM 64–8192 MB, CPU 1–100%, FPS 1–120, bitrate 500–50000 kbps."],
    msgNoHotkey: ["Hotkey tidak boleh kosong.", "The hotkey must not be empty."],
    msgFail: ["Gagal menghubungi backend Instant Clip", "Could not reach the Instant Clip backend"],
    pillOpen: ["Buka pengaturan Instant Clip", "Open Instant Clip settings"],
    bufferedOf: ["dari", "of"],
  };
  const t = (k) => (I18N[k] ? I18N[k][EN ? 1 : 0] : k);
  const ta = (k) => ` data-i18n="${k}"`;

  async function req(path, opts = {}) {
    if (typeof api === "function") return api(path, opts);
    const r = await fetch(path, {
      method: opts.method || "GET",
      headers: opts.json !== undefined ? { "Content-Type": "application/json" } : undefined,
      body: opts.json !== undefined ? JSON.stringify(opts.json) : undefined,
    });
    const data = await r.json().catch(() => ({}));
    if (!r.ok) throw new Error((data && (data.detail || data.error)) || path + " " + r.status);
    return data;
  }

  const DEFAULTS = {
    enabled: false, tray: false, autostart: false, hotkey: "F8",
    buffer_seconds: 60, ram_cap_mb: 512, cpu_cap_percent: 25, fps: 30,
    bitrate_kbps: 8000, capture_system_audio: true, capture_mic: false,
    encoder: "auto",
  };
  let status = null;                 // status terakhir dari backend
  let settings = { ...DEFAULTS };    // settings terakhir dari backend (utuh)
  let dirty = false, busy = false, loaded = false;
  let panel = null, pill = null, chip = null, timer = null;
  let lastPillLabel = "";

  const stateOf = (s) => String((s && s.state) || "").toLowerCase();
  const isRecording = (s) => /record|buffering|captur/.test(stateOf(s));
  const isError = (s) => stateOf(s) === "error" || !!(s && s.error && !isRecording(s) && !(s && s.enabled));
  const isArmed = (s) => !!s && !isRecording(s) && (s.enabled || /armed|ready|idle|standby|paused/.test(stateOf(s)));
  const indicatorOn = (s) => !!s && (isRecording(s) || isArmed(s) || s.indicator_visible === true);
  const stateLabel = (s) => {
    if (!s) return t("unknown");
    if (isRecording(s)) return t("recording");
    if (stateOf(s) === "saving") return t("saving");
    if (isError(s)) return t("error");
    if (isArmed(s)) return t("armed");
    return t("off");
  };
  const stateClass = (s) => isRecording(s) ? "is-recording" : isError(s) ? "is-error" : isArmed(s) ? "is-armed" : "";
  const fmtSec = (v) => {
    v = Math.max(0, Number(v) || 0);
    if (v >= 60) return Math.floor(v / 60) + ":" + String(Math.floor(v % 60)).padStart(2, "0");
    return Math.floor(v) + (EN ? "s" : " dtk");
  };
  const fmtBytes = (v) => {
    v = Number(v) || 0;
    if (v >= 1073741824) return (v / 1073741824).toFixed(2) + " GB";
    if (v >= 1048576) return (v / 1048576).toFixed(1) + " MB";
    if (v >= 1024) return (v / 1024).toFixed(0) + " KB";
    return v + " B";
  };
  const lastSavedText = (v) => {
    if (!v) return "";
    if (typeof v === "string") return v;
    return String(v.path || v.file || v.filename || v.name || JSON.stringify(v));
  };

  /* ---------- pill indikator + chip header ---------- */
  function openPanel() {
    let tries = 0;
    const attempt = () => {
      const btn = document.querySelector('.settings-nav [data-settings="instant"]');
      if (btn) { btn.click(); btn.focus(); return; }
      if (++tries < 30) setTimeout(attempt, 100);
    };
    if (!document.querySelector(".settings-nav")) location.hash = "#/models";
    attempt();
  }
  function buildChrome() {
    if (!pill) {
      pill = document.createElement("button");
      pill.type = "button";
      pill.className = "w10-pill";
      pill.hidden = true;
      pill.innerHTML = '<span class="w10-dot" aria-hidden="true"></span>' +
        '<span data-w10="pillLabel"></span><span class="w10-pill-sub" data-w10="pillSub" aria-hidden="true"></span>';
      pill.setAttribute("aria-label", t("pillOpen"));
      pill.title = t("pillOpen");
      pill.addEventListener("click", openPanel);
      document.body.appendChild(pill);
    }
    if (!chip) {
      const right = $("#tb-right");
      if (right) {
        chip = document.createElement("button");
        chip.type = "button";
        chip.className = "w10-chip";
        chip.hidden = true;
        chip.innerHTML = '<span class="w10-dot" aria-hidden="true"></span>' +
          '<span data-w10="chipLabel"></span><span class="w10-chip-sub" data-w10="chipSub"></span>';
        chip.setAttribute("aria-label", t("pillOpen"));
        chip.title = t("pillOpen");
        chip.addEventListener("click", openPanel);
        right.insertBefore(chip, $("#model-chip", right) || null);
      }
    }
  }
  function paintChrome() {
    buildChrome();
    const on = indicatorOn(status);
    const cls = stateClass(status);
    const label = on ? (isRecording(status) ? "REC" : t("title")) : "";
    const sub = on && status
      ? stateLabel(status) + " · " + fmtSec(status.buffered_seconds) + " / " + fmtSec(status.buffer_seconds || settings.buffer_seconds)
      : "";
    for (const el of [pill, chip]) {
      if (!el) continue;
      el.hidden = !on;
      el.classList.toggle("is-recording", cls === "is-recording");
      el.classList.toggle("is-armed", cls === "is-armed");
      el.classList.toggle("is-error", cls === "is-error");
    }
    if (pill) {
      $("[data-w10=pillLabel]", pill).textContent = label;
      $("[data-w10=pillSub]", pill).textContent = sub;
      const aria = t("title") + ": " + stateLabel(status) + ". " + t("pillOpen");
      if (aria !== lastPillLabel) { pill.setAttribute("aria-label", aria); lastPillLabel = aria; }
    }
    if (chip) {
      $("[data-w10=chipLabel]", chip).textContent = label;
      $("[data-w10=chipSub]", chip).textContent = on ? "· " + fmtSec(status && status.buffered_seconds) : "";
    }
  }

  /* ---------- panel ---------- */
  let uid = 0;
  function panelHtml() {
    const p = "w10-" + (++uid) + "-";
    const num = (key, label, unit, min, max, step) =>
      `<div class="field"><label for="${p}${key}"${ta(label)}>${esc(t(label))}</label>` +
      `<span class="w10-unit"><input class="input" id="${p}${key}" data-w10="${key}" type="number" ` +
      `min="${min}" max="${max}" step="${step || 1}" inputmode="numeric"><em>${esc(t(unit) === unit ? unit : t(unit))}</em></span></div>`;
    const toggle = (key, label, hint) =>
      `<label class="w10-toggle" for="${p}${key}"><span class="w10-toggle-txt">` +
      `<b${ta(label)}>${esc(t(label))}</b><span class="hint"${ta(hint)}>${esc(t(hint))}</span></span>` +
      `<input class="sw" type="checkbox" id="${p}${key}" data-w10="${key}"></label>`;
    const stat = (key, label, wide) =>
      `<div class="w10-stat${wide ? " w10-wide" : ""}"><span${ta(label)}>${esc(t(label))}</span>` +
      `<b data-w10-stat="${key}">${esc(t("none"))}</b></div>`;
    return `
      <div class="w10-head">
        <div><h2 class="panel-t"${ta("title")}>${esc(t("title"))}</h2>
        <p class="hint" style="margin:0"${ta("sub")}>${esc(t("sub"))}</p></div>
        <span class="grow"></span>
        <span class="w10-state" data-w10="stateBadge" role="status"><span class="w10-dot" aria-hidden="true"></span><span data-w10="stateText">${esc(t("unknown"))}</span></span>
      </div>
      <label class="w10-optin" for="${p}enabled">
        <span class="w10-optin-txt"><b${ta("optin")}>${esc(t("optin"))}</b>
        <span class="hint"${ta("optinHint")}>${esc(t("optinHint"))}</span></span>
        <input class="sw w10-sw-lg" type="checkbox" id="${p}enabled" data-w10="enabled">
      </label>
      <div class="w10-warn" role="note">
        <b${ta("warnTitle")}>${esc(t("warnTitle"))}</b>
        <p${ta("warn1")}>${esc(t("warn1"))}</p>
        <ul><li${ta("warn2")}>${esc(t("warn2"))}</li><li${ta("warn3")}>${esc(t("warn3"))}</li></ul>
      </div>
      <div class="w10-grid">
        <div class="field w10-wide"><label for="${p}hotkey"${ta("hotkey")}>${esc(t("hotkey"))}</label>
          <div class="w10-hotkey-row">
            <input class="input mono" id="${p}hotkey" data-w10="hotkey" type="text" spellcheck="false"
              autocomplete="off" placeholder="F8" aria-describedby="${p}hotkey-hint">
            <button class="btn" type="button" data-w10="capture" aria-pressed="false"${ta("capture")}>${esc(t("capture"))}</button>
          </div>
          <span class="hint" id="${p}hotkey-hint"${ta("hotkeyHint")}>${esc(t("hotkeyHint"))}</span>
        </div>
        ${num("buffer_seconds", "buffer", "seconds", 5, 600)}
        ${num("ram_cap_mb", "ram", "MB", 64, 8192, 16)}
        ${num("cpu_cap_percent", "cpu", "%", 1, 100)}
        ${num("fps", "fps", "fps", 1, 120)}
        ${num("bitrate_kbps", "bitrate", "kbps", 500, 50000, 100)}
        <div class="field"><label for="${p}encoder"${ta("encoder")}>${esc(t("encoder"))}</label>
          <select class="input" id="${p}encoder" data-w10="encoder">
            <option value="auto"${ta("encAuto")}>${esc(t("encAuto"))}</option>
            <option value="nvenc"${ta("encNvenc")}>${esc(t("encNvenc"))}</option>
            <option value="qsv"${ta("encQsv")}>${esc(t("encQsv"))}</option>
            <option value="amf"${ta("encAmf")}>${esc(t("encAmf"))}</option>
            <option value="libx264"${ta("encX264")}>${esc(t("encX264"))}</option>
          </select>
        </div>
      </div>
      <div class="w10-toggles">
        ${toggle("capture_system_audio", "sysAudio", "sysAudioHint")}
        ${toggle("capture_mic", "mic", "micHint")}
        ${toggle("tray", "tray", "trayHint")}
        ${toggle("autostart", "autostart", "autostartHint")}
      </div>
      <div class="w10-actions">
        <button class="btn primary" type="button" data-w10="save"${ta("save")}>${esc(t("save"))}</button>
        <button class="btn" type="button" data-w10="start"${ta("start")}>${esc(t("start"))}</button>
        <button class="btn" type="button" data-w10="stop"${ta("stop")}>${esc(t("stop"))}</button>
        <button class="btn w10-saveclip" type="button" data-w10="saveClip"${ta("saveClip")}>${esc(t("saveClip"))}</button>
        <span class="w10-dirty" data-w10="dirty" hidden${ta("dirty")}>${esc(t("dirty"))}</span>
      </div>
      <p class="msg" data-w10="msg" role="status" aria-live="polite"></p>
      <div class="w10-stats" aria-label="${esc(t("title"))}">
        ${stat("state", "stState")}${stat("buffered", "stBuffered")}${stat("dropped", "stDropped")}
        ${stat("backend", "stBackend")}${stat("encoder", "stEncoder")}${stat("caps", "stCaps")}
        ${stat("hotkey", "stHotkey")}${stat("last", "stLast", true)}${stat("error", "stError", true)}
      </div>`;
  }

  const f = (key) => panel && panel.querySelector(`[data-w10="${key}"]`);
  function say(ok, text) {
    const m = f("msg");
    if (!m) return;
    m.textContent = text || "";
    m.className = "msg" + (ok === true ? " ok" : ok === false ? " bad" : "");
  }
  function fillForm() {
    if (!panel) return;
    for (const k of ["enabled", "tray", "autostart", "capture_system_audio", "capture_mic"])
      if (f(k)) f(k).checked = !!settings[k];
    for (const k of ["buffer_seconds", "ram_cap_mb", "cpu_cap_percent", "fps", "bitrate_kbps"])
      if (f(k)) f(k).value = settings[k] ?? DEFAULTS[k];
    if (f("hotkey")) f("hotkey").value = settings.hotkey || DEFAULTS.hotkey;
    const enc = f("encoder");
    if (enc) {
      const v = String(settings.encoder || "auto");
      if (![...enc.options].some((o) => o.value === v)) enc.add(new Option(v, v));
      enc.value = v;
    }
    dirty = false;
    paintButtons();
  }
  function paintPanel() {
    if (!panel || !panel.isConnected) return;
    const s = status || {};
    const badge = f("stateBadge");
    if (badge) {
      badge.className = "w10-state " + stateClass(status);
      f("stateText").textContent = stateLabel(status);
    }
    const set = (k, v, cls) => {
      const el = panel.querySelector(`[data-w10-stat="${k}"]`);
      if (el) { el.textContent = v || t("none"); el.className = cls || ""; }
    };
    set("state", stateLabel(status));
    set("buffered", status
      ? fmtSec(s.buffered_seconds) + " " + t("bufferedOf") + " " + fmtSec(s.buffer_seconds || settings.buffer_seconds) +
        " · " + fmtBytes(s.buffered_bytes)
      : "");
    set("dropped", status ? String(s.dropped_segments ?? 0) : "");
    set("backend", s.capture_backend || "");
    set("encoder", s.encoder || settings.encoder || "");
    set("caps", status ? (s.ram_cap_mb ?? settings.ram_cap_mb) + " MB / " + (s.cpu_cap_percent ?? settings.cpu_cap_percent) + "%" : "");
    set("hotkey", s.hotkey || settings.hotkey || "");
    set("last", lastSavedText(s.last_saved), "w10-path");
    set("error", s.error ? String(s.error) : "", s.error ? "w10-err-txt" : "");
    paintButtons();
  }
  function paintButtons() {
    if (!panel) return;
    const rec = isRecording(status), armed = isArmed(status);
    const enabledForm = f("enabled") ? f("enabled").checked : !!settings.enabled;
    if (f("save")) f("save").disabled = busy;
    if (f("start")) f("start").disabled = busy || rec || !enabledForm;
    if (f("stop")) f("stop").disabled = busy || !(rec || armed);
    if (f("saveClip")) f("saveClip").disabled = busy || !(rec || (armed && (status?.buffered_seconds || 0) > 0));
    if (f("dirty")) f("dirty").hidden = !dirty;
  }

  function collect() {
    const num = (k) => Math.round(Number(f(k).value));
    const out = {
      ...settings,
      enabled: f("enabled").checked, tray: f("tray").checked,
      autostart: f("autostart").checked,
      capture_system_audio: f("capture_system_audio").checked,
      capture_mic: f("capture_mic").checked,
      hotkey: f("hotkey").value.trim(),
      buffer_seconds: num("buffer_seconds"), ram_cap_mb: num("ram_cap_mb"),
      cpu_cap_percent: num("cpu_cap_percent"), fps: num("fps"),
      bitrate_kbps: num("bitrate_kbps"), encoder: f("encoder").value,
    };
    const range = (v, lo, hi) => Number.isFinite(v) && v >= lo && v <= hi;
    if (!out.hotkey) { say(false, t("msgNoHotkey")); f("hotkey").focus(); return null; }
    if (!range(out.buffer_seconds, 5, 600) || !range(out.ram_cap_mb, 64, 8192) ||
        !range(out.cpu_cap_percent, 1, 100) || !range(out.fps, 1, 120) ||
        !range(out.bitrate_kbps, 500, 50000)) { say(false, t("msgBadNum")); return null; }
    return out;
  }

  async function act(kind) {
    if (busy) return;
    busy = true; paintButtons();
    try {
      let reply;
      if (kind === "save") {
        const body = collect();
        if (!body) return;
        reply = await req("/api/instant/settings", { method: "PUT", json: body });
        dirty = false;
        applyStatus(reply, true);
        say(true, t("msgSaved"));
      } else if (kind === "start") {
        if (!settings.enabled && !dirty) { say(false, t("msgEnableFirst")); return; }
        if (dirty) { // simpan dulu supaya Mulai memakai pengaturan di layar
          const body = collect();
          if (!body) return;
          applyStatus(await req("/api/instant/settings", { method: "PUT", json: body }), true);
          dirty = false;
        }
        reply = await req("/api/instant/start", { method: "POST" });
        applyStatus(reply, !dirty);
        say(true, t("msgStarted"));
      } else if (kind === "stop") {
        reply = await req("/api/instant/stop", { method: "POST" });
        applyStatus(reply, !dirty);
        say(true, t("msgStopped"));
      } else if (kind === "saveClip") {
        reply = await req("/api/instant/save", { method: "POST" });
        const saved = lastSavedText(reply && (reply.last_saved || reply.path || reply.file || reply.saved));
        if (reply && (reply.state !== undefined || reply.settings)) applyStatus(reply, !dirty);
        else if (saved && status) { status.last_saved = saved; paintPanel(); }
        say(true, t("msgClip") + (saved ? ": " + saved : "."));
        fetchStatus();
      }
    } catch (e) {
      say(false, t("msgFail") + ": " + (e && e.message ? e.message : e));
    } finally {
      busy = false; paintButtons(); updatePoll();
    }
  }

  function wirePanel() {
    panel.addEventListener("input", (e) => {
      if (e.target.closest("[data-w10]")) { dirty = true; paintButtons(); }
    });
    panel.addEventListener("change", (e) => {
      if (e.target.closest("[data-w10]")) { dirty = true; paintButtons(); }
    });
    f("save").addEventListener("click", () => act("save"));
    f("start").addEventListener("click", () => act("start"));
    f("stop").addEventListener("click", () => act("stop"));
    f("saveClip").addEventListener("click", () => act("saveClip"));
    // tangkap hotkey: klik Rekam tombol lalu tekan kombinasi
    const capBtn = f("capture"), hot = f("hotkey");
    let listening = false;
    const stopListen = () => {
      listening = false;
      capBtn.setAttribute("aria-pressed", "false");
      capBtn.textContent = t("capture");
      document.removeEventListener("keydown", onKey, true);
    };
    const onKey = (e) => {
      e.preventDefault(); e.stopPropagation();
      if (e.key === "Escape") { stopListen(); capBtn.focus(); return; }
      if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) return;
      const parts = [];
      if (e.ctrlKey) parts.push("Ctrl");
      if (e.altKey) parts.push("Alt");
      if (e.shiftKey) parts.push("Shift");
      if (e.metaKey) parts.push("Win");
      let key = e.key.length === 1 ? e.key.toUpperCase() : e.key;
      if (key === " ") key = "Space";
      parts.push(key);
      hot.value = parts.join("+");
      dirty = true; paintButtons();
      stopListen(); hot.focus();
    };
    capBtn.addEventListener("click", () => {
      if (listening) { stopListen(); return; }
      listening = true;
      capBtn.setAttribute("aria-pressed", "true");
      capBtn.textContent = t("capturing");
      document.addEventListener("keydown", onKey, true);
    });
  }

  /* ---------- injeksi ke template pengaturan (di-clone tiap dibuka) ---------- */
  function inject() {
    if (!document.querySelector(".settings-nav:not(:has([data-settings=instant]))")) {
      if (panel && !panel.isConnected) panel = null;
      return;
    }
    document.querySelectorAll(".settings-nav").forEach((nav) => {
      if (nav.querySelector('[data-settings="instant"]')) return;
      const btn = document.createElement("button");
      btn.type = "button";
      btn.dataset.settings = "instant";
      btn.setAttribute("data-i18n", "title");
      btn.textContent = t("title");
      const before = nav.querySelector('[data-settings="update"]');
      nav.insertBefore(btn, before || null);

      const root = nav.closest(".settings-content") || nav.parentElement;
      const host = root && (root.querySelector(".set-grid") || root.querySelector(".settings-scroll"));
      if (host) {
        panel = document.createElement("section");
        panel.className = "stack models w10-panel";
        panel.dataset.settingsPanel = "instant";
        panel.hidden = true;
        panel.setAttribute("aria-label", t("title"));
        panel.innerHTML = panelHtml();
        host.appendChild(panel);
        wirePanel();
        fillForm();
        paintPanel();
      }
      nav.addEventListener("click", (e) => {
        const b = e.target.closest("[data-settings]");
        if (!b) return;
        // handler generik views.js men-toggle hidden panel; cek sesudahnya
        requestAnimationFrame(() => {
          if (b.dataset.settings === "instant") fetchStatus().then(updatePoll);
          else updatePoll();
        });
      });
    });
    if (panel && !panel.isConnected) panel = null;
  }

  /* ---------- status + polling ---------- */
  function applyStatus(s, fill) {
    if (s && typeof s === "object") {
      status = { ...(status || {}), ...s };
      if (s.settings && typeof s.settings === "object")
        settings = { ...DEFAULTS, ...settings, ...s.settings };
      else if (s.enabled !== undefined && !loaded)
        settings = { ...settings, enabled: !!s.enabled };
      loaded = true;
    }
    paintChrome();
    if (fill && !dirty) fillForm();
    paintPanel();
  }
  let fetching = false;
  async function fetchStatus() {
    if (fetching) return;
    fetching = true;
    try {
      applyStatus(await req("/api/instant/status"), !dirty);
    } catch (e) {
      if (panelVisible()) say(false, t("msgFail") + ": " + (e && e.message ? e.message : e));
      paintChrome(); paintPanel();
    } finally { fetching = false; }
  }
  const panelVisible = () => !!(panel && panel.isConnected && !panel.hidden);
  function updatePoll() {
    const want = !document.hidden && (panelVisible() || indicatorOn(status));
    if (want && !timer) {
      timer = setInterval(async () => {
        if (document.hidden) return;
        await fetchStatus();
        updatePoll(); // berhenti sendiri bila mati + panel tertutup
      }, 2000);
    } else if (!want && timer) {
      clearInterval(timer); timer = null;
    }
  }
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) { if (timer) { clearInterval(timer); timer = null; } return; }
    if (panelVisible() || indicatorOn(status)) fetchStatus().then(updatePoll);
  });

  function boot() {
    buildChrome();
    inject();
    new MutationObserver(() => inject()).observe(document.body, { childList: true, subtree: true });
    fetchStatus().then(updatePoll); // sekali di awal: tahu indikator aktif atau tidak
  }
  if (document.body) boot();
  else document.addEventListener("DOMContentLoaded", boot);
})();
