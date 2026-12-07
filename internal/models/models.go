package models

import (
	"fmt"
	"math"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"

	"github.com/zunem001/forgellama-studio/internal/config"
	"github.com/zunem001/forgellama-studio/internal/platform"
)

var (
	reShard = regexp.MustCompile(`^(.+)-(\d{5})-of-(\d{5})\.gguf$`)
	reQuant = regexp.MustCompile(`(UD-(?:IQ|Q)\d_[A-Z0-9_]+|(?:IQ|Q)\d_[A-Z0-9_]+|MXFP4|BF16|F16|F32)`)
	reSlug  = regexp.MustCompile(`[^a-z0-9]+`)
)

type LocalModel struct {
	ID                 string   `json:"id"`
	Name               string   `json:"name"`
	Kind               string   `json:"kind"` // model, mmproj, partial
	Quantization       string   `json:"quantization"`
	Architecture       string   `json:"architecture,omitempty"`
	MaxContext         int      `json:"maxContext,omitempty"`
	BlockCount         int      `json:"blockCount,omitempty"`
	ExpertCount        int      `json:"expertCount,omitempty"`
	ExpertUsedCount    int      `json:"expertUsedCount,omitempty"`
	KVBytesPerTokenF16 int      `json:"kvBytesPerTokenF16,omitempty"`
	ShardCount         int      `json:"shardCount"`
	ExpectedShards     int      `json:"expectedShards"`
	Complete           bool     `json:"complete"`
	Files              []string `json:"files"`
	TotalBytes         int64    `json:"totalBytes"`
	SizeGB             float64  `json:"sizeGB"`
	LastModified       string   `json:"lastModified"`
	InUse              bool     `json:"inUse"`
}

type Inventory struct {
	ModelDir    string       `json:"modelDir"`
	Drive       string       `json:"drive"`
	DiskFreeGB  float64      `json:"diskFreeGB"`
	DiskTotalGB float64      `json:"diskTotalGB"`
	Models      []LocalModel `json:"models"`
}

type Preset struct {
	ID                 string  `json:"id"`
	Name               string  `json:"name"`
	Subtitle           string  `json:"subtitle"`
	Badge              string  `json:"badge"`
	Context            int     `json:"context"`
	MaxContext         int     `json:"maxContext,omitempty"`
	BlockCount         int     `json:"blockCount,omitempty"`
	ExpertCount        int     `json:"expertCount,omitempty"`
	ExpertUsedCount    int     `json:"expertUsedCount,omitempty"`
	KVBytesPerTokenF16 int     `json:"kvBytesPerTokenF16,omitempty"`
	SizeGB             float64 `json:"sizeGB"`
	Vision             bool    `json:"vision"`
	Flags              string  `json:"flags"`
	DefaultFlags       string  `json:"defaultFlags,omitempty"`
	Customized         bool    `json:"customized,omitempty"`
	Available          bool    `json:"available"`
	Discovered         bool    `json:"discovered"`
	PrimaryFile        string  `json:"primaryFile"`
}

func ExtractQuantBadge(name string) string {
	if m := reQuant.FindStringSubmatch(name); len(m) == 2 {
		return m[1]
	}
	return "GGUF"
}

