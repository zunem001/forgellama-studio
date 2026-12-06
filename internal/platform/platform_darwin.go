//go:build darwin

package platform

import (
	"fmt"
	"math"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"syscall"
)

type noopTray struct{}

func (noopTray) UpdateTooltip(string) {}
func (noopTray) Stop()                {}

func StartTray(_ string, _ TrayCallbacks) TrayController { return noopTray{} }

func EnsureWakeProtocol(_ string) {}

var (
	cpuMu         sync.Mutex
	cachedCPUName string
)

func GetCPUName() string {
	cpuMu.Lock()
	if cachedCPUName != "" {
		v := cachedCPUName
		cpuMu.Unlock()
		return v
	}
	cpuMu.Unlock()
	out, err := exec.Command("sysctl", "-n", "machdep.cpu.brand_string").Output()
	name := ""
	if err == nil {
		name = strings.TrimSpace(string(out))
	}
	if name == "" && runtime.GOARCH == "arm64" {
		name = "Apple Silicon"
	}
	clean := CleanCPUName(name)
	cpuMu.Lock()
	cachedCPUName = clean
	cpuMu.Unlock()
	return clean
}

func GetCPUPercent() float64 {
	out, err := exec.Command("ps", "-A", "-o", "%cpu").Output()
	if err != nil {
		return 0
	}
	total := 0.0
	for _, line := range strings.Split(string(out), "\n") {
		if v, err := strconv.ParseFloat(strings.TrimSpace(line), 64); err == nil {
			total += v
		}
	}
	pct := total / float64(runtime.NumCPU())
	if pct < 0 {
		pct = 0
	}
	if pct > 100 {
		pct = 100
	}
	return math.Round(pct*10) / 10
}

func GetMemoryGB() (usedGB, totalGB float64) {
	out, err := exec.Command("sysctl", "-n", "hw.memsize").Output()
	if err != nil {
		return 0, 0
	}
	totBytes, err := strconv.ParseUint(strings.TrimSpace(string(out)), 10, 64)
	if err != nil || totBytes == 0 {
		return 0, 0
	}
	totalGB = math.Round((float64(totBytes)/1073741824.0)*100) / 100

	vmOut, err := exec.Command("vm_stat").Output()
	if err != nil {
		return totalGB * 0.4, totalGB
	}
	pageSize := uint64(4096)
	var active, wired, compressed uint64
	for _, line := range strings.Split(string(vmOut), "\n") {
		if strings.Contains(line, "page size of") {
			fields := strings.Fields(line)
			for i, f := range fields {
				if f == "of" && i+1 < len(fields) {
					if ps, err := strconv.ParseUint(fields[i+1], 10, 64); err == nil && ps > 0 {
						pageSize = ps
					}
				}
			}
			continue
		}
		parsePages := func(prefix string) (uint64, bool) {
			if !strings.HasPrefix(line, prefix) {
				return 0, false
			}
			valStr := strings.TrimSuffix(strings.TrimSpace(strings.TrimPrefix(line, prefix)), ".")
			v, err := strconv.ParseUint(valStr, 10, 64)
			return v, err == nil
		}
		if v, ok := parsePages("Pages active:"); ok {
			active = v
		} else if v, ok := parsePages("Pages wired down:"); ok {
			wired = v
		} else if v, ok := parsePages("Pages occupied by compressor:"); ok {
			compressed = v
		}
	}
	usedBytes := (active + wired + compressed) * pageSize
	if usedBytes > totBytes {
		usedBytes = totBytes
	}
	usedGB = math.Round((float64(usedBytes)/1073741824.0)*100) / 100
	return usedGB, totalGB
}

func GetDiskSpace(dir string) DiskSpace {
	p := dir
	if p == "" {
		p = "/"
	}
	var st syscall.Statfs_t
	if err := syscall.Statfs(p, &st); err != nil {
		return DiskSpace{Drive: "/"}
	}
	free := st.Bavail * uint64(st.Bsize)
	tot := st.Blocks * uint64(st.Bsize)
	return DiskSpace{
		Drive:       "/",
		FreeBytes:   free,
		TotalBytes:  tot,
		DiskFreeGB:  math.Round((float64(free)/1073741824.0)*100) / 100,
		DiskTotalGB: math.Round((float64(tot)/1073741824.0)*100) / 100,
	}
}

func GetTCPPortPID(port int) int {
	out, err := exec.Command("lsof", "-nP", fmt.Sprintf("-iTCP:%d", port), "-sTCP:LISTEN", "-t").Output()
	if err != nil {
		return 0
	}
	lines := strings.Fields(string(out))
	if len(lines) == 0 {
		return 0
	}
	pid, _ := strconv.Atoi(lines[0])
	return pid
}

func GetProcessStats(pid int) ProcessStats {
	if pid <= 0 {
		return ProcessStats{}
	}
	out, err := exec.Command("ps", "-o", "etimes=,rss=,comm=", "-p", strconv.Itoa(pid)).Output()
	if err != nil {
		return ProcessStats{}
	}
	fields := strings.Fields(strings.TrimSpace(string(out)))
	if len(fields) < 2 {
		return ProcessStats{}
	}
	up, _ := strconv.Atoi(fields[0])
	rssKB, _ := strconv.ParseFloat(fields[1], 64)
	name := ""
	if len(fields) >= 3 {
		name = filepath.Base(fields[2])
	}
	return ProcessStats{
		Alive:     true,
		UptimeSec: up,
		RAMGB:     math.Round((rssKB/1048576.0)*100) / 100,
		Name:      name,
	}
}

