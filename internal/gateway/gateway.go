package gateway

import (
	"bytes"
	"context"
	"crypto/rand"
	"crypto/subtle"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"time"
)

const (
	DefaultGatewayPort = 9940
	maxRecentTraffic   = 30
	maxAuthFailuresMin = 12
)

type APIKey struct {
	ID               string `json:"id"`
	Name             string `json:"name"`
	Prefix           string `json:"prefix"`
	Secret           string `json:"secret"`
	CreatedAt        string `json:"createdAt"`
	LastUsedAt       string `json:"lastUsedAt,omitempty"`
	LastClientIP     string `json:"lastClientIP,omitempty"`
	TotalRequests    int64  `json:"totalRequests"`
	PromptTokens     int64  `json:"promptTokens"`
	CompletionTokens int64  `json:"completionTokens"`
}

type GatewayConfig struct {
	Enabled        bool     `json:"enabled"`
	Port           int      `json:"port"`
	BindLAN        bool     `json:"bindLan"`
	AutoWakeServer bool     `json:"autoWakeServer"`
	PreventSleep   bool     `json:"preventSleep"`
	RateLimitRPM   int      `json:"rateLimitRpm"`
	TunnelMode     string   `json:"tunnelMode"`     // "quick" or "token"
	TunnelToken    string   `json:"tunnelToken"`    // stored 0600, never exposed in plaintext
	CustomHostname string   `json:"customHostname"` // e.g. https://ai.example.com
	AutoTunnel     bool     `json:"autoTunnel"`
	Keys           []APIKey `json:"keys"`
}

type RequestRecord struct {
	Timestamp  string `json:"timestamp"`
	KeyName    string `json:"keyName"`
	Method     string `json:"method"`
	Path       string `json:"path"`
	Status     int    `json:"status"`
	Tokens     int64  `json:"tokens"`
	DurationMs int64  `json:"durationMs"`
	ClientIP   string `json:"clientIP"`
}

type ModelRuntimeInfo struct {
	LlamaPort int
	ModelID   string
	Ready     bool
	Cloud     bool
}

type Callbacks struct {
	ModelInfo         func() ModelRuntimeInfo
	EnsureServerReady func(ctx context.Context) error
	OnStateChange     func(shouldPreventSleep bool)
	RemoteChatHTML    []byte
	LogoPNG           []byte
	LogoICO           []byte
}

// CompactSummary is included in /api/status & SSE frames.
type CompactSummary struct {
	Enabled       bool     `json:"enabled"`
	Listening     bool     `json:"listening"`
	Port          int      `json:"port"`
	BindLAN       bool     `json:"bindLan"`
	AutoWake      bool     `json:"autoWakeServer"`
	PreventSleep  bool     `json:"preventSleep"`
	TunnelState   string   `json:"tunnelState"`
	TunnelStage   string   `json:"tunnelStage,omitempty"`
	TunnelPct     float64  `json:"tunnelPct,omitempty"`
	PublicURL     string   `json:"publicUrl,omitempty"`
	ActiveBaseURL string   `json:"activeBaseUrl"`
	LanURLs       []string `json:"lanUrls,omitempty"`
	TailscaleURLs []string `json:"tailscaleUrls,omitempty"`
	KeyCount      int      `json:"keyCount"`
	TotalRequests int64    `json:"totalRequests"`
	TotalTokens   int64    `json:"totalTokens"`
	ListenError   string   `json:"listenError,omitempty"`
}

// DetailedStatus is returned by the local-only Studio admin endpoint /api/gateway/status.
type DetailedStatus struct {
	Enabled           bool            `json:"enabled"`
	Listening         bool            `json:"listening"`
	Port              int             `json:"port"`
	BindLAN           bool            `json:"bindLan"`
	AutoWakeServer    bool            `json:"autoWakeServer"`
	PreventSleep      bool            `json:"preventSleep"`
	RateLimitRPM      int             `json:"rateLimitRpm"`
	TunnelMode        string          `json:"tunnelMode"`
	HasTunnelToken    bool            `json:"hasTunnelToken"`
	TunnelTokenMasked string          `json:"tunnelTokenMasked,omitempty"`
	CustomHostname    string          `json:"customHostname"`
	AutoTunnel        bool            `json:"autoTunnel"`
	Tunnel            TunnelStatus    `json:"tunnel"`
	LocalURL          string          `json:"localUrl"`
	ActiveBaseURL     string          `json:"activeBaseUrl"`
	LanURLs           []string        `json:"lanUrls"`
	TailscaleURLs     []string        `json:"tailscaleUrls"`
	Keys              []APIKey        `json:"keys"`
	RecentRequests    []RequestRecord `json:"recentRequests"`
	ListenError       string          `json:"listenError,omitempty"`
}

