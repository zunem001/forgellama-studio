package advisor

import (
	"fmt"
	"math"
	"strings"

	"github.com/zunem001/forgellama-studio/internal/platform"
)

type QuantOption struct {
	Quant  string
	SizeGB float64
	Match  string // substring to highlight in HF repo quant picker
}

type CatalogEntry struct {
	ID            string
	Name          string
	Family        string
	RepoID        string
	Category      string // fast, reasoning, coding, vision, light
	Architecture  string // e.g. "Dense 4B", "MoE 35B · 3B Active"
	ActiveParamsB float64
	TotalParamsB  float64
	IsMoE         bool
	Vision        bool
	Summary       string
	Tags          []string
	Quants        []QuantOption
}

type HardwareProfile struct {
	OS              string  `json:"os"`
	Arch            string  `json:"arch"`
	SiliconArch     string  `json:"siliconArch,omitempty"`
	CPUName         string  `json:"cpuName"`
	CPUCores        int     `json:"cpuCores"`
	GPUName         string  `json:"gpuName"`
	GPUBackend      string  `json:"gpuBackend"`
	UnifiedMemory   bool    `json:"unifiedMemory"`
	VRAMTotalGB     float64 `json:"vramTotalGB"`
	RAMTotalGB      float64 `json:"ramTotalGB"`
	DiskFreeGB      float64 `json:"diskFreeGB"`
	FastGPUBudgetGB float64 `json:"fastGpuBudgetGB"`
	HybridBudgetGB  float64 `json:"hybridBudgetGB"`
	TierName        string  `json:"tierName"`
	Summary         string  `json:"summary"`
}

type Recommendation struct {
	ID               string   `json:"id"`
	Name             string   `json:"name"`
	Family           string   `json:"family"`
	RepoID           string   `json:"repoId"`
	Category         string   `json:"category"`
	Architecture     string   `json:"architecture"`
	IsMoE            bool     `json:"isMoE"`
	Vision           bool     `json:"vision"`
	Summary          string   `json:"summary"`
	Tags             []string `json:"tags"`
	RecommendedQuant string   `json:"recommendedQuant"`
	QuantMatch       string   `json:"quantMatch"`
	SizeGB           float64  `json:"sizeGB"`
	Status           string   `json:"status"` // effortless, hybrid_smooth, stretch, unsupported
	StatusLabel      string   `json:"statusLabel"`
	EstTokPerSec     string   `json:"estTokPerSec"`
	MemoryNote       string   `json:"memoryNote"`
	FootprintPct     int      `json:"footprintPct"`
	FitsDisk         bool     `json:"fitsDisk"`
	Installed        bool     `json:"installed"`
	Score            int      `json:"score"`
}

type Report struct {
	Hardware        HardwareProfile  `json:"hardware"`
	Recommendations []Recommendation `json:"recommendations"`
}

