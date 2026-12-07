package config

import (
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"strconv"
	"strings"
)

const (
	DefaultQwen4_64K = `-m Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf --mmproj mmproj-F16.gguf --port 9931 --host 127.0.0.1 --alias qwen4 --jinja --parallel 1 -ngl 99 -fit off -fa on -c 64000 -ctk q4_0 -ctv q4_0 -ncmoe 40 --moe-cache-mib 2048 --moe-cache-cpu-share 0.95 -b 2048 -ub 2048 --cache-ram 0 --load-mode mmap --lazy-mode on -ot "per_layer_token_embd=CPU,token_embd.weight=CPU" -t 6 -tb 16 --temp 1.0 --top-p 0.95 --top-k 20 --min-p 0.0 --metrics`
	DefaultGemma     = `-m Gemma-4-E4B-Uncensored-HauhauCS-Aggressive-Q6_K_P.gguf --port 9931 --host 127.0.0.1 --alias gemma --jinja --parallel 1 --fit on -c 16384 -fa on --temp 1.0 --metrics`
)

type Config struct {
	LlamaServer     string            `json:"llamaServer"`
	ModelDir        string            `json:"modelDir"`
	Flags           string            `json:"flags"`
	ServerPort      int               `json:"serverPort"`
	UIPort          int               `json:"uiPort"`
	ActivePreset    string            `json:"activePreset"`
	PresetOverrides map[string]string `json:"presetOverrides,omitempty"`
	Host            string            `json:"host"`
	HFToken         string            `json:"hfToken"`
}

type InstallDefaults struct {
	ModelDir          string `json:"modelDir"`
	LlamaServer       string `json:"llamaServer"`
	AutoInstallEngine bool   `json:"autoInstallEngine"`
}

func ShouldAutoInstallEngine(dataDir string) bool {
	var paths []string
	if exe, err := os.Executable(); err == nil {
		paths = append(paths, filepath.Join(filepath.Dir(exe), "install-defaults.json"))
	}
	if dataDir != "" {
		paths = append(paths, filepath.Join(dataDir, "install-defaults.json"))
	}
	for _, p := range paths {
		if raw, err := os.ReadFile(p); err == nil {
			var d InstallDefaults
			if json.Unmarshal(bytesTrimBOM(raw), &d) == nil && d.AutoInstallEngine {
				return true
			}
		}
	}
	return false
}

var (
	rePortFlag = regexp.MustCompile(`(^|\s)(--port|-p)\s+(\d+)`)
	reCtxFlag  = regexp.MustCompile(`(?:^|\s)(?:-c|--ctx-size)\s+(\d+)`)
	reSpaces   = regexp.MustCompile(`\s+`)
	reMetrics  = regexp.MustCompile(`(?:^|\s)--metrics(?:\s|$)`)
)

func ResolveDataDir(override string) string {
	if strings.TrimSpace(override) != "" {
		_ = os.MkdirAll(override, 0755)
		return override
	}

	// Check current working dir (useful during development / portable workspace)
	if cwd, err := os.Getwd(); err == nil {
		if fileExists(filepath.Join(cwd, "config.json")) && isDirWritable(cwd) {
			return cwd
		}
	}

	// Check executable dir (portable mode if config.json or portable.mode exists beside binary)
	if exe, err := os.Executable(); err == nil {
		exeDir := filepath.Dir(exe)
		if (fileExists(filepath.Join(exeDir, "config.json")) || fileExists(filepath.Join(exeDir, "portable.mode"))) && isDirWritable(exeDir) {
			return exeDir
		}
	}

	// Standard per-user OS data directory (works cleanly when installed in Program Files / Applications / /opt)
	var base string
	switch runtime.GOOS {
	case "windows":
		if la := os.Getenv("LOCALAPPDATA"); la != "" {
			base = filepath.Join(la, "ForgeLlamaStudio")
		} else if home, err := os.UserHomeDir(); err == nil {
			base = filepath.Join(home, "AppData", "Local", "ForgeLlamaStudio")
		}
	case "darwin":
		if home, err := os.UserHomeDir(); err == nil {
			base = filepath.Join(home, "Library", "Application Support", "ForgeLlamaStudio")
		}
	default:
		if xdg := os.Getenv("XDG_DATA_HOME"); xdg != "" {
			base = filepath.Join(xdg, "forgellama-studio")
		} else if home, err := os.UserHomeDir(); err == nil {
			base = filepath.Join(home, ".local", "share", "forgellama-studio")
		}
	}
	if base == "" {
		base = "."
	}
	_ = os.MkdirAll(base, 0755)
	return base
}

