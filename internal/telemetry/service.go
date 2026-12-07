package telemetry

import (
	"bufio"
	"encoding/json"
	"fmt"
	"io"
	"math"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/zunem001/forgellama-studio/internal/config"
	"github.com/zunem001/forgellama-studio/internal/platform"
)

const histMax = 60

var (
	reAnsi     = regexp.MustCompile(`\x1B\[[0-9;?]*[ -/]*[@-~]`)
	rePromptEv = regexp.MustCompile(`(?i)prompt eval time\s*=.*?(\d+(?:\.\d+)?)\s*tokens per second`)
	reDecodeEv = regexp.MustCompile(`(?i)eval time\s*=.*?(\d+(?:\.\d+)?)\s*tokens per second`)
	reAlias      = regexp.MustCompile(`(?:^|\s)(?:--alias|-a)\s+"?([^\s"]+)"?`)
	reModelArg   = regexp.MustCompile(`(?:^|\s)(?:-m|--model)\s+(?:"([^"]+)"|(\S+))`)
	reNvidiaDrv  = regexp.MustCompile(`(?i)(?:Driver|KMD)\s+Version:\s*([0-9]+(?:\.[0-9]+)+)`)
	reNvidiaCuda = regexp.MustCompile(`(?i)CUDA(?:\s+UMD)?\s+Version:\s*([0-9]+\.[0-9]+)`)
)

func ParseNvidiaSmiHeader(text string) (driverVer, cudaVer string) {
	if m := reNvidiaDrv.FindStringSubmatch(text); len(m) == 2 {
		driverVer = strings.TrimSpace(m[1])
	}
	if m := reNvidiaCuda.FindStringSubmatch(text); len(m) == 2 {
		cudaVer = strings.TrimSpace(m[1])
	}
	return driverVer, cudaVer
}

type Modalities struct {
	Vision    bool `json:"vision"`
	Video     bool `json:"video"`
	Tools     bool `json:"tools"`
	Reasoning bool `json:"reasoning"`
}

type History struct {
	Tps  []float64 `json:"tps"`
	Vram []float64 `json:"vram"`
	Gpu  []float64 `json:"gpu"`
	Cpu  []float64 `json:"cpu"`
	Ram  []float64 `json:"ram"`
}

type Snapshot struct {
	Status             string               `json:"status"`
	PID                *int                 `json:"pid"`
	Owned              bool                 `json:"owned"`
	Port               int                  `json:"port"`
	PortInUse          bool                 `json:"portInUse"`
	Health             string               `json:"health,omitempty"`
	Model              string               `json:"model,omitempty"`
	ModelPath          string               `json:"modelPath,omitempty"`
	Quantization       string               `json:"quantization,omitempty"`
	BuildInfo          string               `json:"buildInfo,omitempty"`
	Context            int                  `json:"context"`
	ConfiguredContext  int                  `json:"configuredContext"`
	TotalSlots         int                  `json:"totalSlots"`
	ActiveSlots        int                  `json:"activeSlots"`
	Modalities         Modalities           `json:"modalities"`
	UptimeSec          *int                 `json:"uptimeSec"`
	TokensPerSec       *float64             `json:"tokensPerSec"`
	PromptTokensPerSec *float64             `json:"promptTokensPerSec"`
	TotalTokens        int                  `json:"totalTokens"`
	CachedTokens       int                  `json:"cachedTokens"`
	MetricsEnabled     bool                 `json:"metricsEnabled"`
	VRAMUsedMiB        *int                 `json:"vramUsedMiB"`
	VRAMTotalMiB       *int                 `json:"vramTotalMiB"`
	GPUUtil            *int                 `json:"gpuUtil"`
	GPUTempC           *int                 `json:"gpuTempC"`
	GPUPowerW          *float64             `json:"gpuPowerW"`
	GPUName            string               `json:"gpuName,omitempty"`
	GPUBackend         string               `json:"gpuBackend"`
	GPUDriver          string               `json:"gpuDriver,omitempty"`
	CUDAMaxVer         string               `json:"cudaMaxVer,omitempty"`
	UnifiedMemory      bool                 `json:"unifiedMemory"`
	RAMUsedGB          float64              `json:"ramUsedGB"`
	RAMTotalGB         float64              `json:"ramTotalGB"`
	ServerRAMGB        *float64             `json:"serverRamGB"`
	CPUUtil            float64              `json:"cpuUtil"`
	CPUName            string               `json:"cpuName"`
	CPUCores           int                  `json:"cpuCores"`
	OS                 string               `json:"os"`
	Arch               string               `json:"arch"`
	SiliconArch        string               `json:"siliconArch,omitempty"`
	LogSize            int64                `json:"logSize"`
	LogModUnix         int64                `json:"logModUnix"`
	LoadProgress       int                  `json:"loadProgress"`
	LoadStage          string               `json:"loadStage,omitempty"`
	LoadMessage        string               `json:"loadMessage,omitempty"`
	Warning            string               `json:"warning,omitempty"`
	LastError          string               `json:"lastError,omitempty"`
	LastErrorKind      string               `json:"lastErrorKind,omitempty"`
	History            History              `json:"history"`
	Specs              platform.SystemSpecs `json:"-"`
}