var Catalog = []CatalogEntry{
	{
		ID: "gemma-4-e4b", Name: "Gemma 4 E4B", Family: "Google", RepoID: "unsloth/gemma-4-E4B-it-GGUF",
		Category: "fast", Architecture: "Dense 4B · Multimodal", ActiveParamsB: 4.5, TotalParamsB: 4.5, Vision: true,
		Summary: "Blazing-fast everyday assistant with 128K context, tool calling, and native vision.",
		Tags:    []string{"Fast", "128K ctx", "Vision"},
		Quants:  []QuantOption{{Quant: "Q8_0", SizeGB: 7.4, Match: "Q8_0"}, {Quant: "Q6_K", SizeGB: 5.8, Match: "Q6_K"}, {Quant: "Q4_K_M", SizeGB: 3.6, Match: "Q4_K_M"}},
	},
	{
		ID: "qwen3-5-9b", Name: "Qwen 3.5 9B", Family: "Alibaba", RepoID: "unsloth/Qwen3.5-9B-GGUF",
		Category: "fast", Architecture: "Dense 9B · Vision", ActiveParamsB: 9.0, TotalParamsB: 9.0, Vision: true,
		Summary: "High-accuracy 9B all-rounder balancing deep reasoning, strong coding, and native vision.",
		Tags:    []string{"All-Rounder", "Vision", "Tools"},
		Quants:  []QuantOption{{Quant: "Q8_0", SizeGB: 9.5, Match: "Q8_0"}, {Quant: "Q6_K", SizeGB: 7.4, Match: "Q6_K"}, {Quant: "Q4_K_M", SizeGB: 5.7, Match: "Q4_K_M"}, {Quant: "IQ3_M", SizeGB: 4.3, Match: "IQ3_M"}},
	},
	{
		ID: "qwen4-35b-a3b", Name: "Qwen4 35B-A3B MoE", Family: "Alibaba", RepoID: "unsloth/Qwen4-35B-A3B-GGUF",
		Category: "reasoning", Architecture: "MoE 35B · 3B Active", ActiveParamsB: 3.0, TotalParamsB: 35.0, IsMoE: true, Vision: true,
		Summary: "Frontier sparse MoE intelligence with only 3B active parameters — runs shockingly fast on 8GB GPU + 32GB RAM.",
		Tags:    []string{"Frontier MoE", "Vision+Video", "Reasoning"},
		Quants:  []QuantOption{{Quant: "Q8_0", SizeGB: 56.0, Match: "Q8_0"}, {Quant: "UD-Q4_K_XL", SizeGB: 33.8, Match: "UD-Q4_K_XL"}, {Quant: "UD-Q3_K_XL", SizeGB: 28.1, Match: "UD-Q3_K_XL"}, {Quant: "UD-IQ2_M", SizeGB: 24.8, Match: "UD-IQ2_M"}},
	},
	{
		ID: "gemma-4-26b-a4b", Name: "Gemma 4 26B-A4B MoE", Family: "Google", RepoID: "unsloth/gemma-4-26B-A4B-it-GGUF",
		Category: "reasoning", Architecture: "MoE 26B · 4B Active", ActiveParamsB: 4.0, TotalParamsB: 26.0, IsMoE: true, Vision: true,
		Summary: "Compact high-efficiency Google MoE activating 4B parameters per token — great sweet spot for 16–32GB machines.",
		Tags:    []string{"MoE", "Multimodal", "Fast Hybrid"},
		Quants:  []QuantOption{{Quant: "Q8_0", SizeGB: 27.5, Match: "Q8_0"}, {Quant: "UD-Q4_K_XL", SizeGB: 17.6, Match: "UD-Q4_K_XL"}, {Quant: "Q4_K_M", SizeGB: 16.2, Match: "Q4_K_M"}, {Quant: "UD-IQ3_S", SizeGB: 12.9, Match: "IQ3_S"}},
	},
	{
		ID: "qwen25-coder-7b", Name: "Qwen 2.5 Coder 7B", Family: "Alibaba", RepoID: "bartowski/Qwen2.5-Coder-7B-Instruct-GGUF",
		Category: "coding", Architecture: "Dense 7B · Code Specialist", ActiveParamsB: 7.6, TotalParamsB: 7.6,
		Summary: "Dedicated local IDE autocomplete, refactoring, and debugging powerhouse that fits completely inside 6–8GB GPUs.",
		Tags:    []string{"Coding", "FIM", "IDE Agent"},
		Quants:  []QuantOption{{Quant: "Q8_0", SizeGB: 8.1, Match: "Q8_0"}, {Quant: "Q6_K", SizeGB: 6.3, Match: "Q6_K"}, {Quant: "Q4_K_M", SizeGB: 4.7, Match: "Q4_K_M"}},
	},
	{
		ID: "deepseek-r1-8b", Name: "DeepSeek-R1 Distill 8B", Family: "DeepSeek", RepoID: "unsloth/DeepSeek-R1-Distill-Llama-8B-GGUF",
		Category: "reasoning", Architecture: "Dense 8B · Chain-of-Thought", ActiveParamsB: 8.0, TotalParamsB: 8.0,
		Summary: "Focused step-by-step math, logic, and code reasoning distilled from DeepSeek-R1.",
		Tags:    []string{"Reasoning", "Math", "Fast GPU"},
		Quants:  []QuantOption{{Quant: "Q8_0", SizeGB: 8.5, Match: "Q8_0"}, {Quant: "Q6_K", SizeGB: 6.6, Match: "Q6_K"}, {Quant: "Q4_K_M", SizeGB: 4.9, Match: "Q4_K_M"}},
	},
	{
		ID: "qwen3-14b", Name: "Qwen 3 14B", Family: "Alibaba", RepoID: "unsloth/Qwen3-14B-GGUF",
		Category: "coding", Architecture: "Dense 14B · Dual-Mode", ActiveParamsB: 14.8, TotalParamsB: 14.8,
		Summary: "Strong 14B dense reasoning & coding model ideal for 12–16GB GPUs or Apple Silicon 24GB+ Macs.",
		Tags:    []string{"Thinking", "Coding", "12-16GB VRAM"},
		Quants:  []QuantOption{{Quant: "Q8_0", SizeGB: 15.7, Match: "Q8_0"}, {Quant: "Q6_K", SizeGB: 12.1, Match: "Q6_K"}, {Quant: "Q4_K_M", SizeGB: 9.0, Match: "Q4_K_M"}},
	},
	{
		ID: "qwen3-8-27b", Name: "Qwen 3.8 27B", Family: "Alibaba", RepoID: "unsloth/Qwen3.8-27B-GGUF",
		Category: "reasoning", Architecture: "Dense 27B · Workstation", ActiveParamsB: 27.0, TotalParamsB: 27.0,
		Summary: "Heavyweight dense model excelling at complex architecture, synthesis, and multi-step engineering tasks.",
		Tags:    []string{"Workstation", "Deep Reasoning", "24GB+ VRAM"},
		Quants:  []QuantOption{{Quant: "Q6_K", SizeGB: 22.4, Match: "Q6_K"}, {Quant: "Q4_K_M", SizeGB: 16.8, Match: "Q4_K_M"}, {Quant: "IQ3_M", SizeGB: 13.1, Match: "IQ3_M"}},
	},
	{
		ID: "llama-3-2-3b", Name: "Llama 3.2 3B Instruct", Family: "Meta", RepoID: "bartowski/Llama-3.2-3B-Instruct-GGUF",
		Category: "light", Architecture: "Dense 3B · Ultra-Light", ActiveParamsB: 3.2, TotalParamsB: 3.2,
		Summary: "Runs instantaneously on practically any laptop, CPU-only machine, or 4GB GPU with minimal RAM usage.",
		Tags:    []string{"Ultra-Light", "CPU Friendly", "Instant"},
		Quants:  []QuantOption{{Quant: "Q8_0", SizeGB: 3.4, Match: "Q8_0"}, {Quant: "Q6_K", SizeGB: 2.6, Match: "Q6_K"}, {Quant: "Q4_K_M", SizeGB: 2.0, Match: "Q4_K_M"}},
	},
	{
		ID: "qwen3-1-7b", Name: "Qwen 3 1.7B", Family: "Alibaba", RepoID: "unsloth/Qwen3-1.7B-GGUF",
		Category: "light", Architecture: "Dense 1.7B · Edge", ActiveParamsB: 1.7, TotalParamsB: 1.7,
		Summary: "Tiny reasoning-capable model for low-RAM notebooks, instant summaries, and background automation.",
		Tags:    []string{"1.1 GB", "Any Hardware", "Thinking"},
		Quants:  []QuantOption{{Quant: "Q8_0", SizeGB: 1.8, Match: "Q8_0"}, {Quant: "Q4_K_M", SizeGB: 1.1, Match: "Q4_K_M"}},
	},
	{
		ID: "mistral-small-24b", Name: "Mistral Small 3.1 24B", Family: "Mistral", RepoID: "bartowski/mistralai_Mistral-Small-3.1-24B-Instruct-2503-GGUF",
		Category: "vision", Architecture: "Dense 24B · Vision", ActiveParamsB: 24.0, TotalParamsB: 24.0, Vision: true,
		Summary: "Crisp European multimodal powerhouse with low-latency prose, vision understanding, and 128K context.",
		Tags:    []string{"Vision", "128K ctx", "16-24GB VRAM"},
		Quants:  []QuantOption{{Quant: "Q6_K", SizeGB: 19.7, Match: "Q6_K"}, {Quant: "Q4_K_M", SizeGB: 14.3, Match: "Q4_K_M"}, {Quant: "IQ3_M", SizeGB: 11.2, Match: "IQ3_M"}},
	},
	{
		ID: "qwen3-coder-30b-a3b", Name: "Qwen 3 Coder 30B-A3B MoE", Family: "Alibaba", RepoID: "unsloth/Qwen3-Coder-30B-A3B-Instruct-GGUF",
		Category: "coding", Architecture: "MoE 30B · 3.3B Active", ActiveParamsB: 3.3, TotalParamsB: 30.5, IsMoE: true,
		Summary: "Blazing-fast sparse MoE software engineering model ideal for agentic coding on RTX Spark, Snapdragon 32GB+, and hybrid workstations.",
		Tags:    []string{"Agentic Code", "MoE 3B Active", "256K ctx"},
		Quants:  []QuantOption{{Quant: "Q8_0", SizeGB: 32.5, Match: "Q8_0"}, {Quant: "UD-Q4_K_XL", SizeGB: 17.8, Match: "UD-Q4_K_XL"}, {Quant: "Q4_K_M", SizeGB: 18.6, Match: "Q4_K_M"}, {Quant: "IQ3_M", SizeGB: 14.1, Match: "IQ3_M"}},
	},
	{
		ID: "llama-3-3-70b", Name: "Llama 3.3 70B Instruct", Family: "Meta", RepoID: "bartowski/Llama-3.3-70B-Instruct-GGUF",
		Category: "reasoning", Architecture: "Dense 70B · Flagship", ActiveParamsB: 70.0, TotalParamsB: 70.0,
		Summary: "Flagship 70B dense intelligence tailored for 64GB–128GB RTX/DGX Spark, Apple Silicon Macs, and multi-GPU / 48GB+ rigs.",
		Tags:    []string{"Flagship 70B", "64GB+ Unified/VRAM"},
		Quants:  []QuantOption{{Quant: "Q4_K_M", SizeGB: 42.5, Match: "Q4_K_M"}, {Quant: "IQ3_M", SizeGB: 32.8, Match: "IQ3_M"}},
	},
	{
		ID: "gpt-oss-120b", Name: "GPT-OSS 120B MoE", Family: "OpenAI", RepoID: "unsloth/gpt-oss-120b-GGUF",
		Category: "reasoning", Architecture: "MoE 120B · 5.1B Active", ActiveParamsB: 5.1, TotalParamsB: 120.0, IsMoE: true,
		Summary: "Massive 120B sparse reasoning flagship activating only 5.1B parameters per token — built for 64–128GB NVIDIA DGX/RTX Spark and Mac Studio.",
		Tags:    []string{"120B MoE", "Spark 128GB", "Frontier"},
		Quants:  []QuantOption{{Quant: "UD-Q4_K_XL", SizeGB: 63.4, Match: "UD-Q4_K_XL"}, {Quant: "Q4_K_M", SizeGB: 65.0, Match: "Q4_K_M"}, {Quant: "UD-IQ3_XXS", SizeGB: 52.8, Match: "IQ3"}},
	},
}

