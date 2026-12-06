//go:build windows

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
	"time"
	"unsafe"
)

var (
	modKernel32 = syscall.NewLazyDLL("kernel32.dll")
	modIphlpapi = syscall.NewLazyDLL("iphlpapi.dll")
	modPsapi    = syscall.NewLazyDLL("psapi.dll")
	modAdvapi32 = syscall.NewLazyDLL("advapi32.dll")
	modShell32  = syscall.NewLazyDLL("shell32.dll")

	procGlobalMemoryStatusEx      = modKernel32.NewProc("GlobalMemoryStatusEx")
	procGetSystemTimes            = modKernel32.NewProc("GetSystemTimes")
	procGetDiskFreeSpaceExW       = modKernel32.NewProc("GetDiskFreeSpaceExW")
	procQueryFullProcessImageName = modKernel32.NewProc("QueryFullProcessImageNameW")
	procGetCurrentThreadId        = modKernel32.NewProc("GetCurrentThreadId")
	procGetExtendedTcpTable       = modIphlpapi.NewProc("GetExtendedTcpTable")
	procGetProcessMemoryInfo      = modPsapi.NewProc("GetProcessMemoryInfo")
	procRegOpenKeyExW             = modAdvapi32.NewProc("RegOpenKeyExW")
	procRegCreateKeyExW           = modAdvapi32.NewProc("RegCreateKeyExW")
	procRegSetValueExW            = modAdvapi32.NewProc("RegSetValueExW")
	procRegQueryValueExW          = modAdvapi32.NewProc("RegQueryValueExW")
	procRegCloseKey               = modAdvapi32.NewProc("RegCloseKey")
	procShellExecuteW             = modShell32.NewProc("ShellExecuteW")
	procGetThreadDesktop          = modUser32.NewProc("GetThreadDesktop")
	procGetUserObjectInformationW = modUser32.NewProc("GetUserObjectInformationW")
	procEnumWindows               = modUser32.NewProc("EnumWindows")
	procGetWindowThreadProcessId  = modUser32.NewProc("GetWindowThreadProcessId")
	procIsWindowVisible           = modUser32.NewProc("IsWindowVisible")
	procIsIconic                  = modUser32.NewProc("IsIconic")
	procShowWindow                = modUser32.NewProc("ShowWindow")
	procBringWindowToTop          = modUser32.NewProc("BringWindowToTop")
	procGetWindowTextW            = modUser32.NewProc("GetWindowTextW")
	procGetClassNameW             = modUser32.NewProc("GetClassNameW")
	procGetWindowRect             = modUser32.NewProc("GetWindowRect")
	procMessageBoxW               = modUser32.NewProc("MessageBoxW")
)

type memoryStatusEx struct {
	Length               uint32
	MemoryLoad           uint32
	TotalPhys            uint64
	AvailPhys            uint64
	TotalPageFile        uint64
	AvailPageFile        uint64
	TotalVirtual         uint64
	AvailVirtual         uint64
	AvailExtendedVirtual uint64
}

type mibTcpRowOwnerPid struct {
	State      uint32
	LocalAddr  uint32
	LocalPort  uint32
	RemoteAddr uint32
	RemotePort uint32
	OwningPid  uint32
}

type processMemoryCounters struct {
	CB                         uint32
	PageFaultCount             uint32
	PeakWorkingSetSize         uintptr
	WorkingSetSize             uintptr
	QuotaPeakPagedPoolUsage    uintptr
	QuotaPagedPoolUsage        uintptr
	QuotaPeakNonPagedPoolUsage uintptr
	QuotaNonPagedPoolUsage     uintptr
	PagefileUsage              uintptr
	PeakPagefileUsage          uintptr
}

var (
	cpuMu         sync.Mutex
	prevIdle      uint64
	prevKernel    uint64
	prevUser      uint64
	hasCPUSample  bool
	cachedCPUName string
	cachedGPUOnce sync.Once
	fallbackGPU   string
	fallbackVRAM  int
)

func filetimeToU64(ft syscall.Filetime) uint64 {
	return (uint64(ft.HighDateTime) << 32) | uint64(ft.LowDateTime)
}

