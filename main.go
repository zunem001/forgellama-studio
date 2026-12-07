package main

import (
	"compress/gzip"
	"context"
	"embed"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"io/fs"
	"net"
	"net/http"
	"os"
	"os/signal"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/zunem001/forgellama-studio/internal/advisor"
	"github.com/zunem001/forgellama-studio/internal/cloudgpu"
	"github.com/zunem001/forgellama-studio/internal/config"
	"github.com/zunem001/forgellama-studio/internal/engine"
	"github.com/zunem001/forgellama-studio/internal/gateway"
	"github.com/zunem001/forgellama-studio/internal/hf"
	"github.com/zunem001/forgellama-studio/internal/models"
	"github.com/zunem001/forgellama-studio/internal/platform"
	"github.com/zunem001/forgellama-studio/internal/qrcode"
	"github.com/zunem001/forgellama-studio/internal/telemetry"
)

const AppVersion = "1.7.0"

//go:embed ui
var embeddedUI embed.FS

type App struct {
	mu           sync.Mutex
	dataDir      string
	logDir       string
	logPath      string
	pidPath      string
	profileDir   string
	uiPort       int
	ownedPID     int
	telemetry    *telemetry.Service
	downloads    *hf.DownloadManager
	engineInst   *engine.Installer
	gateway      *gateway.Manager
	cloud        *cloudgpu.Manager
	wakeMu       sync.Mutex
	tray         platform.TrayController
	httpServer   *http.Server
	shutdownCh   chan struct{}
	shutdownOnce sync.Once
}

func main() {
	selfTest := flag.Bool("self-test", false, "Run read-only diagnostics and exit")
	noBrowser := flag.Bool("no-browser", false, "Start without opening the desktop app window")
	bgWake := flag.Bool("background-wake", false, "Start silently in tray after protocol wake-up")
	showVer := flag.Bool("version", false, "Print version and exit")
	dataDirFlag := flag.String("data-dir", "", "Override configuration and logs directory")
	portFlag := flag.Int("port", 0, "Override UI HTTP port")
	flag.Parse()

	for _, arg := range flag.Args() {
		if strings.HasPrefix(strings.ToLower(arg), "forgellama://") {
			*bgWake = true
		}
	}
	if *bgWake {
		*noBrowser = true
	}

	if *showVer {
		fmt.Printf("ForgeLlama Studio v%s\n", AppVersion)
		return
	}

	dataDir := config.ResolveDataDir(*dataDirFlag)
	logDir := filepath.Join(dataDir, "logs")
	_ = os.MkdirAll(logDir, 0755)
	cfg := config.Load(dataDir)
	if *portFlag > 0 && *portFlag <= 65535 {
		cfg.UIPort = *portFlag
	}

	app := &App{
		dataDir:    dataDir,
		logDir:     logDir,
		logPath:    filepath.Join(logDir, "llama-server.log"),
		pidPath:    filepath.Join(logDir, "server.pid"),
		profileDir: filepath.Join(dataDir, "window-profile"),
		shutdownCh: make(chan struct{}),
		engineInst: engine.NewInstaller(),
	}
	app.engineInst.SetDataDir(dataDir)

	if *selfTest {
		app.runSelfTest(cfg)
		return
	}

	// Single-instance check (skipped when an explicit --port override is requested)
	curDesktop := platform.CurrentDesktopName()
	startupLog(logDir, "launch v%s pid=%d desktop=%q noBrowser=%v bgWake=%v portFlag=%d dataDir=%q", AppVersion, os.Getpid(), curDesktop, *noBrowser, *bgWake, *portFlag, dataDir)
	if *portFlag == 0 {
		if inst := findExistingInstance(cfg.UIPort); inst.Port > 0 {
			if shouldReplaceExistingInstance(inst, AppVersion, curDesktop, !*noBrowser) {
				startupLog(logDir, "replacing existing instance port=%d pid=%d version=%q desktop=%q", inst.Port, inst.PID, inst.Version, inst.Desktop)
				cli := &http.Client{Timeout: 800 * time.Millisecond}
				_, _ = cli.Post(fmt.Sprintf("http://127.0.0.1:%d/api/exit", inst.Port), "application/json", nil)
				deadline := time.Now().Add(2000 * time.Millisecond)
				forceTried := false
				for time.Now().Before(deadline) {
					if platform.GetTCPPortPID(inst.Port) <= 0 {
						break
					}
					if !forceTried && time.Until(deadline) < 1200*time.Millisecond && inst.PID > 0 {
						forceTried = true
						pname := strings.ToLower(platform.GetProcessName(inst.PID))
						if strings.Contains(pname, "forgellama") {
							startupLog(logDir, "stopping unresponsive ForgeLlama instance pid=%d name=%q", inst.PID, pname)
							_ = platform.StopPID(inst.PID)
						}
					}
					time.Sleep(100 * time.Millisecond)
				}
			} else {
				if !*noBrowser {
					urlStr := fmt.Sprintf("http://127.0.0.1:%d/", inst.Port)
					err := platform.OpenAppWindow(urlStr, app.profileDir)
					startupLog(logDir, "foreground handoff to existing port=%d version=%q desktop=%q openErr=%v", inst.Port, inst.Version, inst.Desktop, err)
				}
				fmt.Printf("ForgeLlama Studio already running on http://127.0.0.1:%d/\n", inst.Port)
				return
			}
		}

		if exe, err := os.Executable(); err == nil {
			platform.EnsureWakeProtocol(exe)
		}
	}

	if *portFlag == 0 {
		_ = config.Save(dataDir, cfg)
	}

	app.telemetry = telemetry.NewService(cfg.ServerPort, app.logPath, app.pidPath, cfg.Flags)
	app.telemetry.QueryGPUOnceSync()
	app.telemetry.PollOnce()
	app.telemetry.StartBackground()
	defer app.telemetry.Stop()

	if !fileExists(cfg.LlamaServer) && config.ShouldAutoInstallEngine(dataDir) {
		snap := app.telemetry.GetSnapshot()
		_ = app.engineInst.StartInstall(engine.InstallOptions{DataDir: dataDir}, snap.Specs, func(binPath string) {
			c := config.Load(dataDir)
			c.LlamaServer = binPath
			_ = config.Save(dataDir, c)
			app.telemetry.PollOnce()
		})
	}

	app.downloads = hf.NewDownloadManager(cfg.HFToken)
	defer app.downloads.Stop()

	remoteHTML, _ := embeddedUI.ReadFile("ui/remote.html")
	logoPNG, _ := embeddedUI.ReadFile("ui/assets/forgellama.png")
	logoICO, _ := embeddedUI.ReadFile("ui/assets/forgellama.ico")
	app.cloud = cloudgpu.New(dataDir)
	defer app.cloud.Close()
	app.gateway = gateway.NewManager(dataDir, gateway.Callbacks{
		ModelInfo:         app.gatewayModelInfo,
		EnsureServerReady: app.ensureServerReady,
		OnStateChange: func(preventSleep bool) {
			platform.SetPreventSleep(preventSleep)
			if app.telemetry != nil {
				go app.telemetry.PollOnce()
			}
		},
		RemoteChatHTML: remoteHTML,
		LogoPNG:        logoPNG,
		LogoICO:        logoICO,
	})
	app.gateway.Start()
	defer func() {
		app.gateway.Stop()
		platform.SetPreventSleep(false)
	}()

	ln, port, err := bindFreeUIPort(cfg.UIPort)
	if err != nil {
		msg := fmt.Sprintf("Failed to bind ForgeLlama Studio UI port: %v", err)
		startupLog(logDir, "fatal: %s", msg)
		fmt.Fprintln(os.Stderr, msg)
		platform.ShowErrorDialog("ForgeLlama Studio", msg)
		os.Exit(1)
	}
	app.uiPort = port
	startupLog(logDir, "listening http://127.0.0.1:%d/ desktop=%q", port, curDesktop)
	fmt.Printf("ForgeLlama Studio v%s running at http://127.0.0.1:%d/\n", AppVersion, port)

	mux := http.NewServeMux()
	app.registerRoutes(mux)

	app.httpServer = &http.Server{Handler: localhostCORSMiddleware(gzipMiddleware(mux))}
	go func() {
		if err := app.httpServer.Serve(ln); err != nil && err != http.ErrServerClosed {
			fmt.Fprintf(os.Stderr, "HTTP server error: %v\n", err)
		}
	}()

	// Write extracted icon for Windows tray fallback if needed
	iconFile := filepath.Join(dataDir, "forgellama.ico")
	if b, err := embeddedUI.ReadFile("ui/assets/forgellama.ico"); err == nil {
		_ = os.WriteFile(iconFile, b, 0644)
	}

	app.tray = platform.StartTray(iconFile, platform.TrayCallbacks{
		OnOpenWindow: func() { app.openWindow() },
		OnOpenChat:   func() { app.openChat() },
		OnStart:      func() { _, _ = app.startServer() },
		OnRestart:    func() { _, _ = app.restartServer() },
		OnStop:       func() { _ = app.stopServer() },
		OnExit:       func() { app.triggerShutdown() },
	})
	defer app.tray.Stop()

	// Periodically refresh tray tooltip
	go func() {
		t := time.NewTicker(2 * time.Second)
		defer t.Stop()
		for {
			select {
			case <-app.shutdownCh:
				return
			case <-t.C:
				snap := app.telemetry.GetSnapshot()
				word := "Stopped"
				switch snap.Status {
				case "ready":
					word = "Ready"
				case "generating":
					word = "Generating"
				case "loading":
					word = fmt.Sprintf("Loading (%d%%)", snap.LoadProgress)
				case "error":
					word = "Error"
				}
				tip := "ForgeLlama Studio - " + word
				if snap.TokensPerSec != nil && *snap.TokensPerSec > 0 && (snap.Status == "ready" || snap.Status == "generating") {
					tip += fmt.Sprintf(" (%.1f tok/s)", *snap.TokensPerSec)
				}
				app.tray.UpdateTooltip(tip)
			}
		}
	}()

	if !*noBrowser {
		app.openWindow()
	}

	sigCh := make(chan os.Signal, 1)
	signal.Notify(sigCh, os.Interrupt, syscall.SIGTERM)
	select {
	case <-sigCh:
	case <-app.shutdownCh:
	}

	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	_ = app.httpServer.Shutdown(ctx)
}

