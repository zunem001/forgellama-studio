package engine

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/zunem001/forgellama-studio/internal/platform"
	"github.com/zunem001/forgellama-studio/internal/telemetry"
)

func mockB13026Release() ghRelease {
	return ghRelease{
		TagName: "b13026",
		Assets: []ghAsset{
			{Name: "llama-b13026-bin-win-cuda-12.4-x64.zip", Size: 375809638, BrowserDownloadURL: "https://example.invalid/win-cuda-12.4.zip"},
			{Name: "cudart-llama-bin-win-cuda-12.4-x64.zip", Size: 391433420, BrowserDownloadURL: "https://example.invalid/cudart-win-12.4.zip"},
			{Name: "llama-b13026-bin-win-cuda-13.5-x64.zip", Size: 235000000, BrowserDownloadURL: "https://example.invalid/win-cuda-13.5.zip"},
			{Name: "cudart-llama-bin-win-cuda-13.5-x64.zip", Size: 426000000, BrowserDownloadURL: "https://example.invalid/cudart-win-13.5.zip"},
			{Name: "llama-b13026-bin-win-cuda-13.5-arm64.zip", Size: 228000000, BrowserDownloadURL: "https://example.invalid/win-cuda-13.5-arm64.zip"},
			{Name: "cudart-llama-bin-win-cuda-13.5-arm64.zip", Size: 410000000, BrowserDownloadURL: "https://example.invalid/cudart-win-cuda-13.5-arm64.zip"},
			{Name: "llama-b13026-bin-win-opencl-adreno-arm64.zip", Size: 29000000, BrowserDownloadURL: "https://example.invalid/win-opencl-adreno-arm64.zip"},
			{Name: "llama-b13026-bin-win-vulkan-arm64.zip", Size: 34000000, BrowserDownloadURL: "https://example.invalid/win-vulkan-arm64.zip"},
			{Name: "llama-b13026-bin-win-cpu-arm64.zip", Size: 22000000, BrowserDownloadURL: "https://example.invalid/win-cpu-arm64.zip"},
			{Name: "llama-b13026-bin-win-vulkan-x64.zip", Size: 38692454, BrowserDownloadURL: "https://example.invalid/win-vulkan.zip"},
			{Name: "llama-b13026-bin-win-rocm-10.0-x64.zip", Size: 314887372, BrowserDownloadURL: "https://example.invalid/win-rocm.zip"},
			{Name: "llama-b13026-bin-win-cpu-x64.zip", Size: 25585254, BrowserDownloadURL: "https://example.invalid/win-cpu.zip"},
			{Name: "llama-b13026-bin-macos-arm64.tar.gz", Size: 17091788, BrowserDownloadURL: "https://example.invalid/macos-arm64.tar.gz"},
			{Name: "llama-b13026-bin-macos-x64.tar.gz", Size: 12792627, BrowserDownloadURL: "https://example.invalid/macos-x64.tar.gz"},
			{Name: "llama-b13026-bin-ubuntu-cuda-12.8-x64.tar.gz", Size: 229952716, BrowserDownloadURL: "https://example.invalid/ubuntu-cuda-12.8.tar.gz"},
			{Name: "cudart-llama-b13026-bin-ubuntu-cuda-12.8-x64.tar.gz", Size: 594332876, BrowserDownloadURL: "https://example.invalid/cudart-ubuntu-12.8.tar.gz"},
			{Name: "llama-b13026-bin-ubuntu-cuda-13.5-arm64.tar.gz", Size: 215000000, BrowserDownloadURL: "https://example.invalid/ubuntu-cuda-13.5-arm64.tar.gz"},
			{Name: "cudart-llama-b13026-bin-ubuntu-cuda-13.5-arm64.tar.gz", Size: 560000000, BrowserDownloadURL: "https://example.invalid/cudart-ubuntu-cuda-13.5-arm64.tar.gz"},
			{Name: "llama-b13026-bin-linux-arm64-snapdragon.tar.gz", Size: 27000000, BrowserDownloadURL: "https://example.invalid/linux-arm64-snapdragon.tar.gz"},
			{Name: "llama-b13026-bin-ubuntu-vulkan-arm64.tar.gz", Size: 31000000, BrowserDownloadURL: "https://example.invalid/ubuntu-vulkan-arm64.tar.gz"},
			{Name: "llama-b13026-bin-ubuntu-arm64.tar.gz", Size: 21000000, BrowserDownloadURL: "https://example.invalid/ubuntu-arm64.tar.gz"},
			{Name: "llama-b13026-bin-ubuntu-vulkan-x64.tar.gz", Size: 36595302, BrowserDownloadURL: "https://example.invalid/ubuntu-vulkan.tar.gz"},
			{Name: "llama-b13026-bin-ubuntu-x64.tar.gz", Size: 23802675, BrowserDownloadURL: "https://example.invalid/ubuntu-x64.tar.gz"},
		},
	}
}

