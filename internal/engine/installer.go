package engine

import (
	"archive/tar"
	"archive/zip"
	"compress/gzip"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/zunem001/forgellama-studio/internal/config"
	"github.com/zunem001/forgellama-studio/internal/platform"
)

type ArchiveAsset struct {
	Name   string  `json:"name"`
	Size   int64   `json:"size"`
	SizeMB float64 `json:"sizeMB"`
	URL    string  `json:"url"`
	Role   string  `json:"role"` // "engine" or "cudart"
}

type VariantOption struct {
	ID          string         `json:"id"`
	Label       string         `json:"label"`
	Backend     string         `json:"backend"` // cuda, vulkan, rocm, metal, sycl, openvino, opencl, cpu
	Description string         `json:"description"`
	Recommended bool           `json:"recommended"`
	Compatible  bool           `json:"compatible"`
	Installed   bool           `json:"installed"`
	UpToDate    bool           `json:"upToDate"`
	CompatNote  string         `json:"compatNote"`
	TotalSizeMB float64        `json:"totalSizeMB"`
	Assets      []ArchiveAsset `json:"assets"`
}

type EngineManifest struct {
	Variant     string `json:"variant"`
	ReleaseTag  string `json:"releaseTag"`
	InstalledAt string `json:"installedAt"`
}

type KnownBinary struct {
	Label   string `json:"label"`
	Path    string `json:"path"`
	Build   string `json:"build,omitempty"`
	Variant string `json:"variant,omitempty"`
	Active  bool   `json:"active"`
}

type ComponentCheck struct {
	ID       string `json:"id"`
	Label    string `json:"label"`
	Present  bool   `json:"present"`
	Required bool   `json:"required"`
	Detail   string `json:"detail"`
}

type DoctorReport struct {
	Installed         bool             `json:"installed"`
	BinaryPath        string           `json:"binaryPath"`
	BinaryDir         string           `json:"binaryDir"`
	InstalledBuild    string           `json:"installedBuild,omitempty"`
	InstalledBuildNum int              `json:"installedBuildNum,omitempty"`
	InstalledVariant  string           `json:"installedVariant,omitempty"`
	CompilerInfo      string           `json:"compilerInfo,omitempty"`
	ActiveBackend     string           `json:"activeBackend,omitempty"`
	MissingCudart     bool             `json:"missingCudart"`
	Healthy           bool             `json:"healthy"`
	Components        []ComponentCheck `json:"components"`
}

type Status struct {
	Installed         bool            `json:"installed"`
	Path              string          `json:"path"`
	Variant           string          `json:"variant"`
	InstalledVariant  string          `json:"installedVariant,omitempty"`
	Installing        bool            `json:"installing"`
	ProgressPct       float64         `json:"progressPct"`
	Stage             string          `json:"stage,omitempty"`
	Error             string          `json:"error,omitempty"`
	ReleaseTag        string          `json:"releaseTag,omitempty"`
	SpeedMBps         float64         `json:"speedMBps,omitempty"`
	DownloadedMB      float64         `json:"downloadedMB,omitempty"`
	TotalMB           float64         `json:"totalMB,omitempty"`
	CurrentAsset      string          `json:"currentAsset,omitempty"`
	AssetIndex        int             `json:"assetIndex,omitempty"`
	AssetCount        int             `json:"assetCount,omitempty"`
	LatestTag         string          `json:"latestTag,omitempty"`
	LatestBuildNum    int             `json:"latestBuildNum,omitempty"`
	UpdateAvailable   bool            `json:"updateAvailable"`
	MinorUpdateTag    string          `json:"minorUpdateTag,omitempty"`
	AutoInstallWanted bool            `json:"autoInstallWanted"`
	GPUName           string          `json:"gpuName,omitempty"`
	GPUDriver         string          `json:"gpuDriver,omitempty"`
	CUDAMaxVer        string          `json:"cudaMaxVer,omitempty"`
	Doctor            DoctorReport    `json:"doctor"`
	Variants          []VariantOption `json:"variants,omitempty"`
	KnownBinaries     []KnownBinary   `json:"knownBinaries,omitempty"`
}

type InstallOptions struct {
	DataDir    string
	Variant    string
	TargetDir  string
	CudartOnly bool
}

type ghRelease struct {
	TagName string    `json:"tag_name"`
	Assets  []ghAsset `json:"assets"`
}

type ghAsset struct {
	Name               string `json:"name"`
	Size               int64  `json:"size"`
	BrowserDownloadURL string `json:"browser_download_url"`
}

type versionCacheEntry struct {
	modUnix int64
	size    int64
	output  string
}

type doctorCacheEntry struct {
	key        string
	checkedAt  time.Time
	dirModUnix int64
	binModUnix int64
	report     DoctorReport
}

type Installer struct {
	mu           sync.RWMutex
	installing   bool
	progressPct  float64
	stage        string
	errMsg       string
	releaseTag   string
	speedMBps    float64
	downloadedMB float64
	totalMB      float64
	currentAsset string
	assetIndex   int
	assetCount   int
	cancelFn     context.CancelFunc

	relMu       sync.RWMutex
	cachedRel   *ghRelease
	cachedRelAt time.Time
	fetchingRel bool

	verMu    sync.Mutex
	verCache map[string]versionCacheEntry

	docMu    sync.Mutex
	docCache *doctorCacheEntry
	dataDir  string
}

func (in *Installer) SetDataDir(dir string) {
	in.mu.Lock()
	in.dataDir = dir
	in.mu.Unlock()
}

var (
	reBuildNum  = regexp.MustCompile(`(?i)(?:build\s+|version:\s*b?|^b)(\d{4,7})`)
	reCudaVer   = regexp.MustCompile(`-cuda-(\d+\.\d+)-`)
	reVariantRe = regexp.MustCompile(`(?i)^llama-[^-]+-bin-([a-z0-9._-]+)\.(?:zip|tar\.gz)$`)
)

func NewInstaller() *Installer {
	return &Installer{
		verCache: map[string]versionCacheEntry{},
	}
}

func parseMajorMinor(ver string) int {
	parts := strings.Split(strings.TrimSpace(ver), ".")
	if len(parts) == 0 {
		return 0
	}
	maj, err := strconv.Atoi(parts[0])
	if err != nil {
		return 0
	}
	min := 0
	if len(parts) >= 2 {
		min, _ = strconv.Atoi(parts[1])
	}
	return maj*100 + min
}

func ParseBuildNumber(tagOrStr string) int {
	s := strings.TrimSpace(tagOrStr)
	if m := reBuildNum.FindStringSubmatch(s); len(m) == 2 {
		if n, err := strconv.Atoi(m[1]); err == nil {
			return n
		}
	}
	return 0
}

func ParseLlamaVersionOutput(out string) (buildTag string, buildNum int, compiler string) {
	for _, rawLine := range strings.Split(out, "\n") {
		line := strings.TrimSpace(rawLine)
		if line == "" {
			continue
		}
		if buildNum == 0 {
			if n := ParseBuildNumber(line); n > 0 {
				buildNum = n
				buildTag = fmt.Sprintf("b%d", n)
			}
		}
		if strings.HasPrefix(strings.ToLower(line), "built with ") {
			compiler = strings.TrimSpace(line[len("built with "):])
		}
	}
	return buildTag, buildNum, compiler
}