func (a *App) triggerShutdown() {
	a.shutdownOnce.Do(func() {
		close(a.shutdownCh)
	})
}

func (a *App) runSelfTest(cfg config.Config) {
	a.telemetry = telemetry.NewService(cfg.ServerPort, a.logPath, a.pidPath, cfg.Flags)
	defer a.telemetry.Stop()
	a.telemetry.QueryGPUOnceSync()
	time.Sleep(120 * time.Millisecond)
	a.telemetry.PollOnce()

	snap := a.telemetry.GetSnapshot()
	inv := models.ScanInventory(cfg.ModelDir, a.runningCmd(snap), snap.ModelPath, nil)
	presets := models.BuildPresets(cfg)
	var localNames []string
	for _, m := range inv.Models {
		localNames = append(localNames, m.ID)
	}
	rep := advisor.Evaluate(snap.Specs, inv.DiskFreeGB, localNames)

	fmt.Printf("ForgeLlama Studio v%s self-test (%s/%s)\n", AppVersion, snap.OS, snap.Arch)
	fmt.Printf("  data dir     : %s\n", a.dataDir)
	fmt.Printf("  llama-server : %s  exists=%v\n", cfg.LlamaServer, fileExists(cfg.LlamaServer))
	fmt.Printf("  engine target: %s\n", engine.RecommendedVariant(snap.Specs))
	fmt.Printf("  model dir    : %s  exists=%v  free=%.2f/%.2f GB\n", cfg.ModelDir, dirExists(cfg.ModelDir), inv.DiskFreeGB, inv.DiskTotalGB)
	fmt.Printf("  local models : %d  presets=%d\n", len(inv.Models), len(presets))
	fmt.Printf("  server port  : %d  inUse=%v  status=%s\n", snap.Port, snap.PortInUse, snap.Status)
	fmt.Printf("  cpu          : %s (%d threads)  util=%.1f%%\n", snap.CPUName, snap.CPUCores, snap.CPUUtil)
	fmt.Printf("  ram          : %.2f/%.2f GB\n", snap.RAMUsedGB, snap.RAMTotalGB)
	fmt.Printf("  gpu          : %s [%s]  VRAM=%d/%d MiB  unified=%v\n", snap.GPUName, snap.GPUBackend, derefInt(snap.VRAMUsedMiB), derefInt(snap.VRAMTotalMiB), snap.UnifiedMemory)
	fmt.Printf("  advisor tier : %s\n", rep.Hardware.TierName)
	topRecs := 0
	for _, r := range rep.Recommendations {
		if r.Status == "effortless" || r.Status == "hybrid_smooth" {
			topRecs++
		}
	}
	fmt.Printf("  advisor recs : %d smooth models for this hardware\n", topRecs)
	fmt.Println("Self-test did not start or stop llama-server.")
}

