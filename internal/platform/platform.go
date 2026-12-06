package platform

import (
	"fmt"
	"path/filepath"
	"runtime"
	"strings"
)

type SystemSpecs struct {
	OS            string  `json:"os"`
	Arch          string  `json:"arch"`
	CPUName       string  `json:"cpuName"`
	CPUCores      int     `json:"cpuCores"`
	CPUUtil       float64 `json:"cpuUtil"`
	RAMUsedGB     float64 `json:"ramUsedGB"`
	RAMTotalGB    float64 `json:"ramTotalGB"`
	GPUName       string  `json:"gpuName"`
	GPUBackend    string  `json:"gpuBackend"` // cuda, metal, vulkan, rocm, cpu
	GPUDriver     string  `json:"gpuDriver,omitempty"`
	CUDAMaxVer    string  `json:"cudaMaxVer,omitempty"`
	VRAMUsedMiB   int     `json:"vramUsedMiB"`
	VRAMTotalMiB  int     `json:"vramTotalMiB"`
	GPUUtil       int     `json:"gpuUtil"`
	GPUTempC      int     `json:"gpuTempC"`
	GPUPowerW     float64 `json:"gpuPowerW"`
	HasGPU        bool    `json:"hasGpu"`
	UnifiedMemory bool    `json:"unifiedMemory"`
}

type DiskSpace struct {
	Drive       string  `json:"drive"`
	FreeBytes   uint64  `json:"freeBytes"`
	TotalBytes  uint64  `json:"totalBytes"`
	DiskFreeGB  float64 `json:"diskFreeGB"`
	DiskTotalGB float64 `json:"diskTotalGB"`
}

type ProcessStats struct {
	Alive     bool
	UptimeSec int
	RAMGB     float64
	Name      string
}

type TrayCallbacks struct {
	OnOpenWindow func()
	OnOpenChat   func()
	OnStart      func()
	OnRestart    func()
	OnStop       func()
	OnExit       func()
}

type TrayController interface {
	UpdateTooltip(text string)
	Stop()
}

func ChromiumAppArgs(urlStr, profileDir string) []string {
	return []string{
		"--app=" + urlStr,
		"--window-size=1260,820",
		"--user-data-dir=" + profileDir,
		"--no-first-run",
		"--no-default-browser-check",
		"--disable-background-mode",
		"--disable-extensions",
		"--disable-features=Translate,msEdgeSidebarV2",
	}
}

func OpenAppWindow(urlStr, profileDir string) error {
	return openPlatformAppWindow(urlStr, profileDir)
}

func CleanCPUName(raw string) string {
	s := strings.TrimSpace(raw)
	if idx := strings.Index(strings.ToLower(s), " w/ radeon"); idx > 0 {
		s = s[:idx]
	}
	s = strings.ReplaceAll(s, "(R)", "")
	s = strings.ReplaceAll(s, "(TM)", "")
	s = strings.Join(strings.Fields(s), " ")
	if s == "" {
		return fmt.Sprintf("%s/%s CPU", runtime.GOOS, runtime.GOARCH)
	}
	return s
}

func ShortModelDirDrive(dir string) string {
	vol := filepath.VolumeName(dir)
	if vol != "" {
		return vol
	}
	return "/"
}