type Manager struct {
	dataDir string
	cb      Callbacks

	mu          sync.RWMutex
	cfg         GatewayConfig
	server      *http.Server
	listener    net.Listener
	activePort  int
	activeBind  string
	listenErr   string
	traffic     []RequestRecord
	authFails   map[string][]time.Time
	keyReqTimes map[string][]time.Time
	lastSaveAt  time.Time

	netMu        sync.RWMutex
	netCheckedAt time.Time
	cachedLan    []string
	cachedTs     []string

	tunnelMu     sync.RWMutex
	tunnelStatus TunnelStatus
	tunnelCmd    *exec.Cmd
	tunnelCancel context.CancelFunc

	upstreamClient *http.Client
}

func NewManager(dataDir string, cb Callbacks) *Manager {
	m := &Manager{
		dataDir:     dataDir,
		cb:          cb,
		authFails:   map[string][]time.Time{},
		keyReqTimes: map[string][]time.Time{},
		upstreamClient: &http.Client{
			Timeout: 0, // allow long 1M-context prefill + streaming responses
			Transport: &http.Transport{
				DialContext:           (&net.Dialer{Timeout: 10 * time.Second, KeepAlive: 30 * time.Second}).DialContext,
				MaxIdleConns:          16,
				IdleConnTimeout:       90 * time.Second,
				DisableCompression:    true, // pass SSE chunks cleanly without gzip buffering
				ForceAttemptHTTP2:     false,
				MaxConnsPerHost:       32,
				ResponseHeaderTimeout: 0,
			},
		},
	}
	m.loadConfig()
	return m
}

func defaultGatewayConfig() GatewayConfig {
	return GatewayConfig{
		Enabled:        true,
		Port:           DefaultGatewayPort,
		BindLAN:        false,
		AutoWakeServer: true,
		PreventSleep:   true,
		RateLimitRPM:   60,
		TunnelMode:     "quick",
		Keys:           []APIKey{},
	}
}

func (g *Manager) configPath() string {
	return filepath.Join(g.dataDir, "gateway.json")
}

func (g *Manager) loadConfig() {
	g.mu.Lock()
	defer g.mu.Unlock()

	cfg := defaultGatewayConfig()
	raw, err := os.ReadFile(g.configPath())
	if err == nil {
		var loaded GatewayConfig
		if json.Unmarshal(bytes.TrimPrefix(raw, []byte{0xEF, 0xBB, 0xBF}), &loaded) == nil {
			cfg = loaded
		}
	}
	if cfg.Port <= 0 || cfg.Port > 65535 || isReservedPort(cfg.Port) {
		cfg.Port = DefaultGatewayPort
	}
	if cfg.TunnelMode != "token" {
		cfg.TunnelMode = "quick"
	}
	if cfg.RateLimitRPM < 0 {
		cfg.RateLimitRPM = 0
	}
	createdKey := false
	if len(cfg.Keys) == 0 {
		cfg.Keys = []APIKey{newAPIKey("Personal Master Key")}
		createdKey = true
	}
	g.cfg = cfg
	if err != nil || createdKey {
		_ = g.saveLocked()
	}
}

func (g *Manager) saveLocked() error {
	if g.dataDir == "" {
		return nil
	}
	if err := os.MkdirAll(g.dataDir, 0755); err != nil {
		return err
	}
	data, err := json.MarshalIndent(g.cfg, "", "  ")
	if err != nil {
		return err
	}
	p := g.configPath()
	tmp := p + ".tmp"
	if err := os.WriteFile(tmp, data, 0600); err != nil {
		return err
	}
	_ = os.Remove(p)
	if err := os.Rename(tmp, p); err != nil {
		return os.WriteFile(p, data, 0600)
	}
	g.lastSaveAt = time.Now()
	return nil
}

func isReservedPort(p int) bool {
	return p == 9931 || p == 18434 || p == 18765
}

func newAPIKey(name string) APIKey {
	name = strings.TrimSpace(name)
	if name == "" {
		name = "Personal API Key"
	}
	secret := "sk-forge-" + randomAlphaNum(32)
	id := "key-" + randomAlphaNum(10)
	prefix := maskSecret(secret)
	return APIKey{
		ID:        id,
		Name:      name,
		Prefix:    prefix,
		Secret:    secret,
		CreatedAt: time.Now().UTC().Format(time.RFC3339),
	}
}

func maskSecret(sec string) string {
	if len(sec) <= 16 {
		return sec
	}
	return sec[:13] + "..." + sec[len(sec)-4:]
}

func randomAlphaNum(n int) string {
	const alphabet = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"
	b := make([]byte, n)
	rb := make([]byte, n)
	if _, err := rand.Read(rb); err != nil {
		now := time.Now().UnixNano()
		for i := range rb {
			rb[i] = byte(now >> uint(i%8))
		}
	}
	for i := 0; i < n; i++ {
		b[i] = alphabet[int(rb[i])%len(alphabet)]
	}
	return string(b)
}

// Start launches the Gateway HTTP listener if enabled, and optionally starts
// the saved Cloudflare Tunnel when AutoTunnel is configured.
func (g *Manager) Start() {
	g.mu.RLock()
	enabled := g.cfg.Enabled
	autoTunnel := g.cfg.AutoTunnel
	g.mu.RUnlock()

	if enabled {
		_ = g.EnsureListening()
	}
	if autoTunnel {
		go func() {
			_ = g.StartTunnel()
		}()
	}
	g.notifyStateChange()
}