type Service struct {
	mu            sync.RWMutex
	stopCh        chan struct{}
	stopped       bool
	serverPort    int
	logPath       string
	pidPath       string
	configFlags   string
	ownedPID      int
	stopRequested bool
	lastError     string
	lastErrorKind string

	// GPU live state (nvidia-smi stream or fallback)
	hasNvidia       bool
	gpuName         string
	gpuBackend      string
	gpuDriver       string
	cudaMaxVer      string
	vramUsed        int
	vramTotal       int
	gpuUtil         int
	gpuTemp         int
	gpuPower        float64
	unifiedMem      bool
	nvidiaRAMDerived bool
	gpuCmd          *exec.Cmd

	// Per-PID cached metadata
	cachedMetaPID int
	metrics501PID int
	modelAlias    string
	modelPath     string
	quantization  string
	buildInfo     string
	totalSlots    int
	modalities    Modalities
	metricsOn     bool
	cmdLinePID    int
	cmdLineNorm   string

	// Metrics deltas
	metricsPID       int
	prevPredTok      float64
	prevPredSec      float64
	prevPromptTok    float64
	prevPromptSec    float64
	lastDecodeTps    float64
	lastPrefillTps   float64
	totalPredTokens  float64
	cachedPromptTok  float64

	histTps  []float64
	histVram []float64
	histGpu  []float64
	histCpu  []float64
	histRam  []float64

	latest Snapshot
	client *http.Client

	subsMu sync.Mutex
	subs   map[chan Snapshot]struct{}
}

func NewService(port int, logPath, pidPath, flags string) *Service {
	tr := &http.Transport{
		MaxIdleConns:        16,
		MaxIdleConnsPerHost: 8,
		IdleConnTimeout:     60 * time.Second,
	}
	s := &Service{
		stopCh:        make(chan struct{}),
		serverPort:    port,
		logPath:       logPath,
		pidPath:       pidPath,
		configFlags:   flags,
		gpuTemp:       -1,
		gpuPower:      -1,
		prevPredTok:   -1,
		prevPredSec:   -1,
		prevPromptTok: -1,
		prevPromptSec: -1,
		histTps:       make([]float64, 0, histMax),
		histVram:      make([]float64, 0, histMax),
		histGpu:       make([]float64, 0, histMax),
		histCpu:       make([]float64, 0, histMax),
		histRam:       make([]float64, 0, histMax),
		client:        &http.Client{Timeout: 800 * time.Millisecond, Transport: tr},
		subs:          map[chan Snapshot]struct{}{},
	}
	platform.GetCPUPercent()
	return s
}

func (s *Service) Subscribe() (<-chan Snapshot, func()) {
	ch := make(chan Snapshot, 2)
	s.subsMu.Lock()
	s.subs[ch] = struct{}{}
	s.subsMu.Unlock()
	unsub := func() {
		s.subsMu.Lock()
		if _, ok := s.subs[ch]; ok {
			delete(s.subs, ch)
			close(ch)
		}
		s.subsMu.Unlock()
	}
	return ch, unsub
}

func (s *Service) broadcast(snap Snapshot) {
	s.subsMu.Lock()
	defer s.subsMu.Unlock()
	for ch := range s.subs {
		select {
		case ch <- snap:
		default:
			select {
			case <-ch:
			default:
			}
			select {
			case ch <- snap:
			default:
			}
		}
	}
}

func (s *Service) UpdateConfig(port int, flags string) {
	s.mu.Lock()
	s.serverPort = port
	s.configFlags = flags
	s.mu.Unlock()
}

func (s *Service) NotifyLaunched(pid int) {
	s.mu.Lock()
	s.ownedPID = pid
	s.stopRequested = false
	s.lastError = ""
	s.lastErrorKind = ""
	s.cachedMetaPID = 0
	s.metrics501PID = 0
	s.metricsPID = 0
	s.cmdLinePID = 0
	s.cmdLineNorm = ""
	s.lastDecodeTps = 0
	s.lastPrefillTps = 0
	s.totalPredTokens = 0
	s.cachedPromptTok = 0
	s.prevPredTok = -1
	s.prevPredSec = -1
	s.prevPromptTok = -1
	s.prevPromptSec = -1
	s.mu.Unlock()
}

func (s *Service) NotifyStopping() {
	s.mu.Lock()
	s.stopRequested = true
	s.ownedPID = 0
	s.lastError = ""
	s.lastErrorKind = ""
	s.cmdLinePID = 0
	s.cmdLineNorm = ""
	s.mu.Unlock()
}

func (s *Service) ClearError() {
	s.mu.Lock()
	s.lastError = ""
	s.lastErrorKind = ""
	s.mu.Unlock()
}

func (s *Service) RecordClientSpeed(decodeTps, prefillTps, addedTokens float64) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if decodeTps > 0 {
		s.lastDecodeTps = round2(decodeTps)
	}
	if prefillTps > 0 {
		s.lastPrefillTps = round2(prefillTps)
	}
	if !s.metricsOn && addedTokens > 0 {
		s.totalPredTokens += addedTokens
	}
}

func (s *Service) GetRunningNormalizedFlags(pid int) string {
	if pid <= 0 {
		return ""
	}
	s.mu.RLock()
	if s.cmdLinePID == pid && s.cmdLineNorm != "" {
		v := s.cmdLineNorm
		s.mu.RUnlock()
		return v
	}
	s.mu.RUnlock()

	raw := platform.GetProcessCommandLine(pid)
	if raw == "" {
		return ""
	}
	args := stripLeadingExe(raw)
	norm := config.NormalizeFlags(args)
	s.mu.Lock()
	s.cmdLinePID = pid
	s.cmdLineNorm = norm
	s.mu.Unlock()
	return norm
}

func (s *Service) QueryGPUOnceSync() {
	cmd := exec.Command("nvidia-smi", "--query-gpu=name,memory.used,memory.total,utilization.gpu,temperature.gpu,power.draw", "--format=csv,noheader,nounits")
	hideCmdWindow(cmd)
	out, err := cmd.Output()
	if err == nil {
		line := strings.SplitN(strings.TrimSpace(string(out)), "\n", 2)[0]
		if s.parseNvidiaCSV(line) {
			s.queryNvidiaHeaderOnce()
			return
		}
	}
	// Non-NVIDIA hardware fallback (Apple Silicon Metal / AMD / Intel Vulkan)
	base := platform.BaseSystemSpecs()
	if base.HasGPU && base.UnifiedMemory {
		s.mu.Lock()
		s.gpuName = base.GPUName
		s.gpuBackend = base.GPUBackend
		s.vramUsed = base.VRAMUsedMiB
		s.vramTotal = base.VRAMTotalMiB
		s.unifiedMem = true
		s.mu.Unlock()
		return
	}
	name, vram, backend := platform.DetectFallbackGPU()
	s.mu.Lock()
	if !s.hasNvidia {
		s.gpuName = name
		s.vramTotal = vram
		s.gpuBackend = backend
	}
	s.mu.Unlock()
}