func Evaluate(specs platform.SystemSpecs, diskFreeGB float64, installedFileNames []string) Report {
	vramGB := float64(specs.VRAMTotalMiB) / 1024.0
	ramGB := specs.RAMTotalGB
	if ramGB <= 0 {
		ramGB = 8.0
	}

	fastBudget := 0.0
	if specs.HasGPU && vramGB > 1.5 {
		reserve := 1.0
		if specs.UnifiedMemory {
			reserve = 1.5
		}
		fastBudget = math.Max(0, vramGB-reserve)
	}

	hybridBudget := math.Max(0, ramGB-4.0)
	if specs.HasGPU && !specs.UnifiedMemory {
		// mmap + MoE hybrid allows weights up to VRAM + ~92% of host RAM
		hybridBudget = fastBudget + math.Max(0, ramGB-2.5)*0.95
	} else if specs.UnifiedMemory {
		hybridBudget = fastBudget
	}

	tierName, summary := classifyTier(specs, vramGB, ramGB, fastBudget, hybridBudget)

	profile := HardwareProfile{
		OS:              specs.OS,
		Arch:            specs.Arch,
		SiliconArch:     specs.SiliconArch,
		CPUName:         specs.CPUName,
		CPUCores:        specs.CPUCores,
		GPUName:         specs.GPUName,
		GPUBackend:      specs.GPUBackend,
		UnifiedMemory:   specs.UnifiedMemory,
		VRAMTotalGB:     round1(vramGB),
		RAMTotalGB:      round1(ramGB),
		DiskFreeGB:      round1(diskFreeGB),
		FastGPUBudgetGB: round1(fastBudget),
		HybridBudgetGB:  round1(hybridBudget),
		TierName:        tierName,
		Summary:         summary,
	}

	recs := make([]Recommendation, 0, len(Catalog))
	for _, c := range Catalog {
		rec := scoreModel(c, specs, vramGB, ramGB, fastBudget, hybridBudget, diskFreeGB, installedFileNames)
		recs = append(recs, rec)
	}

	// Sort: effortless first, then hybrid_smooth, then stretch, then unsupported; within tier by score descending
	for i := 0; i < len(recs); i++ {
		for j := i + 1; j < len(recs); j++ {
			if recs[j].Score > recs[i].Score {
				recs[i], recs[j] = recs[j], recs[i]
			}
		}
	}

	return Report{Hardware: profile, Recommendations: recs}
}

