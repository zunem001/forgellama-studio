package engine

import (
	"archive/tar"
	"archive/zip"
	"compress/gzip"
	"encoding/json"
	"fmt"
	"io"
	"math"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"time"

	"github.com/zunem001/forgellama-studio/internal/config"
	"github.com/zunem001/forgellama-studio/internal/platform"
)

type Status struct {
	Installed   bool    `json:"installed"`
	Path        string  `json:"path"`
	Variant     string  `json:"variant"`
	Installing  bool    `json:"installing"`
	ProgressPct float64 `json:"progressPct"`
	Stage       string  `json:"stage,omitempty"`
	Error       string  `json:"error,omitempty"`
	ReleaseTag  string  `json:"releaseTag,omitempty"`
}

type ghRelease struct {
	TagName string    `json:"tag_name"`
	Assets  []ghAsset `json:"assets"`
}

type ghAsset struct {
	Name               string `json:"name"`
	Size               int64  `json:"size"`
	BrowserDownloadURL string `json:"browser_download_url"`
}

type Installer struct {
	mu          sync.RWMutex
	installing  bool
	progressPct float64
	stage       string
	errMsg      string
	releaseTag  string
}

func NewInstaller() *Installer {
	return &Installer{}
}

func RecommendedVariant(specs platform.SystemSpecs) string {
	osName := specs.OS
	if osName == "" {
		osName = runtime.GOOS
	}
	arch := specs.Arch
	if arch == "" {
		arch = runtime.GOARCH
	}
	switch osName {
	case "windows":
		if arch == "arm64" {
			if specs.HasGPU {
				return "win-vulkan-arm64"
			}
			return "win-cpu-arm64"
		}
		if specs.GPUBackend == "cuda" {
			return "win-cuda-12.4-x64"
		}
		if specs.HasGPU && specs.GPUBackend == "vulkan" {
			return "win-vulkan-x64"
		}
		return "win-cpu-x64"
	case "darwin":
		if arch == "arm64" {
			return "macos-arm64"
		}
		return "macos-x64"
	default:
		if arch == "arm64" {
			if specs.HasGPU {
				return "ubuntu-vulkan-arm64"
			}
			return "ubuntu-arm64"
		}
		if specs.GPUBackend == "cuda" {
			return "ubuntu-vulkan-x64" // lighter default (~35MB) works across NVIDIA+AMD without 560MB cudart download, unless user prefers cuda
		}
		if specs.HasGPU {
			return "ubuntu-vulkan-x64"
		}
		return "ubuntu-x64"
	}
}

func (in *Installer) GetStatus(cfg config.Config, specs platform.SystemSpecs) Status {
	in.mu.RLock()
	defer in.mu.RUnlock()
	installed := false
	if cfg.LlamaServer != "" {
		if st, err := os.Stat(cfg.LlamaServer); err == nil && !st.IsDir() {
			installed = true
		}
	}
	return Status{
		Installed:   installed,
		Path:        cfg.LlamaServer,
		Variant:     RecommendedVariant(specs),
		Installing:  in.installing,
		ProgressPct: in.progressPct,
		Stage:       in.stage,
		Error:       in.errMsg,
		ReleaseTag:  in.releaseTag,
	}
}

func (in *Installer) StartInstall(dataDir string, specs platform.SystemSpecs, onComplete func(binPath string)) error {
	in.mu.Lock()
	if in.installing {
		in.mu.Unlock()
		return fmt.Errorf("engine installation already in progress")
	}
	in.installing = true
	in.progressPct = 2
	in.stage = "Fetching latest official llama.cpp release…"
	in.errMsg = ""
	in.mu.Unlock()

	variant := RecommendedVariant(specs)
	go in.runInstall(dataDir, variant, onComplete)
	return nil
}

func (in *Installer) setProgress(pct float64, stage string) {
	in.mu.Lock()
	in.progressPct = math.Round(pct*10) / 10
	in.stage = stage
	in.mu.Unlock()
}

