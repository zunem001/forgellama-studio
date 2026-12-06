//go:build !windows

package telemetry

import "os/exec"

func hideCmdWindow(_ *exec.Cmd) {}
