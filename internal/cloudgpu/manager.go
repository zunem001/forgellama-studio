package cloudgpu

import (
	"context"
	"crypto/rand"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"sync"
	"time"
)

type Snapshot struct {
	Profile  Profile `json:"profile"`
	Active   bool    `json:"active"`
	Session  string  `json:"session,omitempty"`
	State    string  `json:"state"`
	Error    string  `json:"error,omitempty"`
	Model    string  `json:"model,omitempty"`
	Context  int     `json:"context,omitempty"`
	Seconds  int64   `json:"seconds"`
	Cost     float64 `json:"cost"`
	Reminder bool    `json:"reminder"`
	RetryAt  int64   `json:"retryAt,omitempty"`
}

type Manager struct {
	mu        sync.Mutex
	path      string
	client    *http.Client
	status    Snapshot
	startedAt time.Time
	session   context.Context
	cancel    context.CancelFunc
	done      chan struct{}
	closed    bool
}

func New(dataDir string) *Manager {
	m := &Manager{
		path: filepath.Join(dataDir, "cloud-gpu.json"),
		client: &http.Client{Timeout: 1500 * time.Millisecond,
			Transport:     &http.Transport{DisableKeepAlives: true},
			CheckRedirect: func(_ *http.Request, _ []*http.Request) error { return http.ErrUseLastResponse }},
		status: Snapshot{Profile: DefaultProfile(), State: "off"},
	}
	if data, err := os.ReadFile(m.path); err == nil {
		if err := json.Unmarshal(data, &m.status.Profile); err != nil {
			m.status.Profile = DefaultProfile()
		}
	}
	return m
}

func estimate(elapsed time.Duration, p Profile) (cost float64, reminder bool) {
	hours := max(0, elapsed.Hours())
	return hours * p.HourlyRate, p.ReminderHours > 0 && hours >= p.ReminderHours
}

func (m *Manager) Status() Snapshot {
	m.mu.Lock()
	defer m.mu.Unlock()
	s := m.status
	if !m.startedAt.IsZero() {
		elapsed := time.Since(m.startedAt)
		s.Seconds = int64(elapsed.Seconds())
		s.Cost, s.Reminder = estimate(elapsed, s.Profile)
	}
	return s
}

// Backend returns no port for a selected tunnel that is not ready.
func (m *Manager) Backend() (selected bool, port int, model string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	s := m.status
	if s.State == "ready" {
		port = s.Profile.LocalPort
	}
	return s.Active, port, s.Model
}

// ChatTarget binds a browser request to the tunnel it selected.
func (m *Manager) ChatTarget(session string) (int, context.Context) {
	m.mu.Lock()
	defer m.mu.Unlock()
	s := m.status
	if !s.Active || s.State != "ready" || session == "" || s.Session != session {
		return 0, nil
	}
	return s.Profile.LocalPort, m.session
}

func (m *Manager) Select(cloud bool) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.status.Active = cloud
}

func (m *Manager) Connect(profile Profile, reserved ...int) error {
	if err := profile.validate(); err != nil {
		return err
	}
	for _, port := range reserved {
		if port == profile.LocalPort {
			return errors.New("Choose a local port separate from Studio, the local server, and the API gateway.")
		}
	}
	if info, err := os.Stat(profile.KeyPath); err != nil || !info.Mode().IsRegular() {
		return errors.New("The private key file was not found. Create a key or choose an existing key.")
	}
	ssh, err := exec.LookPath("ssh")
	if err != nil {
		return errors.New("Install the OpenSSH client to connect.")
	}

	m.mu.Lock()
	defer m.mu.Unlock()
	if m.closed {
		return errors.New("Studio is shutting down.")
	}
	if m.done != nil {
		return errors.New("Disconnect the current Cloud GPU session first.")
	}
	raw, err := json.MarshalIndent(profile, "", "  ")
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(m.path), 0755); err != nil {
		return err
	}
	if err := os.WriteFile(m.path+".tmp", raw, 0600); err != nil {
		return err
	}
	if err := os.Rename(m.path+".tmp", m.path); err != nil {
		return err
	}

	ctx, cancel := context.WithCancel(context.Background())
	m.session = ctx
	m.cancel, m.done = cancel, make(chan struct{})
	m.status = Snapshot{Profile: profile, Active: true, Session: rand.Text(), State: "connecting"}
	m.startedAt = time.Now()
	go m.run(ctx, ssh, profile, m.done)
	return nil
}

func (m *Manager) disconnect(closeApp bool) {
	m.mu.Lock()
	m.closed = m.closed || closeApp
	done := m.done
	if done != nil {
		m.status.State = "disconnecting"
		m.cancel()
	}
	m.mu.Unlock()
	if done != nil {
		<-done
	}
}

func (m *Manager) Disconnect() { m.disconnect(false) }
func (m *Manager) Close()      { m.disconnect(true) }

func (m *Manager) update(ctx context.Context, state, reason, model string, nc int, retryAt int64) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if ctx.Err() != nil {
		return
	}
	m.status.State, m.status.Error, m.status.RetryAt = state, reason, retryAt
	m.status.Model, m.status.Context = model, nc
}