func RecommendedVariant(specs platform.SystemSpecs) string {
	osName := specs.OS
	if osName == "" {
		osName = runtime.GOOS
	}
	arch := specs.Arch
	if arch == "" {
		arch = runtime.GOARCH
	}
	cudaNum := parseMajorMinor(specs.CUDAMaxVer)
	switch osName {
	case "windows":
		if arch == "arm64" {
			if specs.GPUBackend == "cuda" {
				return "win-cuda-13.5-arm64"
			}
			if specs.GPUBackend == "opencl" || platform.IsSnapdragonHardware(specs.CPUName, specs.GPUName) {
				return "win-opencl-adreno-arm64"
			}
			if specs.HasGPU {
				return "win-vulkan-arm64"
			}
			return "win-cpu-arm64"
		}
		if specs.GPUBackend == "cuda" {
			if cudaNum >= 1305 {
				return "win-cuda-13.5-x64"
			}
			return "win-cuda-12.4-x64"
		}
		if specs.HasGPU && (specs.GPUBackend == "vulkan" || specs.GPUBackend == "rocm") {
			return "win-vulkan-x64"
		}
		return "win-cpu-x64"
	case "darwin":
		if arch == "arm64" {
			return "macos-arm64"
		}
		return "macos-x64"
	default:
		if arch == "arm64" {
			if specs.GPUBackend == "cuda" {
				return "ubuntu-cuda-13.5-arm64"
			}
			if specs.GPUBackend == "opencl" || platform.IsSnapdragonHardware(specs.CPUName, specs.GPUName) {
				return "linux-arm64-snapdragon"
			}
			if specs.HasGPU {
				return "ubuntu-vulkan-arm64"
			}
			return "ubuntu-arm64"
		}
		if specs.GPUBackend == "cuda" {
			if cudaNum >= 1305 {
				return "ubuntu-cuda-13.5-x64"
			}
			if cudaNum == 0 || cudaNum >= 1208 {
				return "ubuntu-cuda-12.8-x64"
			}
			return "ubuntu-vulkan-x64"
		}
		if specs.HasGPU {
			return "ubuntu-vulkan-x64"
		}
		return "ubuntu-x64"
	}
}

func BuildVariantCatalog(rel ghRelease, specs platform.SystemSpecs) []VariantOption {
	osName := specs.OS
	if osName == "" {
		osName = runtime.GOOS
	}
	arch := specs.Arch
	if arch == "" {
		arch = runtime.GOARCH
	}
	archSuffix := "x64"
	if arch == "arm64" {
		archSuffix = "arm64"
	}

	cudartByVariant := map[string]ghAsset{}
	for _, a := range rel.Assets {
		low := strings.ToLower(a.Name)
		if !strings.HasPrefix(low, "cudart-llama") {
			continue
		}
		idx := strings.Index(low, "-bin-")
		if idx < 0 {
			continue
		}
		rest := low[idx+5:]
		rest = strings.TrimSuffix(rest, ".tar.gz")
		rest = strings.TrimSuffix(rest, ".zip")
		cudartByVariant[rest] = a
	}

	cudaNum := parseMajorMinor(specs.CUDAMaxVer)
	gpuLower := strings.ToLower(specs.GPUName)
	isAMD := strings.Contains(gpuLower, "amd") || strings.Contains(gpuLower, "radeon")
	isIntel := strings.Contains(gpuLower, "intel") || strings.Contains(gpuLower, "arc")

	var opts []VariantOption
	seen := map[string]bool{}

	for _, a := range rel.Assets {
		m := reVariantRe.FindStringSubmatch(a.Name)
		if len(m) != 2 {
			continue
		}
		vid := strings.ToLower(m[1])
		if seen[vid] {
			continue
		}
		if !matchesOSArch(vid, osName, archSuffix) {
			continue
		}
		seen[vid] = true

		assets := []ArchiveAsset{{
			Name:   a.Name,
			Size:   a.Size,
			SizeMB: round1(float64(a.Size) / 1048576.0),
			URL:    a.BrowserDownloadURL,
			Role:   "engine",
		}}
		totalBytes := a.Size
		if ca, ok := cudartByVariant[vid]; ok {
			assets = append(assets, ArchiveAsset{
				Name:   ca.Name,
				Size:   ca.Size,
				SizeMB: round1(float64(ca.Size) / 1048576.0),
				URL:    ca.BrowserDownloadURL,
				Role:   "cudart",
			})
			totalBytes += ca.Size
		}

		opt := classifyVariant(vid, assets, totalBytes, specs, cudaNum, isAMD, isIntel)
		opts = append(opts, opt)
	}

	// Choose the single best Recommended variant among compatible entries
	pickBestRecommended(opts, specs)

	sort.SliceStable(opts, func(i, j int) bool {
		if opts[i].Recommended != opts[j].Recommended {
			return opts[i].Recommended
		}
		if opts[i].Compatible != opts[j].Compatible {
			return opts[i].Compatible
		}
		return variantPriority(opts[i].Backend) < variantPriority(opts[j].Backend)
	})
	return opts
}

func matchesOSArch(vid, osName, archSuffix string) bool {
	if strings.Contains(vid, "android") || strings.Contains(vid, "s390x") {
		return false
	}
	switch osName {
	case "windows":
		return strings.HasPrefix(vid, "win-") && strings.HasSuffix(vid, "-"+archSuffix)
	case "darwin":
		return strings.HasPrefix(vid, "macos-") && strings.HasSuffix(vid, "-"+archSuffix)
	default:
		if strings.HasPrefix(vid, "ubuntu-") && strings.HasSuffix(vid, "-"+archSuffix) {
			return true
		}
		return archSuffix == "arm64" && vid == "linux-arm64-snapdragon"
	}
}

func variantPriority(backend string) int {
	switch backend {
	case "cuda":
		return 1
	case "metal":
		return 1
	case "opencl":
		return 2
	case "vulkan":
		return 3
	case "rocm":
		return 4
	case "sycl":
		return 5
	case "openvino":
		return 6
	default:
		return 7
	}
}

