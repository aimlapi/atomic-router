//! The MCP plane's Host-header allowlist (D135): loopback is always allowed, the bound
//! address is allowed when it is specific, a wildcard bind additionally accepts any
//! IP-literal Host (the machine's LAN addresses), and `[mcp] allowed_hosts` adds hostnames
//! or `host:port` authorities. Anything else is rejected 403 like rmcp's default
//! DNS-rebinding guard; rmcp's own check is disabled in favour of this policy.

use std::net::IpAddr;

/// Host authorities the MCP plane accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostAllowlist {
    bind_ip: IpAddr,
    extra: Vec<(String, Option<u16>)>,
}

impl HostAllowlist {
    /// Builds the allowlist for a listener bound at `bind_ip` plus configured entries
    /// (`host` or `host:port`, IPv6 bracketed).
    pub fn new(bind_ip: IpAddr, extra: Vec<String>) -> Self {
        let extra = extra
            .into_iter()
            .filter_map(|entry| parse_authority(&entry))
            .collect();
        Self { bind_ip, extra }
    }

    /// True when the `Host` header value (or `:authority`) is allowed.
    pub fn allows(&self, host_header: Option<&str>) -> bool {
        let Some((host, port)) = host_header.and_then(parse_authority) else {
            return false;
        };
        if is_loopback(&host) {
            return true;
        }
        if self.extra.iter().any(|(allowed, allowed_port)| {
            allowed == &host && (allowed_port.is_none() || *allowed_port == port)
        }) {
            return true;
        }
        if host.parse::<IpAddr>().is_ok() && self.bind_ip.is_unspecified() {
            return true;
        }
        host == self.bind_ip.to_string().to_ascii_lowercase()
    }

    /// Human-readable description for the boot log.
    pub fn describe(&self) -> Vec<String> {
        let mut out = vec![
            "localhost".to_string(),
            "127.0.0.1".to_string(),
            "::1".to_string(),
        ];
        if self.bind_ip.is_unspecified() {
            out.push("<any-ip-literal>".to_string());
        } else {
            out.push(self.bind_ip.to_string());
        }
        for (host, port) in &self.extra {
            match port {
                Some(port) => out.push(format!("{host}:{port}")),
                None => out.push(host.clone()),
            }
        }
        out
    }
}

fn is_loopback(host: &str) -> bool {
    host == "localhost" || host == "127.0.0.1" || host == "::1"
}

/// Parses `host[:port]` / `[v6][:port]` into `(lowercase host, port)`. IPv6 hosts are
/// returned in canonical form without brackets.
fn parse_authority(value: &str) -> Option<(String, Option<u16>)> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if let Some(rest) = value.strip_prefix('[') {
        let (host, remainder) = rest.split_once(']')?;
        let ip: std::net::Ipv6Addr = host.parse().ok()?;
        let port = match remainder {
            "" => None,
            other => Some(other.strip_prefix(':')?.parse::<u16>().ok()?),
        };
        return Some((ip.to_string(), port));
    }
    if let Ok(ip) = value.parse::<std::net::Ipv6Addr>() {
        return Some((ip.to_string(), None));
    }
    match value.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() => {
            Some((host.to_ascii_lowercase(), Some(port.parse::<u16>().ok()?)))
        }
        Some(_) => None,
        None => Some((value.to_ascii_lowercase(), None)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_always_allowed() {
        let list = HostAllowlist::new("127.0.0.1".parse().unwrap(), vec![]);
        for host in [
            "localhost",
            "localhost:8788",
            "127.0.0.1",
            "127.0.0.1:8788",
            "[::1]:8788",
            "[::1]",
        ] {
            assert!(list.allows(Some(host)), "{host}");
        }
        assert!(!list.allows(Some("evil.example")));
        assert!(!list.allows(Some("192.168.1.53:8788")));
        assert!(!list.allows(None));
        assert!(!list.allows(Some("")));
    }

    #[test]
    fn specific_bind_ip_allowed() {
        let list = HostAllowlist::new("192.168.1.53".parse().unwrap(), vec![]);
        assert!(list.allows(Some("192.168.1.53:8788")));
        assert!(list.allows(Some("127.0.0.1:8788")));
        assert!(!list.allows(Some("192.168.1.54:8788")));
    }

    #[test]
    fn wildcard_bind_accepts_ip_literals_and_configured_hosts() {
        let list = HostAllowlist::new(
            "0.0.0.0".parse().unwrap(),
            vec!["router.lan".to_string(), "nas.local:8788".to_string()],
        );
        assert!(list.allows(Some("192.168.1.53:8788")));
        assert!(list.allows(Some("10.0.0.7")));
        assert!(list.allows(Some("router.lan:8788")));
        assert!(list.allows(Some("nas.local:8788")));
        assert!(!list.allows(Some("nas.local:9999")));
        assert!(list.allows(Some("127.0.0.1:8788")));
        assert!(!list.allows(Some("evil.example:8788")));
        assert!(list.describe().contains(&"<any-ip-literal>".to_string()));
    }
}