func (a *App) registerRoutes(mux *http.ServeMux) {
	uiSub, _ := fs.Sub(embeddedUI, "ui")
	a.registerCloudGPU(mux)

	mux.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		p := r.URL.Path
		if p == "/" || p == "/index.html" {
			serveEmbedded(w, uiSub, "index.html", "text/html; charset=utf-8")
			return
		}
		if p == "/styles.css" {
			serveEmbedded(w, uiSub, "styles.css", "text/css; charset=utf-8")
			return
		}
		if p == "/app.js" {
			serveEmbedded(w, uiSub, "app.js", "application/javascript; charset=utf-8")
			return
		}
		if strings.HasPrefix(p, "/assets/") {
			name := filepath.Base(p)
			ct := "application/octet-stream"
			switch strings.ToLower(filepath.Ext(name)) {
			case ".ico":
				ct = "image/x-icon"
			case ".png":
				ct = "image/png"
			case ".svg":
				ct = "image/svg+xml"
			}
			serveEmbedded(w, uiSub, "assets/"+name, ct)
			return
		}
		http.NotFound(w, r)
	})

	mux.HandleFunc("/api/ping", func(w http.ResponseWriter, r *http.Request) {
		writeJSON(w, 200, map[string]any{
			"ok":      true,
			"app":     "forgellama-studio",
			"name":    "ForgeLlama Studio",
			"version": AppVersion,
			"pid":     os.Getpid(),
			"uiPort":  a.uiPort,
			"desktop": platform.CurrentDesktopName(),
			"dataDir": a.dataDir,
		})
	})

	mux.HandleFunc("/api/open-window", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		go a.openWindow()
		writeJSON(w, 200, map[string]any{"ok": true})
	})

	mux.HandleFunc("/api/exit", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		writeJSON(w, 200, map[string]any{"ok": true})
		go func() {
			time.Sleep(100 * time.Millisecond)
			a.triggerShutdown()
		}()
	})

	mux.HandleFunc("/api/status", func(w http.ResponseWriter, r *http.Request) {
		writeJSON(w, 200, a.buildStatusPayload(a.telemetry.GetSnapshot()))
	})

	mux.HandleFunc("/api/events", func(w http.ResponseWriter, r *http.Request) {
		flusher, ok := w.(http.Flusher)
		if !ok {
			http.Error(w, "streaming unsupported", 500)
			return
		}
		w.Header().Set("Content-Type", "text/event-stream")
		w.Header().Set("Cache-Control", "no-cache")
		w.Header().Set("Connection", "keep-alive")
		w.Header().Set("X-Accel-Buffering", "no")

		sendSnap := func(snap telemetry.Snapshot) bool {
			data, err := json.Marshal(a.buildStatusPayload(snap))
			if err != nil {
				return true
			}
			if _, err := w.Write([]byte("data: ")); err != nil {
				return false
			}
			if _, err := w.Write(data); err != nil {
				return false
			}
			if _, err := w.Write([]byte("\n\n")); err != nil {
				return false
			}
			flusher.Flush()
			return true
		}

		if !sendSnap(a.telemetry.GetSnapshot()) {
			return
		}

		ch, unsub := a.telemetry.Subscribe()
		defer unsub()

		keepAlive := time.NewTicker(15 * time.Second)
		defer keepAlive.Stop()

		for {
			select {
			case <-r.Context().Done():
				return
			case <-a.shutdownCh:
				return
			case snap, open := <-ch:
				if !open || !sendSnap(snap) {
					return
				}
			case <-keepAlive.C:
				if _, err := w.Write([]byte(": keepalive\n\n")); err != nil {
					return
				}
				flusher.Flush()
			}
		}
	})

	mux.HandleFunc("/api/log", func(w http.ResponseWriter, r *http.Request) {
		n := 300
		if qn := r.URL.Query().Get("n"); qn != "" {
			if parsed, err := strconv.Atoi(qn); err == nil && parsed >= 20 && parsed <= 1500 {
				n = parsed
			}
		}
		txt := telemetry.ReadLogTail(a.logPath, 65536, n)
		if strings.TrimSpace(txt) == "" {
			snap := a.telemetry.GetSnapshot()
			if snap.PID != nil && *snap.PID > 0 {
				txt = fmt.Sprintf("[forgellama] Server is running (PID %d) without an attached log stream.\n[forgellama] Click Restart to attach live kernel logging and Prometheus /metrics telemetry.", *snap.PID)
			}
		}
		writeJSON(w, 200, map[string]any{"text": txt})
	})

	mux.HandleFunc("/api/start", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		res, code := a.startServer()
		writeJSON(w, code, res)
	})

	mux.HandleFunc("/api/stop", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		writeJSON(w, 200, a.stopServer())
	})

	mux.HandleFunc("/api/restart", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		res, code := a.restartServer()
		writeJSON(w, code, res)
	})

	mux.HandleFunc("/api/clear-error", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		a.telemetry.ClearError()
		a.telemetry.PollOnce()
		writeJSON(w, 200, map[string]any{"ok": true})
	})

	mux.HandleFunc("/api/client-metrics", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		var b struct {
			DecodeTps  float64 `json:"decodeTps"`
			PrefillTps float64 `json:"prefillTps"`
			Tokens     float64 `json:"tokens"`
		}
		_ = json.NewDecoder(r.Body).Decode(&b)
		a.telemetry.RecordClientSpeed(b.DecodeTps, b.PrefillTps, b.Tokens)
		writeJSON(w, 200, map[string]any{"ok": true})
	})

	mux.HandleFunc("/api/config", func(w http.ResponseWriter, r *http.Request) {
		if r.Method == "GET" {
			cfg := config.Load(a.dataDir)
			writeJSON(w, 200, map[string]any{
				"llamaServer":       cfg.LlamaServer,
				"llamaServerExists": fileExists(cfg.LlamaServer),
				"modelDir":          cfg.ModelDir,
				"modelDirExists":    dirExists(cfg.ModelDir),
				"flags":             cfg.Flags,
				"serverPort":        cfg.ServerPort,
				"uiPort":            a.uiPort,
				"activePreset":      cfg.ActivePreset,
				"hasHfToken":        cfg.HFToken != "",
				"presets":           models.BuildPresets(cfg),
			})
			return
		}
		if r.Method == "POST" {
			var body struct {
				LlamaServer  string  `json:"llamaServer"`
				ModelDir     string  `json:"modelDir"`
				Flags        *string `json:"flags"`
				ActivePreset string  `json:"activePreset"`
				ResetPreset  string  `json:"resetPreset"`
				ServerPort   int     `json:"serverPort"`
			}
			if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
				writeJSON(w, 400, map[string]any{"ok": false, "error": err.Error()})
				return
			}
			cfg := config.Load(a.dataDir)
			if body.LlamaServer != "" {
				cfg.LlamaServer = body.LlamaServer
			}
			if body.ModelDir != "" {
				cfg.ModelDir = body.ModelDir
				_ = os.MkdirAll(cfg.ModelDir, 0755)
			}
			if body.ActivePreset != "" {
				cfg.ActivePreset = body.ActivePreset
			}

			if body.ResetPreset != "" {
				if cfg.PresetOverrides != nil {
					delete(cfg.PresetOverrides, body.ResetPreset)
				}
				baseCfg := cfg
				baseCfg.PresetOverrides = nil
				for _, p := range models.BuildPresets(baseCfg) {
					if p.ID == body.ResetPreset {
						if cfg.ActivePreset == body.ResetPreset || body.ActivePreset == body.ResetPreset {
							cfg.Flags = p.DefaultFlags
							if cfg.Flags == "" {
								cfg.Flags = p.Flags
							}
						}
						break
					}
				}
			} else if body.Flags != nil {
				cfg.Flags = *body.Flags
			}

			if body.ServerPort > 0 && body.ServerPort <= 65535 && body.ServerPort != 18434 {
				cfg.ServerPort = body.ServerPort
				cfg.Flags = config.SetPortInFlags(cfg.Flags, body.ServerPort)
			} else {
				cfg.ServerPort = config.ParsePortFromFlags(cfg.Flags, cfg.ServerPort)
			}

			// Persist per-preset tuning overrides so switching models never wipes user customizations
			if body.ResetPreset == "" && body.Flags != nil && cfg.ActivePreset != "" {
				if cfg.PresetOverrides == nil {
					cfg.PresetOverrides = map[string]string{}
				}
				baseCfg := cfg
				baseCfg.PresetOverrides = nil
				var factoryFlags string
				for _, p := range models.BuildPresets(baseCfg) {
					if p.ID == cfg.ActivePreset {
						factoryFlags = p.DefaultFlags
						if factoryFlags == "" {
							factoryFlags = p.Flags
						}
						break
					}
				}
				if factoryFlags != "" && config.NormalizeFlags(cfg.Flags) == config.NormalizeFlags(factoryFlags) {
					delete(cfg.PresetOverrides, cfg.ActivePreset)
				} else if strings.TrimSpace(cfg.Flags) != "" {
					cfg.PresetOverrides[cfg.ActivePreset] = cfg.Flags
				}
			}

			if err := config.Save(a.dataDir, cfg); err != nil {
				writeJSON(w, 500, map[string]any{"ok": false, "error": err.Error()})
				return
			}
			a.telemetry.UpdateConfig(cfg.ServerPort, cfg.Flags)
			a.telemetry.PollOnce()
			writeJSON(w, 200, map[string]any{
				"ok":                true,
				"serverPort":        cfg.ServerPort,
				"flags":             cfg.Flags,
				"activePreset":      cfg.ActivePreset,
				"llamaServerExists": fileExists(cfg.LlamaServer),
				"modelDirExists":    dirExists(cfg.ModelDir),
				"presets":           models.BuildPresets(cfg),
				"savedAt":           time.Now().Format("15:04:05"),
			})
			return
		}
		http.Error(w, "method not allowed", 405)
	})

	mux.HandleFunc("/api/advisor", func(w http.ResponseWriter, r *http.Request) {
		cfg := config.Load(a.dataDir)
		snap := a.telemetry.GetSnapshot()
		inv := models.ScanInventory(cfg.ModelDir, a.runningCmd(snap), snap.ModelPath, a.downloads.IsPartFileActive)
		var installedNames []string
		for _, m := range inv.Models {
			installedNames = append(installedNames, m.ID)
		}
		rep := advisor.Evaluate(snap.Specs, inv.DiskFreeGB, installedNames)
		writeJSON(w, 200, rep)
	})

	mux.HandleFunc("/api/engine/status", func(w http.ResponseWriter, r *http.Request) {
		cfg := config.Load(a.dataDir)
		snap := a.telemetry.GetSnapshot()
		st := a.engineInst.GetDetailedStatus(cfg, snap.Specs)
		st.AutoInstallWanted = config.ShouldAutoInstallEngine(a.dataDir)
		writeJSON(w, 200, st)
	})

	mux.HandleFunc("/api/engine/install", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		var body struct {
			Variant    string `json:"variant"`
			TargetDir  string `json:"targetDir"`
			CudartOnly bool   `json:"cudartOnly"`
		}
		_ = json.NewDecoder(r.Body).Decode(&body)
		cfg := config.Load(a.dataDir)
		snap := a.telemetry.GetSnapshot()
		targetDir := strings.TrimSpace(body.TargetDir)
		if body.CudartOnly && targetDir == "" && cfg.LlamaServer != "" {
			targetDir = filepath.Dir(cfg.LlamaServer)
		}
		err := a.engineInst.StartInstall(engine.InstallOptions{
			DataDir:    a.dataDir,
			Variant:    body.Variant,
			TargetDir:  targetDir,
			CudartOnly: body.CudartOnly,
		}, snap.Specs, func(binPath string) {
			c := config.Load(a.dataDir)
			c.LlamaServer = binPath
			_ = config.Save(a.dataDir, c)
			a.telemetry.PollOnce()
		})
		if err != nil {
			writeJSON(w, 409, map[string]any{"ok": false, "error": err.Error()})
			return
		}
		writeJSON(w, 200, map[string]any{"ok": true})
	})

	mux.HandleFunc("/api/engine/cancel", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		ok := a.engineInst.CancelInstall()
		writeJSON(w, 200, map[string]any{"ok": ok})
	})

	mux.HandleFunc("/api/models", func(w http.ResponseWriter, r *http.Request) {
		cfg := config.Load(a.dataDir)
		snap := a.telemetry.GetSnapshot()
		inv := models.ScanInventory(cfg.ModelDir, a.runningCmd(snap), snap.ModelPath, a.downloads.IsPartFileActive)
		writeJSON(w, 200, inv)
	})

	mux.HandleFunc("/api/models/delete", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		var body struct {
			ID        string `json:"id"`
			ForceStop bool   `json:"forceStop"`
		}
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
			writeJSON(w, 400, map[string]any{"ok": false, "error": err.Error()})
			return
		}
		cfg := config.Load(a.dataDir)
		snap := a.telemetry.GetSnapshot()
		inv := models.ScanInventory(cfg.ModelDir, a.runningCmd(snap), snap.ModelPath, a.downloads.IsPartFileActive)

		deleted, freedGB, inUseErr, code, err := models.DeleteModel(cfg.ModelDir, body.ID, inv, body.ForceStop, func() {
			a.stopServer()
			time.Sleep(350 * time.Millisecond)
		})
		if err != nil {
			writeJSON(w, code, map[string]any{"ok": false, "inUse": inUseErr, "error": err.Error()})
			return
		}

		// Auto-switch config if active flags pointed to deleted model
		referenced := false
		for _, fn := range deleted {
			if strings.Contains(strings.ToLower(cfg.Flags), strings.ToLower(fn)) {
				referenced = true
				break
			}
		}
		if referenced {
			for _, p := range models.BuildPresets(cfg) {
				if p.Available {
					cfg.ActivePreset = p.ID
					cfg.Flags = p.Flags
					_ = config.Save(a.dataDir, cfg)
					a.telemetry.UpdateConfig(cfg.ServerPort, cfg.Flags)
					break
				}
			}
		}
		disk := platform.GetDiskSpace(cfg.ModelDir)
		writeJSON(w, 200, map[string]any{
			"ok":           true,
			"deletedFiles": deleted,
			"freedGB":      freedGB,
			"diskFreeGB":   disk.DiskFreeGB,
		})
	})

	mux.HandleFunc("/api/hf/token", func(w http.ResponseWriter, r *http.Request) {
		if r.Method == "GET" {
			cfg := config.Load(a.dataDir)
			masked := ""
			if cfg.HFToken != "" {
				if len(cfg.HFToken) > 8 {
					masked = cfg.HFToken[:5] + "…" + cfg.HFToken[len(cfg.HFToken)-4:]
				} else {
					masked = "••••"
				}
			}
			writeJSON(w, 200, map[string]any{"ok": true, "hasToken": cfg.HFToken != "", "masked": masked})
			return
		}
		if r.Method == "POST" {
			var body struct {
				Token string `json:"token"`
			}
			_ = json.NewDecoder(r.Body).Decode(&body)
			cfg := config.Load(a.dataDir)
			cfg.HFToken = strings.TrimSpace(body.Token)
			_ = config.Save(a.dataDir, cfg)
			a.downloads.SetToken(cfg.HFToken)
			writeJSON(w, 200, map[string]any{"ok": true, "hasToken": cfg.HFToken != ""})
			return
		}
		http.Error(w, "method not allowed", 405)
	})

	mux.HandleFunc("/api/hf/search", func(w http.ResponseWriter, r *http.Request) {
		cfg := config.Load(a.dataDir)
		res := hf.Search(r.URL.Query().Get("q"), r.URL.Query().Get("sort"), cfg.HFToken)
		writeJSON(w, 200, res)
	})

	mux.HandleFunc("/api/hf/repo", func(w http.ResponseWriter, r *http.Request) {
		cfg := config.Load(a.dataDir)
		snap := a.telemetry.GetSnapshot()
		res := hf.InspectRepo(r.URL.Query().Get("repo"), cfg.ModelDir, cfg.HFToken, snap.Specs)
		writeJSON(w, 200, res)
	})

	mux.HandleFunc("/api/downloads", func(w http.ResponseWriter, r *http.Request) {
		sum := a.downloads.Summary()
		writeJSON(w, 200, map[string]any{
			"ok":          true,
			"activeCount": sum.ActiveCount,
			"speedMBps":   sum.SpeedMBps,
			"jobs":        a.downloads.List(),
		})
	})

	mux.HandleFunc("/api/downloads/start", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		var body struct {
			RepoID string        `json:"repoId"`
			Title  string        `json:"title"`
			Quant  string        `json:"quant"`
			Files  []hf.RepoFile `json:"files"`
			Mmproj *hf.RepoFile  `json:"mmproj"`
		}
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
			writeJSON(w, 400, map[string]any{"ok": false, "error": err.Error()})
			return
		}
		if len(body.Files) == 0 {
			writeJSON(w, 400, map[string]any{"ok": false, "error": "no files selected"})
			return
		}
		cfg := config.Load(a.dataDir)
		_ = os.MkdirAll(cfg.ModelDir, 0755)

		var dlFiles []*hf.DownloadFile
		var reqBytes int64
		addFile := func(f hf.RepoFile) error {
			save := f.SaveAs
			if save == "" {
				save = f.FileName
			}
			save = filepath.Base(save)
			if !strings.HasSuffix(strings.ToLower(save), ".gguf") {
				return fmt.Errorf("invalid GGUF filename: %s", save)
			}
			dlFiles = append(dlFiles, &hf.DownloadFile{
				URL:       hf.BuildDownloadURL(body.RepoID, f.Path),
				DestPath:  filepath.Join(cfg.ModelDir, save),
				FileName:  save,
				SizeBytes: f.Size,
			})
			if f.Size > 0 {
				reqBytes += f.Size
			}
			return nil
		}

		for _, f := range body.Files {
			if err := addFile(f); err != nil {
				writeJSON(w, 400, map[string]any{"ok": false, "error": err.Error()})
				return
			}
		}
		if body.Mmproj != nil && body.Mmproj.Path != "" {
			if err := addFile(*body.Mmproj); err != nil {
				writeJSON(w, 400, map[string]any{"ok": false, "error": err.Error()})
				return
			}
		}

		disk := platform.GetDiskSpace(cfg.ModelDir)
		if disk.FreeBytes > 0 && uint64(reqBytes)+536870912 > disk.FreeBytes {
			writeJSON(w, 400, map[string]any{
				"ok":    false,
				"error": fmt.Sprintf("Insufficient disk space on %s: need %.2f GB, only %.2f GB free.", disk.Drive, float64(reqBytes)/1073741824.0, disk.DiskFreeGB),
			})
			return
		}

		title := body.Title
		if title == "" {
			parts := strings.Split(body.RepoID, "/")
			title = parts[len(parts)-1]
		}
		a.downloads.SetToken(cfg.HFToken)
		id := a.downloads.Enqueue(body.RepoID, title, body.Quant, dlFiles)
		writeJSON(w, 200, map[string]any{"ok": true, "id": id})
	})

	mux.HandleFunc("/api/downloads/action", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		var body struct {
			ID     string `json:"id"`
			Action string `json:"action"`
		}
		_ = json.NewDecoder(r.Body).Decode(&body)
		ok := a.downloads.Action(body.ID, body.Action)
		writeJSON(w, 200, map[string]any{"ok": ok})
	})

	mux.HandleFunc("/api/create-shortcut", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		exe, _ := os.Executable()
		ico := filepath.Join(a.dataDir, "forgellama.ico")
		lnk, err := platform.CreateDesktopShortcut(exe, ico)
		if err != nil {
			writeJSON(w, 400, map[string]any{"ok": false, "error": err.Error()})
			return
		}
		writeJSON(w, 200, map[string]any{"ok": true, "path": lnk})
	})

	mux.HandleFunc("/api/open-chat", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		a.openChat()
		writeJSON(w, 200, map[string]any{"ok": true})
	})

	mux.HandleFunc("/api/gateway/status", func(w http.ResponseWriter, r *http.Request) {
		if a.gateway == nil {
			writeJSON(w, 503, map[string]any{"ok": false, "error": "gateway unavailable"})
			return
		}
		writeJSON(w, 200, a.gateway.GetDetailedStatus())
	})

	mux.HandleFunc("/api/gateway/config", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		if a.gateway == nil {
			writeJSON(w, 503, map[string]any{"ok": false, "error": "gateway unavailable"})
			return
		}
		var patch gateway.ConfigPatch
		if err := json.NewDecoder(r.Body).Decode(&patch); err != nil {
			writeJSON(w, 400, map[string]any{"ok": false, "error": err.Error()})
			return
		}
		st, err := a.gateway.UpdateConfig(patch)
		if err != nil {
			writeJSON(w, 500, map[string]any{"ok": false, "error": err.Error(), "status": st})
			return
		}
		writeJSON(w, 200, map[string]any{"ok": true, "status": st})
	})

	mux.HandleFunc("/api/gateway/keys", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		if a.gateway == nil {
			writeJSON(w, 503, map[string]any{"ok": false, "error": "gateway unavailable"})
			return
		}
		var body struct {
			Action string `json:"action"`
			Name   string `json:"name"`
			ID     string `json:"id"`
		}
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
			writeJSON(w, 400, map[string]any{"ok": false, "error": err.Error()})
			return
		}
		switch body.Action {
		case "create":
			k, err := a.gateway.CreateKey(body.Name)
			if err != nil {
				writeJSON(w, 500, map[string]any{"ok": false, "error": err.Error()})
				return
			}
			writeJSON(w, 200, map[string]any{"ok": true, "key": k, "status": a.gateway.GetDetailedStatus()})
		case "revoke":
			ok, err := a.gateway.RevokeKey(body.ID)
			if err != nil {
				writeJSON(w, 500, map[string]any{"ok": false, "error": err.Error()})
				return
			}
			writeJSON(w, 200, map[string]any{"ok": ok, "status": a.gateway.GetDetailedStatus()})
		default:
			writeJSON(w, 400, map[string]any{"ok": false, "error": "unknown key action"})
		}
	})

	mux.HandleFunc("/api/gateway/tunnel", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		if a.gateway == nil {
			writeJSON(w, 503, map[string]any{"ok": false, "error": "gateway unavailable"})
			return
		}
		var body struct {
			Action string `json:"action"`
		}
		_ = json.NewDecoder(r.Body).Decode(&body)
		switch body.Action {
		case "start":
			if err := a.gateway.StartTunnel(); err != nil {
				writeJSON(w, 400, map[string]any{"ok": false, "error": err.Error(), "status": a.gateway.GetDetailedStatus()})
				return
			}
			writeJSON(w, 200, map[string]any{"ok": true, "status": a.gateway.GetDetailedStatus()})
		case "stop":
			a.gateway.StopTunnel()
			writeJSON(w, 200, map[string]any{"ok": true, "status": a.gateway.GetDetailedStatus()})
		default:
			writeJSON(w, 400, map[string]any{"ok": false, "error": "unknown tunnel action"})
		}
	})

	mux.HandleFunc("/api/gateway/qr", func(w http.ResponseWriter, r *http.Request) {
		text := strings.TrimSpace(r.URL.Query().Get("text"))
		if text == "" {
			http.Error(w, "missing text parameter", 400)
			return
		}
		svg, err := qrcode.RenderSVG(text, 4)
		if err != nil {
			http.Error(w, err.Error(), 400)
			return
		}
		w.Header().Set("Content-Type", "image/svg+xml; charset=utf-8")
		w.Header().Set("Cache-Control", "no-store")
		w.WriteHeader(200)
		_, _ = w.Write([]byte(svg))
	})

	mux.HandleFunc("/api/open-folder", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != "POST" {
			http.Error(w, "method not allowed", 405)
			return
		}
		var body struct {
			Target string `json:"target"`
		}
		_ = json.NewDecoder(r.Body).Decode(&body)
		cfg := config.Load(a.dataDir)
		dest := cfg.ModelDir
		if body.Target == "logs" {
			dest = a.logDir
		} else if body.Target == "app" {
			dest = a.dataDir
		}
		_ = os.MkdirAll(dest, 0755)
		if err := platform.OpenFolder(dest); err != nil {
			writeJSON(w, 500, map[string]any{"ok": false, "error": err.Error()})
			return
		}
		writeJSON(w, 200, map[string]any{"ok": true, "path": dest})
	})
}

