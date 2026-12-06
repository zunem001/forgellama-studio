//go:build linux

package platform

import (
	"os/exec"
	"sync"
)

var (
	sleepMu  sync.Mutex
	sleepCmd *exec.Cmd
)

// SetPreventSleep uses systemd-inhibit when available on Linux hosts to prevent
// idle system sleep while the Personal AI Cloud Gateway is active.
func SetPreventSleep(active bool) {
	sleepMu.Lock()
	defer sleepMu.Unlock()

	if !active {
		if sleepCmd != nil && sleepCmd.Process != nil {
			_ = sleepCmd.Process.Kill()
			_ = sleepCmd.Wait()
		}
		sleepCmd = nil
		return
	}
	if sleepCmd != nil {
		return
	}
	bin, err := exec.LookPath("systemd-inhibit")
	if err != nil {
		return
	}
	cmd := exec.Command(bin,
		"--what=idle:sleep",
		"--who=ForgeLlama Studio",
		"--why=Personal AI Cloud Gateway active",
		"sleep", "infinity",
	)
	if err := cmd.Start(); err == nil {
		sleepCmd = cmd
	}
}
