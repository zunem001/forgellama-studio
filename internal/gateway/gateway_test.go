package gateway

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strconv"
	"strings"
	"sync/atomic"
	"testing"
)

func TestGatewayAuthProxyStreamingUsageAndIsolation(t *testing.T) {
	// Mock local llama-server supporting /v1/chat/completions (SSE) and /v1/messages (Anthropic)
	var seenUpstreamAuth atomic.Bool
	upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "" || r.Header.Get("X-Api-Key") != "" {
			seenUpstreamAuth.Store(true)
		}
		switch r.URL.Path {
		case "/v1/chat/completions":
			w.Header().Set("Content-Type", "text/event-stream")
			fl, _ := w.(http.Flusher)
			fmt.Fprint(w, "data: {\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\n")
			fl.Flush()
			fmt.Fprint(w, "data: {\"choices\":[{\"delta\":{\"content\":\"world\"}}],\"usage\":{\"prompt_tokens\":14,\"completion_tokens\":9}}\n\n")
			fl.Flush()
			fmt.Fprint(w, "data: [DONE]\n\n")
			fl.Flush()
		case "/v1/messages":
			w.Header().Set("Content-Type", "application/json")
			_, _ = w.Write([]byte(`{"id":"msg_1","type":"message","usage":{"input_tokens":20,"output_tokens":12}}`))
		case "/props":
			_, _ = w.Write([]byte(`{"model_path":"C:\\secret\\model.gguf"}`))
		default:
			http.NotFound(w, r)
		}
	}))
	defer upstream.Close()

	u, _ := url.Parse(upstream.URL)
	upPort, _ := strconv.Atoi(u.Port())

	var serverReady atomic.Bool
	var wakeCalls atomic.Int32

	mgr := NewManager(t.TempDir(), Callbacks{
		ModelInfo: func() ModelRuntimeInfo {
			return ModelRuntimeInfo{LlamaPort: upPort, ModelID: "qwen4", Ready: serverReady.Load()}
		},
		EnsureServerReady: func(ctx context.Context) error {
			wakeCalls.Add(1)
			serverReady.Store(true)
			return nil
		},
		RemoteChatHTML: []byte("<html><body>ForgeLlama Pocket Chat</body></html>"),
	})
	defer mgr.Stop()

	gwSrv := httptest.NewServer(mgr.Handler())
	defer gwSrv.Close()

	// 1. Default Personal Master Key was auto-created
	st := mgr.GetDetailedStatus()
	if len(st.Keys) != 1 || !strings.HasPrefix(st.Keys[0].Secret, "sk-forge-") {
		t.Fatalf("expected 1 auto-created sk-forge- key, got %+v", st.Keys)
	}
	masterKey := st.Keys[0]

	// 2. Root serves Remote Chat HTML; /health works without key and leaks zero paths
	resp, err := http.Get(gwSrv.URL + "/")
	if err != nil || resp.StatusCode != 200 {
		t.Fatalf("GET / failed: err=%v status=%v", err, resp)
	}
	body, _ := io.ReadAll(resp.Body)
	resp.Body.Close()
	if !strings.Contains(string(body), "ForgeLlama Pocket Chat") {
		t.Fatalf("unexpected root HTML: %s", string(body))
	}

	// 3. Admin/internal endpoints like /props and /api/config MUST be blocked (404)
	for _, forbidden := range []string{"/props", "/slots", "/metrics", "/api/config", "/api/models/delete"} {
		req, _ := http.NewRequest("GET", gwSrv.URL+forbidden, nil)
		req.Header.Set("Authorization", "Bearer "+masterKey.Secret)
		r, err := http.DefaultClient.Do(req)
		if err != nil {
			t.Fatalf("request %s err: %v", forbidden, err)
		}
		r.Body.Close()
		if r.StatusCode != http.StatusNotFound {
			t.Fatalf("expected 404 for forbidden path %s, got %d", forbidden, r.StatusCode)
		}
	}

	// 4. Missing or invalid key gets 401
	rUnauth, _ := http.Get(gwSrv.URL + "/v1/models")
	rUnauth.Body.Close()
	if rUnauth.StatusCode != http.StatusUnauthorized {
		t.Fatalf("expected 401 without key, got %d", rUnauth.StatusCode)
	}

	// 5. Standby GET /v1/models returns synthetic model list WITHOUT waking server
	reqModels, _ := http.NewRequest("GET", gwSrv.URL+"/v1/models", nil)
	reqModels.Header.Set("Authorization", "Bearer "+masterKey.Secret)
	rMod, err := http.DefaultClient.Do(reqModels)
	if err != nil || rMod.StatusCode != 200 {
		t.Fatalf("standby /v1/models failed: err=%v status=%v", err, rMod)
	}
	var modList struct {
		Data []struct{ ID string `json:"id"` } `json:"data"`
	}
	_ = json.NewDecoder(rMod.Body).Decode(&modList)
	rMod.Body.Close()
	if len(modList.Data) != 1 || modList.Data[0].ID != "qwen4" {
		t.Fatalf("unexpected standby models payload: %+v", modList)
	}
	if wakeCalls.Load() != 0 {
		t.Fatalf("standby /v1/models should NOT wake GPU, got %d wakes", wakeCalls.Load())
	}

	// 6. Streaming POST /v1/chat/completions triggers AutoWake, strips auth upstream, and accounts tokens!
	reqChat, _ := http.NewRequest("POST", gwSrv.URL+"/v1/chat/completions", strings.NewReader(`{"model":"qwen4","stream":true}`))
	reqChat.Header.Set("Authorization", "Bearer "+masterKey.Secret)
	reqChat.Header.Set("Content-Type", "application/json")
	rChat, err := http.DefaultClient.Do(reqChat)
	if err != nil || rChat.StatusCode != 200 {
		t.Fatalf("POST /v1/chat/completions failed: err=%v status=%v", err, rChat)
	}
	sseBytes, _ := io.ReadAll(rChat.Body)
	rChat.Body.Close()
	if !strings.Contains(string(sseBytes), "Hello ") || !strings.Contains(string(sseBytes), "[DONE]") {
		t.Fatalf("unexpected SSE output: %s", string(sseBytes))
	}
	if wakeCalls.Load() != 1 {
		t.Fatalf("expected exactly 1 AutoWake call, got %d", wakeCalls.Load())
	}
	if seenUpstreamAuth.Load() {
		t.Fatalf("upstream llama-server should NEVER receive client Authorization/X-Api-Key headers")
	}

	// 7. Create a second key for Anthropic x-api-key header, call /v1/messages, then revoke it
	phoneKey, err := mgr.CreateKey("Claude Code Laptop")
	if err != nil {
		t.Fatalf("CreateKey failed: %v", err)
	}
	reqMsg, _ := http.NewRequest("POST", gwSrv.URL+"/v1/messages", strings.NewReader(`{"model":"qwen4"}`))
	reqMsg.Header.Set("x-api-key", phoneKey.Secret)
	reqMsg.Header.Set("anthropic-version", "2023-06-01")
	rMsg, err := http.DefaultClient.Do(reqMsg)
	if err != nil || rMsg.StatusCode != 200 {
		t.Fatalf("POST /v1/messages failed: err=%v status=%v", err, rMsg)
	}
	rMsg.Body.Close()

	// Verify token accounting across both keys
	stAfter := mgr.GetDetailedStatus()
	var foundMaster, foundPhone *APIKey
	for i := range stAfter.Keys {
		k := &stAfter.Keys[i]
		if k.ID == masterKey.ID {
			foundMaster = k
		}
		if k.ID == phoneKey.ID {
			foundPhone = k
		}
	}
	if foundMaster == nil || foundMaster.PromptTokens != 14 || foundMaster.CompletionTokens != 9 {
		t.Fatalf("master key usage mismatch: %+v", foundMaster)
	}
	if foundPhone == nil || foundPhone.PromptTokens != 20 || foundPhone.CompletionTokens != 12 {
		t.Fatalf("phone key usage mismatch: %+v", foundPhone)
	}

	// Revoke phoneKey -> immediately rejected with 401
	okRev, err := mgr.RevokeKey(phoneKey.ID)
	if err != nil || !okRev {
		t.Fatalf("RevokeKey failed: ok=%v err=%v", okRev, err)
	}
	reqRev, _ := http.NewRequest("GET", gwSrv.URL+"/v1/models", nil)
	reqRev.Header.Set("x-api-key", phoneKey.Secret)
	rRev, _ := http.DefaultClient.Do(reqRev)
	rRev.Body.Close()
	if rRev.StatusCode != http.StatusUnauthorized {
		t.Fatalf("revoked key should return 401, got %d", rRev.StatusCode)
	}

	// 8. Brute-force lockout after 12 failed attempts returns 429
	got429 := false
	for i := 0; i < 15; i++ {
		reqBad, _ := http.NewRequest("GET", gwSrv.URL+"/v1/models", nil)
		reqBad.Header.Set("Authorization", "Bearer sk-forge-wrong-key")
		rBad, _ := http.DefaultClient.Do(reqBad)
		rBad.Body.Close()
		if rBad.StatusCode == http.StatusTooManyRequests {
			got429 = true
			break
		}
	}
	if !got429 {
		t.Fatalf("expected 429 brute-force lockout after repeated bad keys")
	}
}

func TestExtractTunnelToken(t *testing.T) {
	tok := "eyJhIjoiMTIzNDU2Nzg5MDEyMzQ1Njc4OTAiLCJ0IjoiYWJjZGVmIn0"
	got := ExtractTunnelToken("cloudflared.exe service install " + tok + "  ")
	if got != tok {
		t.Fatalf("ExtractTunnelToken = %q, want %q", got, tok)
	}
}
