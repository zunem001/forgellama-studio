use if_addrs::IfAddr;
use std::collections::HashSet;
use std::net::Ipv4Addr;

#[derive(Clone)]
struct DetectedAddr {
    ip: Ipv4Addr,
    is_virtual: bool,
}

pub fn discover_network_endpoints(mut port: u16) -> (Vec<String>, Vec<String>) {
    if port == 0 {
        port = 9940;
    }
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return (Vec::new(), Vec::new());
    };

    let mut lan_list = Vec::new();
    let mut ts_list = Vec::new();
    let mut seen = HashSet::new();

    for iface in ifaces {
        let IfAddr::V4(v4) = iface.addr else {
            continue;
        };
        let ip = v4.ip;
        if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() {
            continue;
        }
        if !seen.insert(ip) {
            continue;
        }
        let lname = iface.name.to_lowercase();
        let is_virtual = is_virtual_interface_name(&lname);
        let is_ts_name = lname.contains("tailscale") || lname.contains("ts0");
        let oct = ip.octets();

        // Tailscale CGNAT 100.64.0.0/10
        if oct[0] == 100 && (64..=127).contains(&oct[1]) {
            ts_list.push(ip);
            continue;
        }
        if is_ts_name {
            ts_list.push(ip);
            continue;
        }
        if is_private_ipv4(ip) {
            lan_list.push(DetectedAddr { ip, is_virtual });
        }
    }

    lan_list.sort_by(|a, b| {
        a.is_virtual
            .cmp(&b.is_virtual)
            .then_with(|| {
                let a192 = a.ip.octets()[0] == 192 && a.ip.octets()[1] == 168;
                let b192 = b.ip.octets()[0] == 192 && b.ip.octets()[1] == 168;
                b192.cmp(&a192)
            })
            .then_with(|| a.ip.to_string().cmp(&b.ip.to_string()))
    });

    let mut lan_urls = Vec::new();
    for d in lan_list {
        if d.is_virtual && !lan_urls.is_empty() {
            continue;
        }
        lan_urls.push(format!("http://{}:{port}", d.ip));
    }
    let ts_urls = ts_list
        .into_iter()
        .map(|ip| format!("http://{ip}:{port}"))
        .collect();
    (lan_urls, ts_urls)
}

fn is_private_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 10 || (o[0] == 172 && (16..=31).contains(&o[1])) || (o[0] == 192 && o[1] == 168)
}

fn is_virtual_interface_name(lname: &str) -> bool {
    [
        "vethernet",
        "wsl",
        "docker",
        "br-",
        "virbr",
        "vmware",
        "virtualbox",
        "vbox",
        "hyper-v",
        "loopback",
        "zerotier",
    ]
    .iter()
    .any(|tok| lname.contains(tok))
}
