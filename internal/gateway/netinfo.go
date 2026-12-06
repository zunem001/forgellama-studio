package gateway

import (
	"fmt"
	"net"
	"sort"
	"strings"
)

type detectedAddr struct {
	ip        string
	ifaceName string
	virtual   bool
	tailscale bool
}

// DiscoverNetworkEndpoints inspects active non-loopback IPv4 interfaces in pure
// Go and returns prioritized LAN (Wi-Fi/Ethernet first) and Tailscale mesh VPN
// URLs for the given gateway port.
func DiscoverNetworkEndpoints(port int) (lanURLs []string, tailscaleURLs []string) {
	if port <= 0 {
		port = 9940
	}
	ifaces, err := net.Interfaces()
	if err != nil {
		return nil, nil
	}

	var lanList []detectedAddr
	var tsList []detectedAddr
	seen := map[string]bool{}

	for _, iface := range ifaces {
		if (iface.Flags&net.FlagUp) == 0 || (iface.Flags&net.FlagLoopback) != 0 {
			continue
		}
		addrs, err := iface.Addrs()
		if err != nil {
			continue
		}
		lname := strings.ToLower(iface.Name)
		isVirtual := isVirtualInterfaceName(lname)
		isTsName := strings.Contains(lname, "tailscale") || strings.Contains(lname, "ts0")

		for _, a := range addrs {
			var ip net.IP
			switch v := a.(type) {
			case *net.IPNet:
				ip = v.IP
			case *net.IPAddr:
				ip = v.IP
			}
			if ip == nil {
				continue
			}
			ip4 := ip.To4()
			if ip4 == nil || ip4.IsLoopback() || ip4.IsLinkLocalUnicast() || ip4.IsUnspecified() {
				continue
			}
			ipStr := ip4.String()
			if seen[ipStr] {
				continue
			}
			seen[ipStr] = true

			// Tailscale CGNAT range: 100.64.0.0/10 (100.64.0.0 - 100.127.255.255)
			if ip4[0] == 100 && ip4[1] >= 64 && ip4[1] <= 127 {
				tsList = append(tsList, detectedAddr{ip: ipStr, ifaceName: iface.Name, tailscale: true})
				continue
			}
			if isTsName {
				tsList = append(tsList, detectedAddr{ip: ipStr, ifaceName: iface.Name, tailscale: true})
				continue
			}
			// RFC1918 private LAN IPv4
			if isPrivateIPv4(ip4) {
				lanList = append(lanList, detectedAddr{ip: ipStr, ifaceName: iface.Name, virtual: isVirtual})
			}
		}
	}

	// Sort real physical Wi-Fi / Ethernet adapters before WSL/Docker/Hyper-V virtual bridges
	sort.SliceStable(lanList, func(i, j int) bool {
		if lanList[i].virtual != lanList[j].virtual {
			return !lanList[i].virtual
		}
		// Prefer 192.168.x.x (typical home/office Wi-Fi) over 172.x.x.x virtual subnets
		i192 := strings.HasPrefix(lanList[i].ip, "192.168.")
		j192 := strings.HasPrefix(lanList[j].ip, "192.168.")
		if i192 != j192 {
			return i192
		}
		return lanList[i].ip < lanList[j].ip
	})

	for _, d := range lanList {
		// Include physical adapters, plus at most 1 virtual adapter if no physical adapter exists
		if d.virtual && len(lanURLs) > 0 {
			continue
		}
		lanURLs = append(lanURLs, fmt.Sprintf("http://%s:%d", d.ip, port))
	}
	for _, d := range tsList {
		tailscaleURLs = append(tailscaleURLs, fmt.Sprintf("http://%s:%d", d.ip, port))
	}
	return lanURLs, tailscaleURLs
}

func isPrivateIPv4(ip4 net.IP) bool {
	if ip4[0] == 10 {
		return true
	}
	if ip4[0] == 172 && ip4[1] >= 16 && ip4[1] <= 31 {
		return true
	}
	if ip4[0] == 192 && ip4[1] == 168 {
		return true
	}
	return false
}

func isVirtualInterfaceName(lname string) bool {
	for _, tok := range []string{"vethernet", "wsl", "docker", "br-", "virbr", "vmware", "virtualbox", "vbox", "hyper-v", "loopback", "zerotier"} {
		if strings.Contains(lname, tok) {
			return true
		}
	}
	return false
}
