package hf

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"math"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/zunem001/forgellama-studio/internal/models"
	"github.com/zunem001/forgellama-studio/internal/platform"
)

var (
	reDirectRepo = regexp.MustCompile(`(?:https?://(?:www\.)?huggingface\.co/)?([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)`)
	reValidRepo  = regexp.MustCompile(`^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$`)
	reShard      = regexp.MustCompile(`^(.+)-(\d{5})-of-(\d{5})\.gguf$`)
	reRecQuant   = regexp.MustCompile(`^(UD-Q4_K_XL|Q4_K_M|Q4_K_XL|Q5_K_M|Q6_K|Q6_K_P)$`)
	reSlug       = regexp.MustCompile(`[^a-z0-9]+`)
)

type SearchItem struct {
	ID           string `json:"id"`
	Author       string `json:"author"`
	Name         string `json:"name"`
	Downloads    int    `json:"downloads"`
	Likes        int    `json:"likes"`
	PipelineTag  string `json:"pipelineTag"`
	LastModified string `json:"lastModified"`
	Gated        bool   `json:"gated"`
}

type SearchResponse struct {
	OK    bool         `json:"ok"`
	Error string       `json:"error,omitempty"`
	Items []SearchItem `json:"items"`
}

type RepoFile struct {
	Path     string `json:"path"`
	FileName string `json:"fileName"`
	SaveAs   string `json:"saveAs,omitempty"`
	Size     int64  `json:"size"`
}

type MmprojItem struct {
	Path      string  `json:"path"`
	FileName  string  `json:"fileName"`
	SaveAs    string  `json:"saveAs"`
	Size      int64   `json:"size"`
	SizeMB    float64 `json:"sizeMB"`
	Installed bool    `json:"installed"`
}

type QuantGroup struct {
	ID          string     `json:"id"`
	Quant       string     `json:"quant"`
	DisplayName string     `json:"displayName"`
	ShardCount  int        `json:"shardCount"`
	TotalBytes  int64      `json:"totalBytes"`
	SizeGB      float64    `json:"sizeGB"`
	Recommended bool       `json:"recommended"`
	Fit         string     `json:"fit"`
	FitLabel    string     `json:"fitLabel"`
	FitsDisk    bool       `json:"fitsDisk"`
	Installed   bool       `json:"installed"`
	Files       []RepoFile `json:"files"`
}

type RepoDetail struct {
	OK          bool         `json:"ok"`
	Error       string       `json:"error,omitempty"`
	ID          string       `json:"id"`
	Downloads   int          `json:"downloads"`
	Likes       int          `json:"likes"`
	PipelineTag string       `json:"pipelineTag"`
	Gated       bool         `json:"gated"`
	URL         string       `json:"url"`
	VRAMTotalGB float64      `json:"vramTotalGB"`
	RAMTotalGB  float64      `json:"ramTotalGB"`
	DiskFreeGB  float64      `json:"diskFreeGB"`
	Mmproj      []MmprojItem `json:"mmproj"`
	Quants      []QuantGroup `json:"quants"`
}

type hfModelRaw struct {
	ID           string `json:"id"`
	Downloads    int    `json:"downloads"`
	Likes        int    `json:"likes"`
	PipelineTag  string `json:"pipeline_tag"`
	LastModified string `json:"lastModified"`
	Gated        any    `json:"gated"`
}

type hfTreeNode struct {
	Type string `json:"type"`
	Path string `json:"path"`
	Size int64  `json:"size"`
	LFS  *struct {
		Size int64 `json:"size"`
	} `json:"lfs"`
}

func isGated(v any) bool {
	if v == nil {
		return false
	}
	if b, ok := v.(bool); ok {
		return b
	}
	if s, ok := v.(string); ok {
		return s != "" && s != "false"
	}
	return true
}

func hfGetJSON(rawURL, token string, out any) error {
	cli := &http.Client{Timeout: 14 * time.Second}
	req, err := http.NewRequest("GET", rawURL, nil)
	if err != nil {
		return err
	}
	req.Header.Set("User-Agent", "ForgeLlamaStudio/1.0")
	if token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}
	resp, err := cli.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode >= 400 {
		return fmt.Errorf("HTTP %d from Hugging Face", resp.StatusCode)
	}
	return json.NewDecoder(resp.Body).Decode(out)
}