func classifyTier(specs platform.SystemSpecs, vramGB, ramGB, fastBudget, hybridBudget float64) (string, string) {
	if specs.UnifiedMemory {
		if specs.GPUBackend == "cuda" || platform.IsNvidiaSparkHardware(specs.CPUName, specs.GPUName, specs.Arch) {
			if ramGB >= 96 {
				return fmt.Sprintf("NVIDIA Spark AI Workstation (%.0f GB Unified)", ramGB),
					fmt.Sprintf("Blackwell CUDA Unified Memory handles up to %.0f GB models directly on Tensor Cores — runs 35B MoE, 70B dense, and 120B flagship models effortlessly.", fastBudget)
			}
			return fmt.Sprintf("NVIDIA RTX Spark (%.0f GB Unified CUDA)", ramGB),
				fmt.Sprintf("Blackwell ARM64 CUDA Unified Memory runs 7B–35B MoE and 70B quantized models smoothly inside your %.0f GB GPU budget.", fastBudget)
		}
		if specs.GPUBackend == "opencl" || platform.IsSnapdragonHardware(specs.CPUName, specs.GPUName) {
			if ramGB >= 48 {
				return fmt.Sprintf("Snapdragon ARM Workstation (%.0f GB Unified)", ramGB),
					fmt.Sprintf("Qualcomm Oryon ARM64 + Adreno Unified Memory runs 7B–35B sparse MoE models efficiently inside %.0f GB shared GPU budget.", fastBudget)
			}
			return fmt.Sprintf("Snapdragon ARM AI PC (%.0f GB Unified)", ramGB),
				fmt.Sprintf("Qualcomm Oryon ARM64 + Adreno OpenCL runs 1.7B–14B dense and 26B–35B MoE models smoothly with ultra-low battery draw.", )
		}
		if vramGB >= 40 {
			return fmt.Sprintf("Apple Silicon Studio (%.0f GB Unified)", ramGB),
				fmt.Sprintf("Metal Unified Memory handles up to %.0f GB models entirely on GPU — runs 27B–70B+ models smoothly.", fastBudget)
		}
		if vramGB >= 16 {
			return fmt.Sprintf("Apple Silicon Pro (%.0f GB Unified)", ramGB),
				fmt.Sprintf("Metal Unified Memory runs 7B–24B dense and 26B–35B MoE models smoothly inside %.1f GB GPU budget.", fastBudget)
		}
		return fmt.Sprintf("Apple Silicon (%.0f GB Unified)", ramGB),
			fmt.Sprintf("Metal Unified Memory runs 1.7B–9B models effortlessly inside your %.1f GB GPU budget.", fastBudget)
	}
	if specs.HasGPU && vramGB >= 20 {
		return fmt.Sprintf("Workstation GPU (%.0f GB VRAM)", vramGB),
			fmt.Sprintf("Runs 7B–32B models 100%% in VRAM at peak speed, and large MoE/70B models via %.0f GB hybrid memory.", hybridBudget)
	}
	if specs.HasGPU && vramGB >= 11 {
		return fmt.Sprintf("Enthusiast GPU (%.0f GB VRAM)", vramGB),
			fmt.Sprintf("Runs 4B–14B dense models 100%% on GPU, plus 26B–35B sparse MoE models via GPU+RAM hybrid.", )
	}
	if specs.HasGPU && vramGB >= 5.5 {
		if ramGB >= 28 {
			return fmt.Sprintf("%.0f GB GPU + %.0f GB Hybrid Workstation", vramGB, ramGB),
				fmt.Sprintf("Runs 3B–9B dense models 100%% on GPU at 40–90 tok/s, and 26B–35B sparse MoE models smoothly via GPU+RAM hybrid (%.0f GB budget).", hybridBudget)
		}
		return fmt.Sprintf("Creator/Gaming GPU (%.0f GB VRAM)", vramGB),
			fmt.Sprintf("Runs 1.7B–9B models 100%% on GPU with crisp responsiveness inside %.1f GB VRAM budget.", fastBudget)
	}
	return fmt.Sprintf("CPU Workstation (%.0f GB RAM)", ramGB),
		fmt.Sprintf("Runs 1.7B–8B quantized models directly on your %d-thread CPU with zero GPU requirement.", specs.CPUCores)
}

