package cloudgpu

import (
	"context"
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
)

var keyMu sync.Mutex

func PublicKey(ctx context.Context) (path, public string, err error) {
	keyMu.Lock()
	defer keyMu.Unlock()
	path = DefaultProfile().KeyPath
	if !filepath.IsAbs(path) {
		return "", "", errors.New("Could not locate your home directory.")
	}
	keygen, err := exec.LookPath("ssh-keygen")
	if err != nil {
		return "", "", errors.New("Install the OpenSSH client to create a key.")
	}
	if _, err := os.Stat(path); errors.Is(err, os.ErrNotExist) {
		if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
			return "", "", err
		}
		cmd := exec.CommandContext(ctx, keygen, "-q", "-t", "ed25519", "-N", "", "-C", "ForgeLlama Cloud GPU", "-f", path)
		hideCommand(cmd)
		if err := cmd.Run(); err != nil {
			return "", "", errors.New("Could not create the SSH key. Check permissions on your .ssh folder.")
		}
	} else if err != nil {
		return "", "", err
	}

	// Derive the public key from the private key and verify the empty passphrase in one command.
	cmd := exec.CommandContext(ctx, keygen, "-y", "-P", "", "-f", path)
	hideCommand(cmd)
	raw, err := cmd.Output()
	if err != nil {
		return "", "", errors.New("The ForgeLlama key could not be opened without a passphrase.")
	}
	key := strings.TrimSpace(string(raw))
	if !strings.HasPrefix(key, "ssh-ed25519 ") || strings.ContainsAny(key, "\r\n") {
		return "", "", errors.New("The ForgeLlama key is not an Ed25519 key.")
	}
	return path, key, nil
}