func Search(query, sortBy, token string) SearchResponse {
	q := strings.TrimSpace(query)
	switch sortBy {
	case "downloads", "likes", "lastModified", "trendingScore":
	default:
		sortBy = "downloads"
	}

	seen := map[string]bool{}
	items := []SearchItem{}

	// Support pasting direct repo ID or full Hugging Face URL
	directRepo := ""
	if m := reDirectRepo.FindStringSubmatch(q); len(m) == 2 {
		cand := m[1]
		for _, cut := range []string{"/tree/", "/blob/", "/resolve/"} {
			if idx := strings.Index(cand, cut); idx > 0 {
				cand = cand[:idx]
			}
		}
		if reValidRepo.MatchString(cand) {
			directRepo = cand
		}
	}

	if directRepo != "" {
		var one hfModelRaw
		if err := hfGetJSON("https://huggingface.co/api/models/"+directRepo, token, &one); err == nil && one.ID != "" {
			seen[one.ID] = true
			items = append(items, toSearchItem(one))
		}
	}

	searchTerm := q
	if directRepo != "" {
		parts := strings.Split(directRepo, "/")
		searchTerm = parts[len(parts)-1]
	}

	u := fmt.Sprintf("https://huggingface.co/api/models?filter=gguf&sort=%s&limit=28", url.QueryEscape(sortBy))
	if sortBy != "trendingScore" {
		u += "&direction=-1"
	}
	if searchTerm != "" {
		u += "&search=" + url.QueryEscape(searchTerm)
	}

	var list []hfModelRaw
	if err := hfGetJSON(u, token, &list); err != nil {
		if len(items) == 0 {
			return SearchResponse{OK: false, Error: "Hugging Face search failed: " + err.Error(), Items: []SearchItem{}}
		}
	} else {
		for _, it := range list {
			if it.ID == "" || seen[it.ID] {
				continue
			}
			seen[it.ID] = true
			items = append(items, toSearchItem(it))
		}
	}
	return SearchResponse{OK: true, Items: items}
}

func toSearchItem(m hfModelRaw) SearchItem {
	parts := strings.SplitN(m.ID, "/", 2)
	author := parts[0]
	name := m.ID
	if len(parts) == 2 {
		name = parts[1]
	}
	return SearchItem{
		ID:           m.ID,
		Author:       author,
		Name:         name,
		Downloads:    m.Downloads,
		Likes:        m.Likes,
		PipelineTag:  m.PipelineTag,
		LastModified: m.LastModified,
		Gated:        isGated(m.Gated),
	}
}