func (a *App) startServer() (map[string]any, int) {
	a.mu.Lock()
	defer a.mu.Unlock()
	cfg := config.Load(a.dataDir)
	if existing := platform.GetTCPPortPID(cfg.ServerPort); existing > 0 {
		return map[string]any{"ok": false, "warning": fmt.Sprintf("Port %d is already in use (PID %d). A second copy was not started.", cfg.ServerPort, existing)}, 200
	}
	if !fileExists(cfg.LlamaServer) {
		return map[string]any{"ok": false, "error": fmt.Sprintf("llama-server not found at %s. Use Install Engine or choose its path in Presets & Tuning.", cfg.LlamaServer)}, 400
	}
	if !dirExists(cfg.ModelDir) {
		_ = os.MkdirAll(cfg.ModelDir, 0755)
	}
	_ = os.MkdirAll(a.logDir, 0755)
	if fileExists(a.logPath) {
		rot := filepath.Join(a.logDir, fmt.Sprintf("llama-server.%s.log", time.Now().Format("20060102-150405")))
		_ = os.Rename(a.logPath, rot)
		pruneOldLogs(a.logDir)
	}

	header := fmt.Sprintf("[forgellama] starting llama-server on port %d at %s\n[forgellama] flags: %s\n",
		cfg.ServerPort, time.Now().Format("2006-01-02 15:04:05"), cfg.Flags)
	_ = os.WriteFile(a.logPath, []byte(header), 0644)

	pid, err := platform.StartLoggedProcess(cfg.LlamaServer, cfg.Flags, cfg.ModelDir, a.logPath)
	if err != nil {
		appendLog(a.logPath, fmt.Sprintf("[forgellama] ERROR failed to start llama-server: %v\n", err))
		return map[string]any{"ok": false, "error": "Failed to start llama-server: " + err.Error()}, 500
	}
	a.ownedPID = pid
	_ = os.WriteFile(a.pidPath, []byte(strconv.Itoa(pid)), 0644)
	appendLog(a.logPath, fmt.Sprintf("[forgellama] spawned PID %d (metrics enabled via LLAMA_ARG_ENDPOINT_METRICS=1)\n", pid))
	a.telemetry.UpdateConfig(cfg.ServerPort, cfg.Flags)
	a.telemetry.NotifyLaunched(pid)
	a.telemetry.PollOnce()
	return map[string]any{"ok": true, "pid": pid}, 200
}