func ScanInventory(modelDir string, runningCmd, runningModelPath string, isActivePart func(string) bool) Inventory {
	disk := platform.GetDiskSpace(modelDir)
	inv := Inventory{
		ModelDir:    modelDir,
		Drive:       disk.Drive,
		DiskFreeGB:  disk.DiskFreeGB,
		DiskTotalGB: disk.DiskTotalGB,
		Models:      []LocalModel{},
	}
	entries, err := os.ReadDir(modelDir)
	if err != nil {
		return inv
	}

	type shardGroup struct {
		base     string
		expected int
		files    []os.DirEntry
	}
	groups := make(map[string]*shardGroup)
	var groupKeys []string
	var singles []os.DirEntry
	var parts []os.DirEntry

	for _, e := range entries {
		if e.IsDir() {
			continue
		}
		name := e.Name()
		low := strings.ToLower(name)
		if strings.HasSuffix(low, ".gguf") {
			if m := reShard.FindStringSubmatch(name); len(m) == 4 {
				base := m[1]
				exp, _ := strconv.Atoi(m[3])
				if _, ok := groups[base]; !ok {
					groups[base] = &shardGroup{base: base, expected: exp}
					groupKeys = append(groupKeys, base)
				}
				groups[base].files = append(groups[base].files, e)
			} else {
				singles = append(singles, e)
			}
		} else if strings.HasSuffix(low, ".gguf.part") {
			parts = append(parts, e)
		}
	}

	sort.Strings(groupKeys)
	for _, base := range groupKeys {
		g := groups[base]
		sort.Slice(g.files, func(i, j int) bool { return g.files[i].Name() < g.files[j].Name() })
		var fnames []string
		var tot int64
		var latest string
		inUse := false
		for _, f := range g.files {
			fn := f.Name()
			fnames = append(fnames, fn)
			if info, err := f.Info(); err == nil {
				tot += info.Size()
				mt := info.ModTime().Format("2006-01-02 15:04")
				if mt > latest {
					latest = mt
				}
			}
			if fileMatchesRunning(fn, runningCmd, runningModelPath) {
				inUse = true
			}
		}
		gMeta := InspectGGUFHeader(filepath.Join(modelDir, fnames[0]))
		inv.Models = append(inv.Models, LocalModel{
			ID:                 fnames[0],
			Name:               base,
			Kind:               "model",
			Quantization:       ExtractQuantBadge(base),
			Architecture:       gMeta.Architecture,
			MaxContext:         gMeta.MaxContext,
			BlockCount:         gMeta.BlockCount,
			ExpertCount:        gMeta.ExpertCount,
			ExpertUsedCount:    gMeta.ExpertUsedCount,
			KVBytesPerTokenF16: gMeta.KVBytesPerTokenF16,
			ShardCount:         len(fnames),
			ExpectedShards:     g.expected,
			Complete:           len(fnames) >= g.expected,
			Files:              fnames,
			TotalBytes:         tot,
			SizeGB:             round2(float64(tot) / 1073741824.0),
			LastModified:       latest,
			InUse:              inUse,
		})
	}

	sort.Slice(singles, func(i, j int) bool { return singles[i].Name() < singles[j].Name() })
	for _, f := range singles {
		fn := f.Name()
		isMM := strings.HasPrefix(strings.ToLower(fn), "mmproj")
		var sz int64
		var mod string
		if info, err := f.Info(); err == nil {
			sz = info.Size()
			mod = info.ModTime().Format("2006-01-02 15:04")
		}
		kind := "model"
		if isMM {
			kind = "mmproj"
		}
		var gMeta GGUFMeta
		if kind == "model" {
			gMeta = InspectGGUFHeader(filepath.Join(modelDir, fn))
		}
		inv.Models = append(inv.Models, LocalModel{
			ID:                 fn,
			Name:               strings.TrimSuffix(fn, filepath.Ext(fn)),
			Kind:               kind,
			Quantization:       ExtractQuantBadge(fn),
			Architecture:       gMeta.Architecture,
			MaxContext:         gMeta.MaxContext,
			BlockCount:         gMeta.BlockCount,
			ExpertCount:        gMeta.ExpertCount,
			ExpertUsedCount:    gMeta.ExpertUsedCount,
			KVBytesPerTokenF16: gMeta.KVBytesPerTokenF16,
			ShardCount:         1,
			ExpectedShards:     1,
			Complete:           true,
			Files:              []string{fn},
			TotalBytes:         sz,
			SizeGB:             round2(float64(sz) / 1073741824.0),
			LastModified:       mod,
			InUse:              fileMatchesRunning(fn, runningCmd, runningModelPath),
		})
	}

	for _, pf := range parts {
		fn := pf.Name()
		full := filepath.Join(modelDir, fn)
		if isActivePart != nil && isActivePart(full) {
			continue
		}
		var sz int64
		var mod string
		if info, err := pf.Info(); err == nil {
			sz = info.Size()
			mod = info.ModTime().Format("2006-01-02 15:04")
		}
		inv.Models = append(inv.Models, LocalModel{
			ID:             fn,
			Name:           strings.TrimSuffix(fn, ".gguf.part"),
			Kind:           "partial",
			Quantization:   "Incomplete",
			ShardCount:     1,
			ExpectedShards: 1,
			Complete:       false,
			Files:          []string{fn},
			TotalBytes:     sz,
			SizeGB:         round2(float64(sz) / 1073741824.0),
			LastModified:   mod,
		})
	}

	return inv
}