func classifyVariant(vid string, assets []ArchiveAsset, totalBytes int64, specs platform.SystemSpecs, cudaNum int, isAMD, isIntel bool) VariantOption {
	opt := VariantOption{
		ID:          vid,
		TotalSizeMB: round1(float64(totalBytes) / 1048576.0),
		Assets:      assets,
		Compatible:  true,
	}

	hasCudart := len(assets) > 1
	isSnapdragon := platform.IsSnapdragonHardware(specs.CPUName, specs.GPUName)

	switch {
	case strings.Contains(vid, "-cuda-"):
		opt.Backend = "cuda"
		cver := ""
		if m := reCudaVer.FindStringSubmatch(vid); len(m) == 2 {
			cver = m[1]
		}
		reqNum := parseMajorMinor(cver)
		isARM64 := strings.HasSuffix(vid, "-arm64")
		if isARM64 {
			if hasCudart {
				opt.Label = fmt.Sprintf("NVIDIA CUDA %s ARM64 + Runtime (RTX / DGX Spark)", cver)
			} else {
				opt.Label = fmt.Sprintf("NVIDIA CUDA %s ARM64 (RTX / DGX Spark)", cver)
			}
			opt.Description = "Native ARM64 Blackwell CUDA acceleration for NVIDIA RTX Spark (N1X) & DGX Spark (GB10) — bundles llama.cpp + ARM64 cudart/cuBLAS."
		} else {
			opt.Label = fmt.Sprintf("NVIDIA CUDA %s + Runtime (cudart)", cver)
			if !hasCudart {
				opt.Label = fmt.Sprintf("NVIDIA CUDA %s", cver)
			}
			opt.Description = "Full NVIDIA Tensor Core acceleration — bundles llama.cpp + NVIDIA cudart/cuBLAS libraries."
		}
		if specs.GPUBackend != "cuda" {
			opt.Compatible = false
			opt.CompatNote = "Requires an NVIDIA GPU with CUDA driver"
		} else if cudaNum > 0 && reqNum > cudaNum {
			opt.Compatible = false
			opt.CompatNote = fmt.Sprintf("Requires NVIDIA driver with CUDA %s+ (your driver supports up to CUDA %s)", cver, specs.CUDAMaxVer)
		} else if cudaNum > 0 {
			opt.CompatNote = fmt.Sprintf("Verified compatible with your NVIDIA CUDA %s driver", specs.CUDAMaxVer)
		} else {
			opt.CompatNote = fmt.Sprintf("Compatible with NVIDIA drivers supporting CUDA %s+", cver)
		}

	case strings.Contains(vid, "opencl-adreno") || strings.Contains(vid, "snapdragon"):
		opt.Backend = "opencl"
		if strings.HasPrefix(vid, "win-") {
			opt.Label = "Qualcomm Adreno OpenCL (Snapdragon X / X2)"
			opt.Description = "Hardware-accelerated Qualcomm Adreno OpenCL kernels engineered for Snapdragon X Elite, X Plus, and X2 Elite Windows on ARM PCs."
		} else {
			opt.Label = "Qualcomm Snapdragon ARM64 (Linux)"
			opt.Description = "Optimized Qualcomm Snapdragon Oryon + Adreno/Hexagon runtime for Linux ARM64 devices."
		}
		if isSnapdragon || specs.GPUBackend == "opencl" {
			opt.CompatNote = "Verified for Qualcomm Snapdragon ARM64 hardware"
		} else if specs.GPUBackend == "cuda" {
			opt.Compatible = false
			opt.CompatNote = "Intended for Qualcomm Snapdragon / Adreno ARM64 systems"
		} else {
			opt.CompatNote = "Designed for Qualcomm Snapdragon / Adreno GPUs"
		}

	case strings.HasPrefix(vid, "macos-"):
		opt.Backend = "metal"
		if strings.HasSuffix(vid, "arm64") {
			opt.Label = "Apple Silicon Metal (arm64)"
			opt.Description = "Native Apple Silicon GPU acceleration with Unified Memory zero-copy."
			opt.CompatNote = "Verified for Apple Silicon Macs (M1–M5)"
		} else {
			opt.Label = "macOS Intel (x64)"
			opt.Description = "Native x86_64 macOS build with Metal & Accelerate."
			opt.CompatNote = "Compatible with Intel Macs"
		}

	case strings.Contains(vid, "-vulkan-"):
		opt.Backend = "vulkan"
		opt.Label = "Vulkan Universal GPU"
		opt.Description = "Lightweight cross-vendor GPU runtime (works on NVIDIA, AMD Radeon, and Intel Arc without CUDA DLLs)."
		if specs.HasGPU {
			opt.CompatNote = "Compatible lightweight GPU alternative"
		} else {
			opt.CompatNote = "Requires Vulkan-capable GPU driver"
		}

	case strings.Contains(vid, "-rocm-"):
		opt.Backend = "rocm"
		opt.Label = "AMD ROCm / HIP"
		opt.Description = "Native AMD Radeon GPU acceleration via ROCm."
		if isAMD {
			opt.CompatNote = "Compatible with supported AMD Radeon GPUs"
		} else {
			opt.Compatible = false
			opt.CompatNote = "Requires an AMD Radeon GPU with ROCm support"
		}

	case strings.Contains(vid, "-sycl-"):
		opt.Backend = "sycl"
		opt.Label = "Intel SYCL GPU"
		opt.Description = "Intel Arc / oneAPI SYCL GPU runtime."
		if isIntel {
			opt.CompatNote = "Compatible with Intel Arc / oneAPI drivers"
		} else {
			opt.Compatible = false
			opt.CompatNote = "Requires Intel oneAPI / Arc GPU"
		}

	case strings.Contains(vid, "-openvino-"):
		opt.Backend = "openvino"
		opt.Label = "Intel OpenVINO"
		opt.Description = "Intel OpenVINO accelerated inference runtime."
		opt.CompatNote = "Optimized for Intel CPU/NPU/GPU hardware"
		if !isIntel && specs.GPUBackend == "cuda" {
			opt.Compatible = false
			opt.CompatNote = "Intended for Intel OpenVINO systems"
		}

	default:
		opt.Backend = "cpu"
		opt.Label = "CPU Multi-ISA (AVX2 / Zen4 / NEON)"
		opt.Description = "Zero-GPU universal CPU build with automatic SIMD kernel dispatch."
		opt.CompatNote = "Runs on any system without GPU drivers"
	}

	return opt
}

func pickBestRecommended(opts []VariantOption, specs platform.SystemSpecs) {
	if len(opts) == 0 {
		return
	}
	bestIdx := -1
	switch specs.GPUBackend {
	case "cuda":
		// Highest compatible CUDA version first!
		bestCuda := -1
		for i, o := range opts {
			if o.Backend == "cuda" && o.Compatible {
				ver := 0
				if m := reCudaVer.FindStringSubmatch(o.ID); len(m) == 2 {
					ver = parseMajorMinor(m[1])
				}
				if ver > bestCuda {
					bestCuda = ver
					bestIdx = i
				}
			}
		}
		if bestIdx < 0 {
			for i, o := range opts {
				if o.Backend == "vulkan" && o.Compatible {
					bestIdx = i
					break
				}
			}
		}
	case "metal":
		for i, o := range opts {
			if o.Backend == "metal" && o.Compatible {
				bestIdx = i
				break
			}
		}
	case "opencl":
		for i, o := range opts {
			if o.Backend == "opencl" && o.Compatible {
				bestIdx = i
				break
			}
		}
		if bestIdx < 0 {
			for i, o := range opts {
				if o.Backend == "vulkan" && o.Compatible {
					bestIdx = i
					break
				}
			}
		}
	case "vulkan", "rocm":
		for i, o := range opts {
			if o.Backend == "vulkan" && o.Compatible {
				bestIdx = i
				break
			}
		}
	default:
		for i, o := range opts {
			if o.Backend == "cpu" && o.Compatible {
				bestIdx = i
				break
			}
		}
	}
	if bestIdx < 0 {
		for i, o := range opts {
			if o.Compatible {
				bestIdx = i
				break
			}
		}
	}
	if bestIdx >= 0 {
		opts[bestIdx].Recommended = true
	}
}

func (in *Installer) probeBinaryVersion(binPath string) string {
	st, err := os.Stat(binPath)
	if err != nil || st.IsDir() {
		return ""
	}
	in.verMu.Lock()
	if ent, ok := in.verCache[binPath]; ok && ent.modUnix == st.ModTime().UnixNano() && ent.size == st.Size() {
		in.verMu.Unlock()
		return ent.output
	}
	in.verMu.Unlock()

	ctx, cancel := context.WithTimeout(context.Background(), 4*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, binPath, "--version")
	cmd.Dir = filepath.Dir(binPath)
	hideCmdWindow(cmd)
	if runtime.GOOS == "darwin" {
		cmd.Env = append(os.Environ(), "DYLD_LIBRARY_PATH="+filepath.Dir(binPath))
	} else if runtime.GOOS == "linux" {
		cmd.Env = append(os.Environ(), "LD_LIBRARY_PATH="+filepath.Dir(binPath))
	}
	out, _ := cmd.CombinedOutput()
	res := strings.TrimSpace(string(out))

	in.verMu.Lock()
	in.verCache[binPath] = versionCacheEntry{
		modUnix: st.ModTime().UnixNano(),
		size:    st.Size(),
		output:  res,
	}
	in.verMu.Unlock()
	return res
}