func (s *Service) queryNvidiaHeaderOnce() {
	cmd := exec.Command("nvidia-smi")
	hideCmdWindow(cmd)
	out, err := cmd.Output()
	if err != nil {
		return
	}
	drv, cuda := ParseNvidiaSmiHeader(string(out))
	if drv != "" || cuda != "" {
		s.mu.Lock()
		if drv != "" {
			s.gpuDriver = drv
		}
		if cuda != "" {
			s.cudaMaxVer = cuda
		}
		s.mu.Unlock()
	}
}

func (s *Service) StartBackground() {
	go s.gpuLoop()
	go s.pollLoop()
}

func (s *Service) Stop() {
	s.mu.Lock()
	if s.stopped {
		s.mu.Unlock()
		return
	}
	s.stopped = true
	close(s.stopCh)
	if s.gpuCmd != nil && s.gpuCmd.Process != nil {
		_ = s.gpuCmd.Process.Kill()
	}
	s.mu.Unlock()
}

func (s *Service) gpuLoop() {
	if _, err := exec.LookPath("nvidia-smi"); err != nil {
		return
	}
	for {
		select {
		case <-s.stopCh:
			return
		default:
		}
		cmd := exec.Command("nvidia-smi", "--query-gpu=name,memory.used,memory.total,utilization.gpu,temperature.gpu,power.draw", "--format=csv,noheader,nounits", "-lms", "1500")
		hideCmdWindow(cmd)
		stdout, err := cmd.StdoutPipe()
		if err != nil {
			time.Sleep(5 * time.Second)
			continue
		}
		if err := cmd.Start(); err != nil {
			time.Sleep(5 * time.Second)
			continue
		}
		s.mu.Lock()
		s.gpuCmd = cmd
		s.mu.Unlock()

		sc := bufio.NewScanner(stdout)
		for sc.Scan() {
			s.parseNvidiaCSV(sc.Text())
		}
		_ = cmd.Wait()
		s.mu.Lock()
		if s.gpuCmd == cmd {
			s.gpuCmd = nil
		}
		s.mu.Unlock()

		select {
		case <-s.stopCh:
			return
		case <-time.After(3 * time.Second):
		}
	}
}

type NvidiaSample struct {
	GPUName       string
	VRAMUsedMiB   int
	VRAMTotalMiB  int
	GPUUtil       int
	HasGPUUtil    bool
	GPUTempC      int
	GPUPowerW     float64
	UnifiedMemory bool
	RAMDerived    bool
}

func ParseNvidiaCSVLine(line string, ramUsedGB, ramTotalGB float64, cpuName, arch string) (NvidiaSample, bool) {
	parts := strings.Split(strings.TrimSpace(line), ",")
	if len(parts) < 4 {
		return NvidiaSample{}, false
	}
	gpuName := strings.TrimSpace(parts[0])
	if gpuName == "" || strings.HasPrefix(strings.ToLower(gpuName), "nvidia-smi has failed") {
		return NvidiaSample{}, false
	}

	used, errUsed := strconv.ParseFloat(strings.TrimSpace(parts[1]), 64)
	tot, errTot := strconv.ParseFloat(strings.TrimSpace(parts[2]), 64)
	util, errUtil := strconv.ParseFloat(strings.TrimSpace(parts[3]), 64)

	isSpark := platform.IsNvidiaSparkHardware(cpuName, gpuName, arch)
	ramDerived := false
	unified := isSpark || ((errTot != nil || tot <= 0) && arch == "arm64")

	if !unified && (errUsed != nil || errTot != nil || tot <= 0) {
		return NvidiaSample{}, false
	}
	if unified {
		if errTot != nil || tot <= 0 {
			if ramTotalGB > 0 {
				tot = ramTotalGB * 1024.0 * 0.85
				ramDerived = true
			}
		} else if ramTotalGB > 0 && tot >= ramTotalGB*1024.0*0.75 {
			unified = true
		}
		if errUsed != nil || used <= 0 {
			if ramUsedGB > 0 {
				used = ramUsedGB * 1024.0 * 0.85
			}
		}
	}
	if tot <= 0 {
		return NvidiaSample{}, false
	}

	temp := -1
	power := -1.0
	if len(parts) >= 5 {
		if tv, err := strconv.ParseFloat(strings.TrimSpace(parts[4]), 64); err == nil {
			temp = int(math.Round(tv))
		}
	}
	if len(parts) >= 6 {
		if pv, err := strconv.ParseFloat(strings.TrimSpace(parts[5]), 64); err == nil {
			// Guard against NVIDIA Optimus D3cold wake sentinel readings (e.g. 590W / 655.35W at 0% idle)
			if pv >= 0 && pv <= 800 && !(pv > 480 && (errUtil != nil || util <= 3)) {
				power = math.Round(pv*10) / 10
			}
		}
	}

	sample := NvidiaSample{
		GPUName:       gpuName,
		VRAMUsedMiB:   int(math.Round(math.Max(0, used))),
		VRAMTotalMiB:  int(math.Round(tot)),
		HasGPUUtil:    errUtil == nil,
		GPUTempC:      temp,
		GPUPowerW:     power,
		UnifiedMemory: unified,
		RAMDerived:    ramDerived,
	}
	if errUtil == nil {
		sample.GPUUtil = int(math.Round(util))
	}
	return sample, true
}

