//! Choose initial hints only. iroh still manages discovery and path upgrades.
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use netdev::Interface;

use crate::RelaySelection;

pub(super) fn relays(
    mode: &RelaySelection,
    configured: &[String],
    home: impl Iterator<Item = String>,
) -> Vec<String> {
    if matches!(mode, RelaySelection::Disabled) {
        return Vec::new();
    }
    let mut configured = configured.to_vec();
    configured.sort();
    configured.dedup();
    let Some(first) = configured.first() else {
        return home.min().into_iter().collect();
    };
    // Two configured hints fit the existing budget. Their readiness is
    // reported separately, so racing handshakes cannot reorder the ticket.
    if configured.len() <= 2 {
        return configured;
    }
    let mut urls = vec![first.clone()];
    if let Some(active) = home.filter(|u| u != first && configured.contains(u)).min() {
        urls.push(active);
    }
    urls
}

fn virtual_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        "awdl",
        "llw",
        "anpi",
        "docker",
        "br-",
        "bridge",
        "veth",
        "virbr",
        "cni",
        "flannel",
        "podman",
        "kube",
        "lxc",
        "lxd",
        "meta",
        "mihomo",
        "clash",
        "tun",
        "utun",
        "tap",
        "wg",
        "tailscale",
        "vmnet",
        "vbox",
        "vethernet",
        "wintun",
        "wireguard",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Local {
    Excluded,
    Default,
    Other,
}

fn local_ips(interfaces: &[Interface]) -> BTreeMap<IpAddr, Local> {
    let mut ips = BTreeMap::new();
    for iface in interfaces {
        let kind = if iface.is_loopback()
            || iface.is_tun()
            || virtual_name(&iface.name)
            || iface.friendly_name.as_deref().is_some_and(virtual_name)
            || iface.description.as_deref().is_some_and(virtual_name)
        {
            Local::Excluded
        } else if iface.default {
            Local::Default
        } else {
            Local::Other
        };
        for ip in iface.ip_addrs() {
            // Exact matches only. A virtual address can look globally routable.
            ips.entry(ip)
                .and_modify(|old: &mut Local| *old = (*old).min(kind))
                .or_insert(kind);
        }
    }
    ips
}

fn loopback(bound: &[SocketAddr]) -> Option<SocketAddr> {
    bound
        .iter()
        .filter(|a| a.port() != 0 && (a.ip().is_unspecified() || a.ip().is_loopback()))
        .map(|a| match a {
            _ if a.ip().is_loopback() => *a,
            SocketAddr::V4(_) => SocketAddr::from((Ipv4Addr::LOCALHOST, a.port())),
            SocketAddr::V6(_) => SocketAddr::from((Ipv6Addr::LOCALHOST, a.port())),
        })
        .min()
}

pub(super) fn direct(
    mode: &RelaySelection,
    discovered: impl Iterator<Item = SocketAddr>,
    bound: &[SocketAddr],
    interfaces: impl FnOnce() -> Vec<Interface>,
) -> Vec<SocketAddr> {
    if matches!(mode, RelaySelection::RelayOnly(_)) {
        return Vec::new();
    }
    let interfaces = interfaces();
    let local = local_ips(&interfaces);
    // netdev reads SIOCGIFAFLAG_IN6 on macOS. Only consider addresses
    // that iroh still advertises, even if the interface list lags behind.
    let flags: BTreeMap<_, _> = interfaces
        .iter()
        .flat_map(|iface| {
            iface
                .ipv6
                .iter()
                .zip(&iface.ipv6_addr_flags)
                .map(|(net, f)| (net.addr(), *f))
        })
        .collect();
    let has_interfaces = local.keys().any(|ip| !ip.is_loopback());
    let mut reflected = Vec::new();
    let mut lan = Vec::new();
    let mut global_v6 = Vec::new();
    for addr in discovered.chain(bound.iter().copied()) {
        let ip = addr.ip();
        let kind = local.get(&ip).copied();
        if addr.port() == 0 || ip.is_loopback() || kind == Some(Local::Excluded) {
            continue;
        }
        match ip {
            IpAddr::V4(v4) if (1..224).contains(&v4.octets()[0]) && !v4.is_link_local() => {
                if let Some(rank) = kind {
                    lan.push((rank, addr));
                } else if has_interfaces
                    && !v4.is_private()
                    && !matches!(v4.octets(), [100, 64..=127, _, _] | [198, 18..=19, _, _])
                {
                    reflected.push(addr);
                }
            }
            // Global unicast only. In particular exclude ULA, link-local and mapped IPv4.
            IpAddr::V6(v6) if v6.segments()[0] >> 13 == 1 && has_interfaces => {
                // Global addresses need neither a Darwin interface index nor flow label.
                let normalized = SocketAddr::new(ip, addr.port());
                let same_port = bound.iter().any(|b| b.is_ipv6() && b.port() == addr.port());
                let f = flags.get(&v6).copied().unwrap_or_default();
                if f.tentative || f.duplicated || f.deprecated {
                    continue;
                }
                global_v6.push((
                    kind != Some(Local::Default),
                    f.temporary,
                    !same_port,
                    normalized,
                ));
            }
            _ => {}
        }
    }
    lan.sort_unstable();
    lan.dedup();
    let disabled = matches!(mode, RelaySelection::Disabled);
    let mut selected: Vec<_> = reflected
        .into_iter()
        .min()
        .into_iter()
        .chain(lan.into_iter().take(2).map(|(_, addr)| addr))
        .chain(global_v6.into_iter().min().map(|(_, _, _, addr)| addr))
        .take(if disabled { 4 } else { 3 })
        .collect();
    if disabled && selected.is_empty() {
        selected.extend(loopback(bound));
    }
    selected
}