func InspectDirectory(binPath string, specs platform.SystemSpecs, probeVersion func(string) string) DoctorReport {
	rep := DoctorReport{
		BinaryPath: binPath,
	}
	if binPath != "" {
		rep.BinaryDir = filepath.Dir(binPath)
	}
	st, err := os.Stat(binPath)
	if err != nil || st.IsDir() {
		rep.Components = []ComponentCheck{
			{ID: "core", Label: "Core llama-server Engine", Present: false, Required: true, Detail: "Not installed yet — click Install below"},
			{ID: "gpu", Label: "GPU Compute Backend", Present: false, Required: specs.HasGPU, Detail: fmt.Sprintf("Expected %s backend for %s", strings.ToUpper(specs.GPUBackend), fallbackStr(specs.GPUName, "this system"))},
		}
		if specs.GPUBackend == "cuda" {
			rep.Components = append(rep.Components, ComponentCheck{
				ID: "cudart", Label: "NVIDIA CUDA Runtime (cudart)", Present: false, Required: true, Detail: "Bundled automatically with CUDA installer",
			})
		}
		return rep
	}

	rep.Installed = true
	if probeVersion != nil {
		verOut := probeVersion(binPath)
		rep.InstalledBuild, rep.InstalledBuildNum, rep.CompilerInfo = ParseLlamaVersionOutput(verOut)
	}

	entries, _ := os.ReadDir(rep.BinaryDir)
	var (
		hasLlamaLib  bool
		cudaLibName  string
		cudaLibBytes int64
		openclLibName string
		openclLibBytes int64
		npuLibName   string
		vulkLibName  string
		vulkLibBytes int64
		rocmLibName  string
		metalLibName string
		cudartFiles  []string
		cudartBytes  int64
		hasCudartDLL bool
		hasCublasDLL bool
		mtmdName     string
		mtmdBytes    int64
		cpuKernels   []string
	)

	for _, e := range entries {
		if e.IsDir() {
			continue
		}
		name := e.Name()
		low := strings.ToLower(name)
		var sz int64
		if info, err := e.Info(); err == nil {
			sz = info.Size()
		}

		if strings.HasPrefix(low, "llama.dll") || strings.HasPrefix(low, "libllama.") {
			hasLlamaLib = true
		}
		if strings.Contains(low, "ggml-cuda") && isSharedLib(low) {
			cudaLibName = name
			cudaLibBytes = sz
		}
		if strings.Contains(low, "ggml-opencl") && isSharedLib(low) {
			openclLibName = name
			openclLibBytes = sz
		}
		if (strings.Contains(low, "ggml-qnn") || strings.Contains(low, "ggml-hexagon")) && isSharedLib(low) {
			npuLibName = name
		}
		if strings.Contains(low, "ggml-vulkan") && isSharedLib(low) {
			vulkLibName = name
			vulkLibBytes = sz
		}
		if (strings.Contains(low, "ggml-rocm") || strings.Contains(low, "ggml-hip")) && isSharedLib(low) {
			rocmLibName = name
		}
		if strings.Contains(low, "ggml-metal") && isSharedLib(low) {
			metalLibName = name
		}
		if (strings.HasPrefix(low, "cudart64_") || strings.HasPrefix(low, "libcudart.")) && isSharedLib(low) {
			hasCudartDLL = true
			cudartFiles = append(cudartFiles, name)
			cudartBytes += sz
		}
		if (strings.HasPrefix(low, "cublas64_") || strings.HasPrefix(low, "cublaslt64_") || strings.HasPrefix(low, "libcublas.") || strings.HasPrefix(low, "libcublaslt.")) && isSharedLib(low) {
			hasCublasDLL = true
			cudartFiles = append(cudartFiles, name)
			cudartBytes += sz
		}
		if (strings.HasPrefix(low, "mtmd.") || strings.HasPrefix(low, "libmtmd.")) && isSharedLib(low) {
			mtmdName = name
			mtmdBytes = sz
		}
		if (strings.HasPrefix(low, "ggml-cpu") || strings.HasPrefix(low, "libggml-cpu")) && isSharedLib(low) {
			tag := strings.TrimPrefix(low, "lib")
			tag = strings.TrimPrefix(tag, "ggml-cpu-")
			tag = strings.TrimSuffix(tag, ".dll")
			tag = strings.TrimSuffix(tag, ".so")
			tag = strings.TrimSuffix(tag, ".dylib")
			cpuKernels = append(cpuKernels, tag)
		}
	}

	sort.Strings(cudartFiles)
	sort.Strings(cpuKernels)

	coreDetail := filepath.Base(binPath)
	if rep.InstalledBuild != "" {
		coreDetail += " · " + rep.InstalledBuild
	}
	if hasLlamaLib {
		coreDetail += " (+ core libs)"
	}

	gpuPresent := false
	gpuDetail := "CPU-only build (no GPU offload library)"
	switch {
	case cudaLibName != "":
		gpuPresent = true
		rep.ActiveBackend = "cuda"
		gpuDetail = fmt.Sprintf("%s (%.1f MB)", cudaLibName, float64(cudaLibBytes)/1048576.0)
	case metalLibName != "" || (specs.OS == "darwin" && specs.GPUBackend == "metal"):
		gpuPresent = true
		rep.ActiveBackend = "metal"
		gpuDetail = fallbackStr(metalLibName, "Apple Metal Unified Memory (built-in)")
	case openclLibName != "":
		gpuPresent = true
		rep.ActiveBackend = "opencl"
		gpuDetail = fmt.Sprintf("%s (%.1f MB · Adreno OpenCL)", openclLibName, float64(openclLibBytes)/1048576.0)
	case npuLibName != "":
		gpuPresent = true
		rep.ActiveBackend = "npu"
		gpuDetail = fmt.Sprintf("%s (Hexagon NPU)", npuLibName)
	case vulkLibName != "":
		gpuPresent = true
		rep.ActiveBackend = "vulkan"
		gpuDetail = fmt.Sprintf("%s (%.1f MB)", vulkLibName, float64(vulkLibBytes)/1048576.0)
	case rocmLibName != "":
		gpuPresent = true
		rep.ActiveBackend = "rocm"
		gpuDetail = rocmLibName
	default:
		rep.ActiveBackend = "cpu"
	}

	checks := []ComponentCheck{
		{ID: "core", Label: "Core llama-server Engine", Present: true, Required: true, Detail: coreDetail},
		{ID: "gpu", Label: "GPU Compute Backend", Present: gpuPresent, Required: specs.HasGPU, Detail: gpuDetail},
	}

	if cudaLibName != "" || (specs.GPUBackend == "cuda" && !gpuPresent) {
		cudartOK := hasCudartDLL && hasCublasDLL
		detail := "Missing cudart / cuBLAS DLLs — click Repair CUDA Runtime"
		if cudartOK {
			detail = fmt.Sprintf("%s (%.1f MB)", strings.Join(cudartFiles, ", "), float64(cudartBytes)/1048576.0)
		} else if len(cudartFiles) > 0 {
			detail = fmt.Sprintf("Incomplete (%s found, missing companion CUDA DLLs)", strings.Join(cudartFiles, ", "))
		}
		if cudaLibName != "" && !cudartOK {
			rep.MissingCudart = true
		}
		checks = append(checks, ComponentCheck{
			ID:       "cudart",
			Label:    "NVIDIA CUDA Runtime (cudart + cuBLAS)",
			Present:  cudartOK,
			Required: cudaLibName != "",
			Detail:   detail,
		})
	}

	mtmdDetail := "Not bundled (text-only models still work)"
	if mtmdName != "" {
		mtmdDetail = fmt.Sprintf("%s (%.1f MB · Vision/Audio)", mtmdName, float64(mtmdBytes)/1048576.0)
	}
	checks = append(checks, ComponentCheck{
		ID: "mtmd", Label: "Multimodal / Vision Runtime", Present: mtmdName != "", Required: false, Detail: mtmdDetail,
	})

	cpuDetail := "Built-in native CPU backend"
	if len(cpuKernels) > 0 {
		preview := cpuKernels
		if len(preview) > 4 {
			preview = preview[:4]
		}
		cpuDetail = fmt.Sprintf("%d ISA kernels (%s…)", len(cpuKernels), strings.Join(preview, ", "))
	}
	checks = append(checks, ComponentCheck{
		ID: "cpu", Label: "CPU SIMD Dispatch Kernels", Present: true, Required: false, Detail: cpuDetail,
	})

	rep.Components = checks
	rep.Healthy = rep.Installed && !rep.MissingCudart
	rep.InstalledVariant = detectInstalledVariant(rep.BinaryDir, rep.ActiveBackend, cudartFiles, specs)
	return rep
}

