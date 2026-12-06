package advisor

import (
	"testing"

	"github.com/zunem001/forgellama-studio/internal/platform"
)

func TestEvaluateAcrossHardwareProfiles(t *testing.T) {
	profiles := []struct {
		name      string
		specs     platform.SystemSpecs
		diskFree  float64
		wantTier  string
		minSmooth int
	}{
		{
			name: "8GB CPU-only notebook",
			specs: platform.SystemSpecs{
				OS: "windows", Arch: "amd64", CPUName: "Intel Core i5", CPUCores: 8,
				RAMTotalGB: 8.0, GPUBackend: "cpu", HasGPU: false,
			},
			diskFree: 50, minSmooth: 2,
		},
		{
			name: "8GB RTX 4060 Laptop + 32GB RAM",
			specs: platform.SystemSpecs{
				OS: "windows", Arch: "amd64", CPUName: "AMD Ryzen 7 8845HS", CPUCores: 16,
				RAMTotalGB: 31.3, GPUName: "RTX 4060 Laptop GPU", GPUBackend: "cuda", HasGPU: true, VRAMTotalMiB: 8188,
			},
			diskFree: 140, minSmooth: 6,
		},
		{
			name: "16GB Apple Silicon MacBook Pro",
			specs: platform.SystemSpecs{
				OS: "darwin", Arch: "arm64", CPUName: "Apple M3 Pro", CPUCores: 12,
				RAMTotalGB: 16.0, GPUName: "Apple M3 Pro (Metal)", GPUBackend: "metal", HasGPU: true, UnifiedMemory: true, VRAMTotalMiB: 12288,
			},
			diskFree: 200, minSmooth: 5,
		},
		{
			name: "24GB RTX 4090 Desktop + 64GB RAM",
			specs: platform.SystemSpecs{
				OS: "linux", Arch: "amd64", CPUName: "AMD Ryzen 9 9950X", CPUCores: 32,
				RAMTotalGB: 64.0, GPUName: "RTX 4090", GPUBackend: "cuda", HasGPU: true, VRAMTotalMiB: 24576,
			},
			diskFree: 500, minSmooth: 10,
		},
		{
			name: "64GB Apple Silicon Mac Studio",
			specs: platform.SystemSpecs{
				OS: "darwin", Arch: "arm64", CPUName: "Apple M2 Max", CPUCores: 12,
				RAMTotalGB: 64.0, GPUName: "Apple M2 Max (Metal)", GPUBackend: "metal", HasGPU: true, UnifiedMemory: true, VRAMTotalMiB: 49152,
			},
			diskFree: 800, minSmooth: 11,
		},
		{
			name: "128GB NVIDIA DGX/RTX Spark ARM64",
			specs: platform.SystemSpecs{
				OS: "windows", Arch: "arm64", SiliconArch: "NVIDIA Spark ARM64", CPUName: "NVIDIA N1X ARM64", CPUCores: 20,
				RAMTotalGB: 128.0, GPUName: "NVIDIA RTX Spark", GPUBackend: "cuda", HasGPU: true, UnifiedMemory: true, VRAMTotalMiB: 111411,
			},
			diskFree: 1000, minSmooth: 13,
		},
		{
			name: "32GB Qualcomm Snapdragon X2 Elite ARM64",
			specs: platform.SystemSpecs{
				OS: "windows", Arch: "arm64", SiliconArch: "Snapdragon ARM64", CPUName: "Snapdragon X2 Elite Oryon", CPUCores: 18,
				RAMTotalGB: 32.0, GPUName: "Qualcomm Adreno X2 GPU", GPUBackend: "opencl", HasGPU: true, UnifiedMemory: true, VRAMTotalMiB: 21299,
			},
			diskFree: 500, minSmooth: 9,
		},
	}

	for _, tc := range profiles {
		t.Run(tc.name, func(t *testing.T) {
			rep := Evaluate(tc.specs, tc.diskFree, []string{"Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf"})
			if rep.Hardware.TierName == "" {
				t.Fatalf("expected non-empty TierName")
			}
			if len(rep.Recommendations) != len(Catalog) {
				t.Fatalf("expected %d recommendations, got %d", len(Catalog), len(rep.Recommendations))
			}
			smooth := 0
			for _, r := range rep.Recommendations {
				if r.Status == "effortless" || r.Status == "hybrid_smooth" {
					smooth++
				}
				if r.RecommendedQuant == "" || r.SizeGB <= 0 {
					t.Errorf("model %s missing quant/size", r.ID)
				}
			}
			if smooth < tc.minSmooth {
				t.Errorf("%s: expected at least %d smooth recommendations, got %d", tc.name, tc.minSmooth, smooth)
			}
		})
	}
}
