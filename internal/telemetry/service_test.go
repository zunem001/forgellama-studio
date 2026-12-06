package telemetry

import "testing"

func TestParseNvidiaCSVLine(t *testing.T) {
	t.Run("discrete RTX 4060", func(t *testing.T) {
		s, ok := ParseNvidiaCSVLine("NVIDIA GeForce RTX 4060 Laptop GPU, 4210, 8188, 65, 58, 42.3", 16.0, 32.0, "AMD Ryzen 7 8845HS", "amd64")
		if !ok {
			t.Fatalf("expected valid parse")
		}
		if s.UnifiedMemory || s.VRAMTotalMiB != 8188 || s.VRAMUsedMiB != 4210 || s.GPUUtil != 65 || s.GPUTempC != 58 {
			t.Fatalf("unexpected sample: %+v", s)
		}
	})

	t.Run("NVIDIA DGX Spark GB10 Unified Memory N/A", func(t *testing.T) {
		s, ok := ParseNvidiaCSVLine("NVIDIA GB10, [N/A], [N/A], 34, 49, 28.5", 24.0, 128.0, "NVIDIA Grace 20-Core", "arm64")
		if !ok {
			t.Fatalf("expected unified GB10 parse to succeed")
		}
		if !s.UnifiedMemory || !s.RAMDerived {
			t.Fatalf("expected UnifiedMemory=true RAMDerived=true, got %+v", s)
		}
		if s.VRAMTotalMiB < 110000 || s.VRAMTotalMiB > 113000 {
			t.Fatalf("unexpected GB10 unified total MiB: %d", s.VRAMTotalMiB)
		}
		if s.GPUUtil != 34 || s.GPUTempC != 49 {
			t.Fatalf("expected util=34 temp=49, got %+v", s)
		}
	})

	t.Run("NVIDIA RTX Spark N1X Windows ARM64 Unified", func(t *testing.T) {
		s, ok := ParseNvidiaCSVLine("NVIDIA RTX Spark N1X, Not Supported, Not Supported, 12, 42, 18.2", 14.0, 64.0, "NVIDIA N1X ARM64", "arm64")
		if !ok {
			t.Fatalf("expected RTX Spark N1X parse to succeed")
		}
		if !s.UnifiedMemory {
			t.Fatalf("expected UnifiedMemory=true, got %+v", s)
		}
		if s.VRAMTotalMiB < 55000 || s.VRAMTotalMiB > 56500 {
			t.Fatalf("unexpected RTX Spark total MiB: %d", s.VRAMTotalMiB)
		}
	})

	t.Run("NVIDIA Optimus D3cold idle 590W sentinel ignored", func(t *testing.T) {
		s, ok := ParseNvidiaCSVLine("NVIDIA GeForce RTX 4060 Laptop GPU, 0, 8188, 0, 61, 590.07", 10.3, 31.3, "AMD Ryzen 7 8845HS", "amd64")
		if !ok {
			t.Fatalf("expected valid parse")
		}
		if s.GPUPowerW != -1 {
			t.Fatalf("expected bogus idle 590W power sentinel to clamp to -1, got %.1f", s.GPUPowerW)
		}
	})
}