func (s *Service) parseNvidiaCSV(line string) bool {
	usedGB, totGB := platform.GetMemoryGB()
	sample, ok := ParseNvidiaCSVLine(line, usedGB, totGB, platform.GetCPUName(), runtime.GOARCH)
	if !ok {
		return false
	}
	s.mu.Lock()
	s.hasNvidia = true
	s.gpuName = sample.GPUName
	s.gpuBackend = "cuda"
	s.vramUsed = sample.VRAMUsedMiB
	s.vramTotal = sample.VRAMTotalMiB
	if sample.HasGPUUtil {
		s.gpuUtil = sample.GPUUtil
	}
	s.gpuTemp = sample.GPUTempC
	s.gpuPower = sample.GPUPowerW
	s.unifiedMem = sample.UnifiedMemory
	s.nvidiaRAMDerived = sample.RAMDerived
	s.mu.Unlock()
	return true
}

func (s *Service) pollLoop() {
	ticker := time.NewTicker(1 * time.Second)
	defer ticker.Stop()
	for {
		select {
		case <-s.stopCh:
			return
		case <-ticker.C:
			s.PollOnce()
		}
	}
}

func (s *Service) PollOnce() {
	s.mu.RLock()
	port := s.serverPort
	ownedPID := s.ownedPID
	stopRequested := s.stopRequested
	logPath := s.logPath
	pidPath := s.pidPath
	flags := s.configFlags
	s.mu.RUnlock()

	listenPID := platform.GetTCPPortPID(port)
	activePID := listenPID
	ownedAlive := false

	if ownedPID > 0 {
		st := platform.GetProcessStats(ownedPID)
		if st.Alive {
			ownedAlive = true
			if activePID <= 0 {
				activePID = ownedPID
			}
		} else if listenPID <= 0 && !stopRequested {
			tail := ReadLogTail(logPath, 16384, 80)
			errMsg, errKind := diagnoseCrashLog(tail)
			s.mu.Lock()
			if s.ownedPID == ownedPID && !s.stopRequested {
				s.lastError = errMsg
				s.lastErrorKind = errKind
				s.ownedPID = 0
			}
			s.mu.Unlock()
		}
	}

	healthCode := 0
	healthStatus := ""
	if listenPID > 0 {
		body, code := s.httpGet(fmt.Sprintf("http://127.0.0.1:%d/health", port))
		healthCode = code
		if body != "" {
			var h struct {
				Status string `json:"status"`
			}
			if json.Unmarshal([]byte(body), &h) == nil && h.Status != "" {
				healthStatus = h.Status
			} else if code == 200 {
				healthStatus = "ok"
			} else {
				healthStatus = "loading"
			}
		}
	}

	isHealthy := healthCode == 200 || healthStatus == "ok"
	liveCtx := 0
	activeSlots := 0
	slotCount := 0
	reqProcessing := 0

	if isHealthy && listenPID > 0 {
		s.mu.RLock()
		needMeta := s.cachedMetaPID != listenPID
		skipMetrics := s.metrics501PID == listenPID
		s.mu.RUnlock()

		if needMeta {
			s.fetchStaticMeta(port, listenPID)
		}

		var slotsBody string
		var slotsCode int
		var metBody string
		var metCode int
		var wg sync.WaitGroup
		wg.Add(1)
		go func() {
			defer wg.Done()
			slotsBody, slotsCode = s.httpGet(fmt.Sprintf("http://127.0.0.1:%d/slots", port))
		}()
		if !skipMetrics {
			wg.Add(1)
			go func() {
				defer wg.Done()
				metBody, metCode = s.httpGet(fmt.Sprintf("http://127.0.0.1:%d/metrics", port))
			}()
		}
		wg.Wait()

		if slotsCode == 200 && slotsBody != "" {
			var slots []struct {
				NCtx         int  `json:"n_ctx"`
				IsProcessing bool `json:"is_processing"`
			}
			if json.Unmarshal([]byte(slotsBody), &slots) == nil {
				slotCount = len(slots)
				for _, sl := range slots {
					if liveCtx == 0 && sl.NCtx > 0 {
						liveCtx = sl.NCtx
					}
					if sl.IsProcessing {
						activeSlots++
					}
				}
			}
		}

		if !skipMetrics {
			if metCode == 501 {
				s.mu.Lock()
				s.metrics501PID = listenPID
				s.metricsOn = false
				s.mu.Unlock()
			} else if metCode == 200 && metBody != "" {
				reqProcessing = s.parsePrometheus(listenPID, metBody)
			}
		}
	} else if listenPID <= 0 && !ownedAlive {
		s.mu.Lock()
		s.cachedMetaPID = 0
		s.modelAlias = ""
		s.modelPath = ""
		s.quantization = ""
		s.totalSlots = 0
		s.modalities = Modalities{}
		s.metricsOn = false
		s.mu.Unlock()
	}

	status := "stopped"
	s.mu.RLock()
	lastErr := s.lastError
	metricsOn := s.metricsOn
	s.mu.RUnlock()

	if isHealthy {
		if activeSlots > 0 || reqProcessing > 0 {
			status = "generating"
		} else {
			status = "ready"
		}
	} else if listenPID > 0 || ownedAlive {
		status = "loading"
	} else if lastErr != "" {
		status = "error"
	}

	var uptimePtr *int
	var serverRamPtr *float64
	if activePID > 0 {
		ps := platform.GetProcessStats(activePID)
		if ps.Alive {
			u := ps.UptimeSec
			uptimePtr = &u
			if ps.RAMGB > 0 {
				r := ps.RAMGB
				serverRamPtr = &r
			}
		}
	}

	isOwned := ownedPID > 0 && activePID == ownedPID
	if !isOwned && activePID > 0 && pidPath != "" {
		if raw, err := os.ReadFile(pidPath); err == nil {
			if fp, err := strconv.Atoi(strings.TrimSpace(string(raw))); err == nil && fp == activePID {
				isOwned = true
			}
		}
	}

	loadProgress := 0
	loadStage := ""
	loadMessage := ""
	if status == "loading" || (isHealthy && !metricsOn) {
		tail := ReadLogTail(logPath, 24576, 140)
		if status == "loading" {
			loadProgress, loadStage, loadMessage = parseLoadProgress(tail)
		}
		if isHealthy && !metricsOn && tail != "" {
			s.parseLogSpeedFallback(tail)
		}
	} else if isHealthy {
		loadProgress = 100
		loadStage = "Ready"
		loadMessage = "Listening"
	}

	baseSpecs := platform.BaseSystemSpecs()
	var logSize, logModUnix int64
	if logPath != "" {
		if st, err := os.Stat(logPath); err == nil && !st.IsDir() {
			logSize = st.Size()
			logModUnix = st.ModTime().UnixMilli()
		}
	}

	s.mu.Lock()

	if baseSpecs.UnifiedMemory && !s.hasNvidia {
		s.gpuName = baseSpecs.GPUName
		s.gpuBackend = baseSpecs.GPUBackend
		s.vramUsed = baseSpecs.VRAMUsedMiB
		s.vramTotal = baseSpecs.VRAMTotalMiB
		s.unifiedMem = true
	} else if s.hasNvidia && s.unifiedMem && s.nvidiaRAMDerived && baseSpecs.RAMTotalGB > 0 {
		s.vramTotal = int(math.Round(baseSpecs.RAMTotalGB * 1024.0 * 0.85))
		s.vramUsed = int(math.Round(baseSpecs.RAMUsedGB * 1024.0 * 0.85))
	}

	hasGPU := s.hasNvidia || s.vramTotal > 0 || s.unifiedMem
	vramPct := 0.0
	if hasGPU && s.vramTotal > 0 {
		vramPct = (100.0 * float64(s.vramUsed)) / float64(s.vramTotal)
	}
	ramPct := 0.0
	if baseSpecs.RAMTotalGB > 0 {
		ramPct = (100.0 * baseSpecs.RAMUsedGB) / baseSpecs.RAMTotalGB
	}
	tpsHistVal := 0.0
	if isHealthy {
		tpsHistVal = s.lastDecodeTps
	}

	s.histTps = pushHist(s.histTps, tpsHistVal)
	s.histVram = pushHist(s.histVram, vramPct)
	s.histGpu = pushHist(s.histGpu, float64(s.gpuUtil))
	s.histCpu = pushHist(s.histCpu, baseSpecs.CPUUtil)
	s.histRam = pushHist(s.histRam, ramPct)

	modelName := parseModelHint(flags)
	if isHealthy && s.modelAlias != "" {
		modelName = s.modelAlias
	}
	ctxVal := liveCtx
	if ctxVal <= 0 {
		ctxVal = config.ParseContextFromFlags(flags)
	}
	totSlots := s.totalSlots
	if totSlots <= 0 {
		if slotCount > 0 {
			totSlots = slotCount
		} else {
			totSlots = 1
		}
	}
	actSlots := activeSlots
	if reqProcessing > actSlots {
		actSlots = reqProcessing
	}

	var pidPtr *int
	if activePID > 0 {
		p := activePID
		pidPtr = &p
	}
	var tpsPtr, ptpsPtr *float64
	if isHealthy && s.lastDecodeTps > 0 {
		v := s.lastDecodeTps
		tpsPtr = &v
	}
	if isHealthy && s.lastPrefillTps > 0 {
		v := s.lastPrefillTps
		ptpsPtr = &v
	}
	var vUsedPtr, vTotPtr, gUtilPtr, gTempPtr *int
	var gPowPtr *float64
	if hasGPU && s.vramTotal > 0 {
		vu, vt := s.vramUsed, s.vramTotal
		vUsedPtr, vTotPtr = &vu, &vt
		if s.hasNvidia {
			gu := s.gpuUtil
			gUtilPtr = &gu
		}
		if s.gpuTemp >= 0 {
			gt := s.gpuTemp
			gTempPtr = &gt
		}
		if s.gpuPower >= 0 {
			gp := s.gpuPower
			gPowPtr = &gp
		}
	}

	siliconArch := baseSpecs.SiliconArch
	if s.hasNvidia && (s.unifiedMem || platform.IsNvidiaSparkHardware(baseSpecs.CPUName, s.gpuName, baseSpecs.Arch)) {
		if baseSpecs.Arch == "arm64" {
			siliconArch = "NVIDIA Spark ARM64"
		} else {
			siliconArch = "NVIDIA Spark CUDA"
		}
	}

	backend := s.gpuBackend
	if backend == "" {
		backend = baseSpecs.GPUBackend
	}
	specs := baseSpecs
	specs.HasGPU = hasGPU
	specs.GPUName = s.gpuName
	specs.GPUBackend = backend
	specs.GPUDriver = s.gpuDriver
	specs.CUDAMaxVer = s.cudaMaxVer
	specs.VRAMUsedMiB = s.vramUsed
	specs.VRAMTotalMiB = s.vramTotal
	specs.GPUUtil = s.gpuUtil
	specs.GPUTempC = s.gpuTemp
	specs.GPUPowerW = s.gpuPower
	specs.UnifiedMemory = s.unifiedMem
	specs.SiliconArch = siliconArch

	warn := ""
	if status == "loading" && listenPID > 0 && !isOwned && !ownedAlive {
		warn = fmt.Sprintf("Port %d is held by external PID %d; waiting for health check.", port, listenPID)
	}

	snap := Snapshot{
		Status:             status,
		PID:                pidPtr,
		Owned:              isOwned,
		Port:               port,
		PortInUse:          listenPID > 0,
		Health:             healthStatus,
		Model:              modelName,
		ModelPath:          s.modelPath,
		Quantization:       s.quantization,
		BuildInfo:          s.buildInfo,
		Context:            ctxVal,
		ConfiguredContext:  config.ParseContextFromFlags(flags),
		TotalSlots:         totSlots,
		ActiveSlots:        actSlots,
		Modalities:         s.modalities,
		UptimeSec:          uptimePtr,
		TokensPerSec:       tpsPtr,
		PromptTokensPerSec: ptpsPtr,
		TotalTokens:        int(s.totalPredTokens),
		CachedTokens:       int(s.cachedPromptTok),
		MetricsEnabled:     s.metricsOn,
		VRAMUsedMiB:        vUsedPtr,
		VRAMTotalMiB:       vTotPtr,
		GPUUtil:            gUtilPtr,
		GPUTempC:           gTempPtr,
		GPUPowerW:          gPowPtr,
		GPUName:            s.gpuName,
		GPUBackend:         backend,
		GPUDriver:          s.gpuDriver,
		CUDAMaxVer:         s.cudaMaxVer,
		UnifiedMemory:      s.unifiedMem,
		RAMUsedGB:          baseSpecs.RAMUsedGB,
		RAMTotalGB:         baseSpecs.RAMTotalGB,
		ServerRAMGB:        serverRamPtr,
		CPUUtil:            baseSpecs.CPUUtil,
		CPUName:            baseSpecs.CPUName,
		CPUCores:           baseSpecs.CPUCores,
		OS:                 baseSpecs.OS,
		Arch:               baseSpecs.Arch,
		SiliconArch:        siliconArch,
		LogSize:            logSize,
		LogModUnix:         logModUnix,
		LoadProgress:       loadProgress,
		LoadStage:          loadStage,
		LoadMessage:        loadMessage,
		Warning:            warn,
		LastError:          s.lastError,
		LastErrorKind:      s.lastErrorKind,
		History: History{
			Tps:  copySlice(s.histTps),
			Vram: copySlice(s.histVram),
			Gpu:  copySlice(s.histGpu),
			Cpu:  copySlice(s.histCpu),
			Ram:  copySlice(s.histRam),
		},
		Specs: specs,
	}
	s.latest = snap
	s.mu.Unlock()
	s.broadcast(snap)
}