// Stop shuts down any active Cloudflare Tunnel and Gateway listener cleanly.
func (g *Manager) Stop() {
	g.StopTunnel()
	g.stopListener()
	g.mu.Lock()
	_ = g.saveLocked()
	g.mu.Unlock()
	if g.cb.OnStateChange != nil {
		g.cb.OnStateChange(false)
	}
}

func (g *Manager) ActivePort() int {
	g.mu.RLock()
	defer g.mu.RUnlock()
	return g.activePort
}

func (g *Manager) cfgPort() int {
	g.mu.RLock()
	defer g.mu.RUnlock()
	return g.cfg.Port
}

func (g *Manager) getTunnelMode() string {
	g.mu.RLock()
	defer g.mu.RUnlock()
	if g.cfg.TunnelMode == "token" {
		return "token"
	}
	return "quick"
}

// ShouldPreventSleep returns true when PreventSleep is enabled AND either the
// worldwide tunnel or LAN network hosting is actively running.
func (g *Manager) ShouldPreventSleep() bool {
	g.mu.RLock()
	prevent := g.cfg.PreventSleep
	lanActive := g.cfg.Enabled && g.cfg.BindLAN && g.listener != nil
	g.mu.RUnlock()
	if !prevent {
		return false
	}
	ts := g.getTunnelStatus()
	tunnelActive := ts.State == "online" || ts.State == "starting" || ts.State == "downloading"
	return lanActive || tunnelActive
}

func (g *Manager) notifyStateChange() {
	if g.cb.OnStateChange != nil {
		g.cb.OnStateChange(g.ShouldPreventSleep())
	}
}

// EnsureListening binds or rebinds the Gateway TCP listener according to the
// current Enabled, BindLAN, and Port configuration.
func (g *Manager) EnsureListening() error {
	g.mu.Lock()
	if !g.cfg.Enabled {
		g.mu.Unlock()
		g.stopListener()
		return nil
	}
	bindHost := "127.0.0.1"
	if g.cfg.BindLAN {
		bindHost = "0.0.0.0"
	}
	wantPort := g.cfg.Port
	if g.listener != nil && g.activeBind == bindHost && (g.activePort == wantPort || wantPort == 0) {
		g.mu.Unlock()
		return nil
	}
	g.mu.Unlock()

	g.stopListener()

	var ln net.Listener
	var err error
	candidates := []int{wantPort}
	if wantPort != 0 {
		for p := wantPort + 1; p <= wantPort+8; p++ {
			if !isReservedPort(p) && p <= 65535 {
				candidates = append(candidates, p)
			}
		}
	}
	for _, p := range candidates {
		ln, err = net.Listen("tcp", fmt.Sprintf("%s:%d", bindHost, p))
		if err == nil {
			break
		}
	}
	if err != nil {
		g.mu.Lock()
		g.listenErr = err.Error()
		g.mu.Unlock()
		return err
	}

	actualPort := ln.Addr().(*net.TCPAddr).Port
	srv := &http.Server{
		Handler:           g.Handler(),
		ReadHeaderTimeout: 15 * time.Second,
	}

	g.mu.Lock()
	g.listener = ln
	g.server = srv
	g.activePort = actualPort
	g.activeBind = bindHost
	g.listenErr = ""
	g.mu.Unlock()

	go func() {
		_ = srv.Serve(ln)
	}()
	g.notifyStateChange()
	return nil
}

func (g *Manager) stopListener() {
	g.mu.Lock()
	srv := g.server
	ln := g.listener
	g.server = nil
	g.listener = nil
	g.activePort = 0
	g.activeBind = ""
	g.mu.Unlock()

	if srv != nil {
		ctx, cancel := context.WithTimeout(context.Background(), 1500*time.Millisecond)
		_ = srv.Shutdown(ctx)
		cancel()
	}
	if ln != nil {
		_ = ln.Close()
	}
}

type ConfigPatch struct {
	Enabled        *bool   `json:"enabled"`
	Port           *int    `json:"port"`
	BindLAN        *bool   `json:"bindLan"`
	AutoWakeServer *bool   `json:"autoWakeServer"`
	PreventSleep   *bool   `json:"preventSleep"`
	RateLimitRPM   *int    `json:"rateLimitRpm"`
	TunnelMode     *string `json:"tunnelMode"`
	TunnelToken    *string `json:"tunnelToken"`
	CustomHostname *string `json:"customHostname"`
	AutoTunnel     *bool   `json:"autoTunnel"`
}