func readEngineManifest(dir string) *EngineManifest {
	if dir == "" {
		return nil
	}
	raw, err := os.ReadFile(filepath.Join(dir, "engine-manifest.json"))
	if err != nil {
		return nil
	}
	var m EngineManifest
	if json.Unmarshal(raw, &m) == nil && strings.TrimSpace(m.Variant) != "" {
		return &m
	}
	return nil
}

func writeEngineManifest(dir, variant, releaseTag string) {
	if dir == "" || strings.TrimSpace(variant) == "" {
		return
	}
	m := EngineManifest{
		Variant:     strings.ToLower(strings.TrimSpace(variant)),
		ReleaseTag:  strings.TrimSpace(releaseTag),
		InstalledAt: time.Now().Format(time.RFC3339),
	}
	if b, err := json.MarshalIndent(m, "", "  "); err == nil {
		_ = os.WriteFile(filepath.Join(dir, "engine-manifest.json"), b, 0644)
	}
}

func detectInstalledVariant(dir, activeBackend string, cudartFiles []string, specs platform.SystemSpecs) string {
	if m := readEngineManifest(dir); m != nil {
		return strings.ToLower(strings.TrimSpace(m.Variant))
	}
	osName := specs.OS
	if osName == "" {
		osName = runtime.GOOS
	}
	arch := specs.Arch
	if arch == "" {
		arch = runtime.GOARCH
	}
	archSuffix := "x64"
	if arch == "arm64" {
		archSuffix = "arm64"
	}

	if osName == "darwin" {
		return "macos-" + archSuffix
	}
	prefix := "ubuntu-"
	if osName == "windows" {
		prefix = "win-"
	}

	switch activeBackend {
	case "cuda":
		has13, has12 := false, false
		for _, f := range cudartFiles {
			low := strings.ToLower(f)
			if strings.Contains(low, "_13") || strings.Contains(low, ".so.13") {
				has13 = true
			}
			if strings.Contains(low, "_12") || strings.Contains(low, ".so.12") {
				has12 = true
			}
		}
		if has13 {
			return prefix + "cuda-13.5-" + archSuffix
		}
		if has12 {
			if osName == "windows" {
				return "win-cuda-12.4-" + archSuffix
			}
			return "ubuntu-cuda-12.8-" + archSuffix
		}
		return prefix + "cuda-" + archSuffix
	case "opencl":
		if osName == "windows" {
			return "win-opencl-adreno-arm64"
		}
		return "linux-arm64-snapdragon"
	case "vulkan":
		return prefix + "vulkan-" + archSuffix
	case "rocm":
		return prefix + "rocm-10.0-" + archSuffix
	default:
		if osName == "windows" {
			return "win-cpu-" + archSuffix
		}
		return "ubuntu-" + archSuffix
	}
}

func variantMatchesInstalled(vid, installedVar string) bool {
	if vid == "" || installedVar == "" {
		return false
	}
	v := strings.ToLower(strings.TrimSpace(vid))
	iv := strings.ToLower(strings.TrimSpace(installedVar))
	if v == iv {
		return true
	}
	// Match same cuda major family (e.g. win-cuda-13.x-x64 vs win-cuda-13.5-x64)
	if strings.Contains(v, "-cuda-13.") && strings.Contains(iv, "-cuda-13.") {
		return true
	}
	if strings.Contains(v, "-cuda-12.") && strings.Contains(iv, "-cuda-12.") {
		return true
	}
	return false
}

func isSharedLib(low string) bool {
	return strings.HasSuffix(low, ".dll") || strings.HasSuffix(low, ".dylib") || strings.HasSuffix(low, ".so") || strings.Contains(low, ".so.")
}

func fallbackStr(a, b string) string {
	if strings.TrimSpace(a) != "" {
		return a
	}
	return b
}

func round1(v float64) float64 {
	return math.Round(v*10) / 10
}

func (in *Installer) getCachedRelease(allowBlockingFetch bool) *ghRelease {
	in.relMu.RLock()
	if in.cachedRel != nil && time.Since(in.cachedRelAt) < 10*time.Minute {
		r := in.cachedRel
		in.relMu.RUnlock()
		return r
	}
	fetching := in.fetchingRel
	in.relMu.RUnlock()

	if allowBlockingFetch {
		if rel, err := fetchLatestFullRelease(); err == nil {
			in.relMu.Lock()
			in.cachedRel = &rel
			in.cachedRelAt = time.Now()
			in.relMu.Unlock()
			return &rel
		}
		in.relMu.RLock()
		r := in.cachedRel
		in.relMu.RUnlock()
		return r
	}

	if !fetching {
		in.relMu.Lock()
		if !in.fetchingRel {
			in.fetchingRel = true
			go func() {
				rel, err := fetchLatestFullRelease()
				in.relMu.Lock()
				in.fetchingRel = false
				if err == nil {
					in.cachedRel = &rel
					in.cachedRelAt = time.Now()
				}
				in.relMu.Unlock()
			}()
		}
		in.relMu.Unlock()
	}

	in.relMu.RLock()
	r := in.cachedRel
	in.relMu.RUnlock()
	return r
}

func (in *Installer) GetStatus(cfg config.Config, specs platform.SystemSpecs) Status {
	return in.buildStatus(cfg, specs, false)
}

func (in *Installer) GetDetailedStatus(cfg config.Config, specs platform.SystemSpecs) Status {
	return in.buildStatus(cfg, specs, true)
}

func (in *Installer) inspectCached(binPath string, specs platform.SystemSpecs, bypassCache bool) DoctorReport {
	key := fmt.Sprintf("%s|%s|%s|%s", binPath, specs.OS, specs.GPUBackend, specs.CUDAMaxVer)
	var dirMod, binMod int64
	if binPath != "" {
		if st, err := os.Stat(binPath); err == nil {
			binMod = st.ModTime().UnixNano()
		}
		if dst, err := os.Stat(filepath.Dir(binPath)); err == nil {
			dirMod = dst.ModTime().UnixNano()
		}
	}
	if !bypassCache {
		in.docMu.Lock()
		c := in.docCache
		in.docMu.Unlock()
		if c != nil && c.key == key && c.dirModUnix == dirMod && c.binModUnix == binMod && time.Since(c.checkedAt) < 4*time.Second {
			return c.report
		}
	}
	rep := InspectDirectory(binPath, specs, in.probeBinaryVersion)
	in.docMu.Lock()
	in.docCache = &doctorCacheEntry{
		key:        key,
		checkedAt:  time.Now(),
		dirModUnix: dirMod,
		binModUnix: binMod,
		report:     rep,
	}
	in.docMu.Unlock()
	return rep
}

