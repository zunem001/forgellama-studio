package cloudgpu

import (
	"context"
	"strings"
	"testing"
	"time"
)

func TestChatTargetRejectsAnOldOrInactiveSession(t *testing.T) {
	m := New(t.TempDir())
	m.session = context.Background()
	m.status = Snapshot{Profile: DefaultProfile(), Active: true, State: "ready", Session: "current"}
	for _, id := range []string{"", "old"} {
		if port, ctx := m.ChatTarget(id); port != 0 || ctx != nil {
			t.Errorf("accepted session %q", id)
		}
	}
	if port, ctx := m.ChatTarget("current"); port != DefaultLocalPort || ctx != m.session {
		t.Fatal("current session did not resolve to the tunnel")
	}
	m.Select(false)
	if port, ctx := m.ChatTarget("current"); port != 0 || ctx != nil {
		t.Fatal("accepted a tunnel that was no longer selected")
	}
}

func TestParseSSHCommand(t *testing.T) {
	for _, tc := range []struct {
		raw, host, user string
		port            int
	}{
		{"ssh -p 41134 root@1.2.3.4 -L 8080:localhost:8080", "1.2.3.4", "root", 41134},
		{`ssh -i "C:\Users\Me\path with spaces\key" -p42222 ubuntu@[2001:db8::1]`, "2001:db8::1", "ubuntu", 42222},
		{`ssh -o "ProxyCommand=print something" -l gpu ssh.example.com echo hello`, "ssh.example.com", "gpu", 22},
		{"ssh gpu.example.com -p 2222", "gpu.example.com", "root", 2222},
	} {
		p, err := ParseSSHCommand(tc.raw)
		if err != nil || p.Host != tc.host || p.User != tc.user || p.SSHPort != tc.port {
			t.Errorf("%q => %+v, %v", tc.raw, p, err)
		}
		if p.LocalPort != 9932 || p.RemotePort != 18080 {
			t.Errorf("wrong default ports: %+v", p)
		}
	}
	for _, raw := range []string{"scp root@host", "ssh -p", "ssh -p 0 root@host", "ssh -p 65536 root@host", "ssh root@'host", "ssh root@bad;host", "ssh root@"} {
		if _, err := ParseSSHCommand(raw); err == nil {
			t.Errorf("%q should fail", raw)
		}
	}
}

func TestSSHError(t *testing.T) {
	for _, tc := range []struct{ stderr, want string }{
		{"root@host: Permission denied (publickey).", "Add the public key"},
		{"bind [127.0.0.1]:9932: Address already in use", "local port is taken"},
		{"listen tcp4 127.0.0.1:9932: bind: Only one usage of each socket address (protocol/network address/port) is normally permitted.", "local port is taken"},
		{"ssh: connect to host: Connection timed out", "may be stopped"},
		{"channel 2: open failed: connect failed: Connection refused", "may be stopped"},
		{"WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!", "verify the host key"},
		{"ssh: Could not resolve hostname host", "find this host"},
		{"ssh: connection reset", "tunnel closed"},
	} {
		if msg := sshError(tc.stderr); !strings.Contains(msg, tc.want) {
			t.Errorf("%q => %q", tc.stderr, msg)
		}
	}
}

func TestEstimate(t *testing.T) {
	for _, tc := range []struct {
		elapsed               time.Duration
		rate, threshold, want float64
		remind                bool
	}{
		{90 * time.Minute, 2, 2, 3, false},
		{2 * time.Hour, .75, 2, 1.5, true},
		{30 * time.Minute, .50, .5, .25, true},
		{5 * time.Hour, 0, 0, 0, false},
		{-time.Minute, 3, 1, 0, false},
	} {
		cost, reminder := estimate(tc.elapsed, Profile{HourlyRate: tc.rate, ReminderHours: tc.threshold})
		if cost != tc.want || reminder != tc.remind {
			t.Errorf("estimate(%s, %v) = %v, %v", tc.elapsed, tc.rate, cost, reminder)
		}
	}
}