func DeleteModel(modelDir, primaryID string, inv Inventory, forceStop bool, stopServer func()) (deleted []string, freedGB float64, inUseErr bool, statusCode int, err error) {
	safeID := filepath.Base(primaryID)
	low := strings.ToLower(safeID)
	if safeID == "" || safeID == "." || safeID == ".." || (!strings.HasSuffix(low, ".gguf") && !strings.HasSuffix(low, ".gguf.part")) {
		return nil, 0, false, 400, fmt.Errorf("invalid model filename")
	}

	var target *LocalModel
	for i := range inv.Models {
		if strings.EqualFold(inv.Models[i].ID, safeID) {
			target = &inv.Models[i]
			break
		}
	}
	if target == nil {
		return nil, 0, false, 404, fmt.Errorf("model not found: %s", safeID)
	}

	if target.InUse {
		if !forceStop {
			return nil, 0, true, 409, fmt.Errorf("model is currently loaded by the running server")
		}
		if stopServer != nil {
			stopServer()
		}
	}

	absDir, err := filepath.Abs(modelDir)
	if err != nil {
		return nil, 0, false, 500, err
	}
	prefix := strings.TrimRight(absDir, string(os.PathSeparator)) + string(os.PathSeparator)

	var freedBytes int64
	for _, fn := range target.Files {
		clean := filepath.Base(fn)
		clow := strings.ToLower(clean)
		if !strings.HasSuffix(clow, ".gguf") && !strings.HasSuffix(clow, ".gguf.part") {
			continue
		}
		full, err := filepath.Abs(filepath.Join(absDir, clean))
		if err != nil || !strings.HasPrefix(strings.ToLower(full), strings.ToLower(prefix)) {
			continue
		}
		if info, err := os.Stat(full); err == nil {
			sz := info.Size()
			if err := os.Remove(full); err != nil {
				return deleted, round2(float64(freedBytes) / 1073741824.0), false, 500, err
			}
			freedBytes += sz
			deleted = append(deleted, clean)
		}
	}
	return deleted, round2(float64(freedBytes) / 1073741824.0), false, 200, nil
}