func GetCPUName() string {
	cpuMu.Lock()
	if cachedCPUName != "" {
		v := cachedCPUName
		cpuMu.Unlock()
		return v
	}
	cpuMu.Unlock()

	subKey, _ := syscall.UTF16PtrFromString(`HARDWARE\DESCRIPTION\System\CentralProcessor\0`)
	valName, _ := syscall.UTF16PtrFromString("ProcessorNameString")
	const hkeyLocalMachine = 0x80000002
	const keyQueryValue = 0x0001
	var hKey uintptr
	r, _, _ := procRegOpenKeyExW.Call(hkeyLocalMachine, uintptr(unsafe.Pointer(subKey)), 0, keyQueryValue, uintptr(unsafe.Pointer(&hKey)))
	name := ""
	if r == 0 {
		defer procRegCloseKey.Call(hKey)
		var buf [256]uint16
		var sz uint32 = uint32(len(buf) * 2)
		var typ uint32
		r2, _, _ := procRegQueryValueExW.Call(hKey, uintptr(unsafe.Pointer(valName)), 0, uintptr(unsafe.Pointer(&typ)), uintptr(unsafe.Pointer(&buf[0])), uintptr(unsafe.Pointer(&sz)))
		if r2 == 0 {
			name = syscall.UTF16ToString(buf[:])
		}
	}
	clean := CleanCPUName(name)
	cpuMu.Lock()
	cachedCPUName = clean
	cpuMu.Unlock()
	return clean
}

func GetCPUPercent() float64 {
	var idle, kernel, user syscall.Filetime
	r, _, _ := procGetSystemTimes.Call(uintptr(unsafe.Pointer(&idle)), uintptr(unsafe.Pointer(&kernel)), uintptr(unsafe.Pointer(&user)))
	if r == 0 {
		return 0
	}
	iNow, kNow, uNow := filetimeToU64(idle), filetimeToU64(kernel), filetimeToU64(user)

	cpuMu.Lock()
	defer cpuMu.Unlock()
	if !hasCPUSample {
		prevIdle, prevKernel, prevUser = iNow, kNow, uNow
		hasCPUSample = true
		return 0
	}
	dIdle := iNow - prevIdle
	dKernel := kNow - prevKernel
	dUser := uNow - prevUser
	prevIdle, prevKernel, prevUser = iNow, kNow, uNow
	dSys := dKernel + dUser
	if dSys == 0 {
		return 0
	}
	var dBusy uint64
	if dSys > dIdle {
		dBusy = dSys - dIdle
	}
	pct := (100.0 * float64(dBusy)) / float64(dSys)
	if pct < 0 {
		pct = 0
	}
	if pct > 100 {
		pct = 100
	}
	return math.Round(pct*10) / 10
}

func GetMemoryGB() (usedGB, totalGB float64) {
	var m memoryStatusEx
	m.Length = uint32(unsafe.Sizeof(m))
	r, _, _ := procGlobalMemoryStatusEx.Call(uintptr(unsafe.Pointer(&m)))
	if r == 0 {
		return 0, 0
	}
	totalGB = math.Round((float64(m.TotalPhys)/1073741824.0)*100) / 100
	usedGB = math.Round((float64(m.TotalPhys-m.AvailPhys)/1073741824.0)*100) / 100
	return usedGB, totalGB
}