func (a *App) stopServer() map[string]any {
	a.mu.Lock()
	defer a.mu.Unlock()
	cfg := config.Load(a.dataDir)
	a.telemetry.NotifyStopping()

	targetSet := map[int]bool{}
	if p := platform.GetTCPPortPID(cfg.ServerPort); p > 0 {
		targetSet[p] = true
	}
	if a.ownedPID > 0 {
		targetSet[a.ownedPID] = true
	}
	if raw, err := os.ReadFile(a.pidPath); err == nil {
		if fp, err := strconv.Atoi(strings.TrimSpace(string(raw))); err == nil && fp > 0 {
			targetSet[fp] = true
		}
	}

	// Never touch Hermes-managed server on port 18434
	pid18434 := platform.GetTCPPortPID(18434)
	var killed []int
	for pid := range targetSet {
		if pid <= 0 || (pid18434 > 0 && pid == pid18434) {
			continue
		}
		pname := strings.ToLower(platform.GetProcessName(pid))
		if pname != "" && !strings.Contains(pname, "llama") {
			continue
		}
		if err := platform.StopPID(pid); err == nil {
			killed = append(killed, pid)
		}
	}

	deadline := time.Now().Add(3500 * time.Millisecond)
	for time.Now().Before(deadline) {
		if platform.GetTCPPortPID(cfg.ServerPort) <= 0 {
			break
		}
		time.Sleep(120 * time.Millisecond)
	}
	a.ownedPID = 0
	_ = os.Remove(a.pidPath)
	appendLog(a.logPath, fmt.Sprintf("[forgellama] stop completed at %s killed=%v\n", time.Now().Format("2006-01-02 15:04:05"), killed))
	a.telemetry.PollOnce()
	return map[string]any{"ok": true, "killed": killed}
}