func BuildPresets(cfg config.Config) []Preset {
	dir := cfg.ModelDir
	port := cfg.ServerPort
	if port <= 0 {
		port = 9931
	}

	qwenFile := "Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf"
	mmFile := "mmproj-F16.gguf"
	gemFile := "Gemma-4-E4B-Uncensored-HauhauCS-Aggressive-Q6_K_P.gguf"

	qwenExists := fileExists(filepath.Join(dir, qwenFile))
	mmExists := fileExists(filepath.Join(dir, mmFile))
	gemExists := fileExists(filepath.Join(dir, gemFile))

	qwenGB := modelDiskSizeGB(dir, qwenFile)
	mmGB := modelDiskSizeGB(dir, mmFile)
	gemGB := modelDiskSizeGB(dir, gemFile)

	var list []Preset
	if qwenExists {
		qMeta := InspectGGUFHeader(filepath.Join(dir, qwenFile))
		qMaxCtx := qMeta.MaxContext
		if qMaxCtx <= 0 {
			qMaxCtx = 1048576
		}
		q64 := config.SetPortInFlags(config.DefaultQwen4_64K, port)
		q32 := strings.Replace(q64, "-c 64000", "-c 32000", 1)
		q1M := strings.Replace(q64, "-c 64000", fmt.Sprintf("-c %d", qMaxCtx), 1)
		qTxt := strings.Replace(q64, " --mmproj mmproj-F16.gguf", "", 1)
		totMM := qwenGB
		if mmExists {
			totMM = round2(qwenGB + mmGB)
		}
		maxLbl := FormatContextShort(qMaxCtx)
		list = append(list,
			Preset{ID: "qwen4-64k", Name: "Qwen4 35B-A3B · Balanced", Subtitle: fmt.Sprintf("Multimodal MoE · Native %s max context", maxLbl), Badge: "Q4_K_XL", Context: 64000, MaxContext: qMaxCtx, BlockCount: qMeta.BlockCount, ExpertCount: qMeta.ExpertCount, ExpertUsedCount: qMeta.ExpertUsedCount, KVBytesPerTokenF16: qMeta.KVBytesPerTokenF16, SizeGB: totMM, Vision: mmExists, Flags: q64, Available: qwenExists && mmExists, PrimaryFile: qwenFile},
			Preset{ID: "qwen4-1m", Name: fmt.Sprintf("Qwen4 35B-A3B · %s Max", maxLbl), Subtitle: fmt.Sprintf("Full %s native context · Q4 KV compressed", maxLbl), Badge: "Q4_K_XL", Context: qMaxCtx, MaxContext: qMaxCtx, BlockCount: qMeta.BlockCount, ExpertCount: qMeta.ExpertCount, ExpertUsedCount: qMeta.ExpertUsedCount, KVBytesPerTokenF16: qMeta.KVBytesPerTokenF16, SizeGB: totMM, Vision: mmExists, Flags: q1M, Available: qwenExists && mmExists, PrimaryFile: qwenFile},
			Preset{ID: "qwen4-32k", Name: "Qwen4 35B-A3B · Fast (32K)", Subtitle: "Lower KV pressure · Multimodal", Badge: "Q4_K_XL", Context: 32000, MaxContext: qMaxCtx, BlockCount: qMeta.BlockCount, ExpertCount: qMeta.ExpertCount, ExpertUsedCount: qMeta.ExpertUsedCount, KVBytesPerTokenF16: qMeta.KVBytesPerTokenF16, SizeGB: totMM, Vision: mmExists, Flags: q32, Available: qwenExists && mmExists, PrimaryFile: qwenFile},
			Preset{ID: "qwen4-text", Name: "Qwen4 35B-A3B · Text Only", Subtitle: "No mmproj · +860 MB extra VRAM headroom", Badge: "Q4_K_XL", Context: 64000, MaxContext: qMaxCtx, BlockCount: qMeta.BlockCount, ExpertCount: qMeta.ExpertCount, ExpertUsedCount: qMeta.ExpertUsedCount, KVBytesPerTokenF16: qMeta.KVBytesPerTokenF16, SizeGB: qwenGB, Vision: false, Flags: qTxt, Available: qwenExists, PrimaryFile: qwenFile},
		)
	}
	if gemExists {
		gMeta := InspectGGUFHeader(filepath.Join(dir, gemFile))
		gMaxCtx := gMeta.MaxContext
		if gMaxCtx <= 0 {
			gMaxCtx = 131072
		}
		gFlags := config.SetPortInFlags(config.DefaultGemma, port)
		gmm := findMatchingMmproj(dir, "gemma")
		if gmm != "" {
			gFlags += ` --mmproj "` + gmm + `"`
		}
		list = append(list, Preset{
			ID: "gemma-e4b", Name: "Gemma 4 E4B", Subtitle: fmt.Sprintf("100%% GPU resident · Native %s max context", FormatContextShort(gMaxCtx)),
			Badge: "Q6_K_P", Context: 16384, MaxContext: gMaxCtx, BlockCount: gMeta.BlockCount, KVBytesPerTokenF16: gMeta.KVBytesPerTokenF16, SizeGB: gemGB, Vision: gmm != "", Flags: gFlags, Available: true, PrimaryFile: gemFile,
		})
	}

	// Auto-discover any other GGUF models in modelDir
	entries, err := os.ReadDir(dir)
	if err == nil {
		sort.Slice(entries, func(i, j int) bool { return entries[i].Name() < entries[j].Name() })
		for _, e := range entries {
			if e.IsDir() {
				continue
			}
			fn := e.Name()
			low := strings.ToLower(fn)
			if !strings.HasSuffix(low, ".gguf") || strings.HasPrefix(low, "mmproj") {
				continue
			}
			if strings.EqualFold(fn, qwenFile) || strings.EqualFold(fn, gemFile) {
				continue
			}
			if m := reShard.FindStringSubmatch(fn); len(m) == 4 {
				idx, _ := strconv.Atoi(m[2])
				if idx > 1 {
					continue
				}
			}

			base := strings.TrimSuffix(fn, ".gguf")
			if m := reShard.FindStringSubmatch(fn); len(m) == 4 {
				base = m[1]
			}
			slug := strings.Trim(reSlug.ReplaceAllString(strings.ToLower(base), "-"), "-")
			alias := slug
			if len(alias) > 28 {
				alias = strings.Trim(alias[:28], "-")
			}
			dMeta := InspectGGUFHeader(filepath.Join(dir, fn))
			mm := findMatchingMmproj(dir, base)
			mmArg := ""
			sub := "Local GGUF · Auto-fit GPU + RAM"
			if mm != "" {
				mmArg = ` --mmproj "` + mm + `"`
				sub = "Local GGUF · Multimodal auto-fit"
			}
			if dMeta.MaxContext > 0 {
				sub += fmt.Sprintf(" · Max %s ctx", FormatContextShort(dMeta.MaxContext))
			}
			flags := fmt.Sprintf(`-m "%s"%s --port %d --host 127.0.0.1 --alias %s --jinja --parallel 1 --fit on -fa on -c 16384 -ctk q8_0 -ctv q8_0 --temp 0.8 --metrics`, fn, mmArg, port, alias)
			list = append(list, Preset{
				ID:                 "model-" + slug,
				Name:               base,
				Subtitle:           sub,
				Badge:              ExtractQuantBadge(base),
				Context:            16384,
				MaxContext:         dMeta.MaxContext,
				BlockCount:         dMeta.BlockCount,
				ExpertCount:        dMeta.ExpertCount,
				ExpertUsedCount:    dMeta.ExpertUsedCount,
				KVBytesPerTokenF16: dMeta.KVBytesPerTokenF16,
				SizeGB:             modelDiskSizeGB(dir, fn),
				Vision:             mm != "",
				Flags:              flags,
				Available:          true,
				Discovered:         true,
				PrimaryFile:        fn,
			})
		}
	}

	for i := range list {
		list[i].DefaultFlags = list[i].Flags
		if ov, ok := cfg.PresetOverrides[list[i].ID]; ok && strings.TrimSpace(ov) != "" {
			ov = config.SetPortInFlags(strings.TrimSpace(ov), port)
			list[i].Flags = ov
			list[i].Customized = config.NormalizeFlags(ov) != config.NormalizeFlags(list[i].DefaultFlags)
			if c := config.ParseContextFromFlags(ov); c > 0 {
				list[i].Context = c
			}
			list[i].Vision = strings.Contains(ov, "--mmproj")
		}
	}

	if list == nil {
		list = []Preset{}
	}
	return list
}