func (in *Installer) fail(err error) {
	in.mu.Lock()
	in.installing = false
	in.errMsg = err.Error()
	in.stage = "Failed"
	in.mu.Unlock()
}

func (in *Installer) runInstall(dataDir, variant string, onComplete func(binPath string)) {
	rel, assets, err := findLatestReleaseAssets(variant)
	if err != nil {
		in.fail(err)
		return
	}

	in.mu.Lock()
	in.releaseTag = rel.TagName
	in.mu.Unlock()

	engineDir := filepath.Join(dataDir, "engine")
	if err := os.MkdirAll(engineDir, 0755); err != nil {
		in.fail(err)
		return
	}

	var totalSize int64
	for _, a := range assets {
		totalSize += a.Size
	}
	var doneBytes int64

	for idx, a := range assets {
		in.setProgress(5+float64(idx)*5, fmt.Sprintf("Downloading %s (%s)…", a.Name, rel.TagName))
		tmpPath := filepath.Join(engineDir, a.Name+".tmp")
		if err := in.downloadArchive(a.BrowserDownloadURL, tmpPath, doneBytes, totalSize, a.Name); err != nil {
			_ = os.Remove(tmpPath)
			in.fail(err)
			return
		}
		doneBytes += a.Size

		in.setProgress(88+float64(idx)*5, fmt.Sprintf("Extracting %s…", a.Name))
		if strings.HasSuffix(strings.ToLower(a.Name), ".zip") {
			err = extractZipFlat(tmpPath, engineDir)
		} else {
			err = extractTarGzFlat(tmpPath, engineDir)
		}
		_ = os.Remove(tmpPath)
		if err != nil {
			in.fail(err)
			return
		}
	}

	binPath := filepath.Join(engineDir, config.EngineBinaryName())
	if _, err := os.Stat(binPath); err != nil {
		// Search one level deep if archive kept a subfolder
		found := findFileRecursive(engineDir, config.EngineBinaryName())
		if found == "" {
			in.fail(fmt.Errorf("extracted archive did not contain %s", config.EngineBinaryName()))
			return
		}
		binPath = found
	}
	if runtime.GOOS != "windows" {
		_ = os.Chmod(binPath, 0755)
	}

	if onComplete != nil {
		onComplete(binPath)
	}

	in.mu.Lock()
	in.installing = false
	in.progressPct = 100
	in.stage = "Installed " + rel.TagName
	in.errMsg = ""
	in.mu.Unlock()
}

func findLatestReleaseAssets(variant string) (ghRelease, []ghAsset, error) {
	cli := &http.Client{Timeout: 15 * time.Second}
	req, err := http.NewRequest("GET", "https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=8", nil)
	if err != nil {
		return ghRelease{}, nil, err
	}
	req.Header.Set("User-Agent", "ForgeLlamaStudio/1.0")
	req.Header.Set("Accept", "application/vnd.github+json")
	resp, err := cli.Do(req)
	if err != nil {
		return ghRelease{}, nil, err
	}
	defer resp.Body.Close()
	if resp.StatusCode >= 400 {
		return ghRelease{}, nil, fmt.Errorf("GitHub releases API returned HTTP %d", resp.StatusCode)
	}
	var rels []ghRelease
	if err := json.NewDecoder(resp.Body).Decode(&rels); err != nil {
		return ghRelease{}, nil, err
	}

	for _, rel := range rels {
		if len(rel.Assets) < 5 {
			continue
		}
		var matched []ghAsset
		var mainAsset *ghAsset
		var cudartAsset *ghAsset
		for i := range rel.Assets {
			a := &rel.Assets[i]
			low := strings.ToLower(a.Name)
			if strings.HasPrefix(low, "llama-") && strings.Contains(low, "-bin-"+variant+".") {
				mainAsset = a
			}
			if strings.HasPrefix(low, "cudart-llama") && strings.Contains(low, "-bin-"+variant+".") {
				cudartAsset = a
			}
		}
		if mainAsset != nil {
			matched = append(matched, *mainAsset)
			if cudartAsset != nil {
				matched = append(matched, *cudartAsset)
			}
			return rel, matched, nil
		}
	}
	return ghRelease{}, nil, fmt.Errorf("no official llama.cpp binary found for platform variant %q", variant)
}

