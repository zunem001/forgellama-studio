package models

import (
	"os"
	"path/filepath"
	"testing"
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