func (g *Manager) UpdateConfig(patch ConfigPatch) (DetailedStatus, error) {
	needRebind := false
	stopTun := false

	g.mu.Lock()
	if patch.Enabled != nil && *patch.Enabled != g.cfg.Enabled {
		g.cfg.Enabled = *patch.Enabled
		needRebind = true
		if !g.cfg.Enabled {
			stopTun = true
		}
	}
	if patch.Port != nil && *patch.Port > 0 && *patch.Port <= 65535 && !isReservedPort(*patch.Port) {
		if *patch.Port != g.cfg.Port {
			g.cfg.Port = *patch.Port
			needRebind = true
		}
	}
	if patch.BindLAN != nil && *patch.BindLAN != g.cfg.BindLAN {
		g.cfg.BindLAN = *patch.BindLAN
		needRebind = true
	}
	if patch.AutoWakeServer != nil {
		g.cfg.AutoWakeServer = *patch.AutoWakeServer
	}
	if patch.PreventSleep != nil {
		g.cfg.PreventSleep = *patch.PreventSleep
	}
	if patch.RateLimitRPM != nil && *patch.RateLimitRPM >= 0 {
		g.cfg.RateLimitRPM = *patch.RateLimitRPM
	}
	if patch.TunnelMode != nil {
		m := strings.TrimSpace(*patch.TunnelMode)
		if m == "token" || m == "quick" {
			g.cfg.TunnelMode = m
		}
	}
	if patch.TunnelToken != nil {
		g.cfg.TunnelToken = ExtractTunnelToken(*patch.TunnelToken)
	}
	if patch.CustomHostname != nil {
		g.cfg.CustomHostname = normalizePublicURL(*patch.CustomHostname)
	}
	if patch.AutoTunnel != nil {
		g.cfg.AutoTunnel = *patch.AutoTunnel
	}
	err := g.saveLocked()
	g.mu.Unlock()
	if err != nil {
		return g.GetDetailedStatus(), err
	}

	if stopTun {
		g.StopTunnel()
	}
	if needRebind {
		if lerr := g.EnsureListening(); lerr != nil {
			return g.GetDetailedStatus(), lerr
		}
	}
	g.notifyStateChange()
	return g.GetDetailedStatus(), nil
}

func (g *Manager) CreateKey(name string) (APIKey, error) {
	k := newAPIKey(name)
	g.mu.Lock()
	g.cfg.Keys = append([]APIKey{k}, g.cfg.Keys...)
	err := g.saveLocked()
	g.mu.Unlock()
	return k, err
}

func (g *Manager) RevokeKey(id string) (bool, error) {
	g.mu.Lock()
	defer g.mu.Unlock()
	idx := -1
	for i, k := range g.cfg.Keys {
		if k.ID == id {
			idx = i
			break
		}
	}
	if idx < 0 {
		return false, nil
	}
	g.cfg.Keys = append(g.cfg.Keys[:idx], g.cfg.Keys[idx+1:]...)
	if err := g.saveLocked(); err != nil {
		return false, err
	}
	return true, nil
}

func (g *Manager) cachedNetworkURLs(port int) ([]string, []string) {
	g.netMu.RLock()
	if time.Since(g.netCheckedAt) < 15*time.Second && g.netCheckedAt.Unix() > 0 {
		lan := append([]string(nil), g.cachedLan...)
		ts := append([]string(nil), g.cachedTs...)
		g.netMu.RUnlock()
		return lan, ts
	}
	g.netMu.RUnlock()

	lan, ts := DiscoverNetworkEndpoints(port)
	g.netMu.Lock()
	g.cachedLan = lan
	g.cachedTs = ts
	g.netCheckedAt = time.Now()
	g.netMu.Unlock()
	return lan, ts
}

func (g *Manager) activePortOrCfg() int {
	g.mu.RLock()
	p := g.activePort
	if p <= 0 {
		p = g.cfg.Port
	}
	g.mu.RUnlock()
	if p <= 0 {
		p = DefaultGatewayPort
	}
	return p
}

func (g *Manager) Summary() CompactSummary {
	port := g.activePortOrCfg()
	lanURLs, tsURLs := g.cachedNetworkURLs(port)
	ts := g.getTunnelStatus()

	g.mu.RLock()
	listening := g.listener != nil
	var totalReq, totalTok int64
	for _, k := range g.cfg.Keys {
		totalReq += k.TotalRequests
		totalTok += k.PromptTokens + k.CompletionTokens
	}
	enabled := g.cfg.Enabled
	bindLan := g.cfg.BindLAN
	autoWake := g.cfg.AutoWakeServer
	preventSleep := g.cfg.PreventSleep
	keyCount := len(g.cfg.Keys)
	listenErr := g.listenErr
	g.mu.RUnlock()

	activeBase := fmt.Sprintf("http://127.0.0.1:%d/v1", port)
	if ts.State == "online" && ts.PublicURL != "" {
		activeBase = strings.TrimRight(ts.PublicURL, "/") + "/v1"
	} else if bindLan && len(tsURLs) > 0 {
		activeBase = tsURLs[0] + "/v1"
	} else if bindLan && len(lanURLs) > 0 {
		activeBase = lanURLs[0] + "/v1"
	}

	return CompactSummary{
		Enabled:       enabled,
		Listening:     listening,
		Port:          port,
		BindLAN:       bindLan,
		AutoWake:      autoWake,
		PreventSleep:  preventSleep,
		TunnelState:   ts.State,
		TunnelStage:   ts.Stage,
		TunnelPct:     ts.DownloadPct,
		PublicURL:     ts.PublicURL,
		ActiveBaseURL: activeBase,
		LanURLs:       lanURLs,
		TailscaleURLs: tsURLs,
		KeyCount:      keyCount,
		TotalRequests: totalReq,
		TotalTokens:   totalTok,
		ListenError:   listenErr,
	}
}