#[cfg(test)]
mod tests {
    use super::*;
    use RelaySelection::*;
    use neardesk_protocol::ConnectionTicket;

    fn socket(ip: &str) -> SocketAddr {
        SocketAddr::new(ip.parse().unwrap(), 45000)
    }

    fn interface(name: &str, ip: &str, default: bool) -> Interface {
        let mut iface = Interface::dummy();
        iface.name = name.into();
        iface.default = default;
        iface.ipv4.push(format!("{ip}/24").parse().unwrap());
        iface
    }

    #[test]
    fn mixed_candidates_are_ranked_bounded_and_order_independent() {
        let mut ifaces = vec![
            interface("en0", "10.0.0.2", false),
            interface("wlp1s0", "192.168.1.2", true),
            interface("eth1", "172.16.0.3", false),
            interface("Meta", "28.0.0.1", true),
        ];
        let mut candidates = [
            "0.0.0.0",
            "127.0.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "169.254.1.1",
            "::",
            "::1",
            "ff02::1",
            "fe80::1",
            "febf::1",
            "fd01::1",
            "fc00::1",
            "28.0.0.1",
            "198.18.1.1",
            "192.168.1.2",
            "172.16.0.3",
            "203.0.113.1",
            "2001:db8::2",
            "2001:db8::1",
            "203.0.113.1",
        ]
        .map(socket)
        .to_vec();
        for (i, name) in [
            "docker0",
            "br-a",
            "veth1",
            "virbr0",
            "cni0",
            "flannel.1",
            "podman1",
            "kube0",
            "lxc0",
            "lxdbr0",
            "mihomo",
            "Clash",
            "tun0",
            "tap1",
            "utun1",
        ]
        .iter()
        .enumerate()
        {
            let ip = format!("10.0.0.{}", i + 10);
            ifaces.push(interface(name, &ip, true));
            candidates.push(socket(&ip));
        }
        let bound = [
            socket("192.168.1.2"),
            socket("10.0.0.2"),
            socket("28.0.0.1"),
        ];
        let expected = ["203.0.113.1", "192.168.1.2", "10.0.0.2", "2001:db8::1"].map(socket);
        for mode in [DefaultPublic, Custom(vec![]), Disabled] {
            let limit = if mode == Disabled { 4 } else { 3 };
            for _ in 0..2 {
                assert_eq!(
                    direct(&mode, candidates.iter().copied(), &bound, || ifaces.clone()),
                    &expected[..limit]
                );
                candidates.reverse();
                ifaces.reverse();
            }
        }
        let old = ConnectionTicket::new(
            [1; 32],
            vec!["https://a.example/".into(), "https://b.example/".into()],
            candidates,
            [2; 16],
        );
        let old_code = old.encode_string().unwrap();
        assert_eq!(ConnectionTicket::decode_string(&old_code).unwrap(), old);
        let slim = ConnectionTicket::new(
            old.endpoint_id,
            relays(&DefaultPublic, &[], old.relay_urls.into_iter()),
            direct(&DefaultPublic, old.direct_addrs.into_iter(), &bound, || {
                ifaces
            }),
            old.session_token,
        );
        let code = slim.encode_string().unwrap();
        assert!(code.starts_with("ra3:"));
        assert!((120..=160).contains(&code.len()));
        assert!(code.len() < old_code.len());
        assert_eq!(ConnectionTicket::decode_string(&code).unwrap(), slim);
    }

