package models

import (
	"bufio"
	"encoding/binary"
	"fmt"
	"io"
	"os"
	"strings"
	"sync"
)

type GGUFMeta struct {
	Architecture       string `json:"architecture,omitempty"`
	ModelName          string `json:"modelName,omitempty"`
	MaxContext         int    `json:"maxContext,omitempty"`
	BlockCount         int    `json:"blockCount,omitempty"`
	ExpertCount        int    `json:"expertCount,omitempty"`
	ExpertUsedCount    int    `json:"expertUsedCount,omitempty"`
	KVBytesPerTokenF16 int    `json:"kvBytesPerTokenF16,omitempty"`
}

type ggufCacheEntry struct {
	modUnix int64
	size    int64
	meta    GGUFMeta
}

var (
	ggufCacheMu sync.Mutex
	ggufCache   = map[string]ggufCacheEntry{}
)

const (
	ggufTypeUint8   uint32 = 0
	ggufTypeInt8    uint32 = 1
	ggufTypeUint16  uint32 = 2
	ggufTypeInt16   uint32 = 3
	ggufTypeUint32  uint32 = 4
	ggufTypeInt32   uint32 = 5
	ggufTypeFloat32 uint32 = 6
	ggufTypeBool    uint32 = 7
	ggufTypeString  uint32 = 8
	ggufTypeArray   uint32 = 9
	ggufTypeUint64  uint32 = 10
	ggufTypeInt64   uint32 = 11
	ggufTypeFloat64 uint32 = 12
)

func ggufScalarSize(vt uint32) int64 {
	switch vt {
	case ggufTypeUint8, ggufTypeInt8, ggufTypeBool:
		return 1
	case ggufTypeUint16, ggufTypeInt16:
		return 2
	case ggufTypeUint32, ggufTypeInt32, ggufTypeFloat32:
		return 4
	case ggufTypeUint64, ggufTypeInt64, ggufTypeFloat64:
		return 8
	default:
		return -1
	}
}

type ggufReader struct {
	f  *os.File
	br *bufio.Reader
}

func newGGUFReader(f *os.File) *ggufReader {
	return &ggufReader{f: f, br: bufio.NewReaderSize(f, 16384)}
}

func (r *ggufReader) readFull(buf []byte) error {
	_, err := io.ReadFull(r.br, buf)
	return err
}

func (r *ggufReader) skip(n int64) error {
	if n <= 0 {
		return nil
	}
	if int64(r.br.Buffered()) >= n {
		_, err := r.br.Discard(int(n))
		return err
	}
	rem := n - int64(r.br.Buffered())
	if _, err := r.br.Discard(r.br.Buffered()); err != nil {
		return err
	}
	if _, err := r.f.Seek(rem, io.SeekCurrent); err != nil {
		return err
	}
	r.br.Reset(r.f)
	return nil
}

func (r *ggufReader) readU32() (uint32, error) {
	var b [4]byte
	if err := r.readFull(b[:]); err != nil {
		return 0, err
	}
	return binary.LittleEndian.Uint32(b[:]), nil
}

func (r *ggufReader) readU64() (uint64, error) {
	var b [8]byte
	if err := r.readFull(b[:]); err != nil {
		return 0, err
	}
	return binary.LittleEndian.Uint64(b[:]), nil
}

func (r *ggufReader) readString(maxLen uint64) (string, error) {
	ln, err := r.readU64()
	if err != nil {
		return "", err
	}
	if ln > maxLen {
		if err := r.skip(int64(ln)); err != nil {
			return "", err
		}
		return "", nil
	}
	buf := make([]byte, ln)
	if err := r.readFull(buf); err != nil {
		return "", err
	}
	return string(buf), nil
}

func (r *ggufReader) readIntValue(vt uint32) (int64, bool, error) {
	switch vt {
	case ggufTypeUint8:
		var b [1]byte
		if err := r.readFull(b[:]); err != nil {
			return 0, false, err
		}
		return int64(b[0]), true, nil
	case ggufTypeInt8:
		var b [1]byte
		if err := r.readFull(b[:]); err != nil {
			return 0, false, err
		}
		return int64(int8(b[0])), true, nil
	case ggufTypeUint16:
		var b [2]byte
		if err := r.readFull(b[:]); err != nil {
			return 0, false, err
		}
		return int64(binary.LittleEndian.Uint16(b[:])), true, nil
	case ggufTypeInt16:
		var b [2]byte
		if err := r.readFull(b[:]); err != nil {
			return 0, false, err
		}
		return int64(int16(binary.LittleEndian.Uint16(b[:]))), true, nil
	case ggufTypeUint32:
		v, err := r.readU32()
		return int64(v), err == nil, err
	case ggufTypeInt32:
		v, err := r.readU32()
		return int64(int32(v)), err == nil, err
	case ggufTypeUint64:
		v, err := r.readU64()
		return int64(v), err == nil, err
	case ggufTypeInt64:
		v, err := r.readU64()
		return int64(v), err == nil, err
	default:
		return 0, false, r.skipValue(vt, 0)
	}
}

