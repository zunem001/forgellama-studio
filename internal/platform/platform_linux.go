//go:build linux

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
	prevIdle      uint64
	prevTotal     uint64
	hasCPUSample  bool
)

func GetCPUName() string {
	cpuMu.Lock()
	if cachedCPUName != "" {
		v := cachedCPUName
		cpuMu.Unlock()
		return v
	}
	cpuMu.Unlock()
	name := ""
	if raw, err := os.ReadFile("/proc/cpuinfo"); err == nil {
		for _, line := range strings.Split(string(raw), "\n") {
			if strings.HasPrefix(line, "model name") || strings.HasPrefix(line, "Model") {
				parts := strings.SplitN(line, ":", 2)
				if len(parts) == 2 {
					name = strings.TrimSpace(parts[1])
					break
				}
			}
		}
	}
	clean := CleanCPUName(name)
	cpuMu.Lock()
	cachedCPUName = clean
	cpuMu.Unlock()
	return clean
}

func GetCPUPercent() float64 {
	raw, err := os.ReadFile("/proc/stat")
	if err != nil {
		return 0
	}
	firstLine := strings.SplitN(string(raw), "\n", 2)[0]
	fields := strings.Fields(firstLine)
	if len(fields) < 5 || fields[0] != "cpu" {
		return 0
	}
	var total, idle uint64
	for i := 1; i < len(fields); i++ {
		v, _ := strconv.ParseUint(fields[i], 10, 64)
		total += v
		if i == 4 || i == 5 {
			idle += v
		}
	}
	cpuMu.Lock()
	defer cpuMu.Unlock()
	if !hasCPUSample {
		prevIdle, prevTotal = idle, total
		hasCPUSample = true
		return 0
	}
	dTotal := total - prevTotal
	dIdle := idle - prevIdle
	prevIdle, prevTotal = idle, total
	if dTotal == 0 {
		return 0
	}
	var dBusy uint64
	if dTotal > dIdle {
		dBusy = dTotal - dIdle
	}
	pct := (100.0 * float64(dBusy)) / float64(dTotal)
	if pct < 0 {
		pct = 0
	}
	if pct > 100 {
		pct = 100
	}
	return math.Round(pct*10) / 10
}

func GetMemoryGB() (usedGB, totalGB float64) {
	raw, err := os.ReadFile("/proc/meminfo")
	if err != nil {
		return 0, 0
	}
	var memTotalKB, memAvailKB uint64
	for _, line := range strings.Split(string(raw), "\n") {
		fields := strings.Fields(line)
		if len(fields) < 2 {
			continue
		}
		if fields[0] == "MemTotal:" {
			memTotalKB, _ = strconv.ParseUint(fields[1], 10, 64)
		} else if fields[0] == "MemAvailable:" {
			memAvailKB, _ = strconv.ParseUint(fields[1], 10, 64)
		}
	}
	if memTotalKB == 0 {
		return 0, 0
	}
	totalGB = math.Round((float64(memTotalKB)/1048576.0)*100) / 100
	var usedKB uint64
	if memTotalKB > memAvailKB {
		usedKB = memTotalKB - memAvailKB
	}
	usedGB = math.Round((float64(usedKB)/1048576.0)*100) / 100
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
	hexPort := fmt.Sprintf(":%04X", port)
	var targetInode string
	for _, procFile := range []string{"/proc/net/tcp", "/proc/net/tcp6"} {
		raw, err := os.ReadFile(procFile)
		if err != nil {
			continue
		}
		for i, line := range strings.Split(string(raw), "\n") {
			if i == 0 {
				continue
			}
			fields := strings.Fields(line)
			if len(fields) < 10 {
				continue
			}
			// State 0A == TCP_LISTEN
			if fields[3] == "0A" && strings.HasSuffix(strings.ToUpper(fields[1]), hexPort) {
				targetInode = fields[9]
				break
			}
		}
		if targetInode != "" {
			break
		}
	}
	if targetInode != "" {
		needle := "socket:[" + targetInode + "]"
		if entries, err := os.ReadDir("/proc"); err == nil {
			for _, e := range entries {
				if !e.IsDir() {
					continue
				}
				pid, err := strconv.Atoi(e.Name())
				if err != nil {
					continue
				}
				fdDir := filepath.Join("/proc", e.Name(), "fd")
				fds, err := os.ReadDir(fdDir)
				if err != nil {
					continue
				}
				for _, fd := range fds {
					if link, err := os.Readlink(filepath.Join(fdDir, fd.Name())); err == nil && link == needle {
						return pid
					}
				}
			}
		}
	}
	return 0
}