func (s *Service) GetSnapshot() Snapshot {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.latest
}

func (s *Service) httpGet(u string) (string, int) {
	resp, err := s.client.Get(u)
	if err != nil {
		return "", 0
	}
	defer resp.Body.Close()
	b, _ := io.ReadAll(io.LimitReader(resp.Body, 512*1024))
	return string(b), resp.StatusCode
}

func (s *Service) fetchStaticMeta(port, pid int) {
	propsBody, pCode := s.httpGet(fmt.Sprintf("http://127.0.0.1:%d/props", port))
	modelsBody, _ := s.httpGet(fmt.Sprintf("http://127.0.0.1:%d/v1/models", port))

	var props struct {
		BuildInfo       string `json:"build_info"`
		ModelAlias      string `json:"model_alias"`
		ModelFtype      string `json:"model_ftype"`
		ModelPath       string `json:"model_path"`
		TotalSlots      int    `json:"total_slots"`
		EndpointMetrics bool   `json:"endpoint_metrics"`
		Modalities      struct {
			Vision bool `json:"vision"`
			Video  bool `json:"video"`
		} `json:"modalities"`
		ChatTemplateCaps struct {
			SupportsTools           bool `json:"supports_tools"`
			SupportsReasoningEffort bool `json:"supports_reasoning_effort"`
		} `json:"chat_template_caps"`
	}
	_ = json.Unmarshal([]byte(propsBody), &props)

	alias := props.ModelAlias
	ftype := props.ModelFtype
	if alias == "" || ftype == "" {
		var mods struct {
			Data []struct {
				ID   string `json:"id"`
				Meta struct {
					Ftype string `json:"ftype"`
				} `json:"meta"`
			} `json:"data"`
		}
		if json.Unmarshal([]byte(modelsBody), &mods) == nil && len(mods.Data) > 0 {
			if alias == "" {
				alias = mods.Data[0].ID
			}
			if ftype == "" {
				ftype = mods.Data[0].Meta.Ftype
			}
		}
	}

	s.mu.Lock()
	s.cachedMetaPID = pid
	s.modelAlias = alias
	s.modelPath = props.ModelPath
	s.quantization = ftype
	s.buildInfo = props.BuildInfo
	s.totalSlots = props.TotalSlots
	s.modalities = Modalities{
		Vision:    props.Modalities.Vision,
		Video:     props.Modalities.Video,
		Tools:     props.ChatTemplateCaps.SupportsTools,
		Reasoning: props.ChatTemplateCaps.SupportsReasoningEffort,
	}
	s.metricsOn = props.EndpointMetrics
	if pCode == 200 && !props.EndpointMetrics {
		s.metrics501PID = pid
	} else {
		s.metrics501PID = 0
	}
	s.mu.Unlock()
}