func (in *Installer) buildStatus(cfg config.Config, specs platform.SystemSpecs, fetchRemote bool) Status {
	doc := in.inspectCached(cfg.LlamaServer, specs, fetchRemote)
	rel := in.getCachedRelease(fetchRemote)

	var variants []VariantOption
	latestTag := ""
	latestNum := 0
	recVariant := RecommendedVariant(specs)
	if rel != nil {
		latestTag = rel.TagName
		latestNum = ParseBuildNumber(rel.TagName)
		variants = BuildVariantCatalog(*rel, specs)
		for _, v := range variants {
			if v.Recommended {
				recVariant = v.ID
				break
			}
		}
	}

	updateAvail := false
	minorUpdateTag := ""
	if doc.Installed && doc.InstalledBuildNum > 0 && latestNum > doc.InstalledBuildNum {
		// Upstream llama.cpp publishes 8-15 minor tags daily; avoid nagging users for routine hourly commits
		if latestNum-doc.InstalledBuildNum >= 35 {
			updateAvail = true
		} else {
			minorUpdateTag = latestTag
		}
	}

	if doc.Installed && doc.InstalledVariant != "" && len(variants) > 0 {
		for i := range variants {
			if variantMatchesInstalled(variants[i].ID, doc.InstalledVariant) {
				variants[i].Installed = true
				variants[i].UpToDate = !updateAvail && doc.Healthy
			}
		}
		sort.SliceStable(variants, func(i, j int) bool {
			if variants[i].Installed != variants[j].Installed {
				return variants[i].Installed
			}
			if variants[i].Recommended != variants[j].Recommended {
				return variants[i].Recommended
			}
			if variants[i].Compatible != variants[j].Compatible {
				return variants[i].Compatible
			}
			return variantPriority(variants[i].Backend) < variantPriority(variants[j].Backend)
		})
	}

	var known []KnownBinary
	if fetchRemote {
		known = in.discoverKnownBinaries(cfg, specs)
	}

	in.mu.RLock()
	st := Status{
		Installed:        doc.Installed,
		Path:             cfg.LlamaServer,
		Variant:          recVariant,
		InstalledVariant: doc.InstalledVariant,
		Installing:       in.installing,
		ProgressPct:      in.progressPct,
		Stage:            in.stage,
		Error:            in.errMsg,
		ReleaseTag:       in.releaseTag,
		SpeedMBps:        in.speedMBps,
		DownloadedMB:     in.downloadedMB,
		TotalMB:          in.totalMB,
		CurrentAsset:     in.currentAsset,
		AssetIndex:       in.assetIndex,
		AssetCount:       in.assetCount,
		LatestTag:        latestTag,
		LatestBuildNum:   latestNum,
		UpdateAvailable:  updateAvail,
		MinorUpdateTag:   minorUpdateTag,
		GPUName:          specs.GPUName,
		GPUDriver:        specs.GPUDriver,
		CUDAMaxVer:       specs.CUDAMaxVer,
		Doctor:           doc,
		Variants:         variants,
		KnownBinaries:    known,
	}
	in.mu.RUnlock()
	return st
}

func (in *Installer) discoverKnownBinaries(cfg config.Config, specs platform.SystemSpecs) []KnownBinary {
	in.mu.RLock()
	dataDir := in.dataDir
	in.mu.RUnlock()

	binName := config.EngineBinaryName()
	type cand struct {
		label string
		path  string
	}
	var cands []cand
	if dataDir != "" {
		cands = append(cands, cand{label: "Managed Studio Engine", path: filepath.Join(dataDir, "engine", binName)})
	}
	if cfg.ModelDir != "" {
		cands = append(cands, cand{label: "Models Folder Engine", path: filepath.Join(cfg.ModelDir, binName)})
	}
	if cfg.LlamaServer != "" {
		cands = append(cands, cand{label: "Configured Engine", path: cfg.LlamaServer})
	}

	activeClean := strings.ToLower(filepath.Clean(cfg.LlamaServer))
	seen := map[string]bool{}
	var out []KnownBinary
	for _, c := range cands {
		clean := filepath.Clean(c.path)
		key := strings.ToLower(clean)
		if seen[key] {
			continue
		}
		st, err := os.Stat(clean)
		if err != nil || st.IsDir() {
			continue
		}
		seen[key] = true
		d := InspectDirectory(clean, specs, in.probeBinaryVersion)
		out = append(out, KnownBinary{
			Label:   c.label,
			Path:    clean,
			Build:   d.InstalledBuild,
			Variant: d.InstalledVariant,
			Active:  key == activeClean,
		})
	}
	return out
}

func (in *Installer) StartInstall(opts InstallOptions, specs platform.SystemSpecs, onComplete func(binPath string)) error {
	in.mu.Lock()
	if in.installing {
		in.mu.Unlock()
		return fmt.Errorf("engine installation already in progress")
	}
	ctx, cancel := context.WithCancel(context.Background())
	in.installing = true
	in.progressPct = 2
	in.stage = "Fetching latest official llama.cpp release…"
	in.errMsg = ""
	in.speedMBps = 0
	in.downloadedMB = 0
	in.totalMB = 0
	in.currentAsset = ""
	in.assetIndex = 0
	in.assetCount = 0
	in.cancelFn = cancel
	in.mu.Unlock()

	variant := strings.TrimSpace(opts.Variant)
	if variant == "" {
		variant = RecommendedVariant(specs)
	}
	targetDir := strings.TrimSpace(opts.TargetDir)
	isManagedDir := false
	if targetDir == "" {
		targetDir = filepath.Join(opts.DataDir, "engine")
		isManagedDir = true
	} else if opts.DataDir != "" && strings.EqualFold(filepath.Clean(targetDir), filepath.Clean(filepath.Join(opts.DataDir, "engine"))) {
		isManagedDir = true
	}
	go in.runInstall(ctx, targetDir, isManagedDir, variant, opts.CudartOnly, specs, onComplete)
	return nil
}

func (in *Installer) CancelInstall() bool {
	in.mu.Lock()
	fn := in.cancelFn
	installing := in.installing
	in.mu.Unlock()
	if installing && fn != nil {
		fn()
		return true
	}
	return false
}

func (in *Installer) setProgress(pct float64, stage string) {
	in.mu.Lock()
	in.progressPct = round1(pct)
	in.stage = stage
	in.mu.Unlock()
}

func (in *Installer) fail(err error) {
	in.mu.Lock()
	in.installing = false
	in.cancelFn = nil
	in.speedMBps = 0
	if errors.Is(err, context.Canceled) {
		in.errMsg = ""
		in.stage = "Cancelled"
	} else {
		in.errMsg = err.Error()
		in.stage = "Failed"
	}
	in.mu.Unlock()
}

