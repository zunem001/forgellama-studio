package models

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/zunem001/forgellama-studio/internal/config"
)

func TestScanAndDeleteMultiShardAndInUseGuard(t *testing.T) {
	dir := t.TempDir()
	files := []string{
		"TestModel-Q4_K_M-00001-of-00002.gguf",
		"TestModel-Q4_K_M-00002-of-00002.gguf",
		"ActiveModel-Q6_K.gguf",
		"mmproj-F16.gguf",
		"not-a-model.txt",
	}
	for _, fn := range files {
		if err := os.WriteFile(filepath.Join(dir, fn), []byte("GGUF12345678"), 0644); err != nil {
			t.Fatal(err)
		}
	}

	inv := ScanInventory(dir, `llama-server -m ActiveModel-Q6_K.gguf --port 9931`, "", nil)
	if len(inv.Models) != 3 {
		t.Fatalf("expected 3 grouped entries (2 models + 1 mmproj), got %d", len(inv.Models))
	}

	// Attempting to delete active model without forceStop must fail with 409
	_, _, inUse, code, err := DeleteModel(dir, "ActiveModel-Q6_K.gguf", inv, false, nil)
	if err == nil || !inUse || code != 409 {
		t.Fatalf("expected 409 inUse refusal, got code=%d inUse=%v err=%v", code, inUse, err)
	}

	// Path traversal or non-gguf must fail with 400
	_, _, _, code, err = DeleteModel(dir, "../not-a-model.txt", inv, false, nil)
	if err == nil || code != 400 {
		t.Fatalf("expected 400 invalid filename, got code=%d err=%v", code, err)
	}

	// Multi-shard delete removes BOTH shards cleanly
	del, _, _, code, err := DeleteModel(dir, "TestModel-Q4_K_M-00001-of-00002.gguf", inv, false, nil)
	if err != nil || code != 200 || len(del) != 2 {
		t.Fatalf("expected 2 deleted shards, got len=%d code=%d err=%v", len(del), code, err)
	}
	for _, fn := range del {
		if _, err := os.Stat(filepath.Join(dir, fn)); !os.IsNotExist(err) {
			t.Errorf("expected %s to be deleted", fn)
		}
	}
}

func TestPresetOverridesPersistenceAndAutoFitDiscoveredFlags(t *testing.T) {
	dir := t.TempDir()
	fn := "Inkling-2-Mini-Uncensored-AD-IQ1_M.gguf"
	if err := os.WriteFile(filepath.Join(dir, fn), []byte("GGUF12345678"), 0644); err != nil {
		t.Fatal(err)
	}

	cfg := config.Config{
		ModelDir:   dir,
		ServerPort: 9931,
	}
	presets := BuildPresets(cfg)
	if len(presets) != 1 {
		t.Fatalf("expected 1 discovered preset, got %d", len(presets))
	}
	p := presets[0]
	if strings.Contains(p.Flags, "-ngl 99") {
		t.Fatalf("discovered preset should NOT hardcode -ngl 99 (sabotages --fit on): %s", p.Flags)
	}
	if !strings.Contains(p.Flags, "--fit on") {
		t.Fatalf("expected --fit on in discovered preset flags: %s", p.Flags)
	}
	if p.Customized {
		t.Fatalf("fresh preset should not be marked Customized")
	}

	// Apply custom per-preset override (e.g. user changed context to 65536 and saved)
	customFlags := strings.Replace(p.Flags, "-c 16384", "-c 65536", 1)
	cfg.PresetOverrides = map[string]string{p.ID: customFlags}
	presets2 := BuildPresets(cfg)
	p2 := presets2[0]
	if !p2.Customized || p2.Context != 65536 || !strings.Contains(p2.Flags, "-c 65536") {
		t.Fatalf("expected Customized preset with 65536 ctx, got %+v", p2)
	}
	if !strings.Contains(p2.DefaultFlags, "-c 16384") {
		t.Fatalf("expected factory DefaultFlags to preserve 16384, got %s", p2.DefaultFlags)
	}
}