func EngineBinaryName() string {
	if runtime.GOOS == "windows" {
		return "llama-server.exe"
	}
	return "llama-server"
}

func DetectLlamaServer(dataDir, modelDir string) string {
	bin := EngineBinaryName()
	candidates := []string{
		filepath.Join(dataDir, "engine", bin),
	}
	if modelDir != "" {
		candidates = append(candidates, filepath.Join(modelDir, bin))
	}
	if exe, err := os.Executable(); err == nil {
		exeDir := filepath.Dir(exe)
		candidates = append(candidates,
			filepath.Join(exeDir, "engine", bin),
			filepath.Join(exeDir, bin),
		)
	}
	switch runtime.GOOS {
	case "windows":
		candidates = append(candidates,
			`D:\llama\llama-server.exe`,
			`C:\llama\llama-server.exe`,
		)
	case "darwin":
		candidates = append(candidates,
			"/opt/homebrew/bin/llama-server",
			"/usr/local/bin/llama-server",
		)
	default:
		candidates = append(candidates,
			"/usr/local/bin/llama-server",
			"/usr/bin/llama-server",
		)
	}
	for _, c := range candidates {
		if c != "" && fileExists(c) {
			return c
		}
	}
	if found, err := exec.LookPath(bin); err == nil {
		return found
	}
	return filepath.Join(dataDir, "engine", bin)
}

func DetectDefaultModelDir(dataDir string) string {
	// Check install-defaults.json written by GUI installer beside executable
	if exe, err := os.Executable(); err == nil {
		defPath := filepath.Join(filepath.Dir(exe), "install-defaults.json")
		if raw, err := os.ReadFile(defPath); err == nil {
			var d InstallDefaults
			if json.Unmarshal(raw, &d) == nil && strings.TrimSpace(d.ModelDir) != "" {
				_ = os.MkdirAll(d.ModelDir, 0755)
				return d.ModelDir
			}
		}
	}
	if runtime.GOOS == "windows" && dirExists(`D:\llama`) {
		return `D:\llama`
	}
	if home, err := os.UserHomeDir(); err == nil {
		p := filepath.Join(home, "ForgeLlama", "models")
		_ = os.MkdirAll(p, 0755)
		return p
	}
	p := filepath.Join(dataDir, "models")
	_ = os.MkdirAll(p, 0755)
	return p
}

func Default(dataDir string) Config {
	modelDir := DetectDefaultModelDir(dataDir)
	server := DetectLlamaServer(dataDir, modelDir)
	flags := "--port 9931 --host 127.0.0.1 --jinja --parallel 1 --fit on -fa on -c 16384 --metrics"
	active := ""
	if fileExists(filepath.Join(modelDir, "Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf")) {
		flags = DefaultQwen4_64K
		active = "qwen4-64k"
	} else if fileExists(filepath.Join(modelDir, "Gemma-4-E4B-Uncensored-HauhauCS-Aggressive-Q6_K_P.gguf")) {
		flags = DefaultGemma
		active = "gemma-e4b"
	}
	return Config{
		LlamaServer:  server,
		ModelDir:     modelDir,
		Flags:        flags,
		ServerPort:   9931,
		UIPort:       18765,
		ActivePreset: active,
		Host:         "127.0.0.1",
		HFToken:      os.Getenv("HF_TOKEN"),
	}
}