func (r *ggufReader) readIntOrArraySum(vt uint32) (scalar int64, arraySum int64, arrayCount int, isArray bool, err error) {
	if vt != ggufTypeArray {
		v, ok, err := r.readIntValue(vt)
		if !ok || err != nil {
			return 0, 0, 0, false, err
		}
		return v, 0, 0, false, nil
	}
	elemType, err := r.readU32()
	if err != nil {
		return 0, 0, 0, true, err
	}
	elemCount, err := r.readU64()
	if err != nil {
		return 0, 0, 0, true, err
	}
	if elemCount > 2000000 {
		return 0, 0, 0, true, io.ErrUnexpectedEOF
	}
	isIntElem := elemType == ggufTypeUint8 || elemType == ggufTypeInt8 ||
		elemType == ggufTypeUint16 || elemType == ggufTypeInt16 ||
		elemType == ggufTypeUint32 || elemType == ggufTypeInt32 ||
		elemType == ggufTypeUint64 || elemType == ggufTypeInt64
	if !isIntElem || elemCount > 2048 {
		if sz := ggufScalarSize(elemType); sz > 0 {
			return 0, 0, 0, true, r.skip(int64(elemCount) * sz)
		}
		for i := uint64(0); i < elemCount; i++ {
			if err := r.skipValue(elemType, 1); err != nil {
				return 0, 0, 0, true, err
			}
		}
		return 0, 0, 0, true, nil
	}
	var sum int64
	for i := uint64(0); i < elemCount; i++ {
		v, ok, err := r.readIntValue(elemType)
		if err != nil {
			return 0, 0, 0, true, err
		}
		if ok && v > 0 {
			sum += v
		}
	}
	return 0, sum, int(elemCount), true, nil
}

func (r *ggufReader) skipValue(vt uint32, depth int) error {
	if depth > 4 {
		return io.ErrUnexpectedEOF
	}
	if sz := ggufScalarSize(vt); sz > 0 {
		return r.skip(sz)
	}
	switch vt {
	case ggufTypeString:
		ln, err := r.readU64()
		if err != nil {
			return err
		}
		return r.skip(int64(ln))
	case ggufTypeArray:
		elemType, err := r.readU32()
		if err != nil {
			return err
		}
		elemCount, err := r.readU64()
		if err != nil {
			return err
		}
		if elemCount > 2000000 {
			return io.ErrUnexpectedEOF
		}
		if sz := ggufScalarSize(elemType); sz > 0 {
			return r.skip(int64(elemCount) * sz)
		}
		for i := uint64(0); i < elemCount; i++ {
			if err := r.skipValue(elemType, depth+1); err != nil {
				return err
			}
		}
		return nil
	default:
		return io.ErrUnexpectedEOF
	}
}

func InspectGGUFHeader(path string) GGUFMeta {
	if strings.TrimSpace(path) == "" {
		return GGUFMeta{}
	}
	st, err := os.Stat(path)
	if err != nil || st.IsDir() || st.Size() < 24 {
		return GGUFMeta{}
	}
	ggufCacheMu.Lock()
	if ent, ok := ggufCache[path]; ok && ent.modUnix == st.ModTime().UnixNano() && ent.size == st.Size() {
		ggufCacheMu.Unlock()
		return ent.meta
	}
	ggufCacheMu.Unlock()

	meta := parseGGUFFile(path)
	ggufCacheMu.Lock()
	ggufCache[path] = ggufCacheEntry{
		modUnix: st.ModTime().UnixNano(),
		size:    st.Size(),
		meta:    meta,
	}
	ggufCacheMu.Unlock()
	return meta
}

