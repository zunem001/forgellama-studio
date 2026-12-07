package models

import (
	"bytes"
	"encoding/binary"
	"os"
	"path/filepath"
	"testing"
)

func appendGGUFString(buf *bytes.Buffer, s string) {
	_ = binary.Write(buf, binary.LittleEndian, uint64(len(s)))
	buf.WriteString(s)
}

func appendGGUFKVString(buf *bytes.Buffer, k, v string) {
	appendGGUFString(buf, k)
	_ = binary.Write(buf, binary.LittleEndian, ggufTypeString)
	appendGGUFString(buf, v)
}

func appendGGUFKVU32(buf *bytes.Buffer, k string, v uint32) {
	appendGGUFString(buf, k)
	_ = binary.Write(buf, binary.LittleEndian, ggufTypeUint32)
	_ = binary.Write(buf, binary.LittleEndian, v)
}

func TestInspectGGUFHeaderParses1MContextPastLargeArrays(t *testing.T) {
	var buf bytes.Buffer
	buf.WriteString("GGUF")
	_ = binary.Write(&buf, binary.LittleEndian, uint32(3))  // version 3
	_ = binary.Write(&buf, binary.LittleEndian, uint64(0))  // tensor count
	_ = binary.Write(&buf, binary.LittleEndian, uint64(8))  // kv count

	appendGGUFKVString(&buf, "general.architecture", "qwen4exp")
	appendGGUFKVString(&buf, "general.name", "Qwen4-35B-A3B")

	// Large string array simulating tokenizer.ggml.tokens BEFORE context_length
	appendGGUFString(&buf, "tokenizer.ggml.tokens")
	_ = binary.Write(&buf, binary.LittleEndian, ggufTypeArray)
	_ = binary.Write(&buf, binary.LittleEndian, ggufTypeString)
	_ = binary.Write(&buf, binary.LittleEndian, uint64(256))
	for i := 0; i < 256; i++ {
		appendGGUFString(&buf, "tok")
	}

	appendGGUFKVU32(&buf, "qwen4exp.context_length", 1048576)
	appendGGUFKVU32(&buf, "qwen4exp.block_count", 41)
	appendGGUFKVU32(&buf, "qwen4exp.attention.head_count", 16)
	appendGGUFKVU32(&buf, "qwen4exp.attention.head_count_kv", 2)
	appendGGUFKVU32(&buf, "qwen4exp.expert_count", 256)

	p := filepath.Join(t.TempDir(), "qwen4-test.gguf")
	if err := os.WriteFile(p, buf.Bytes(), 0644); err != nil {
		t.Fatal(err)
	}

	meta := InspectGGUFHeader(p)
	if meta.Architecture != "qwen4exp" || meta.ModelName != "Qwen4-35B-A3B" {
		t.Fatalf("unexpected identity: %+v", meta)
	}
	if meta.MaxContext != 1048576 {
		t.Fatalf("expected MaxContext=1048576 (1M), got %d", meta.MaxContext)
	}
	if meta.BlockCount != 41 || meta.ExpertCount != 256 || meta.KVBytesPerTokenF16 <= 0 {
		t.Fatalf("unexpected structural metadata: %+v", meta)
	}
	if got := FormatContextShort(meta.MaxContext); got != "1M" {
		t.Fatalf("expected FormatContextShort(1048576)=1M, got %q", got)
	}
}

func TestInspectGGUFPerLayerHeadCountKVArray(t *testing.T) {
	var buf bytes.Buffer
	buf.WriteString("GGUF")
	_ = binary.Write(&buf, binary.LittleEndian, uint32(3))
	_ = binary.Write(&buf, binary.LittleEndian, uint64(0))
	_ = binary.Write(&buf, binary.LittleEndian, uint64(6))

	appendGGUFKVString(&buf, "general.architecture", "hybrid_moe")
	appendGGUFKVU32(&buf, "hybrid_moe.context_length", 1048576)
	appendGGUFKVU32(&buf, "hybrid_moe.block_count", 8)
	appendGGUFKVU32(&buf, "hybrid_moe.attention.key_length", 128)
	appendGGUFKVU32(&buf, "hybrid_moe.attention.value_length", 128)

	// Per-layer array: only 2 of 8 layers have 2 KV heads (sum = 4)
	appendGGUFString(&buf, "hybrid_moe.attention.head_count_kv")
	_ = binary.Write(&buf, binary.LittleEndian, ggufTypeArray)
	_ = binary.Write(&buf, binary.LittleEndian, ggufTypeUint32)
	_ = binary.Write(&buf, binary.LittleEndian, uint64(8))
	for _, h := range []uint32{0, 0, 0, 2, 0, 0, 0, 2} {
		_ = binary.Write(&buf, binary.LittleEndian, h)
	}

	p := filepath.Join(t.TempDir(), "hybrid-test.gguf")
	if err := os.WriteFile(p, buf.Bytes(), 0644); err != nil {
		t.Fatal(err)
	}

	meta := InspectGGUFHeader(p)
	// Exact: sum(4) * (128 + 128) * 2 = 2048 bytes/token F16
	if meta.KVBytesPerTokenF16 != 2048 {
		t.Fatalf("expected exact array KVBytesPerTokenF16=2048, got %d", meta.KVBytesPerTokenF16)
	}
}