func Load(dataDir string) Config {
	cfg := Default(dataDir)
	cfgPath := filepath.Join(dataDir, "config.json")
	if raw, err := os.ReadFile(cfgPath); err == nil {
		// Strip UTF-8 BOM if present (PowerShell 5.1 Set-Content -Encoding UTF8 writes BOM)
		raw = bytesTrimBOM(raw)
		var loaded Config
		if json.Unmarshal(raw, &loaded) == nil {
			if loaded.LlamaServer != "" {
				cfg.LlamaServer = loaded.LlamaServer
			}
			if loaded.ModelDir != "" {
				cfg.ModelDir = loaded.ModelDir
			}
			if loaded.Flags != "" {
				cfg.Flags = loaded.Flags
			}
			if loaded.ServerPort > 0 && loaded.ServerPort <= 65535 {
				cfg.ServerPort = loaded.ServerPort
			}
			if loaded.UIPort > 0 && loaded.UIPort <= 65535 {
				cfg.UIPort = loaded.UIPort
			}
			if loaded.ActivePreset != "" {
				cfg.ActivePreset = loaded.ActivePreset
			}
			if len(loaded.PresetOverrides) > 0 {
				cfg.PresetOverrides = make(map[string]string, len(loaded.PresetOverrides))
				for k, v := range loaded.PresetOverrides {
					if strings.TrimSpace(k) != "" && strings.TrimSpace(v) != "" {
						cfg.PresetOverrides[k] = v
					}
				}
			}
			if loaded.Host != "" {
				cfg.Host = loaded.Host
			}
			if loaded.HFToken != "" {
				cfg.HFToken = loaded.HFToken
			}
		}
	}
	cfg.ServerPort = ParsePortFromFlags(cfg.Flags, cfg.ServerPort)
	if !fileExists(cfg.LlamaServer) {
		detected := DetectLlamaServer(dataDir, cfg.ModelDir)
		if fileExists(detected) {
			cfg.LlamaServer = detected
		}
	}
	return cfg
}

func Save(dataDir string, cfg Config) error {
	if err := os.MkdirAll(dataDir, 0755); err != nil {
		return err
	}
	cfg.ServerPort = ParsePortFromFlags(cfg.Flags, cfg.ServerPort)
	if cfg.ServerPort <= 0 || cfg.ServerPort > 65535 {
		cfg.ServerPort = 9931
	}
	if cfg.UIPort <= 0 || cfg.UIPort > 65535 {
		cfg.UIPort = 18765
	}
	if cfg.Host == "" {
		cfg.Host = "127.0.0.1"
	}
	data, err := json.MarshalIndent(cfg, "", "  ")
	if err != nil {
		return err
	}
	return os.WriteFile(filepath.Join(dataDir, "config.json"), data, 0600)
}

func ParsePortFromFlags(flags string, fallback int) int {
	if m := rePortFlag.FindStringSubmatch(flags); len(m) == 4 {
		if p, err := strconv.Atoi(m[3]); err == nil && p > 0 && p <= 65535 {
			return p
		}
	}
	if fallback <= 0 || fallback > 65535 {
		return 9931
	}
	return fallback
}

func SetPortInFlags(flags string, port int) string {
	if rePortFlag.MatchString(flags) {
		return rePortFlag.ReplaceAllString(flags, "${1}${2} "+strconv.Itoa(port))
	}
	return strings.TrimSpace(flags) + " --port " + strconv.Itoa(port)
}

func ParseContextFromFlags(flags string) int {
	if m := reCtxFlag.FindStringSubmatch(flags); len(m) == 2 {
		if c, err := strconv.Atoi(m[1]); err == nil && c > 0 {
			return c
		}
	}
	return 0
}

func NormalizeFlags(s string) string {
	s = reMetrics.ReplaceAllString(" "+s+" ", " ")
	s = reSpaces.ReplaceAllString(strings.TrimSpace(s), " ")
	return s
}

func bytesTrimBOM(b []byte) []byte {
	if len(b) >= 3 && b[0] == 0xEF && b[1] == 0xBB && b[2] == 0xBF {
		return b[3:]
	}
	return b
}

func fileExists(p string) bool {
	if p == "" {
		return false
	}
	info, err := os.Stat(p)
	return err == nil && !info.IsDir()
}

func dirExists(p string) bool {
	if p == "" {
		return false
	}
	info, err := os.Stat(p)
	return err == nil && info.IsDir()
}

func isDirWritable(dir string) bool {
	f, err := os.CreateTemp(dir, ".forgellama-write-check-*")
	if err != nil {
		return false
	}
	name := f.Name()
	_ = f.Close()
	_ = os.Remove(name)
	return true
}