func (s *Service) parsePrometheus(pid int, body string) int {
	reqProc := 0
	predTok, predSec, promptTok, promptSec := -1.0, -1.0, -1.0, -1.0
	gPredTps, gPromptTps, cachedTok := -1.0, -1.0, -1.0

	for _, line := range strings.Split(body, "\n") {
		line = strings.TrimSpace(line)
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		sp := strings.LastIndexByte(line, ' ')
		if sp <= 0 {
			continue
		}
		rawName := line[:sp]
		if br := strings.IndexByte(rawName, '{'); br > 0 {
			rawName = rawName[:br]
		}
		name := strings.TrimPrefix(rawName, "llamacpp:")
		val, err := strconv.ParseFloat(strings.TrimSpace(line[sp+1:]), 64)
		if err != nil {
			continue
		}
		switch name {
		case "tokens_predicted_total":
			predTok = val
		case "tokens_predicted_seconds_total", "predicted_seconds_total":
			predSec = val
		case "prompt_tokens_total":
			promptTok = val
		case "prompt_seconds_total":
			promptSec = val
		case "predicted_tokens_seconds":
			gPredTps = val
		case "prompt_tokens_seconds":
			gPromptTps = val
		case "prompt_tokens_cached_total":
			cachedTok = val
		case "requests_processing":
			reqProc = int(math.Round(val))
		}
	}

	s.mu.Lock()
	defer s.mu.Unlock()
	s.metricsOn = true
	if s.metricsPID != pid {
		s.metricsPID = pid
		s.prevPredTok, s.prevPredSec = predTok, predSec
		s.prevPromptTok, s.prevPromptSec = promptTok, promptSec
	} else {
		if predTok > s.prevPredTok && predSec > s.prevPredSec && s.prevPredTok >= 0 {
			if dt := predSec - s.prevPredSec; dt > 0.0001 {
				s.lastDecodeTps = round2((predTok - s.prevPredTok) / dt)
			}
		}
		if promptTok > s.prevPromptTok && promptSec > s.prevPromptSec && s.prevPromptTok >= 0 {
			if ds := promptSec - s.prevPromptSec; ds > 0.0001 {
				s.lastPrefillTps = round2((promptTok - s.prevPromptTok) / ds)
			}
		}
		s.prevPredTok, s.prevPredSec = predTok, predSec
		s.prevPromptTok, s.prevPromptSec = promptTok, promptSec
	}

	if s.lastDecodeTps <= 0 {
		if gPredTps > 0 {
			s.lastDecodeTps = round2(gPredTps)
		} else if predTok > 0 && predSec > 0 {
			s.lastDecodeTps = round2(predTok / predSec)
		}
	}
	if s.lastPrefillTps <= 0 {
		if gPromptTps > 0 {
			s.lastPrefillTps = round2(gPromptTps)
		} else if promptTok > 0 && promptSec > 0 {
			s.lastPrefillTps = round2(promptTok / promptSec)
		}
	}
	if predTok >= 0 {
		s.totalPredTokens = predTok
	}
	if cachedTok >= 0 {
		s.cachedPromptTok = cachedTok
	}
	return reqProc
}