func GetProcessCommandLine(pid int) string {
	if pid <= 0 {
		return ""
	}
	out, err := exec.Command("ps", "-o", "args=", "-p", strconv.Itoa(pid)).Output()
	if err != nil {
		return ""
	}
	return strings.TrimSpace(string(out))
}

func GetProcessName(pid int) string {
	return GetProcessStats(pid).Name
}

func DetectFallbackGPU() (name string, vramMiB int, backend string) {
	if runtime.GOARCH == "arm64" {
		_, totGB := GetMemoryGB()
		// Apple Silicon Metal exposes ~75% of Unified Memory directly to GPU
		vram := int(math.Round(totGB * 1024 * 0.75))
		return GetCPUName() + " (Metal Unified)", vram, "metal"
	}
	return "macOS GPU (Metal)", 0, "metal"
}

func StartLoggedProcess(exePath, args, workDir, logPath string) (int, error) {
	if err := os.MkdirAll(filepath.Dir(logPath), 0755); err != nil {
		return 0, err
	}
	logFile, err := os.OpenFile(logPath, os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0644)
	if err != nil {
		return 0, err
	}
	defer logFile.Close()

	argv := splitCommandArgs(args)
	cmd := exec.Command(exePath, argv...)
	cmd.Dir = workDir
	cmd.Stdout = logFile
	cmd.Stderr = logFile
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	dyld := filepath.Dir(exePath)
	if existing := os.Getenv("DYLD_LIBRARY_PATH"); existing != "" {
		dyld = dyld + ":" + existing
	}
	cmd.Env = append(os.Environ(),
		"NO_COLOR=1",
		"LLAMA_ARG_LOG_COLORS=off",
		"LLAMA_ARG_ENDPOINT_METRICS=1",
		"DYLD_LIBRARY_PATH="+dyld,
	)
	if err := cmd.Start(); err != nil {
		return 0, err
	}
	pid := cmd.Process.Pid
	_ = cmd.Process.Release()
	return pid, nil
}

func StopPID(pid int) error {
	if pid <= 0 {
		return nil
	}
	return syscall.Kill(pid, syscall.SIGTERM)
}

func FindChromiumBrowser() string {
	cands := []string{
		"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
		"/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
		"/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
		"/Applications/Chromium.app/Contents/MacOS/Chromium",
	}
	for _, c := range cands {
		if st, err := os.Stat(c); err == nil && !st.IsDir() {
			return c
		}
	}
	return ""
}

func CurrentDesktopName() string { return "" }

func ShowErrorDialog(title, msg string) {
	fmt.Fprintf(os.Stderr, "%s: %s\n", title, msg)
}

func openPlatformAppWindow(urlStr, profileDir string) error {
	_ = os.MkdirAll(profileDir, 0755)
	if browser := FindChromiumBrowser(); browser != "" {
		cmd := exec.Command(browser, ChromiumAppArgs(urlStr, profileDir)...)
		if err := cmd.Start(); err == nil {
			return nil
		}
	}
	return OpenURL(urlStr)
}

func OpenURL(u string) error {
	return exec.Command("open", u).Start()
}

func OpenFolder(dir string) error {
	return exec.Command("open", dir).Start()
}

func CreateDesktopShortcut(_, _ string) (string, error) {
	return "", fmt.Errorf("on macOS, drag ForgeLlama Studio.app into /Applications or your Dock")
}

func BaseSystemSpecs() SystemSpecs {
	used, tot := GetMemoryGB()
	silicon := "Intel x64"
	if runtime.GOARCH == "arm64" {
		silicon = "Apple Silicon"
	}
	sp := SystemSpecs{
		OS:          runtime.GOOS,
		Arch:        runtime.GOARCH,
		CPUName:     GetCPUName(),
		CPUCores:    runtime.NumCPU(),
		CPUUtil:     GetCPUPercent(),
		RAMUsedGB:   used,
		RAMTotalGB:  tot,
		GPUBackend:  "metal",
		GPUTempC:    -1,
		GPUPowerW:   -1,
		SiliconArch: silicon,
	}
	if runtime.GOARCH == "arm64" && tot > 0 {
		sp.HasGPU = true
		sp.UnifiedMemory = true
		sp.GPUName = sp.CPUName + " (Metal)"
		sp.VRAMTotalMiB = int(math.Round(tot * 1024 * 0.75))
		sp.VRAMUsedMiB = int(math.Round(used * 1024 * 0.75))
	}
	return sp
}

func splitCommandArgs(s string) []string {
	var args []string
	var cur strings.Builder
	inQuote := rune(0)
	for _, r := range s {
		switch {
		case inQuote != 0:
			if r == inQuote {
				inQuote = 0
			} else {
				cur.WriteRune(r)
			}
		case r == '"' || r == '\'':
			inQuote = r
		case r == ' ' || r == '\t' || r == '\n' || r == '\r':
			if cur.Len() > 0 {
				args = append(args, cur.String())
				cur.Reset()
			}
		default:
			cur.WriteRune(r)
		}
	}
	if cur.Len() > 0 {
		args = append(args, cur.String())
	}
	return args
}
