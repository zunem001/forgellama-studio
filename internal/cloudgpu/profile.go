package cloudgpu

import (
	"errors"
	"fmt"
	"math"
	"net/netip"
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"unicode"
)

const (
	DefaultLocalPort  = 9932
	DefaultRemotePort = 18080
)

type Profile struct {
	Name          string  `json:"name"`
	Host          string  `json:"host"`
	SSHPort       int     `json:"sshPort"`
	User          string  `json:"user"`
	KeyPath       string  `json:"keyPath"`
	RemotePort    int     `json:"remotePort"`
	LocalPort     int     `json:"localPort"`
	Alias         string  `json:"alias"`
	HourlyRate    float64 `json:"hourlyRate"`
	ReminderHours float64 `json:"reminderHours"`
}

func DefaultProfile() Profile {
	home, _ := os.UserHomeDir()
	return Profile{
		Name: "Cloud GPU", SSHPort: 22, User: "root",
		KeyPath:    filepath.Join(home, ".ssh", "forgellama_cloud_ed25519"),
		RemotePort: DefaultRemotePort, LocalPort: DefaultLocalPort, ReminderHours: 2,
	}
}

var hostName = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9.-]{0,252}$`)
var userName = regexp.MustCompile(`^[A-Za-z0-9_][A-Za-z0-9_.-]{0,63}$`)

func (p *Profile) validate() error {
	p.Host = strings.Trim(strings.TrimSpace(p.Host), "[]")
	if _, err := netip.ParseAddr(p.Host); err != nil && !hostName.MatchString(p.Host) {
		return errors.New("Enter a valid SSH host or IP address.")
	}
	if !userName.MatchString(p.User) {
		return errors.New("Enter a valid SSH user.")
	}
	for _, port := range []int{p.SSHPort, p.LocalPort, p.RemotePort} {
		if port < 1 || port > 65535 {
			return errors.New("Ports must be between 1 and 65535.")
		}
	}
	if !filepath.IsAbs(p.KeyPath) {
		return errors.New("Enter the full path to your SSH private key.")
	}
	if p.HourlyRate < 0 || p.ReminderHours < 0 || math.IsNaN(p.HourlyRate) || math.IsNaN(p.ReminderHours) ||
		math.IsInf(p.HourlyRate, 0) || math.IsInf(p.ReminderHours, 0) || p.HourlyRate > 1e6 || p.ReminderHours > 1e6 {
		return errors.New("Enter a valid hourly rate and reminder interval.")
	}
	return nil
}

// ParseSSHCommand imports the destination only. Pasted flags and remote commands never run.
func ParseSSHCommand(command string) (Profile, error) {
	p := DefaultProfile()
	if len(command) > 8192 {
		return p, errors.New("SSH command is too long.")
	}
	args, err := sshFields(command)
	if err != nil {
		return p, err
	}
	if len(args) == 0 || (args[0] != "ssh" && args[0] != "ssh.exe") {
		return p, errors.New("Paste a command beginning with ssh.")
	}
	for i := 1; i < len(args); i++ {
		arg := args[i]
		switch {
		case arg == "-p" || strings.HasPrefix(arg, "-p") && len(arg) > 2:
			value := arg[2:]
			if value == "" {
				i++
				if i == len(args) {
					return p, errors.New("Missing SSH port after -p.")
				}
				value = args[i]
			}
			port, err := strconv.Atoi(value)
			if err != nil || port < 1 || port > 65535 {
				return p, errors.New("Invalid SSH port.")
			}
			p.SSHPort = port
		case arg == "-l":
			i++
			if i == len(args) {
				return p, errors.New("Missing SSH user after -l.")
			}
			p.User = args[i]
		case len(arg) == 2 && strings.HasPrefix(arg, "-") && strings.ContainsRune("BbcDEeFIiJLmOopQRSwW", rune(arg[1])):
			i++
			if i == len(args) {
				return p, errors.New("An SSH option is missing its value.")
			}
		case strings.HasPrefix(arg, "-"):
			// Other options are discarded.
		case p.Host == "":
			user, host, found := strings.Cut(arg, "@")
			if found {
				p.User, p.Host = user, host
			} else {
				p.Host = user
			}
		default:
			i = len(args) // Remote command.
		}
	}
	if err := p.validate(); err != nil {
		return p, err
	}
	return p, nil
}

func sshFields(command string) ([]string, error) {
	var args []string
	var field strings.Builder
	var quote rune
	for _, ch := range command {
		switch {
		case quote != 0:
			if ch == quote {
				quote = 0
			} else {
				field.WriteRune(ch)
			}
		case ch == '\'' || ch == '"':
			quote = ch
		case unicode.IsSpace(ch):
			if field.Len() > 0 {
				args = append(args, field.String())
				field.Reset()
			}
		default:
			field.WriteRune(ch)
		}
	}
	if quote != 0 {
		return nil, errors.New("The pasted command has an unclosed quote.")
	}
	if field.Len() > 0 {
		args = append(args, field.String())
	}
	return args, nil
}

func sshError(message string) string {
	message = strings.ToLower(message)
	switch {
	case strings.Contains(message, "permission denied") || strings.Contains(message, "publickey") && strings.Contains(message, "auth"):
		return "SSH denied the key. Add the public key in your GPU provider's SSH keys page."
	case strings.Contains(message, "address already in use") || strings.Contains(message, "cannot listen to port") ||
		strings.Contains(message, "only one usage of each socket address"):
		return "The local port is taken. Choose a different local port."
	case strings.Contains(message, "host identification has changed") || strings.Contains(message, "host key verification failed"):
		return "SSH could not verify the host key. Check the instance's host key with your provider."
	case strings.Contains(message, "timed out") || strings.Contains(message, "connection refused"):
		return "The instance may be stopped or a port may have changed. Check SSH and the remote llama-server port."
	case strings.Contains(message, "could not resolve") || strings.Contains(message, "no such host"):
		return "SSH could not find this host. Check the address in your provider's SSH command."
	case strings.Contains(message, "identity file") || strings.Contains(message, "load key"):
		return "SSH could not read the key. Check the private key path and permissions."
	default:
		return "The SSH tunnel closed. Check the instance and its SSH settings."
	}
}

func sshArgs(p Profile, knownHosts string) []string {
	return []string{
		"-F", "none", "-N", "-T",
		"-i", p.KeyPath, "-p", strconv.Itoa(p.SSHPort),
		"-L", fmt.Sprintf("127.0.0.1:%d:127.0.0.1:%d", p.LocalPort, p.RemotePort),
		"-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes", "-o", "ServerAliveInterval=30",
		"-o", "ConnectTimeout=10", "-o", "ExitOnForwardFailure=yes",
		"-o", "UserKnownHostsFile=\"" + filepath.ToSlash(knownHosts) + "\"",
		"-o", "StrictHostKeyChecking=accept-new", "--", p.User + "@" + p.Host,
	}
}
