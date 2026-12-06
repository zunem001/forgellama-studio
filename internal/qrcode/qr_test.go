package qrcode

import (
	"strings"
	"testing"
)

func TestQRFormatAndVersionBCHConstants(t *testing.T) {
	// ISO/IEC 18004 Annex C: EC Level L (01), Mask 0 -> 111011111000100 (0x77C4)
	if got := formatBitsL(0); got != 0x77C4 {
		t.Fatalf("formatBitsL(0) = 0x%X, want 0x77C4", got)
	}
	// ISO/IEC 18004 Annex C: EC Level L (01), Mask 1 -> 111001011110011 (0x72F3)
	if got := formatBitsL(1); got != 0x72F3 {
		t.Fatalf("formatBitsL(1) = 0x%X, want 0x72F3", got)
	}
	// ISO/IEC 18004 Annex D: Version 7 -> 000111110010010100 (0x07C94)
	if got := versionBits(7); got != 0x07C94 {
		t.Fatalf("versionBits(7) = 0x%X, want 0x07C94", got)
	}
}

func TestQREncodeAndRenderSVGAcrossLengths(t *testing.T) {
	cases := []struct {
		name    string
		payload string
		minVer  int
	}{
		{"short LAN URL", "http://192.168.1.42:9940/", 2},
		{"Cloudflare Quick Tunnel + API key", "https://bright-falcon-delta-studio.trycloudflare.com/#key=sk-forge-a8f3920b1c4d5e6f7a8b9c0d1e2f3a4b", 5},
		{"long custom domain URL (Version 10)", "https://ai.my-personal-workstation.example.com/#key=sk-forge-" + strings.Repeat("a1b2c3d4", 20), 9},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			m, err := Encode(tc.payload)
			if err != nil {
				t.Fatalf("Encode failed: %v", err)
			}
			if m.Version < tc.minVer {
				t.Fatalf("got version %d, want >= %d", m.Version, tc.minVer)
			}
			if m.Size != 17+4*m.Version {
				t.Fatalf("unexpected size %d for version %d", m.Size, m.Version)
			}
			// Verify top-left, top-right, bottom-left 7x7 finder corners and centers are dark
			for _, pt := range [][2]int{{0, 0}, {3, 3}, {0, m.Size - 1}, {3, m.Size - 4}, {m.Size - 1, 0}, {m.Size - 4, 3}} {
				if !m.Modules[pt[0]][pt[1]] {
					t.Fatalf("expected dark finder module at (%d,%d)", pt[0], pt[1])
				}
			}
			// Fixed dark module
			if !m.Modules[m.Size-8][8] {
				t.Fatalf("fixed dark module at (%d,8) must be true", m.Size-8)
			}
			svg, err := RenderSVG(tc.payload, 4)
			if err != nil {
				t.Fatalf("RenderSVG failed: %v", err)
			}
			if !strings.HasPrefix(svg, "<svg ") || !strings.Contains(svg, "<path d=\"M") || !strings.HasSuffix(svg, "</svg>") {
				t.Fatalf("invalid SVG output: %.80s", svg)
			}
		})
	}
}

func TestReedSolomonRemainderVerification(t *testing.T) {
	// Standard ISO/IEC 18004 example: "HELLO WORLD" (Version 1-M uses 10 EC bytes,
	// verify our generator divides concatenated data+ec cleanly with zero syndrome).
	data := []byte{0x40, 0xD4, 0x86, 0x56, 0xC6, 0xC6, 0xF2, 0x05, 0x76, 0xF7, 0x26, 0xC6, 0x40, 0xEC, 0x11, 0xEC, 0x11, 0xEC, 0x11}
	gen := rsGenerator(7)
	ec := rsRemainder(data, gen)
	if len(ec) != 7 {
		t.Fatalf("got %d EC bytes, want 7", len(ec))
	}
	// Concatenating data + ec must yield an all-zero remainder!
	full := append(append([]byte{}, data...), ec...)
	check := rsRemainder(full, gen)
	for i, b := range check {
		if b != 0 {
			t.Fatalf("RS verification failed: non-zero syndrome byte %d = 0x%02X", i, b)
		}
	}
}