func InspectRepo(repoID, modelDir, token string, specs platform.SystemSpecs) RepoDetail {
	repo := strings.TrimSpace(repoID)
	if !reValidRepo.MatchString(repo) {
		return RepoDetail{OK: false, Error: "Invalid repository format. Expected owner/repo."}
	}

	var meta hfModelRaw
	if err := hfGetJSON("https://huggingface.co/api/models/"+repo, token, &meta); err != nil {
		return RepoDetail{OK: false, Error: fmt.Sprintf("Could not load %s: %v", repo, err)}
	}
	var tree []hfTreeNode
	if err := hfGetJSON("https://huggingface.co/api/models/"+repo+"/tree/main?recursive=true", token, &tree); err != nil {
		return RepoDetail{OK: false, Error: fmt.Sprintf("Could not list files in %s: %v", repo, err)}
	}

	vramGB := float64(specs.VRAMTotalMiB) / 1024.0
	ramGB := specs.RAMTotalGB
	if ramGB <= 0 {
		ramGB = 16
	}
	disk := platform.GetDiskSpace(modelDir)
	parts := strings.Split(repo, "/")
	repoSlug := strings.Trim(reSlug.ReplaceAllString(strings.ToLower(strings.TrimSuffix(parts[len(parts)-1], "-GGUF")), "-"), "-")

	var mmprojs []MmprojItem
	groups := map[string][]RepoFile{}
	var groupKeys []string

	for _, n := range tree {
		if n.Type != "file" {
			continue
		}
		if !strings.HasSuffix(strings.ToLower(n.Path), ".gguf") {
			continue
		}
		fn := filepath.Base(n.Path)
		low := strings.ToLower(fn)
		sz := n.Size
		if n.LFS != nil && n.LFS.Size > 0 {
			sz = n.LFS.Size
		}

		if strings.Contains(low, "mmproj") {
			saveAs, inst := ResolveMmprojSaveName(modelDir, fn, repoSlug, sz)
			mmprojs = append(mmprojs, MmprojItem{
				Path:      n.Path,
				FileName:  fn,
				SaveAs:    saveAs,
				Size:      sz,
				SizeMB:    math.Round((float64(sz)/1048576.0)*10) / 10,
				Installed: inst,
			})
			continue
		}
		if strings.HasPrefix(low, "mtp-") || strings.HasPrefix(strings.ToLower(n.Path), "mtp/") {
			continue
		}

		key := strings.TrimSuffix(fn, filepath.Ext(fn))
		if m := reShard.FindStringSubmatch(fn); len(m) == 4 {
			key = m[1]
		}
		if _, ok := groups[key]; !ok {
			groupKeys = append(groupKeys, key)
		}
		groups[key] = append(groups[key], RepoFile{Path: n.Path, FileName: fn, Size: sz})
	}

	quants := make([]QuantGroup, 0, len(groupKeys))
	for _, key := range groupKeys {
		files := groups[key]
		sort.Slice(files, func(i, j int) bool { return files[i].FileName < files[j].FileName })
		var totalBytes int64
		allInstalled := true
		for _, f := range files {
			totalBytes += f.Size
			lp := filepath.Join(modelDir, f.FileName)
			info, err := os.Stat(lp)
			if err != nil || info.IsDir() {
				allInstalled = false
			} else if _, pErr := os.Stat(lp + ".part"); pErr == nil {
				allInstalled = false
			} else if f.Size > 0 && abs64(info.Size()-f.Size) > 1048576 {
				allInstalled = false
			}
		}

		sizeGB := math.Round((float64(totalBytes)/1073741824.0)*100) / 100
		quant := models.ExtractQuantBadge(key)
		rec := reRecQuant.MatchString(quant)

		fit := "too_large"
		fitLabel := "Exceeds RAM"
		if specs.HasGPU && vramGB > 0 && (sizeGB+1.1) <= vramGB {
			fit = "gpu"
			if specs.UnifiedMemory {
				switch {
				case specs.GPUBackend == "cuda" || platform.IsNvidiaSparkHardware(specs.CPUName, specs.GPUName, specs.Arch):
					fitLabel = "Spark CUDA"
				case specs.GPUBackend == "opencl" || platform.IsSnapdragonHardware(specs.CPUName, specs.GPUName):
					fitLabel = "Adreno GPU"
				default:
					fitLabel = "Metal GPU"
				}
			} else {
				fitLabel = "Full GPU"
			}
		} else if !specs.UnifiedMemory && (sizeGB+3.5) <= (vramGB+ramGB) {
			fit = "hybrid"
			if specs.HasGPU {
				fitLabel = "GPU + RAM"
			} else {
				fitLabel = "CPU + RAM"
			}
		}
		fitsDisk := disk.DiskFreeGB <= 0 || (sizeGB+1.0) <= disk.DiskFreeGB

		quants = append(quants, QuantGroup{
			ID:          key,
			Quant:       quant,
			DisplayName: key,
			ShardCount:  len(files),
			TotalBytes:  totalBytes,
			SizeGB:      sizeGB,
			Recommended: rec,
			Fit:         fit,
			FitLabel:    fitLabel,
			FitsDisk:    fitsDisk,
			Installed:   allInstalled,
			Files:       files,
		})
	}

	sort.Slice(quants, func(i, j int) bool { return quants[i].TotalBytes < quants[j].TotalBytes })
	sort.Slice(mmprojs, func(i, j int) bool {
		pi, pj := mmPriority(mmprojs[i].FileName), mmPriority(mmprojs[j].FileName)
		if pi != pj {
			return pi < pj
		}
		return mmprojs[i].Size < mmprojs[j].Size
	})

	if mmprojs == nil {
		mmprojs = []MmprojItem{}
	}
	return RepoDetail{
		OK:          true,
		ID:          meta.ID,
		Downloads:   meta.Downloads,
		Likes:       meta.Likes,
		PipelineTag: meta.PipelineTag,
		Gated:       isGated(meta.Gated),
		URL:         "https://huggingface.co/" + meta.ID,
		VRAMTotalGB: math.Round(vramGB*10) / 10,
		RAMTotalGB:  math.Round(ramGB*10) / 10,
		DiskFreeGB:  disk.DiskFreeGB,
		Mmproj:      mmprojs,
		Quants:      quants,
	}
}