func (g *Manager) GetDetailedStatus() DetailedStatus {
	port := g.activePortOrCfg()
	lanURLs, tsURLs := g.cachedNetworkURLs(port)
	ts := g.getTunnelStatus()

	g.mu.RLock()
	cfg := g.cfg
	listening := g.listener != nil
	listenErr := g.listenErr
	keys := make([]APIKey, len(g.cfg.Keys))
	copy(keys, g.cfg.Keys)
	traffic := make([]RequestRecord, len(g.traffic))
	copy(traffic, g.traffic)
	g.mu.RUnlock()

	localURL := fmt.Sprintf("http://127.0.0.1:%d", port)
	activeBase := localURL + "/v1"
	if ts.State == "online" && ts.PublicURL != "" {
		activeBase = strings.TrimRight(ts.PublicURL, "/") + "/v1"
	} else if cfg.BindLAN && len(tsURLs) > 0 {
		activeBase = tsURLs[0] + "/v1"
	} else if cfg.BindLAN && len(lanURLs) > 0 {
		activeBase = lanURLs[0] + "/v1"
	}

	tokMasked := ""
	if cfg.TunnelToken != "" {
		if len(cfg.TunnelToken) > 14 {
			tokMasked = cfg.TunnelToken[:8] + "..." + cfg.TunnelToken[len(cfg.TunnelToken)-6:]
		} else {
			tokMasked = "********"
		}
	}

	if lanURLs == nil {
		lanURLs = []string{}
	}
	if tsURLs == nil {
		tsURLs = []string{}
	}
	if traffic == nil {
		traffic = []RequestRecord{}
	}

	return DetailedStatus{
		Enabled:           cfg.Enabled,
		Listening:         listening,
		Port:              port,
		BindLAN:           cfg.BindLAN,
		AutoWakeServer:    cfg.AutoWakeServer,
		PreventSleep:      cfg.PreventSleep,
		RateLimitRPM:      cfg.RateLimitRPM,
		TunnelMode:        cfg.TunnelMode,
		HasTunnelToken:    cfg.TunnelToken != "",
		TunnelTokenMasked: tokMasked,
		CustomHostname:    cfg.CustomHostname,
		AutoTunnel:        cfg.AutoTunnel,
		Tunnel:            ts,
		LocalURL:          localURL,
		ActiveBaseURL:     activeBase,
		LanURLs:           lanURLs,
		TailscaleURLs:     tsURLs,
		Keys:              keys,
		RecentRequests:    traffic,
		ListenError:       listenErr,
	}
}