func (s *Service) parseLogSpeedFallback(tail string) {
	foundDec, foundPre := -1.0, -1.0
	for _, line := range strings.Split(tail, "\n") {
		if m := rePromptEv.FindStringSubmatch(line); len(m) == 2 {
			if v, err := strconv.ParseFloat(m[1], 64); err == nil {
				foundPre = v
			}
			continue
		}
		if m := reDecodeEv.FindStringSubmatch(line); len(m) == 2 {
			if v, err := strconv.ParseFloat(m[1], 64); err == nil {
				foundDec = v
			}
		}
	}
	if foundDec > 0 || foundPre > 0 {
		s.mu.Lock()
		if foundDec > 0 {
			s.lastDecodeTps = round2(foundDec)
		}
		if foundPre > 0 {
			s.lastPrefillTps = round2(foundPre)
		}
		s.mu.Unlock()
	}
}

func ReadLogTail(logPath string, maxBytes int64, maxLines int) string {
	if logPath == "" {
		return ""
	}
	f, err := os.Open(logPath)
	if err != nil {
		return ""
	}
	defer f.Close()
	st, err := f.Stat()
	if err != nil || st.Size() == 0 {
		return ""
	}
	toRead := st.Size()
	if toRead > maxBytes {
		toRead = maxBytes
	}
	if _, err := f.Seek(st.Size()-toRead, io.SeekStart); err != nil {
		return ""
	}
	buf := make([]byte, toRead)
	n, _ := io.ReadFull(f, buf)
	raw := reAnsi.ReplaceAllString(string(buf[:n]), "")
	raw = strings.ReplaceAll(raw, "\r\n", "\n")
	raw = strings.ReplaceAll(raw, "\r", "\n")
	lines := strings.Split(raw, "\n")
	start := 0
	if len(lines) > maxLines {
		start = len(lines) - maxLines
	}
	if start == 0 && int64(n) == maxBytes && len(lines) > 1 {
		start = 1
	}
	return strings.TrimRight(strings.Join(lines[start:], "\n"), "\n")
}

func parseLoadProgress(tail string) (int, string, string) {
	prog := 6
	stage := "Starting"
	msg := "Initializing llama-server"
	for _, line := range strings.Split(tail, "\n") {
		low := strings.ToLower(line)
		if strings.Contains(low, "system_info") || strings.Contains(low, "loading model") || strings.Contains(low, "load_all_data") {
			if prog < 14 {
				prog = 14
			}
			stage = "Reading GGUF"
			msg = "Reading model metadata and architecture"
		}
		if strings.Contains(low, "load_tensors") || strings.Contains(low, "llama_model_load") || strings.Contains(low, "mmap") {
			if prog < 36 {
				prog = 36
			}
			stage = "Mapping Weights"
			msg = "Mapping model weights into host & GPU memory"
		}
		if strings.Contains(low, "offloaded") || strings.Contains(low, "offloading") || strings.Contains(low, "cuda0 model buffer") || strings.Contains(low, "metal") {
			if prog < 56 {
				prog = 56
			}
			stage = "GPU Offload"
			msg = "Offloading layers & cache to GPU"
		}
		if strings.Contains(low, "mmproj") || strings.Contains(low, "multimodal") || strings.Contains(low, "mtmd") || strings.Contains(low, "clip_model_load") {
			if prog < 74 {
				prog = 74
			}
			stage = "Vision Projector"
			msg = "Loading multimodal vision projector"
		}
		if strings.Contains(low, "warming up") || strings.Contains(low, "warmup") {
			if prog < 88 {
				prog = 88
			}
			stage = "Warming Up"
			msg = "Warming up KV cache and compute graphs"
		}
		if strings.Contains(low, "server is listening") || strings.Contains(low, "all slots are idle") || strings.Contains(low, "http server listening") {
			prog = 100
			stage = "Listening"
			msg = "Server ready for requests"
		}
	}
	return prog, stage, msg
}