func ResolveMmprojSaveName(modelDir, origFileName, repoSlug string, size int64) (string, bool) {
	saveAs := origFileName
	existingPath := filepath.Join(modelDir, origFileName)
	if info, err := os.Stat(existingPath); err == nil {
		if size > 0 && abs64(info.Size()-size) <= 64 {
			return origFileName, true
		}
		stem := strings.TrimSuffix(origFileName, filepath.Ext(origFileName))
		saveAs = fmt.Sprintf("%s-%s.gguf", stem, repoSlug)
		if alt, err := os.Stat(filepath.Join(modelDir, saveAs)); err == nil && size > 0 && abs64(alt.Size()-size) <= 64 {
			return saveAs, true
		}
	}
	return saveAs, false
}

func BuildDownloadURL(repoID, repoPath string) string {
	segs := strings.Split(strings.TrimPrefix(repoPath, "/"), "/")
	for i, s := range segs {
		segs[i] = url.PathEscape(s)
	}
	return fmt.Sprintf("https://huggingface.co/%s/resolve/main/%s?download=true", repoID, strings.Join(segs, "/"))
}

func mmPriority(fn string) int {
	u := strings.ToUpper(fn)
	if strings.Contains(u, "F16") && !strings.Contains(u, "BF16") {
		return 0
	}
	if strings.Contains(u, "BF16") {
		return 1
	}
	return 2
}

func abs64(v int64) int64 {
	if v < 0 {
		return -v
	}
	return v
}

/* ---------- High-Speed Resumable Multi-File Download Manager ---------- */

type DownloadFile struct {
	URL             string
	DestPath        string
	FileName        string
	SizeBytes       int64
	DownloadedBytes int64
	Done            bool
}

type DownloadJob struct {
	ID              string
	RepoID          string
	Title           string
	Quant           string
	Status          string // queued, downloading, paused, completed, cancelled, error
	Error           string
	Files           []*DownloadFile
	TotalBytes      int64
	DownloadedBytes int64
	SpeedMBps       float64
	EtaSec          int
	CurrentIdx      int
	PauseRequested  bool
	CancelRequested bool
	cancelFn        context.CancelFunc
}

type DownloadJobView struct {
	ID              string  `json:"id"`
	RepoID          string  `json:"repoId"`
	Title           string  `json:"title"`
	Quant           string  `json:"quant"`
	Status          string  `json:"status"`
	Error           string  `json:"error,omitempty"`
	TotalBytes      int64   `json:"totalBytes"`
	DownloadedBytes int64   `json:"downloadedBytes"`
	ProgressPct     float64 `json:"progressPct"`
	SpeedMBps       float64 `json:"speedMBps"`
	EtaSec          int     `json:"etaSec"`
	CurrentFile     int     `json:"currentFile"`
	TotalFiles      int     `json:"totalFiles"`
	CurrentFileName string  `json:"currentFileName"`
}

type DownloadsSummary struct {
	ActiveCount int     `json:"activeCount"`
	SpeedMBps   float64 `json:"speedMBps"`
	ProgressPct float64 `json:"progressPct"`
	ActiveTitle string  `json:"activeTitle,omitempty"`
}

type DownloadManager struct {
	mu       sync.Mutex
	jobs     []*DownloadJob
	token    string
	notifyCh chan struct{}
	stopCh   chan struct{}
	stopped  bool
}

func NewDownloadManager(token string) *DownloadManager {
	dm := &DownloadManager{
		token:    token,
		notifyCh: make(chan struct{}, 8),
		stopCh:   make(chan struct{}),
	}
	go dm.workerLoop()
	return dm
}

func (dm *DownloadManager) SetToken(t string) {
	dm.mu.Lock()
	dm.token = strings.TrimSpace(t)
	dm.mu.Unlock()
}