// Handler builds the isolated HTTP handler served ONLY on the Gateway port / tunnel.
// Never exposes Studio Admin (/api/*) or raw llama-server internals (/props, /slots, /metrics).
func (g *Manager) Handler() http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		// Full CORS headers on Gateway (API key authenticated, never cookie-authenticated)
		w.Header().Set("Access-Control-Allow-Origin", "*")
		w.Header().Set("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
		w.Header().Set("Access-Control-Allow-Headers", "Authorization, Content-Type, X-Api-Key, x-api-key, anthropic-version, anthropic-beta, OpenAI-Beta")
		w.Header().Set("Access-Control-Max-Age", "86400")
		w.Header().Set("X-Content-Type-Options", "nosniff")
		w.Header().Set("Referrer-Policy", "no-referrer")

		if r.Method == http.MethodOptions {
			w.WriteHeader(http.StatusNoContent)
			return
		}

		p := r.URL.Path

		// 1. Mobile & Remote Pocket Chat Web App (served at / and /chat)
		if (p == "/" || p == "/chat" || p == "/index.html") && r.Method == http.MethodGet {
			w.Header().Set("Content-Type", "text/html; charset=utf-8")
			w.Header().Set("Cache-Control", "no-store")
			w.WriteHeader(http.StatusOK)
			_, _ = w.Write(g.cb.RemoteChatHTML)
			return
		}
		if p == "/assets/forgellama.png" && r.Method == http.MethodGet && len(g.cb.LogoPNG) > 0 {
			w.Header().Set("Content-Type", "image/png")
			w.Header().Set("Cache-Control", "public, max-age=86400")
			w.WriteHeader(http.StatusOK)
			_, _ = w.Write(g.cb.LogoPNG)
			return
		}
		if (p == "/assets/forgellama.ico" || p == "/favicon.ico") && r.Method == http.MethodGet && len(g.cb.LogoICO) > 0 {
			w.Header().Set("Content-Type", "image/x-icon")
			w.Header().Set("Cache-Control", "public, max-age=86400")
			w.WriteHeader(http.StatusOK)
			_, _ = w.Write(g.cb.LogoICO)
			return
		}

		// 2. Safe minimal health probe (zero file paths / system details)
		if p == "/health" && r.Method == http.MethodGet {
			info := g.modelInfo()
			g.mu.RLock()
			autoWake := g.cfg.AutoWakeServer
			g.mu.RUnlock()
			writeGatewayJSON(w, http.StatusOK, map[string]any{
				"ok":         true,
				"service":    "forgellama-gateway",
				"modelReady": info.Ready,
				"autoWake":   autoWake,
				"model":      info.ModelID,
			})
			return
		}

		// 3. Strict allowlist for authenticated OpenAI & Anthropic inference API routes
		if !isAllowedV1Path(p) {
			writeOpenAIError(w, http.StatusNotFound, "invalid_request_error", "Endpoint not exposed on ForgeLlama API Gateway")
			return
		}

		clientIP := extractClientIP(r)
		if g.isAuthRateLimited(clientIP) {
			writeOpenAIError(w, http.StatusTooManyRequests, "rate_limit_error", "Too many invalid API key attempts. Please wait 60 seconds.")
			return
		}

		token := extractBearerOrAPIKey(r)
		key, ok := g.authenticateKey(token)
		if !ok {
			g.recordAuthFailure(clientIP)
			w.Header().Set("WWW-Authenticate", `Bearer realm="ForgeLlama Gateway"`)
			writeOpenAIError(w, http.StatusUnauthorized, "authentication_error", "Invalid or missing ForgeLlama API key. Create a key in ForgeLlama Studio -> Cloud & API.")
			return
		}

		if g.isKeyRateLimited(key.ID) {
			writeOpenAIError(w, http.StatusTooManyRequests, "rate_limit_error", "API key rate limit exceeded. Adjust Requests/Min in ForgeLlama Studio -> Cloud & API.")
			return
		}

		start := time.Now()
		info := g.modelInfo()
		if info.Cloud && !info.Ready {
			writeOpenAIError(w, http.StatusServiceUnavailable, "server_error", "Cloud GPU is not ready. Check the SSH tunnel in ForgeLlama Studio.")
			g.recordUsage(key.ID, key.Name, r.Method, p, http.StatusServiceUnavailable, 0, 0, time.Since(start), clientIP)
			return
		}

		// Instant synthetic /v1/models response when llama-server is on standby with AutoWake
		if p == "/v1/models" && r.Method == http.MethodGet && !info.Ready {
			g.mu.RLock()
			autoWake := g.cfg.AutoWakeServer
			g.mu.RUnlock()
			if autoWake {
				modelID := info.ModelID
				if modelID == "" {
					modelID = "local-model"
				}
				writeGatewayJSON(w, http.StatusOK, map[string]any{
					"object": "list",
					"data": []map[string]any{
						{
							"id":       modelID,
							"object":   "model",
							"created":  time.Now().Unix(),
							"owned_by": "forgellama-studio",
						},
					},
				})
				g.recordUsage(key.ID, key.Name, r.Method, p, http.StatusOK, 0, 0, time.Since(start), clientIP)
				return
			}
		}

		// Auto-Wake local llama-server on incoming inference request if enabled!
		if !info.Ready {
			g.mu.RLock()
			autoWake := g.cfg.AutoWakeServer
			g.mu.RUnlock()
			if autoWake && g.cb.EnsureServerReady != nil {
				if err := g.cb.EnsureServerReady(r.Context()); err != nil {
					writeOpenAIError(w, http.StatusServiceUnavailable, "server_error", "Could not auto-wake local AI server: "+err.Error())
					g.recordUsage(key.ID, key.Name, r.Method, p, http.StatusServiceUnavailable, 0, 0, time.Since(start), clientIP)
					return
				}
				info = g.modelInfo()
			}
		}
		if !info.Ready || info.LlamaPort <= 0 {
			writeOpenAIError(w, http.StatusServiceUnavailable, "server_error", "Local AI server is currently stopped. Start it in ForgeLlama Studio or enable Auto-Wake.")
			g.recordUsage(key.ID, key.Name, r.Method, p, http.StatusServiceUnavailable, 0, 0, time.Since(start), clientIP)
			return
		}

		status, pTok, cTok := g.proxyToLlama(w, r, info.LlamaPort)
		g.recordUsage(key.ID, key.Name, r.Method, p, status, pTok, cTok, time.Since(start), clientIP)
	})
}