func GetProcessStats(pid int) ProcessStats {
	if pid <= 0 {
		return ProcessStats{}
	}
	statBytes, err := os.ReadFile(fmt.Sprintf("/proc/%d/stat", pid))
	if err != nil {
		return ProcessStats{}
	}
	ps := ProcessStats{Alive: true}
	raw := string(statBytes)
	if lp := strings.IndexByte(raw, '('); lp >= 0 {
		if rp := strings.LastIndexByte(raw, ')'); rp > lp {
			ps.Name = raw[lp+1 : rp]
			rest := strings.Fields(raw[rp+2:])
			// rest[19] is starttime in clock ticks (field 22 overall)
			if len(rest) > 20 {
				if startTicks, err := strconv.ParseFloat(rest[19], 64); err == nil {
					if upBytes, err := os.ReadFile("/proc/uptime"); err == nil {
						upFields := strings.Fields(string(upBytes))
						if len(upFields) > 0 {
							if sysUp, err := strconv.ParseFloat(upFields[0], 64); err == nil {
								sec := int(sysUp - (startTicks / 100.0))
								if sec < 0 {
									sec = 0
								}
								ps.UptimeSec = sec
							}
						}
					}
				}
			}
		}
	}
	if statm, err := os.ReadFile(fmt.Sprintf("/proc/%d/statm", pid)); err == nil {
		fields := strings.Fields(string(statm))
		if len(fields) >= 2 {
			if rssPages, err := strconv.ParseFloat(fields[1], 64); err == nil {
				rssBytes := rssPages * float64(os.Getpagesize())
				ps.RAMGB = math.Round((rssBytes/1073741824.0)*100) / 100
			}
		}
	}
	return ps
}

func GetProcessCommandLine(pid int) string {
	if pid <= 0 {
		return ""
	}
	raw, err := os.ReadFile(fmt.Sprintf("/proc/%d/cmdline", pid))
	if err != nil {
		return ""
	}
	return strings.TrimSpace(strings.ReplaceAll(string(raw), "\x00", " "))
}

func GetProcessName(pid int) string {
	return GetProcessStats(pid).Name
}

func readLinuxDeviceModel() string {
	raw, err := os.ReadFile("/proc/device-tree/model")
	if err != nil {
		return ""
	}
	return strings.TrimSpace(strings.ReplaceAll(string(raw), "\x00", ""))
}

func DetectFallbackGPU() (name string, vramMiB int, backend string) {
	if runtime.GOARCH == "arm64" {
		cpu := GetCPUName()
		model := readLinuxDeviceModel()
		if IsSnapdragonHardware(cpu, model) {
			_, totGB := GetMemoryGB()
			vram := int(math.Round(totGB * 1024 * 0.65))
			return "Qualcomm Adreno GPU (Unified)", vram, "opencl"
		}
	}
	matches, _ := filepath.Glob("/sys/class/drm/card*/device/mem_info_vram_total")
	for _, m := range matches {
		if raw, err := os.ReadFile(m); err == nil {
			if bytesVal, err := strconv.ParseUint(strings.TrimSpace(string(raw)), 10, 64); err == nil && bytesVal > 0 {
				return "AMD / Vulkan GPU", int(bytesVal / 1048576), "vulkan"
			}
		}
	}
	return "", 0, "cpu"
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
	ld := filepath.Dir(exePath)
	if existing := os.Getenv("LD_LIBRARY_PATH"); existing != "" {
		ld = ld + ":" + existing
	}
	cmd.Env = append(os.Environ(),
		"NO_COLOR=1",
		"LLAMA_ARG_LOG_COLORS=off",
		"LLAMA_ARG_ENDPOINT_METRICS=1",
		"LD_LIBRARY_PATH="+ld,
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
	for _, bin := range []string{"google-chrome", "chromium", "chromium-browser", "brave-browser", "microsoft-edge"} {
		if p, err := exec.LookPath(bin); err == nil {
			return p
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
	return exec.Command("xdg-open", u).Start()
}

func OpenFolder(dir string) error {
	return exec.Command("xdg-open", dir).Start()
}

func CreateDesktopShortcut(_, _ string) (string, error) {
	return "", fmt.Errorf("use install.sh on Linux to register the desktop launcher entry")
}

func BaseSystemSpecs() SystemSpecs {
	used, tot := GetMemoryGB()
	cpu := GetCPUName()
	model := readLinuxDeviceModel()
	silicon := "x86_64"
	if runtime.GOARCH == "arm64" {
		silicon = "Linux ARM64"
	}
	sp := SystemSpecs{
		OS:          runtime.GOOS,
		Arch:        runtime.GOARCH,
		CPUName:     cpu,
		CPUCores:    runtime.NumCPU(),
		CPUUtil:     GetCPUPercent(),
		RAMUsedGB:   used,
		RAMTotalGB:  tot,
		GPUBackend:  "cpu",
		GPUTempC:    -1,
		GPUPowerW:   -1,
		SiliconArch: silicon,
	}
	if runtime.GOARCH == "arm64" {
		if IsNvidiaSparkHardware(cpu, model, runtime.GOARCH) {
			sp.SiliconArch = "NVIDIA Spark ARM64"
		} else if IsSnapdragonHardware(cpu, model) && tot > 0 {
			sp.SiliconArch = "Snapdragon ARM64"
			sp.HasGPU = true
			sp.UnifiedMemory = true
			sp.GPUBackend = "opencl"
			sp.GPUName = "Qualcomm Adreno GPU (Unified)"
			sp.VRAMTotalMiB = int(math.Round(tot * 1024 * 0.65))
			sp.VRAMUsedMiB = int(math.Round(used * 1024 * 0.65))
		}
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
