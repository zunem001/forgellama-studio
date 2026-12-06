//go:build windows

package platform

import (
	"runtime"
	"sync"
	"syscall"
	"time"
)

const (
	esSystemRequired = 0x00000001
	esContinuous     = 0x80000000
)

var (
	sleepMu     sync.Mutex
	sleepCh     chan bool
	sleepActive bool
)

// SetPreventSleep keeps the Windows system awake (while still allowing the
// monitor/display to turn off) when active is true. Uses a dedicated OS-locked
// thread because SetThreadExecutionState is thread-affine on Windows.
func SetPreventSleep(active bool) {
	sleepMu.Lock()
	defer sleepMu.Unlock()

	if sleepCh == nil {
		if !active {
			return
		}
		sleepCh = make(chan bool, 4)
		go sleepGuardWorker(sleepCh)
	}
	sleepActive = active
	select {
	case sleepCh <- active:
	default:
		select {
		case <-sleepCh:
		default:
		}
		sleepCh <- active
	}
}

func sleepGuardWorker(ch <-chan bool) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()

	k32 := syscall.NewLazyDLL("kernel32.dll")
	proc := k32.NewProc("SetThreadExecutionState")
	if proc.Find() != nil {
		return
	}

	apply := func(on bool) {
		if on {
			_, _, _ = proc.Call(uintptr(esContinuous | esSystemRequired))
		} else {
			_, _, _ = proc.Call(uintptr(esContinuous))
		}
	}

	on := false
	ticker := time.NewTicker(45 * time.Second)
	defer ticker.Stop()

	for {
		select {
		case next, ok := <-ch:
			if !ok {
				apply(false)
				return
			}
			on = next
			apply(on)
		case <-ticker.C:
			if on {
				apply(true)
			}
		}
	}
}
