package gateway

import (
	"archive/tar"
	"bufio"
	"compress/gzip"
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"strings"
	"sync"
	"time"
)

var (
	reTryCloudflare = regexp.MustCompile(`https://[a-zA-Z0-9-]+\.trycloudflare\.com`)
	reJwtToken      = regexp.MustCompile(`eyJ[A-Za-z0-9_-]{20,}`)
)

type TunnelStatus struct {
	State           string  `json:"state"` // "stopped", "downloading", "starting", "online", "error"
	Mode            string  `json:"mode"`  // "quick" or "token"
	PublicURL       string  `json:"publicUrl,omitempty"`
	Stage           string  `json:"stage,omitempty"`
	Error           string  `json:"error,omitempty"`
	DownloadPct     float64 `json:"downloadPct,omitempty"`
	BinaryInstalled bool    `json:"binaryInstalled"`
	StartedAt       string  `json:"startedAt,omitempty"`
}

// ExtractTunnelToken safely extracts a Cloudflare tunnel token (eyJ...) even if
// the user pasted the full "cloudflared service install eyJ..." command.
func ExtractTunnelToken(raw string) string {
	s := strings.TrimSpace(raw)
	if s == "" {
		return ""
	}
	if m := reJwtToken.FindString(s); m != "" {
		return m
	}
	return s
}

func cloudflaredAssetURL() (url string, isTgz bool, binName string) {
	base := "https://github.com/cloudflare/cloudflared/releases/latest/download/"
	switch runtime.GOOS {
	case "windows":
		// Official cloudflared publishes windows-amd64.exe (runs natively on x64 and via Prism on ARM64)
		return base + "cloudflared-windows-amd64.exe", false, "cloudflared.exe"
	case "darwin":
		if runtime.GOARCH == "arm64" {
			return base + "cloudflared-darwin-arm64.tgz", true, "cloudflared"
		}
		return base + "cloudflared-darwin-amd64.tgz", true, "cloudflared"
	default:
		if runtime.GOARCH == "arm64" {
			return base + "cloudflared-linux-arm64", false, "cloudflared"
		}
		return base + "cloudflared-linux-amd64", false, "cloudflared"
	}
}

func (g *Manager) resolveCloudflaredPath() string {
	_, _, binName := cloudflaredAssetURL()
	managed := filepath.Join(g.dataDir, "tunnel", binName)
	if st, err := os.Stat(managed); err == nil && !st.IsDir() && st.Size() > 1024*1024 {
		return managed
	}
	if found, err := exec.LookPath("cloudflared"); err == nil && found != "" {
		return found
	}
	return ""
}