var reAllocMiB = regexp.MustCompile(`(?i)allocating\s+([0-9]+(?:\.[0-9]+)?)\s*MiB`)

func diagnoseCrashLog(tail string) (string, string) {
	lines := strings.Split(tail, "\n")

	// Priority 1: GPU / System Out-of-Memory (beats generic wrapper lines like "exiting due to model loading error")
	var bestOOMLine string
	var allocMiB float64
	for _, raw := range lines {
		l := strings.TrimSpace(raw)
		if l == "" || strings.HasPrefix(l, "[forge") || strings.HasPrefix(l, "[launcher]") {
			continue
		}
		low := strings.ToLower(l)
		if strings.Contains(low, "out of memory") ||
			strings.Contains(low, "cudamalloc failed") ||
			strings.Contains(low, "failed to allocate cuda") ||
			strings.Contains(low, "failed to allocate metal") ||
			strings.Contains(low, "failed to allocate vulkan") ||
			strings.Contains(low, "failed to allocate compute") {
			if m := reAllocMiB.FindStringSubmatch(l); len(m) == 2 {
				if v, err := strconv.ParseFloat(m[1], 64); err == nil && v > allocMiB {
					allocMiB = v
				}
			}
			if bestOOMLine == "" || strings.Contains(low, "out of memory") || strings.Contains(low, "cudamalloc") {
				bestOOMLine = l
			}
		}
	}
	if bestOOMLine != "" {
		if allocMiB > 0 {
			return fmt.Sprintf("Out of GPU Memory (VRAM): tried to allocate %.0f MiB (%.1f GB) on GPU for this model & context size. Click 'Auto-Fix Memory & Launch' to fit GPU layers & context automatically.", allocMiB, allocMiB/1024.0), "oom"
		}
		return "Out of GPU Memory (VRAM): this model + context window exceeded available GPU memory. Click 'Auto-Fix Memory & Launch' to fit GPU layers & context automatically.", "oom"
	}

	// Priority 2: Newer GGUF architecture unsupported by current llama-server build
	for i := len(lines) - 1; i >= 0; i-- {
		l := strings.TrimSpace(lines[i])
		low := strings.ToLower(l)
		if strings.Contains(low, "unknown model architecture") || strings.Contains(low, "architecture not supported") {
			return "Unsupported model architecture in your current llama-server build — update your engine in Engine & Runtime.", "arch"
		}
	}

	// Priority 3: Missing model / projector file
	for i := len(lines) - 1; i >= 0; i-- {
		l := strings.TrimSpace(lines[i])
		low := strings.ToLower(l)
		if strings.Contains(low, "failed to open gguf") || strings.Contains(low, "no such file") || strings.Contains(low, "cannot open") {
			if len(l) > 240 {
				l = l[:240]
			}
			return l, "file"
		}
	}

	// Priority 4: Invalid CLI flag
	for i := len(lines) - 1; i >= 0; i-- {
		l := strings.TrimSpace(lines[i])
		low := strings.ToLower(l)
		if strings.Contains(low, "invalid argument") || strings.Contains(low, "unknown argument") || strings.Contains(low, "error while handling argument") {
			if len(l) > 240 {
				l = l[:240]
			}
			return l, "flag"
		}
	}

	// Fallback: find last informative error line, skipping generic exit wrappers when a better line exists
	var genericWrap string
	for i := len(lines) - 1; i >= 0; i-- {
		l := strings.TrimSpace(lines[i])
		if l == "" || strings.HasPrefix(l, "[forge") || strings.HasPrefix(l, "[launcher]") {
			continue
		}
		low := strings.ToLower(l)
		isWrap := strings.Contains(low, "exiting due to model loading error") ||
			strings.Contains(low, "cleaning up before exit") ||
			strings.Contains(low, "failed to create context with model") ||
			strings.Contains(low, "failed to create_context with model")
		for _, kw := range []string{"error", "failed", "fatal", "invalid", "exception"} {
			if strings.Contains(low, kw) {
				if len(l) > 260 {
					l = l[:260]
				}
				if isWrap {
					if genericWrap == "" {
						genericWrap = l
					}
					break
				}
				return l, "generic"
			}
		}
	}
	if genericWrap != "" {
		return genericWrap, "generic"
	}
	return "llama-server exited unexpectedly. Check Server Logs for details.", "generic"
}

func parseModelHint(flags string) string {
	if m := reAlias.FindStringSubmatch(flags); len(m) == 2 {
		return m[1]
	}
	if m := reModelArg.FindStringSubmatch(flags); len(m) == 3 {
		p := m[1]
		if p == "" {
			p = m[2]
		}
		base := filepath.Base(p)
		return strings.TrimSuffix(base, filepath.Ext(base))
	}
	return ""
}

func stripLeadingExe(cmd string) string {
	cmd = strings.TrimSpace(cmd)
	if strings.HasPrefix(cmd, `"`) {
		if idx := strings.Index(cmd[1:], `"`); idx >= 0 {
			return strings.TrimSpace(cmd[idx+2:])
		}
	}
	if idx := strings.IndexByte(cmd, ' '); idx > 0 {
		return strings.TrimSpace(cmd[idx+1:])
	}
	return ""
}

func pushHist(arr []float64, v float64) []float64 {
	arr = append(arr, round2(v))
	if len(arr) > histMax {
		arr = arr[len(arr)-histMax:]
	}
	return arr
}

func copySlice(in []float64) []float64 {
	out := make([]float64, len(in))
	copy(out, in)
	return out
}

func round2(v float64) float64 {
	return math.Round(v*100) / 100
}