func scoreModel(c CatalogEntry, specs platform.SystemSpecs, vramGB, ramGB, fastBudget, hybridBudget, diskFreeGB float64, installedFiles []string) Recommendation {
	// Pick highest-quality quantization that fits 100% GPU first, else best hybrid fit, else smallest quant
	chosen := c.Quants[len(c.Quants)-1]
	status := "unsupported"
	statusLabel := "Needs More Memory"
	score := 10
	memNote := ""
	footprintPct := 100

	// 1) Try 100% GPU/Metal fit (prefer highest quality that fits cleanly)
	if fastBudget > 0 {
		for _, q := range c.Quants {
			if q.SizeGB <= fastBudget {
				chosen = q
				status = "effortless"
				statusLabel = "Effortless · 100% GPU"
				if specs.UnifiedMemory {
					switch {
					case specs.GPUBackend == "cuda" || platform.IsNvidiaSparkHardware(specs.CPUName, specs.GPUName, specs.Arch):
						statusLabel = "Effortless · Spark CUDA"
					case specs.GPUBackend == "opencl" || platform.IsSnapdragonHardware(specs.CPUName, specs.GPUName):
						statusLabel = "Effortless · Adreno GPU"
					default:
						statusLabel = "Effortless · Metal GPU"
					}
				}
				score = 100 - int(math.Abs(q.SizeGB-fastBudget*0.65))
				if c.Category == "fast" || c.Category == "coding" {
					score += 6
				}
				footprintPct = clampInt(int(math.Round((q.SizeGB/math.Max(1, vramGB))*100)), 8, 100)
				memNote = fmt.Sprintf("Fits 100%% inside %.1f GB GPU memory", vramGB)
				break
			}
		}
	}

	// 2) Try smooth hybrid GPU+RAM offload (prefer efficient Q4_K / UD-Q4_K_XL over bulky Q8_0 for 2x faster CPU RAM bandwidth)
	if status == "unsupported" && hybridBudget > 0 {
		var picked *QuantOption
		for i := range c.Quants {
			q := &c.Quants[i]
			if q.SizeGB <= hybridBudget && (strings.Contains(q.Quant, "Q4_") || strings.Contains(q.Quant, "Q5_")) {
				picked = q
				break
			}
		}
		if picked == nil {
			for i := range c.Quants {
				if c.Quants[i].SizeGB <= hybridBudget {
					picked = &c.Quants[i]
					break
				}
			}
		}
		if picked != nil {
			chosen = *picked
			if c.IsMoE {
				status = "hybrid_smooth"
				statusLabel = "Smooth Hybrid MoE"
				score = 90
				if specs.HasGPU {
					memNote = fmt.Sprintf("Attention/KV on GPU + experts in %.0f GB RAM", ramGB)
				} else {
					memNote = fmt.Sprintf("Sparse %.0fB active MoE on CPU + RAM", c.ActiveParamsB)
				}
			} else if !specs.HasGPU && c.ActiveParamsB <= 9.0 {
				status = "effortless"
				statusLabel = "Smooth on CPU"
				score = 84 - int(c.ActiveParamsB*2)
				memNote = fmt.Sprintf("Runs smoothly on %d CPU threads (%.1f GB RAM)", specs.CPUCores, chosen.SizeGB)
			} else if c.ActiveParamsB <= 16.0 {
				status = "hybrid_smooth"
				statusLabel = "Hybrid GPU + RAM"
				score = 68
				memNote = fmt.Sprintf("Partial GPU offload + %.1f GB host RAM", chosen.SizeGB)
			} else {
				status = "stretch"
				statusLabel = "Heavy Offload (Slower)"
				score = 42
				memNote = fmt.Sprintf("Requires %.1f GB across GPU + RAM (slower decode)", chosen.SizeGB)
			}
			footprintPct = clampInt(int(math.Round((chosen.SizeGB/math.Max(1, ramGB+vramGB))*100)), 10, 100)
		}
	}

	if status == "unsupported" {
		memNote = fmt.Sprintf("Needs ~%.1f GB memory (detected %.1f GB budget)", chosen.SizeGB, math.Max(fastBudget, hybridBudget))
	}

	// Estimate realistic decode tok/s based on backend, active params, and fit mode
	est := estimateSpeed(c, specs, status)
	fitsDisk := diskFreeGB <= 0 || (chosen.SizeGB+1.0) <= diskFreeGB
	installed := matchInstalled(c, installedFiles)
	if installed && score >= 60 {
		score += 5
	}

	return Recommendation{
		ID:               c.ID,
		Name:             c.Name,
		Family:           c.Family,
		RepoID:           c.RepoID,
		Category:         c.Category,
		Architecture:     c.Architecture,
		IsMoE:            c.IsMoE,
		Vision:           c.Vision,
		Summary:          c.Summary,
		Tags:             c.Tags,
		RecommendedQuant: chosen.Quant,
		QuantMatch:       chosen.Match,
		SizeGB:           chosen.SizeGB,
		Status:           status,
		StatusLabel:      statusLabel,
		EstTokPerSec:     est,
		MemoryNote:       memNote,
		FootprintPct:     footprintPct,
		FitsDisk:         fitsDisk,
		Installed:        installed,
		Score:            score,
	}
}