func (g *Manager) ensureCloudflared(ctx context.Context) (string, error) {
	if existing := g.resolveCloudflaredPath(); existing != "" {
		return existing, nil
	}

	assetURL, isTgz, binName := cloudflaredAssetURL()
	dir := filepath.Join(g.dataDir, "tunnel")
	if err := os.MkdirAll(dir, 0755); err != nil {
		return "", err
	}
	dest := filepath.Join(dir, binName)

	g.setTunnelState(func(ts *TunnelStatus) {
		ts.State = "downloading"
		ts.Stage = "Downloading official Cloudflare Tunnel client (one-time ~35 MB)…"
		ts.DownloadPct = 1
		ts.Error = ""
	})

	req, err := http.NewRequestWithContext(ctx, "GET", assetURL, nil)
	if err != nil {
		return "", err
	}
	req.Header.Set("User-Agent", "ForgeLlama-Studio/1.5.0")
	cli := &http.Client{Timeout: 5 * time.Minute}
	resp, err := cli.Do(req)
	if err != nil {
		return "", fmt.Errorf("failed to download cloudflared: %w", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return "", fmt.Errorf("cloudflared download returned HTTP %d", resp.StatusCode)
	}

	tmpPath := dest + ".download"
	_ = os.Remove(tmpPath)
	out, err := os.OpenFile(tmpPath, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0755)
	if err != nil {
		return "", err
	}

	total := resp.ContentLength
	var written int64
	buf := make([]byte, 64*1024)
	lastTick := time.Now()
	for {
		n, rerr := resp.Body.Read(buf)
		if n > 0 {
			if _, werr := out.Write(buf[:n]); werr != nil {
				out.Close()
				_ = os.Remove(tmpPath)
				return "", werr
			}
			written += int64(n)
			if total > 0 && time.Since(lastTick) >= 150*time.Millisecond {
				lastTick = time.Now()
				pct := float64(written) * 100.0 / float64(total)
				g.setTunnelState(func(ts *TunnelStatus) {
					ts.DownloadPct = pct
					ts.Stage = fmt.Sprintf("Downloading Cloudflare Tunnel client (%.1f / %.1f MB)…", float64(written)/1048576, float64(total)/1048576)
				})
			}
		}
		if rerr == io.EOF {
			break
		}
		if rerr != nil {
			out.Close()
			_ = os.Remove(tmpPath)
			return "", rerr
		}
	}
	if err := out.Close(); err != nil {
		_ = os.Remove(tmpPath)
		return "", err
	}

	if isTgz {
		g.setTunnelState(func(ts *TunnelStatus) {
			ts.DownloadPct = 98
			ts.Stage = "Extracting Cloudflare Tunnel client…"
		})
		if err := extractCloudflaredTgz(tmpPath, dest); err != nil {
			_ = os.Remove(tmpPath)
			return "", err
		}
		_ = os.Remove(tmpPath)
	} else {
		if err := os.Chmod(tmpPath, 0755); err != nil && runtime.GOOS != "windows" {
			_ = os.Remove(tmpPath)
			return "", err
		}
		_ = os.Remove(dest)
		if err := os.Rename(tmpPath, dest); err != nil {
			_ = os.Remove(tmpPath)
			return "", err
		}
	}

	g.setTunnelState(func(ts *TunnelStatus) {
		ts.BinaryInstalled = true
		ts.DownloadPct = 100
	})
	return dest, nil
}

func extractCloudflaredTgz(tgzPath, destPath string) error {
	f, err := os.Open(tgzPath)
	if err != nil {
		return err
	}
	defer f.Close()

	gz, err := gzip.NewReader(f)
	if err != nil {
		return err
	}
	defer gz.Close()

	tr := tar.NewReader(gz)
	for {
		hdr, err := tr.Next()
		if err == io.EOF {
			break
		}
		if err != nil {
			return err
		}
		if hdr.Typeflag != tar.TypeReg {
			continue
		}
		base := filepath.Base(hdr.Name)
		if base == "cloudflared" || base == "cloudflared.exe" {
			tmp := destPath + ".extract"
			out, err := os.OpenFile(tmp, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0755)
			if err != nil {
				return err
			}
			if _, err := io.Copy(out, tr); err != nil {
				out.Close()
				_ = os.Remove(tmp)
				return err
			}
			out.Close()
			_ = os.Chmod(tmp, 0755)
			_ = os.Remove(destPath)
			return os.Rename(tmp, destPath)
		}
	}
	return errors.New("cloudflared binary not found in archive")
}

// StartTunnel downloads cloudflared if missing and opens an encrypted HTTPS tunnel
// straight to the local authenticated ForgeLlama Gateway (never the Studio Admin UI).
func (g *Manager) StartTunnel() error {
	g.mu.Lock()
	if !g.cfg.Enabled {
		g.cfg.Enabled = true
		_ = g.saveLocked()
	}
	mode := g.cfg.TunnelMode
	if mode != "token" {
		mode = "quick"
	}
	token := ExtractTunnelToken(g.cfg.TunnelToken)
	customHost := normalizePublicURL(g.cfg.CustomHostname)
	if mode == "token" && token == "" {
		g.mu.Unlock()
		return errors.New("paste your Cloudflare Tunnel token first (or switch to Instant Quick Tunnel)")
	}
	g.mu.Unlock()

	// Ensure gateway listener is running before tunnel connects
	if err := g.EnsureListening(); err != nil {
		return err
	}

	g.StopTunnel()

	ctx, cancel := context.WithCancel(context.Background())
	g.tunnelMu.Lock()
	g.tunnelCancel = cancel
	g.tunnelStatus = TunnelStatus{
		State:           "starting",
		Mode:            mode,
		Stage:           "Initializing encrypted HTTPS tunnel…",
		BinaryInstalled: g.resolveCloudflaredPath() != "",
	}
	g.tunnelMu.Unlock()
	g.notifyStateChange()

	go g.runTunnelLoop(ctx, mode, token, customHost)
	return nil
}

// StopTunnel terminates any running cloudflared child process cleanly.
func (g *Manager) StopTunnel() {
	g.tunnelMu.Lock()
	cancel := g.tunnelCancel
	cmd := g.tunnelCmd
	g.tunnelCancel = nil
	g.tunnelCmd = nil
	g.tunnelStatus = TunnelStatus{
		State:           "stopped",
		Mode:            g.getTunnelMode(),
		BinaryInstalled: g.resolveCloudflaredPath() != "",
	}
	g.tunnelMu.Unlock()

	if cancel != nil {
		cancel()
	}
	if cmd != nil && cmd.Process != nil {
		_ = cmd.Process.Kill()
	}
	g.notifyStateChange()
}

func (g *Manager) runTunnelLoop(ctx context.Context, mode, token, customHost string) {
	binPath, err := g.ensureCloudflared(ctx)
	if err != nil {
		if ctx.Err() != nil {
			return
		}
		g.setTunnelState(func(ts *TunnelStatus) {
			ts.State = "error"
			ts.Stage = ""
			ts.Error = err.Error()
		})
		g.notifyStateChange()
		return
	}

	port := g.ActivePort()
	if port <= 0 {
		port = g.cfgPort()
	}

	var args []string
	var extraEnv []string
	if mode == "token" {
		args = []string{"tunnel", "--no-autoupdate", "run"}
		extraEnv = []string{"TUNNEL_TOKEN=" + token}
	} else {
		args = []string{"tunnel", "--url", fmt.Sprintf("http://127.0.0.1:%d", port), "--no-autoupdate"}
	}

	g.setTunnelState(func(ts *TunnelStatus) {
		ts.State = "starting"
		ts.Stage = "Connecting to Cloudflare global edge…"
		ts.Error = ""
		ts.BinaryInstalled = true
	})

	cmd := exec.CommandContext(ctx, binPath, args...)
	hideWindow(cmd)
	if len(extraEnv) > 0 {
		cmd.Env = append(os.Environ(), extraEnv...)
	}

	stdout, err := cmd.StdoutPipe()
	if err != nil {
		g.failTunnel(err)
		return
	}
	stderr, err := cmd.StderrPipe()
	if err != nil {
		g.failTunnel(err)
		return
	}

	if err := cmd.Start(); err != nil {
		g.failTunnel(fmt.Errorf("failed to launch cloudflared: %w", err))
		return
	}

	g.tunnelMu.Lock()
	g.tunnelCmd = cmd
	g.tunnelMu.Unlock()

	var lastLinesMu sync.Mutex
	var lastErrLine string

	scanStream := func(r io.Reader) {
		sc := bufio.NewScanner(r)
		sc.Buffer(make([]byte, 0, 16*1024), 256*1024)
		for sc.Scan() {
			line := sc.Text()
			low := strings.ToLower(line)
			if strings.Contains(low, "err") || strings.Contains(low, "failed") {
				lastLinesMu.Lock()
				lastErrLine = strings.TrimSpace(line)
				lastLinesMu.Unlock()
			}
			if mode == "quick" {
				if u := reTryCloudflare.FindString(line); u != "" {
					g.setTunnelState(func(ts *TunnelStatus) {
						ts.State = "online"
						ts.PublicURL = u
						ts.Stage = "Encrypted HTTPS tunnel active"
						ts.Error = ""
						if ts.StartedAt == "" {
							ts.StartedAt = time.Now().UTC().Format(time.RFC3339)
						}
					})
					g.notifyStateChange()
				}
			} else {
				if strings.Contains(low, "registered tunnel connection") || strings.Contains(low, "updated to new configuration") {
					g.setTunnelState(func(ts *TunnelStatus) {
						ts.State = "online"
						if customHost != "" {
							ts.PublicURL = customHost
						}
						ts.Stage = "Permanent Cloudflare Named Tunnel connected"
						ts.Error = ""
						if ts.StartedAt == "" {
							ts.StartedAt = time.Now().UTC().Format(time.RFC3339)
						}
					})
					g.notifyStateChange()
				}
			}
		}
	}

	var wg sync.WaitGroup
	wg.Add(2)
	go func() { defer wg.Done(); scanStream(stdout) }()
	go func() { defer wg.Done(); scanStream(stderr) }()

	waitErr := cmd.Wait()
	wg.Wait()

	if ctx.Err() != nil {
		// Intentional stop
		return
	}

	lastLinesMu.Lock()
	detail := lastErrLine
	lastLinesMu.Unlock()

	errText := "Cloudflare Tunnel exited unexpectedly"
	if detail != "" {
		errText = detail
	} else if waitErr != nil {
		errText = waitErr.Error()
	}

	g.setTunnelState(func(ts *TunnelStatus) {
		ts.State = "error"
		ts.PublicURL = ""
		ts.Stage = ""
		ts.Error = errText
	})
	g.notifyStateChange()
}

func (g *Manager) failTunnel(err error) {
	g.setTunnelState(func(ts *TunnelStatus) {
		ts.State = "error"
		ts.Stage = ""
		ts.Error = err.Error()
	})
	g.notifyStateChange()
}

func (g *Manager) setTunnelState(fn func(*TunnelStatus)) {
	g.tunnelMu.Lock()
	fn(&g.tunnelStatus)
	g.tunnelMu.Unlock()
}

func (g *Manager) getTunnelStatus() TunnelStatus {
	g.tunnelMu.RLock()
	ts := g.tunnelStatus
	g.tunnelMu.RUnlock()
	ts.BinaryInstalled = g.resolveCloudflaredPath() != ""
	if ts.State == "" {
		ts.State = "stopped"
	}
	if ts.Mode == "" {
		ts.Mode = g.getTunnelMode()
	}
	return ts
}

func normalizePublicURL(raw string) string {
	s := strings.TrimSpace(raw)
	if s == "" {
		return ""
	}
	s = strings.TrimRight(s, "/")
	if !strings.HasPrefix(s, "http://") && !strings.HasPrefix(s, "https://") {
		s = "https://" + s
	}
	return s
}