func (dm *DownloadManager) Stop() {
	dm.mu.Lock()
	if dm.stopped {
		dm.mu.Unlock()
		return
	}
	dm.stopped = true
	for _, j := range dm.jobs {
		j.PauseRequested = true
		if j.cancelFn != nil {
			j.cancelFn()
		}
	}
	close(dm.stopCh)
	dm.mu.Unlock()
}

func (dm *DownloadManager) Enqueue(repoID, title, quant string, files []*DownloadFile) string {
	var tot int64
	for _, f := range files {
		if f.SizeBytes > 0 {
			tot += f.SizeBytes
		}
	}
	id := fmt.Sprintf("dl-%x", time.Now().UnixNano()&0xFFFFFFFF)
	job := &DownloadJob{
		ID:         id,
		RepoID:     repoID,
		Title:      title,
		Quant:      quant,
		Status:     "queued",
		Files:      files,
		TotalBytes: tot,
	}
	dm.mu.Lock()
	dm.jobs = append([]*DownloadJob{job}, dm.jobs...)
	if len(dm.jobs) > 24 {
		dm.jobs = dm.jobs[:24]
	}
	dm.mu.Unlock()
	dm.signal()
	return id
}

func (dm *DownloadManager) signal() {
	select {
	case dm.notifyCh <- struct{}{}:
	default:
	}
}

func (dm *DownloadManager) IsPartFileActive(fullPath string) bool {
	dm.mu.Lock()
	defer dm.mu.Unlock()
	for _, j := range dm.jobs {
		if j.Status != "downloading" && j.Status != "queued" && j.Status != "paused" {
			continue
		}
		for _, f := range j.Files {
			if strings.EqualFold(f.DestPath+".part", fullPath) {
				return true
			}
		}
	}
	return false
}

func (dm *DownloadManager) Action(jobID, action string) bool {
	dm.mu.Lock()
	defer dm.mu.Unlock()
	if action == "clear" {
		kept := dm.jobs[:0]
		for _, j := range dm.jobs {
			if j.Status != "completed" && j.Status != "cancelled" && j.Status != "error" {
				kept = append(kept, j)
			}
		}
		dm.jobs = kept
		return true
	}
	var target *DownloadJob
	for _, j := range dm.jobs {
		if j.ID == jobID {
			target = j
			break
		}
	}
	if target == nil {
		return false
	}
	switch action {
	case "pause":
		target.PauseRequested = true
		if target.Status == "queued" {
			target.Status = "paused"
		}
		if target.cancelFn != nil {
			target.cancelFn()
		}
	case "resume":
		if target.Status == "paused" || target.Status == "error" {
			target.PauseRequested = false
			target.CancelRequested = false
			target.Error = ""
			target.Status = "queued"
			dm.signal()
		}
	case "cancel":
		target.CancelRequested = true
		target.PauseRequested = false
		if target.Status != "downloading" {
			target.Status = "cancelled"
			cleanupParts(target)
		}
		if target.cancelFn != nil {
			target.cancelFn()
		}
	}
	return true
}

func (dm *DownloadManager) List() []DownloadJobView {
	dm.mu.Lock()
	defer dm.mu.Unlock()
	out := make([]DownloadJobView, 0, len(dm.jobs))
	for _, j := range dm.jobs {
		pct := 0.0
		if j.TotalBytes > 0 {
			pct = math.Min(100.0, math.Round((100.0*float64(j.DownloadedBytes)/float64(j.TotalBytes))*10)/10)
		}
		curName := ""
		if j.CurrentIdx < len(j.Files) {
			curName = j.Files[j.CurrentIdx].FileName
		}
		curNum := j.CurrentIdx + 1
		if curNum > len(j.Files) {
			curNum = len(j.Files)
		}
		out = append(out, DownloadJobView{
			ID:              j.ID,
			RepoID:          j.RepoID,
			Title:           j.Title,
			Quant:           j.Quant,
			Status:          j.Status,
			Error:           j.Error,
			TotalBytes:      j.TotalBytes,
			DownloadedBytes: j.DownloadedBytes,
			ProgressPct:     pct,
			SpeedMBps:       math.Round(j.SpeedMBps*100) / 100,
			EtaSec:          j.EtaSec,
			CurrentFile:     curNum,
			TotalFiles:      len(j.Files),
			CurrentFileName: curName,
		})
	}
	return out
}

