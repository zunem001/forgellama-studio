package hf

import (
	"os"
	"path/filepath"
	"testing"
)

func TestResolveMmprojCollisionSafeNaming(t *testing.T) {
	dir := t.TempDir()
	// Existing Qwen4 mmproj-F16.gguf of size 100 bytes
	if err := os.WriteFile(filepath.Join(dir, "mmproj-F16.gguf"), make([]byte, 100), 0644); err != nil {
		t.Fatal(err)
	}

	// Same size -> recognized as installed, keep original name
	saveSame, instSame := ResolveMmprojSaveName(dir, "mmproj-F16.gguf", "qwen4-35b", 100)
	if !instSame || saveSame != "mmproj-F16.gguf" {
		t.Fatalf("expected existing same-size mmproj installed, got save=%s installed=%v", saveSame, instSame)
	}

	// Different size from another vision model -> collision-safe renamed filename!
	saveDiff, instDiff := ResolveMmprojSaveName(dir, "mmproj-F16.gguf", "gemma-4-e4b", 500)
	if instDiff || saveDiff != "mmproj-F16-gemma-4-e4b.gguf" {
		t.Fatalf("expected collision-safe name mmproj-F16-gemma-4-e4b.gguf, got save=%s installed=%v", saveDiff, instDiff)
	}
}