func findMatchingMmproj(dir, modelBase string) string {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return ""
	}
	toks := strings.Fields(strings.TrimSpace(reSlug.ReplaceAllString(strings.ToLower(modelBase), " ")))
	if len(toks) == 0 {
		return ""
	}
	pair := toks[0]
	if len(toks) >= 2 {
		pair = toks[0] + "-" + toks[1]
	}
	for _, e := range entries {
		if e.IsDir() {
			continue
		}
		fn := e.Name()
		low := strings.ToLower(fn)
		if !strings.HasPrefix(low, "mmproj") || !strings.HasSuffix(low, ".gguf") || low == "mmproj-f16.gguf" {
			continue
		}
		if strings.Contains(low, pair) || (len(toks[0]) >= 4 && strings.Contains(low, toks[0])) {
			return fn
		}
	}
	return ""
}

func modelDiskSizeGB(dir, firstFile string) float64 {
	full := filepath.Join(dir, firstFile)
	info, err := os.Stat(full)
	if err != nil {
		return 0
	}
	if m := reShard.FindStringSubmatch(firstFile); len(m) == 4 {
		base := m[1]
		var sum int64
		if entries, err := os.ReadDir(dir); err == nil {
			for _, e := range entries {
				if !e.IsDir() && strings.HasPrefix(e.Name(), base+"-") && strings.HasSuffix(strings.ToLower(e.Name()), ".gguf") {
					if fi, err := e.Info(); err == nil {
						sum += fi.Size()
					}
				}
			}
		}
		return round2(float64(sum) / 1073741824.0)
	}
	return round2(float64(info.Size()) / 1073741824.0)
}

func fileMatchesRunning(fn, runningCmd, runningModelPath string) bool {
	if fn == "" {
		return false
	}
	lowFn := strings.ToLower(fn)
	if runningCmd != "" && strings.Contains(strings.ToLower(runningCmd), lowFn) {
		return true
	}
	if runningModelPath != "" && strings.Contains(strings.ToLower(runningModelPath), lowFn) {
		return true
	}
	return false
}

func fileExists(p string) bool {
	info, err := os.Stat(p)
	return err == nil && !info.IsDir()
}

func round2(v float64) float64 {
	return math.Round(v*100) / 100
}
