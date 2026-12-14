(() => {
  const $ = (id) => document.getElementById(id);

  const state = {
    apiBase: "",
    backendOffline: false,
    status: null,
    config: null,
    engineDetails: null,
    wasEngineInstalling: false,
    gateway: null,
    tunnelEditVersion: 0,
    selectedKeyId: null,
    showSnippetKey: false,
    qrPairingUrl: "",
    presets: [],
    selectedPresetId: null,
    configDirty: false,
    lastSavedAt: "",
    busyPower: false,
    activeView: "overview",
    advisorReport: null,
    advisorCat: "all",
    advisorShowAll: false,
    hfHighlightQuant: "",
    localModels: [],
    libraryLoaded: false,
    deleteTarget: null,
    hfResults: [],
    hfSelectedRepo: null,
    hfRepoData: null,
    hfLoadedOnce: false,
    downloads: [],
    sawActiveDownload: false,
    prevCompletedIds: new Set(),
    logRaw: "",
    logFilter: "all",
    logQuery: "",
    autoScroll: true,
    snippetLang: "curl",
    chatMessages: [],
    chatBackend: "",
    cloudGPU: null,
    benchAbort: null,
    benchRunning: false,
    clientTps: null,
    clientPrefill: null,
    sse: null,
    sseConnected: false,
    offlineStreak: 0,
    autoWakeTried: false,
    lastLogMod: 0,
    lastLogSize: -1,
    mmprojExplicitOff: false,
    chatImages: [],
    chatPinnedToBottom: true,
    cmdOpen: false,
    videoData: null,
    videoTab: "create",
    videoMode: "t2v",
    videoAspect: "16:9",
    videoQuality: "fast",
    videoDuration: 3,
    videoSelectedPackId: "",
    videoInitDataUrl: "",
    videoEndDataUrl: "",
    videoCurrentFile: "",
    videoWasGenerating: false,
    videoLastGalleryCount: -1,
    videoLastStage: "",
    videoWasEngineInstalling: false,
    videoLastFetchAt: 0,
    videoPollInFlight: false,
    videoQueueingPack: "",
    appUpdateData: null,
    appUpdateModalWasState: "",
    cmdIndex: 0,
    cmdItems: []
  };

  const BENCH_PROMPTS = {
    speed: "Explain how Mixture-of-Experts (MoE) routing makes large AI models faster than dense transformers. Keep it concise with 4 bullet points.",
    reason: "A bat and a ball cost $1.10 in total. The bat costs $1.00 more than the ball. Then a second identical ball is added with a 20% discount on the second ball only. What is the exact total for the bat and both balls? Show brief steps.",
    code: "Write a clean, idiomatic TypeScript class implementing a fixed-capacity ring buffer with O(1) push and iteration, plus brief time/space complexity notes.",
    creative: "Create a focused, practical 4-hour deep-work study schedule for learning GPU computing, including short break intervals."
  };

  /* ---------- Utilities ---------- */
  function toast(msg) {
    const el = $("toast");
    el.textContent = msg;
    el.classList.add("show");
    clearTimeout(toast._t);
    toast._t = setTimeout(() => el.classList.remove("show"), 2600);
  }

  function escHtml(str) {
    return String(str == null ? "" : str).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  }

  function fmtUptime(sec) {
    if (sec == null || sec < 0) return "";
    sec = Math.floor(sec);
    const h = Math.floor(sec / 3600);
    const m = Math.floor((sec % 3600) / 60);
    const s = sec % 60;
    if (h > 0) return `${h}h ${String(m).padStart(2, "0")}m`;
    if (m > 0) return `${m}m ${String(s).padStart(2, "0")}s`;
    return `${s}s`;
  }

  function fmtEta(sec) {
    if (!sec || sec <= 0) return "—";
    if (sec >= 3600) return `${Math.floor(sec / 3600)}h ${Math.floor((sec % 3600) / 60)}m`;
    if (sec >= 60) return `${Math.floor(sec / 60)}m ${sec % 60}s`;
    return `${sec}s`;
  }

  function fmtInt(n) { return n == null ? "0" : Number(n).toLocaleString(); }

  function fmtCtxShort(n) {
    const v = Number(n || 0);
    if (!v || v <= 0) return "";
    if (v >= 1048576) {
      const m = v / 1048576;
      return (Math.abs(m - Math.round(m)) < 0.04 ? Math.round(m) : m.toFixed(1)) + "M";
    }
    if (v >= 1000000) return (v / 1000000).toFixed(1).replace(/\.0$/, "") + "M";
    if (v >= 1024) {
      const k = v / 1024;
      return (Math.abs(k - Math.round(k)) < 0.04 ? Math.round(k) : Math.round(v / 1000)) + "K";
    }
    return String(v);
  }

  function fmtCompact(n) {
    const v = Number(n || 0);
    if (v >= 1e6) return (v / 1e6).toFixed(1) + "M";
    if (v >= 1e3) return (v / 1e3).toFixed(1) + "k";
    return String(v);
  }

  function fmtBytes(b) {
    const v = Number(b || 0);
    if (v >= 1073741824) return (v / 1073741824).toFixed(2) + " GB";
    if (v >= 1048576) return (v / 1048576).toFixed(1) + " MB";
    if (v >= 1024) return (v / 1024).toFixed(0) + " KB";
    return v + " B";
  }

  function shortGpuName(name) {
    if (!name) return "CPU Only";
    return name.replace(/^NVIDIA\s+GeForce\s+/i, "").replace(/\s+GPU$/i, "");
  }

  function setText(el, val) {
    if (!el) return;
    const s = String(val == null ? "" : val);
    if (el.textContent !== s) el.textContent = s;
  }

  function setAttr(el, name, value) {
    if (el.getAttribute(name) !== value) el.setAttribute(name, value);
  }

  function setHtml(el, html) {
    if (!el) return;
    const s = String(html == null ? "" : html);
    if (el._prevHtml !== s) {
      el._prevHtml = s;
      el.innerHTML = s;
    }
  }

  function toArr(v) { return Array.isArray(v) ? v : (v ? [v] : []); }

  function copyText(text, label) {
    if (!text) return;
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(text).then(() => toast(label || "Copied")).catch(() => fallbackCopy(text, label));
    } else {
      fallbackCopy(text, label);
    }
  }

  function fallbackCopy(text, label) {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    try { document.execCommand("copy"); toast(label || "Copied"); } catch {}
    ta.remove();
  }

  /* ---------- Self-Healing Backend Transport (Multi-Port Failover + Auto-Wake) ---------- */
  const BACKEND_PORTS = [18765, 18766, 18767, 27121, 27122];

  async function probePort(port) {
    const ctrl = new AbortController();
    const timer = setTimeout(() => ctrl.abort(), 700);
    try {
      const r = await fetch(`http://127.0.0.1:${port}/api/ping`, { cache: "no-store", signal: ctrl.signal });
      if (!r.ok) return null;
      const j = await r.json();
      if (j && j.ok && (j.app === "forgellama-studio" || j.app === "forge-launcher")) {
        return `http://127.0.0.1:${port}`;
      }
    } catch {}
    finally { clearTimeout(timer); }
    return null;
  }

  async function discoverLiveBackend() {
    const results = await Promise.all(BACKEND_PORTS.map(probePort));
    const found = results.find(Boolean);
    if (found) {
      const curOrigin = window.location.origin;
      state.apiBase = (found === curOrigin) ? "" : found;
      state.backendOffline = false;
      if ($("connDot")) $("connDot").classList.remove("offline");
      return true;
    }
    return false;
  }

  async function wakeBackendService() {
    try {
      const ifr = document.createElement("iframe");
      ifr.style.display = "none";
      ifr.src = "forgellama://wake";
      document.body.appendChild(ifr);
      setTimeout(() => ifr.remove(), 2000);
    } catch {}
    for (let i = 0; i < 8; i++) {
      await new Promise((res) => setTimeout(res, 450));
      if (await discoverLiveBackend()) return true;
    }
    return false;
  }

  async function apiFetch(path, opts, allowWake) {
    const url = (state.apiBase || "") + path;
    try {
      const resp = await fetch(url, opts);
      state.backendOffline = false;
      return resp;
    } catch (err) {
      if (await discoverLiveBackend()) {
        return fetch((state.apiBase || "") + path, opts);
      }
      if (allowWake) {
        toast("Reconnecting to ForgeLlama Studio service…");
        if (await wakeBackendService()) {
          toast("Reconnected to ForgeLlama Studio");
          return fetch((state.apiBase || "") + path, opts);
        }
      }
      state.backendOffline = true;
      throw err;
    }
  }

  /* ---------- Persistent Zero-Flicker SVG Sparklines ---------- */
  function ensureSparkNodes(svgEl) {
    if (svgEl._sparkNodes) return svgEl._sparkNodes;
    const ns = "http://www.w3.org/2000/svg";
    const gid = `g_${svgEl.id || Math.random().toString(36).slice(2)}`;
    const defs = document.createElementNS(ns, "defs");
    const grad = document.createElementNS(ns, "linearGradient");
    grad.setAttribute("id", gid);
    grad.setAttribute("x1", "0");
    grad.setAttribute("y1", "0");
    grad.setAttribute("x2", "0");
    grad.setAttribute("y2", "1");
    const stop1 = document.createElementNS(ns, "stop");
    stop1.setAttribute("offset", "0%");
    stop1.setAttribute("stop-opacity", "0.28");
    const stop2 = document.createElementNS(ns, "stop");
    stop2.setAttribute("offset", "100%");
    stop2.setAttribute("stop-opacity", "0.0");
    grad.appendChild(stop1);
    grad.appendChild(stop2);
    defs.appendChild(grad);

    const idleLine = document.createElementNS(ns, "line");
    idleLine.setAttribute("x1", "0");
    idleLine.setAttribute("y1", "28");
    idleLine.setAttribute("x2", "96");
    idleLine.setAttribute("y2", "28");
    idleLine.setAttribute("stroke", "rgba(255,255,255,0.08)");
    idleLine.setAttribute("stroke-width", "1");
    idleLine.setAttribute("stroke-dasharray", "2 3");

    const area = document.createElementNS(ns, "polygon");
    area.setAttribute("fill", `url(#${gid})`);
    const line = document.createElementNS(ns, "polyline");
    line.setAttribute("fill", "none");
    line.setAttribute("stroke-width", "1.6");
    line.setAttribute("stroke-linejoin", "round");
    line.setAttribute("stroke-linecap", "round");
    const dot = document.createElementNS(ns, "circle");
    dot.setAttribute("r", "2.2");

    svgEl.textContent = "";
    svgEl.appendChild(defs);
    svgEl.appendChild(idleLine);
    svgEl.appendChild(area);
    svgEl.appendChild(line);
    svgEl.appendChild(dot);

    const nodes = { stop1, stop2, idleLine, area, line, dot, prevKey: "" };
    svgEl._sparkNodes = nodes;
    return nodes;
  }

  function renderSparkline(svgEl, rawValues, strokeColor, maxFixed) {
    if (!svgEl) return;
    const nodes = ensureSparkNodes(svgEl);
    const vals = toArr(rawValues).map(Number).filter((v) => !isNaN(v));
    const w = 96, h = 32, pad = 2;
    if (vals.length < 2) {
      if (nodes.prevKey !== "idle") {
        nodes.prevKey = "idle";
        nodes.idleLine.style.display = "";
        nodes.area.style.display = "none";
        nodes.line.style.display = "none";
        nodes.dot.style.display = "none";
      }
      return;
    }
    const peak = maxFixed != null ? maxFixed : Math.max(1, ...vals) * 1.12;
    const step = w / Math.max(1, vals.length - 1);
    const pts = vals.map((v, i) => {
      const clamped = Math.max(0, Math.min(peak, v));
      const x = (i * step).toFixed(1);
      const y = (h - pad - (clamped / peak) * (h - pad * 2)).toFixed(1);
      return `${x},${y}`;
    });
    const ptsStr = pts.join(" ");
    const key = `${strokeColor}|${ptsStr}`;
    if (nodes.prevKey === key) return;
    nodes.prevKey = key;

    const lastPt = pts[pts.length - 1].split(",");
    nodes.idleLine.style.display = "none";
    nodes.area.style.display = "";
    nodes.line.style.display = "";
    nodes.dot.style.display = "";
    nodes.stop1.setAttribute("stop-color", strokeColor);
    nodes.stop2.setAttribute("stop-color", strokeColor);
    nodes.area.setAttribute("points", `0,${h} ${ptsStr} ${w},${h}`);
    nodes.line.setAttribute("points", ptsStr);
    nodes.line.setAttribute("stroke", strokeColor);
    nodes.dot.setAttribute("cx", lastPt[0]);
    nodes.dot.setAttribute("cy", lastPt[1]);
    nodes.dot.setAttribute("fill", strokeColor);
  }

  /* ---------- 3-Step System Readiness Card ---------- */
  function updateReadinessCard(s, effectiveStatus) {
    const eng = s.engine || {};
    const doc = eng.doctor || {};
    const engineOK = !!s.serverExists && !doc.missingCudart;
    const modelCount = state.localModels.filter((m) => m.kind === "model").length;
    const modelsOK = modelCount > 0;
    const serverOK = effectiveStatus === "ready" || effectiveStatus === "generating";

    const dEng = $("rcDotEngine");
    const vEng = $("rcValEngine");
    if (engineOK) {
      setAttr(dEng, "class", "rc-dot ok");
      setText(vEng, doc.installedBuild ? `${(s.gpuBackend || "cpu").toUpperCase()} ${doc.installedBuild}` : "Ready");
    } else if (doc.missingCudart) {
      setAttr(dEng, "class", "rc-dot warn");
      setText(vEng, "Fix cudart");
    } else {
      setAttr(dEng, "class", "rc-dot warn");
      setText(vEng, "Install");
    }

    const dMod = $("rcDotModels");
    const vMod = $("rcValModels");
    if (modelsOK) {
      setAttr(dMod, "class", "rc-dot ok");
      setText(vMod, `${modelCount} ready`);
    } else if (!state.libraryLoaded) {
      setAttr(dMod, "class", "rc-dot");
      setText(vMod, "Checking…");
    } else {
      setAttr(dMod, "class", "rc-dot warn");
      setText(vMod, "Get model");
    }
    setAttr($("rcStepModels"), "data-goto", modelsOK ? "local" : "advisor");

    const dSrv = $("rcDotServer");
    const vSrv = $("rcValServer");
    if (effectiveStatus === "generating") {
      setAttr(dSrv, "class", "rc-dot live");
      setText(vSrv, "Writing…");
    } else if (serverOK) {
      setAttr(dSrv, "class", "rc-dot ok");
      setText(vSrv, s.model || "Online");
    } else if (effectiveStatus === "loading") {
      setAttr(dSrv, "class", "rc-dot warn");
      setText(vSrv, `${s.loadProgress || 0}%`);
    } else {
      setAttr(dSrv, "class", "rc-dot");
      setText(vSrv, "Standby");
    }

    const overall = $("rcOverall");
    if (engineOK && modelsOK && serverOK) {
      setText(overall, "Ready");
      setAttr(overall, "class", "rc-pill ok");
    } else if (engineOK && !state.libraryLoaded) {
      setText(overall, "Checking");
      setAttr(overall, "class", "rc-pill");
    } else if (!engineOK || !modelsOK) {
      setText(overall, "Setup");
      setAttr(overall, "class", "rc-pill warn");
    } else {
      setText(overall, "Standby");
      setAttr(overall, "class", "rc-pill");
    }
  }

  /* ---------- Status Rendering ---------- */
  function applyStatus(s) {
    state.status = s;
    $("connDot").classList.toggle("offline", false);

    const effectiveStatus = (state.benchRunning && state.chatBackend === "local" && (s.status === "ready" || s.status === "generating"))
      ? "generating"
      : (s.status || "stopped");

    setAttr(document.body, "data-state", effectiveStatus);
    const backendTag = (s.gpuBackend || "cpu").toUpperCase();
    const engInfo = s.engine || {};
    const docInfo = engInfo.doctor || {};

    // Auto-sync cfgExe whenever backend updates serverPath (e.g. after managed engine install)
    const nowInst = !!(engInfo && engInfo.installing);
    if (state.wasEngineInstalling && !nowInst) {
      loadConfig({ preserveDirty: true });
      if (state.activeView === "engine") loadEngineStatus();
    }
    state.wasEngineInstalling = nowInst;
    if (!state.configDirty && s.serverPath && $("cfgExe") && $("cfgExe").value !== s.serverPath) {
      $("cfgExe").value = s.serverPath;
      updatePathBadges(!!s.serverExists, !(state.config && state.config.modelDirExists === false));
    }
    const buildBadge = $("buildBadge");
    const shortBuild = docInfo.installedBuild || (s.buildInfo ? s.buildInfo.split("-")[0] : "");
    const buildTxt = shortBuild
      ? `${shortBuild} · ${backendTag}`
      : `llama-server · :${s.port || 9931}`;
    setText(buildBadge, docInfo.missingCudart
      ? `${buildTxt} · ⚠ cudart`
      : (engInfo.updateAvailable && engInfo.latestTag ? `${buildTxt} · ↑ ${engInfo.latestTag}` : buildTxt));
    buildBadge.classList.toggle("has-issue", !!docInfo.missingCudart || !s.serverExists);
    buildBadge.classList.toggle("has-update", !docInfo.missingCudart && !!engInfo.updateAvailable);

    const engDot = $("engSubDot");
    if (engDot) {
      const showDot = !s.serverExists || !!docInfo.missingCudart || !!engInfo.updateAvailable || !!engInfo.installing;
      engDot.classList.toggle("hidden", !showDot);
      engDot.classList.toggle("warn", !s.serverExists || !!docInfo.missingCudart);
    }

    const gwSum = s.gateway || null;
    const cloudDot = $("dotCloudLive");
    if (cloudDot) {
      const cloudLive = !!(gwSum && (gwSum.tunnelState === "online" || gwSum.bindLan));
      cloudDot.classList.toggle("hidden", !cloudLive);
    }
    const remoteEndpoint = s.cloudGPU?.active
      ? (s.cloudGPU.state === "ready" ? `http://127.0.0.1:${s.cloudGPU.profile.localPort}/v1` : "")
      : (s.endpoint || `http://127.0.0.1:${s.port || 9931}/v1`);
    const ep = (gwSum && gwSum.tunnelState === "online" && gwSum.publicUrl)
      ? `${gwSum.publicUrl.replace(/\/+$/, "")}/v1`
      : remoteEndpoint;
    $("btnCopyEndpoint").disabled = !ep;
    setText($("endpointText"), ep ? ep.replace(/^https?:\/\//, "") : "Cloud GPU offline");
    setAttr($("endpointText"), "data-full", ep);

    // Active download indicators
    const dl = s.downloads || { activeCount: 0, speedMBps: 0, progressPct: 0 };
    const dlActive = dl.activeCount > 0;
    if (state.sawActiveDownload && !dlActive) pollDownloads();
    state.sawActiveDownload = dlActive;
    $("hdrDlPill").classList.toggle("hidden", !dlActive);
    $("badgeNavDl").classList.toggle("hidden", !dlActive);
    if (dlActive) {
      const spd = dl.speedMBps > 0 ? ` · ${Number(dl.speedMBps).toFixed(1)} MB/s` : "";
      setText($("hdrDlText"), `↓ ${Math.round(dl.progressPct || 0)}%${spd}`);
      setText($("badgeNavDl"), String(dl.activeCount));
    }

    const titles = { stopped: "Local offline", loading: "Loading model", ready: "Local ready", generating: "Local generating", error: "Local error" };
    setText($("statusTitle"), titles[effectiveStatus] || titles.stopped);

    const metaBits = [];
    if (s.pid) metaBits.push(`PID ${s.pid}`);
    if (s.uptimeSec != null && effectiveStatus !== "stopped" && effectiveStatus !== "error") {
      metaBits.push(`Up ${fmtUptime(s.uptimeSec)}`);
    }
    setText($("uptimeInline"), metaBits.join(" · "));

    const pills = [];
    const activePresetObj = state.presets.find((p) => p.id === (s.activePreset || state.selectedPresetId));
    if (s.model) pills.push(`<span class="spec-pill mono">${escHtml(s.model)}</span>`);
    if (s.quantization) pills.push(`<span class="spec-pill">${escHtml(s.quantization)}</span>`);
    else if (activePresetObj && activePresetObj.badge) pills.push(`<span class="spec-pill">${escHtml(activePresetObj.badge)}</span>`);
    const ctxVal = s.context || s.configuredContext;
    const modelMax = s.modelMaxContext || (activePresetObj && activePresetObj.maxContext) || 0;
    if (ctxVal) {
      const ctxLabel = (modelMax && modelMax > ctxVal)
        ? `${fmtInt(ctxVal)} / ${fmtCtxShort(modelMax)} max ctx`
        : `${fmtInt(ctxVal)} context`;
      pills.push(`<span class="spec-pill mono">${ctxLabel}</span>`);
    }
    if (s.siliconArch && s.siliconArch !== "x86_64") {
      pills.push(`<span class="spec-pill cap">${escHtml(s.siliconArch)}</span>`);
    }
    if (effectiveStatus === "ready" || effectiveStatus === "generating") {
      const m = s.modalities || {};
      if (m.vision) pills.push(`<span class="spec-pill cap">Vision</span>`);
      if (m.video) pills.push(`<span class="spec-pill cap">Video</span>`);
      if (m.tools) pills.push(`<span class="spec-pill cap">Tool Use</span>`);
      if (m.reasoning) pills.push(`<span class="spec-pill cap">Reasoning</span>`);
    } else if (activePresetObj) {
      if (activePresetObj.sizeGB) pills.push(`<span class="spec-pill mono">${activePresetObj.sizeGB} GB</span>`);
      if (activePresetObj.vision) pills.push(`<span class="spec-pill cap">Multimodal</span>`);
    }
    setHtml($("specPills"), pills.join(""));
    $("modelDetails").classList.toggle("hidden", !pills.length && !metaBits.length);

    const running = effectiveStatus === "ready" || effectiveStatus === "generating" || effectiveStatus === "loading";
    const btnPower = $("btnPower");
    btnPower.toggleAttribute("disabled", state.busyPower);
    if (!running) {
      btnPower.classList.toggle("stop", false);
      setText($("btnPowerLabel"), "Start");
      setHtml($("btnPowerIcon"), `<polygon points="6 3 20 12 6 21 6 3" fill="currentColor" stroke="none"/>`);
    } else {
      btnPower.classList.toggle("stop", true);
      setText($("btnPowerLabel"), effectiveStatus === "loading" ? "Cancel" : "Stop");
      setHtml($("btnPowerIcon"), `<rect x="5" y="5" width="14" height="14" rx="2" fill="currentColor" stroke="none"/>`);
    }

    const btnRestart = $("btnRestart");
    btnRestart.classList.toggle("hidden", !running);
    btnRestart.toggleAttribute("disabled", state.busyPower);
    btnRestart.classList.toggle("highlight", !!s.pendingRestart);
    setText($("btnRestartLabel"), s.pendingRestart ? "Restart & Apply" : "Restart");
    if (s.cloudGPU) renderCloudGPU(s.cloudGPU);
    else renderChatWorkspace();

    // Staged loading bar
    const loadStrip = $("loadStrip");
    loadStrip.classList.toggle("hidden", effectiveStatus !== "loading");
    if (effectiveStatus === "loading") {
      const pct = Math.max(6, Math.min(100, s.loadProgress || 8));
      setText($("loadStage"), s.loadStage || "Loading");
      setText($("loadMsg"), s.loadMessage || "Preparing runtime…");
      setText($("loadPct"), `${pct}%`);
      $("loadBarFill").style.width = `${pct}%`;
      [...$("loadSteps").children].forEach((sp) => {
        const min = Number(sp.dataset.min || 0);
        sp.classList.toggle("done", pct >= min + 14 || pct === 100);
        sp.classList.toggle("active", pct >= min && pct < min + 14 && pct < 100);
      });
    }

    updateReadinessCard(s, effectiveStatus);
    renderAlertStrip(s, effectiveStatus);
    renderEngineStrip(s);
    if (state.activeView === "config") updateSaveStatePill();
    const vid = s.video || {};
    const dotVid = $("dotVideoLive");
    if (dotVid) dotVid.classList.toggle("hidden", !(vid.generating || vid.engineInstalling));
    if (state.activeView === "video") {
      const llmPauseRow = $("vidPauseLlmRow");
      const llmLive = effectiveStatus === "ready" || effectiveStatus === "generating" || effectiveStatus === "loading";
      if (llmPauseRow) llmPauseRow.classList.toggle("hidden", !llmLive);

      const transitionFinished =
        (state.videoWasGenerating && !vid.generating) ||
        (state.videoWasEngineInstalling && !vid.engineInstalling) ||
        vid.galleryCount !== state.videoLastGalleryCount ||
        (vid.stage && vid.stage !== state.videoLastStage);

      const now = Date.now();
      if (transitionFinished || ((vid.generating || vid.engineInstalling) && now - state.videoLastFetchAt > 450)) {
        if (!state.videoPollInFlight || transitionFinished) {
          state.videoLastStage = vid.stage || "";
          loadVideoStatus();
        }
      }
    } else {
      state.videoLastStage = vid.stage || "";
    }
    state.videoWasEngineInstalling = !!vid.engineInstalling;

    // Version badges & In-App Self-Updater state
    const appVer = s.appVersion || s.version || "2.3.1";
    const verLabel = `v${appVer}`;
    const verPill = $("appVerPill");
    const sbVerTxt = $("sbAppVerText");
    const sbUpdTag = $("sbAppUpdTag");
    const engUpdBtn = $("btnEngAppUpdate");
    const upd = s.appUpdate || {};
    const uState = upd.state || "idle";
    if (verPill) {
      verPill.classList.toggle("has-update", !!upd.updateAvailable && uState !== "ready_to_restart");
      verPill.classList.toggle("ready-restart", uState === "ready_to_restart");
      if (uState === "ready_to_restart") {
        setText(verPill, `↻ v${upd.latestVersion || appVer}`);
        verPill.title = "Update ready — click to Restart & Apply";
      } else if (uState === "downloading" || uState === "verifying") {
        setText(verPill, `↓ ${Math.round(upd.progressPct || 0)}%`);
        verPill.title = upd.stage || "Updating ForgeLlama Studio…";
      } else if (upd.updateAvailable && upd.latestVersion) {
        setText(verPill, `v${appVer} ↑`);
        verPill.title = `Update v${upd.latestVersion} available — click to install`;
      } else {
        setText(verPill, verLabel);
        verPill.title = `ForgeLlama Studio ${verLabel} — click to check for updates`;
      }
    }
    if (sbVerTxt) setText(sbVerTxt, verLabel);
    if (sbUpdTag) {
      sbUpdTag.classList.toggle("has-update", !!upd.updateAvailable && uState !== "ready_to_restart");
      sbUpdTag.classList.toggle("ready-restart", uState === "ready_to_restart");
      if (uState === "ready_to_restart") setText(sbUpdTag, "Restart Now");
      else if (uState === "downloading" || uState === "verifying") setText(sbUpdTag, `↓ ${Math.round(upd.progressPct || 0)}%`);
      else if (upd.updateAvailable && upd.latestVersion) setText(sbUpdTag, `↑ v${upd.latestVersion}`);
      else if (upd.latestVersion) setText(sbUpdTag, "Up to date");
      else setText(sbUpdTag, "Updates");
    }
    if (engUpdBtn) {
      if (uState === "ready_to_restart") setText(engUpdBtn, "↻ Restart to Update");
      else if (upd.updateAvailable && upd.latestVersion) setText(engUpdBtn, `↑ Update to v${upd.latestVersion}`);
      else setText(engUpdBtn, `Updates (${verLabel})`);
    }
    const updModal = $("appUpdateModal");
    if (updModal && !updModal.classList.contains("hidden")) {
      const interesting = uState === "downloading" || uState === "verifying" || state.appUpdateModalWasState !== uState;
      if (interesting) loadAppUpdateStatus(false);
    }
    state.appUpdateModalWasState = uState;

    const speed = s.tokensPerSec || state.clientTps;
    const showSpeed = speed > 0 && (effectiveStatus === "ready" || effectiveStatus === "generating");
    $("compactSpeed").classList.toggle("hidden", !showSpeed);
    if (showSpeed) setText($("compactSpeed"), `${Number(speed).toFixed(1)} tok/s`);
    if (!$("shell").classList.contains("metrics-hidden")) renderMetrics(s, effectiveStatus);
    if (state.activeView === "api") updateApiTab(s);

    const logChanged = (s.logModUnix || 0) !== state.lastLogMod || (s.logSize || 0) !== state.lastLogSize;
    if (logChanged && (state.activeView === "console" || effectiveStatus === "error")) {
      state.lastLogMod = s.logModUnix || 0;
      state.lastLogSize = s.logSize || 0;
      pollLog();
    }
  }

  function renderMetrics(s, effectiveStatus) {
    // Telemetry 1: Generation Speed (with plain-English words/sec!)
    const liveTps = s.tokensPerSec || state.clientTps;
    const livePrefill = s.promptTokensPerSec || state.clientPrefill;
    if (liveTps && liveTps > 0) {
      const wordsPerSec = Math.max(1, Math.round(Number(liveTps) * 0.75));
      setHtml($("mTps"), `${Number(liveTps).toFixed(1)}<span class="mc-unit">tok/s</span>`);
      setText($("mTpsSub"), `≈ ${wordsPerSec} words/sec · ${effectiveStatus === "generating" ? "Writing now" : "Last reply"}`);
    } else {
      setHtml($("mTps"), `—<span class="mc-unit">tok/s</span>`);
      setText($("mTpsSub"), (effectiveStatus === "ready")
        ? "Send a prompt below to measure speed"
        : "Server on standby");
    }
    const tagMet = $("tagMetrics");
    if (effectiveStatus === "generating") { setText(tagMet, "Streaming"); setAttr(tagMet, "class", "mc-tag live"); }
    else if (s.metricsEnabled) { setText(tagMet, "Live"); setAttr(tagMet, "class", "mc-tag live"); }
    else if (effectiveStatus === "ready") { setText(tagMet, "Ready"); setAttr(tagMet, "class", "mc-tag"); }
    else { setText(tagMet, "Standby"); setAttr(tagMet, "class", "mc-tag"); }
    setText($("mTpsFootLeft"), livePrefill ? `Prompt read: ${Number(livePrefill).toFixed(0)} tok/s` : "Prompt read: —");
    setText($("mTpsFootRight"), `${fmtInt(s.totalTokens || 0)} tokens`);
    renderSparkline($("sparkTps"), (s.history && s.history.tps) || [], "#34d399", null);

    // Telemetry 2: GPU Memory (VRAM or Unified)
    setText($("lblVramTitle"), s.unifiedMemory ? "Unified GPU Memory" : "GPU Memory (VRAM)");
    if (s.vramTotalMiB) {
      const usedGB = (s.vramUsedMiB || 0) / 1024;
      const totGB = s.vramTotalMiB / 1024;
      const pct = Math.min(100, (s.vramUsedMiB / s.vramTotalMiB) * 100);
      const freeMiB = Math.max(0, s.vramTotalMiB - (s.vramUsedMiB || 0));
      setHtml($("mVram"), `${usedGB.toFixed(2)}<span class="mc-unit">/ ${totGB.toFixed(1)} GB</span>`);
      setText($("mVramPct"), `${Math.round(pct)}%`);
      setText($("mGpuName"), shortGpuName(s.gpuName));
      setText($("mVramFree"), `${fmtInt(freeMiB)} MiB free`);
      setText($("mVramMiB"), s.unifiedMemory ? "Unified" : `${fmtInt(s.vramUsedMiB)} MiB`);
      setBar("barVram", pct, 88, 95);
      renderSparkline($("sparkVram"), (s.history && s.history.vram) || [], pct >= 95 ? "#f87171" : "#818cf8", 100);
    } else {
      setHtml($("mVram"), `—<span class="mc-unit">GB</span>`);
      setText($("mGpuName"), "Running on CPU");
    }

    // Telemetry 3: GPU Load & Temp
    setText($("mGpuBackendLbl"), `${(s.gpuBackend || "CPU").toUpperCase()} Compute`);
    if (s.gpuUtil != null) {
      const util = Math.max(0, Math.min(100, Math.round(s.gpuUtil)));
      setHtml($("mGpuUtil"), `${util}<span class="mc-unit">%</span>`);
      setText($("mGpuTherm"), s.gpuTempC != null ? `${s.gpuTempC}°C` : "—°C");
      setText($("mGpuPower"), s.gpuPowerW != null ? `Power draw: ${Number(s.gpuPowerW).toFixed(1)} W` : (util === 0 ? "Low-power idle" : "Power: —"));
      setText($("mGpuState"), util >= 75 ? "High load" : util >= 20 ? "Active" : "Idle");
      setBar("barGpu", util, 80, 95);
      renderSparkline($("sparkGpu"), (s.history && s.history.gpu) || [], "#38bdf8", 100);
    }

    // Telemetry 4: System RAM & CPU
    if (s.ramTotalGB) {
      const rPct = Math.min(100, (s.ramUsedGB / s.ramTotalGB) * 100);
      setHtml($("mRam"), `${Number(s.ramUsedGB).toFixed(1)}<span class="mc-unit">/ ${Number(s.ramTotalGB).toFixed(1)} GB</span>`);
      setText($("mCpuName"), s.cpuName || "Host CPU");
      setText($("mCpuBadge"), `CPU ${Math.round(s.cpuUtil || 0)}%`);
      setText($("mServerRam"), s.serverRamGB ? `AI Process: ${Number(s.serverRamGB).toFixed(1)} GB` : "AI Process: —");
      setText($("mRamPct"), `${Math.round(rPct)}%`);
      setBar("barRam", rPct, 82, 92);
      renderSparkline($("sparkRam"), (s.history && s.history.cpu) || [], "#a78bfa", 100);
    }

  }

  function setBar(id, pct, warnAt, hotAt) {
    const el = $(id);
    if (!el) return;
    el.querySelector("i").style.width = `${Math.max(0, Math.min(100, pct)).toFixed(1)}%`;
    el.classList.toggle("warn", pct >= warnAt && pct < hotAt);
    el.classList.toggle("hot", pct >= hotAt);
  }

  function renderAlertStrip(s, effectiveStatus) {
    const strip = $("alertStrip");
    const actions = $("alertActions");
    if (state.backendOffline) {
      strip.classList.remove("hidden");
      setAttr(strip, "data-kind", "warn");
      setText($("alertIcon"), "!");
      setText($("alertText"), "Studio is offline.");
      setHtml(actions, `<button class="mini-btn accent" id="alWakeBackend">Reconnect</button>`);
      $("alWakeBackend").onclick = async () => {
        const ok = (await discoverLiveBackend()) || (await wakeBackendService());
        if (ok) { toast("Reconnected to ForgeLlama Studio"); await pollStatus(); }
        else toast("Launch ForgeLlama Studio from the Start Menu or Desktop to resume");
      };
      return;
    }
    if (s.lastError && effectiveStatus === "error") {
      strip.classList.remove("hidden");
      setAttr(strip, "data-kind", "error");
      setText($("alertIcon"), "!");
      setText($("alertText"), s.lastError);
      const isOOM = s.lastErrorKind === "oom" || /out of gpu memory|out of memory|cudamalloc/i.test(s.lastError);
      const isArch = s.lastErrorKind === "arch" || /unknown model architecture|architecture not supported/i.test(s.lastError);
      const extraBtn = isOOM
        ? `<button class="mini-btn accent" id="alAutoFixOom">Fix memory and launch</button>`
        : (isArch ? `<button class="mini-btn accent" id="alOpenEngine">Update runtime</button>` : "");
      setHtml(actions, `${extraBtn}<button class="mini-btn" id="alViewLog">View Logs</button><button class="mini-btn" id="alDismissErr">Dismiss</button>`);
      if ($("alAutoFixOom")) $("alAutoFixOom").onclick = autoFixMemoryAndLaunch;
      if ($("alOpenEngine")) $("alOpenEngine").onclick = () => switchView("engine");
      $("alViewLog").onclick = () => switchView("console");
      $("alDismissErr").onclick = async () => { await apiFetch("/api/clear-error", { method: "POST" }, true); await pollStatus(); };
      return;
    }
    if (s.warning) {
      strip.classList.remove("hidden");
      setAttr(strip, "data-kind", "warn");
      setText($("alertIcon"), "!");
      setText($("alertText"), s.warning);
      setHtml(actions, "");
      return;
    }
    if (s.pendingRestart) {
      strip.classList.remove("hidden");
      setAttr(strip, "data-kind", "info");
      setText($("alertIcon"), "↻");
      setText($("alertText"), "Restart to apply the new settings.");
      setHtml(actions, `<button class="mini-btn accent" id="alRestartNow">Restart &amp; Apply</button>`);
      $("alRestartNow").onclick = restartServer;
      return;
    }
    strip.classList.toggle("hidden", true);
  }

  /* ---------- Engine & Runtime Manager ---------- */
  function renderEngineStrip(s) {
    const strip = $("engineStrip");
    if (!strip) return;
    const eng = s.engine || {};
    const doc = eng.doctor || {};
    const missingCudart = !!doc.missingCudart;
    const needStrip = !s.serverExists || eng.installing || missingCudart;
    strip.classList.toggle("hidden", !needStrip);
    if (eng.installing && state.activeView === "engine") {
      renderEngineLiveCard(eng);
    }
    if (!needStrip) return;

    const btn = $("btnInstallEngine");
    const btnCancel = $("btnCancelEngine");
    const progWrap = $("engProgWrap");
    if (eng.installing) {
      setText($("engTitle"), `Installing llama.cpp runtime (${eng.variant || "auto"})…`);
      setText($("engSub"), eng.stage || "Downloading…");
      progWrap.classList.remove("hidden");
      setText($("engProgText"), `${Math.round(eng.progressPct || 0)}%`);
      $("engBarFill").style.width = `${Math.max(4, Math.min(100, eng.progressPct || 0))}%`;
      btn.toggleAttribute("disabled", true);
      setText(btn, "Installing…");
      if (btnCancel) btnCancel.classList.remove("hidden");
    } else if (eng.error) {
      setText($("engTitle"), "Engine installation failed");
      setText($("engSub"), eng.error);
      progWrap.classList.add("hidden");
      if (btnCancel) btnCancel.classList.add("hidden");
      btn.toggleAttribute("disabled", false);
      setText(btn, "Retry Install");
      btn.onclick = () => installEngine({});
    } else if (missingCudart) {
      setText($("engTitle"), "CUDA libraries missing");
      setText($("engSub"), `Matching libraries required for (${eng.variant || "win-cuda-12.4-x64"}).`);
      progWrap.classList.add("hidden");
      if (btnCancel) btnCancel.classList.add("hidden");
      btn.toggleAttribute("disabled", false);
      setText(btn, "Repair CUDA Runtime");
      btn.onclick = () => installEngine({ cudartOnly: true });
    } else {
      setText($("engTitle"), "Runtime missing");
      const cudaNote = (eng.variant || "").includes("cuda") ? " (bundles llama.cpp + NVIDIA cudart runtime)" : "";
      setText($("engSub"), `Auto-detected compatible stack: ${eng.variant || "native"}${cudaNote}.`);
      progWrap.classList.add("hidden");
      if (btnCancel) btnCancel.classList.add("hidden");
      btn.toggleAttribute("disabled", false);
      setText(btn, "Install runtime");
      btn.onclick = () => installEngine({});
    }
  }

  async function loadEngineStatus() {
    try {
      const r = await apiFetch("/api/engine/status", { cache: "no-store" }, false);
      if (!r.ok) return;
      state.engineDetails = await r.json();
      renderEngineView();
    } catch {}
  }

  function renderEngineLiveCard(eng) {
    const liveCard = $("engLiveCard");
    if (!liveCard) return;
    if (!eng || !eng.installing) { liveCard.classList.add("hidden"); return; }
    liveCard.classList.remove("hidden");
    $("engLiveStage").textContent = eng.stage || "Installing llama.cpp runtime…";
    const spd = eng.speedMBps > 0 ? ` · ${Number(eng.speedMBps).toFixed(1)} MB/s` : "";
    const mb = eng.totalMB > 0 ? `${Number(eng.downloadedMB || 0).toFixed(1)} / ${Number(eng.totalMB).toFixed(1)} MB` : "";
    $("engLiveMeta").textContent = `${Math.round(eng.progressPct || 0)}%${mb ? " · " + mb : ""}${spd}`;
    $("engLiveBar").style.width = `${Math.max(4, Math.min(100, eng.progressPct || 0))}%`;
  }

  function renderEngineView() {
    const eng = state.engineDetails || (state.status && state.status.engine);
    if (!eng) return;
    const doc = eng.doctor || {};

    const gpuName = eng.gpuName || (state.status && state.status.gpuName) || "CPU-Only System";
    const activeVariant = doc.installedVariant || eng.installedVariant || eng.variant || "native";
    const cudaTxt = eng.cudaMaxVer ? `NVIDIA Driver ${eng.gpuDriver || ""} supports up to CUDA ${eng.cudaMaxVer}. ` : "";
    const pill = $("engCompatPill");

    if (doc.missingCudart) {
      $("engGpuHeadline").textContent = `${shortGpuName(gpuName)} · Missing CUDA Runtime DLLs`;
      pill.textContent = "⚠ CUDA Runtime Missing";
      pill.className = "pill fit-large";
      $("engCompatSub").textContent = "Install the matching CUDA libraries.";
    } else if (doc.healthy && !eng.updateAvailable) {
      $("engGpuHeadline").textContent = `✓ Active & Up to Date — ${shortGpuName(gpuName)} (${activeVariant})`;
      pill.textContent = "✓ Installed & Up to Date";
      pill.className = "pill fit-gpu";
      $("engCompatSub").textContent = "";
    } else if (doc.healthy && eng.updateAvailable) {
      $("engGpuHeadline").textContent = `${shortGpuName(gpuName)} · Active Pack: ${activeVariant}`;
      pill.textContent = `↑ Update ${eng.latestTag} Available`;
      pill.className = "pill partial";
      $("engCompatSub").textContent = "";
    } else {
      $("engGpuHeadline").textContent = `${shortGpuName(gpuName)} · Compatible Stack: ${eng.variant || "native"}`;
      pill.textContent = "Setup needed";
      pill.className = "pill partial";
      $("engCompatSub").textContent = cudaTxt.trim();
    }

    const hwChips = [];
    if (eng.gpuDriver) hwChips.push(`<span class="adv-spec-chip">Driver ${escHtml(eng.gpuDriver)}</span>`);
    if (eng.cudaMaxVer) hwChips.push(`<span class="adv-spec-chip">CUDA ≤ ${escHtml(eng.cudaMaxVer)}</span>`);
    if (doc.installedBuild) hwChips.push(`<span class="adv-spec-chip">Installed ${escHtml(doc.installedBuild)}</span>`);
    if (eng.latestTag) hwChips.push(`<span class="adv-spec-chip">Upstream ${escHtml(eng.latestTag)}</span>`);
    $("engHwChips").innerHTML = hwChips.join("");

    renderEngineLiveCard(eng);

    $("engDocPath").textContent = doc.installed
      ? `${doc.binaryPath}${doc.installedBuild ? " · " + doc.installedBuild : ""}${doc.compilerInfo ? " · " + doc.compilerInfo : ""}`
      : `Target path: ${eng.path || "Managed engine folder"} (not installed yet)`;

    const btnRepair = $("btnRepairCudart");
    const btnUpd = $("btnUpdateRecommended");
    btnRepair.classList.toggle("hidden", !doc.missingCudart || !!eng.installing);
    btnUpd.classList.toggle("hidden", !!eng.installing || (doc.healthy && !eng.updateAvailable));
    if (!doc.installed) {
      btnUpd.textContent = `Install ${eng.variant || "Recommended"} (${eng.latestTag || "Latest"})`;
    } else if (eng.updateAvailable) {
      btnUpd.textContent = `Update to ${eng.latestTag}`;
    }

    const checksGrid = $("engChecksGrid");
    checksGrid.innerHTML = toArr(doc.components).map((c) => {
      const cls = c.present ? "ok" : (c.required ? "miss-req" : "opt");
      const icon = c.present ? "✓" : (c.required ? "✗" : "·");
      return `
        <div class="eng-check ${cls}">
          <span class="eng-chk-icon">${icon}</span>
          <div class="eng-chk-body">
            <div class="eng-chk-name">${escHtml(c.label)}</div>
            <div class="eng-chk-det">${escHtml(c.detail)}</div>
          </div>
        </div>
      `;
    }).join("");

    // Render Active Engine Binary switcher whenever multiple llama-server installations exist on this PC
    const knownWrap = $("engKnownWrap");
    const knownBins = toArr(eng.knownBinaries);
    if (knownWrap) {
      if (knownBins.length > 1) {
        knownWrap.classList.remove("hidden");
        knownWrap.innerHTML = `<div class="eng-known-title">Detected llama-server Installations on This PC (${knownBins.length})</div>`;
        knownBins.forEach((kb) => {
          const row = document.createElement("div");
          row.className = "eng-known-row" + (kb.active ? " active" : "");
          row.innerHTML = `
            <div class="eng-known-info">
              <div class="eng-known-head">
                <span>${escHtml(kb.label)}</span>
                ${kb.build ? `<span class="pill quant">${escHtml(kb.build)}</span>` : ""}
                ${kb.variant ? `<span class="pill quant">${escHtml(kb.variant)}</span>` : ""}
              </div>
              <div class="eng-known-path" title="${escHtml(kb.path)}">${escHtml(kb.path)}</div>
            </div>
            <div>
              ${kb.active
                ? `<span class="pill live">✓ Currently Active</span>`
                : `<button type="button" class="mini-btn btn-use-bin">Use This Binary</button>`}
            </div>
          `;
          const btnUse = row.querySelector(".btn-use-bin");
          if (btnUse) {
            btnUse.onclick = async () => {
              btnUse.disabled = true;
              try {
                const r = await apiFetch("/api/config", {
                  method: "POST",
                  headers: { "Content-Type": "application/json; charset=utf-8" },
                  body: JSON.stringify({ llamaServer: kb.path })
                }, true);
                const j = await r.json();
                if (!j.ok) { toast(j.error || "Could not switch engine binary"); btnUse.disabled = false; return; }
                toast(`Switched active engine to ${kb.label}${kb.build ? " (" + kb.build + ")" : ""}`);
                await loadConfig();
                await pollStatus();
                await loadEngineStatus();
              } catch {
                toast("Could not switch engine binary");
                btnUse.disabled = false;
              }
            };
          }
          knownWrap.appendChild(row);
        });
      } else {
        knownWrap.classList.add("hidden");
        knownWrap.innerHTML = "";
      }
    }

    $("engLatestTag").textContent = eng.latestTag ? `Release ${eng.latestTag}` : "Offline";
    const grid = $("engVariantsGrid");
    const vars = toArr(eng.variants);
    if (vars.length === 0) {
      grid.innerHTML = `<div class="log-empty">Could not load upstream ggml-org/llama.cpp release catalog. Click <strong>Re-check Health</strong> when online.</div>`;
      return;
    }

    const buildVariantCard = (v) => {
      const card = document.createElement("div");
      card.className = "eng-var-card"
        + (v.installed ? " installed" : (v.recommended ? " recommended" : ""))
        + (!v.compatible ? " incompat" : "");

      const badges = [];
      if (v.installed) {
        badges.push(`<span class="pill live">✓ Installed &amp; Active${doc.installedBuild ? " · " + escHtml(doc.installedBuild) : ""}</span>`);
        if (v.recommended) badges.push(`<span class="pill rec">★ Best for Your GPU</span>`);
      } else if (v.recommended) {
        badges.push(`<span class="pill rec">★ Recommended for Your Hardware</span>`);
      } else if (v.compatible) {
        badges.push(`<span class="pill fit-gpu">✓ Compatible</span>`);
      } else {
        badges.push(`<span class="pill fit-large">⚠ Incompatible</span>`);
      }

      const filesHtml = toArr(v.assets).map((a, idx) =>
        `<span class="eng-file-chip ${a.role === "cudart" ? "cudart" : ""}">${idx + 1}. ${escHtml(a.name)} (${Number(a.sizeMB || 0).toFixed(1)} MB)</span>`
      ).join("");

      let actionsHtml = "";
      if (v.installed && v.upToDate) {
        const optMinor = eng.minorUpdateTag
          ? `<button type="button" class="mini-btn btn-inst-var" title="Optional minor upstream commit release" ${eng.installing ? "disabled" : ""}>Update (${escHtml(eng.minorUpdateTag)})</button>`
          : `<button type="button" class="mini-btn btn-reinst-var" title="Cleanly re-download and reinstall this stack" ${eng.installing ? "disabled" : ""}>Reinstall</button>`;
        actionsHtml = `
          <button type="button" class="mini-btn ok" disabled>✓ Installed (${eng.minorUpdateTag ? "Current" : "Up to Date"})</button>
          ${optMinor}
        `;
      } else if (v.installed && !v.upToDate) {
        actionsHtml = `
          <button type="button" class="mini-btn accent btn-inst-var" ${eng.installing ? "disabled" : ""}>Update to ${escHtml(eng.latestTag || "Latest")}</button>
        `;
      } else {
        const lbl = doc.healthy ? (v.compatible ? "Switch to This Pack" : "Install Anyway") : (v.compatible ? "Install Stack" : "Install Anyway");
        const btnCls = (!doc.healthy && v.recommended) ? "accent" : "";
        actionsHtml = `
          <button type="button" class="mini-btn ${btnCls} btn-inst-var" ${eng.installing ? "disabled" : ""}>${lbl}</button>
        `;
      }

      card.innerHTML = `
        <div class="eng-var-left">
          <div class="eng-var-head">
            <span class="eng-var-title">${escHtml(v.label)}</span>
            <span class="pill quant">${escHtml(v.id)}</span>
            ${badges.join("")}
          </div>
          <div class="eng-var-desc">${escHtml(v.description)}</div>
          <div class="eng-var-note">${escHtml(v.installed && v.upToDate ? `Installed and verified on disk (${doc.installedBuild || eng.latestTag || "current"}) — no download needed.` : v.compatNote)}</div>
          <div class="eng-var-files">${filesHtml}</div>
        </div>
        <div class="eng-var-right">
          <span class="eng-var-size">${Number(v.totalSizeMB || 0).toFixed(0)} MB</span>
          ${actionsHtml}
        </div>
      `;
      const btnInst = card.querySelector(".btn-inst-var");
      if (btnInst) btnInst.onclick = () => installEngine({ variant: v.id });
      const btnReinst = card.querySelector(".btn-reinst-var");
      if (btnReinst) {
        btnReinst.onclick = () => {
          if (window.confirm(`Re-download and cleanly reinstall ${v.label} (${eng.latestTag || "latest"})?`)) {
            installEngine({ variant: v.id });
          }
        };
      }
      return card;
    };

    const installedVars = vars.filter((v) => v.installed);
    const otherVars = vars.filter((v) => !v.installed);

    grid.innerHTML = "";
    if (installedVars.length > 0) {
      installedVars.forEach((v) => grid.appendChild(buildVariantCard(v)));
      if (otherVars.length > 0) {
        const det = document.createElement("details");
        det.className = "eng-alt-details";
        if (!doc.healthy) det.open = true;
        det.innerHTML = `
          <summary>
            <span class="eng-alt-summary-left"><span class="eng-alt-chevron">▸</span> Other Available Runtime Packs (${otherVars.length} optional alternatives)</span>
            <span class="pill quant">Click to switch backend</span>
          </summary>
          <div class="eng-alt-body"></div>
        `;
        const body = det.querySelector(".eng-alt-body");
        otherVars.forEach((v) => body.appendChild(buildVariantCard(v)));
        grid.appendChild(det);
      }
    } else {
      vars.forEach((v) => grid.appendChild(buildVariantCard(v)));
    }
  }

  async function installEngine(opts) {
    const payload = opts || {};
    if ($("btnInstallEngine")) $("btnInstallEngine").disabled = true;
    try {
      const r = await apiFetch("/api/engine/install", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload)
      }, true);
      const j = await r.json();
      if (!j.ok) toast(j.error || "Could not start engine install");
      else toast(payload.cudartOnly ? "Downloading & repairing NVIDIA CUDA Runtime (cudart)…" : "Downloading official llama.cpp runtime stack…");
      await pollStatus();
      await loadEngineStatus();
    } catch {
      toast("Engine install request failed");
    }
  }

  async function cancelEngineInstall() {
    try {
      await apiFetch("/api/engine/cancel", { method: "POST" }, false);
      toast("Engine download cancelled");
      await pollStatus();
      await loadEngineStatus();
    } catch {}
  }

  /* ---------- Hardware Advisor ---------- */
  async function loadAdvisor() {
    try {
      const r = await apiFetch("/api/advisor", { cache: "no-store" }, false);
      if (!r.ok) return;
      state.advisorReport = await r.json();
      renderAdvisor();
    } catch {}
  }

  function renderAdvisor() {
    const rep = state.advisorReport;
    if (!rep || !rep.hardware) return;
    const hw = rep.hardware;
    $("advTier").textContent = hw.tierName || "Local Hardware";
    $("advSummary").textContent = hw.summary || "";
    const bk = $("advBackendBadge");
    bk.textContent = (hw.gpuBackend || "cpu").toUpperCase() + (hw.unifiedMemory ? " Unified" : "");
    bk.className = "pill " + (hw.gpuBackend === "cpu" ? "quant" : "fit-gpu");

    const chips = [];
    if (hw.siliconArch) chips.push(`<span class="adv-spec-chip">${escHtml(hw.siliconArch)}</span>`);
    if (hw.gpuName) chips.push(`<span class="adv-spec-chip">${escHtml(shortGpuName(hw.gpuName))} · ${hw.vramTotalGB} GB</span>`);
    chips.push(`<span class="adv-spec-chip">RAM ${hw.ramTotalGB} GB</span>`);
    chips.push(`<span class="adv-spec-chip">${hw.cpuCores}T ${escHtml(hw.cpuName || "CPU")}</span>`);
    chips.push(`<span class="adv-spec-chip">Full GPU ≤ ${hw.fastGpuBudgetGB} GB</span>`);
    $("advSpecs").innerHTML = chips.join("");

    const recs = toArr(rep.recommendations).filter((item) => {
      if (!state.advisorShowAll && item.status === "unsupported") return false;
      if (state.advisorCat === "gpu") return item.status === "effortless";
      if (state.advisorCat === "vision") return !!item.vision;
      if (state.advisorCat !== "all") return item.category === state.advisorCat;
      return true;
    });

    const grid = $("advGrid");
    if (recs.length === 0) {
      grid.innerHTML = `<div class="log-empty" style="grid-column:span 2;">No models match this filter. Toggle "Show models larger than my memory" to view all catalog models.</div>`;
      return;
    }

    grid.innerHTML = "";
    recs.forEach((m) => {
      const card = document.createElement("div");
      card.className = `adv-card ${m.status}`;
      const statusCls = m.status === "effortless" ? "fit-gpu" : m.status === "hybrid_smooth" ? "fit-hybrid" : m.status === "stretch" ? "partial" : "fit-large";
      const statusIcon = m.status === "effortless" ? "⚡" : m.status === "hybrid_smooth" ? "◐" : m.status === "stretch" ? "△" : "⚠";

      card.innerHTML = `
        <div class="adv-c-top">
          <div>
            <div class="adv-c-name">${escHtml(m.name)}</div>
            <div class="adv-c-arch">${escHtml(m.architecture)} · ${escHtml(m.family)}</div>
          </div>
          <span class="pill ${statusCls}">${statusIcon} ${escHtml(m.statusLabel)}</span>
        </div>
        <div class="adv-c-desc">${escHtml(m.summary)}</div>
        <div class="adv-c-badges">
          <span class="pill quant">${escHtml(m.estTokPerSec)}</span>
          ${toArr(m.tags).map((t) => `<span class="pill quant">${escHtml(t)}</span>`).join("")}
        </div>
        <div class="adv-foot-bar" title="${escHtml(m.memoryNote)}"><i style="width:${m.footprintPct}%"></i></div>
        <div class="adv-c-foot">
          <div class="adv-c-quant">Best size: <strong>${escHtml(m.recommendedQuant)}</strong> (${m.sizeGB} GB) · ${escHtml(m.memoryNote)}</div>
          ${m.installed
            ? `<button class="mini-btn ok btn-adv-open">✓ Installed</button>`
            : `<button class="mini-btn accent btn-adv-open">Download →</button>`}
        </div>
      `;
      card.querySelector(".btn-adv-open").onclick = () => {
        state.hfHighlightQuant = m.quantMatch || m.recommendedQuant || "";
        $("hfQuery").value = m.repoId;
        switchView("hub");
        searchHf(m.repoId);
        loadHfRepo(m.repoId);
      };
      grid.appendChild(card);
    });
  }

  /* ---------- Push SSE Stream & Adaptive Fallback Polling ---------- */
  function connectEventStream() {
    if (typeof EventSource === "undefined") return;
    if (state.sse) {
      try { state.sse.close(); } catch {}
      state.sse = null;
    }
    const url = (state.apiBase || "") + "/api/events";
    try {
      const es = new EventSource(url);
      state.sse = es;
      es.onopen = () => {
        state.sseConnected = true;
        state.offlineStreak = 0;
        state.autoWakeTried = false;
        state.backendOffline = false;
        $("connDot").classList.remove("offline");
      };
      es.onmessage = (ev) => {
        try {
          const s = JSON.parse(ev.data);
          state.sseConnected = true;
          state.offlineStreak = 0;
          if (!document.hidden) applyStatus(s);
        } catch {}
      };
      es.onerror = () => {
        state.sseConnected = false;
        try { es.close(); } catch {}
        if (state.sse === es) state.sse = null;
      };
    } catch {
      state.sseConnected = false;
    }
  }

  async function pollStatus() {
    try {
      const r = await apiFetch("/api/status", { cache: "no-store" }, false);
      if (!r.ok) throw new Error("HTTP " + r.status);
      state.offlineStreak = 0;
      state.autoWakeTried = false;
      applyStatus(await r.json());
      if (!state.sse && !document.hidden) connectEventStream();
    } catch {
      state.offlineStreak++;
      if (state.offlineStreak >= 2 && !state.autoWakeTried && !document.hidden) {
        state.autoWakeTried = true;
        if (await wakeBackendService()) {
          connectEventStream();
          await pollStatus();
          return;
        }
      }
      state.backendOffline = true;
      $("connDot").classList.add("offline");
      renderAlertStrip(state.status || {}, (state.status && state.status.status) || "stopped");
      renderChatWorkspace();
    }
  }

  async function pollLog() {
    try {
      const r = await apiFetch("/api/log?n=350", { cache: "no-store" }, false);
      if (!r.ok) return;
      const j = await r.json();
      const text = j.text || "";
      if (text === state.logRaw) return;
      state.logRaw = text;
      renderLogs();
    } catch {}
  }

  async function pollDownloads() {
    try {
      const r = await apiFetch("/api/downloads", { cache: "no-store" }, false);
      if (!r.ok) return;
      const j = await r.json();
      const jobs = toArr(j.jobs);
      let newlyCompleted = false;
      for (const job of jobs) {
        if (job.status === "completed" && !state.prevCompletedIds.has(job.id)) {
          state.prevCompletedIds.add(job.id);
          newlyCompleted = true;
          toast(`Download complete: ${job.title}`);
        }
      }
      state.downloads = jobs;
      renderDownloadsQueue();
      if (state.activeView === "video" && state.videoData) {
        renderVideoModels(state.videoData);
      }
      if (newlyCompleted) {
        await loadLocalModels();
        await loadConfig({ preserveDirty: true });
        if (state.hfSelectedRepo) loadHfRepo(state.hfSelectedRepo);
        if (state.videoData || state.activeView === "video") loadVideoStatus();
      }
    } catch {}
  }

  /* ---------- Console ---------- */
  function classifyLine(line) {
    const l = line.toLowerCase();
    if (line.startsWith("[launcher]") || line.startsWith("[forge]") || line.startsWith("[forgellama]")) return "sys";
    if (/error|failed|fatal|panic|oom|invalid argument|exception/.test(l)) return "err";
    if (/warn/.test(l)) return "warn";
    if (/eval time|tokens per second|prompt eval|ms per token|slot.*print_timing|tg\s*=/.test(l)) return "perf";
    if (/server is listening|all slots are idle|http server listening|"status"\s*:\s*"ok"/.test(l)) return "ok";
    if (/post \/|get \/|http\/1\.1|request:|200 ok/.test(l)) return "http";
    return "dim";
  }

  function renderLogs() {
    const vp = $("logViewport");
    const lines = state.logRaw ? state.logRaw.split(/\r?\n/).filter((l) => l.length > 0) : [];
    let errCount = 0;
    const query = state.logQuery.trim().toLowerCase();
    const filtered = [];
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      const cls = classifyLine(line);
      if (cls === "err") errCount++;
      if (state.logFilter === "perf" && cls !== "perf") continue;
      if (state.logFilter === "http" && cls !== "http" && cls !== "ok") continue;
      if (state.logFilter === "warnerr" && cls !== "err" && cls !== "warn") continue;
      if (query && !line.toLowerCase().includes(query)) continue;
      filtered.push({ line, cls });
    }
    const badge = $("badgeConsoleErr");
    badge.textContent = String(errCount);
    badge.classList.toggle("hidden", errCount === 0);
    $("logCount").textContent = `${filtered.length} ${filtered.length === 1 ? "line" : "lines"}`;
    if (filtered.length === 0) {
      vp.innerHTML = `<div class="log-empty">${lines.length === 0 ? "No log output yet. Start your AI server to capture live logs." : "No log lines match your active filter."}</div>`;
      return;
    }
    vp.innerHTML = filtered.map((item) => `<div class="log-line ${item.cls}">${escHtml(item.line)}</div>`).join("");
    if (state.autoScroll) vp.scrollTop = vp.scrollHeight;
  }

  /* ---------- My Models Library & 1-Click Load & Launch ---------- */
  async function loadLocalModels() {
    try {
      const r = await apiFetch("/api/models", { cache: "no-store" }, false);
      if (!r.ok) return;
      const j = await r.json();
      state.libraryLoaded = true;
      state.localModels = toArr(j.models);
      $("localModelCount").textContent = String(state.localModels.length);
      const diskTxt = `${j.drive || "Disk"} · ${Number(j.diskFreeGB || 0).toFixed(1)} GB free`;
      ["diskSpacePill", "diskSpacePillAdv", "diskSpacePillLocal"].forEach((id) => {
        if ($(id)) $(id).textContent = diskTxt;
      });
      if (state.activeView === "local") renderLocalModels();
      if ($("cfgFlags") && $("cfgFlags").value) syncControlsFromFlags($("cfgFlags").value);
      else populateAuxiliarySelectors("", "");
      if (state.status) updateReadinessCard(state.status, state.status.status || "stopped");
      renderChatWorkspace();
    } catch {}
  }

  function renderLocalModels() {
    const box = $("localModelsList");
    if (state.localModels.length === 0) {
      box.innerHTML = `<div class="log-empty">No GGUF models found in your models folder yet. Open <strong>Hardware Advisor</strong> or <strong>Discover Models</strong> to download your first model in one click.</div>`;
      return;
    }
    box.innerHTML = "";
    state.localModels.forEach((m) => {
      const card = document.createElement("div");
      card.className = "local-card" + (m.inUse ? " in-use" : "");

      const pills = [];
      if (m.quantization) pills.push(`<span class="pill quant">${escHtml(m.quantization)}</span>`);
      if (m.maxContext) pills.push(`<span class="pill fit-gpu">Max ${escHtml(fmtCtxShort(m.maxContext))} ctx</span>`);
      if (m.blockCount) pills.push(`<span class="pill quant">${m.blockCount} layers</span>`);
      if (m.expertCount >= 4) pills.push(`<span class="pill moe">MoE ${m.expertCount}×${m.expertUsedCount || "?"}</span>`);
      if (m.inUse) pills.push(`<span class="pill live">● Currently Loaded</span>`);
      if (m.kind === "mmproj") pills.push(`<span class="pill vision">Vision Projector</span>`);
      if (m.kind === "draft") pills.push(`<span class="pill draft">⚡ Draft Booster</span>`);
      if (m.kind === "auxiliary") pills.push(`<span class="pill warn-extreme">⚠ Auxiliary File</span>`);
      if (m.kind === "partial") pills.push(`<span class="pill partial">Incomplete Download</span>`);
      if (m.shardCount > 1) pills.push(`<span class="pill quant">${m.shardCount}/${m.expectedShards} parts</span>`);

      const matchingPreset = state.presets.find((p) => p.primaryFile && p.primaryFile.toLowerCase() === String(m.id || "").toLowerCase());
      const canUse = m.kind === "model" && matchingPreset && !m.inUse;

      card.innerHTML = `
        <div class="lc-info">
          <div class="lc-name-row">
            <span class="lc-name">${escHtml(m.name)}</span>
            ${pills.join("")}
          </div>
          <div class="lc-meta">${escHtml(m.id)}${m.shardCount > 1 ? ` (+${m.shardCount - 1} shard${m.shardCount > 2 ? "s" : ""})` : ""} · Modified ${escHtml(m.lastModified || "")}</div>
        </div>
        <div class="lc-right">
          <span class="lc-size">${Number(m.sizeGB || 0).toFixed(2)} GB</span>
          ${matchingPreset ? `<button class="mini-btn btn-tune-model" title="Customize context window, GPU layers, and flags for this model">⚙ Tune</button>` : ""}
          ${canUse ? `<button class="mini-btn btn-use-model" title="Select as active preset without restarting">Select</button>` : ""}
          ${canUse ? `<button class="mini-btn accent btn-launch-model" title="Select and start/switch AI server to this model">Load &amp; Launch</button>` : ""}
          <button class="mini-btn danger btn-del-model">Delete</button>
        </div>
      `;

      const applyPreset = async (launchNow) => {
        state.selectedPresetId = matchingPreset.id;
        $("cfgFlags").value = matchingPreset.flags;
        syncControlsFromFlags(matchingPreset.flags);
        renderPresetCards();
        renderPresetDropdown();
        if (launchNow) {
          const st = (state.status && state.status.status) || "stopped";
          const running = st === "ready" || st === "generating" || st === "loading";
          if (running) {
            if (!window.confirm(`Switch active AI server to "${matchingPreset.name}"? This will restart the current model.`)) return;
            await saveConfig(true);
          } else {
            const saved = await saveConfig(false);
            if (saved) await togglePower();
          }
          switchView("overview");
        } else {
          await saveConfig(false);
          toast(`Selected preset: ${matchingPreset.name}`);
        }
      };

      const btnTune = card.querySelector(".btn-tune-model");
      if (btnTune && matchingPreset) {
        btnTune.onclick = () => {
          if (state.selectedPresetId !== matchingPreset.id) {
            state.selectedPresetId = matchingPreset.id;
            $("cfgFlags").value = matchingPreset.flags;
            syncControlsFromFlags(matchingPreset.flags);
            renderPresetCards();
            renderPresetDropdown();
            markConfigDirty(false);
            hideOptSummary();
          }
          switchView("config");
        };
      }
      const btnUse = card.querySelector(".btn-use-model");
      if (btnUse && matchingPreset) btnUse.onclick = () => applyPreset(false);
      const btnLaunch = card.querySelector(".btn-launch-model");
      if (btnLaunch && matchingPreset) btnLaunch.onclick = () => applyPreset(true);
      card.querySelector(".btn-del-model").onclick = () => openDeleteModal(m);
      box.appendChild(card);
    });
  }

  function openDeleteModal(model) {
    state.deleteTarget = model;
    const files = toArr(model.files);
    $("delSummary").innerHTML = `Permanently delete <strong>${escHtml(model.name)}</strong> (${files.length} file${files.length === 1 ? "" : "s"}, freeing <strong>${Number(model.sizeGB || 0).toFixed(2)} GB</strong>)? This cannot be undone.`;
    $("delInUseWarn").classList.toggle("hidden", !model.inUse);
    $("delFilesList").innerHTML = files.map((f) => `<div>${escHtml(f)}</div>`).join("");
    $("btnConfirmDelete").textContent = model.inUse ? `Stop Server & Delete ${Number(model.sizeGB || 0).toFixed(2)} GB` : `Delete ${Number(model.sizeGB || 0).toFixed(2)} GB`;
    $("deleteModal").classList.remove("hidden");
  }

  async function confirmDeleteModel() {
    const m = state.deleteTarget;
    if (!m) return;
    const btn = $("btnConfirmDelete");
    btn.disabled = true;
    try {
      const r = await apiFetch("/api/models/delete", {
        method: "POST",
        headers: { "Content-Type": "application/json; charset=utf-8" },
        body: JSON.stringify({ id: m.id, forceStop: !!m.inUse })
      }, true);
      const j = await r.json();
      if (!j.ok) {
        toast(j.error || "Delete failed");
      } else {
        toast(`Deleted ${m.name} (freed ${Number(j.freedGB || 0).toFixed(2)} GB)`);
        $("deleteModal").classList.add("hidden");
        state.deleteTarget = null;
        await loadLocalModels();
        await loadConfig();
        await pollStatus();
        if (state.hfSelectedRepo) loadHfRepo(state.hfSelectedRepo);
      }
    } catch {
      toast("Could not delete model");
    } finally {
      btn.disabled = false;
    }
  }

  /* ---------- Downloads Queue ---------- */
  function renderDownloadsQueue() {
    const qBox = $("dlQueue");
    const list = $("dlQueueList");
    if (!state.downloads || state.downloads.length === 0) { qBox.classList.add("hidden"); return; }
    qBox.classList.remove("hidden");
    list.innerHTML = "";
    state.downloads.forEach((job) => {
      const el = document.createElement("div");
      el.className = "dl-item";
      const pct = Math.max(0, Math.min(100, Number(job.progressPct || 0)));
      const barCls = job.status === "completed" ? "dl-bar done" : job.status === "error" ? "dl-bar err" : "dl-bar";
      let statLine = "";
      if (job.status === "downloading") statLine = `${fmtBytes(job.downloadedBytes)} / ${fmtBytes(job.totalBytes)} (${pct.toFixed(1)}%) · ${Number(job.speedMBps || 0).toFixed(1)} MB/s · ETA ${fmtEta(job.etaSec)}`;
      else if (job.status === "queued") statLine = "Queued…";
      else if (job.status === "paused") statLine = `Paused at ${pct.toFixed(1)}% (${fmtBytes(job.downloadedBytes)} / ${fmtBytes(job.totalBytes)})`;
      else if (job.status === "completed") statLine = `Completed · ${fmtBytes(job.totalBytes)}`;
      else if (job.status === "cancelled") statLine = "Cancelled";
      else statLine = "Error";

      const shardTxt = job.totalFiles > 1 ? ` · File ${job.currentFile}/${job.totalFiles}` : "";
      let btns = "";
      if (job.status === "downloading" || job.status === "queued") btns = `<button class="mini-btn" data-act="pause">Pause</button><button class="mini-btn danger" data-act="cancel">Cancel</button>`;
      else if (job.status === "paused" || job.status === "error") btns = `<button class="mini-btn accent" data-act="resume">Resume</button><button class="mini-btn danger" data-act="cancel">Cancel</button>`;

      el.innerHTML = `
        <div class="dl-row">
          <div class="dl-title">
            <span>${escHtml(job.title)}</span>
            ${job.quant ? `<span class="pill quant">${escHtml(job.quant)}</span>` : ""}
            <span class="dl-stats">${escHtml(shardTxt)}</span>
          </div>
          <div class="dl-actions">
            <span class="dl-stats">${escHtml(statLine)}</span>
            ${btns}
          </div>
        </div>
        <div class="${barCls}"><i style="width:${pct}%"></i></div>
        ${job.error ? `<div class="dl-err">${escHtml(job.error)}</div>` : ""}
      `;
      el.querySelectorAll("[data-act]").forEach((b) => {
        b.onclick = async () => {
          await apiFetch("/api/downloads/action", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ id: job.id, action: b.dataset.act })
          }, true);
          await pollDownloads();
          await loadLocalModels();
        };
      });
      list.appendChild(el);
    });
  }

  /* ---------- Hugging Face Hub Browser ---------- */
  async function searchHf(overrideQuery) {
    const q = overrideQuery != null ? overrideQuery : $("hfQuery").value.trim();
    const sort = $("hfSort").value || "downloads";
    const box = $("hfResults");
    box.innerHTML = `<div class="log-empty">Searching Hugging Face Hub…</div>`;
    try {
      const r = await apiFetch(`/api/hf/search?q=${encodeURIComponent(q)}&sort=${encodeURIComponent(sort)}`, { cache: "no-store" }, false);
      const j = await r.json();
      if (!j.ok) { box.innerHTML = `<div class="log-empty">${escHtml(j.error || "Search failed")}</div>`; return; }
      state.hfResults = toArr(j.items);
      state.hfLoadedOnce = true;
      renderHfResults();
      if (state.hfResults.length > 0 && !state.hfSelectedRepo) loadHfRepo(state.hfResults[0].id);
    } catch {
      box.innerHTML = `<div class="log-empty">Could not reach Hugging Face API. Check your internet connection.</div>`;
    }
  }

  function renderHfResults() {
    const box = $("hfResults");
    if (state.hfResults.length === 0) {
      box.innerHTML = `<div class="log-empty">No matching GGUF repositories found. Try another keyword or paste an exact <code>owner/repo</code>.</div>`;
      return;
    }
    box.innerHTML = "";
    state.hfResults.forEach((item) => {
      const card = document.createElement("button");
      card.type = "button";
      card.className = "hf-repo-card" + (item.id === state.hfSelectedRepo ? " selected" : "");
      card.innerHTML = `
        <div class="hr-author">${escHtml(item.author)}${item.gated ? " · 🔒 Gated" : ""}</div>
        <div class="hr-name">${escHtml(item.name)}</div>
        <div class="hr-meta">
          <span>↓ ${fmtCompact(item.downloads)}</span>
          <span>♥ ${fmtCompact(item.likes)}</span>
          ${item.pipelineTag ? `<span>${escHtml(item.pipelineTag)}</span>` : ""}
        </div>
      `;
      card.onclick = () => loadHfRepo(item.id);
      box.appendChild(card);
    });
  }

  async function loadHfRepo(repoId) {
    state.hfSelectedRepo = repoId;
    renderHfResults();
    const det = $("hfDetail");
    det.innerHTML = `<div class="log-empty">Inspecting GGUF files in <code>${escHtml(repoId)}</code>…</div>`;
    try {
      const r = await apiFetch(`/api/hf/repo?repo=${encodeURIComponent(repoId)}`, { cache: "no-store" }, false);
      const j = await r.json();
      if (!j.ok) { det.innerHTML = `<div class="log-empty">${escHtml(j.error || "Could not load repository")}</div>`; return; }
      state.hfRepoData = j;
      renderHfDetail(j);
    } catch {
      det.innerHTML = `<div class="log-empty">Failed to inspect repository files.</div>`;
    }
  }

  function renderHfDetail(repo) {
    const det = $("hfDetail");
    const quants = toArr(repo.quants);
    const mmprojs = toArr(repo.mmproj);
    const drafts = toArr(repo.drafts);

    const compatHtml = repo.compatWarning
      ? `<div class="hf-compat-warn">${escHtml(repo.compatWarning)}</div>`
      : "";

    const mmBarHtml = mmprojs.length > 0 ? `
      <div class="hf-mmproj-bar">
        <label>
          <input type="checkbox" id="chkIncludeMmproj" checked>
          <span>Include Vision Projector (mmproj — enables image understanding)</span>
        </label>
        <select id="selMmproj">
          ${mmprojs.map((m, idx) => `<option value="${idx}">${escHtml(m.fileName)} (${m.sizeMB} MB${m.installed ? " · installed" : m.saveAs !== m.fileName ? " → " + m.saveAs : ""})</option>`).join("")}
        </select>
      </div>
    ` : "";

    const draftBarHtml = drafts.length > 0 ? `
      <div class="hf-draft-bar">
        <label>
          <input type="checkbox" id="chkIncludeDraft">
          <span>⚡ Speculative Draft Booster (optional speedup — pairs alongside base model)</span>
        </label>
        <select id="selDraft">
          ${drafts.map((d, idx) => `<option value="${idx}">${escHtml(d.fileName)} (${d.sizeMB} MB · ${escHtml(d.label || d.specType)}${d.installed ? " · installed" : d.saveAs !== d.fileName ? " → " + d.saveAs : ""})</option>`).join("")}
        </select>
      </div>
    ` : "";

    det.innerHTML = `
      <div class="hf-det-head">
        <div>
          <div class="hf-det-title">${escHtml(repo.id)}</div>
          <div class="hf-det-sub">↓ ${fmtCompact(repo.downloads)} · ♥ ${fmtCompact(repo.likes)} · Your PC: ${repo.vramTotalGB || 0} GB VRAM / ${repo.ramTotalGB || 0} GB RAM · ${repo.diskFreeGB || 0} GB free</div>
        </div>
        <button class="mini-btn" id="btnOpenHfLink">Open on HF ↗</button>
      </div>
      ${compatHtml}
      ${mmBarHtml}
      ${draftBarHtml}
      <div class="quant-list" id="hfQuantList"></div>
    `;
    $("btnOpenHfLink").onclick = () => window.open(repo.url, "_blank", "noopener");

    const qList = $("hfQuantList");
    if (quants.length === 0) {
      qList.innerHTML = `<div class="log-empty">No standalone GGUF weights were found in this repository.</div>`;
      return;
    }

    const resolveActiveFit = (q) => {
      const mmChecked = mmprojs.length > 0 && $("chkIncludeMmproj") && $("chkIncludeMmproj").checked;
      if (mmprojs.length === 0) {
        return { fit: q.fit, label: q.fitLabel };
      }
      if (mmChecked) {
        return {
          fit: q.fitWithMmproj || q.fit,
          label: q.fitLabelWithMmproj || q.fitLabel,
        };
      }
      return {
        fit: q.fitNoMmproj || q.fit,
        label: q.fitLabelNoMmproj || q.fitLabel,
      };
    };

    const fitPillClassAndIcon = (fit) => ({
      cls: fit === "gpu" ? "fit-gpu" : fit === "hybrid" ? "fit-hybrid" : "fit-large",
      icon: fit === "gpu" ? "⚡" : fit === "hybrid" ? "◐" : "⚠",
    });

    const rowRefs = [];
    const buildQuantRow = (q) => {
      const row = document.createElement("div");
      const hl = state.hfHighlightQuant && q.quant.toUpperCase().includes(state.hfHighlightQuant.toUpperCase());
      const extremeCls = q.secondary && (q.qualityTier === "extreme" || q.qualityTier === "low") ? " extreme-quant" : "";
      row.className = "quant-row" + (q.isBestPick ? " best-pick" : "") + (hl ? " hl-match" : "") + extremeCls;

      const curFit = resolveActiveFit(q);
      const { cls: fitCls, icon: fitIcon } = fitPillClassAndIcon(curFit.fit);
      const qualWarn = q.qualityTier === "extreme" || q.qualityTier === "low";
      const pickBadge = q.isBestPick
        ? `<span class="pill best-pick">★ Best for your PC</span>`
        : (q.recommended ? `<span class="pill rec">★ Sweet Spot</span>` : "");

      row.innerHTML = `
        <div class="qr-left">
          <div class="qr-top">
            <span class="qr-name">${escHtml(q.quant)}</span>
            ${pickBadge}
            <span class="pill quant-fit-pill ${fitCls}">${fitIcon} ${escHtml(curFit.label)}</span>
            ${q.shardCount > 1 ? `<span class="pill quant">${q.shardCount} shards</span>` : ""}
          </div>
          <div class="qr-sub">${escHtml(q.displayName)}</div>
          ${q.qualityLabel ? `<div class="qr-qual${qualWarn ? " warn" : ""}">${escHtml(q.qualityLabel)}</div>` : ""}
        </div>
        <div class="qr-right">
          <span class="qr-size">${Number(q.sizeGB || 0).toFixed(2)} GB</span>
          ${q.installed
            ? `<button class="mini-btn ok" disabled>✓ Installed</button>`
            : `<button class="mini-btn accent btn-dl-quant" ${q.fitsDisk === false ? "disabled title='Insufficient free disk space'" : ""}>${q.fitsDisk === false ? "No Space" : "Download"}</button>`}
        </div>
      `;

      const fitPillEl = row.querySelector(".quant-fit-pill");
      rowRefs.push({ q, fitPillEl });

      const btnDl = row.querySelector(".btn-dl-quant");
      if (btnDl) {
        btnDl.onclick = async () => {
          btnDl.disabled = true;
          let selectedMm = null;
          if (mmprojs.length > 0 && $("chkIncludeMmproj") && $("chkIncludeMmproj").checked) {
            const idx = parseInt($("selMmproj").value, 10) || 0;
            const mm = mmprojs[idx];
            if (mm && !mm.installed) selectedMm = mm;
          }
          let selectedDraft = null;
          if (drafts.length > 0 && $("chkIncludeDraft") && $("chkIncludeDraft").checked) {
            const idx = parseInt($("selDraft").value, 10) || 0;
            const dr = drafts[idx];
            if (dr && !dr.installed) selectedDraft = dr;
          }
          try {
            const resp = await apiFetch("/api/downloads/start", {
              method: "POST",
              headers: { "Content-Type": "application/json; charset=utf-8" },
              body: JSON.stringify({
                repoId: repo.id,
                title: q.displayName,
                quant: q.quant,
                files: toArr(q.files),
                mmproj: selectedMm,
                draft: selectedDraft
              })
            }, true);
            const res = await resp.json();
            if (!res.ok) { toast(res.error || "Could not start download"); btnDl.disabled = false; }
            else { toast(`Downloading ${q.displayName}…`); await pollDownloads(); }
          } catch {
            toast("Download request failed");
            btnDl.disabled = false;
          }
        };
      }
      return row;
    };

    const primaryQuants = quants.filter((q) => !q.secondary);
    const secondaryQuants = quants.filter((q) => q.secondary);

    primaryQuants.forEach((q) => qList.appendChild(buildQuantRow(q)));

    if (secondaryQuants.length > 0) {
      const detMore = document.createElement("details");
      detMore.className = "quant-more";
      if (primaryQuants.length === 0) detMore.open = true;
      const summ = document.createElement("summary");
      summ.textContent = `Extreme compression & specialized quants (1-bit / 2-bit / FP16) — ${secondaryQuants.length} option${secondaryQuants.length > 1 ? "s" : ""}`;
      detMore.appendChild(summ);
      const moreList = document.createElement("div");
      moreList.className = "quant-list";
      secondaryQuants.forEach((q) => moreList.appendChild(buildQuantRow(q)));
      detMore.appendChild(moreList);
      qList.appendChild(detMore);
    }

    if ($("chkIncludeMmproj")) {
      $("chkIncludeMmproj").onchange = () => {
        rowRefs.forEach(({ q, fitPillEl }) => {
          if (!fitPillEl) return;
          const next = resolveActiveFit(q);
          const { cls, icon } = fitPillClassAndIcon(next.fit);
          fitPillEl.className = `pill quant-fit-pill ${cls}`;
          fitPillEl.textContent = `${icon} ${next.label}`;
        });
      };
    }
  }

  /* ---------- HF Token Modal ---------- */
  async function loadTokenStatus() {
    try {
      const r = await apiFetch("/api/hf/token", { cache: "no-store" }, false);
      const j = await r.json();
      const btn = $("btnHfToken");
      btn.textContent = j.hasToken ? "HF Token ✓" : "HF Token";
      btn.classList.toggle("ok", !!j.hasToken);
      $("tokenStatusLine").textContent = j.hasToken ? `Status: Saved (${j.masked})` : "Status: Not configured (public repos work without a token)";
    } catch {}
  }

  async function saveHfToken(val) {
    try {
      const r = await apiFetch("/api/hf/token", {
        method: "POST",
        headers: { "Content-Type": "application/json; charset=utf-8" },
        body: JSON.stringify({ token: val })
      }, true);
      const j = await r.json();
      if (j.ok) {
        toast(val ? "Hugging Face token saved" : "Hugging Face token cleared");
        $("hfTokenInput").value = "";
        $("tokenModal").classList.add("hidden");
        await loadTokenStatus();
      }
    } catch { toast("Could not save token"); }
  }

  /* ---------- Server Actions ---------- */
  async function togglePower() {
    if (state.busyPower) return;
    const st = (state.status && state.status.status) || "stopped";
    const running = st === "ready" || st === "generating" || st === "loading";
    state.busyPower = true;
    $("btnPower").disabled = true;
    $("btnRestart").disabled = true;
    try {
      const r = await apiFetch(running ? "/api/stop" : "/api/start", { method: "POST" }, true);
      const j = await r.json();
      if (j.warning) toast(j.warning);
      else if (!j.ok && j.error) toast(j.error);
      else toast(running ? "AI server stopped" : "Starting AI server…");
      if (!running) { state.clientTps = null; state.clientPrefill = null; }
      await pollStatus();
      await pollLog();
      await loadLocalModels();
    } catch {
      toast("ForgeLlama background service is offline — click Reconnect");
    } finally {
      state.busyPower = false;
      $("btnPower").disabled = false;
      $("btnRestart").disabled = false;
    }
  }

  async function restartServer() {
    if (state.busyPower) return;
    state.busyPower = true;
    $("btnPower").disabled = true;
    $("btnRestart").disabled = true;
    toast("Restarting AI server…");
    try {
      const r = await apiFetch("/api/restart", { method: "POST" }, true);
      const j = await r.json();
      if (j.warning) toast(j.warning);
      else if (!j.ok && j.error) toast(j.error);
      else toast("Server restarting with updated settings");
      state.clientTps = null;
      state.clientPrefill = null;
      await pollStatus();
      await pollLog();
      await loadLocalModels();
    } catch {
      toast("Restart failed — ForgeLlama background service is offline");
    } finally {
      state.busyPower = false;
      $("btnPower").disabled = false;
      $("btnRestart").disabled = false;
    }
  }

  /* ---------- Presets, Smart Profiles & Two-Way Flag Studio ---------- */
  function readFlagVal(flags, regex) { const m = flags.match(regex); return m ? m[1] : ""; }

  function readQuotedFlagVal(flags, flagPattern) {
    const re = new RegExp(`(?:^|\\s)${flagPattern}\\s+(?:"([^"]+)"|'([^']+)'|(\\S+))`);
    const m = String(flags || "").match(re);
    return m ? (m[1] || m[2] || m[3] || "") : "";
  }

  function inferDraftSpecType(fileName) {
    const low = String(fileName || "").toLowerCase();
    if (low.includes("mtp")) return "draft-mtp";
    if (low.includes("dspark")) return "draft-dspark";
    if (low.includes("eagle3")) return "draft-eagle3";
    if (low.includes("dflash")) return "draft-dflash";
    return "draft";
  }

  function populateAuxiliarySelectors(curMmproj, curDraft) {
    const selMm = $("tuneMmproj");
    if (selMm) {
      const mmVal = String(curMmproj || "").trim();
      selMm.replaceChildren();
      selMm.add(new Option("Off (Text Only)", ""));
      const mms = state.localModels.filter((m) => m.kind === "mmproj");
      mms.forEach((m) => {
        const lbl = `${m.id} (${Number(m.sizeGB || 0).toFixed(2)} GB)`;
        selMm.add(new Option(lbl, m.id));
      });
      if (mmVal && !mms.some((m) => m.id.toLowerCase() === mmVal.toLowerCase())) {
        selMm.add(new Option(`${mmVal} (missing)`, mmVal));
      } else if (mmVal) {
        const hit = mms.find((m) => m.id.toLowerCase() === mmVal.toLowerCase());
        if (hit) selMm.value = hit.id;
      }
      if (mmVal && (!selMm.value || selMm.value.toLowerCase() !== mmVal.toLowerCase())) {
        selMm.value = mmVal;
      } else if (!mmVal) {
        selMm.value = "";
      }
    }

    const selDr = $("tuneDraft");
    if (selDr) {
      const drVal = String(curDraft || "").trim();
      selDr.replaceChildren();
      selDr.add(new Option("Off", ""));
      const drs = state.localModels.filter((m) => m.kind === "draft");
      drs.forEach((m) => {
        const lbl = `${m.id} (${Number(m.sizeGB || 0).toFixed(2)} GB)`;
        selDr.add(new Option(lbl, m.id));
      });
      if (drVal && !drs.some((m) => m.id.toLowerCase() === drVal.toLowerCase())) {
        selDr.add(new Option(`${drVal} (missing)`, drVal));
      } else if (drVal) {
        const hit = drs.find((m) => m.id.toLowerCase() === drVal.toLowerCase());
        if (hit) selDr.value = hit.id;
      }
      if (drVal && (!selDr.value || selDr.value.toLowerCase() !== drVal.toLowerCase())) {
        selDr.value = drVal;
      } else if (!drVal) {
        selDr.value = "";
      }
    }
  }

  function upsertFlag(flags, pattern, replacement) {
    if (pattern.test(flags)) {
      return flags.replace(pattern, (m, prefix) => (replacement ? `${prefix}${replacement}` : "")).replace(/\s{2,}/g, " ").trim();
    }
    return replacement ? `${flags.trim()} ${replacement}`.trim() : flags.trim();
  }

  function extractModelFileFromFlags(flags) {
    const f = String(flags || "");
    const m = f.match(/(?:^|\s)(?:-m|--model)\s+(?:"([^"]+)"|'([^']+)'|(\S+))/);
    const raw = (m && (m[1] || m[2] || m[3])) || "";
    if (!raw) return "";
    return raw.replace(/^.*[/\\]/, "").toLowerCase();
  }

  function getActiveModelMeta() {
    const flags = ($("cfgFlags") && $("cfgFlags").value) || "";
    const modelBase = extractModelFileFromFlags(flags);
    if (modelBase) {
      const lm = state.localModels.find((m) => String(m.id || "").toLowerCase() === modelBase);
      if (lm && lm.maxContext) {
        return {
          maxContext: lm.maxContext || 0,
          blockCount: lm.blockCount || 0,
          expertCount: lm.expertCount || 0,
          expertUsedCount: lm.expertUsedCount || 0,
          kvBytesPerTokenF16: lm.kvBytesPerTokenF16 || 0,
          sizeGB: lm.sizeGB || 0,
          name: lm.name || ""
        };
      }
      const pm = state.presets.find((p) => p.primaryFile && p.primaryFile.toLowerCase() === modelBase && p.maxContext);
      if (pm) {
        return {
          maxContext: pm.maxContext || 0,
          blockCount: pm.blockCount || 0,
          expertCount: pm.expertCount || 0,
          expertUsedCount: pm.expertUsedCount || 0,
          kvBytesPerTokenF16: pm.kvBytesPerTokenF16 || 0,
          sizeGB: pm.sizeGB || 0,
          name: pm.name || ""
        };
      }
    }
    const sel = state.presets.find((p) => p.id === state.selectedPresetId);
    if (sel && (sel.maxContext || sel.kvBytesPerTokenF16)) {
      return {
        maxContext: sel.maxContext || 0,
        blockCount: sel.blockCount || 0,
        expertCount: sel.expertCount || 0,
        expertUsedCount: sel.expertUsedCount || 0,
        kvBytesPerTokenF16: sel.kvBytesPerTokenF16 || 0,
        sizeGB: sel.sizeGB || 0,
        name: sel.name || ""
      };
    }
    const statusMax = (state.status && state.status.modelMaxContext) || 0;
    return { maxContext: statusMax, blockCount: 0, expertCount: 0, expertUsedCount: 0, kvBytesPerTokenF16: 0, sizeGB: 0, name: "" };
  }

  function renderContextChips(currentCtxStr) {
    const meta = getActiveModelMeta();
    const maxCtx = meta.maxContext || 0;
    const lbl = $("lblModelMaxCtx");
    if (lbl) {
      if (maxCtx > 0) {
        setText(lbl, `Model Max: ${fmtCtxShort(maxCtx)} (${fmtInt(maxCtx)} tokens)`);
        lbl.title = "Native maximum context window read directly from this GGUF model's header";
      } else {
        setText(lbl, "Model Max: Auto");
        lbl.title = "Context window ceiling";
      }
    }

    const maxProfBtn = $("btnProfileMaxCtx");
    if (maxProfBtn) {
      setText(maxProfBtn, maxCtx > 0 ? `🌌 ${fmtCtxShort(maxCtx)} Max Context` : "🌌 Max Context");
    }

    const ladder = [8192, 16384, 32768, 65536, 131072, 262144, 524288, 1048576, 2097152];
    let steps = [];
    if (maxCtx > 0) {
      steps = ladder.filter((v) => v <= maxCtx);
      const last = steps[steps.length - 1] || 0;
      if (last === 0 || Math.abs(maxCtx - last) / maxCtx > 0.04) {
        steps.push(maxCtx);
      }
    } else {
      steps = [8192, 16384, 32768, 65536, 131072];
    }

    const chipsEl = $("ctxChips");
    if (!chipsEl) return;
    const key = `${steps.join(",")}|${maxCtx}`;
    if (chipsEl.dataset.key !== key) {
      chipsEl.dataset.key = key;
      chipsEl.innerHTML = steps.map((v, idx) => {
        const isMax = maxCtx > 0 && idx === steps.length - 1 && Math.abs(v - maxCtx) / maxCtx < 0.04;
        const label = isMax ? `★ ${fmtCtxShort(v)} Max` : fmtCtxShort(v);
        const title = isMax ? `Set to model's full native ${fmtInt(v)}-token context window` : `Set context to ${fmtInt(v)} tokens`;
        return `<button type="button" class="ctx-chip${isMax ? " max-chip" : ""}" data-ctx="${v}" title="${title}">${label}</button>`;
      }).join("");
    }

    const curNum = parseInt(currentCtxStr, 10) || 0;
    [...chipsEl.children].forEach((b) => {
      const bv = parseInt(b.dataset.ctx, 10) || 0;
      const match = curNum > 0 && (bv === curNum || (bv > 0 && Math.abs(bv - curNum) / bv <= 0.03));
      b.classList.toggle("active", match);
    });
  }

  function updateContextFootprint(ctxVal, kvType) {
    const bar = $("ctxFootprintBar");
    if (!bar) return;
    if (!ctxVal || ctxVal <= 0) {
      bar.classList.add("hidden");
      return;
    }
    const meta = getActiveModelMeta();
    const maxCtx = meta.maxContext || 0;
    const kv = (kvType || "").toLowerCase();
    const mult = (kv === "q4_0" || kv === "q4_1") ? 0.31 : (kv === "q8_0" ? 0.54 : 1.0);
    const kvLabel = kv ? kv : "f16";
    const bytesPerTok = meta.kvBytesPerTokenF16 > 0 ? meta.kvBytesPerTokenF16 : 163840;
    const kvGB = (ctxVal * bytesPerTok * mult) / 1073741824;
    const words = Math.round(ctxVal * 0.75);
    const pages = Math.max(1, Math.round(words / 350));

    const ramTotalGB = (state.status && state.status.ramTotalGB) || (state.advisorReport && state.advisorReport.hardware && state.advisorReport.hardware.ramTotalGB) || 0;
    const vramTotalGB = (state.status && state.status.vramTotalMiB) ? (state.status.vramTotalMiB / 1024) : 0;
    const isUnified = !!(state.status && state.status.unifiedMemory);
    const curFlags = ($("cfgFlags") && $("cfgFlags").value) || "";
    const curNgl = readFlagVal(curFlags, /(?:^|\s)(?:-ngl|--n-gpu-layers|--gpu-layers)\s+(\S+)/);
    const curNcmoe = readFlagVal(curFlags, /(?:^|\s)(?:-ncmoe|--n-cpu-moe)\s+(\d+)/);
    const rigidFullGpu = curNgl !== "" && curNgl !== "auto" && (curNgl === "all" || parseInt(curNgl, 10) >= 90) && !curNcmoe;
    const vramOverflowRisk = !isUnified && vramTotalGB > 0 && rigidFullGpu && ((meta.sizeGB || 0) + kvGB > vramTotalGB * 0.92);

    const exceedsNative = maxCtx > 0 && ctxVal > maxCtx;
    const needQ4Hint = ctxVal >= 262144 && kv !== "q4_0";
    const heavyMem = ramTotalGB > 0 && kvGB > ramTotalGB * 0.6;

    bar.className = "ctx-footprint" + (exceedsNative || heavyMem || vramOverflowRisk ? " heavy" : (needQ4Hint ? " warn" : ""));
    const kvStr = kvGB >= 10 ? kvGB.toFixed(1) : kvGB.toFixed(2);
    let extraNote = "";
    if (exceedsNative) {
      extraNote = ` · ⚠ Exceeds model native ${fmtCtxShort(maxCtx)} limit`;
    } else if (vramOverflowRisk) {
      extraNote = ` · ⚠ Exceeds ${vramTotalGB.toFixed(0)} GB VRAM with -ngl ${curNgl} — enable Auto-Fit (--fit on)`;
    } else if (heavyMem) {
      extraNote = kv === "q4_0"
        ? ` · Heavy for ${ramTotalGB.toFixed(0)} GB RAM (consider a smaller context window)`
        : ` · Heavy for ${ramTotalGB.toFixed(0)} GB RAM (try q4_0 KV or lower context)`;
    }
    const actionBtns = [];
    if (vramOverflowRisk) {
      actionBtns.push(`<button type="button" class="mini-btn accent" id="btnQuickAutoFit" style="height:22px;font-size:10.5px;">Enable Auto-Fit (--fit on)</button>`);
    }
    if (needQ4Hint) {
      actionBtns.push(`<button type="button" class="mini-btn accent" id="btnQuickQ4Kv" style="height:22px;font-size:10.5px;">Enable q4_0 KV Compression</button>`);
    }

    bar.innerHTML = `
      <span class="ctx-fp-text">≈ <strong>${fmtInt(words)}</strong> words (~${fmtInt(pages)} pages) · Est. KV cache: <strong>~${kvStr} GB</strong> (${escHtml(kvLabel)})${escHtml(extraNote)}</span>
      <span style="display:inline-flex;gap:5px;flex-wrap:wrap;">${actionBtns.join("")}</span>
    `;
    const btnFit = $("btnQuickAutoFit");
    if (btnFit) {
      btnFit.onclick = () => {
        applyTunerChange("ngl", "auto");
        toast("Enabled Auto-Fit (--fit on) so GPU layers spill safely to RAM instead of OOM");
      };
    }
    const btn = $("btnQuickQ4Kv");
    if (btn) {
      btn.onclick = () => {
        applyTunerChange("kv", "q4_0");
        toast("Enabled q4_0 KV cache compression (~69% memory savings)");
      };
    }
  }

  function syncControlsFromFlags(flags) {
    const ctx = readFlagVal(flags, /(?:^|\s)(?:-c|--ctx-size)\s+(\d+)/);
    const port = readFlagVal(flags, /(?:^|\s)(?:--port|-p)\s+(\d+)/);
    const ngl = readFlagVal(flags, /(?:^|\s)(?:-ngl|--n-gpu-layers|--gpu-layers)\s+(\S+)/);
    const ncmoe = readFlagVal(flags, /(?:^|\s)(?:-ncmoe|--n-cpu-moe)\s+(\d+)/);
    const t = readFlagVal(flags, /(?:^|\s)(?:-t|--threads)\s+(\d+)/);
    const tb = readFlagVal(flags, /(?:^|\s)(?:-tb|--threads-batch)\s+(\d+)/);
    const kv = readFlagVal(flags, /(?:^|\s)(?:-ctk|--cache-type-k)\s+(\S+)/);
    const temp = readFlagVal(flags, /(?:^|\s)--temp\s+([0-9.]+)/);
    const topP = readFlagVal(flags, /(?:^|\s)--top-p\s+([0-9.]+)/);
    const topK = readFlagVal(flags, /(?:^|\s)--top-k\s+(\d+)/);
    const mmproj = readQuotedFlagVal(flags, "--mmproj");
    const draft = readQuotedFlagVal(flags, "(?:--spec-draft-model|-md)");

    if (document.activeElement !== $("tuneCtx")) $("tuneCtx").value = ctx;
    if (document.activeElement !== $("tunePort")) $("tunePort").value = port || "9931";
    if (document.activeElement !== $("tuneNgl")) $("tuneNgl").value = ngl === "auto" ? "" : ngl;
    if (document.activeElement !== $("tuneNcmoe")) $("tuneNcmoe").value = ncmoe;
    if (document.activeElement !== $("tuneT")) $("tuneT").value = t;
    if (document.activeElement !== $("tuneTb")) $("tuneTb").value = tb;
    $("tuneKv").value = kv;
    if (document.activeElement !== $("tuneTemp")) $("tuneTemp").value = temp;
    if (document.activeElement !== $("tuneTopP")) $("tuneTopP").value = topP;
    if (document.activeElement !== $("tuneTopK")) $("tuneTopK").value = topK;
    populateAuxiliarySelectors(mmproj, draft);

    renderContextChips(ctx);
    updateContextFootprint(parseInt(ctx, 10) || 0, kv);
  }

  function applyTunerChange(kind, val) {
    let f = $("cfgFlags").value;
    const v = String(val || "").trim();
    if (kind === "ctx") {
      f = upsertFlag(f, /(^|\s)(?:-c|--ctx-size)\s+\d+/, v ? `-c ${v}` : "");
      // When selecting ultra-long context (>=256K) on tight discrete VRAM without MoE offload, enable Auto-Fit + Q4 KV
      const ctxNum = parseInt(v, 10) || 0;
      const vramGB = (state.status && state.status.vramTotalMiB) ? (state.status.vramTotalMiB / 1024) : 0;
      const isUnified = !!(state.status && state.status.unifiedMemory);
      const hasNcmoe = /(?:^|\s)(?:-ncmoe|--n-cpu-moe)\s+\d+/.test(f);
      if (ctxNum >= 262144 && !isUnified && vramGB > 0 && vramGB <= 16 && !hasNcmoe) {
        f = upsertFlag(f, /(^|\s)(?:-ngl|--n-gpu-layers|--gpu-layers)\s+\S+/, "");
        f = upsertFlag(f, /(^|\s)(?:-fit|--fit)\s+\S+/, "--fit on");
        f = upsertFlag(f, /(^|\s)(?:-ctk|--cache-type-k)\s+\S+/, "-ctk q4_0");
        f = upsertFlag(f, /(^|\s)(?:-ctv|--cache-type-v)\s+\S+/, "-ctv q4_0");
      }
    }
    else if (kind === "port") f = upsertFlag(f, /(^|\s)(?:--port|-p)\s+\d+/, v ? `--port ${v}` : "");
    else if (kind === "ngl") {
      if (!v || v.toLowerCase() === "auto") {
        f = upsertFlag(f, /(^|\s)(?:-ngl|--n-gpu-layers|--gpu-layers)\s+\S+/, "");
        f = upsertFlag(f, /(^|\s)(?:-fit|--fit)\s+\S+/, "--fit on");
      } else {
        f = upsertFlag(f, /(^|\s)(?:-ngl|--n-gpu-layers|--gpu-layers)\s+\S+/, `-ngl ${v}`);
      }
    }
    else if (kind === "ncmoe") f = upsertFlag(f, /(^|\s)(?:-ncmoe|--n-cpu-moe)\s+\d+/, v ? `-ncmoe ${v}` : "");
    else if (kind === "t") f = upsertFlag(f, /(^|\s)(?:-t|--threads)\s+\d+/, v ? `-t ${v}` : "");
    else if (kind === "tb") f = upsertFlag(f, /(^|\s)(?:-tb|--threads-batch)\s+\d+/, v ? `-tb ${v}` : "");
    else if (kind === "kv") {
      f = upsertFlag(f, /(^|\s)(?:-ctk|--cache-type-k)\s+\S+/, v ? `-ctk ${v}` : "");
      f = upsertFlag(f, /(^|\s)(?:-ctv|--cache-type-v)\s+\S+/, v ? `-ctv ${v}` : "");
    } else if (kind === "temp") f = upsertFlag(f, /(^|\s)--temp\s+[0-9.]+/, v ? `--temp ${v}` : "");
    else if (kind === "topP") f = upsertFlag(f, /(^|\s)--top-p\s+[0-9.]+/, v ? `--top-p ${v}` : "");
    else if (kind === "topK") f = upsertFlag(f, /(^|\s)--top-k\s+\d+/, v ? `--top-k ${v}` : "");
    else if (kind === "mmproj") {
      f = f.replace(/(^|\s)--mmproj\s+(?:"[^"]+"|'[^']+'|\S+)/g, "").replace(/\s{2,}/g, " ").trim();
      state.mmprojExplicitOff = !v;
      if (v) {
        const mRe = /((?:^|\s)(?:-m|--model)\s+(?:"[^"]+"|'[^']+'|\S+))/;
        if (mRe.test(f)) {
          f = f.replace(mRe, `$1 --mmproj "${v}"`);
        } else {
          f = `--mmproj "${v}" ${f}`.trim();
        }
      }
    } else if (kind === "draft") {
      f = f
        .replace(/(^|\s)(?:--spec-draft-model|-md)\s+(?:"[^"]+"|'[^']+'|\S+)/g, "")
        .replace(/(^|\s)--spec-type\s+\S+/g, "")
        .replace(/(^|\s)--spec-draft-ngl\s+\S+/g, "")
        .replace(/\s{2,}/g, " ")
        .trim();
      if (v) {
        const st = inferDraftSpecType(v);
        f = `${f} --spec-draft-model "${v}" --spec-type ${st} --spec-draft-ngl 99`.trim();
      }
    }
    $("cfgFlags").value = f;
    syncControlsFromFlags(f);
    markConfigDirty(true);
  }

  function hideOptSummary() {
    const bar = $("optSummaryBar");
    if (!bar) return;
    bar.classList.add("hidden");
    bar.innerHTML = "";
  }

  function renderOptSummary(res) {
    const bar = $("optSummaryBar");
    if (!bar || !res) return;
    const badges = toArr(res.badges)
      .map((b) => `<span class="pill moe">${escHtml(b)}</span>`)
      .join("");
    const items = toArr(res.explanation)
      .map((line) => `<li>${escHtml(line)}</li>`)
      .join("");
    bar.innerHTML = `
      <div class="opt-sum-head">
        <span class="opt-sum-title">⚡ ${escHtml(res.headline || "Hardware-Optimized Flags")}</span>
        <span class="opt-sum-meta">~${Number(res.estimatedVramGB || 0).toFixed(1)} GB VRAM · ${Number(res.estimatedRamGB || 0).toFixed(1)} GB RAM</span>
      </div>
      ${badges ? `<div class="opt-sum-badges">${badges}</div>` : ""}
      ${items ? `<ul class="opt-sum-list">${items}</ul>` : ""}
    `;
    bar.classList.remove("hidden");
  }

  async function applySmartProfile(profile) {
    let f = $("cfgFlags").value;
    const meta = getActiveModelMeta();
    const hasModelFlag = /(?:^|\s)(?:-m|--model)\s+\S+/.test(f);
    if (hasModelFlag) {
      const payload = {
        presetId: state.selectedPresetId || "",
        flags: f,
        profile: profile || "auto",
      };
      const selMm = $("tuneMmproj") ? $("tuneMmproj").value.trim() : "";
      if (selMm) {
        payload.mmprojPath = selMm;
      } else if (state.selectedPresetId === "qwen4-text" || state.mmprojExplicitOff) {
        payload.mmprojPath = "__none__";
      }
      const selDr = $("tuneDraft") ? $("tuneDraft").value.trim() : "";
      if (selDr) payload.draftPath = selDr;
      if (profile === "maxctx" && meta.maxContext > 0) {
        payload.targetContext = meta.maxContext;
      }
      try {
        const resp = await apiFetch("/api/optimize-flags", {
          method: "POST",
          headers: { "Content-Type": "application/json; charset=utf-8" },
          body: JSON.stringify(payload),
        }, true);
        if (resp.ok) {
          const res = await resp.json();
          if (res.ok && res.flags) {
            $("cfgFlags").value = res.flags;
            syncControlsFromFlags(res.flags);
            markConfigDirty(true);
            renderOptSummary(res);
            toast(`${res.headline || "Applied optimized profile"} — click Save Changes or Save & Restart`);
            return;
          }
        }
      } catch {
        // Fallback to client-side heuristic below
      }
    }

    const vramGB = (state.status && state.status.vramTotalMiB) ? (state.status.vramTotalMiB / 1024) : 0;
    const isUnified = !!(state.status && state.status.unifiedMemory);
    const hasNcmoe = /(?:^|\s)(?:-ncmoe|--n-cpu-moe)\s+\d+/.test(f);
    const tightVram = !isUnified && vramGB > 0 && !hasNcmoe && ((meta.sizeGB || 0) + 1.5 > vramGB);

    if (profile === "speed" || profile === "auto") {
      if (tightVram) {
        f = upsertFlag(f, /(^|\s)(?:-ngl|--n-gpu-layers|--gpu-layers)\s+\S+/, "");
        f = upsertFlag(f, /(^|\s)(?:-fit|--fit)\s+\S+/, "--fit on");
      } else {
        f = upsertFlag(f, /(^|\s)(?:-ngl|--n-gpu-layers|--gpu-layers)\s+\S+/, "-ngl 99");
      }
      f = upsertFlag(f, /(^|\s)(?:-fa|--flash-attn)\s+\S+/, "-fa on");
      f = upsertFlag(f, /(^|\s)(?:-c|--ctx-size)\s+\d+/, "-c 16384");
      f = upsertFlag(f, /(^|\s)(?:-ctk|--cache-type-k)\s+\S+/, "-ctk q8_0");
      f = upsertFlag(f, /(^|\s)(?:-ctv|--cache-type-v)\s+\S+/, "-ctv q8_0");
      toast(profile === "auto" ? "Applied ⚡ Auto-Optimize profile — click Save Changes" : "Applied ⚡ Max speed profile — click Save Changes or Save & Restart");
    } else if (profile === "balanced") {
      f = upsertFlag(f, /(^|\s)(?:-ngl|--n-gpu-layers|--gpu-layers)\s+\S+/, "");
      f = upsertFlag(f, /(^|\s)(?:-fit|--fit)\s+\S+/, "--fit on");
      f = upsertFlag(f, /(^|\s)(?:-fa|--flash-attn)\s+\S+/, "-fa on");
      f = upsertFlag(f, /(^|\s)(?:-c|--ctx-size)\s+\d+/, "-c 32768");
      f = upsertFlag(f, /(^|\s)(?:-ctk|--cache-type-k)\s+\S+/, "-ctk q8_0");
      f = upsertFlag(f, /(^|\s)(?:-ctv|--cache-type-v)\s+\S+/, "-ctv q8_0");
      toast("Applied ⚖ Balanced Auto-Fit profile — click Save Changes");
    } else if (profile === "context") {
      if (!hasNcmoe) {
        f = upsertFlag(f, /(^|\s)(?:-ngl|--n-gpu-layers|--gpu-layers)\s+\S+/, "");
        f = upsertFlag(f, /(^|\s)(?:-fit|--fit)\s+\S+/, "--fit on");
      }
      f = upsertFlag(f, /(^|\s)(?:-fa|--flash-attn)\s+\S+/, "-fa on");
      f = upsertFlag(f, /(^|\s)(?:-c|--ctx-size)\s+\d+/, "-c 65536");
      f = upsertFlag(f, /(^|\s)(?:-ctk|--cache-type-k)\s+\S+/, "-ctk q4_0");
      f = upsertFlag(f, /(^|\s)(?:-ctv|--cache-type-v)\s+\S+/, "-ctv q4_0");
      toast("Applied 📚 64K Long Context profile (Auto-Fit + Q4 KV)");
    } else if (profile === "maxctx") {
      const targetCtx = meta.maxContext > 0 ? meta.maxContext : 131072;
      if (!hasNcmoe && !isUnified) {
        f = upsertFlag(f, /(^|\s)(?:-ngl|--n-gpu-layers|--gpu-layers)\s+\S+/, "");
        f = upsertFlag(f, /(^|\s)(?:-fit|--fit)\s+\S+/, "--fit on");
      }
      f = upsertFlag(f, /(^|\s)(?:-fa|--flash-attn)\s+\S+/, "-fa on");
      f = upsertFlag(f, /(^|\s)(?:-c|--ctx-size)\s+\d+/, `-c ${targetCtx}`);
      f = upsertFlag(f, /(^|\s)(?:-ctk|--cache-type-k)\s+\S+/, "-ctk q4_0");
      f = upsertFlag(f, /(^|\s)(?:-ctv|--cache-type-v)\s+\S+/, "-ctv q4_0");
      toast(`Applied 🌌 ${fmtCtxShort(targetCtx)} Max Context profile (Auto-Fit + Q4 KV)`);
    } else if (profile === "unified") {
      f = upsertFlag(f, /(^|\s)(?:-ngl|--n-gpu-layers|--gpu-layers)\s+\S+/, "-ngl 99");
      f = upsertFlag(f, /(^|\s)(?:-fa|--flash-attn)\s+\S+/, "-fa on");
      f = upsertFlag(f, /(^|\s)(?:-c|--ctx-size)\s+\d+/, "-c 32768");
      f = upsertFlag(f, /(^|\s)(?:-ctk|--cache-type-k)\s+\S+/, "-ctk q8_0");
      f = upsertFlag(f, /(^|\s)(?:-ctv|--cache-type-v)\s+\S+/, "-ctv q8_0");
      toast("Applied 🔋 Unified / ARM Optimal profile (32K + Flash Attn + Q8 KV)");
    } else if (profile === "safe") {
      f = upsertFlag(f, /(^|\s)(?:-ngl|--n-gpu-layers|--gpu-layers)\s+\S+/, "");
      f = upsertFlag(f, /(^|\s)(?:-fit|--fit)\s+\S+/, "--fit on");
      f = upsertFlag(f, /(^|\s)(?:-fa|--flash-attn)\s+\S+/, "-fa on");
      f = upsertFlag(f, /(^|\s)(?:-c|--ctx-size)\s+\d+/, "-c 8192");
      f = upsertFlag(f, /(^|\s)(?:-ctk|--cache-type-k)\s+\S+/, "-ctk q4_0");
      f = upsertFlag(f, /(^|\s)(?:-ctv|--cache-type-v)\s+\S+/, "-ctv q4_0");
      toast("Applied 🛡 Low VRAM (8K Auto-Fit + Q4 cache)");
    }
    $("cfgFlags").value = f;
    syncControlsFromFlags(f);
    markConfigDirty(true);
  }

  async function autoFixMemoryAndLaunch() {
    let f = ($("cfgFlags") && $("cfgFlags").value) || (state.config && state.config.flags) || "";
    if (!f) { toast("No launch flags loaded yet"); return; }

    let appliedBackend = false;
    if (/(?:^|\s)(?:-m|--model)\s+\S+/.test(f)) {
      try {
        const resp = await apiFetch("/api/optimize-flags", {
          method: "POST",
          headers: { "Content-Type": "application/json; charset=utf-8" },
          body: JSON.stringify({
            presetId: state.selectedPresetId || "",
            flags: f,
            profile: "safe",
          }),
        }, true);
        if (resp.ok) {
          const res = await resp.json();
          if (res.ok && res.flags) {
            f = res.flags;
            renderOptSummary(res);
            appliedBackend = true;
            toast(`Auto-Fixed VRAM: ${res.headline || "Safe Auto-Fit profile"} — launching…`);
          }
        }
      } catch {
        // Fallback below
      }
    }

    if (!appliedBackend) {
      const curCtx = parseInt(readFlagVal(f, /(?:^|\s)(?:-c|--ctx-size)\s+(\d+)/), 10) || 16384;
      const vramGB = (state.status && state.status.vramTotalMiB) ? (state.status.vramTotalMiB / 1024) : 8;
      const hasNcmoe = /(?:^|\s)(?:-ncmoe|--n-cpu-moe)\s+\d+/.test(f);

      if (!hasNcmoe) {
        f = upsertFlag(f, /(^|\s)(?:-ngl|--n-gpu-layers|--gpu-layers)\s+\S+/, "");
        f = upsertFlag(f, /(^|\s)(?:-fit|--fit)\s+\S+/, "--fit on");
      }
      f = upsertFlag(f, /(^|\s)(?:-fa|--flash-attn)\s+\S+/, "-fa on");
      f = upsertFlag(f, /(^|\s)(?:-ctk|--cache-type-k)\s+\S+/, "-ctk q4_0");
      f = upsertFlag(f, /(^|\s)(?:-ctv|--cache-type-v)\s+\S+/, "-ctv q4_0");

      let nextCtx = curCtx;
      const safeCap = vramGB <= 10 ? 32768 : (vramGB <= 18 ? 65536 : 131072);
      if (curCtx > safeCap) {
        nextCtx = safeCap;
      } else if (curCtx > 8192) {
        nextCtx = Math.max(8192, Math.floor(curCtx / 2));
      }
      f = upsertFlag(f, /(^|\s)(?:-c|--ctx-size)\s+\d+/, `-c ${nextCtx}`);
      toast(`Auto-Fixed VRAM: --fit on, q4_0 KV, ${fmtCtxShort(nextCtx)} context — launching…`);
    }

    $("cfgFlags").value = f;
    syncControlsFromFlags(f);
    await apiFetch("/api/clear-error", { method: "POST" }, false).catch(() => {});
    const saved = await saveConfig(false);
    if (saved) await togglePower();
  }

  function updateSaveStatePill() {
    const el = $("cfgSaveState");
    if (!el) return;
    if (state.configDirty) {
      el.className = "save-state-pill dirty";
      el.title = "You have unsaved tuning changes — click Save Changes to persist to disk.";
      setText(el, "● Unsaved changes");
      return;
    }
    const s = state.status || {};
    const running = s.status === "ready" || s.status === "generating" || s.status === "loading";
    if (running && s.pendingRestart) {
      el.className = "save-state-pill pending";
      el.title = "Saved to disk. Click Save & Restart to apply to the running AI server.";
      setText(el, "✓ Saved · Restart to apply");
      return;
    }
    el.className = "save-state-pill saved";
    el.title = "All preset changes are saved to config.json.";
    setText(el, state.lastSavedAt ? `✓ Saved (${state.lastSavedAt})` : "✓ Saved");
  }

  function markConfigDirty(dirty) {
    state.configDirty = dirty;
    $("dotConfigDirty").classList.toggle("hidden", !dirty);
    updateSaveStatePill();
  }

  async function loadConfig(opts) {
    try {
      const r = await apiFetch("/api/config", { cache: "no-store" }, false);
      const j = await r.json();
      state.config = j;
      state.presets = toArr(j.presets);
      if (!(opts && opts.preserveDirty && state.configDirty)) {
        state.selectedPresetId = j.activePreset || (state.presets[0] && state.presets[0].id) || "";
        state.mmprojExplicitOff = false;
        $("cfgExe").value = j.llamaServer || "";
        $("cfgDir").value = j.modelDir || "";
        $("cfgFlags").value = j.flags || "";
        syncControlsFromFlags(j.flags || "");
        markConfigDirty(false);
      }
      updatePathBadges(j.llamaServerExists, j.modelDirExists);
      renderPresetDropdown();
      renderPresetCards();
      renderChatWorkspace();
    } catch {}
  }

  function updatePathBadges(exeOk, dirOk) {
    const be = $("badgeExePath");
    be.textContent = exeOk ? "✓ Found" : "✗ Missing";
    be.className = "path-badge " + (exeOk ? "ok" : "bad");
    const bd = $("badgeDirPath");
    bd.textContent = dirOk ? "✓ Found" : "✗ Missing";
    bd.className = "path-badge " + (dirOk ? "ok" : "bad");
  }

  function renderPresetDropdown() {
    const sel = $("quickPreset");
    sel.replaceChildren();
    sel.disabled = !state.presets.some((p) => p.available !== false);
    if (!state.presets.length) sel.add(new Option("No model", ""));
    state.presets.forEach((p) => {
      const opt = document.createElement("option");
      opt.value = p.id;
      opt.textContent = p.name + (p.available === false ? " (missing)" : "");
      opt.disabled = p.available === false;
      if (p.id === state.selectedPresetId) opt.selected = true;
      sel.appendChild(opt);
    });
  }

  function renderPresetCards() {
    const box = $("presetCards");
    box.innerHTML = "";
    state.presets.forEach((p) => {
      const card = document.createElement("button");
      card.type = "button";
      card.className = "preset-card" + (p.id === state.selectedPresetId ? " selected" : "");
      card.disabled = p.available === false;
      card.innerHTML = `
        <div class="pc-top">
          <span class="pc-name">${escHtml(p.name)}</span>
          <span class="pc-status ${p.available ? "ok" : "missing"}">${p.available ? "Ready" : "Missing"}</span>
        </div>
        <div class="pc-sub">${escHtml(p.subtitle || "")}</div>
        <div class="pc-tags">
          ${p.badge ? `<span class="pc-tag">${escHtml(p.badge)}</span>` : ""}
          ${p.sizeGB ? `<span class="pc-tag">${p.sizeGB} GB</span>` : ""}
          ${p.context ? `<span class="pc-tag">${escHtml(fmtCtxShort(p.context))} ctx</span>` : ""}
          ${p.maxContext && p.maxContext > (p.context || 0) ? `<span class="pc-tag">Max ${escHtml(fmtCtxShort(p.maxContext))}</span>` : ""}
          ${p.vision ? `<span class="pc-tag">Vision</span>` : ""}
          ${p.customized ? `<span class="pc-tag custom">Customized</span>` : ""}
        </div>
      `;
      card.onclick = () => {
        if (p.id === state.selectedPresetId) {
          // Do not overwrite user's unsaved edits when clicking the already-active preset card
          return;
        }
        state.selectedPresetId = p.id;
        state.mmprojExplicitOff = false;
        $("cfgFlags").value = p.flags;
        syncControlsFromFlags(p.flags);
        renderPresetCards();
        renderPresetDropdown();
        markConfigDirty(true);
        hideOptSummary();
      };
      box.appendChild(card);
    });
  }

  async function saveConfig(andRestart) {
    const flags = $("cfgFlags").value.trim();
    const portNum = parseInt($("tunePort").value, 10) || 9931;
    const body = {
      llamaServer: $("cfgExe").value.trim(),
      modelDir: $("cfgDir").value.trim(),
      flags,
      serverPort: portNum,
      activePreset: state.selectedPresetId || ""
    };
    const btnSave = $("btnSaveConfig");
    try {
      const r = await apiFetch("/api/config", {
        method: "POST",
        headers: { "Content-Type": "application/json; charset=utf-8" },
        body: JSON.stringify(body)
      }, true);
      const j = await r.json();
      if (!j.ok) { toast(j.error || "Save failed"); return false; }
      if (Array.isArray(j.presets)) {
        state.presets = j.presets;
        renderPresetCards();
        renderPresetDropdown();
      }
      if (j.savedAt) state.lastSavedAt = j.savedAt;
      updatePathBadges(j.llamaServerExists, j.modelDirExists);
      markConfigDirty(false);
      await pollStatus();
      updateSaveStatePill();
      if (andRestart) {
        await restartServer();
      } else {
        const running = state.status && (state.status.status === "ready" || state.status.status === "generating");
        toast(running ? "Saved to disk! Click Save & Restart Server to apply to the running model." : "Saved changes to disk!");
        if (btnSave) {
          btnSave.textContent = "✓ Saved!";
          clearTimeout(saveConfig._t);
          saveConfig._t = setTimeout(() => { btnSave.textContent = "Save Changes"; }, 1800);
        }
      }
      return true;
    } catch {
      toast("Failed to save configuration");
      return false;
    }
  }

  async function resetActivePreset() {
    const id = state.selectedPresetId;
    if (!id) return;
    try {
      const r = await apiFetch("/api/config", {
        method: "POST",
        headers: { "Content-Type": "application/json; charset=utf-8" },
        body: JSON.stringify({ resetPreset: id, activePreset: id })
      }, true);
      const j = await r.json();
      if (!j.ok) { toast(j.error || "Reset failed"); return; }
      if (Array.isArray(j.presets)) state.presets = j.presets;
      if (j.flags) {
        $("cfgFlags").value = j.flags;
        syncControlsFromFlags(j.flags);
      }
      if (j.savedAt) state.lastSavedAt = j.savedAt;
      renderPresetCards();
      renderPresetDropdown();
      markConfigDirty(false);
      state.mmprojExplicitOff = false;
      hideOptSummary();
      await pollStatus();
      toast("Restored factory default flags for this preset");
    } catch {
      toast("Could not reset preset");
    }
  }

  /* ---------- Multi-Turn Chat & Speed Studio (120fps rAF Coalesced) ---------- */
  // Commit each finished Markdown line once. Only the active text node grows between frames.
  function createReplyRenderer(body) {
    let line = null;
    let code = null;
    let fenceLength = 0;

    function endLine(newline) {
      const raw = line.data.replace(/\r$/, "");
      const fence = /^ {0,3}(`{3,})([\w.+#-]*)[ \t]*$/.exec(raw);
      if (fence && !code) {
        const wrap = document.createElement("div");
        wrap.className = "code-wrap";
        wrap.innerHTML = '<div class="code-head"><span></span><button type="button" class="code-copy">Copy</button></div><pre><code></code></pre>';
        wrap.querySelector("span").textContent = fence[2] || "code";
        code = wrap.querySelector("code");
        fenceLength = fence[1].length;
        line.replaceWith(wrap);
      } else if (code && fence && !fence[2] && fence[1].length >= fenceLength) {
        line.remove();
        code = null;
      } else {
        if (code) {
          if (newline) line.appendData("\n");
        } else if (/^#{2,3}\s|^\s*[-*]\s|`|\*\*/.test(raw)) {
          let html = escHtml(raw).replace(/`([^`]+)`|\*\*([^*]+)\*\*/g, (_, literal, bold) =>
            literal !== undefined ? `<code>${literal}</code>` : `<strong>${bold}</strong>`);
          html = html.replace(/^#{2,3}\s+(.+)$/, '<span class="md-h">$1</span>')
            .replace(/^\s*[-*]\s+(.+)$/, '<span class="md-li">$1</span>');
          const template = document.createElement("template");
          template.innerHTML = html;
          line.replaceWith(template.content);
          if (newline) body.append("\n");
        } else if (newline) {
          line.appendData("\n");
        }
      }
      line = null;
    }

    return {
      append(chunk) {
        if (!chunk) return;
        if (!body.classList.contains("streaming")) {
          body.replaceChildren();
          body.classList.add("streaming");
        }
        const lines = chunk.split("\n");
        for (let i = 0; i < lines.length; i++) {
          if (!line) {
            line = document.createTextNode("");
            (code || body).append(line);
          }
          if (lines[i]) line.appendData(lines[i]);
          if (i < lines.length - 1) endLine(true);
        }
      },
      finish() {
        if (line) endLine(false);
        body.classList.remove("streaming");
      }
    };
  }

  function autoSizeComposer() {
    const ta = $("benchPrompt");
    if (!ta) return;
    ta.style.height = "auto";
    ta.style.height = Math.min(124, Math.max(36, ta.scrollHeight)) + "px";
  }

  const cloudForm = $("cloudForm");
  let cloudProfileLoaded = false;
  let cloudFormEdited = false;
  let cloudBusy = false;

  function renderCloudGPU(cloud) {
    if (!cloud) return;
    state.cloudGPU = cloud;
    const active = cloud.active;
    const ready = cloud.state === "ready";
    $("cloudNavDot").classList.toggle("hidden", cloud.state === "off");
    $("cloudNavDot").classList.toggle("ok", ready);
    $("cloudNavDot").classList.toggle("warn", cloud.state === "connecting");
    setAttr($("cloudNavDot"), "data-kind", cloud.state);
    renderChatWorkspace();
    $("cloudBilling").classList.toggle("hidden", !cloud.reminder);
    if (state.activeView !== "cloud-gpu") return;
    if (!cloudFormEdited && !cloudProfileLoaded && cloud.profile) {
      for (const [name, value] of Object.entries(cloud.profile)) {
        if (cloudForm.elements[name]) cloudForm.elements[name].value = value;
      }
      cloudProfileLoaded = true;
    }
    const connected = cloud.state !== "off";
    const status = $("cloudState");
    setAttr(status, "data-kind", cloud.state);
    setText(status, cloud.state[0].toUpperCase() + cloud.state.slice(1));
    setText($("cloudModel"), cloud.model || "");
    setText($("cloudContext"), cloud.context ? fmtInt(cloud.context) + " context" : "");
    const cost = Number(cloud.cost || 0);
    setText($("cloudSpend"), connected ? fmtUptime(cloud.seconds) + " · $" + cost.toFixed(cost > 0 && cost < .01 ? 4 : 2) + " estimated" : "");
    $("cloudError").classList.toggle("hidden", !cloud.error);
    const retry = cloud.retryAt ? " Retrying in " + Math.max(0, cloud.retryAt - Math.floor(Date.now() / 1000)) + "s." : "";
    setText($("cloudError"), (cloud.error || "") + retry);
    $("cloudProfileFields").disabled = connected || cloudBusy;
    $("btnCloudConnect").classList.toggle("hidden", connected);
    $("btnCloudConnect").disabled = cloudBusy;
    $("btnCloudKey").disabled = connected || cloudBusy;
    $("btnCloudDisconnect").classList.toggle("hidden", !connected);
    $("btnCloudDisconnect").disabled = cloudBusy || cloud.state === "disconnecting";
    setText($("btnCloudSelect"), active ? "Use local model" : "Use Cloud GPU");
    $("btnCloudSelect").classList.toggle("hidden", !active && !ready);
    $("btnCloudSelect").disabled = cloudBusy;
  }

  async function cloudRequest(action, data) {
    const response = await apiFetch("/api/cloud-gpu/" + action, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(data || {})
    }, false);
    const result = await response.json();
    if (!response.ok) throw new Error(result.error || "Cloud GPU request failed.");
    return result;
  }

  async function cloudAction(action, data) {
    if (cloudBusy) return;
    cloudBusy = true;
    renderCloudGPU(state.cloudGPU);
    try {
      const updated = await cloudRequest(action, data);
      if (state.status) applyStatus({ ...state.status, cloudGPU: updated });
      else renderCloudGPU(updated);
      pollStatus();
    } catch (err) {
      toast(err.message);
    } finally {
      cloudBusy = false;
      renderCloudGPU(state.cloudGPU);
    }
  }

  cloudForm.addEventListener("input", () => { cloudFormEdited = true; });
  cloudForm.onsubmit = (e) => {
    e.preventDefault();
    const profile = Object.fromEntries(new FormData(cloudForm));
    for (const id of ["sshPort", "remotePort", "localPort", "hourlyRate", "reminderHours"]) profile[id] = Number(profile[id]);
    for (const id of ["name", "host", "user", "keyPath", "alias"]) profile[id] = profile[id].trim();
    cloudAction("connect", profile);
  };
  $("btnCloudDisconnect").onclick = () => cloudAction("disconnect");
  $("btnCloudSelect").onclick = () => cloudAction("select", {cloud: !state.cloudGPU?.active});
  $("chatBackendPicker").onchange = (event) => {
    const cloud = event.target.value === "cloud";
    if (cloud && state.cloudGPU?.state !== "ready") {
      renderChatWorkspace();
      switchView("cloud-gpu");
      return;
    }
    cloudAction("select", {cloud}).finally(renderChatWorkspace);
  };
  cloudForm.addEventListener("invalid", (event) => {
    const details = event.target.closest("details");
    if (details) details.open = true;
  }, true);
  $("cloudPaste").addEventListener("keydown", (event) => {
    if (event.key === "Enter" && !event.isComposing && event.target.value.trim()) {
      event.preventDefault();
      $("btnCloudPaste").click();
    }
  });
  $("btnCloudPaste").onclick = async () => {
    try {
      const dest = await cloudRequest("parse", {command: $("cloudPaste").value});
      for (const id of ["host", "user", "sshPort"]) cloudForm.elements[id].value = dest[id];
      cloudFormEdited = true;
      $("cloudPaste").value = "";
    } catch (err) { toast(err.message); }
  };
  $("btnCloudKey").onclick = async () => {
    const btn = $("btnCloudKey");
    btn.disabled = true;
    try {
      const key = await cloudRequest("key");
      $("cloudPublicKey").value = key.publicKey;
      $("cloudKeyPanel").classList.remove("hidden");
      cloudForm.elements.keyPath.value = key.path;
      cloudFormEdited = true;
    } catch (err) { toast(err.message); }
    finally { btn.disabled = false; }
  };
  $("btnCloudCopyKey").onclick = () => copyText($("cloudPublicKey").value, "Public key copied");

  function chatBackend() {
    const c = state.cloudGPU;
    if (!c?.active) return "local";
    const p = c.profile;
    return [p.host, p.sshPort, p.user, p.remotePort].join("|");
  }

  function renderChatWorkspace() {
    const s = state.status || {};
    const cloud = state.cloudGPU?.active ? state.cloudGPU : null;
    const ready = !state.backendOffline && (cloud ? cloud.state === "ready" : ["ready", "generating"].includes(s.status));
    const picker = $("chatBackendPicker");
    if (picker.value !== (cloud ? "cloud" : "local")) picker.value = cloud ? "cloud" : "local";
    picker.classList.toggle("remote", !!cloud);
    $("btnChat").classList.toggle("hidden", !ready);
    $("chatStarters").classList.toggle("hidden", !ready);
    const visionActive = ready && !!(s.modalities && s.modalities.vision);
    if ($("btnBenchAttach")) $("btnBenchAttach").classList.toggle("hidden", !visionActive);
    const hasChat = $("chatMessages").childElementCount > 0;
    const differentBackend = hasChat && state.chatBackend !== chatBackend();
    $("btnBenchClear").classList.toggle("hidden", !hasChat);
    $("btnBenchClear").toggleAttribute("disabled", !hasChat);
    const hasInput = !!($("benchPrompt").value.trim() || state.chatImages.length > 0);
    $("btnBenchSend").toggleAttribute("disabled", !state.benchRunning &&
      (!ready || differentBackend || !hasInput));
    setAttr($("benchPrompt"), "placeholder", differentBackend ? "Start a new chat for this backend…" : "Write a message…");
    if (hasChat) return;

    const action = $("btnWelcomeLaunch");
    let title = "Start a conversation";
    let subtitle = "";
    let label = "";
    let go = "";
    if (state.backendOffline) {
      title = "Studio is offline";
    } else if (ready) {
      subtitle = (cloud ? cloud.model : s.model) || "";
    } else if (cloud) {
      title = cloud.state === "connecting" ? "Connecting to Cloud GPU…" : "Cloud GPU is offline";
      label = "Cloud GPU";
      go = "cloud-gpu";
    } else if (!s.status) {
      title = "Connecting to Studio…";
    } else if (s.status === "loading") {
      title = "Loading your model…";
    } else if (!s.serverExists || s.engine?.doctor?.missingCudart) {
      title = "Set up the local runtime";
      label = "Open Runtime";
      go = "engine";
    } else if (s.status === "error") {
      title = "The local server stopped";
      label = "View logs";
      go = "console";
    } else if (state.libraryLoaded && !state.presets.some((p) => p.available !== false) &&
      !state.localModels.some((item) => item.kind === "model")) {
      title = "Add a model";
      label = "Discover models";
      go = "hub";
    } else {
      title = "Start your local model";
      label = "Start server";
    }
    setText($("cwTitle"), title);
    setText($("cwSub"), subtitle);
    setText(action, label);
    setAttr(action, "data-goto", go);
    action.classList.toggle("hidden", !label);
  }

  function canSendChat() {
    const cloud = state.cloudGPU;
    if (state.chatBackend && state.chatBackend !== chatBackend()) {
      toast("Start a new chat to use this backend.");
      return false;
    }
    if (cloud?.active ? cloud.state !== "ready" : !["ready", "generating"].includes(state.status?.status)) {
      toast(cloud?.active ? "Connect Cloud GPU first to chat." : "Start the local server to chat.");
      return false;
    }
    return true;
  }

  function renderChatAttachStrip() {
    const strip = $("chatAttachStrip");
    if (!strip) return;
    if (!state.chatImages.length) {
      strip.classList.add("hidden");
      strip.innerHTML = "";
      return;
    }
    strip.innerHTML = state.chatImages
      .map(
        (url, idx) => `
          <div class="chat-attach-thumb">
            <img src="${url}" alt="Attached image ${idx + 1}">
            <button type="button" class="chat-attach-remove" data-rm-img="${idx}" title="Remove image">&times;</button>
          </div>
        `
      )
      .join("");
    strip.classList.remove("hidden");
    strip.querySelectorAll("[data-rm-img]").forEach((btn) => {
      btn.onclick = () => {
        const idx = parseInt(btn.dataset.rmImg, 10);
        if (!Number.isNaN(idx)) {
          state.chatImages.splice(idx, 1);
          renderChatAttachStrip();
          renderChatWorkspace();
        }
      };
    });
  }

  function addChatImageFiles(fileList) {
    const files = Array.from(fileList || []).filter((f) => f.type && f.type.startsWith("image/"));
    if (!files.length) return;
    const slots = Math.max(0, 4 - state.chatImages.length);
    if (slots === 0) {
      toast("Maximum 4 images per message");
      return;
    }
    files.slice(0, slots).forEach((file) => {
      const reader = new FileReader();
      reader.onload = () => {
        if (typeof reader.result === "string") {
          state.chatImages.push(reader.result);
          renderChatAttachStrip();
          renderChatWorkspace();
        }
      };
      reader.readAsDataURL(file);
    });
  }

  async function runBenchPrompt(promptText, opts) {
    const options = opts || {};
    const s = state.status || {};
    if (state.benchRunning || !canSendChat()) return;
    const cloud = state.cloudGPU?.active ? state.cloudGPU : null;
    const attachedImgs = !options.reuseLastUser
      ? state.chatImages.slice()
      : Array.isArray(options.images) ? options.images : [];
    const rawPrompt = (promptText || "").trim();
    const prompt = rawPrompt || (attachedImgs.length > 0 ? "Describe this image." : "");
    if (!prompt) return;
    if (!options.reuseLastUser) {
      $("benchPrompt").value = "";
      autoSizeComposer();
      state.chatImages = [];
      renderChatAttachStrip();
    }

    const port = s.port || 9931;
    const model = cloud?.model || s.model || "local";
    state.chatBackend = chatBackend();
    const maxTokens = options.maxTokens ?? Number($("benchMaxTok").value);
    const thinking = options.thinking ?? $("benchThinking").checked;
    const sysText = ($("chatSystemPrompt") && $("chatSystemPrompt").value.trim()) || "";

    $("chatWelcome").classList.add("hidden");
    const msgWrap = $("chatMessages");
    msgWrap.classList.remove("hidden");

    const previousRetry = msgWrap.querySelector(".btn-regen-msg:not([hidden])");
    if (previousRetry) {
      previousRetry.hidden = true;
      previousRetry.closest(".msg-row").querySelector(".reply-notice button").classList.add("hidden");
    }
    if (!options.reuseLastUser) {
      const userRow = document.createElement("div");
      userRow.className = "msg-row user";
      const imgHtml = attachedImgs.length
        ? `<div class="msg-images">${attachedImgs.map((u) => `<img src="${u}" alt="Attached image">`).join("")}</div>`
        : "";
      userRow.innerHTML = `<div class="msg-bubble">${imgHtml}<div class="msg-body">${escHtml(prompt)}</div></div>`;
      msgWrap.appendChild(userRow);
    }

    const asstRow = document.createElement("div");
    asstRow.className = "msg-row assistant";
    asstRow.innerHTML = `
      <div class="msg-bubble">
        <div class="msg-role">
          <span>${escHtml(model)}</span>
          <div class="msg-role-actions">
            <button type="button" class="mini-btn btn-regen-msg" style="height:21px;font-size:10.5px;" title="Regenerate response">↻ Retry</button>
            <button type="button" class="mini-btn btn-copy-msg" style="height:21px;font-size:10.5px;">Copy</button>
          </div>
        </div>
        <details class="think-box hidden">
          <summary>Reasoning</summary>
          <div class="think-content"></div>
        </details>
        <div class="msg-body">Waiting for reply…</div>
        <div class="reply-notice hidden">
          <span role="status"></span>
          <button type="button" class="mini-btn hidden"></button>
        </div>
        <div class="msg-meta-bar">
          <span class="mm-left">Streaming…</span>
          <span class="mm-right"></span>
        </div>
      </div>
    `;
    msgWrap.appendChild(asstRow);
    $("btnBenchClear").classList.remove("hidden");
    $("btnBenchClear").disabled = false;
    const thinkBox = asstRow.querySelector(".think-box");
    const thinkEl = asstRow.querySelector(".think-content");
    const bodyEl = asstRow.querySelector(".msg-body");
    const notice = asstRow.querySelector(".reply-notice");
    const noticeText = notice.querySelector("span");
    const retryLonger = notice.querySelector("button");
    const metaLeft = asstRow.querySelector(".mm-left");
    const metaRight = asstRow.querySelector(".mm-right");
    const copyMsgBtn = asstRow.querySelector(".btn-copy-msg");
    const regenMsgBtn = asstRow.querySelector(".btn-regen-msg");

    const historyLength = state.chatMessages.length;
    const renderer = createReplyRenderer(bodyEl);
    const reasoningText = thinkEl.appendChild(document.createTextNode(""));
    regenMsgBtn.disabled = true;
    copyMsgBtn.disabled = true;

    const streamBox = $("chatStream");
    state.chatPinnedToBottom = true;
    if ($("btnChatJump")) $("btnChatJump").classList.add("hidden");
    streamBox.scrollTop = streamBox.scrollHeight;

    const reqMessages = [];
    if (sysText) reqMessages.push({ role: "system", content: sysText });
    const userMsgContent = attachedImgs.length > 0
      ? [
          ...attachedImgs.map((url) => ({ type: "image_url", image_url: { url } })),
          { type: "text", text: prompt },
        ]
      : prompt;
    reqMessages.push(...state.chatMessages, { role: "user", content: userMsgContent });

    const controller = new AbortController();
    state.benchAbort = controller;
    state.benchRunning = true;
    $("dotBenchLive").classList.remove("hidden");
    $("btnBenchSend").disabled = false;
    $("btnBenchSend").textContent = "Stop";
    $("btnBenchSend").classList.add("stop");

    $("bTtft").textContent = "…";
    $("bPrefill").textContent = "…";
    $("bDecode").textContent = "…";

    const tStart = performance.now();
    let tFirst = null;
    let answerBuf = "";
    let thinkBuf = "";
    let inThinkTag = false;
    let pendingTag = "";
    let renderedAnswer = 0;
    let renderedReasoning = 0;

    // A server can split a reasoning delimiter across any number of SSE events.
    function readContent(piece, final = false) {
      let text = pendingTag + piece;
      pendingTag = "";
      while (text) {
        const tag = inThinkTag ? "</think>" : "<think>";
        const at = text.indexOf(tag);
        let count = at < 0 ? text.length : at;
        if (at < 0 && !final) {
          const possible = text.lastIndexOf("<");
          if (possible >= 0 && tag.startsWith(text.slice(possible))) {
            pendingTag = text.slice(possible);
            count = possible;
          }
        }
        if (inThinkTag) thinkBuf += text.slice(0, count);
        else answerBuf += text.slice(0, count);
        if (at < 0) break;
        inThinkTag = !inThinkTag;
        text = text.slice(at + tag.length);
      }
    }
    let chunkCount = 0;
    let serverTimings = null;
    let completionTokens = 0;
    let finishReason = "";
    let rafId = 0;
    function drawText() {
      if (thinkBuf.length > renderedReasoning) {
        thinkBox.classList.remove("hidden");
        reasoningText.appendData(thinkBuf.slice(renderedReasoning));
        renderedReasoning = thinkBuf.length;
      }
      renderer.append(answerBuf.slice(renderedAnswer));
      renderedAnswer = answerBuf.length;
    }

    const flushFrame = () => {
      rafId = 0;
      drawText();
      const now = performance.now();
      const genSec = tFirst !== null ? Math.max(0.05, (now - tFirst) / 1000) : 0;
      const tokCount = (serverTimings && serverTimings.predicted_n) || completionTokens || chunkCount;
      const decTps = (serverTimings && serverTimings.predicted_per_second) || (genSec > 0 ? tokCount / genSec : 0);
      const preTps = (serverTimings && serverTimings.prompt_per_second) || 0;
      if (decTps > 0) setText($("bDecode"), `${decTps.toFixed(1)} tok/s`);
      if (preTps > 0) setText($("bPrefill"), `${preTps.toFixed(0)} tok/s`);
      setHtml(metaLeft, decTps > 0 ? `<strong>${decTps.toFixed(1)} tok/s</strong> (≈ ${Math.max(1, Math.round(decTps * 0.75))} words/s)` : "Generating…");
      setText(metaRight, `${tokCount} tokens`);
      if (state.chatPinnedToBottom) {
        streamBox.scrollTop = streamBox.scrollHeight;
      }
    };

    const scheduleFrame = () => {
      if (!rafId) rafId = requestAnimationFrame(flushFrame);
    };

    function retryReply(overrides) {
      if (state.benchRunning || !canSendChat()) return;
      state.chatMessages.length = historyLength;
      asstRow.remove();
      runBenchPrompt(prompt, { reuseLastUser: true, images: attachedImgs, ...overrides });
    }

    try {
      const chatURL = cloud ? (state.apiBase || "") + "/api/cloud-gpu/chat" : `http://127.0.0.1:${port}/v1/chat/completions`;
      const headers = { "Content-Type": "application/json" };
      if (cloud) headers["X-Forge-Cloud-Session"] = cloud.session;
      const resp = await fetch(chatURL, {
        method: "POST",
        headers,
        signal: controller.signal,
        body: JSON.stringify({
          model,
          messages: reqMessages,
          max_tokens: maxTokens,
          chat_template_kwargs: { enable_thinking: thinking },
          stream: true,
          stream_options: { include_usage: true },
          timings_per_token: true
        })
      });
      if (!resp.ok) {
        const detail = await resp.json().catch(() => null);
        const message = detail?.error?.message || detail?.error;
        throw new Error(typeof message === "string" ? message : `HTTP ${resp.status}`);
      }

      const reader = resp.body.getReader();
      const decoder = new TextDecoder("utf-8");
      let pending = "";

      stream: while (true) {
        const { value, done } = await reader.read();
        pending += done ? decoder.decode() + "\n" : decoder.decode(value, { stream: true });
        const lines = pending.split("\n");
        pending = lines.pop() || "";

        for (const rawLine of lines) {
          const line = rawLine.trim();
          if (!line.startsWith("data:")) continue;
          const payload = line.slice(5).trim();
          if (payload === "[DONE]") {
            await reader.cancel();
            break stream;
          }
          let obj;
          try { obj = JSON.parse(payload); } catch { continue; }

          if (obj.error) throw new Error(obj.error.message || "The model returned an error.");
          if (obj.timings) serverTimings = obj.timings;
          if (obj.usage && obj.usage.completion_tokens) completionTokens = obj.usage.completion_tokens;
          const choice = obj.choices?.[0];
          if (choice?.finish_reason) finishReason = choice.finish_reason;
          const delta = choice?.delta;
          if (!delta) continue;

          const now = performance.now();
          if (delta.reasoning_content) {
            if (tFirst === null) { tFirst = now; setText($("bTtft"), `${Math.round(tFirst - tStart)} ms`); }
            chunkCount++;
            thinkBuf += delta.reasoning_content;
            scheduleFrame();
          }
          if (delta.content) {
            if (tFirst === null) { tFirst = now; setText($("bTtft"), `${Math.round(tFirst - tStart)} ms`); }
            chunkCount++;
            readContent(delta.content);
            scheduleFrame();
          }
        }
        if (done) break;
      }

      if (!asstRow.isConnected) return;
      readContent("", true);
      drawText();
      const hasAnswer = !!answerBuf.trim();
      const reportedTokens = completionTokens || serverTimings?.predicted_n || 0;
      const limited = finishReason === "length" || (!finishReason && reportedTokens >= maxTokens);
      if (limited || !hasAnswer) {
        bodyEl.classList.toggle("hidden", !hasAnswer);
        notice.classList.remove("hidden");
        noticeText.textContent = limited
          ? (hasAnswer ? "Reply limit reached." : "Reply limit reached before the answer.")
          : (thinkBuf.trim() ? "The model returned reasoning without an answer." : "The model returned an empty reply.");
        if (limited) {
          const higher = Array.from($("benchMaxTok").options, option => Number(option.value))
            .find(limit => limit >= maxTokens * 2);
          if (higher) {
            retryLonger.textContent = ["Retry with", fmtInt(higher), "tokens"].join(" ");
            retryLonger.classList.remove("hidden");
            retryLonger.onclick = () => retryReply({ maxTokens: higher, thinking });
          }
        }
      }

      const totalElapsed = (performance.now() - tStart) / 1000;
      const finalTok = (serverTimings && serverTimings.predicted_n) || completionTokens || chunkCount;
      const finalDecode = (serverTimings && serverTimings.predicted_per_second) ||
        (tFirst !== null && totalElapsed > (tFirst - tStart) / 1000 ? finalTok / Math.max(0.05, totalElapsed - (tFirst - tStart) / 1000) : 0);
      const finalPrefill = (serverTimings && serverTimings.prompt_per_second) || 0;

      if (finalDecode > 0) {
        setText($("bDecode"), `${finalDecode.toFixed(1)} tok/s`);
        if (!cloud) state.clientTps = finalDecode;
        metaLeft.innerHTML = `<strong>${finalDecode.toFixed(1)} tok/s</strong> (≈ ${Math.max(1, Math.round(finalDecode * 0.75))} words/s)${tFirst ? ` · TTFT ${Math.round(tFirst - tStart)} ms` : ""}`;
      }
      if (finalPrefill > 0) { setText($("bPrefill"), `${finalPrefill.toFixed(0)} tok/s`); if (!cloud) state.clientPrefill = finalPrefill; }
      setText(metaRight, `${finalTok} tokens · ${totalElapsed.toFixed(1)}s`);
      if (!cloud && (finalDecode > 0 || finalPrefill > 0)) {
        apiFetch("/api/client-metrics", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ decodeTps: finalDecode, prefillTps: finalPrefill, tokens: finalTok })
        }, false).catch(() => {});
      }
    } catch (err) {
      if (!asstRow.isConnected) return;
      readContent("", true);
      drawText();
      if (err.name === "AbortError") {
        if (!answerBuf) bodyEl.textContent = "Generation stopped.";
        toast("Generation stopped");
        metaLeft.textContent = "Stopped by user";
      } else {
        if (!answerBuf) bodyEl.textContent = err.message;
        metaLeft.textContent = `Request error: ${err.message}`;
      }
    } finally {
      if (rafId) cancelAnimationFrame(rafId);
      renderer.finish();
      if (asstRow.isConnected) {
        if (answerBuf.trim()) {
          state.chatMessages.push({ role: "user", content: userMsgContent }, { role: "assistant", content: answerBuf });
        }
        const copyAnswer = !!answerBuf.trim();
        copyMsgBtn.disabled = !copyAnswer && !thinkBuf.trim();
        copyMsgBtn.textContent = !copyAnswer && thinkBuf.trim() ? "Copy reasoning" : "Copy";
        copyMsgBtn.onclick = () => copyText(copyAnswer ? answerBuf : thinkBuf, copyAnswer ? "Reply copied" : "Reasoning copied");
        regenMsgBtn.disabled = false;
        regenMsgBtn.onclick = () => retryReply();
        if (state.chatPinnedToBottom) streamBox.scrollTop = streamBox.scrollHeight;
      }
      $("btnChatJump").classList.add("hidden");
      state.benchAbort = null;
      state.benchRunning = false;
      $("dotBenchLive").classList.add("hidden");
      $("btnBenchSend").textContent = "Send";
      $("btnBenchSend").classList.remove("stop");
      renderChatWorkspace();
      pollStatus();
    }
  }

  /* ---------- API & Authenticated API Gateway ---------- */
  async function loadGatewayStatus() {
    const previous = state.gateway;
    try {
      const r = await apiFetch("/api/gateway/status", { cache: "no-store" }, false);
      if (!r.ok) return;
      const status = await r.json();
      if (state.gateway !== previous) return true;
      state.gateway = status;
      const keys = toArr(state.gateway.keys);
      if (!keys.some((k) => k.id === state.selectedKeyId)) {
        state.selectedKeyId = (keys[0] && keys[0].id) || null;
      }
      renderGatewayView();
      return true;
    } catch {}
  }

  function getSelectedGatewayKey() {
    const keys = toArr(state.gateway && state.gateway.keys);
    return keys.find((k) => k.id === state.selectedKeyId) || keys[0] || null;
  }

  function getActiveGatewayOrigin() {
    const gw = state.gateway;
    if (!gw) return "http://127.0.0.1:9940";
    if (gw.tunnel && gw.tunnel.state === "online" && gw.tunnel.publicUrl) {
      return gw.tunnel.publicUrl.replace(/\/+$/, "");
    }
    if (gw.bindLan && toArr(gw.tailscaleUrls).length > 0) return gw.tailscaleUrls[0];
    if (gw.bindLan && toArr(gw.lanUrls).length > 0) return gw.lanUrls[0];
    return gw.localUrl || `http://127.0.0.1:${gw.port || 9940}`;
  }

  function updateApiTab(s) {
    if (state.gateway) {
      renderGatewaySnippets();
      return;
    }
    const port = (s && s.port) || 9931;
    const model = (s && s.model) || "local-model";
    const base = `http://127.0.0.1:${port}/v1`;
    if ($("apiBaseUrl")) setText($("apiBaseUrl"), base);
    if ($("apiModelId")) setText($("apiModelId"), model);
    renderSnippet(base, model, "sk-local", "sk-local");
  }

  function buildSdkSnippet(lang, base, model, apiKey) {
    const origin = base.replace(/\/v1\/?$/, "");
    if (lang === "curl") {
      return `curl ${base}/chat/completions \\
  -H "Authorization: Bearer ${apiKey}" \\
  -H "Content-Type: application/json" \\
  -d '{
    "model": "${model}",
    "messages": [
      { "role": "user", "content": "Hello from anywhere! Confirm you are running on my PC GPU." }
    ],
    "stream": true
  }'`;
    }
    if (lang === "python") {
      return `from openai import OpenAI

client = OpenAI(
    base_url="${base}",
    api_key="${apiKey}",
)

stream = client.chat.completions.create(
    model="${model}",
    messages=[{"role": "user", "content": "Write a haiku about my private GPU cloud."}],
    stream=True,
)

for chunk in stream:
    delta = chunk.choices[0].delta.content
    if delta:
        print(delta, end="", flush=True)`;
    }
    if (lang === "node") {
      return `import OpenAI from "openai";

const client = new OpenAI({
  baseURL: "${base}",
  apiKey: "${apiKey}",
});

const res = await client.chat.completions.create({
  model: "${model}",
  messages: [{ role: "user", content: "Hello from my app anywhere in the world!" }],
});

console.log(res.choices[0].message.content);`;
    }
    if (lang === "anthropic") {
      return `# Use your own PC GPU directly in Claude Code or Anthropic SDK!
export ANTHROPIC_BASE_URL="${origin}"
export ANTHROPIC_API_KEY="${apiKey}"

# Or call /v1/messages directly via cURL:
curl ${origin}/v1/messages \\
  -H "x-api-key: ${apiKey}" \\
  -H "anthropic-version: 2023-06-01" \\
  -H "content-type: application/json" \\
  -d '{
    "model": "${model}",
    "max_tokens": 512,
    "messages": [{"role": "user", "content": "Hello from Claude Code!"}]
  }'`;
    }
    return `// Cursor, Cline, Continue, Open WebUI, or Mobile Chat Apps:
{
  "provider": "openai-compatible",
  "baseUrl": "${base}",
  "apiKey": "${apiKey}",
  "model": "${model}"
}

// Instant Mobile Web Chat (open on your phone browser):
// ${origin}/`;
  }

  function renderSnippet(base, model, displayKey, realKey) {
    const lang = state.snippetLang;
    const shown = buildSdkSnippet(lang, base, model, displayKey);
    const full = buildSdkSnippet(lang, base, model, realKey);
    const pre = $("snippetCode");
    if (pre) {
      setText(pre, shown);
      setAttr(pre, "data-copy-full", full);
    }
  }

  function renderGatewaySnippets() {
    const gw = state.gateway;
    const s = state.status || {};
    const base = (gw && gw.activeBaseUrl) || `http://127.0.0.1:${(gw && gw.port) || 9940}/v1`;
    const model = s.cloudGPU?.active ? s.cloudGPU.model || s.cloudGPU.profile.alias || "cloud-model" : s.model || "qwen4";
    const selKey = getSelectedGatewayKey();
    const realKey = (selKey && selKey.secret) || "sk-forge-create-a-key";
    const maskedKey = (selKey && selKey.prefix) || realKey;
    const displayKey = state.showSnippetKey ? realKey : maskedKey;

    if ($("apiBaseUrl")) setText($("apiBaseUrl"), base);
    if ($("apiModelId")) setText($("apiModelId"), model);
    if ($("apiKeyVal")) setText($("apiKeyVal"), displayKey);
    renderSnippet(base, model, displayKey, realKey);
  }

  function renderGatewayView() {
    const gw = state.gateway;
    if (!gw) return;
    const tun = gw.tunnel || { state: "stopped", mode: gw.tunnelMode || "quick" };
    const isOnline = tun.state === "online";
    const isBusy = tun.state === "downloading" || tun.state === "starting";

    if ($("gwPortPill")) setText($("gwPortPill"), `Gateway :${gw.port || 9940}`);

    const hero = $("gwHero");
    const pill = $("gwHeroPill");
    if (hero) hero.classList.toggle("live", isOnline || !!gw.bindLan);
    if (isOnline) {
      setText($("gwHeroTitle"), "HTTPS tunnel active");
      pill.textContent = "● Worldwide HTTPS Live";
      pill.className = "pill live";
      setText($("gwHeroSub"), "Connect with an API key.");
    } else if (gw.bindLan) {
      setText($("gwHeroTitle"), "LAN access active");
      pill.textContent = toArr(gw.tailscaleUrls).length > 0 ? "● LAN + Tailscale Live" : "● Wi-Fi / LAN Live";
      pill.className = "pill fit-gpu";
      setText($("gwHeroSub"), "Available on your network.");
    } else {
      setText($("gwHeroTitle"), "Local API");
      pill.textContent = gw.listening ? "● Local Ready" : "Offline";
      pill.className = "pill " + (gw.listening ? "fit-hybrid" : "partial");
      setText($("gwHeroSub"), "Available on this computer.");
    }

    const btnTun = $("btnToggleTunnel");
    if (btnTun) {
      if (isOnline || isBusy) {
        btnTun.className = "btn btn-primary stop";
        btnTun.textContent = isBusy ? "Cancel tunnel" : "Stop tunnel";
      } else {
        btnTun.className = "btn btn-primary";
        btnTun.textContent = "Start HTTPS tunnel";
      }
    }

    const prog = $("gwTunnelProg");
    if (prog) {
      prog.classList.toggle("hidden", !isBusy);
      if (isBusy) {
        setText($("gwTunnelStage"), tun.stage || "Connecting to Cloudflare global edge…");
        setText($("gwTunnelPct"), tun.downloadPct > 0 && tun.state === "downloading" ? `${Math.round(tun.downloadPct)}%` : "");
        $("gwTunnelBar").style.width = tun.state === "downloading"
          ? `${Math.max(5, Math.min(100, tun.downloadPct || 8))}%`
          : "68%";
      }
    }

    const errBox = $("gwTunnelErr");
    if (errBox) {
      const errMsg = tun.error || gw.listenError || "";
      errBox.classList.toggle("hidden", !errMsg);
      if (errMsg) setText(errBox, errMsg);
    }

    if ($("chkGwLan")) $("chkGwLan").checked = !!gw.bindLan;
    if ($("chkGwAutoWake")) $("chkGwAutoWake").checked = !!gw.autoWakeServer;
    if ($("chkGwPreventSleep")) $("chkGwPreventSleep").checked = !!gw.preventSleep;
    if ($("selGwRpm")) $("selGwRpm").value = String(gw.rateLimitRpm != null ? gw.rateLimitRpm : 60);
    if (!state.tunnelEditVersion) {
      $("selGwTunnelMode").value = gw.tunnelMode || "quick";
      $("gwTokenFields").classList.toggle("hidden", $("selGwTunnelMode").value !== "token");
      $("inpGwPort").value = String(gw.port || 9940);
      $("inpGwHostname").value = gw.customHostname || "";
      $("chkGwAutoTunnel").checked = !!gw.autoTunnel;
    }
    if ($("gwTunnelModePill")) setText($("gwTunnelModePill"), gw.tunnelMode === "token" ? "Custom Domain" : "Quick Tunnel");
    if ($("lblGwTokenSaved")) {
      setText($("lblGwTokenSaved"), gw.hasTunnelToken ? `Saved (${gw.tunnelTokenMasked || "configured"})` : "Not saved yet");
    }

    // Render Live Access Endpoints
    const epList = $("gwEndpointsList");
    if (epList) {
      epList.innerHTML = "";
      const addEpRow = (opts) => {
        const row = document.createElement("div");
        row.className = "gw-ep-row" + (opts.live ? " live" : "");
        row.innerHTML = `
          <div class="gw-ep-info">
            <div class="gw-ep-top">
              <span>${escHtml(opts.label)}</span>
              <span class="pill ${opts.badgeCls || "quant"}">${escHtml(opts.badge)}</span>
            </div>
            ${opts.url ? `<div class="gw-ep-url" title="${escHtml(opts.url)}">${escHtml(opts.url)}</div>` : `<div class="gw-ep-hint">${escHtml(opts.hint || "")}</div>`}
          </div>
          <div class="gw-ep-actions">
            ${opts.qrOrigin ? `<button type="button" class="mini-btn btn-ep-qr">📱 QR</button>` : ""}
            ${opts.chatOrigin ? `<button type="button" class="mini-btn btn-ep-open" title="Open Pocket Cloud Chat">Chat ↗</button>` : ""}
            ${opts.copyVal ? `<button type="button" class="mini-btn btn-ep-copy">Copy</button>` : ""}
          </div>
        `;
        if (opts.copyVal) {
          row.querySelector(".btn-ep-copy").onclick = () => copyText(opts.copyVal, `${opts.label} copied`);
        }
        if (opts.qrOrigin) {
          row.querySelector(".btn-ep-qr").onclick = () => openQrModal(opts.qrOrigin, opts.label, getSelectedGatewayKey());
        }
        if (opts.chatOrigin) {
          row.querySelector(".btn-ep-open").onclick = () => {
            const k = getSelectedGatewayKey();
            const target = k ? `${opts.chatOrigin}/#key=${encodeURIComponent(k.secret)}` : `${opts.chatOrigin}/`;
            window.open(target, "_blank", "noopener");
          };
        }
        epList.appendChild(row);
      };

      if (isOnline && tun.publicUrl) {
        const pub = tun.publicUrl.replace(/\/+$/, "");
        addEpRow({
          label: "Worldwide HTTPS Tunnel",
          badge: "Anywhere · 5G / Cloud",
          badgeCls: "live",
          url: `${pub}/v1`,
          copyVal: `${pub}/v1`,
          qrOrigin: pub,
          chatOrigin: pub,
          live: true
        });
      } else {
        addEpRow({
          label: "Worldwide HTTPS Tunnel",
          badge: isBusy ? "Connecting…" : "Off",
          badgeCls: isBusy ? "partial" : "quant",
          hint: "Click 'Go Live Anywhere (HTTPS)' above for an instant free encrypted URL — works on 5G & remote laptops."
        });
      }

      toArr(gw.tailscaleUrls).forEach((u) => {
        addEpRow({
          label: "Tailscale Private Mesh VPN",
          badge: gw.bindLan ? "● Active" : "Enable Wi-Fi / LAN",
          badgeCls: gw.bindLan ? "fit-gpu" : "partial",
          url: `${u}/v1`,
          copyVal: `${u}/v1`,
          qrOrigin: gw.bindLan ? u : "",
          chatOrigin: gw.bindLan ? u : "",
          live: !!gw.bindLan
        });
      });

      const lans = toArr(gw.lanUrls);
      if (lans.length > 0) {
        const u = lans[0];
        addEpRow({
          label: "Home / Office Wi-Fi (LAN)",
          badge: gw.bindLan ? "● Active" : "Enable Toggle Above",
          badgeCls: gw.bindLan ? "fit-gpu" : "quant",
          url: `${u}/v1`,
          copyVal: `${u}/v1`,
          qrOrigin: gw.bindLan ? u : "",
          chatOrigin: gw.bindLan ? u : "",
          live: !!gw.bindLan
        });
      }

      const loc = gw.localUrl || `http://127.0.0.1:${gw.port || 9940}`;
      addEpRow({
        label: "Local Authenticated Gateway",
        badge: "This PC · API Key",
        badgeCls: "fit-hybrid",
        url: `${loc}/v1`,
        copyVal: `${loc}/v1`,
        qrOrigin: loc,
        chatOrigin: loc
      });

      const rawPort = (state.status && state.status.port) || 9931;
      addEpRow({
        label: "Direct Local llama-server",
        badge: "This PC · No Auth",
        badgeCls: "quant",
        url: `http://127.0.0.1:${rawPort}/v1`,
        copyVal: `http://127.0.0.1:${rawPort}/v1`
      });
    }

    // Render API Key Vault
    const keysBox = $("gwKeysList");
    const keys = toArr(gw.keys);
    let totalReqs = 0;
    let totalToks = 0;
    if (keysBox) {
      keysBox.innerHTML = "";
      if (keys.length === 0) {
        keysBox.innerHTML = `<div class="log-empty">No active API keys. Create one above to authenticate remote apps &amp; phones.</div>`;
      }
      keys.forEach((k) => {
        totalReqs += Number(k.totalRequests || 0);
        totalToks += Number(k.promptTokens || 0) + Number(k.completionTokens || 0);
        const sel = k.id === state.selectedKeyId;
        const row = document.createElement("div");
        row.className = "gw-key-row" + (sel ? " selected" : "");
        const kTok = Number(k.promptTokens || 0) + Number(k.completionTokens || 0);
        row.innerHTML = `
          <div class="gw-key-info">
            <div class="gw-key-head">
              <span>${escHtml(k.name)}</span>
              ${sel ? `<span class="pill fit-gpu">Active in Snippets</span>` : ""}
              <span class="pill quant">${escHtml(k.prefix)}</span>
            </div>
            <div class="gw-key-meta">
              <span>${fmtInt(k.totalRequests || 0)} reqs</span>
              <span>${fmtCompact(kTok)} tok</span>
              ${k.lastClientIP ? `<span>Last IP: ${escHtml(k.lastClientIP)}</span>` : "<span>Unused yet</span>"}
            </div>
          </div>
          <div class="gw-key-actions">
            <button type="button" class="mini-btn btn-k-copy">Copy Key</button>
            <button type="button" class="mini-btn btn-k-qr" title="Show phone QR code paired with this key">📱 QR</button>
            <button type="button" class="mini-btn danger btn-k-rev">Revoke</button>
          </div>
        `;
        row.onclick = (e) => {
          if (e.target.closest("button")) return;
          state.selectedKeyId = k.id;
          renderGatewayView();
        };
        row.querySelector(".btn-k-copy").onclick = () => copyText(k.secret, `API key "${k.name}" copied`);
        row.querySelector(".btn-k-qr").onclick = () => openQrModal(getActiveGatewayOrigin(), getActiveGatewayScopeLabel(), k);
        row.querySelector(".btn-k-rev").onclick = () => revokeGatewayKey(k.id, k.name);
        keysBox.appendChild(row);
      });
    }

    if ($("gwTrafficTotals")) {
      setText($("gwTrafficTotals"), `${fmtInt(totalReqs)} reqs · ${fmtCompact(totalToks)} tok`);
    }

    // Render Live Gateway Traffic Feed
    const trBox = $("gwTrafficList");
    const recs = toArr(gw.recentRequests);
    if (trBox) {
      if (recs.length === 0) {
        trBox.innerHTML = `<div class="log-empty">No remote requests yet. Copy a snippet above or scan the QR code on your phone to test!</div>`;
      } else {
        trBox.innerHTML = recs.map((r) => {
          const ok = r.status >= 200 && r.status < 400;
          return `
            <div class="gw-tr-row">
              <span>${escHtml(r.timestamp)}</span>
              <span class="gw-tr-path" title="${escHtml(r.keyName)} · ${escHtml(r.clientIP)}">${escHtml(r.method)} ${escHtml(r.path)} <span class="gw-tr-key">· ${escHtml(r.keyName)}</span></span>
              <span class="${ok ? "gw-tr-ok" : "gw-tr-err"}">${r.status}</span>
              <span>${r.tokens ? fmtCompact(r.tokens) + " tok · " : ""}${r.durationMs}ms</span>
            </div>
          `;
        }).join("");
      }
    }

    renderGatewaySnippets();
  }

  function getActiveGatewayScopeLabel() {
    const gw = state.gateway;
    if (gw && gw.tunnel && gw.tunnel.state === "online") return "Worldwide HTTPS";
    if (gw && gw.bindLan && toArr(gw.tailscaleUrls).length > 0) return "Tailscale Mesh VPN";
    if (gw && gw.bindLan && toArr(gw.lanUrls).length > 0) return "Home Wi-Fi / LAN";
    return "Local PC Preview";
  }

  async function updateGatewayConfig(patch, okMsg) {
    try {
      const r = await apiFetch("/api/gateway/config", {
        method: "POST",
        headers: { "Content-Type": "application/json; charset=utf-8" },
        body: JSON.stringify(patch)
      }, true);
      const j = await r.json();
      if (j.status) state.gateway = j.status;
      renderGatewayView();
      if (!j.ok) toast(j.error || "Could not update gateway settings");
      else if (okMsg) toast(okMsg);
      await pollStatus();
      return !!j.ok;
    } catch {
      toast("Gateway update request failed");
      return false;
    }
  }

  async function toggleGatewayTunnel() {
    const gw = state.gateway;
    const tun = (gw && gw.tunnel) || {};
    const stop = tun.state === "online" || tun.state === "starting" || tun.state === "downloading";
    const btn = $("btnToggleTunnel");
    if (btn) btn.disabled = true;
    try {
      const r = await apiFetch("/api/gateway/tunnel", {
        method: "POST",
        headers: { "Content-Type": "application/json; charset=utf-8" },
        body: JSON.stringify({ action: stop ? "stop" : "start" })
      }, true);
      const j = await r.json();
      if (j.status) state.gateway = j.status;
      renderGatewayView();
      if (!j.ok) toast(j.error || "Tunnel action failed");
      else toast(stop ? "Public HTTPS tunnel stopped" : "Launching encrypted Cloudflare HTTPS tunnel…");
      await pollStatus();
    } catch {
      toast("Could not reach ForgeLlama service");
    } finally {
      if (btn) btn.disabled = false;
    }
  }

  async function createGatewayKey(name) {
    try {
      const r = await apiFetch("/api/gateway/keys", {
        method: "POST",
        headers: { "Content-Type": "application/json; charset=utf-8" },
        body: JSON.stringify({ action: "create", name: name || "Personal API Key" })
      }, true);
      const j = await r.json();
      if (!j.ok) { toast(j.error || "Could not create API key"); return; }
      if (j.status) state.gateway = j.status;
      if (j.key && j.key.id) state.selectedKeyId = j.key.id;
      if ($("inpNewKeyName")) $("inpNewKeyName").value = "";
      renderGatewayView();
      if (j.key && j.key.secret) {
        copyText(j.key.secret, `Created "${j.key.name}" — key copied to clipboard!`);
      } else {
        toast("API key created");
      }
    } catch {
      toast("Failed to create API key");
    }
  }

  async function revokeGatewayKey(id, name) {
    if (!window.confirm(`Revoke API key "${name}"? Any phone or app using this key will immediately lose access.`)) return;
    try {
      const r = await apiFetch("/api/gateway/keys", {
        method: "POST",
        headers: { "Content-Type": "application/json; charset=utf-8" },
        body: JSON.stringify({ action: "revoke", id })
      }, true);
      const j = await r.json();
      if (j.status) state.gateway = j.status;
      const keys = toArr(state.gateway && state.gateway.keys);
      if (!keys.some((k) => k.id === state.selectedKeyId)) {
        state.selectedKeyId = (keys[0] && keys[0].id) || null;
      }
      renderGatewayView();
      toast(`Revoked API key "${name}"`);
    } catch {
      toast("Failed to revoke API key");
    }
  }

  async function openQrModal(origin, scopeLabel, keyObj) {
    const cleanOrigin = (origin || getActiveGatewayOrigin()).replace(/\/+$/, "");
    const k = keyObj || getSelectedGatewayKey();
    const pairUrl = k ? `${cleanOrigin}/#key=${encodeURIComponent(k.secret)}` : `${cleanOrigin}/`;
    state.qrPairingUrl = pairUrl;

    if ($("qrScopeBadge")) setText($("qrScopeBadge"), scopeLabel || getActiveGatewayScopeLabel());
    if ($("qrKeyBadge")) setText($("qrKeyBadge"), k ? `Key: ${k.name}` : "Manual Key Entry");
    if ($("qrUrlText")) setText($("qrUrlText"), `${cleanOrigin}/#key=${k ? k.prefix : "..."}`);
    if ($("qrSvgWrap")) $("qrSvgWrap").textContent = "Generating QR code…";
    $("qrModal").classList.remove("hidden");

    try {
      const r = await apiFetch(`/api/gateway/qr?text=${encodeURIComponent(pairUrl)}`, { cache: "no-store" }, false);
      if (!r.ok) throw new Error("HTTP " + r.status);
      const svg = await r.text();
      if ($("qrSvgWrap")) $("qrSvgWrap").innerHTML = svg;
    } catch {
      if ($("qrSvgWrap")) $("qrSvgWrap").textContent = "Could not render QR code";
    }
  }

  /* ---------- View Navigation ---------- */
  async function switchView(view) {
    state.activeView = view;
    document.querySelectorAll(".nav-item").forEach((b) => {
      const on = b.dataset.view === view;
      b.classList.toggle("active", on);
      setAttr(b, "aria-selected", on ? "true" : "false");
      b.tabIndex = on ? 0 : -1;
      if (on) b.scrollIntoView({block: "nearest", inline: "nearest"});
    });
    document.querySelectorAll(".view-pane").forEach((p) => {
      p.classList.toggle("active", p.id === `view-${view}`);
    });
    if (view === "console") {
      pollLog();
      if (state.autoScroll) {
        const vp = $("logViewport");
        vp.scrollTop = vp.scrollHeight;
      }
    }
    if (view === "advisor") loadAdvisor();
    if (view === "local") {
      if (state.libraryLoaded) renderLocalModels();
      loadLocalModels();
    }
    if (view === "engine") loadEngineStatus();
    if (view === "video") loadVideoStatus();
    if (view === "cloud-gpu") renderCloudGPU(state.cloudGPU);
    if (view === "api") return loadGatewayStatus();
    if (view === "config") {
      updateSaveStatePill();
      if ($("cfgFlags").value) syncControlsFromFlags($("cfgFlags").value);
    }
    if (view === "hub") {
      loadTokenStatus();
      pollDownloads();
      if (!state.hfLoadedOnce) searchHf("");
    }
  }

  /* ---------- Event Wiring ---------- */
  $("btnPower").onclick = togglePower;
  $("btnRestart").onclick = restartServer;
  $("btnWelcomeLaunch").onclick = (event) => {
    const view = event.currentTarget.dataset.goto;
    if (view) switchView(view);
    else togglePower();
  };
  if ($("buildBadge")) $("buildBadge").onclick = () => switchView("engine");
  if ($("btnInstallEngine")) $("btnInstallEngine").onclick = () => installEngine({});
  if ($("btnCancelEngine")) $("btnCancelEngine").onclick = cancelEngineInstall;
  if ($("btnCancelEngineCard")) $("btnCancelEngineCard").onclick = cancelEngineInstall;
  if ($("btnRepairCudart")) $("btnRepairCudart").onclick = () => installEngine({ cudartOnly: true });
  if ($("btnUpdateRecommended")) $("btnUpdateRecommended").onclick = () => installEngine({});
  if ($("btnRefreshEngine")) $("btnRefreshEngine").onclick = async () => { await loadEngineStatus(); toast("Runtime checked"); };
  let metricsPreference = null;
  try { metricsPreference = localStorage.getItem("forge.metrics"); } catch {}

  function applyMetricsPreference() {
    const hidden = metricsPreference !== "shown";
    $("shell").classList.toggle("metrics-hidden", hidden);
    const button = $("btnToggleMetrics");
    button.classList.toggle("active", !hidden);
    button.setAttribute("aria-expanded", String(!hidden));
    button.title = (hidden ? "Show" : "Hide") + " hardware metrics (M)";
    if (!hidden && state.status) renderMetrics(state.status, document.body.dataset.state);
  }

  function toggleMetrics() {
    metricsPreference = $("shell").classList.contains("metrics-hidden") ? "shown" : "hidden";
    try { localStorage.setItem("forge.metrics", metricsPreference); } catch {}
    applyMetricsPreference();
  }

  const tabList = document.querySelector(".sb-nav");
  const narrowNav = window.matchMedia("(max-width: 700px)");
  function labelNavigation() {
    setAttr(tabList, "aria-orientation", narrowNav.matches ? "horizontal" : "vertical");
  }
  narrowNav.addEventListener("change", labelNavigation);
  labelNavigation();
  tabList.addEventListener("keydown", (event) => {
    const tabs = [...tabList.querySelectorAll(".nav-item")];
    const index = tabs.indexOf(event.target);
    if (index < 0) return;
    const axis = narrowNav.matches ? ["ArrowLeft", "ArrowRight"] : ["ArrowUp", "ArrowDown"];
    const next = event.key === "Home" ? 0 : event.key === "End" ? tabs.length - 1
      : event.key === axis[0] ? (index + tabs.length - 1) % tabs.length
      : event.key === axis[1] ? (index + 1) % tabs.length : -1;
    if (next < 0) return;
    event.preventDefault();
    tabs[next].focus();
    switchView(tabs[next].dataset.view);
  });
  document.addEventListener("pointerdown", (event) => {
    for (const id of ["chatSettings", "modelDetails"]) {
      const details = $(id);
      if (details.open && !details.contains(event.target)) details.open = false;
    }
  });

  $("btnToggleMetrics").onclick = toggleMetrics;
  applyMetricsPreference();

  document.querySelectorAll(".nav-item").forEach((btn) => { btn.onclick = () => switchView(btn.dataset.view); });
  document.querySelectorAll(".rc-step").forEach((btn) => { btn.onclick = () => switchView(btn.dataset.goto || "overview"); });

  $("btnChat").onclick = () => apiFetch("/api/open-chat", { method: "POST" }, true).catch(() => toast("ForgeLlama service offline"));
  $("btnCopyEndpoint").onclick = () => copyText($("endpointText").dataset.full, "API endpoint copied");
  $("btnOpenModels").onclick = () => apiFetch("/api/open-folder", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ target: "models" }) }, true).catch(() => {});
  $("btnOpenLogs").onclick = () => apiFetch("/api/open-folder", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ target: "logs" }) }, true).catch(() => {});
  $("btnHelp").onclick = () => $("helpModal").classList.remove("hidden");
  $("btnCloseHelp").onclick = () => $("helpModal").classList.add("hidden");
  $("helpModal").onclick = (e) => { if (e.target.id === "helpModal") $("helpModal").classList.add("hidden"); };
  $("hdrDlPill").onclick = () => {
    const activeVid = (state.downloads || []).some(
      (j) => (j.status === "downloading" || j.status === "queued") && String(j.repoId || "").startsWith("video:")
    );
    if (activeVid) {
      switchView("video");
      setVideoTab("models");
    } else {
      switchView("hub");
    }
  };

  $("quickPreset").onchange = async (e) => {
    const id = e.target.value;
    const preset = state.presets.find((p) => p.id === id);
    if (!preset) return;
    state.selectedPresetId = id;
    state.mmprojExplicitOff = false;
    $("cfgFlags").value = preset.flags;
    syncControlsFromFlags(preset.flags);
    renderPresetCards();
    hideOptSummary();
    await saveConfig(false);
  };

  // Advisor wiring
  $("advCatChips").querySelectorAll(".hf-chip").forEach((c) => {
    c.onclick = () => {
      $("advCatChips").querySelectorAll(".hf-chip").forEach((x) => x.classList.toggle("active", x === c));
      state.advisorCat = c.dataset.cat || "all";
      renderAdvisor();
    };
  });
  $("chkShowAllAdv").onchange = (e) => { state.advisorShowAll = !!e.target.checked; renderAdvisor(); };
  $("btnRefreshAdv").onclick = async () => { await loadAdvisor(); toast("Hardware Advisor refreshed"); };

  // Hub & Local Models wiring
  $("btnGoDiscover").onclick = () => switchView("hub");
  $("btnRefreshLocal").onclick = async () => { await loadLocalModels(); await loadConfig(); toast("Library rescanned"); };
  $("btnRefreshModels").onclick = async () => {
    await loadLocalModels();
    await loadConfig();
    await pollDownloads();
    if (state.hfSelectedRepo) await loadHfRepo(state.hfSelectedRepo);
    toast("Models refreshed");
  };
  $("btnClearFinishedDl").onclick = async () => {
    await apiFetch("/api/downloads/action", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ id: "", action: "clear" }) }, false);
    await pollDownloads();
  };

  // Delete & Token modals
  $("btnCloseDelete").onclick = () => $("deleteModal").classList.add("hidden");
  $("btnCancelDelete").onclick = () => $("deleteModal").classList.add("hidden");
  $("deleteModal").onclick = (e) => { if (e.target.id === "deleteModal") $("deleteModal").classList.add("hidden"); };
  $("btnConfirmDelete").onclick = confirmDeleteModel;

  $("btnHfToken").onclick = async () => { await loadTokenStatus(); $("tokenModal").classList.remove("hidden"); };
  $("btnCloseToken").onclick = () => $("tokenModal").classList.add("hidden");
  $("btnCancelToken").onclick = () => $("tokenModal").classList.add("hidden");
  $("tokenModal").onclick = (e) => { if (e.target.id === "tokenModal") $("tokenModal").classList.add("hidden"); };
  $("btnSaveToken").onclick = () => saveHfToken($("hfTokenInput").value.trim());
  $("btnClearToken").onclick = () => saveHfToken("");

  $("hfSearchForm").onsubmit = (e) => { e.preventDefault(); searchHf(); };
  $("hfSort").onchange = () => searchHf();
  $("hfChips").querySelectorAll(".hf-chip").forEach((chip) => {
    chip.onclick = () => {
      $("hfChips").querySelectorAll(".hf-chip").forEach((c) => c.classList.toggle("active", c === chip));
      $("hfQuery").value = chip.dataset.q || "";
      state.hfSelectedRepo = null;
      searchHf(chip.dataset.q || "");
    };
  });

  // Console wiring
  $("logFilters").querySelectorAll(".seg").forEach((btn) => {
    btn.onclick = () => {
      state.logFilter = btn.dataset.filter;
      $("logFilters").querySelectorAll(".seg").forEach((x) => x.classList.toggle("active", x === btn));
      renderLogs();
    };
  });
  $("logSearch").oninput = (e) => { state.logQuery = e.target.value; renderLogs(); };
  $("btnCopyLog").onclick = () => copyText(state.logRaw || "", "Server logs copied");
  $("logViewport").addEventListener("scroll", () => {
    const vp = $("logViewport");
    const atBottom = vp.scrollHeight - vp.scrollTop - vp.clientHeight < 28;
    state.autoScroll = atBottom;
    $("btnJumpBottom").classList.toggle("hidden", atBottom);
  });
  $("btnJumpBottom").onclick = () => {
    state.autoScroll = true;
    const vp = $("logViewport");
    vp.scrollTop = vp.scrollHeight;
    $("btnJumpBottom").classList.add("hidden");
  };

  // Chat & Speed Studio wiring
  document.querySelectorAll("[data-bench]").forEach((btn) => {
    btn.onclick = () => {
      const prompt = BENCH_PROMPTS[btn.dataset.bench];
      if (!prompt) return;
      $("benchPrompt").value = prompt;
      $("benchPrompt").focus();
      autoSizeComposer();
      renderChatWorkspace();
    };
  });
  $("benchPrompt").addEventListener("input", () => {
    autoSizeComposer();
    renderChatWorkspace();
  });
  $("benchPrompt").addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {
      e.preventDefault();
      runBenchPrompt($("benchPrompt").value);
    }
  });
  if ($("btnBenchAttach") && $("benchImgInput")) {
    $("btnBenchAttach").onclick = () => $("benchImgInput").click();
    $("benchImgInput").onchange = (e) => {
      if (e.target.files) addChatImageFiles(e.target.files);
      e.target.value = "";
    };
  }
  $("benchPrompt").addEventListener("paste", (e) => {
    if (!(state.status && state.status.modalities && state.status.modalities.vision)) return;
    const files = [];
    for (const item of Array.from((e.clipboardData && e.clipboardData.items) || [])) {
      if (item.kind === "file" && item.type.startsWith("image/")) {
        const f = item.getAsFile();
        if (f) files.push(f);
      }
    }
    if (files.length) addChatImageFiles(files);
  });
  $("chatStream").addEventListener("scroll", () => {
    const box = $("chatStream");
    const atBottom = box.scrollHeight - box.scrollTop - box.clientHeight < 36;
    state.chatPinnedToBottom = atBottom;
    if ($("btnChatJump")) $("btnChatJump").classList.toggle("hidden", atBottom || !state.benchRunning);
  });
  if ($("btnChatJump")) {
    $("btnChatJump").onclick = () => {
      state.chatPinnedToBottom = true;
      const box = $("chatStream");
      box.scrollTop = box.scrollHeight;
      $("btnChatJump").classList.add("hidden");
    };
  }
  $("chatMessages").addEventListener("click", (event) => {
    const button = event.target.closest(".code-copy");
    if (button) copyText(button.closest(".code-wrap").querySelector("pre code").textContent, "Code copied");
  });
  $("benchForm").onsubmit = (e) => {
    e.preventDefault();
    if (state.benchAbort) state.benchAbort.abort();
    else runBenchPrompt($("benchPrompt").value);
  };
  $("btnBenchClear").onclick = () => {
    if (state.benchAbort) state.benchAbort.abort();
    state.chatMessages = [];
    state.chatImages = [];
    renderChatAttachStrip();
    state.chatBackend = "";
    $("chatMessages").innerHTML = "";
    $("chatMessages").classList.add("hidden");
    $("chatWelcome").classList.remove("hidden");
    if ($("btnChatJump")) $("btnChatJump").classList.add("hidden");
    ["bTtft", "bPrefill", "bDecode"].forEach((id) => { $(id).textContent = "—"; });
    renderChatWorkspace();
    $("benchPrompt").focus();
  };

  /* ---------- Universal Quick Command Palette (Ctrl+K) ---------- */
  function buildCmdItems() {
    const s = state.status || {};
    const running = s.status === "ready" || s.status === "generating" || s.status === "loading";
    const items = [
      { title: running ? "Stop AI Server" : "Start AI Server", sub: running ? `Stop active model (${s.model || "llama-server"})` : "Launch active model preset into GPU memory", cat: "Server", kbd: "L", run: () => togglePower() },
      { title: "Restart AI Server", sub: "Reload llama-server with current tuning flags", cat: "Server", kbd: "R", run: () => restartServer() },
      { title: "Run speed test", sub: "Stream a live tok/s benchmark in Chat & Studio", cat: "Chat", run: () => { switchView("overview"); runBenchPrompt(BENCH_PROMPTS.speed); } },
      { title: ["online", "downloading", "starting"].includes(state.status?.gateway?.tunnelState) ? "Stop HTTPS tunnel" : "Start HTTPS tunnel", sub: "Expose authenticated /v1 API & Mobile Chat worldwide via Cloudflare Tunnel", cat: "Cloud", run: async () => { if (await switchView("api")) toggleGatewayTunnel(); } },
      { title: "Pair a device", sub: "Open instant mobile Pocket Cloud Chat pairing QR code", cat: "Cloud", run: async () => { if (await switchView("api")) openQrModal(getActiveGatewayOrigin(), getActiveGatewayScopeLabel(), getSelectedGatewayKey()); } },
      { title: "Copy OpenAI API Endpoint", sub: $("endpointText").dataset.full || "http://127.0.0.1:9931/v1", cat: "API", kbd: "C", run: () => copyText($("endpointText").dataset.full, "API endpoint copied") },
      { title: "Open Video Studio", sub: "Generate local AI videos with FastWan 2.2, Wan 2.1, LTX-2.3 & MiniMax-H3", cat: "Studio", kbd: "0", run: () => { switchView("video"); } },
      { title: "Check for ForgeLlama Studio updates", sub: "Inspect app version and 1-click self-update from GitHub Releases", cat: "App", run: () => { openAppUpdateModal(true); } },
      { title: "Check runtime", sub: "Verify llama.cpp, CUDA/cudart, Adreno OpenCL, Metal or Vulkan libraries", cat: "Engine", run: () => { switchView("engine"); } },
      { title: "Open model folder", sub: (state.config && state.config.modelDir) || "Open local GGUF folder", cat: "Files", run: () => apiFetch("/api/open-folder", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ target: "models" }) }, true).catch(() => {}) },
      { title: "Open generated videos folder", sub: "Open saved local AI video clips in Explorer / Finder", cat: "Files", run: () => apiFetch("/api/open-folder", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ target: "videos" }) }, true).catch(() => {}) }
    ];

    state.presets.filter((p) => p.available !== false).forEach((p) => {
      items.push({
        title: `Select Model: ${p.name}`,
        sub: `${p.badge || "GGUF"}${p.sizeGB ? " · " + p.sizeGB + " GB" : ""} — switch preset & save`,
        cat: "Model",
        run: async () => {
          state.selectedPresetId = p.id;
          $("cfgFlags").value = p.flags;
          syncControlsFromFlags(p.flags);
          renderPresetCards();
          renderPresetDropdown();
          await saveConfig(false);
          toast(`Selected ${p.name}`);
        }
      });
    });

    for (const [index, view] of VIEW_KEYS.entries()) {
      const name = $("tab-" + view).querySelector("span").textContent;
      items.push({ title: "Open " + name, sub: view === "cloud-gpu" ? "SSH connection" : "", cat: "View", kbd: String(index + 1), run: () => switchView(view) });
    }

    [
      ["speed", "Profile: ⚡ Max speed", "Full GPU offload + Flash Attention + 16K Q8 cache"],
      ["balanced", "Profile: ⚖ Balanced", "Balanced context + Q8 KV compression"],
      ["context", "Profile: 📚 64K Long Context", "64K context + Q4 KV memory compression"],
      ["maxctx", "Profile: 🌌 Model Max Context", "Set context to this model's full native limit (e.g. 1M) with Q4 KV cache"],
      ["unified", "Profile: 🔋 Unified / ARM Optimal", "Optimized for RTX/DGX Spark, Snapdragon & Apple Silicon"],
      ["safe", "Profile: 🛡 Low VRAM", "Compact 8K context + Q4 KV cache"]
    ].forEach(([prof, title, sub]) => {
      items.push({ title, sub, cat: "Tuning", run: () => { switchView("config"); applySmartProfile(prof); } });
    });

    return items;
  }

  function renderCmdList() {
    const q = ($("cmdInput").value || "").trim().toLowerCase();
    const all = buildCmdItems();
    const filtered = q ? all.filter((it) => q.split(/\s+/).every((word) => (it.title + " " + it.sub + " " + it.cat).toLowerCase().includes(word))) : all;
    state.cmdItems = filtered;
    if (state.cmdIndex >= filtered.length) state.cmdIndex = 0;
    const list = $("cmdList");
    if (filtered.length === 0) {
      list.innerHTML = `<div class="log-empty">No matching commands for "${escHtml(q)}".</div>`;
      return;
    }
    list.innerHTML = filtered.map((it, idx) => `
      <button type="button" class="cmd-item ${idx === state.cmdIndex ? "active" : ""}" data-cidx="${idx}">
        <div class="cmd-item-left">
          <span class="cmd-item-title">${escHtml(it.title)}</span>
          ${it.sub ? '<span class="cmd-item-sub">' + escHtml(it.sub) + '</span>' : ""}
        </div>
        <div class="cmd-item-right">
          <span class="cmd-cat">${escHtml(it.cat)}</span>
          ${it.kbd ? `<kbd>${escHtml(it.kbd)}</kbd>` : ""}
        </div>
      </button>
    `).join("");
    list.querySelectorAll(".cmd-item").forEach((btn) => {
      btn.onmouseenter = () => {
        state.cmdIndex = Number(btn.dataset.cidx);
        list.querySelectorAll(".cmd-item").forEach((x, i) => x.classList.toggle("active", i === state.cmdIndex));
      };
      btn.onclick = () => execCmdItem(Number(btn.dataset.cidx));
    });
    const activeEl = list.querySelector(".cmd-item.active");
    if (activeEl) activeEl.scrollIntoView({ block: "nearest" });
  }

  function openCmdPalette() {
    state.cmdReturnFocus = document.activeElement;
    state.cmdOpen = true;
    state.cmdIndex = 0;
    $("cmdInput").value = "";
    $("cmdModal").classList.remove("hidden");
    renderCmdList();
    setTimeout(() => $("cmdInput").focus(), 10);
  }

  function closeCmdPalette() {
    if (!state.cmdOpen) return;
    state.cmdOpen = false;
    $("cmdModal").classList.add("hidden");
    state.cmdReturnFocus?.focus();
  }

  function execCmdItem(idx) {
    const it = state.cmdItems[idx];
    closeCmdPalette();
    if (it && it.run) it.run();
  }

  if ($("btnCmdPalette")) $("btnCmdPalette").onclick = openCmdPalette;
  if ($("cmdModal")) $("cmdModal").onclick = (e) => { if (e.target.id === "cmdModal") closeCmdPalette(); };
  if ($("cmdInput")) {
    $("cmdInput").oninput = () => { state.cmdIndex = 0; renderCmdList(); };
    $("cmdInput").onkeydown = (e) => {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        if (state.cmdItems.length > 0) { state.cmdIndex = (state.cmdIndex + 1) % state.cmdItems.length; renderCmdList(); }
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        if (state.cmdItems.length > 0) { state.cmdIndex = (state.cmdIndex - 1 + state.cmdItems.length) % state.cmdItems.length; renderCmdList(); }
      } else if (e.key === "Enter") {
        e.preventDefault();
        execCmdItem(state.cmdIndex);
      } else if (e.key === "Escape") {
        e.preventDefault();
        closeCmdPalette();
      }
    };
  }

  // Tuning & Smart Profiles wiring
  document.querySelectorAll("[data-profile]").forEach((btn) => {
    btn.onclick = () => applySmartProfile(btn.dataset.profile);
  });
  $("ctxChips").addEventListener("click", (e) => {
    const chip = e.target.closest(".ctx-chip");
    if (chip && chip.dataset.ctx) applyTunerChange("ctx", chip.dataset.ctx);
  });
  $("tuneCtx").oninput = (e) => applyTunerChange("ctx", e.target.value);
  $("tunePort").oninput = (e) => applyTunerChange("port", e.target.value);
  $("tuneKv").onchange = (e) => applyTunerChange("kv", e.target.value);
  $("tuneNgl").oninput = (e) => applyTunerChange("ngl", e.target.value);
  $("tuneNcmoe").oninput = (e) => applyTunerChange("ncmoe", e.target.value);
  $("tuneT").oninput = (e) => applyTunerChange("t", e.target.value);
  $("tuneTb").oninput = (e) => applyTunerChange("tb", e.target.value);
  $("tuneTemp").oninput = (e) => applyTunerChange("temp", e.target.value);
  $("tuneTopP").oninput = (e) => applyTunerChange("topP", e.target.value);
  $("tuneTopK").oninput = (e) => applyTunerChange("topK", e.target.value);
  if ($("tuneMmproj")) $("tuneMmproj").onchange = (e) => applyTunerChange("mmproj", e.target.value);
  if ($("tuneDraft")) $("tuneDraft").onchange = (e) => applyTunerChange("draft", e.target.value);
  $("cfgFlags").oninput = () => { syncControlsFromFlags($("cfgFlags").value); markConfigDirty(true); };
  $("cfgExe").oninput = () => markConfigDirty(true);
  $("cfgDir").oninput = () => markConfigDirty(true);
  $("btnRefreshPresets").onclick = async () => { await loadConfig(); await loadLocalModels(); toast("Model directory rescanned"); };
  $("btnResetPreset").onclick = resetActivePreset;
  $("btnCreateShortcut").onclick = async () => {
    try {
      const r = await apiFetch("/api/create-shortcut", { method: "POST" }, true);
      const j = await r.json();
      toast(j.ok ? "Created 'ForgeLlama Studio' shortcut on Desktop" : (j.error || "Could not create shortcut"));
    } catch { toast("Failed to create shortcut"); }
  };
  $("btnSaveConfig").onclick = () => saveConfig(false);
  $("btnSaveRestart").onclick = () => saveConfig(true);

  // API & API Gateway wiring
  if ($("btnRefreshGw")) $("btnRefreshGw").onclick = async () => { await loadGatewayStatus(); toast("Gateway status refreshed"); };
  if ($("btnToggleTunnel")) $("btnToggleTunnel").onclick = toggleGatewayTunnel;
  if ($("btnCopyActiveBase")) $("btnCopyActiveBase").onclick = () => copyText($("apiBaseUrl").textContent, "Active /v1 base URL copied");
  if ($("btnPairPhoneHero")) $("btnPairPhoneHero").onclick = () => openQrModal(getActiveGatewayOrigin(), getActiveGatewayScopeLabel(), getSelectedGatewayKey());

  if ($("chkGwLan")) $("chkGwLan").onchange = (e) => updateGatewayConfig({ bindLan: !!e.target.checked }, e.target.checked ? "Wi-Fi / LAN Gateway enabled on 0.0.0.0" : "Gateway bound to localhost only");
  if ($("chkGwAutoWake")) $("chkGwAutoWake").onchange = (e) => updateGatewayConfig({ autoWakeServer: !!e.target.checked }, e.target.checked ? "Auto-Wake AI on incoming request enabled" : "Auto-Wake AI disabled");
  if ($("chkGwPreventSleep")) $("chkGwPreventSleep").onchange = (e) => updateGatewayConfig({ preventSleep: !!e.target.checked }, e.target.checked ? "PC sleep prevention enabled while hosting" : "PC sleep prevention disabled");
  if ($("selGwRpm")) $("selGwRpm").onchange = (e) => updateGatewayConfig({ rateLimitRpm: parseInt(e.target.value, 10) || 0 }, "API key rate limit updated");

  if ($("selGwTunnelMode")) {
    $("selGwTunnelMode").onchange = (e) => {
      if ($("gwTokenFields")) $("gwTokenFields").classList.toggle("hidden", e.target.value !== "token");
    };
  }
  if ($("btnSaveGwTunnel")) {
    const saveTunnel = $("btnSaveGwTunnel");
    saveTunnel.closest("details").addEventListener("input", () => { state.tunnelEditVersion++; });
    saveTunnel.onclick = async () => {
      const version = state.tunnelEditVersion;
      saveTunnel.disabled = true;
      const patch = {
        tunnelMode: $("selGwTunnelMode").value,
        port: parseInt($("inpGwPort").value, 10) || 9940,
        customHostname: $("inpGwHostname").value.trim(),
        autoTunnel: !!$("chkGwAutoTunnel").checked
      };
      const tokVal = $("inpGwToken").value.trim();
      if (tokVal) patch.tunnelToken = tokVal;
      const saved = await updateGatewayConfig(patch, "Tunnel & domain settings saved");
      saveTunnel.disabled = false;
      if (saved && state.tunnelEditVersion === version) {
        state.tunnelEditVersion = 0;
        $("inpGwToken").value = "";
        renderGatewayView();
      }
    };
  }
  if ($("gwKeyForm")) {
    $("gwKeyForm").onsubmit = (e) => {
      e.preventDefault();
      createGatewayKey($("inpNewKeyName").value.trim());
    };
  }
  if ($("chkShowSnippetKey")) {
    $("chkShowSnippetKey").onchange = (e) => {
      state.showSnippetKey = !!e.target.checked;
      renderGatewaySnippets();
    };
  }
  $("snippetTabs").querySelectorAll(".seg").forEach((btn) => {
    btn.onclick = () => {
      state.snippetLang = btn.dataset.lang;
      $("snippetTabs").querySelectorAll(".seg").forEach((x) => x.classList.toggle("active", x === btn));
      updateApiTab(state.status);
    };
  });
  $("btnCopySnippet").onclick = () => {
    const pre = $("snippetCode");
    copyText((pre && pre.dataset.copyFull) || (pre && pre.textContent) || "", "Working snippet copied (with API key)");
  };

  // QR Modal wiring
  if ($("btnCloseQr")) $("btnCloseQr").onclick = () => $("qrModal").classList.add("hidden");
  if ($("qrModal")) $("qrModal").onclick = (e) => { if (e.target.id === "qrModal") $("qrModal").classList.add("hidden"); };
  if ($("btnCopyQrLink")) $("btnCopyQrLink").onclick = () => copyText(state.qrPairingUrl, "Instant phone pairing link copied");
  if ($("btnOpenRemoteChat")) $("btnOpenRemoteChat").onclick = () => { if (state.qrPairingUrl) window.open(state.qrPairingUrl, "_blank", "noopener"); };

  // Keyboard shortcuts
  const VIEW_KEYS = ["overview", "advisor", "hub", "local", "engine", "config", "api", "console", "cloud-gpu", "video"];
  document.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      if (state.cmdOpen) closeCmdPalette();
      else openCmdPalette();
      return;
    }
    const tag = (e.target && e.target.tagName) || "";
    const typing = tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
    if (e.key === "Escape") {
      const details = e.target.closest?.("#chatSettings[open], #modelDetails[open]");
      if (details) {
        details.open = false;
        details.querySelector("summary").focus();
        return;
      }
      closeCmdPalette();
      $("helpModal").classList.add("hidden");
      $("deleteModal").classList.add("hidden");
      $("tokenModal").classList.add("hidden");
      if ($("qrModal")) $("qrModal").classList.add("hidden");
      if ($("appUpdateModal")) $("appUpdateModal").classList.add("hidden");
      return;
    }
    if (state.cmdOpen) return;
    if ((e.key === "?" || (e.key === "/" && e.shiftKey)) && !typing) {
      e.preventDefault();
      $("helpModal").classList.toggle("hidden");
      return;
    }
    if (typing || e.ctrlKey || e.metaKey || e.altKey) return;
    const k = e.key.toLowerCase();
    if (k === "l") { e.preventDefault(); togglePower(); }
    else if (k === "r") { e.preventDefault(); restartServer(); }
    else if (k === "o") { e.preventDefault(); apiFetch("/api/open-chat", { method: "POST" }, true).catch(() => {}); }
    else if (k === "c") { e.preventDefault(); copyText($("endpointText").dataset.full, "API endpoint copied"); }
    else if (k === "m" || k === "z") { e.preventDefault(); toggleMetrics(); }
    else if (k === "0") { switchView("video"); }
    else if (k >= "1" && k <= "9") { switchView(VIEW_KEYS[parseInt(k, 10) - 1]); }
  });

  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) pollStatus();
  });

  /* ---------- Init ---------- */
  renderChatWorkspace();
  loadConfig({ preserveDirty: true });
  loadLocalModels();
  pollDownloads();
  if (typeof EventSource === "undefined") pollStatus();
  else connectEventStream();
  setInterval(() => {
    if (document.hidden) return;
    if (!state.sseConnected) pollStatus();
  }, 2000);
  setInterval(() => {
    if (document.hidden) return;
    const hasActive = state.downloads.some((d) => d.status === "downloading" || d.status === "queued");
    if (hasActive || state.sawActiveDownload || state.activeView === "hub" || state.activeView === "video") pollDownloads();
    if (state.activeView === "engine" && state.status?.engine?.installing) loadEngineStatus();
    if (state.activeView === "api") loadGatewayStatus();
    if (state.activeView === "video" && (state.status?.video?.generating || state.status?.video?.engineInstalling || state.videoWasGenerating || state.videoData?.packs?.some((p) => p.downloading))) {
      loadVideoStatus();
    }
  }, 1500);

  /* ==================== VIDEO STUDIO ==================== */
  function snapVideoDim(val, mult) {
    const m = Math.max(8, mult || 16);
    const rounded = Math.floor((val + Math.floor(m / 2)) / m) * m;
    return Math.max(m * 4, rounded);
  }

  function snapVideoFrames(requested, pack) {
    const step = Math.max(1, (pack && pack.frameStep) || 4);
    const off = (pack && pack.frameOffset != null) ? pack.frameOffset : 1;
    const clamped = Math.max(off + step, requested);
    const k = Math.floor((clamped - off + Math.floor(step / 2)) / step);
    return Math.max(off + step, off + k * step);
  }

  function resolveVideoDimensions(aspect, quality, pack) {
    const hd = quality === "hd" || quality === "720p";
    const defW = (pack && pack.defaultWidth) || 832;
    const defH = (pack && pack.defaultHeight) || 480;
    let rawW = defW;
    let rawH = defH;
    if (aspect === "9:16") {
      rawW = hd ? 720 : 480;
      rawH = hd ? 1280 : 832;
    } else if (aspect === "1:1") {
      rawW = hd ? 768 : 512;
      rawH = hd ? 768 : 512;
    } else {
      rawW = hd ? 1280 : defW;
      rawH = hd ? 720 : defH;
    }
    const mult = (pack && pack.sizeMultiple) || 16;
    return [snapVideoDim(rawW, mult), snapVideoDim(rawH, mult)];
  }

  function getSelectedVideoPack() {
    const packs = (state.videoData && state.videoData.packs) || [];
    if (!packs.length) return null;
    if (state.videoSelectedPackId) {
      const found = packs.find((p) => p.id === state.videoSelectedPackId);
      if (found) return found;
    }
    return packs.find((p) => p.installed) || packs.find((p) => p.isBestPick) || packs[0];
  }

  function setVideoTab(tab) {
    state.videoTab = tab;
    document.querySelectorAll("#vidSubTabs .seg").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.vidtab === tab);
    });
    const map = { create: "vidTabCreate", models: "vidTabModels", gallery: "vidTabGallery" };
    Object.keys(map).forEach((k) => {
      const el = $(map[k]);
      if (el) el.classList.toggle("active", k === tab);
    });
  }

  function setVideoMode(mode) {
    const pack = getSelectedVideoPack();
    let m = mode || "t2v";
    if (m === "flf2v" && pack && !pack.supportsEndFrame) {
      m = pack.supportsI2v ? "i2v" : "t2v";
    } else if (m === "i2v" && pack && !pack.supportsI2v) {
      m = "t2v";
    }
    state.videoMode = m;
    document.querySelectorAll("#vidModeSeg .seg").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.vidmode === m);
    });
    const row = $("vidFramesRow");
    const endBox = $("vidEndBox");
    if (row) row.classList.toggle("hidden", m === "t2v");
    if (endBox) endBox.classList.toggle("hidden", m !== "flf2v");
  }

  function syncVideoVariantSelect(sel, variants, currentId) {
    if (!sel || !Array.isArray(variants) || !variants.length) return;
    const prev = sel.value;
    const sig = variants.map((v) => `${v.id}:${v.compatible}:${v.recommended}`).join("|");
    if (sel.dataset.sig !== sig) {
      sel.dataset.sig = sig;
      sel.innerHTML = variants.map((v) => {
        const mark = v.recommended ? "★ " : (v.compatible ? "" : "⚠ ");
        const mb = v.totalMB ? ` (~${Math.round(v.totalMB)} MB)` : "";
        return `<option value="${escHtml(v.id)}">${escHtml(mark + v.name + mb)}</option>`;
      }).join("");
    }
    if (prev && variants.some((v) => v.id === prev)) {
      sel.value = prev;
    } else if (currentId && variants.some((v) => v.id === currentId)) {
      sel.value = currentId;
    } else {
      const rec = variants.find((v) => v.recommended) || variants[0];
      if (rec) sel.value = rec.id;
    }
  }

  async function loadVideoStatus() {
    if (state.videoPollInFlight) return;
    state.videoPollInFlight = true;
    state.videoLastFetchAt = Date.now();
    try {
      const r = await apiFetch("/api/video/status", { cache: "no-store" }, false);
      if (!r.ok) return;
      const data = await r.json();
      state.videoData = data;
      state.videoLastGalleryCount = Array.isArray(data.gallery) ? data.gallery.length : 0;
      renderVideoStudio(data);
    } catch {} finally {
      state.videoPollInFlight = false;
    }
  }

  function renderVideoEngine(data) {
    const eng = (data && data.engine) || {};
    const ffPill = $("vidFfmpegPill");
    if (ffPill) {
      if (eng.ffmpegFound) {
        setText(ffPill, "✓ FFmpeg Ready");
        ffPill.className = "pill fit-gpu";
      } else {
        setText(ffPill, "⚠ FFmpeg missing");
        ffPill.className = "pill partial";
      }
    }

    const engPill = $("vidEnginePill");
    if (engPill) {
      if (eng.installing) {
        setText(engPill, `⏳ Installing ${Math.round(eng.progressPct || 0)}%`);
        engPill.className = "pill partial";
      } else if (eng.cudartMissing) {
        setText(engPill, "⚠ CUDA DLLs Needed");
        engPill.className = "pill fit-large";
      } else if (eng.installed) {
        setText(engPill, `✓ ${eng.variant || "Video Runtime Ready"}`);
        engPill.className = "pill fit-gpu";
      } else {
        setText(engPill, "Runtime Not Installed");
        engPill.className = "pill draft";
      }
    }

    syncVideoVariantSelect($("vidEngineVariant"), eng.variants || [], eng.variant);
    syncVideoVariantSelect($("vidEngModelVariant"), eng.variants || [], eng.variant);

    const banner = $("vidEngineBanner");
    if (banner) {
      const needBanner = !eng.installed || !!eng.installing || !!eng.cudartMissing;
      banner.classList.toggle("hidden", !needBanner);
    }

    const progWrap = $("vidEngProgWrap");
    if (progWrap) {
      progWrap.classList.toggle("hidden", !eng.installing);
      if (eng.installing) {
        const pct = Math.max(2, Math.min(100, eng.progressPct || 0));
        setText($("vidEngProgStage"), eng.stage || "Downloading video runtime…");
        const spd = eng.speedMBps > 0 ? ` · ${Number(eng.speedMBps).toFixed(1)} MB/s` : "";
        const mb = eng.totalMB > 0 ? `${Number(eng.downloadedMB || 0).toFixed(0)}/${Number(eng.totalMB).toFixed(0)} MB` : "";
        setText($("vidEngProgPct"), `${Math.round(pct)}%${mb ? " (" + mb + ")" : ""}${spd}`);
        const fill = $("vidEngProgFill");
        if (fill) fill.style.width = `${pct}%`;
      }
    }

    const btnInst = $("btnInstallVideoEngine");
    const btnCanc = $("btnCancelVideoEngine");
    const btnModInst = $("btnVidInstallOrUpdate");
    if (btnInst) {
      btnInst.disabled = !!eng.installing;
      if (eng.installing) {
        setText(btnInst, "Installing…");
      } else if (eng.cudartMissing) {
        setText(btnInst, "Repair CUDA Runtime");
      } else {
        setText(btnInst, "Install Video Runtime");
      }
    }
    if (btnCanc) btnCanc.classList.toggle("hidden", !eng.installing);
    if (btnModInst) {
      btnModInst.disabled = !!eng.installing;
      setText(btnModInst, eng.installing ? "Installing…" : (eng.installed ? "Reinstall / Update Engine" : "Install Video Runtime"));
    }

    if (eng.cudartMissing) {
      setText($("vidEngineTitle"), "Repair NVIDIA CUDA Runtime DLLs (cudart-sd) for stable-diffusion.cpp");
      setText($("vidEngineDesc"), eng.error || "sd-cli was found, but CUDA runtime libraries (cudart64 / cublas64) need to be paired into video-engine.");
    } else if (eng.error && !eng.installing) {
      setText($("vidEngineTitle"), "Video Engine Setup Needs Attention");
      setText($("vidEngineDesc"), eng.error);
    } else {
      setText($("vidEngineTitle"), `Install stable-diffusion.cpp (${eng.releaseTag || "latest"}) for native local video`);
      setText($("vidEngineDesc"), "Automatically downloads sd-cli + matching GPU compute DLLs with zero Python setup. Recommended build pre-selected.");
    }

    const tag = $("vidEngCardTag");
    const desc = $("vidEngCardDesc");
    if (tag) {
      if (eng.installing) {
        setText(tag, `Installing ${Math.round(eng.progressPct || 0)}%`);
        tag.className = "pill partial";
      } else if (eng.cudartMissing) {
        setText(tag, "CUDA DLLs Missing");
        tag.className = "pill fit-large";
      } else if (eng.installed) {
        setText(tag, `✓ Installed (${eng.installedTag || eng.variant})`);
        tag.className = "pill fit-gpu";
      } else {
        setText(tag, "Not Installed");
        tag.className = "pill partial";
      }
    }
    if (desc) {
      const ffTxt = eng.ffmpegFound
        ? `FFmpeg detected (${eng.ffmpegPath || "on PATH"}) for crisp H.264 MP4 encoding.`
        : "FFmpeg not found on PATH — winget install Gyan.FFmpeg enables MP4 (falls back to WebM/AVI otherwise).";
      setText(desc, eng.installed ? `${eng.binPath} · ${ffTxt}` : ffTxt);
    }
  }

  function updateVideoSpecPreview() {
    const el = $("vidSpecPreview");
    if (!el) return;
    const pack = getSelectedVideoPack();
    if (!pack) {
      setText(el, "Select or download a Video Model Pack to configure resolution & frame schedule");
      return;
    }
    const [w, h] = resolveVideoDimensions(state.videoAspect, state.videoQuality, pack);
    const fps = pack.fixedFps || pack.defaultFps || 16;
    const off = pack.frameOffset != null ? pack.frameOffset : 1;
    const reqFrames = Math.max(5, Math.round((state.videoDuration || 3) * fps) + off);
    const frames = snapVideoFrames(reqFrames, pack);
    const approxSec = Math.max(0.5, (frames - off) / fps).toFixed(1);
    const stepsInput = $("vidSteps");
    const customSteps = stepsInput && stepsInput.value ? parseInt(stepsInput.value, 10) : 0;
    const steps = (customSteps > 0 ? customSteps : pack.steps) || 20;
    const audioOn = pack.supportsAudio && $("vidAudioChk") && $("vidAudioChk").checked;
    setText(
      el,
      `${w}×${h} · ${frames} frames (~${approxSec}s) @ ${fps} fps · ${steps} steps${audioOn ? " · 🔊 Stereo Audio" : ""}`
    );
  }

  function renderVideoCreate(data) {
    const packs = (data && data.packs) || [];
    const sel = $("vidPackSelect");
    const installedCount = packs.filter((p) => p.installed).length;
    setText($("vidModelsBadge"), `${installedCount}/${packs.length}`);
    setText($("vidGalleryBadge"), String((data && data.gallery && data.gallery.length) || 0));

    if (!state.videoSelectedPackId && packs.length) {
      const pick = packs.find((p) => p.installed) || packs.find((p) => p.isBestPick) || packs[0];
      if (pick) state.videoSelectedPackId = pick.id;
    }

    if (sel && packs.length) {
      const sig = packs.map((p) => `${p.id}:${p.installed}:${p.downloading}:${p.fitLabel}`).join("|");
      if (sel.dataset.sig !== sig) {
        sel.dataset.sig = sig;
        sel.innerHTML = packs.map((p) => {
          const st = p.installed ? "✓ " : (p.downloading ? "⏳ " : "↓ ");
          const best = p.isBestPick ? " ★ Best" : "";
          return `<option value="${escHtml(p.id)}">${escHtml(`${st}${p.name} — ${p.fitLabel}${best}`)}</option>`;
        }).join("");
      }
      if (state.videoSelectedPackId && packs.some((p) => p.id === state.videoSelectedPackId)) {
        sel.value = state.videoSelectedPackId;
      }
    }

    const pack = getSelectedVideoPack();
    const sumEl = $("vidPackSummary");
    if (sumEl && pack) {
      const caps = ["T2V"];
      if (pack.supportsI2v) caps.push("I2V");
      if (pack.supportsEndFrame) caps.push("First→Last");
      if (pack.supportsAudio) caps.push("Audio");
      const statusTxt = pack.installed
        ? `Ready on disk (${pack.totalSizeGB} GB)`
        : (pack.downloading ? "Downloading files…" : `Download needed (${pack.missingSizeGB} GB) — open Video Models`);
      setText(sumEl, `${pack.tagline} · ${caps.join(" / ")} · ${pack.fitNote} · ${statusTxt}`);
    }

    document.querySelectorAll("#vidModeSeg .seg").forEach((btn) => {
      const m = btn.dataset.vidmode;
      let supported = true;
      if (pack) {
        if (m === "i2v") supported = !!pack.supportsI2v;
        if (m === "flf2v") supported = !!pack.supportsEndFrame;
      }
      btn.disabled = !supported;
      btn.title = supported ? "" : `Selected pack (${pack ? pack.name : "model"}) does not support ${btn.textContent}`;
    });
    setVideoMode(state.videoMode);

    const audioRow = $("vidAudioRow");
    if (audioRow) {
      audioRow.classList.toggle("hidden", !(pack && pack.supportsAudio));
    }

    const pauseRow = $("vidPauseLlmRow");
    const st = state.status && state.status.status;
    const llmRunning = st === "ready" || st === "generating" || st === "loading";
    if (pauseRow) pauseRow.classList.toggle("hidden", !llmRunning);

    const stepsEl = $("vidSteps");
    const cfgEl = $("vidCfg");
    if (stepsEl && pack) stepsEl.placeholder = `Auto (${pack.steps})`;
    if (cfgEl && pack) cfgEl.placeholder = `Auto (${pack.cfgScale})`;

    updateVideoSpecPreview();
  }

  function renderVideoJob(data) {
    const job = (data && data.job) || {};
    const jobCard = $("vidJobCard");
    const btnGen = $("btnVidGenerate");
    const btnCan = $("btnVidCancel");
    const errCard = $("vidErrCard");

    if (jobCard) jobCard.classList.toggle("hidden", !job.generating);
    if (btnCan) btnCan.classList.toggle("hidden", !job.generating);
    if (btnGen) {
      btnGen.disabled = !!job.generating;
      setText(btnGen, job.generating ? "⏳ Rendering Video…" : "🎬 Generate Video");
    }

    if (job.generating) {
      setText($("vidJobStage"), job.stage || "Rendering…");
      const stTxt = job.stepsTotal > 0 ? `${job.stepsDone || 0} / ${job.stepsTotal} steps` : `${job.width || 0}×${job.height || 0}`;
      setText($("vidJobSteps"), stTxt);
      const etaTxt = job.etaSec > 0 ? ` · ETA ${Math.round(job.etaSec)}s` : "";
      setText($("vidJobEta"), `Elapsed ${Number(job.elapsedSec || 0).toFixed(1)}s${etaTxt}`);
      const fill = $("vidJobFill");
      if (fill) fill.style.width = `${Math.max(4, Math.min(100, job.progressPct || 4))}%`;
      const logEl = $("vidJobLog");
      if (logEl) {
        const atBottom = logEl.scrollHeight - logEl.scrollTop - logEl.clientHeight < 28;
        const txt = Array.isArray(job.logTail) ? job.logTail.join("\n") : "";
        setText(logEl, txt || "Initializing diffusion pipeline…");
        if (atBottom) logEl.scrollTop = logEl.scrollHeight;
      }
    }

    if (errCard) {
      const showErr = !job.generating && !!job.error;
      errCard.classList.toggle("hidden", !showErr);
      if (showErr) setText($("vidErrText"), job.error);
    }

    if (state.videoWasGenerating && !job.generating && job.outputFile) {
      toast("Video render finished!");
      renderVideoPlayer(job.outputFile);
    }
    state.videoWasGenerating = !!job.generating;
  }

  function renderVideoPlayer(preferredFile) {
    const gallery = (state.videoData && state.videoData.gallery) || [];
    let item = null;
    const targetName = preferredFile || state.videoCurrentFile;
    if (targetName) item = gallery.find((g) => g.fileName === targetName) || null;
    if (!item && gallery.length) item = gallery[0];

    const emptyEl = $("vidEmptyStage");
    const wrapEl = $("vidPlayerWrap");
    const player = $("vidPlayer");
    if (!item) {
      if (emptyEl) emptyEl.classList.remove("hidden");
      if (wrapEl) wrapEl.classList.add("hidden");
      if (player && player.getAttribute("src")) {
        player.removeAttribute("src");
        player.load();
      }
      state.videoCurrentFile = "";
      return;
    }

    if (emptyEl) emptyEl.classList.add("hidden");
    if (wrapEl) wrapEl.classList.remove("hidden");
    const url = `/api/video/file/${encodeURIComponent(item.fileName)}`;
    if (state.videoCurrentFile !== item.fileName) {
      state.videoCurrentFile = item.fileName;
      if (player) player.src = url;
    }
    const dl = $("btnVidDownload");
    if (dl) {
      dl.href = url;
      dl.download = item.fileName;
    }
    const meta = $("vidPlayerMeta");
    if (meta) {
      meta.innerHTML = [
        `<span class="pill fit-gpu">${escHtml(item.packName || item.packId)}</span>`,
        `<span class="pill quant">${item.width}×${item.height}</span>`,
        `<span class="pill quant">${Number(item.durationSec || 0).toFixed(1)}s @ ${item.fps}fps</span>`,
        `<span class="pill quant">${item.steps} steps</span>`,
        item.hasAudio ? `<span class="pill draft">🔊 Audio</span>` : "",
        `<span class="pill quant">${Number(item.sizeMB || 0).toFixed(1)} MB · ${Number(item.renderSec || 0).toFixed(1)}s render</span>`,
      ].filter(Boolean).join("");
    }
  }

  function renderVideoRecent(data) {
    const gallery = (data && data.gallery) || [];
    const wrap = $("vidRecentWrap");
    const strip = $("vidRecentStrip");
    if (!wrap || !strip) return;
    if (!gallery.length) {
      wrap.classList.add("hidden");
      strip.innerHTML = "";
      return;
    }
    wrap.classList.remove("hidden");
    strip.innerHTML = gallery.slice(0, 6).map((item) => {
      const sel = item.fileName === state.videoCurrentFile ? " selected" : "";
      const title = escHtml(item.prompt || item.fileName);
      const sub = `${item.width}×${item.height} · ${Number(item.durationSec || 0).toFixed(1)}s${item.hasAudio ? " · 🔊" : ""}`;
      return `<button type="button" class="vid-recent-item${sel}" data-vfile="${escHtml(item.fileName)}">
        <span class="vid-recent-title">${title}</span>
        <span class="vid-recent-sub">${escHtml(sub)}</span>
      </button>`;
    }).join("");
  }

  function vidFitClass(fit) {
    if (fit === "fast") return "fit-gpu";
    if (fit === "offload") return "fit-hybrid";
    return "fit-large";
  }

  function renderVideoModels(data) {
    const grid = $("vidPacksGrid");
    if (!grid) return;
    const packs = (data && data.packs) || [];
    grid.innerHTML = packs.map((p) => {
      const cardCls = `vid-pack-card${p.isBestPick ? " best" : ""}${p.installed ? " ready" : ""}`;
      const bestPill = p.isBestPick ? `<span class="pill best-pick">★ Best for your PC</span>` : "";
      const fitPill = `<span class="pill ${vidFitClass(p.fit)}">${escHtml(p.fitLabel)}</span>`;
      const caps = [
        p.supportsT2v ? `<span class="pill quant">Text → Video</span>` : "",
        p.supportsI2v ? `<span class="pill quant">Image → Video</span>` : "",
        p.supportsEndFrame ? `<span class="pill vision">First → Last Frame</span>` : "",
        p.supportsAudio ? `<span class="pill draft">🔊 Audio + Video</span>` : "",
        `<span class="pill quant">${escHtml(p.license)}</span>`,
      ].filter(Boolean).join("");

      const sharedNote = p.sharedSavedGB > 0.05
        ? `<div class="vid-pc-sub" style="color:var(--ready-bright)">✓ Reuses ${Number(p.sharedSavedGB).toFixed(1)} GB shared text encoder / VAE already on disk</div>`
        : "";

      const filesHtml = (p.files || []).map((f) => {
        const cls = f.installed ? "vid-pf-row ok" : "vid-pf-row";
        const st = f.installed ? "✓ Ready" : (f.active ? "⏳ Downloading" : (f.required ? "Missing" : "Optional"));
        return `<div class="${cls}">
          <span>${escHtml(f.role)} · ${escHtml(f.repoPath.split("/").pop())}</span>
          <span class="mono">${Number(f.sizeGB).toFixed(2)} GB · ${st}</span>
        </div>`;
      }).join("");

      const dlJob = (state.downloads || []).find(
        (j) => j.repoId === `video:${p.id}` && j.status !== "completed" && j.status !== "cancelled"
      );

      let dlStatusHtml = "";
      if (dlJob) {
        const pct = Math.max(0, Math.min(100, Number(dlJob.progressPct || 0)));
        const isErr = dlJob.status === "error";
        const isPaused = dlJob.status === "paused";
        const spdTxt = dlJob.speedMBps > 0 ? ` · ${Number(dlJob.speedMBps).toFixed(1)} MB/s` : "";
        const etaTxt = dlJob.etaSec > 0 ? ` · ETA ${fmtEta(dlJob.etaSec)}` : "";
        const fTxt = dlJob.totalFiles > 1 ? `File ${dlJob.currentFile}/${dlJob.totalFiles} · ` : "";
        const topLabel = isErr
          ? `${fTxt}Error`
          : (isPaused
              ? `Paused at ${pct.toFixed(1)}%`
              : (dlJob.status === "queued"
                  ? "Queued…"
                  : `${fTxt}${fmtBytes(dlJob.downloadedBytes)} / ${fmtBytes(dlJob.totalBytes)} (${pct.toFixed(1)}%)${spdTxt}${etaTxt}`));
        const dlActions = isErr || isPaused
          ? `<button type="button" class="mini-btn accent" data-dl-job="${escHtml(dlJob.id)}" data-dl-act="resume">${isErr ? "Retry" : "Resume"}</button>
             <button type="button" class="mini-btn danger" data-dl-job="${escHtml(dlJob.id)}" data-dl-act="cancel">Cancel</button>`
          : `<button type="button" class="mini-btn" data-dl-job="${escHtml(dlJob.id)}" data-dl-act="pause">Pause</button>
             <button type="button" class="mini-btn danger" data-dl-job="${escHtml(dlJob.id)}" data-dl-act="cancel">Cancel</button>`;
        dlStatusHtml = `<div class="vid-pack-dl${isErr ? " err" : ""}">
          <div class="vid-pack-dl-top">
            <span class="mono">${escHtml(topLabel)}</span>
            <div class="vid-pack-dl-actions">${dlActions}</div>
          </div>
          <div class="dl-bar${isErr ? " err" : ""}"><i style="width:${pct}%"></i></div>
          ${dlJob.error ? `<div class="vid-pack-dl-err">${escHtml(dlJob.error)}</div>` : ""}
        </div>`;
      }

      let footBtn = "";
      if (p.installed) {
        footBtn = `<button type="button" class="btn btn-secondary sm" data-vid-use="${escHtml(p.id)}">✓ Use in Studio →</button>`;
      } else if (state.videoQueueingPack === p.id) {
        footBtn = `<button type="button" class="btn btn-secondary sm" disabled>⏳ Starting Download…</button>`;
      } else if (dlJob && (dlJob.status === "downloading" || dlJob.status === "queued")) {
        footBtn = `<button type="button" class="btn btn-secondary sm" disabled>⏳ Downloading ${Math.round(dlJob.progressPct || 0)}%…</button>`;
      } else if (dlJob && (dlJob.status === "paused" || dlJob.status === "error")) {
        footBtn = `<button type="button" class="btn btn-primary sm" data-vid-dl="${escHtml(p.id)}">${dlJob.status === "error" ? "Retry Pack" : "Resume Pack"}</button>`;
      } else if (p.downloading) {
        footBtn = `<button type="button" class="btn btn-secondary sm" disabled>⏳ Downloading Components…</button>`;
      } else {
        footBtn = `<button type="button" class="btn btn-primary sm" data-vid-dl="${escHtml(p.id)}">Download Pack (${Number(p.missingSizeGB || p.totalSizeGB).toFixed(1)} GB)</button>`;
      }

      return `<div class="${cardCls}">
        <div class="vid-pc-top">
          <div>
            <div class="vid-pc-title">${escHtml(p.name)}</div>
            <div class="vid-pc-sub">${escHtml(p.tagline)}</div>
          </div>
          ${bestPill}
        </div>
        <div class="vid-pc-pills">${fitPill}${caps}</div>
        <div class="vid-pc-desc">${escHtml(p.description)}<br><span style="color:var(--text-3)">${escHtml(p.fitNote)}</span></div>
        ${sharedNote}
        ${dlStatusHtml}
        <div class="vid-pc-files">${filesHtml}</div>
        <div class="vid-pc-foot">
          <span class="mono" style="font-size:11px;color:var(--text-3)">Min ${p.minVramGB} GB VRAM · ${p.steps} steps default</span>
          ${footBtn}
        </div>
      </div>`;
    }).join("");
  }

  function renderVideoGallery(data) {
    const grid = $("vidGalleryGrid");
    if (!grid) return;
    const gallery = (data && data.gallery) || [];
    if (!gallery.length) {
      grid.innerHTML = `<div class="vid-empty-stage" style="grid-column:1/-1">
        <div class="vid-empty-icon">🎞</div>
        <h3>No rendered videos yet</h3>
        <p>Generate your first clip in the Create tab — every finished MP4/WebM appears here for instant playback, prompt reuse, or export.</p>
      </div>`;
      return;
    }
    grid.innerHTML = gallery.map((item) => {
      const url = `/api/video/file/${encodeURIComponent(item.fileName)}`;
      return `<div class="vid-gal-card">
        <video src="${url}" preload="metadata" controls playsinline></video>
        <div class="vid-gal-body">
          <div class="vid-gal-prompt" title="${escHtml(item.prompt)}">${escHtml(item.prompt || item.fileName)}</div>
          <div class="vid-gal-meta">${escHtml(item.packName || item.packId)} · ${item.width}×${item.height} · ${Number(item.durationSec || 0).toFixed(1)}s${item.hasAudio ? " · 🔊" : ""} · ${Number(item.sizeMB || 0).toFixed(1)} MB</div>
          <div class="vid-gal-actions">
            <button type="button" class="mini-btn" data-gal-play="${escHtml(item.fileName)}">Stage</button>
            <button type="button" class="mini-btn" data-gal-reuse="${escHtml(item.fileName)}">Reuse</button>
            <a class="mini-btn" href="${url}" download="${escHtml(item.fileName)}">Save</a>
            <button type="button" class="mini-btn" data-gal-del="${escHtml(item.fileName)}">Delete</button>
          </div>
        </div>
      </div>`;
    }).join("");
  }

  function renderVideoStudio(data) {
    if (!data) return;
    renderVideoEngine(data);
    renderVideoCreate(data);
    renderVideoJob(data);
    renderVideoPlayer();
    renderVideoRecent(data);
    renderVideoModels(data);
    renderVideoGallery(data);
  }

  function handleVideoFrameFile(slot, file) {
    if (!file) return;
    if (!file.type || !file.type.startsWith("image/")) {
      toast("Please choose a PNG, JPG, or WebP image file.");
      return;
    }
    if (file.size > 20 * 1024 * 1024) {
      toast("Image exceeds 20 MB limit — choose a smaller image.");
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      const res = String(reader.result || "");
      if (slot === "init") {
        state.videoInitDataUrl = res;
        const img = $("vidInitPreview");
        if (img) { img.src = res; img.classList.remove("hidden"); }
        if ($("vidInitPlaceholder")) $("vidInitPlaceholder").classList.add("hidden");
        if ($("btnVidInitClear")) $("btnVidInitClear").classList.remove("hidden");
      } else {
        state.videoEndDataUrl = res;
        const img = $("vidEndPreview");
        if (img) { img.src = res; img.classList.remove("hidden"); }
        if ($("vidEndPlaceholder")) $("vidEndPlaceholder").classList.add("hidden");
        if ($("btnVidEndClear")) $("btnVidEndClear").classList.remove("hidden");
      }
    };
    reader.readAsDataURL(file);
  }

  function clearVideoFrame(slot) {
    if (slot === "init") {
      state.videoInitDataUrl = "";
      if ($("vidInitInput")) $("vidInitInput").value = "";
      if ($("vidInitPreview")) { $("vidInitPreview").removeAttribute("src"); $("vidInitPreview").classList.add("hidden"); }
      if ($("vidInitPlaceholder")) $("vidInitPlaceholder").classList.remove("hidden");
      if ($("btnVidInitClear")) $("btnVidInitClear").classList.add("hidden");
    } else {
      state.videoEndDataUrl = "";
      if ($("vidEndInput")) $("vidEndInput").value = "";
      if ($("vidEndPreview")) { $("vidEndPreview").removeAttribute("src"); $("vidEndPreview").classList.add("hidden"); }
      if ($("vidEndPlaceholder")) $("vidEndPlaceholder").classList.remove("hidden");
      if ($("btnVidEndClear")) $("btnVidEndClear").classList.add("hidden");
    }
  }

  async function installVideoEngine(fromModelsTab) {
    const sel = $(fromModelsTab ? "vidEngModelVariant" : "vidEngineVariant");
    const variant = (sel && sel.value) || "";
    try {
      const r = await apiFetch("/api/video/engine/install", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ variant })
      }, true);
      const j = await r.json().catch(() => ({}));
      if (!r.ok || !j.ok) {
        toast(j.error || "Could not start video runtime installer.");
        return;
      }
      toast("Installing stable-diffusion.cpp video runtime…");
      loadVideoStatus();
    } catch {
      toast("Failed to reach Forge backend.");
    }
  }

  async function cancelVideoEngineInstall() {
    await apiFetch("/api/video/engine/cancel", { method: "POST" }, true).catch(() => {});
    toast("Cancelling video runtime install…");
    loadVideoStatus();
  }

  async function downloadVideoPack(packId) {
    if (!packId || state.videoQueueingPack === packId) return;
    state.videoQueueingPack = packId;
    if (state.videoData) renderVideoModels(state.videoData);
    try {
      const r = await apiFetch("/api/video/packs/download", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ packId, includeAudio: true })
      }, true);
      const j = await r.json().catch(() => ({}));
      if (!r.ok || !j.ok) {
        toast(j.error || "Could not start model pack download.");
        return;
      }
      toast(j.alreadyInstalled ? `${packId} is already complete on disk!` : `Downloading ${packId} — track progress right on the card!`);
      await pollDownloads();
      await loadVideoStatus();
    } catch {
      toast("Could not reach Forge backend.");
    } finally {
      state.videoQueueingPack = "";
      if (state.videoData) renderVideoModels(state.videoData);
    }
  }

  async function enhanceVideoPrompt() {
    const promptEl = $("vidPrompt");
    const raw = promptEl ? promptEl.value.trim() : "";
    if (!raw) {
      toast("Write a short scene idea first before enhancing.");
      return;
    }
    const btn = $("btnVidEnhance");
    if (btn) { btn.disabled = true; setText(btn, "✨ Enhancing…"); }
    try {
      const pack = getSelectedVideoPack();
      const enableAudio = !!(pack && pack.supportsAudio && $("vidAudioChk")?.checked);
      const r = await apiFetch("/api/video/enhance-prompt", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ prompt: raw, mode: state.videoMode, enableAudio })
      }, true);
      const j = await r.json().catch(() => ({}));
      if (!r.ok || !j.ok) {
        toast(j.error || "Start a local LLM (or Cloud GPU) in Chat & Studio to use AI Enhance.");
        return;
      }
      const enhanced = String(j.enhanced || j.prompt || "").trim();
      if (enhanced && promptEl) {
        promptEl.value = enhanced;
        toast("Prompt enhanced by your local AI!");
      } else {
        toast("Local AI returned an empty prompt — try again.");
      }
    } catch {
      toast("Failed to enhance prompt.");
    } finally {
      if (btn) { btn.disabled = false; setText(btn, "✨ Enhance with AI"); }
    }
  }

  async function startVideoRender() {
    const data = state.videoData;
    const eng = (data && data.engine) || {};
    const pack = getSelectedVideoPack();
    if (!eng.installed || eng.cudartMissing) {
      toast("Install the Video Runtime in the banner above first.");
      setVideoTab("models");
      return;
    }
    if (!pack || !pack.installed) {
      toast(`Download '${pack ? pack.name : "a Video Pack"}' in Video Models first.`);
      setVideoTab("models");
      return;
    }
    const prompt = ($("vidPrompt") && $("vidPrompt").value || "").trim();
    if (!prompt) {
      toast("Describe your video scene in the Prompt box first.");
      return;
    }
    if (state.videoMode !== "t2v" && !state.videoInitDataUrl) {
      toast("Drop or choose a Start Frame image for Image-to-Video.");
      return;
    }
    if (state.videoMode === "flf2v" && !state.videoEndDataUrl) {
      toast("Drop or choose an End Keyframe image for First → Last Frame mode.");
      return;
    }

    const stepsVal = parseInt($("vidSteps")?.value || "", 10);
    const cfgVal = parseFloat($("vidCfg")?.value || "");
    const seedVal = parseInt($("vidSeed")?.value || "-1", 10);
    const payload = {
      packId: pack.id,
      mode: state.videoMode,
      prompt,
      negativePrompt: ($("vidNegPrompt")?.value || "").trim(),
      aspect: state.videoAspect,
      quality: state.videoQuality,
      durationSec: state.videoDuration,
      steps: stepsVal > 0 ? stepsVal : null,
      cfgScale: cfgVal > 0 ? cfgVal : null,
      seed: isNaN(seedVal) ? -1 : seedVal,
      enableAudio: !!(pack.supportsAudio && $("vidAudioChk")?.checked),
      memoryMode: $("vidMemMode")?.value || "auto",
      initImageDataUrl: state.videoMode !== "t2v" ? state.videoInitDataUrl : null,
      endImageDataUrl: state.videoMode === "flf2v" ? state.videoEndDataUrl : null,
      pauseLlm: !!($("vidPauseLlmRow") && !$("vidPauseLlmRow").classList.contains("hidden") && $("vidPauseLlmChk")?.checked),
      resumeLlmAfter: true,
    };

    try {
      const r = await apiFetch("/api/video/generate", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload)
      }, true);
      const j = await r.json().catch(() => ({}));
      if (!r.ok || !j.ok) {
        if ($("vidErrCard")) $("vidErrCard").classList.remove("hidden");
        if ($("vidErrText")) setText($("vidErrText"), j.error || "Could not start video generation.");
        toast(j.error || "Could not start render.");
        return;
      }
      state.videoWasGenerating = true;
      toast("Video render started!");
      loadVideoStatus();
    } catch {
      toast("Failed to reach Forge backend.");
    }
  }

  async function cancelVideoRender() {
    await apiFetch("/api/video/cancel", { method: "POST" }, true).catch(() => {});
    toast("Stopping video render…");
    loadVideoStatus();
  }

  function reuseVideoSettings(item) {
    if (!item) return;
    if (item.packId) state.videoSelectedPackId = item.packId;
    if ($("vidPrompt")) $("vidPrompt").value = item.prompt || "";
    if ($("vidNegPrompt")) $("vidNegPrompt").value = item.negativePrompt || "";
    if ($("vidSeed") && item.seed != null) $("vidSeed").value = String(item.seed);
    setVideoMode(item.mode || "t2v");
    setVideoTab("create");
    renderVideoCreate(state.videoData);
    toast("Loaded clip settings into Create Studio.");
  }

  async function deleteVideoItem(fileName) {
    if (!fileName) return;
    try {
      const r = await apiFetch("/api/video/delete", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ fileName })
      }, true);
      if (r.ok) {
        if (state.videoCurrentFile === fileName) state.videoCurrentFile = "";
        toast("Video deleted.");
        loadVideoStatus();
      }
    } catch {}
  }

  function bindVideoDropzone(dropEl, inputEl, slot) {
    if (!dropEl || !inputEl) return;
    dropEl.addEventListener("click", () => inputEl.click());
    dropEl.addEventListener("keydown", (e) => {
      if (e.key === "Enter" || e.key === " ") { e.preventDefault(); inputEl.click(); }
    });
    inputEl.addEventListener("change", () => {
      const f = inputEl.files && inputEl.files[0];
      if (f) handleVideoFrameFile(slot, f);
    });
    dropEl.addEventListener("dragover", (e) => {
      e.preventDefault();
      dropEl.classList.add("drag");
    });
    dropEl.addEventListener("dragleave", () => dropEl.classList.remove("drag"));
    dropEl.addEventListener("drop", (e) => {
      e.preventDefault();
      dropEl.classList.remove("drag");
      const f = e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files[0];
      if (f) handleVideoFrameFile(slot, f);
    });
  }

  function initVideoStudio() {
    $("vidSubTabs")?.addEventListener("click", (e) => {
      const btn = e.target.closest("[data-vidtab]");
      if (btn) setVideoTab(btn.dataset.vidtab);
    });
    $("btnVidGoModels")?.addEventListener("click", () => setVideoTab("models"));
    $("btnVidEmptyGoModels")?.addEventListener("click", () => setVideoTab("models"));
    $("btnVidRefresh")?.addEventListener("click", () => loadVideoStatus());
    const openVideosDir = () => apiFetch("/api/open-folder", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ target: "videos" }) }, true).catch(() => {});
    $("btnVidOpenFolder")?.addEventListener("click", openVideosDir);
    $("btnVidOpenClipDir")?.addEventListener("click", openVideosDir);
    $("btnVidOpenModelsDir")?.addEventListener("click", () => apiFetch("/api/open-folder", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ target: "video-models" }) }, true).catch(() => {}));

    $("btnInstallVideoEngine")?.addEventListener("click", () => installVideoEngine(false));
    $("btnVidInstallOrUpdate")?.addEventListener("click", () => installVideoEngine(true));
    $("btnCancelVideoEngine")?.addEventListener("click", cancelVideoEngineInstall);

    $("vidModeSeg")?.addEventListener("click", (e) => {
      const btn = e.target.closest("[data-vidmode]");
      if (btn && !btn.disabled) {
        setVideoMode(btn.dataset.vidmode);
        updateVideoSpecPreview();
      }
    });

    $("vidPackSelect")?.addEventListener("change", (e) => {
      state.videoSelectedPackId = e.target.value;
      if (state.videoData) renderVideoCreate(state.videoData);
    });

    $("vidStarters")?.addEventListener("click", (e) => {
      const btn = e.target.closest("[data-vprompt]");
      if (btn && $("vidPrompt")) {
        $("vidPrompt").value = btn.dataset.vprompt || "";
        $("vidPrompt").focus();
      }
    });

    $("vidAspectChips")?.addEventListener("click", (e) => {
      const btn = e.target.closest("[data-aspect]");
      if (!btn) return;
      state.videoAspect = btn.dataset.aspect;
      document.querySelectorAll("#vidAspectChips .ctx-chip").forEach((c) => c.classList.toggle("active", c === btn));
      updateVideoSpecPreview();
    });
    $("vidQualityChips")?.addEventListener("click", (e) => {
      const btn = e.target.closest("[data-quality]");
      if (!btn) return;
      state.videoQuality = btn.dataset.quality;
      document.querySelectorAll("#vidQualityChips .ctx-chip").forEach((c) => c.classList.toggle("active", c === btn));
      updateVideoSpecPreview();
    });
    $("vidDurChips")?.addEventListener("click", (e) => {
      const btn = e.target.closest("[data-dur]");
      if (!btn) return;
      state.videoDuration = parseInt(btn.dataset.dur, 10) || 3;
      document.querySelectorAll("#vidDurChips .ctx-chip").forEach((c) => c.classList.toggle("active", c === btn));
      updateVideoSpecPreview();
    });

    $("vidAudioChk")?.addEventListener("change", updateVideoSpecPreview);
    $("vidSteps")?.addEventListener("input", updateVideoSpecPreview);
    $("btnVidRandSeed")?.addEventListener("click", () => {
      if ($("vidSeed")) $("vidSeed").value = String(Math.floor(Math.random() * 2147483640));
    });

    bindVideoDropzone($("vidInitDrop"), $("vidInitInput"), "init");
    bindVideoDropzone($("vidEndDrop"), $("vidEndInput"), "end");
    $("btnVidInitClear")?.addEventListener("click", () => clearVideoFrame("init"));
    $("btnVidEndClear")?.addEventListener("click", () => clearVideoFrame("end"));

    $("btnVidEnhance")?.addEventListener("click", enhanceVideoPrompt);
    $("btnVidGenerate")?.addEventListener("click", startVideoRender);
    $("btnVidCancel")?.addEventListener("click", cancelVideoRender);
    $("btnVidDismissErr")?.addEventListener("click", () => $("vidErrCard")?.classList.add("hidden"));

    $("btnVidReuse")?.addEventListener("click", () => {
      const gal = (state.videoData && state.videoData.gallery) || [];
      const cur = gal.find((g) => g.fileName === state.videoCurrentFile);
      if (cur) reuseVideoSettings(cur);
    });

    $("vidRecentStrip")?.addEventListener("click", (e) => {
      const btn = e.target.closest("[data-vfile]");
      if (!btn) return;
      renderVideoPlayer(btn.dataset.vfile);
      renderVideoRecent(state.videoData);
    });

    $("vidPacksGrid")?.addEventListener("click", async (e) => {
      const dlActBtn = e.target.closest("[data-dl-act]");
      if (dlActBtn) {
        await apiFetch("/api/downloads/action", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ id: dlActBtn.dataset.dlJob, action: dlActBtn.dataset.dlAct })
        }, true).catch(() => {});
        await pollDownloads();
        await loadVideoStatus();
        return;
      }
      const dlBtn = e.target.closest("[data-vid-dl]");
      if (dlBtn) { downloadVideoPack(dlBtn.dataset.vidDl); return; }
      const useBtn = e.target.closest("[data-vid-use]");
      if (useBtn) {
        state.videoSelectedPackId = useBtn.dataset.vidUse;
        setVideoTab("create");
        if (state.videoData) renderVideoCreate(state.videoData);
      }
    });

    $("vidGalleryGrid")?.addEventListener("click", (e) => {
      const playBtn = e.target.closest("[data-gal-play]");
      if (playBtn) {
        renderVideoPlayer(playBtn.dataset.galPlay);
        renderVideoRecent(state.videoData);
        setVideoTab("create");
        return;
      }
      const reuseBtn = e.target.closest("[data-gal-reuse]");
      if (reuseBtn) {
        const gal = (state.videoData && state.videoData.gallery) || [];
        const item = gal.find((g) => g.fileName === reuseBtn.dataset.galReuse);
        if (item) reuseVideoSettings(item);
        return;
      }
      const delBtn = e.target.closest("[data-gal-del]");
      if (delBtn) {
        deleteVideoItem(delBtn.dataset.galDel);
      }
    });
  }

  initVideoStudio();

  /* ==================== APP SELF-UPDATER ==================== */
  async function loadAppUpdateStatus(force) {
    try {
      const url = force ? "/api/app/update?refresh=true" : "/api/app/update";
      const r = await apiFetch(url, { cache: "no-store" }, false);
      const data = await r.json().catch(() => null);
      if (data) {
        state.appUpdateData = data;
        renderAppUpdateModal(data);
      }
    } catch {}
  }

  function renderAppUpdateModal(data) {
    if (!data) return;
    const curVer = data.currentVersion || (state.status && state.status.appVersion) || "2.3.1";
    setText($("updCurVer"), `v${curVer}`);
    setText($("updLatestVer"), data.latestVersion ? `v${data.latestVersion}` : "Unknown");

    const pill = $("updStatusPill");
    const st = data.state || "idle";
    if (pill) {
      if (st === "checking") {
        setText(pill, "Checking…");
        pill.className = "pill partial";
      } else if (st === "downloading" || st === "verifying") {
        setText(pill, `Updating ${Math.round(data.progressPct || 0)}%`);
        pill.className = "pill partial";
      } else if (st === "ready_to_restart") {
        setText(pill, "✓ Ready to Restart");
        pill.className = "pill fit-gpu";
      } else if (st === "installer_launched") {
        setText(pill, "Installer Open");
        pill.className = "pill fit-gpu";
      } else if (st === "error") {
        setText(pill, "Error");
        pill.className = "pill fit-large";
      } else if (data.updateAvailable) {
        setText(pill, "↑ Update Available");
        pill.className = "pill best-pick";
      } else {
        setText(pill, "✓ Up to Date");
        pill.className = "pill fit-gpu";
      }
    }

    const assetTxt = data.assetName
      ? `Package: ${data.assetName}${data.assetSizeMB > 0 ? ` (${data.assetSizeMB} MB)` : ""}`
      : "No matching release asset for this platform.";
    setText($("updAssetInfo"), data.stage ? `${data.stage} · ${assetTxt}` : assetTxt);

    const progWrap = $("updProgWrap");
    const activeProg = st === "downloading" || st === "verifying";
    if (progWrap) {
      progWrap.classList.toggle("hidden", !activeProg);
      if (activeProg) {
        const pct = Math.max(3, Math.min(100, Number(data.progressPct || 0)));
        setText($("updProgStage"), data.stage || "Updating…");
        const mbTxt = data.totalMB > 0 ? ` (${Number(data.downloadedMB || 0).toFixed(1)} / ${Number(data.totalMB).toFixed(1)} MB)` : "";
        const spdTxt = data.speedMBps > 0 ? ` · ${Number(data.speedMBps).toFixed(1)} MB/s` : "";
        setText($("updProgPct"), `${Math.round(pct)}%${mbTxt}${spdTxt}`);
        if ($("updProgFill")) $("updProgFill").style.width = `${pct}%`;
      }
    }

    const errBox = $("updErrBox");
    if (errBox) {
      errBox.classList.toggle("hidden", !data.error);
      if (data.error) setText(errBox, data.error);
    }

    const notesEl = $("updNotesBox");
    if (notesEl) {
      setText(notesEl, (data.releaseNotes || "").trim() || "No release notes provided.");
    }

    const relLink = $("updReleaseLink");
    if (relLink && data.releaseUrl) relLink.href = data.releaseUrl;

    const btnCheck = $("btnUpdCheck");
    const btnCancel = $("btnUpdCancel");
    const btnInstall = $("btnUpdInstall");
    const btnRestart = $("btnUpdRestart");

    if (btnCheck) btnCheck.disabled = st === "checking" || activeProg;
    if (btnCancel) btnCancel.classList.toggle("hidden", st !== "downloading");
    if (btnInstall) {
      const showInst = !!data.updateAvailable && !!data.canSelfUpdate && !activeProg && st !== "ready_to_restart" && st !== "installer_launched";
      btnInstall.classList.toggle("hidden", !showInst);
      btnInstall.disabled = activeProg;
    }
    if (btnRestart) {
      btnRestart.classList.toggle("hidden", st !== "ready_to_restart");
    }
  }

  function openAppUpdateModal(forceCheck) {
    const modal = $("appUpdateModal");
    if (!modal) return;
    modal.classList.remove("hidden");
    if (state.appUpdateData) renderAppUpdateModal(state.appUpdateData);
    loadAppUpdateStatus(!!forceCheck);
  }

  function closeAppUpdateModal() {
    $("appUpdateModal")?.classList.add("hidden");
  }

  async function startAppUpdateInstall() {
    try {
      const r = await apiFetch("/api/app/update/install", { method: "POST" }, true);
      const j = await r.json().catch(() => ({}));
      if (!r.ok || !j.ok) {
        toast(j.error || "Could not start update download.");
        return;
      }
      toast("Downloading ForgeLlama Studio update…");
      loadAppUpdateStatus(false);
    } catch {
      toast("Could not reach Forge backend.");
    }
  }

  async function cancelAppUpdateInstall() {
    await apiFetch("/api/app/update/cancel", { method: "POST" }, true).catch(() => {});
    loadAppUpdateStatus(false);
  }

  async function restartAppForUpdate() {
    const btn = $("btnUpdRestart");
    if (btn) btn.disabled = true;
    $("updReconnectNote")?.classList.remove("hidden");
    try {
      const r = await apiFetch("/api/app/update/restart", { method: "POST" }, true);
      const j = await r.json().catch(() => ({}));
      if (!r.ok || !j.ok) {
        toast(j.error || "Restart failed.");
        if (btn) btn.disabled = false;
        $("updReconnectNote")?.classList.add("hidden");
        return;
      }
      const oldVer = state.appUpdateData?.currentVersion || "";
      let tries = 0;
      const timer = setInterval(async () => {
        tries++;
        if (tries > 60) {
          clearInterval(timer);
          location.reload();
          return;
        }
        try {
          const ping = await fetch(`/api/ping?t=${Date.now()}`, { cache: "no-store" });
          if (ping.ok) {
            const pJson = await ping.json().catch(() => ({}));
            if (tries >= 2 || (pJson.version && pJson.version !== oldVer)) {
              clearInterval(timer);
              location.reload();
            }
          }
        } catch {}
      }, 450);
    } catch {
      toast("Restart request failed.");
      if (btn) btn.disabled = false;
    }
  }

  function initAppUpdater() {
    $("appVerPill")?.addEventListener("click", () => openAppUpdateModal(true));
    $("btnAppUpdateFooter")?.addEventListener("click", () => openAppUpdateModal(true));
    $("btnEngAppUpdate")?.addEventListener("click", () => openAppUpdateModal(true));
    $("btnCloseAppUpdate")?.addEventListener("click", closeAppUpdateModal);
    $("appUpdateModal")?.addEventListener("click", (e) => {
      if (e.target && e.target.id === "appUpdateModal") closeAppUpdateModal();
    });
    $("btnUpdCheck")?.addEventListener("click", () => loadAppUpdateStatus(true));
    $("btnUpdCancel")?.addEventListener("click", cancelAppUpdateInstall);
    $("btnUpdInstall")?.addEventListener("click", startAppUpdateInstall);
    $("btnUpdRestart")?.addEventListener("click", restartAppForUpdate);
  }

  initAppUpdater();
})();
