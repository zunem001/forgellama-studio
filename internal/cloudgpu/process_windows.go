package cloudgpu

import (
	"fmt"
	"os/exec"
	"syscall"
	"unsafe"
)

var (
	kernel32  = syscall.NewLazyDLL("kernel32.dll")
	createJob = kernel32.NewProc("CreateJobObjectW")
	setJob    = kernel32.NewProc("SetInformationJobObject")
	assignJob = kernel32.NewProc("AssignProcessToJobObject")
)

type jobLimits struct {
	perProcessTime, perJobTime                                 int64
	flags                                                      uint32
	minWorkingSet, maxWorkingSet                               uintptr
	activeProcesses                                            uint32
	affinity                                                   uintptr
	priority, scheduling                                       uint32
	io                                                         [6]uint64
	processMemory, jobMemory, peakProcessMemory, peakJobMemory uintptr
}

func hideCommand(cmd *exec.Cmd) {
	cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true, CreationFlags: 0x08000000} // CREATE_NO_WINDOW
}

func startProcess(cmd *exec.Cmd) (func(), error) {
	hideCommand(cmd)
	job, _, err := createJob.Call(0, 0)
	if job == 0 {
		return nil, fmt.Errorf("create SSH job: %w", err)
	}
	closeJob := func() { _ = syscall.CloseHandle(syscall.Handle(job)) }
	limits := jobLimits{flags: 0x2000} // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
	if ok, _, e := setJob.Call(job, 9, uintptr(unsafe.Pointer(&limits)), unsafe.Sizeof(limits)); ok == 0 {
		closeJob()
		return nil, fmt.Errorf("configure SSH job: %w", e)
	}
	if err := cmd.Start(); err != nil {
		closeJob()
		return nil, err
	}
	const access = 0x0100 | 0x0001 // PROCESS_SET_QUOTA | PROCESS_TERMINATE
	child, err := syscall.OpenProcess(access, false, uint32(cmd.Process.Pid))
	if err == nil {
		if ok, _, e := assignJob.Call(job, uintptr(child)); ok == 0 {
			err = e
		}
		_ = syscall.CloseHandle(child)
	}
	if err != nil {
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		closeJob()
		return nil, fmt.Errorf("attach SSH to job: %w", err)
	}
	return closeJob, nil
}