func (a *App) restartServer() (map[string]any, int) {
	a.stopServer()
	time.Sleep(250 * time.Millisecond)
	return a.startServer()
}

func (a *App) gatewayModelInfo() gateway.ModelRuntimeInfo {
	if selected, port, model := a.cloud.Backend(); selected {
		return gateway.ModelRuntimeInfo{LlamaPort: port, ModelID: model, Ready: port > 0, Cloud: true}
	}
	cfg := config.Load(a.dataDir)
	snap := a.telemetry.GetSnapshot()
	modelID := snap.Model
	if modelID == "" {
		fields := strings.Fields(cfg.Flags)
		for i := 0; i < len(fields)-1; i++ {
			if fields[i] == "--alias" || fields[i] == "-a" {
				modelID = strings.Trim(fields[i+1], `"`)
				break
			}
		}
	}
	if modelID == "" {
		modelID = "local-model"
	}
	ready := snap.Status == "ready" || snap.Status == "generating"
	return gateway.ModelRuntimeInfo{
		LlamaPort: cfg.ServerPort,
		ModelID:   modelID,
		Ready:     ready,
	}
}

func (a *App) ensureServerReady(ctx context.Context) error {
	a.wakeMu.Lock()
	defer a.wakeMu.Unlock()
	if selected, _, _ := a.cloud.Backend(); selected {
		return fmt.Errorf("Cloud GPU is not ready")
	}

	snap := a.telemetry.GetSnapshot()
	if snap.Status == "ready" || snap.Status == "generating" {
		return nil
	}
	if snap.Status == "stopped" || snap.Status == "error" {
		res, code := a.startServer()
		if code >= 400 {
			if msg, ok := res["error"].(string); ok && msg != "" {
				return fmt.Errorf("%s", msg)
			}
			return fmt.Errorf("failed to start llama-server (HTTP %d)", code)
		}
	}

	deadline := time.NewTimer(90 * time.Second)
	defer deadline.Stop()
	tick := time.NewTicker(400 * time.Millisecond)
	defer tick.Stop()

	for {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-deadline.C:
			return fmt.Errorf("timed out waiting for llama-server to finish loading")
		case <-tick.C:
			a.telemetry.PollOnce()
			s := a.telemetry.GetSnapshot()
			if s.Status == "ready" || s.Status == "generating" {
				return nil
			}
			if s.Status == "error" {
				if s.LastError != "" {
					return fmt.Errorf("%s", s.LastError)
				}
				return fmt.Errorf("llama-server failed to start")
			}
		}
	}
}