func parseGGUFFile(path string) GGUFMeta {
	f, err := os.Open(path)
	if err != nil {
		return GGUFMeta{}
	}
	defer f.Close()

	r := newGGUFReader(f)
	var magic [4]byte
	if err := r.readFull(magic[:]); err != nil || string(magic[:]) != "GGUF" {
		return GGUFMeta{}
	}
	ver, err := r.readU32()
	if err != nil || (ver != 2 && ver != 3) {
		return GGUFMeta{}
	}
	if _, err := r.readU64(); err != nil { // tensor count
		return GGUFMeta{}
	}
	kvCount, err := r.readU64()
	if err != nil {
		return GGUFMeta{}
	}
	if kvCount > 4096 {
		kvCount = 4096
	}

	var (
		meta         GGUFMeta
		headCount    int
		headKV       int
		headKVArrSum int
		headKVArrCnt int
		embdLen      int
		keyLen       int
		valLen       int
		loopStart    int
		loopEnd      int
		loopCount    int
	)

	for i := uint64(0); i < kvCount; i++ {
		k, err := r.readString(256)
		if err != nil {
			break
		}
		vt, err := r.readU32()
		if err != nil {
			break
		}

		switch {
		case k == "general.architecture" && vt == ggufTypeString:
			if v, err := r.readString(128); err == nil {
				meta.Architecture = strings.TrimSpace(v)
			}
		case k == "general.name" && vt == ggufTypeString:
			if v, err := r.readString(256); err == nil {
				meta.ModelName = strings.TrimSpace(v)
			}
		case strings.HasSuffix(k, ".context_length"):
			if v, ok, err := r.readIntValue(vt); err == nil && ok && v > 0 && v <= 16777216 {
				meta.MaxContext = int(v)
			}
		case strings.HasSuffix(k, ".block_count"):
			if v, ok, err := r.readIntValue(vt); err == nil && ok && v > 0 && v <= 1024 {
				meta.BlockCount = int(v)
			}
		case strings.HasSuffix(k, ".expert_count"):
			if v, ok, err := r.readIntValue(vt); err == nil && ok && v > 0 && v <= 4096 {
				meta.ExpertCount = int(v)
			}
		case strings.HasSuffix(k, ".expert_used_count"):
			if v, ok, err := r.readIntValue(vt); err == nil && ok && v > 0 && v <= 512 {
				meta.ExpertUsedCount = int(v)
			}
		case strings.HasSuffix(k, ".attention.head_count"):
			if v, arrSum, arrCnt, isArr, err := r.readIntOrArraySum(vt); err == nil {
				if isArr && arrCnt > 0 && arrSum > 0 {
					headCount = int(arrSum / int64(arrCnt))
				} else if !isArr && v > 0 {
					headCount = int(v)
				}
			}
		case strings.HasSuffix(k, ".attention.head_count_kv"):
			if v, arrSum, arrCnt, isArr, err := r.readIntOrArraySum(vt); err == nil {
				if isArr && arrCnt > 0 {
					headKVArrSum = int(arrSum)
					headKVArrCnt = arrCnt
				} else if !isArr && v > 0 {
					headKV = int(v)
				}
			}
		case strings.HasSuffix(k, ".loop.start"):
			if v, ok, err := r.readIntValue(vt); err == nil && ok && v >= 0 {
				loopStart = int(v)
			}
		case strings.HasSuffix(k, ".loop.end"):
			if v, ok, err := r.readIntValue(vt); err == nil && ok && v > 0 {
				loopEnd = int(v)
			}
		case strings.HasSuffix(k, ".loop.count"):
			if v, ok, err := r.readIntValue(vt); err == nil && ok && v > 1 && v <= 16 {
				loopCount = int(v)
			}
		case strings.HasSuffix(k, ".embedding_length"):
			if v, ok, err := r.readIntValue(vt); err == nil && ok && v > 0 {
				embdLen = int(v)
			}
		case strings.HasSuffix(k, ".attention.key_length"):
			if v, ok, err := r.readIntValue(vt); err == nil && ok && v > 0 {
				keyLen = int(v)
			}
		case strings.HasSuffix(k, ".attention.value_length"):
			if v, ok, err := r.readIntValue(vt); err == nil && ok && v > 0 {
				valLen = int(v)
			}
		default:
			if err := r.skipValue(vt, 0); err != nil {
				goto done
			}
		}
	}

done:
	if meta.BlockCount > 0 {
		kDim := keyLen
		if kDim <= 0 && embdLen > 0 && headCount > 0 {
			kDim = embdLen / headCount
		}
		if kDim <= 0 {
			kDim = 128
		}
		vDim := valLen
		if vDim <= 0 {
			vDim = kDim
		}
		effBlocks := meta.BlockCount
		if loopCount > 1 && loopEnd > loopStart {
			effBlocks += (loopEnd - loopStart) * (loopCount - 1)
		}
		if headKVArrCnt > 0 && headKVArrSum > 0 {
			// Exact per-layer KV head sum from array metadata (handles hybrid DeltaNet/GQA cleanly)
			totalHeads := headKVArrSum
			if loopCount > 1 && loopEnd > loopStart && headKVArrCnt == meta.BlockCount {
				avg := float64(headKVArrSum) / float64(headKVArrCnt)
				totalHeads += int(avg * float64((loopEnd-loopStart)*(loopCount-1)))
			}
			meta.KVBytesPerTokenF16 = totalHeads * (kDim + vDim) * 2
		} else {
			kvHeads := headKV
			if kvHeads <= 0 {
				kvHeads = headCount
			}
			if kvHeads <= 0 && embdLen > 0 && kDim > 0 {
				kvHeads = embdLen / kDim
			}
			if kvHeads <= 0 {
				kvHeads = 4
			}
			// FP16 KV bytes per token across all layers = effBlocks * kvHeads * (kDim + vDim) * 2
			meta.KVBytesPerTokenF16 = effBlocks * kvHeads * (kDim + vDim) * 2
		}
	}
	return meta
}

func FormatContextShort(tokens int) string {
	if tokens <= 0 {
		return ""
	}
	if tokens >= 1000000 {
		m := float64(tokens) / 1048576.0
		if m >= 0.95 && m <= 1.05 {
			return "1M"
		}
		if m >= 1.9 && m <= 2.1 {
			return "2M"
		}
		return fmt.Sprintf("%.1fM", float64(tokens)/1000000.0)
	}
	k := tokens / 1024
	if tokens%1000 == 0 && tokens%1024 != 0 {
		k = tokens / 1000
	}
	return fmt.Sprintf("%dK", k)
}