func (g *Manager) proxyToLlama(w http.ResponseWriter, r *http.Request, llamaPort int) (statusCode int, promptTok, compTok int64) {
	targetURL := fmt.Sprintf("http://127.0.0.1:%d%s", llamaPort, r.URL.RequestURI())
	upReq, err := http.NewRequestWithContext(r.Context(), r.Method, targetURL, r.Body)
	if err != nil {
		writeOpenAIError(w, http.StatusBadGateway, "server_error", "Failed to build upstream request")
		return http.StatusBadGateway, 0, 0
	}

	// Copy safe client headers only (strip Authorization / X-Api-Key / Cookie)
	for _, h := range []string{"Content-Type", "Accept", "Anthropic-Version", "Anthropic-Beta", "OpenAI-Beta"} {
		if vals := r.Header.Values(h); len(vals) > 0 {
			for _, v := range vals {
				upReq.Header.Add(h, v)
			}
		}
	}
	if r.ContentLength > 0 {
		upReq.ContentLength = r.ContentLength
	}

	resp, err := g.upstreamClient.Do(upReq)
	if err != nil {
		if errors.Is(err, context.Canceled) {
			return 499, 0, 0
		}
		writeOpenAIError(w, http.StatusBadGateway, "server_error", "llama-server is unreachable: "+err.Error())
		return http.StatusBadGateway, 0, 0
	}
	defer resp.Body.Close()

	// Forward safe response headers
	for k, vals := range resp.Header {
		lk := strings.ToLower(k)
		if lk == "connection" || lk == "keep-alive" || lk == "transfer-encoding" || strings.HasPrefix(lk, "access-control-") {
			continue
		}
		for _, v := range vals {
			w.Header().Add(k, v)
		}
	}
	isSSE := strings.Contains(strings.ToLower(resp.Header.Get("Content-Type")), "text/event-stream")
	if isSSE {
		w.Header().Set("Cache-Control", "no-cache")
		w.Header().Set("X-Accel-Buffering", "no")
	}
	w.WriteHeader(resp.StatusCode)

	flusher, canFlush := w.(http.Flusher)
	sniffer := &usageSniffer{isSSE: isSSE}

	buf := make([]byte, 8192)
	for {
		n, rerr := resp.Body.Read(buf)
		if n > 0 {
			chunk := buf[:n]
			_, werr := w.Write(chunk)
			if canFlush {
				flusher.Flush()
			}
			sniffer.Feed(chunk)
			if werr != nil {
				break
			}
		}
		if rerr != nil {
			break
		}
	}
	pTok, cTok := sniffer.Totals()
	return resp.StatusCode, pTok, cTok
}

type usageSniffer struct {
	isSSE       bool
	lineBuf     []byte
	jsonBuf     []byte
	promptTok   int64
	compTok     int64
	sseDeltaCnt int64
}

func (u *usageSniffer) Feed(chunk []byte) {
	if !u.isSSE {
		if len(u.jsonBuf) < 256*1024 {
			u.jsonBuf = append(u.jsonBuf, chunk...)
		}
		return
	}
	u.lineBuf = append(u.lineBuf, chunk...)
	for {
		idx := bytes.IndexByte(u.lineBuf, '\n')
		if idx < 0 {
			if len(u.lineBuf) > 128*1024 {
				u.lineBuf = u.lineBuf[len(u.lineBuf)-4096:]
			}
			return
		}
		line := bytes.TrimSpace(u.lineBuf[:idx])
		u.lineBuf = u.lineBuf[idx+1:]
		if !bytes.HasPrefix(line, []byte("data:")) {
			continue
		}
		payload := bytes.TrimSpace(line[5:])
		if len(payload) == 0 || bytes.Equal(payload, []byte("[DONE]")) {
			continue
		}
		if bytes.Contains(payload, []byte(`"usage"`)) || bytes.Contains(payload, []byte(`"timings"`)) {
			u.parseUsageJSON(payload)
		} else if bytes.Contains(payload, []byte(`"delta"`)) {
			u.sseDeltaCnt++
		}
	}
}

func (u *usageSniffer) parseUsageJSON(raw []byte) {
	var parsed struct {
		Usage *struct {
			PromptTokens     int64 `json:"prompt_tokens"`
			CompletionTokens int64 `json:"completion_tokens"`
			InputTokens      int64 `json:"input_tokens"`
			OutputTokens     int64 `json:"output_tokens"`
		} `json:"usage"`
		Timings *struct {
			PromptN    int64 `json:"prompt_n"`
			PredictedN int64 `json:"predicted_n"`
		} `json:"timings"`
	}
	if json.Unmarshal(raw, &parsed) != nil {
		return
	}
	if parsed.Usage != nil {
		if parsed.Usage.PromptTokens > 0 {
			u.promptTok = parsed.Usage.PromptTokens
		} else if parsed.Usage.InputTokens > 0 {
			u.promptTok = parsed.Usage.InputTokens
		}
		if parsed.Usage.CompletionTokens > 0 {
			u.compTok = parsed.Usage.CompletionTokens
		} else if parsed.Usage.OutputTokens > 0 {
			u.compTok = parsed.Usage.OutputTokens
		}
	}
	if parsed.Timings != nil {
		if u.promptTok == 0 && parsed.Timings.PromptN > 0 {
			u.promptTok = parsed.Timings.PromptN
		}
		if u.compTok == 0 && parsed.Timings.PredictedN > 0 {
			u.compTok = parsed.Timings.PredictedN
		}
	}
}

func (u *usageSniffer) Totals() (int64, int64) {
	if !u.isSSE && len(u.jsonBuf) > 0 {
		u.parseUsageJSON(u.jsonBuf)
	}
	if u.compTok == 0 && u.sseDeltaCnt > 0 {
		u.compTok = u.sseDeltaCnt
	}
	return u.promptTok, u.compTok
}