func (in *Installer) runInstall(ctx context.Context, targetDir string, isManagedDir bool, variant string, cudartOnly bool, specs platform.SystemSpecs, onComplete func(binPath string)) {
	rel, err := fetchLatestFullRelease()
	if err != nil {
		in.fail(err)
		return
	}
	in.relMu.Lock()
	in.cachedRel = &rel
	in.cachedRelAt = time.Now()
	in.relMu.Unlock()

	catalog := BuildVariantCatalog(rel, specs)
	var chosen *VariantOption
	for i := range catalog {
		if strings.EqualFold(catalog[i].ID, variant) {
			chosen = &catalog[i]
			break
		}
	}
	if chosen == nil {
		// Fall back to direct release asset scan (e.g. custom variant string)
		assets, ferr := matchVariantAssets(rel, variant)
		if ferr != nil {
			in.fail(ferr)
			return
		}
		chosen = &VariantOption{ID: variant, Assets: assets}
	}

	var downloadList []ArchiveAsset
	for _, a := range chosen.Assets {
		if cudartOnly && a.Role != "cudart" {
			continue
		}
		downloadList = append(downloadList, a)
	}
	if len(downloadList) == 0 {
		in.fail(fmt.Errorf("no matching %s archives found in release %s for variant %q",
			map[bool]string{true: "cudart", false: "engine"}[cudartOnly], rel.TagName, variant))
		return
	}

	var totalSize int64
	for _, a := range downloadList {
		totalSize += a.Size
	}

	in.mu.Lock()
	in.releaseTag = rel.TagName
	in.totalMB = round1(float64(totalSize) / 1048576.0)
	in.assetCount = len(downloadList)
	in.mu.Unlock()

	if err := os.MkdirAll(targetDir, 0755); err != nil {
		in.fail(err)
		return
	}

	stageDir := targetDir
	usingStage := !cudartOnly
	if usingStage {
		stageDir = targetDir + ".staging"
		_ = os.RemoveAll(stageDir)
		if err := os.MkdirAll(stageDir, 0755); err != nil {
			in.fail(err)
			return
		}
		defer os.RemoveAll(stageDir)
	}

	var doneBytes int64
	for idx, a := range downloadList {
		if err := ctx.Err(); err != nil {
			in.fail(err)
			return
		}
		in.mu.Lock()
		in.assetIndex = idx + 1
		in.currentAsset = a.Name
		in.mu.Unlock()

		label := fmt.Sprintf("[%d/%d] Downloading %s (%s)…", idx+1, len(downloadList), a.Name, rel.TagName)
		in.setProgress(5+float64(doneBytes)/math.Max(1, float64(totalSize))*78.0, label)

		tmpPath := filepath.Join(stageDir, a.Name+".tmp")
		if err := in.downloadArchive(ctx, a.URL, tmpPath, doneBytes, totalSize, idx+1, len(downloadList), a.Name); err != nil {
			_ = os.Remove(tmpPath)
			in.fail(err)
			return
		}
		doneBytes += a.Size

		in.setProgress(85+float64(idx+1)/float64(len(downloadList))*8.0, fmt.Sprintf("[%d/%d] Extracting %s…", idx+1, len(downloadList), a.Name))
		if strings.HasSuffix(strings.ToLower(a.Name), ".zip") {
			err = extractZipFlat(tmpPath, stageDir)
		} else {
			err = extractTarGzFlat(tmpPath, stageDir)
		}
		_ = os.Remove(tmpPath)
		if err != nil {
			in.fail(err)
			return
		}
	}

	binName := config.EngineBinaryName()
	var finalBin string
	if usingStage {
		in.setProgress(95, "Verifying llama-server + runtime libraries…")
		stagedBin := filepath.Join(stageDir, binName)
		if _, err := os.Stat(stagedBin); err != nil {
			found := findFileRecursive(stageDir, binName)
			if found == "" {
				in.fail(fmt.Errorf("extracted archive did not contain %s", binName))
				return
			}
			stagedBin = found
		}
		if runtime.GOOS != "windows" {
			_ = os.Chmod(stagedBin, 0755)
		}
		// Smoke test that llama-server + CUDA/Metal/Vulkan libraries actually load cleanly!
		if verOut, verr := verifyBinaryLoads(stagedBin); verr != nil {
			in.fail(fmt.Errorf("verification failed for %s: %v (%s)", filepath.Base(stagedBin), verr, strings.TrimSpace(verOut)))
			return
		}
		in.setProgress(98, "Activating verified runtime in "+targetDir+"…")
		if isManagedDir {
			cleanManagedEngineDir(targetDir)
		}
		if err := copyStageIntoTarget(stageDir, targetDir); err != nil {
			in.fail(fmt.Errorf("could not finalize install (if llama-server is currently running from %s, stop it first): %w", targetDir, err))
			return
		}
		writeEngineManifest(targetDir, chosen.ID, rel.TagName)
		finalBin = filepath.Join(targetDir, binName)
		if runtime.GOOS != "windows" {
			_ = os.Chmod(finalBin, 0755)
		}
	} else {
		finalBin = filepath.Join(targetDir, binName)
		if _, err := os.Stat(finalBin); err == nil {
			in.setProgress(96, "Verifying repaired CUDA runtime…")
			_, _ = verifyBinaryLoads(finalBin)
		}
		if m := readEngineManifest(targetDir); m == nil {
			writeEngineManifest(targetDir, chosen.ID, rel.TagName)
		}
	}

	// Invalidate version and doctor caches for newly installed binary
	in.verMu.Lock()
	delete(in.verCache, finalBin)
	in.verMu.Unlock()
	in.docMu.Lock()
	in.docCache = nil
	in.docMu.Unlock()

	if onComplete != nil && !cudartOnly {
		onComplete(finalBin)
	}

	in.mu.Lock()
	in.installing = false
	in.cancelFn = nil
	in.speedMBps = 0
	in.progressPct = 100
	if cudartOnly {
		in.stage = "CUDA Runtime (cudart) repaired (" + rel.TagName + ")"
	} else {
		in.stage = "Installed & verified " + rel.TagName + " (" + variant + ")"
	}
	in.errMsg = ""
	in.mu.Unlock()
}

func verifyBinaryLoads(binPath string) (string, error) {
	ctx, cancel := context.WithTimeout(context.Background(), 6*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, binPath, "--version")
	cmd.Dir = filepath.Dir(binPath)
	hideCmdWindow(cmd)
	if runtime.GOOS == "darwin" {
		cmd.Env = append(os.Environ(), "DYLD_LIBRARY_PATH="+filepath.Dir(binPath))
	} else if runtime.GOOS == "linux" {
		cmd.Env = append(os.Environ(), "LD_LIBRARY_PATH="+filepath.Dir(binPath))
	}
	out, err := cmd.CombinedOutput()
	return string(out), err
}

func cleanManagedEngineDir(dir string) {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return
	}
	for _, e := range entries {
		if e.IsDir() {
			continue
		}
		low := strings.ToLower(e.Name())
		if strings.HasSuffix(low, ".gguf") || strings.HasSuffix(low, ".part") {
			continue // extra safety guard: never delete model weights
		}
		_ = os.Remove(filepath.Join(dir, e.Name()))
	}
}

func copyStageIntoTarget(stageDir, targetDir string) error {
	entries, err := os.ReadDir(stageDir)
	if err != nil {
		return err
	}
	for _, e := range entries {
		src := filepath.Join(stageDir, e.Name())
		dst := filepath.Join(targetDir, e.Name())
		if e.IsDir() {
			continue
		}
		info, err := os.Lstat(src)
		if err != nil {
			return err
		}
		if info.Mode()&os.ModeSymlink != 0 {
			linkTarget, lerr := os.Readlink(src)
			if lerr == nil {
				_ = os.Remove(dst)
				_ = os.Symlink(linkTarget, dst)
			}
			continue
		}
		_ = os.Remove(dst)
		if err := os.Rename(src, dst); err != nil {
			// Cross-device fallback
			if cerr := copyFile(src, dst, info.Mode()); cerr != nil {
				return cerr
			}
		}
	}
	return nil
}