func TestParseNvidiaSmiHeader(t *testing.T) {
	r610 := `| NVIDIA-SMI 610.47                 KMD Version: 610.47        CUDA UMD Version: 13.3     |`
	drv, cuda := telemetry.ParseNvidiaSmiHeader(r610)
	if drv != "610.47" || cuda != "13.3" {
		t.Fatalf("expected 610.47 / 13.3, got %q / %q", drv, cuda)
	}

	classic := `| NVIDIA-SMI 560.94                 Driver Version: 560.94     CUDA Version: 12.6         |`
	drv, cuda = telemetry.ParseNvidiaSmiHeader(classic)
	if drv != "560.94" || cuda != "12.6" {
		t.Fatalf("expected 560.94 / 12.6, got %q / %q", drv, cuda)
	}
}

func TestParseLlamaVersionOutput(t *testing.T) {
	out := "version: 1.1.1-dev (build 13019, commit 7f6ead10d)\nbuilt with Clang 22.1.8 for Windows x86_64"
	tag, num, comp := ParseLlamaVersionOutput(out)
	if tag != "b13019" || num != 13019 {
		t.Fatalf("expected b13019/13019, got %s/%d", tag, num)
	}
	if comp != "Clang 22.1.8 for Windows x86_64" {
		t.Fatalf("unexpected compiler: %q", comp)
	}
}

func TestCatalogCompatibilityWindowsCUDA13_3(t *testing.T) {
	rel := mockB13026Release()
	specs := platform.SystemSpecs{
		OS:         "windows",
		Arch:       "amd64",
		HasGPU:     true,
		GPUName:    "NVIDIA GeForce RTX 4060 Laptop GPU",
		GPUBackend: "cuda",
		GPUDriver:  "610.47",
		CUDAMaxVer: "13.3",
	}

	opts := BuildVariantCatalog(rel, specs)
	if len(opts) == 0 {
		t.Fatal("expected non-empty catalog")
	}
	if opts[0].ID != "win-cuda-12.4-x64" || !opts[0].Recommended || !opts[0].Compatible {
		t.Fatalf("expected win-cuda-12.4-x64 recommended & compatible, got %+v", opts[0])
	}
	if len(opts[0].Assets) != 2 || opts[0].Assets[0].Role != "engine" || opts[0].Assets[1].Role != "cudart" {
		t.Fatalf("expected paired llama + cudart assets, got %+v", opts[0].Assets)
	}

	// Ensure CUDA 13.5 is flagged incompatible for CUDA 13.3 driver
	found135 := false
	for _, o := range opts {
		if o.ID == "win-cuda-13.5-x64" {
			found135 = true
			if o.Compatible {
				t.Fatalf("expected win-cuda-13.5-x64 incompatible on CUDA 13.3 driver")
			}
		}
	}
	if !found135 {
		t.Fatal("expected win-cuda-13.5-x64 in catalog")
	}
}

func TestCatalogMacOSAndLinuxCUDA(t *testing.T) {
	rel := mockB13026Release()

	macOpts := BuildVariantCatalog(rel, platform.SystemSpecs{
		OS: "darwin", Arch: "arm64", HasGPU: true, GPUBackend: "metal", GPUName: "Apple M3 Max",
	})
	if len(macOpts) == 0 || macOpts[0].ID != "macos-arm64" || !macOpts[0].Recommended {
		t.Fatalf("expected macos-arm64 recommended, got %+v", macOpts)
	}

	linOpts := BuildVariantCatalog(rel, platform.SystemSpecs{
		OS: "linux", Arch: "amd64", HasGPU: true, GPUBackend: "cuda", GPUName: "RTX 4090", CUDAMaxVer: "13.0",
	})
	if len(linOpts) == 0 || linOpts[0].ID != "ubuntu-cuda-12.8-x64" || !linOpts[0].Recommended || len(linOpts[0].Assets) != 2 {
		t.Fatalf("expected ubuntu-cuda-12.8-x64 with cudart recommended on Linux CUDA 13.0, got %+v", linOpts)
	}
}

func TestDependencyDoctorDetectsMissingAndHealthyCudart(t *testing.T) {
	dir := t.TempDir()
	bin := filepath.Join(dir, "llama-server.exe")
	_ = os.WriteFile(bin, []byte("stub"), 0644)
	_ = os.WriteFile(filepath.Join(dir, "llama.dll"), []byte("stub"), 0644)
	_ = os.WriteFile(filepath.Join(dir, "ggml-cuda.dll"), []byte("stub"), 0644)

	specs := platform.SystemSpecs{OS: "windows", Arch: "amd64", HasGPU: true, GPUBackend: "cuda"}
	fakeVer := func(string) string { return "version: 1.1.1-dev (build 13019, commit 7f6ead10d)" }

	broken := InspectDirectory(bin, specs, fakeVer)
	if !broken.MissingCudart || broken.Healthy {
		t.Fatalf("expected MissingCudart=true & Healthy=false when cudart DLLs missing: %+v", broken)
	}

	// Add cudart + cuBLAS DLLs -> should become healthy
	_ = os.WriteFile(filepath.Join(dir, "cudart64_12.dll"), []byte("stub"), 0644)
	_ = os.WriteFile(filepath.Join(dir, "cublas64_12.dll"), []byte("stub"), 0644)
	_ = os.WriteFile(filepath.Join(dir, "cublasLt64_12.dll"), []byte("stub"), 0644)
	_ = os.WriteFile(filepath.Join(dir, "mtmd.dll"), []byte("stub"), 0644)

	ok := InspectDirectory(bin, specs, fakeVer)
	if ok.MissingCudart || !ok.Healthy || ok.InstalledBuild != "b13019" || ok.ActiveBackend != "cuda" {
		t.Fatalf("expected healthy CUDA b13019 installation: %+v", ok)
	}
}

