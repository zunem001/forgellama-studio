//go:build darwin

package platform

import (
	"os"
	"os/exec"
	"strconv"
	"sync"
)

var (
	sleepMu  sync.Mutex
	sleepCmd *exec.Cmd
)

// SetPreventSleep uses macOS caffeinate -i (idle sleep prevention while display
// may still dim/sleep) tied to this process lifetime (-w).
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
	bin, err := exec.LookPath("caffeinate")
	if err != nil {
		return
	}
	cmd := exec.Command(bin, "-i", "-w", strconv.Itoa(os.Getpid()))
	if err := cmd.Start(); err == nil {
		sleepCmd = cmd
	}
}