func (in *Installer) downloadArchive(u, dest string, baseDone, totalSize int64, name string) error {
	req, err := http.NewRequest("GET", u, nil)
	if err != nil {
		return err
	}
	req.Header.Set("User-Agent", "ForgeLlamaStudio/1.0")
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode >= 400 {
		return fmt.Errorf("download failed for %s: HTTP %d", name, resp.StatusCode)
	}
	f, err := os.Create(dest)
	if err != nil {
		return err
	}
	defer f.Close()

	buf := make([]byte, 256*1024)
	var written int64
	last := time.Now()
	for {
		n, rerr := resp.Body.Read(buf)
		if n > 0 {
			if _, werr := f.Write(buf[:n]); werr != nil {
				return werr
			}
			written += int64(n)
			if time.Since(last) >= 250*time.Millisecond {
				last = time.Now()
				pct := 10.0
				if totalSize > 0 {
					pct = 5.0 + (float64(baseDone+written)/float64(totalSize))*80.0
				}
				in.setProgress(pct, fmt.Sprintf("Downloading %s (%.1f MB)…", name, float64(written)/1048576.0))
			}
		}
		if rerr == io.EOF {
			break
		}
		if rerr != nil {
			return rerr
		}
	}
	return nil
}

func extractZipFlat(zipPath, destDir string) error {
	zr, err := zip.OpenReader(zipPath)
	if err != nil {
		return err
	}
	defer zr.Close()
	for _, f := range zr.File {
		if f.FileInfo().IsDir() {
			continue
		}
		base := filepath.Base(f.Name)
		if base == "" || base == "." || base == ".." {
			continue
		}
		target := filepath.Join(destDir, base)
		rc, err := f.Open()
		if err != nil {
			return err
		}
		out, err := os.OpenFile(target, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, f.Mode()|0644)
		if err != nil {
			rc.Close()
			return err
		}
		_, copyErr := io.Copy(out, rc)
		rc.Close()
		out.Close()
		if copyErr != nil {
			return copyErr
		}
	}
	return nil
}

func extractTarGzFlat(tgzPath, destDir string) error {
	f, err := os.Open(tgzPath)
	if err != nil {
		return err
	}
	defer f.Close()
	gz, err := gzip.NewReader(f)
	if err != nil {
		return err
	}
	defer gz.Close()
	tr := tar.NewReader(gz)
	for {
		hdr, err := tr.Next()
		if err == io.EOF {
			break
		}
		if err != nil {
			return err
		}
		if hdr.Typeflag != tar.TypeReg && hdr.Typeflag != tar.TypeSymlink {
			continue
		}
		base := filepath.Base(hdr.Name)
		if base == "" || base == "." || base == ".." {
			continue
		}
		target := filepath.Join(destDir, base)
		if hdr.Typeflag == tar.TypeSymlink {
			_ = os.Remove(target)
			_ = os.Symlink(filepath.Base(hdr.Linkname), target)
			continue
		}
		mode := os.FileMode(hdr.Mode)
		if mode == 0 {
			mode = 0644
		}
		out, err := os.OpenFile(target, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, mode)
		if err != nil {
			return err
		}
		_, copyErr := io.Copy(out, tr)
		out.Close()
		if copyErr != nil {
			return copyErr
		}
	}
	return nil
}

func findFileRecursive(root, name string) string {
	var found string
	_ = filepath.WalkDir(root, func(p string, d os.DirEntry, err error) error {
		if err == nil && !d.IsDir() && strings.EqualFold(d.Name(), name) {
			found = p
			return filepath.SkipAll
		}
		return nil
	})
	return found
}