func TestCatalogWindowsAndLinuxARM64SparkAndSnapdragon(t *testing.T) {
	rel := mockB13026Release()

	// 1) Windows ARM64 NVIDIA RTX Spark (N1X)
	sparkWin := BuildVariantCatalog(rel, platform.SystemSpecs{
		OS: "windows", Arch: "arm64", HasGPU: true, UnifiedMemory: true,
		CPUName: "NVIDIA N1X ARM64", GPUName: "NVIDIA RTX Spark", GPUBackend: "cuda", CUDAMaxVer: "13.5",
	})
	if len(sparkWin) == 0 || sparkWin[0].ID != "win-cuda-13.5-arm64" || !sparkWin[0].Recommended || len(sparkWin[0].Assets) != 2 {
		t.Fatalf("expected win-cuda-13.5-arm64 + cudart recommended on RTX Spark, got %+v", sparkWin)
	}

	// 2) Windows ARM64 Qualcomm Snapdragon X2 Elite
	snapWin := BuildVariantCatalog(rel, platform.SystemSpecs{
		OS: "windows", Arch: "arm64", HasGPU: true, UnifiedMemory: true,
		CPUName: "Snapdragon X2 Elite Oryon", GPUName: "Qualcomm Adreno X2 GPU", GPUBackend: "opencl",
	})
	if len(snapWin) == 0 || snapWin[0].ID != "win-opencl-adreno-arm64" || !snapWin[0].Recommended || !snapWin[0].Compatible {
		t.Fatalf("expected win-opencl-adreno-arm64 recommended on Snapdragon X2 Elite, got %+v", snapWin)
	}

	// 3) Linux ARM64 NVIDIA DGX Spark (GB10 Grace Blackwell)
	dgxSpark := BuildVariantCatalog(rel, platform.SystemSpecs{
		OS: "linux", Arch: "arm64", HasGPU: true, UnifiedMemory: true,
		CPUName: "NVIDIA Grace 20-Core", GPUName: "NVIDIA GB10", GPUBackend: "cuda", CUDAMaxVer: "13.5",
	})
	if len(dgxSpark) == 0 || dgxSpark[0].ID != "ubuntu-cuda-13.5-arm64" || !dgxSpark[0].Recommended || len(dgxSpark[0].Assets) != 2 {
		t.Fatalf("expected ubuntu-cuda-13.5-arm64 + cudart recommended on DGX Spark GB10, got %+v", dgxSpark)
	}
}

func TestInstalledVariantInferenceAndManifest(t *testing.T) {
	dir := t.TempDir()
	bin := filepath.Join(dir, "llama-server.exe")
	_ = os.WriteFile(bin, []byte("stub"), 0644)
	_ = os.WriteFile(filepath.Join(dir, "ggml-cuda.dll"), []byte("stub"), 0644)
	_ = os.WriteFile(filepath.Join(dir, "cudart64_13.dll"), []byte("stub"), 0644)
	_ = os.WriteFile(filepath.Join(dir, "cublas64_13.dll"), []byte("stub"), 0644)

	specs := platform.SystemSpecs{OS: "windows", Arch: "amd64", HasGPU: true, GPUBackend: "cuda", CUDAMaxVer: "13.5"}
	fakeVer := func(string) string { return "version: 1.1.1-dev (build 13034, commit abc)" }
	doc := InspectDirectory(bin, specs, fakeVer)
	if doc.InstalledVariant != "win-cuda-13.5-x64" || !doc.Healthy {
		t.Fatalf("expected inferred win-cuda-13.5-x64 healthy, got %+v", doc)
	}
	if !variantMatchesInstalled("win-cuda-13.5-x64", doc.InstalledVariant) {
		t.Fatalf("expected variantMatchesInstalled true")
	}

	writeEngineManifest(dir, "win-cuda-12.4-x64", "b13034")
	doc2 := InspectDirectory(bin, specs, fakeVer)
	if doc2.InstalledVariant != "win-cuda-12.4-x64" {
		t.Fatalf("expected manifest variant win-cuda-12.4-x64 to take precedence, got %q", doc2.InstalledVariant)
	}
}