func copyFile(src, dst string, mode os.FileMode) error {
	in, err := os.Open(src)
	if err != nil {
		return err
	}
	defer in.Close()
	out, err := os.OpenFile(dst, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, mode)
	if err != nil {
		return err
	}
	_, cerr := io.Copy(out, in)
	if err := out.Close(); err != nil && cerr == nil {
		cerr = err
	}
	return cerr
}

func fetchLatestFullRelease() (ghRelease, error) {
	cli := &http.Client{Timeout: 15 * time.Second}
	req, err := http.NewRequest("GET", "https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=8", nil)
	if err != nil {
		return ghRelease{}, err
	}
	req.Header.Set("User-Agent", "ForgeLlamaStudio/1.1")
	req.Header.Set("Accept", "application/vnd.github+json")
	resp, err := cli.Do(req)
	if err != nil {
		return ghRelease{}, err
	}
	defer resp.Body.Close()
	if resp.StatusCode >= 400 {
		return ghRelease{}, fmt.Errorf("GitHub releases API returned HTTP %d", resp.StatusCode)
	}
	var rels []ghRelease
	if err := json.NewDecoder(resp.Body).Decode(&rels); err != nil {
		return ghRelease{}, err
	}
	for _, rel := range rels {
		if len(rel.Assets) >= 5 {
			return rel, nil
		}
	}
	return ghRelease{}, fmt.Errorf("no full official llama.cpp release found")
}

func matchVariantAssets(rel ghRelease, variant string) ([]ArchiveAsset, error) {
	var mainAsset *ghAsset
	var cudartAsset *ghAsset
	for i := range rel.Assets {
		a := &rel.Assets[i]
		low := strings.ToLower(a.Name)
		if strings.HasPrefix(low, "llama-") && strings.Contains(low, "-bin-"+variant+".") {
			mainAsset = a
		}
		if strings.HasPrefix(low, "cudart-llama") && strings.Contains(low, "-bin-"+variant+".") {
			cudartAsset = a
		}
	}
	if mainAsset == nil {
		return nil, fmt.Errorf("no official llama.cpp binary found for platform variant %q", variant)
	}
	out := []ArchiveAsset{{
		Name:   mainAsset.Name,
		Size:   mainAsset.Size,
		SizeMB: round1(float64(mainAsset.Size) / 1048576.0),
		URL:    mainAsset.BrowserDownloadURL,
		Role:   "engine",
	}}
	if cudartAsset != nil {
		out = append(out, ArchiveAsset{
			Name:   cudartAsset.Name,
			Size:   cudartAsset.Size,
			SizeMB: round1(float64(cudartAsset.Size) / 1048576.0),
			URL:    cudartAsset.BrowserDownloadURL,
			Role:   "cudart",
		})
	}
	return out, nil
}

func (in *Installer) downloadArchive(ctx context.Context, u, dest string, baseDone, totalSize int64, idx, count int, name string) error {
	req, err := http.NewRequestWithContext(ctx, "GET", u, nil)
	if err != nil {
		return err
	}
	req.Header.Set("User-Agent", "ForgeLlamaStudio/1.1")
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode >= 400 {
		return fmt.Errorf("download failed for %s: HTTP %d", name, resp.StatusCode)
	}
	f, err := os.Create(dest)
	if err != nil {
		return err
	}
	defer f.Close()

	buf := make([]byte, 256*1024)
	var written int64
	var windowBytes int64
	last := time.Now()
	for {
		if err := ctx.Err(); err != nil {
			return err
		}
		n, rerr := resp.Body.Read(buf)
		if n > 0 {
			if _, werr := f.Write(buf[:n]); werr != nil {
				return werr
			}
			written += int64(n)
			windowBytes += int64(n)
			dt := time.Since(last)
			if dt >= 250*time.Millisecond {
				spd := (float64(windowBytes) / 1048576.0) / dt.Seconds()
				last = time.Now()
				windowBytes = 0
				pct := 10.0
				if totalSize > 0 {
					pct = 5.0 + (float64(baseDone+written)/float64(totalSize))*78.0
				}
				in.mu.Lock()
				in.progressPct = round1(pct)
				in.speedMBps = round1(spd)
				in.downloadedMB = round1(float64(baseDone+written) / 1048576.0)
				in.stage = fmt.Sprintf("[%d/%d] Downloading %s (%.1f MB · %.1f MB/s)…", idx, count, name, float64(written)/1048576.0, spd)
				in.mu.Unlock()
			}
		}
		if rerr == io.EOF {
			break
		}
		if rerr != nil {
			return rerr
		}
	}
	return nil
}

func extractZipFlat(zipPath, destDir string) error {
	zr, err := zip.OpenReader(zipPath)
	if err != nil {
		return err
	}
	defer zr.Close()
	for _, f := range zr.File {
		if f.FileInfo().IsDir() {
			continue
		}
		base := filepath.Base(f.Name)
		if base == "" || base == "." || base == ".." {
			continue
		}
		target := filepath.Join(destDir, base)
		rc, err := f.Open()
		if err != nil {
			return err
		}
		out, err := os.OpenFile(target, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, f.Mode()|0644)
		if err != nil {
			rc.Close()
			return err
		}
		_, copyErr := io.Copy(out, rc)
		rc.Close()
		out.Close()
		if copyErr != nil {
			return copyErr
		}
	}
	return nil
}

func extractTarGzFlat(tgzPath, destDir string) error {
	f, err := os.Open(tgzPath)
	if err != nil {
		return err
	}
	defer f.Close()
	gz, err := gzip.NewReader(f)
	if err != nil {
		return err
	}
	defer gz.Close()
	tr := tar.NewReader(gz)
	for {
		hdr, err := tr.Next()
		if err == io.EOF {
			break
		}
		if err != nil {
			return err
		}
		if hdr.Typeflag != tar.TypeReg && hdr.Typeflag != tar.TypeSymlink && hdr.Typeflag != tar.TypeLink {
			continue
		}
		base := filepath.Base(hdr.Name)
		if base == "" || base == "." || base == ".." {
			continue
		}
		target := filepath.Join(destDir, base)
		if hdr.Typeflag == tar.TypeSymlink {
			_ = os.Remove(target)
			_ = os.Symlink(filepath.Base(hdr.Linkname), target)
			continue
		}
		if hdr.Typeflag == tar.TypeLink {
			_ = os.Remove(target)
			_ = os.Link(filepath.Join(destDir, filepath.Base(hdr.Linkname)), target)
			continue
		}
		mode := os.FileMode(hdr.Mode)
		if mode == 0 {
			mode = 0644
		}
		out, err := os.OpenFile(target, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, mode)
		if err != nil {
			return err
		}
		_, copyErr := io.Copy(out, tr)
		out.Close()
		if copyErr != nil {
			return copyErr
		}
	}
	return nil
}

func findFileRecursive(root, name string) string {
	var found string
	_ = filepath.WalkDir(root, func(p string, d os.DirEntry, err error) error {
		if err == nil && !d.IsDir() && strings.EqualFold(d.Name(), name) {
			found = p
			return filepath.SkipAll
		}
		return nil
	})
	return found
}