func GetDiskSpace(dir string) DiskSpace {
	p := dir
	if p == "" {
		p = `C:\`
	}
	vol := filepath.VolumeName(p)
	if vol != "" {
		p = vol + `\`
	}
	ptr, err := syscall.UTF16PtrFromString(p)
	if err != nil {
		return DiskSpace{Drive: vol}
	}
	var freeAvail, totalBytes, totalFree uint64
	r, _, _ := procGetDiskFreeSpaceExW.Call(
		uintptr(unsafe.Pointer(ptr)),
		uintptr(unsafe.Pointer(&freeAvail)),
		uintptr(unsafe.Pointer(&totalBytes)),
		uintptr(unsafe.Pointer(&totalFree)),
	)
	if r == 0 {
		return DiskSpace{Drive: vol}
	}
	return DiskSpace{
		Drive:       ShortModelDirDrive(dir),
		FreeBytes:   freeAvail,
		TotalBytes:  totalBytes,
		DiskFreeGB:  math.Round((float64(freeAvail)/1073741824.0)*100) / 100,
		DiskTotalGB: math.Round((float64(totalBytes)/1073741824.0)*100) / 100,
	}
}

func GetTCPPortPID(port int) int {
	var size uint32
	const afInet = 2
	const tcpTableOwnerPidListener = 3
	procGetExtendedTcpTable.Call(0, uintptr(unsafe.Pointer(&size)), 1, afInet, tcpTableOwnerPidListener, 0)
	if size == 0 {
		return 0
	}
	buf := make([]byte, size)
	ret, _, _ := procGetExtendedTcpTable.Call(uintptr(unsafe.Pointer(&buf[0])), uintptr(unsafe.Pointer(&size)), 1, afInet, tcpTableOwnerPidListener, 0)
	if ret != 0 || len(buf) < 4 {
		return 0
	}
	count := int(*(*uint32)(unsafe.Pointer(&buf[0])))
	rowSize := int(unsafe.Sizeof(mibTcpRowOwnerPid{}))
	for i := 0; i < count; i++ {
		off := 4 + i*rowSize
		if off+rowSize > len(buf) {
			break
		}
		row := (*mibTcpRowOwnerPid)(unsafe.Pointer(&buf[off]))
		localPort := int(((row.LocalPort & 0xFF) << 8) | ((row.LocalPort >> 8) & 0xFF))
		if localPort == port {
			return int(row.OwningPid)
		}
	}
	return 0
}

func GetProcessStats(pid int) ProcessStats {
	if pid <= 0 {
		return ProcessStats{}
	}
	const procQueryLimitedInfo = 0x1000
	const procVMRead = 0x0010
	h, err := syscall.OpenProcess(procQueryLimitedInfo|procVMRead, false, uint32(pid))
	if err != nil {
		h, err = syscall.OpenProcess(procQueryLimitedInfo, false, uint32(pid))
		if err != nil {
			return ProcessStats{}
		}
	}
	defer syscall.CloseHandle(h)

	var exitCode uint32
	if err := syscall.GetExitCodeProcess(h, &exitCode); err == nil && exitCode != 259 {
		return ProcessStats{Alive: false}
	}

	ps := ProcessStats{Alive: true}
	var ct, et, kt, ut syscall.Filetime
	if err := syscall.GetProcessTimes(h, &ct, &et, &kt, &ut); err == nil {
		start := time.Unix(0, ct.Nanoseconds())
		sec := int(time.Since(start).Seconds())
		if sec < 0 {
			sec = 0
		}
		ps.UptimeSec = sec
	}

	var pmc processMemoryCounters
	pmc.CB = uint32(unsafe.Sizeof(pmc))
	r, _, _ := procGetProcessMemoryInfo.Call(uintptr(h), uintptr(unsafe.Pointer(&pmc)), uintptr(pmc.CB))
	if r != 0 {
		ps.RAMGB = math.Round((float64(pmc.WorkingSetSize)/1073741824.0)*100) / 100
	}
	return ps
}

var (
	cmdCacheMu  sync.Mutex
	cmdCachePID int
	cmdCacheVal string
)

func GetProcessCommandLine(pid int) string {
	if pid <= 0 {
		return ""
	}
	cmdCacheMu.Lock()
	if cmdCachePID == pid && cmdCacheVal != "" {
		v := cmdCacheVal
		cmdCacheMu.Unlock()
		return v
	}
	cmdCacheMu.Unlock()

	cmd := exec.Command("powershell.exe", "-NoProfile", "-WindowStyle", "Hidden", "-Command",
		fmt.Sprintf("(Get-CimInstance Win32_Process -Filter 'ProcessId = %d' -ErrorAction SilentlyContinue).CommandLine", pid))
	cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true}
	out, err := cmd.Output()
	if err != nil {
		return ""
	}
	res := strings.TrimSpace(string(out))
	cmdCacheMu.Lock()
	cmdCachePID = pid
	cmdCacheVal = res
	cmdCacheMu.Unlock()
	return res
}

func GetProcessName(pid int) string {
	if pid <= 0 {
		return ""
	}
	const procQueryLimitedInfo = 0x1000
	h, err := syscall.OpenProcess(procQueryLimitedInfo, false, uint32(pid))
	if err != nil {
		return ""
	}
	defer syscall.CloseHandle(h)

	var buf [1024]uint16
	size := uint32(len(buf))
	r, _, _ := procQueryFullProcessImageName.Call(
		uintptr(h),
		0,
		uintptr(unsafe.Pointer(&buf[0])),
		uintptr(unsafe.Pointer(&size)),
	)
	if r == 0 || size == 0 {
		return ""
	}
	fullPath := syscall.UTF16ToString(buf[:size])
	base := filepath.Base(fullPath)
	return strings.TrimSuffix(base, filepath.Ext(base))
}

func readHKLMRegBytes(subKey, valueName string) (data []byte, valType uint32, ok bool) {
	const hkeyLocalMachine = 0x80000002
	const keyQueryValue = 0x0001
	skPtr, err := syscall.UTF16PtrFromString(subKey)
	if err != nil {
		return nil, 0, false
	}
	var hKey uintptr
	r, _, _ := procRegOpenKeyExW.Call(hkeyLocalMachine, uintptr(unsafe.Pointer(skPtr)), 0, keyQueryValue, uintptr(unsafe.Pointer(&hKey)))
	if r != 0 {
		return nil, 0, false
	}
	defer procRegCloseKey.Call(hKey)
	valPtr, err := syscall.UTF16PtrFromString(valueName)
	if err != nil {
		return nil, 0, false
	}
	var buf [512]byte
	var sz uint32 = uint32(len(buf))
	r2, _, _ := procRegQueryValueExW.Call(hKey, uintptr(unsafe.Pointer(valPtr)), 0, uintptr(unsafe.Pointer(&valType)), uintptr(unsafe.Pointer(&buf[0])), uintptr(unsafe.Pointer(&sz)))
	if r2 != 0 || sz == 0 {
		return nil, 0, false
	}
	out := make([]byte, sz)
	copy(out, buf[:sz])
	return out, valType, true
}

func decodeUTF16Bytes(b []byte) string {
	if len(b) < 2 {
		return ""
	}
	u16 := make([]uint16, len(b)/2)
	for i := 0; i < len(u16); i++ {
		u16[i] = uint16(b[i*2]) | (uint16(b[i*2+1]) << 8)
	}
	return strings.TrimSpace(syscall.UTF16ToString(u16))
}

func readHKLMVideoController() (bestName string, bestVRAMMiB int) {
	const classBase = `SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}`
	bestScore := -1
	for i := 0; i < 8; i++ {
		sub := fmt.Sprintf(`%s\%04d`, classBase, i)
		descBytes, _, ok := readHKLMRegBytes(sub, "DriverDesc")
		if !ok {
			descBytes, _, ok = readHKLMRegBytes(sub, "HardwareInformation.AdapterString")
		}
		if !ok {
			continue
		}
		name := decodeUTF16Bytes(descBytes)
		if name == "" {
			continue
		}
		low := strings.ToLower(name)
		if strings.Contains(low, "parsec") || strings.Contains(low, "microsoft basic") || strings.Contains(low, "virtual") || strings.Contains(low, "remote") {
			continue
		}

		vramMiB := 0
		if qb, _, ok := readHKLMRegBytes(sub, "HardwareInformation.qwMemorySize"); ok && len(qb) >= 8 {
			var qw uint64
			for k := 0; k < 8; k++ {
				qw |= uint64(qb[k]) << (uint(k) * 8)
			}
			vramMiB = int(qw / 1048576)
		} else if mb, _, ok := readHKLMRegBytes(sub, "HardwareInformation.MemorySize"); ok && len(mb) >= 4 {
			dw := uint32(mb[0]) | (uint32(mb[1]) << 8) | (uint32(mb[2]) << 16) | (uint32(mb[3]) << 24)
			vramMiB = int(dw / 1048576)
		}

		score := vramMiB
		if strings.Contains(low, "nvidia") {
			score += 200000
		} else if strings.Contains(low, "adreno") || strings.Contains(low, "qualcomm") || strings.Contains(low, "snapdragon") {
			score += 120000
		} else if strings.Contains(low, "radeon") || strings.Contains(low, "amd") || strings.Contains(low, "arc") {
			score += 100000
		} else if strings.Contains(low, "intel") {
			score += 50000
		}
		if score > bestScore {
			bestScore = score
			bestName = name
			bestVRAMMiB = vramMiB
		}
	}
	return bestName, bestVRAMMiB
}

func DetectFallbackGPU() (name string, vramMiB int, backend string) {
	cachedGPUOnce.Do(func() {
		if rn, rv := readHKLMVideoController(); rn != "" {
			fallbackGPU = rn
			fallbackVRAM = rv
			return
		}
		cmd := exec.Command("powershell.exe", "-NoProfile", "-WindowStyle", "Hidden", "-Command",
			`Get-CimInstance Win32_VideoController | Where-Object { $_.Name -notmatch 'Parsec|Microsoft Basic|Virtual' } | Sort-Object AdapterRAM -Descending | Select-Object -First 1 | ForEach-Object { "$($_.Name)|$([math]::Round($_.AdapterRAM/1MB))" }`)
		cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true}
		if out, err := cmd.Output(); err == nil {
			parts := strings.Split(strings.TrimSpace(string(out)), "|")
			if len(parts) >= 2 {
				fallbackGPU = strings.TrimSpace(parts[0])
				if v, err := strconv.Atoi(strings.TrimSpace(parts[1])); err == nil {
					fallbackVRAM = v
				}
			}
		}
	})
	if fallbackGPU == "" {
		return "", 0, "cpu"
	}
	low := strings.ToLower(fallbackGPU)
	if strings.Contains(low, "nvidia") {
		return fallbackGPU, fallbackVRAM, "cuda"
	}
	if strings.Contains(low, "adreno") || strings.Contains(low, "qualcomm") || strings.Contains(low, "snapdragon") {
		vram := fallbackVRAM
		if runtime.GOARCH == "arm64" {
			if vram < 2048 {
				_, totGB := GetMemoryGB()
				vram = int(math.Round(totGB * 1024 * 0.65))
			}
			return fallbackGPU, vram, "opencl"
		}
		return fallbackGPU, vram, "vulkan"
	}
	if strings.Contains(low, "amd") || strings.Contains(low, "radeon") || strings.Contains(low, "intel") || strings.Contains(low, "arc") {
		return fallbackGPU, fallbackVRAM, "vulkan"
	}
	return fallbackGPU, fallbackVRAM, "cpu"
}

func StartLoggedProcess(exePath, args, workDir, logPath string) (int, error) {
	if err := os.MkdirAll(filepath.Dir(logPath), 0755); err != nil {
		return 0, err
	}
	logPtr, err := syscall.UTF16PtrFromString(logPath)
	if err != nil {
		return 0, err
	}
	sa := syscall.SecurityAttributes{
		Length:        uint32(unsafe.Sizeof(syscall.SecurityAttributes{})),
		InheritHandle: 1,
	}
	const fileAppendData = 0x00000004
	const synchronize = 0x00100000
	hLog, err := syscall.CreateFile(
		logPtr,
		fileAppendData|synchronize,
		syscall.FILE_SHARE_READ|syscall.FILE_SHARE_WRITE|syscall.FILE_SHARE_DELETE,
		&sa,
		syscall.OPEN_ALWAYS,
		syscall.FILE_ATTRIBUTE_NORMAL,
		0,
	)
	if err != nil {
		return 0, fmt.Errorf("failed to open log handle %s: %w", logPath, err)
	}
	defer syscall.CloseHandle(hLog)

	// Inherit metrics + ANSI-free log env vars into child llama-server
	prevNoColor, hadNoColor := os.LookupEnv("NO_COLOR")
	prevColors, hadColors := os.LookupEnv("LLAMA_ARG_LOG_COLORS")
	prevMetrics, hadMetrics := os.LookupEnv("LLAMA_ARG_ENDPOINT_METRICS")
	_ = os.Setenv("NO_COLOR", "1")
	_ = os.Setenv("LLAMA_ARG_LOG_COLORS", "off")
	_ = os.Setenv("LLAMA_ARG_ENDPOINT_METRICS", "1")
	defer func() {
		restoreEnv("NO_COLOR", prevNoColor, hadNoColor)
		restoreEnv("LLAMA_ARG_LOG_COLORS", prevColors, hadColors)
		restoreEnv("LLAMA_ARG_ENDPOINT_METRICS", prevMetrics, hadMetrics)
	}()

	cmdStr := fmt.Sprintf(`"%s" %s`, exePath, strings.TrimSpace(args))
	appPtr, err := syscall.UTF16PtrFromString(exePath)
	if err != nil {
		return 0, err
	}
	cmdSlice, err := syscall.UTF16FromString(cmdStr)
	if err != nil {
		return 0, err
	}
	dirPtr, err := syscall.UTF16PtrFromString(workDir)
	if err != nil {
		return 0, err
	}

	var si syscall.StartupInfo
	si.Cb = uint32(unsafe.Sizeof(si))
	si.Flags = syscall.STARTF_USESHOWWINDOW | syscall.STARTF_USESTDHANDLES
	si.ShowWindow = syscall.SW_HIDE
	si.StdOutput = hLog
	si.StdErr = hLog

	var pi syscall.ProcessInformation
	const createNoWindow = 0x08000000
	err = syscall.CreateProcess(
		appPtr,
		&cmdSlice[0],
		nil,
		nil,
		true,
		createNoWindow,
		nil,
		dirPtr,
		&si,
		&pi,
	)
	if err != nil {
		return 0, fmt.Errorf("CreateProcess failed for %s: %w", exePath, err)
	}
	_ = syscall.CloseHandle(pi.Thread)
	_ = syscall.CloseHandle(pi.Process)
	return int(pi.ProcessId), nil
}

func restoreEnv(k, v string, existed bool) {
	if existed {
		_ = os.Setenv(k, v)
	} else {
		_ = os.Unsetenv(k)
	}
}

func StopPID(pid int) error {
	if pid <= 0 {
		return nil
	}
	const procTerminate = 0x0001
	const procSynchronize = 0x00100000
	if h, err := syscall.OpenProcess(procTerminate|procSynchronize, false, uint32(pid)); err == nil {
		errTerm := syscall.TerminateProcess(h, 1)
		if errTerm == nil {
			_, _ = syscall.WaitForSingleObject(h, 2500)
			_ = syscall.CloseHandle(h)
			return nil
		}
		_ = syscall.CloseHandle(h)
	}
	// Fallback: force kill process tree via taskkill (no visible console window)
	cmd := exec.Command("taskkill.exe", "/F", "/T", "/PID", strconv.Itoa(pid))
	cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true}
	if err := cmd.Run(); err == nil {
		return nil
	}
	p, err := os.FindProcess(pid)
	if err != nil {
		return err
	}
	return p.Kill()
}

func EnsureWakeProtocol(exePath string) {
	if strings.TrimSpace(exePath) == "" {
		return
	}
	const hkeyCurrentUser = 0x80000001
	const keyWrite = 0x20006
	const regSZ = 1

	setVal := func(subKey, name, val string) {
		skPtr, err := syscall.UTF16PtrFromString(subKey)
		if err != nil {
			return
		}
		var hKey uintptr
		var disp uint32
		r, _, _ := procRegCreateKeyExW.Call(
			hkeyCurrentUser,
			uintptr(unsafe.Pointer(skPtr)),
			0, 0, 0, keyWrite, 0,
			uintptr(unsafe.Pointer(&hKey)),
			uintptr(unsafe.Pointer(&disp)),
		)
		if r != 0 {
			return
		}
		defer procRegCloseKey.Call(hKey)
		var namePtr *uint16
		if name != "" {
			namePtr, _ = syscall.UTF16PtrFromString(name)
		}
		valU16, err := syscall.UTF16FromString(val)
		if err != nil || len(valU16) == 0 {
			return
		}
		procRegSetValueExW.Call(
			hKey,
			uintptr(unsafe.Pointer(namePtr)),
			0,
			regSZ,
			uintptr(unsafe.Pointer(&valU16[0])),
			uintptr(len(valU16)*2),
		)
	}

	setVal(`Software\Classes\forgellama`, "", "URL:ForgeLlama Studio Protocol")
	setVal(`Software\Classes\forgellama`, "URL Protocol", "")
	setVal(`Software\Classes\forgellama\DefaultIcon`, "", fmt.Sprintf(`"%s",0`, exePath))
	setVal(`Software\Classes\forgellama\shell\open\command`, "", fmt.Sprintf(`"%s" --background-wake "%%1"`, exePath))
}

type winRect struct {
	Left   int32
	Top    int32
	Right  int32
	Bottom int32
}

var (
	enumWinMu sync.Mutex
	enumWinFn func(hwnd uintptr) bool
	enumWinCB = syscall.NewCallback(func(hwnd, lparam uintptr) uintptr {
		if enumWinFn != nil && !enumWinFn(hwnd) {
			return 0
		}
		return 1
	})
)

func enumTopWindows(fn func(hwnd uintptr) bool) {
	enumWinMu.Lock()
	defer enumWinMu.Unlock()
	enumWinFn = fn
	defer func() { enumWinFn = nil }()
	procEnumWindows.Call(enumWinCB, 0)
}

func CurrentDesktopName() string {
	tid, _, _ := procGetCurrentThreadId.Call()
	if tid == 0 {
		return ""
	}
	hDesk, _, _ := procGetThreadDesktop.Call(tid)
	if hDesk == 0 {
		return ""
	}
	const uoiName = 2
	var buf [256]uint16
	var needed uint32
	r, _, _ := procGetUserObjectInformationW.Call(
		hDesk,
		uoiName,
		uintptr(unsafe.Pointer(&buf[0])),
		uintptr(len(buf)*2),
		uintptr(unsafe.Pointer(&needed)),
	)
	if r == 0 {
		return ""
	}
	return strings.TrimSpace(syscall.UTF16ToString(buf[:]))
}

func ShowErrorDialog(title, msg string) {
	if !strings.EqualFold(CurrentDesktopName(), "Default") {
		fmt.Fprintf(os.Stderr, "%s: %s\n", title, msg)
		return
	}
	tPtr, _ := syscall.UTF16PtrFromString(title)
	mPtr, _ := syscall.UTF16PtrFromString(msg)
	const mbOKIconError = 0x00000010
	procMessageBoxW.Call(0, uintptr(unsafe.Pointer(mPtr)), uintptr(unsafe.Pointer(tPtr)), mbOKIconError)
}

func readHKCUString(subKey, valueName string) string {
	const hkeyCurrentUser = 0x80000001
	const keyQueryValue = 0x0001
	skPtr, err := syscall.UTF16PtrFromString(subKey)
	if err != nil {
		return ""
	}
	var hKey uintptr
	r, _, _ := procRegOpenKeyExW.Call(hkeyCurrentUser, uintptr(unsafe.Pointer(skPtr)), 0, keyQueryValue, uintptr(unsafe.Pointer(&hKey)))
	if r != 0 {
		return ""
	}
	defer procRegCloseKey.Call(hKey)
	valPtr, err := syscall.UTF16PtrFromString(valueName)
	if err != nil {
		return ""
	}
	var buf [256]uint16
	var sz uint32 = uint32(len(buf) * 2)
	var typ uint32
	r2, _, _ := procRegQueryValueExW.Call(hKey, uintptr(unsafe.Pointer(valPtr)), 0, uintptr(unsafe.Pointer(&typ)), uintptr(unsafe.Pointer(&buf[0])), uintptr(unsafe.Pointer(&sz)))
	if r2 != 0 {
		return ""
	}
	return strings.TrimSpace(syscall.UTF16ToString(buf[:]))
}

func FindChromiumBrowser() string {
	var roots []string
	seenRoots := map[string]bool{}
	for _, env := range []string{"ProgramW6432", "ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"} {
		if v := strings.TrimSpace(os.Getenv(env)); v != "" {
			key := strings.ToLower(v)
			if !seenRoots[key] {
				seenRoots[key] = true
				roots = append(roots, v)
			}
		}
	}

	chromeRel := `Google\Chrome\Application\chrome.exe`
	braveRel := `BraveSoftware\Brave-Browser\Application\brave.exe`
	edgeRel := `Microsoft\Edge\Application\msedge.exe`

	progID := strings.ToLower(readHKCUString(`Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice`, "ProgId"))
	var relPaths []string
	switch {
	case strings.Contains(progID, "chrome"):
		relPaths = []string{chromeRel, braveRel, edgeRel}
	case strings.Contains(progID, "brave"):
		relPaths = []string{braveRel, chromeRel, edgeRel}
	case strings.Contains(progID, "msedge"):
		relPaths = []string{edgeRel, chromeRel, braveRel}
	default:
		relPaths = []string{chromeRel, edgeRel, braveRel}
	}

	for _, rel := range relPaths {
		for _, r := range roots {
			full := filepath.Join(r, rel)
			if st, err := os.Stat(full); err == nil && !st.IsDir() {
				return full
			}
		}
	}
	return ""
}

func extractURLHostPort(u string) string {
	s := strings.TrimSpace(u)
	if idx := strings.Index(s, "://"); idx >= 0 {
		s = s[idx+3:]
	}
	if idx := strings.IndexAny(s, "/?#"); idx >= 0 {
		s = s[:idx]
	}
	return s
}

func getWindowText(hwnd uintptr) string {
	var buf [256]uint16
	n, _, _ := procGetWindowTextW.Call(hwnd, uintptr(unsafe.Pointer(&buf[0])), uintptr(len(buf)))
	if n == 0 {
		return ""
	}
	return syscall.UTF16ToString(buf[:n])
}

func getWindowClass(hwnd uintptr) string {
	var buf [128]uint16
	n, _, _ := procGetClassNameW.Call(hwnd, uintptr(unsafe.Pointer(&buf[0])), uintptr(len(buf)))
	if n == 0 {
		return ""
	}
	return syscall.UTF16ToString(buf[:n])
}

func activateWindow(hwnd uintptr) {
	const swShowNormal = 1
	const swRestore = 9
	iconic, _, _ := procIsIconic.Call(hwnd)
	if iconic != 0 {
		procShowWindow.Call(hwnd, swRestore)
	} else {
		procShowWindow.Call(hwnd, swShowNormal)
	}
	procBringWindowToTop.Call(hwnd)
	procSetForegroundWindow.Call(hwnd)
}

func FocusExistingAppWindow(portFragment string) bool {
	fragLower := strings.ToLower(strings.TrimSpace(portFragment))
	var found uintptr
	enumTopWindows(func(hwnd uintptr) bool {
		cls := getWindowClass(hwnd)
		if !strings.HasPrefix(cls, "Chrome_WidgetWin") {
			return true
		}
		titleLower := strings.ToLower(getWindowText(hwnd))
		if strings.Contains(titleLower, "forgellama studio") || (fragLower != "" && strings.Contains(titleLower, fragLower)) {
			found = hwnd
			return false
		}
		return true
	})
	if found != 0 {
		activateWindow(found)
		return true
	}
	return false
}

func findVisibleBrowserWindow(targetPID int, portFragment string) uintptr {
	fragLower := strings.ToLower(strings.TrimSpace(portFragment))
	var found uintptr
	enumTopWindows(func(hwnd uintptr) bool {
		vis, _, _ := procIsWindowVisible.Call(hwnd)
		if vis == 0 {
			return true
		}
		cls := getWindowClass(hwnd)
		if !strings.HasPrefix(cls, "Chrome_WidgetWin") {
			return true
		}
		var rc winRect
		procGetWindowRect.Call(hwnd, uintptr(unsafe.Pointer(&rc)))
		if (rc.Right-rc.Left) < 200 || (rc.Bottom-rc.Top) < 200 {
			return true
		}
		var wpid uint32
		procGetWindowThreadProcessId.Call(hwnd, uintptr(unsafe.Pointer(&wpid)))
		titleLower := strings.ToLower(getWindowText(hwnd))
		if (targetPID > 0 && int(wpid) == targetPID) ||
			strings.Contains(titleLower, "forgellama") ||
			(fragLower != "" && strings.Contains(titleLower, fragLower)) {
			found = hwnd
			return false
		}
		return true
	})
	return found
}

func openPlatformAppWindow(urlStr, profileDir string) error {
	hostPort := extractURLHostPort(urlStr)
	if FocusExistingAppWindow(hostPort) {
		return nil
	}
	_ = os.MkdirAll(profileDir, 0755)
	if browser := FindChromiumBrowser(); browser != "" {
		cmd := exec.Command(browser, ChromiumAppArgs(urlStr, profileDir)...)
		if err := cmd.Start(); err == nil {
			pid := 0
			if cmd.Process != nil {
				pid = cmd.Process.Pid
			}
			if !strings.EqualFold(CurrentDesktopName(), "Default") {
				time.Sleep(200 * time.Millisecond)
				return nil
			}
			deadline := time.Now().Add(3500 * time.Millisecond)
			for time.Now().Before(deadline) {
				if FocusExistingAppWindow(hostPort) {
					return nil
				}
				if hwnd := findVisibleBrowserWindow(pid, hostPort); hwnd != 0 {
					activateWindow(hwnd)
					return nil
				}
				time.Sleep(120 * time.Millisecond)
			}
		}
	}
	return OpenURL(urlStr)
}

func OpenURL(u string) error {
	verb, err1 := syscall.UTF16PtrFromString("open")
	target, err2 := syscall.UTF16PtrFromString(u)
	if err1 == nil && err2 == nil {
		const swShowNormal = 1
		r, _, _ := procShellExecuteW.Call(0, uintptr(unsafe.Pointer(verb)), uintptr(unsafe.Pointer(target)), 0, 0, swShowNormal)
		if r > 32 {
			return nil
		}
	}
	return exec.Command("explorer.exe", u).Start()
}

func OpenFolder(dir string) error {
	cmd := exec.Command("explorer.exe", dir)
	return cmd.Start()
}

func CreateDesktopShortcut(exePath, iconPath string) (string, error) {
	psScript := fmt.Sprintf(`
$desk = [Environment]::GetFolderPath('Desktop')
$lnk = Join-Path $desk 'ForgeLlama Studio.lnk'
$sh = New-Object -ComObject WScript.Shell
$sc = $sh.CreateShortcut($lnk)
$sc.TargetPath = '%s'
$sc.WorkingDirectory = '%s'
$sc.Description = 'ForgeLlama Studio — Native Local LLM Workstation'
if (Test-Path '%s') { $sc.IconLocation = '%s,0' }
$sc.Save()
Write-Output $lnk
`, strings.ReplaceAll(exePath, "'", "''"),
		strings.ReplaceAll(filepath.Dir(exePath), "'", "''"),
		strings.ReplaceAll(iconPath, "'", "''"),
		strings.ReplaceAll(iconPath, "'", "''"))
	cmd := exec.Command("powershell.exe", "-NoProfile", "-WindowStyle", "Hidden", "-Command", psScript)
	cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true}
	out, err := cmd.CombinedOutput()
	if err != nil {
		return "", fmt.Errorf("%s: %w", strings.TrimSpace(string(out)), err)
	}
	return strings.TrimSpace(string(out)), nil
}

func BaseSystemSpecs() SystemSpecs {
	used, tot := GetMemoryGB()
	cpu := GetCPUName()
	silicon := "x86_64"
	if runtime.GOARCH == "arm64" {
		silicon = "Windows ARM64"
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
		gName, _, _ := DetectFallbackGPU()
		if IsNvidiaSparkHardware(cpu, gName, runtime.GOARCH) {
			sp.SiliconArch = "NVIDIA Spark ARM64"
		} else if IsSnapdragonHardware(cpu, gName) && tot > 0 {
			sp.SiliconArch = "Snapdragon ARM64"
			sp.HasGPU = true
			sp.UnifiedMemory = true
			sp.GPUBackend = "opencl"
			if gName != "" {
				sp.GPUName = gName
			} else {
				sp.GPUName = "Qualcomm Adreno GPU (Unified)"
			}
			sp.VRAMTotalMiB = int(math.Round(tot * 1024 * 0.65))
			sp.VRAMUsedMiB = int(math.Round(used * 1024 * 0.65))
		}
	}
	return sp
}