func (a *App) openWindow() {
	urlStr := fmt.Sprintf("http://127.0.0.1:%d/", a.uiPort)
	err := platform.OpenAppWindow(urlStr, a.profileDir)
	startupLog(a.logDir, "openWindow url=%s profile=%q err=%v", urlStr, a.profileDir, err)
}

func (a *App) openChat() {
	if selected, port, _ := a.cloud.Backend(); selected {
		if port > 0 {
			_ = platform.OpenURL(fmt.Sprintf("http://127.0.0.1:%d/", port))
		}
		return
	}
	cfg := config.Load(a.dataDir)
	_ = platform.OpenURL(fmt.Sprintf("http://127.0.0.1:%d/", cfg.ServerPort))
}

func resolveActiveModelMaxContext(cfg config.Config, snap telemetry.Snapshot) int {
	if snap.ModelPath != "" {
		if m := models.InspectGGUFHeader(snap.ModelPath); m.MaxContext > 0 {
			return m.MaxContext
		}
	}
	// Fallback: inspect -m argument from configured flags
	fields := strings.Fields(cfg.Flags)
	for i := 0; i < len(fields)-1; i++ {
		if fields[i] == "-m" || fields[i] == "--model" {
			f := strings.Trim(fields[i+1], `"`)
			p := f
			if !filepath.IsAbs(p) && cfg.ModelDir != "" {
				p = filepath.Join(cfg.ModelDir, f)
			}
			if m := models.InspectGGUFHeader(p); m.MaxContext > 0 {
				return m.MaxContext
			}
			break
		}
	}
	return 0
}

func (a *App) runningCmd(snap telemetry.Snapshot) string {
	if snap.PID != nil && *snap.PID > 0 && snap.Status != "stopped" && snap.Status != "error" {
		return platform.GetProcessCommandLine(*snap.PID)
	}
	return ""
}

type existingInstance struct {
	Port    int
	PID     int
	Version string
	Desktop string
}

func shouldReplaceExistingInstance(inst existingInstance, curVersion, curDesktop string, interactive bool) bool {
	if inst.Port <= 0 {
		return false
	}
	if inst.Version != curVersion {
		return true
	}
	if interactive && curDesktop != "" && !strings.EqualFold(inst.Desktop, curDesktop) {
		return true
	}
	return false
}

func findExistingInstance(preferred int) existingInstance {
	ports := uniquePorts(preferred, 18765, 18766, 18767, 27121, 27122)
	cli := &http.Client{Timeout: 450 * time.Millisecond}
	for _, p := range ports {
		if p == 9931 || p == 18434 {
			continue
		}
		resp, err := cli.Get(fmt.Sprintf("http://127.0.0.1:%d/api/ping", p))
		if err != nil {
			continue
		}
		var j struct {
			OK      bool   `json:"ok"`
			App     string `json:"app"`
			Version string `json:"version"`
			PID     int    `json:"pid"`
			Desktop string `json:"desktop"`
		}
		_ = json.NewDecoder(resp.Body).Decode(&j)
		resp.Body.Close()
		if j.OK && (j.App == "forgellama-studio" || j.App == "forge-launcher" || j.App == "qwen4-launcher") {
			return existingInstance{
				Port:    p,
				PID:     j.PID,
				Version: j.Version,
				Desktop: j.Desktop,
			}
		}
	}
	return existingInstance{}
}

func startupLog(logDir, format string, args ...any) {
	if logDir == "" {
		return
	}
	line := fmt.Sprintf("[%s] %s\n", time.Now().Format("2006-01-02 15:04:05"), fmt.Sprintf(format, args...))
	appendLog(filepath.Join(logDir, "startup.log"), line)
}

func bindFreeUIPort(preferred int) (net.Listener, int, error) {
	ports := uniquePorts(preferred, 18765, 18766, 18767, 27121, 27122, 0)
	var lastErr error
	for _, p := range ports {
		if p == 9931 || p == 18434 {
			continue
		}
		ln, err := net.Listen("tcp", fmt.Sprintf("127.0.0.1:%d", p))
		if err == nil {
			addr := ln.Addr().(*net.TCPAddr)
			return ln, addr.Port, nil
		}
		lastErr = err
	}
	return nil, 0, lastErr
}

func uniquePorts(in ...int) []int {
	seen := map[int]bool{}
	var out []int
	for _, p := range in {
		if p < 0 || seen[p] {
			continue
		}
		seen[p] = true
		out = append(out, p)
	}
	return out
}