    #[test]
    fn virtual_alias_does_not_hide_physical_neighbor_or_reflected_address() {
        let mut tunnel = interface("adapter-id", "28.0.0.1", true);
        tunnel.friendly_name = Some("Meta".into());
        tunnel.ipv6.push("2001:db8::1/64".parse().unwrap());
        let ethernet = interface("enp2s0", "28.0.0.2", false);
        let ips = [
            "28.0.0.1",
            "28.0.0.2",
            "28.0.0.3",
            "2001:db8::1",
            "2001:db8::2",
        ];
        assert_eq!(
            direct(&DefaultPublic, ips.into_iter().map(socket), &[], || vec![
                tunnel, ethernet
            ]),
            ["28.0.0.3", "28.0.0.2", "2001:db8::2"].map(socket)
        );
    }

    #[test]
    fn no_usable_interface_and_loopback_ports() {
        let bound = [socket("::"), "0.0.0.0:12345".parse().unwrap()];
        let noise = [socket("28.0.0.1"), socket("127.0.0.1"), socket("fd00::1")];
        assert!(
            direct(
                &RelayOnly(vec![]),
                noise.into_iter(),
                &bound,
                || unreachable!()
            )
            .is_empty()
        );
        assert!(direct(&DefaultPublic, noise.into_iter(), &bound, Vec::new).is_empty());
        assert_eq!(
            direct(&Disabled, noise.into_iter(), &bound, Vec::new),
            [SocketAddr::from(([127, 0, 0, 1], 12345))]
        );
        assert_eq!(
            direct(&Disabled, noise.into_iter(), &bound[..1], Vec::new),
            [socket("::1")]
        );
        assert!(direct(&Disabled, noise.into_iter(), &[], Vec::new).is_empty());
    }

    #[test]
    fn relay_priority_and_deduplication() {
        let a = "https://a.example/".to_string();
        let b = "https://b.example/".to_string();
        let configured = vec![a.clone(), a.clone(), b.clone()];
        assert_eq!(
            relays(
                &Custom(configured.clone()),
                &[b.clone(), a.clone()],
                std::iter::empty()
            ),
            [a.clone(), b.clone()]
        );
        let home = || [b.clone(), b.clone()].into_iter();
        assert_eq!(
            relays(&DefaultPublic, &[], home()),
            std::slice::from_ref(&b)
        );
        assert!(relays(&Disabled, &configured, home()).is_empty());
        assert_eq!(
            relays(&Custom(configured.clone()), &configured, home()),
            [a.clone(), b.clone()]
        );
        assert_eq!(
            relays(
                &RelayOnly(configured.clone()),
                &configured,
                configured.clone().into_iter()
            ),
            [a.clone(), b.clone()]
        );
    }
}

#[test]
fn darwin_scopes_and_transient_interfaces_do_not_change_global_hint() {
    let mut iface = Interface::dummy();
    iface.name = "awdl0".into();
    iface.ipv6.push("2001:db8::1/64".parse().unwrap());
    let expected: SocketAddr = "[2001:db8::2]:45123".parse().unwrap();
    for scope in [2, 11] {
        let scoped = SocketAddr::V6(std::net::SocketAddrV6::new(
            "2001:db8::2".parse().unwrap(),
            45123,
            0,
            scope,
        ));
        assert_eq!(
            direct(
                &RelaySelection::Disabled,
                ["[2001:db8::1]:45123".parse().unwrap(), scoped].into_iter(),
                &[],
                || vec![iface.clone()]
            ),
            [expected]
        );
    }
}

#[test]
fn stable_ipv6_wins_over_rotating_privacy_addresses_only_while_advertised() {
    use netdev::interface::ipv6_addr_flags::Ipv6AddrFlags;
    let mut iface = Interface::dummy();
    iface.name = "en0".into();
    iface.default = true;
    for (idx, name) in ["2001:db8::1", "2001:db8::2", "2001:db8::3", "2001:db8::9"]
        .iter()
        .enumerate()
    {
        iface.ipv6.push(format!("{name}/64").parse().unwrap());
        iface.ipv6_addr_flags.push(Ipv6AddrFlags {
            deprecated: idx == 0,
            temporary: idx == 1 || idx == 2,
            ..Default::default()
        });
    }
    let addr = |id| SocketAddr::from(([0x2001, 0xdb8, 0, 0, 0, 0, 0, id], 45000));
    for temporary in [2, 3] {
        let select = |stable: bool| {
            direct(
                &RelaySelection::DefaultPublic,
                [addr(1), addr(temporary)]
                    .into_iter()
                    .chain(stable.then(|| addr(9))),
                &[],
                || vec![iface.clone()],
            )
        };
        assert_eq!(select(true), [addr(9)]);
        assert_eq!(select(false), [addr(temporary)]);
    }
}