func (m *Manager) run(ctx context.Context, ssh string, p Profile, done chan struct{}) {
	defer func() {
		m.mu.Lock()
		defer m.mu.Unlock()
		m.status = Snapshot{Profile: p, Active: m.status.Active, State: "off"}
		m.startedAt = time.Time{}
		m.session = nil
		m.done, m.cancel = nil, nil
		close(done)
	}()
	delay := 2 * time.Second
	for ctx.Err() == nil {
		m.update(ctx, "connecting", "", "", 0, 0)
		ready, reason := m.attempt(ctx, ssh, p)
		if ctx.Err() != nil {
			return
		}
		if ready {
			delay = 2 * time.Second
		}
		m.update(ctx, "error", reason, "", 0, time.Now().Add(delay).Unix())
		timer := time.NewTimer(delay)
		select {
		case <-ctx.Done():
			timer.Stop()
			return
		case <-timer.C:
			delay = min(delay*2, 60*time.Second)
		}
	}
}

type sshLog struct {
	mu   sync.Mutex
	tail string
}

func (b *sshLog) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.tail += string(p)
	if len(b.tail) > 8192 {
		b.tail = b.tail[len(b.tail)-8192:]
	}
	return len(p), nil
}
func (b *sshLog) reason() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return sshError(b.tail)
}

func (m *Manager) attempt(ctx context.Context, ssh string, p Profile) (ready bool, reason string) {
	address := fmt.Sprintf("127.0.0.1:%d", p.LocalPort)
	check, err := net.Listen("tcp4", address)
	if err != nil {
		return false, sshError(err.Error())
	}
	_ = check.Close()

	stderr := &sshLog{}
	cmd := exec.Command(ssh, sshArgs(p, filepath.Join(filepath.Dir(m.path), "cloud-known-hosts"))...)
	cmd.Stderr = stderr
	stop, err := startProcess(cmd)
	if err != nil {
		return false, "Could not start the SSH tunnel. Check your OpenSSH installation."
	}
	exited := make(chan struct{})
	go func() { _ = cmd.Wait(); close(exited) }()
	defer func() { stop(); <-exited }()

	probeCtx, endProbe := context.WithTimeout(ctx, 30*time.Second)
	defer endProbe()
	poll := time.NewTicker(2 * time.Second)
	defer poll.Stop()
	base := "http://" + address
	for {
		select {
		case <-exited:
			return ready, stderr.reason()
		case <-ctx.Done():
			return ready, ""
		case <-probeCtx.Done():
			detail := stderr.reason()
			if detail != sshError("") {
				return ready, detail
			}
			return ready, "llama-server did not answer in 30 seconds. Check the instance and remote port."
		case <-poll.C:
			model, nc := m.probe(probeCtx, base, p.Alias)
			select {
			case <-exited:
				return ready, stderr.reason()
			default:
			}
			if model == "" {
				continue
			}
			m.update(ctx, "ready", "", model, nc, 0)
			return true, m.monitor(ctx, exited, stderr, base)
		}
	}
}

func (m *Manager) monitor(ctx context.Context, exited <-chan struct{}, stderr *sshLog, base string) string {
	poll := time.NewTicker(5 * time.Second)
	defer poll.Stop()
	failures := 0
	for {
		select {
		case <-ctx.Done():
			return ""
		case <-exited:
			return stderr.reason()
		case <-poll.C:
			var response modelList
			if m.getJSON(ctx, base+"/v1/models", &response) == nil && len(response.Data) > 0 {
				failures = 0
				continue
			}
			failures++
			if failures >= 2 {
				return "The cloud model stopped responding. Check the instance and remote port."
			}
		}
	}
}

type modelList struct {
	Data []struct {
		ID      string `json:"id"`
		Context int    `json:"n_ctx"`
		Meta    struct {
			Context int `json:"n_ctx"`
		} `json:"meta"`
	} `json:"data"`
}

func (m *Manager) probe(ctx context.Context, base, alias string) (string, int) {
	var models modelList
	if m.getJSON(ctx, base+"/v1/models", &models) != nil || len(models.Data) == 0 {
		return "", 0
	}
	model := models.Data[0]
	for _, item := range models.Data {
		if alias != "" && item.ID == alias {
			model = item
			break
		}
	}
	n := max(model.Context, model.Meta.Context)
	if n <= 0 {
		var props struct {
			Defaults struct {
				Context int `json:"n_ctx"`
			} `json:"default_generation_settings"`
		}
		if m.getJSON(ctx, base+"/props", &props) == nil {
			n = max(0, props.Defaults.Context)
		}
	}
	return model.ID, n
}

func (m *Manager) getJSON(ctx context.Context, url string, dst any) error {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, url, nil)
	if err != nil {
		return err
	}
	r, err := m.client.Do(req)
	if err != nil {
		return err
	}
	defer r.Body.Close()
	if r.StatusCode != http.StatusOK {
		return fmt.Errorf("HTTP %d", r.StatusCode)
	}
	return json.NewDecoder(io.LimitReader(r.Body, 1<<20)).Decode(dst)
}
