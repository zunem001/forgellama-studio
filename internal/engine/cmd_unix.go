//go:build !windows

package engine

import "os/exec"

func hideCmdWindow(_ *exec.Cmd) {}