func (g *Manager) modelInfo() ModelRuntimeInfo {
	if g.cb.ModelInfo != nil {
		return g.cb.ModelInfo()
	}
	return ModelRuntimeInfo{}
}

func isAllowedV1Path(p string) bool {
	switch p {
	case "/v1/models",
		"/v1/chat/completions",
		"/v1/completions",
		"/v1/messages",
		"/v1/messages/count_tokens",
		"/v1/embeddings",
		"/v1/rerank",
		"/v1/responses",
		"/v1/tokenize",
		"/v1/detokenize":
		return true
	default:
		return false
	}
}

func extractBearerOrAPIKey(r *http.Request) string {
	auth := strings.TrimSpace(r.Header.Get("Authorization"))
	if len(auth) > 7 && strings.EqualFold(auth[:7], "Bearer ") {
		return strings.TrimSpace(auth[7:])
	}
	if xk := strings.TrimSpace(r.Header.Get("X-Api-Key")); xk != "" {
		return xk
	}
	return ""
}

func extractClientIP(r *http.Request) string {
	host, _, err := net.SplitHostPort(r.RemoteAddr)
	if err != nil {
		host = r.RemoteAddr
	}
	// Trust Cloudflare edge header only when connection came from local cloudflared tunnel
	if host == "127.0.0.1" || host == "::1" {
		if cf := strings.TrimSpace(r.Header.Get("CF-Connecting-IP")); cf != "" {
			return cf
		}
	}
	return host
}

func (g *Manager) authenticateKey(token string) (APIKey, bool) {
	if token == "" {
		return APIKey{}, false
	}
	tokBytes := []byte(token)
	g.mu.RLock()
	defer g.mu.RUnlock()
	for _, k := range g.cfg.Keys {
		if k.Secret != "" && subtle.ConstantTimeCompare([]byte(k.Secret), tokBytes) == 1 {
			return k, true
		}
	}
	return APIKey{}, false
}

func (g *Manager) isAuthRateLimited(ip string) bool {
	now := time.Now()
	cutoff := now.Add(-1 * time.Minute)
	g.mu.Lock()
	defer g.mu.Unlock()
	prev := g.authFails[ip]
	kept := prev[:0]
	for _, t := range prev {
		if t.After(cutoff) {
			kept = append(kept, t)
		}
	}
	if len(kept) == 0 {
		delete(g.authFails, ip)
		return false
	}
	g.authFails[ip] = kept
	return len(kept) >= maxAuthFailuresMin
}

func (g *Manager) recordAuthFailure(ip string) {
	g.mu.Lock()
	g.authFails[ip] = append(g.authFails[ip], time.Now())
	g.mu.Unlock()
}

func (g *Manager) isKeyRateLimited(keyID string) bool {
	g.mu.Lock()
	defer g.mu.Unlock()
	limit := g.cfg.RateLimitRPM
	if limit <= 0 {
		return false
	}
	now := time.Now()
	cutoff := now.Add(-1 * time.Minute)
	prev := g.keyReqTimes[keyID]
	kept := prev[:0]
	for _, t := range prev {
		if t.After(cutoff) {
			kept = append(kept, t)
		}
	}
	if len(kept) >= limit {
		g.keyReqTimes[keyID] = kept
		return true
	}
	g.keyReqTimes[keyID] = append(kept, now)
	return false
}

func (g *Manager) recordUsage(keyID, keyName, method, path string, status int, promptTok, compTok int64, dur time.Duration, clientIP string) {
	now := time.Now().UTC()
	rec := RequestRecord{
		Timestamp:  now.Format("15:04:05"),
		KeyName:    keyName,
		Method:     method,
		Path:       path,
		Status:     status,
		Tokens:     promptTok + compTok,
		DurationMs: dur.Milliseconds(),
		ClientIP:   clientIP,
	}

	g.mu.Lock()
	g.traffic = append([]RequestRecord{rec}, g.traffic...)
	if len(g.traffic) > maxRecentTraffic {
		g.traffic = g.traffic[:maxRecentTraffic]
	}
	for i := range g.cfg.Keys {
		if g.cfg.Keys[i].ID == keyID {
			g.cfg.Keys[i].TotalRequests++
			g.cfg.Keys[i].PromptTokens += promptTok
			g.cfg.Keys[i].CompletionTokens += compTok
			g.cfg.Keys[i].LastUsedAt = now.Format(time.RFC3339)
			g.cfg.Keys[i].LastClientIP = clientIP
			break
		}
	}
	if time.Since(g.lastSaveAt) >= 5*time.Second {
		_ = g.saveLocked()
	}
	g.mu.Unlock()
}

func writeGatewayJSON(w http.ResponseWriter, code int, v any) {
	data, _ := json.Marshal(v)
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(code)
	_, _ = w.Write(data)
}

func writeOpenAIError(w http.ResponseWriter, code int, errType, msg string) {
	writeGatewayJSON(w, code, map[string]any{
		"error": map[string]any{
			"message": msg,
			"type":    errType,
			"code":    code,
		},
	})
}
