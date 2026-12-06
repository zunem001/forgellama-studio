package main

import (
	"testing"

	"github.com/zunem001/forgellama-studio/internal/platform"
)

func TestShouldReplaceExistingInstance(t *testing.T) {
	cases := []struct {
		name        string
		inst        existingInstance
		curVersion  string
		curDesktop  string
		interactive bool
		want        bool
	}{
		{
			name:        "no existing instance",
			inst:        existingInstance{},
			curVersion:  "1.2.1",
			curDesktop:  "Default",
			interactive: true,
			want:        false,
		},
		{
			name:        "hidden exebox desktop replaced by interactive Default",
			inst:        existingInstance{Port: 18765, PID: 100, Version: "1.2.1", Desktop: "exebox-ABC123"},
			curVersion:  "1.2.1",
			curDesktop:  "Default",
			interactive: true,
			want:        true,
		},
		{
			name:        "legacy instance missing desktop replaced by interactive Default",
			inst:        existingInstance{Port: 18765, PID: 100, Version: "1.2.1", Desktop: ""},
			curVersion:  "1.2.1",
			curDesktop:  "Default",
			interactive: true,
			want:        true,
		},
		{
			name:        "older version replaced",
			inst:        existingInstance{Port: 18765, PID: 100, Version: "1.2.0", Desktop: "Default"},
			curVersion:  "1.2.1",
			curDesktop:  "Default",
			interactive: true,
			want:        true,
		},
		{
			name:        "same version and same Default desktop does not replace",
			inst:        existingInstance{Port: 18765, PID: 100, Version: "1.2.1", Desktop: "Default"},
			curVersion:  "1.2.1",
			curDesktop:  "Default",
			interactive: true,
			want:        false,
		},
		{
			name:        "background no-browser wake with same version does not replace",
			inst:        existingInstance{Port: 18765, PID: 100, Version: "1.2.1", Desktop: "Default"},
			curVersion:  "1.2.1",
			curDesktop:  "exebox-ABC123",
			interactive: false,
			want:        false,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got := shouldReplaceExistingInstance(tc.inst, tc.curVersion, tc.curDesktop, tc.interactive)
			if got != tc.want {
				t.Fatalf("shouldReplaceExistingInstance(%+v, %q, %q, %v) = %v, want %v",
					tc.inst, tc.curVersion, tc.curDesktop, tc.interactive, got, tc.want)
			}
		})
	}
}

func TestCurrentDesktopNameDoesNotPanic(t *testing.T) {
	_ = platform.CurrentDesktopName()
}