func (dm *DownloadManager) Summary() DownloadsSummary {
	jobs := dm.List()
	var sum DownloadsSummary
	var cur *DownloadJobView
	for i := range jobs {
		j := &jobs[i]
		if j.Status == "downloading" || j.Status == "queued" {
			sum.ActiveCount++
			if cur == nil || (cur.Status != "downloading" && j.Status == "downloading") {
				cur = j
			}
		}
	}
	if cur != nil {
		sum.SpeedMBps = cur.SpeedMBps
		sum.ProgressPct = cur.ProgressPct
		sum.ActiveTitle = cur.Title
	}
	return sum
}

func (dm *DownloadManager) workerLoop() {
	for {
		var next *DownloadJob
		dm.mu.Lock()
		for i := len(dm.jobs) - 1; i >= 0; i-- {
			if dm.jobs[i].Status == "queued" {
				next = dm.jobs[i]
				next.Status = "downloading"
				next.Error = ""
				break
			}
		}
		dm.mu.Unlock()
		if next == nil {
			select {
			case <-dm.stopCh:
				return
			case <-dm.notifyCh:
			case <-time.After(500 * time.Millisecond):
			}
			continue
		}
		dm.runJob(next)
	}
}

func (dm *DownloadManager) runJob(job *DownloadJob) {
	dm.mu.Lock()
	token := dm.token
	dm.mu.Unlock()

	ctx, cancel := context.WithCancel(context.Background())
	dm.mu.Lock()
	job.cancelFn = cancel
	dm.mu.Unlock()
	defer func() {
		cancel()
		dm.mu.Lock()
		job.cancelFn = nil
		dm.mu.Unlock()
	}()

	// Custom HTTP client that strips Authorization on cross-host CDN redirects (XetHub/S3/CloudFront)
	cli := &http.Client{
		CheckRedirect: func(req *http.Request, via []*http.Request) error {
			if len(via) >= 10 {
				return fmt.Errorf("too many redirects")
			}
			if !strings.HasSuffix(strings.ToLower(req.URL.Host), "huggingface.co") {
				req.Header.Del("Authorization")
			}
			return nil
		},
	}

	var runErr error
	for idx, item := range job.Files {
		dm.mu.Lock()
		stopNow := dm.stopped || job.PauseRequested || job.CancelRequested
		job.CurrentIdx = idx
		dm.mu.Unlock()
		if stopNow {
			break
		}

		_ = os.MkdirAll(filepath.Dir(item.DestPath), 0755)
		if info, err := os.Stat(item.DestPath); err == nil && item.SizeBytes > 0 && info.Size() == item.SizeBytes {
			dm.mu.Lock()
			item.DownloadedBytes = item.SizeBytes
			item.Done = true
			recalcJobTotals(job)
			dm.mu.Unlock()
			continue
		}

		partPath := item.DestPath + ".part"
		var resumeFrom int64
		if info, err := os.Stat(partPath); err == nil {
			if item.SizeBytes > 0 && info.Size() >= item.SizeBytes {
				_ = os.Remove(partPath)
			} else {
				resumeFrom = info.Size()
			}
		}

		req, err := http.NewRequestWithContext(ctx, "GET", item.URL, nil)
		if err != nil {
			runErr = err
			break
		}
		req.Header.Set("User-Agent", "ForgeLlamaStudio/1.0")
		if token != "" && strings.Contains(strings.ToLower(item.URL), "huggingface.co") {
			req.Header.Set("Authorization", "Bearer "+token)
		}
		if resumeFrom > 0 {
			req.Header.Set("Range", fmt.Sprintf("bytes=%d-", resumeFrom))
		}

		resp, err := cli.Do(req)
		if err != nil {
			runErr = err
			break
		}
		if resp.StatusCode == 401 || resp.StatusCode == 403 {
			resp.Body.Close()
			runErr = fmt.Errorf("access denied (HTTP %d) — this repo may be gated; add your Hugging Face token", resp.StatusCode)
			break
		}
		if resp.StatusCode != 200 && resp.StatusCode != 206 {
			resp.Body.Close()
			runErr = fmt.Errorf("unexpected HTTP %d from Hugging Face", resp.StatusCode)
			break
		}

		isPartial := resp.StatusCode == 206
		openFlag := os.O_CREATE | os.O_WRONLY | os.O_TRUNC
		if isPartial {
			openFlag = os.O_CREATE | os.O_WRONLY | os.O_APPEND
			if item.SizeBytes <= 0 && resp.ContentLength > 0 {
				item.SizeBytes = resumeFrom + resp.ContentLength
			}
		} else {
			resumeFrom = 0
			if resp.ContentLength > 0 {
				item.SizeBytes = resp.ContentLength
			}
		}

		dm.mu.Lock()
		item.DownloadedBytes = resumeFrom
		recalcJobTotals(job)
		dm.mu.Unlock()

		outFile, err := os.OpenFile(partPath, openFlag, 0644)
		if err != nil {
			resp.Body.Close()
			runErr = err
			break
		}

		buf := make([]byte, 256*1024)
		winBytes := int64(0)
		lastTick := time.Now()
		for {
			n, rerr := resp.Body.Read(buf)
			if n > 0 {
				if _, werr := outFile.Write(buf[:n]); werr != nil {
					runErr = werr
					break
				}
				resumeFrom += int64(n)
				winBytes += int64(n)
				if dt := time.Since(lastTick); dt >= 250*time.Millisecond {
					instMBps := (float64(winBytes) / 1048576.0) / dt.Seconds()
					winBytes = 0
					lastTick = time.Now()
					dm.mu.Lock()
					item.DownloadedBytes = resumeFrom
					recalcJobTotals(job)
					if job.SpeedMBps <= 0 {
						job.SpeedMBps = instMBps
					} else {
						job.SpeedMBps = job.SpeedMBps*0.65 + instMBps*0.35
					}
					rem := job.TotalBytes - job.DownloadedBytes
					if job.SpeedMBps > 0.05 && rem > 0 {
						job.EtaSec = int(float64(rem) / (job.SpeedMBps * 1048576.0))
					} else {
						job.EtaSec = 0
					}
					dm.mu.Unlock()
				}
			}
			if rerr == io.EOF {
				break
			}
			if rerr != nil {
				runErr = rerr
				break
			}
		}
		_ = outFile.Sync()
		_ = outFile.Close()
		_ = resp.Body.Close()

		dm.mu.Lock()
		item.DownloadedBytes = resumeFrom
		recalcJobTotals(job)
		interrupted := dm.stopped || job.PauseRequested || job.CancelRequested
		dm.mu.Unlock()

		if interrupted || runErr != nil {
			break
		}

		if !verifyGGUFMagic(partPath) {
			_ = os.Remove(partPath)
			runErr = fmt.Errorf("downloaded file is not a valid GGUF binary (check repo permissions or HF token)")
			break
		}
		_ = os.Remove(item.DestPath)
		if err := os.Rename(partPath, item.DestPath); err != nil {
			runErr = err
			break
		}
		dm.mu.Lock()
		item.Done = true
		if item.SizeBytes > 0 {
			item.DownloadedBytes = item.SizeBytes
		}
		recalcJobTotals(job)
		dm.mu.Unlock()
	}

	dm.mu.Lock()
	job.SpeedMBps = 0
	job.EtaSec = 0
	switch {
	case job.CancelRequested:
		job.Status = "cancelled"
		cleanupParts(job)
	case job.PauseRequested || dm.stopped:
		job.Status = "paused"
	case runErr != nil:
		job.Status = "error"
		job.Error = runErr.Error()
	default:
		job.Status = "completed"
	}
	dm.mu.Unlock()
}

func recalcJobTotals(job *DownloadJob) {
	var tot, dl int64
	for _, f := range job.Files {
		if f.SizeBytes > 0 {
			tot += f.SizeBytes
		}
		dl += f.DownloadedBytes
	}
	if tot > 0 {
		job.TotalBytes = tot
	}
	job.DownloadedBytes = dl
}

func cleanupParts(job *DownloadJob) {
	for _, f := range job.Files {
		_ = os.Remove(f.DestPath + ".part")
	}
}

func verifyGGUFMagic(path string) bool {
	f, err := os.Open(path)
	if err != nil {
		return false
	}
	defer f.Close()
	var magic [4]byte
	n, err := io.ReadFull(f, magic[:])
	return err == nil && n == 4 && magic[0] == 'G' && magic[1] == 'G' && magic[2] == 'U' && magic[3] == 'F'
}