func (a *App) buildStatusPayload(snap telemetry.Snapshot) map[string]any {
	cfg := config.Load(a.dataDir)
	pendingRestart := false
	if snap.PID != nil && *snap.PID > 0 && (snap.Status == "ready" || snap.Status == "generating" || snap.Status == "loading") {
		runNorm := a.telemetry.GetRunningNormalizedFlags(*snap.PID)
		cfgNorm := config.NormalizeFlags(cfg.Flags)
		if runNorm != "" && cfgNorm != "" && runNorm != cfgNorm {
			pendingRestart = true
		}
	}
	engStatus := a.engineInst.GetStatus(cfg, snap.Specs)
	modelMaxCtx := resolveActiveModelMaxContext(cfg, snap)
	var gwSummary any
	if a.gateway != nil {
		gwSummary = a.gateway.Summary()
	}
	return map[string]any{
		"version":            AppVersion,
		"status":             snap.Status,
		"pid":                snap.PID,
		"owned":              snap.Owned,
		"port":               cfg.ServerPort,
		"portInUse":          snap.PortInUse,
		"health":             snap.Health,
		"model":              snap.Model,
		"modelPath":          snap.ModelPath,
		"modelMaxContext":    modelMaxCtx,
		"quantization":       snap.Quantization,
		"buildInfo":          snap.BuildInfo,
		"context":            snap.Context,
		"configuredContext":  snap.ConfiguredContext,
		"totalSlots":         snap.TotalSlots,
		"activeSlots":        snap.ActiveSlots,
		"modalities":         snap.Modalities,
		"uptimeSec":          snap.UptimeSec,
		"tokensPerSec":       snap.TokensPerSec,
		"promptTokensPerSec": snap.PromptTokensPerSec,
		"totalTokens":        snap.TotalTokens,
		"cachedTokens":       snap.CachedTokens,
		"metricsEnabled":     snap.MetricsEnabled,
		"vramUsedMiB":        snap.VRAMUsedMiB,
		"vramTotalMiB":       snap.VRAMTotalMiB,
		"gpuUtil":            snap.GPUUtil,
		"gpuTempC":           snap.GPUTempC,
		"gpuPowerW":          snap.GPUPowerW,
		"gpuName":            snap.GPUName,
		"gpuBackend":         snap.GPUBackend,
		"gpuDriver":          snap.GPUDriver,
		"cudaMaxVer":         snap.CUDAMaxVer,
		"unifiedMemory":      snap.UnifiedMemory,
		"ramUsedGB":          snap.RAMUsedGB,
		"ramTotalGB":         snap.RAMTotalGB,
		"serverRamGB":        snap.ServerRAMGB,
		"cpuUtil":            snap.CPUUtil,
		"cpuName":            snap.CPUName,
		"cpuCores":           snap.CPUCores,
		"os":                 snap.OS,
		"arch":               snap.Arch,
		"siliconArch":        snap.SiliconArch,
		"logSize":            snap.LogSize,
		"logModUnix":         snap.LogModUnix,
		"loadProgress":       snap.LoadProgress,
		"loadStage":          snap.LoadStage,
		"loadMessage":        snap.LoadMessage,
		"pendingRestart":     pendingRestart,
		"activePreset":       cfg.ActivePreset,
		"endpoint":           fmt.Sprintf("http://127.0.0.1:%d/v1", cfg.ServerPort),
		"chatUrl":            fmt.Sprintf("http://127.0.0.1:%d", cfg.ServerPort),
		"warning":            snap.Warning,
		"lastError":          snap.LastError,
		"lastErrorKind":      snap.LastErrorKind,
		"serverPath":         cfg.LlamaServer,
		"modelDir":           cfg.ModelDir,
		"serverExists":       fileExists(cfg.LlamaServer),
		"modelDirExists":     dirExists(cfg.ModelDir),
		"uiPort":             a.uiPort,
		"downloads":          a.downloads.Summary(),
		"engine":             engStatus,
		"gateway":            gwSummary,
		"cloudGPU":           a.cloud.Status(),
		"history":            snap.History,
	}
}

type gzipResponseWriter struct {
	io.Writer
	http.ResponseWriter
}

func (g *gzipResponseWriter) Write(b []byte) (int, error) {
	return g.Writer.Write(b)
}

func gzipMiddleware(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		p := r.URL.Path
		if p == "/api/events" || !strings.Contains(r.Header.Get("Accept-Encoding"), "gzip") {
			next.ServeHTTP(w, r)
			return
		}
		compressible := p == "/" || p == "/index.html" || p == "/app.js" || p == "/styles.css" ||
			p == "/api/advisor" || p == "/api/models" || p == "/api/log" || strings.HasPrefix(p, "/api/hf/")
		if !compressible {
			next.ServeHTTP(w, r)
			return
		}
		w.Header().Set("Content-Encoding", "gzip")
		w.Header().Add("Vary", "Accept-Encoding")
		gz, err := gzip.NewWriterLevel(w, gzip.BestSpeed)
		if err != nil {
			next.ServeHTTP(w, r)
			return
		}
		defer gz.Close()
		next.ServeHTTP(&gzipResponseWriter{Writer: gz, ResponseWriter: w}, r)
	})
}

func localhostCORSMiddleware(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		origin := r.Header.Get("Origin")
		if origin != "" && (strings.HasPrefix(origin, "http://127.0.0.1:") || strings.HasPrefix(origin, "http://localhost:") || origin == "http://127.0.0.1" || origin == "http://localhost") {
			w.Header().Set("Access-Control-Allow-Origin", origin)
			w.Header().Set("Vary", "Origin")
			w.Header().Set("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
			w.Header().Set("Access-Control-Allow-Headers", "Content-Type")
			if r.Method == "OPTIONS" {
				w.WriteHeader(204)
				return
			}
		}
		next.ServeHTTP(w, r)
	})
}

func serveEmbedded(w http.ResponseWriter, fsys fs.FS, name, contentType string) {
	f, err := fsys.Open(name)
	if err != nil {
		http.NotFound(w, nil)
		return
	}
	defer f.Close()
	data, err := io.ReadAll(f)
	if err != nil {
		http.Error(w, err.Error(), 500)
		return
	}
	w.Header().Set("Content-Type", contentType)
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(200)
	_, _ = w.Write(data)
}

func writeJSON(w http.ResponseWriter, code int, v any) {
	data, err := json.Marshal(v)
	if err != nil {
		http.Error(w, err.Error(), 500)
		return
	}
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(code)
	_, _ = w.Write(data)
}

func pruneOldLogs(logDir string) {
	entries, err := os.ReadDir(logDir)
	if err != nil {
		return
	}
	var rots []os.DirEntry
	for _, e := range entries {
		if !e.IsDir() && strings.HasPrefix(e.Name(), "llama-server.") && strings.HasSuffix(e.Name(), ".log") && e.Name() != "llama-server.log" {
			rots = append(rots, e)
		}
	}
	if len(rots) <= 10 {
		return
	}
	sort.Slice(rots, func(i, j int) bool { return rots[i].Name() > rots[j].Name() })
	for _, r := range rots[10:] {
		_ = os.Remove(filepath.Join(logDir, r.Name()))
	}
}

func appendLog(p, s string) {
	f, err := os.OpenFile(p, os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0644)
	if err != nil {
		return
	}
	_, _ = f.WriteString(s)
	_ = f.Close()
}

func fileExists(p string) bool {
	if p == "" {
		return false
	}
	st, err := os.Stat(p)
	return err == nil && !st.IsDir()
}

func dirExists(p string) bool {
	if p == "" {
		return false
	}
	st, err := os.Stat(p)
	return err == nil && st.IsDir()
}

func derefInt(p *int) int {
	if p == nil {
		return 0
	}
	return *p
}
