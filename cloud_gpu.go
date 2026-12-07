package main

import (
	"context"
	_ "embed"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"net/http/httputil"
	"net/url"
	"strings"
	"time"

	"github.com/zunem001/forgellama-studio/internal/cloudgpu"
	"github.com/zunem001/forgellama-studio/internal/config"
)

//go:embed scripts/cloud-gpu-setup.sh
var cloudSetupScript []byte

func (a *App) registerCloudGPU(mux *http.ServeMux) {
	mux.HandleFunc("GET /cloud-gpu-setup.sh", func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "text/plain; charset=utf-8")
		w.Header().Set("Content-Disposition", `attachment; filename="cloud-gpu-setup.sh"`)
		_, _ = w.Write(cloudSetupScript)
	})
	transport := &http.Transport{DisableKeepAlives: true}
	proxy := &httputil.ReverseProxy{
		Transport:     transport,
		FlushInterval: -1,
		Rewrite: func(req *httputil.ProxyRequest) {
			port, _ := req.In.Context().Value(cloudPortKey{}).(int)
			req.SetURL(&url.URL{Scheme: "http", Host: fmt.Sprintf("127.0.0.1:%d", port)})
			req.Out.URL.Path = "/v1/chat/completions"
			req.Out.Header = http.Header{"Content-Type": {"application/json"}}
		},
		ModifyResponse: func(r *http.Response) error {
			ct := r.Header.Get("Content-Type")
			if !strings.HasPrefix(ct, "application/json") && !strings.HasPrefix(ct, "text/event-stream") {
				return fmt.Errorf("unexpected Cloud GPU response type")
			}
			r.Header = http.Header{"Content-Type": {ct}, "Cache-Control": {"no-store"}, "X-Content-Type-Options": {"nosniff"}}
			return nil
		},
		ErrorHandler: func(w http.ResponseWriter, _ *http.Request, _ error) {
			writeJSON(w, http.StatusBadGateway, map[string]string{"error": "Cloud GPU did not return a chat response. Check the tunnel status."})
		},
	}
	mux.HandleFunc("/api/cloud-gpu/", func(w http.ResponseWriter, r *http.Request) {
		// Connections and key generation belong to the desktop UI, never the public gateway.
		host, _, err := net.SplitHostPort(r.Host)
		if err != nil || (host != "127.0.0.1" && host != "localhost") {
			http.Error(w, "Loopback host required", http.StatusForbidden)
			return
		}
		if origin := r.Header.Get("Origin"); (origin != "" && origin != "http://"+r.Host) || r.Header.Get("Sec-Fetch-Site") == "cross-site" {
			http.Error(w, "Origin not allowed", http.StatusForbidden)
			return
		}
		path := strings.TrimPrefix(r.URL.Path, "/api/cloud-gpu/")
		if r.Method == http.MethodGet && path == "status" {
			writeJSON(w, http.StatusOK, a.cloud.Status())
			return
		}
		if r.Method != http.MethodPost {
			http.Error(w, "method not allowed", http.StatusMethodNotAllowed)
			return
		}
		r.Body = http.MaxBytesReader(w, r.Body, 4<<20)
		bad := func(err error) {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": err.Error()})
		}
		switch path {
		case "parse":
			var body struct {
				Command string `json:"command"`
			}
			if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
				bad(err)
				return
			}
			profile, err := cloudgpu.ParseSSHCommand(body.Command)
			if err != nil {
				bad(err)
				return
			}
			writeJSON(w, http.StatusOK, profile)
			return
		case "key":
			ctx, cancel := context.WithTimeout(r.Context(), 15*time.Second)
			defer cancel()
			path, pub, err := cloudgpu.PublicKey(ctx)
			if err != nil {
				bad(err)
				return
			}
			writeJSON(w, http.StatusOK, map[string]string{"path": path, "publicKey": pub})
			return
		case "connect":
			var profile cloudgpu.Profile
			if err := json.NewDecoder(r.Body).Decode(&profile); err != nil {
				bad(err)
				return
			}
			cfg := config.Load(a.dataDir)
			if err := a.cloud.Connect(profile, a.uiPort, cfg.UIPort, cfg.ServerPort, a.gateway.ActivePort(), a.gateway.Summary().Port); err != nil {
				bad(err)
				return
			}
		case "disconnect":
			a.cloud.Disconnect()
		case "select":
			var body struct {
				Cloud bool `json:"cloud"`
			}
			if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
				bad(err)
				return
			}
			a.cloud.Select(body.Cloud)
		case "chat":
			port, session := a.cloud.ChatTarget(r.Header.Get("X-Forge-Cloud-Session"))
			if session == nil {
				writeJSON(w, http.StatusConflict, map[string]string{"error": "The Cloud GPU connection changed. Check its status and retry."})
				return
			}
			ctx, cancel := context.WithCancel(r.Context())
			stop := context.AfterFunc(session, cancel)
			defer cancel()
			defer stop()
			if session.Err() != nil {
				cancel()
			}
			proxy.ServeHTTP(w, r.WithContext(context.WithValue(ctx, cloudPortKey{}, port)))
			return
		default:
			http.NotFound(w, r)
			return
		}
		writeJSON(w, http.StatusOK, a.cloud.Status())
	})
}

type cloudPortKey struct{}