func estimateSpeed(c CatalogEntry, specs platform.SystemSpecs, status string) string {
	if status == "unsupported" {
		return "Too large"
	}
	active := math.Max(1.5, c.ActiveParamsB)
	if status == "effortless" && specs.HasGPU {
		// Rough effective memory bandwidth heuristic
		bw := 240.0 // mid-range CUDA/Metal GB/s
		if specs.UnifiedMemory && specs.GPUBackend == "cuda" {
			// NVIDIA RTX Spark / DGX Spark coherent LPDDR5X Blackwell Tensor Cores
			bw = 320.0
			if specs.RAMTotalGB >= 96 {
				bw = 440.0
			}
		} else if specs.UnifiedMemory && (specs.GPUBackend == "opencl" || platform.IsSnapdragonHardware(specs.CPUName, specs.GPUName)) {
			// Qualcomm Snapdragon X / X2 Elite LPDDR5X Unified Memory
			bw = 155.0
			if specs.RAMTotalGB >= 48 {
				bw = 210.0
			}
		} else if specs.GPUBackend == "cuda" && specs.VRAMTotalMiB >= 20000 {
			bw = 800.0
		} else if specs.UnifiedMemory && specs.RAMTotalGB >= 48 {
			bw = 420.0
		} else if specs.GPUBackend == "vulkan" {
			bw = 160.0
		}
		bytesPerTok := active * 0.65
		tps := bw / bytesPerTok
		lo := math.Max(12, tps*0.65)
		hi := math.Max(lo+8, tps*1.05)
		if hi > 160 {
			hi = 160
			lo = math.Min(lo, 110)
		}
		return fmt.Sprintf("~%.0f–%.0f tok/s", lo, hi)
	}
	// CPU or Hybrid MoE bandwidth (~55 GB/s dual-channel DDR5)
	bw := 50.0
	if specs.CPUCores >= 16 {
		bw = 62.0
	}
	bytesPerTok := active * 0.68
	tps := bw / bytesPerTok
	if status == "stretch" {
		tps *= 0.55
	}
	lo := math.Max(3, tps*0.65)
	hi := math.Max(lo+4, tps*1.05)
	return fmt.Sprintf("~%.0f–%.0f tok/s", lo, hi)
}

func matchInstalled(c CatalogEntry, installedFiles []string) bool {
	if len(installedFiles) == 0 {
		return false
	}
	// Check repo stem match against local files
	parts := strings.Split(c.RepoID, "/")
	stem := strings.ToLower(strings.TrimSuffix(parts[len(parts)-1], "-GGUF"))
	stem = strings.TrimSuffix(stem, "-it")
	stem = strings.TrimSuffix(stem, "-instruct")
	tokens := strings.FieldsFunc(stem, func(r rune) bool { return r == '-' || r == '_' || r == '.' })
	if len(tokens) < 2 {
		return false
	}
	key1, key2 := tokens[0], tokens[1]
	for _, fn := range installedFiles {
		low := strings.ToLower(fn)
		if strings.Contains(low, "mmproj") {
			continue
		}
		if strings.Contains(low, key1) && strings.Contains(low, key2) {
			if len(tokens) >= 3 && len(tokens[2]) >= 2 && !strings.Contains(low, tokens[2]) {
				continue
			}
			return true
		}
	}
	return false
}

func clampInt(v, lo, hi int) int {
	if v < lo {
		return lo
	}
	if v > hi {
		return hi
	}
	return v
}

func round1(v float64) float64 {
	return math.Round(v*10) / 10
}
