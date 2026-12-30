use crate::{Result, SourceError};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use url::{Host, Url};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressPolicy {
    PublicOnly,
    AllowLan,
}

fn public_v4(ip: Ipv4Addr) -> bool {
    !matches!(
        ip.octets(),
        [0 | 10 | 127, ..]
            | [100, 64..=127, ..]
            | [169, 254, ..]
            | [172, 16..=31, ..]
            | [192, 168, ..]
            | [192, 0, 0 | 2, _]
            | [192, 88, 99, _]
            | [198, 18 | 19, ..]
            | [198, 51, 100, _]
            | [203, 0, 113, _]
            | [224..=255, ..]
            | [168, 63, 129, 16]
    )
}

fn public_v6(ip: Ipv6Addr) -> bool {
    // Only global unicast. Exclude transition, special-purpose and documentation prefixes.
    let [a, b, ..] = ip.segments();
    (0x2000..=0x3fff).contains(&a)
        && !matches!(
            (a, b),
            (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0xfff)
        )
}

impl AddressPolicy {
    pub fn permits(self, addr: IpAddr) -> bool {
        let lan = self == Self::AllowLan;
        match addr {
            IpAddr::V4(ip) => public_v4(ip) || (lan && ip.is_private()),
            IpAddr::V6(ip) => {
                public_v6(ip)
                    || (lan
                        && ip.is_unique_local()
                        && ip.segments() != [0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254])
            }
        }
    }

    pub(crate) fn check_url(self, url: &Url) -> Result<()> {
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port_or_known_default().unwrap_or(0) == 0
        {
            return Err(SourceError::Blocked);
        }
        let allowed = match url.host() {
            Some(Host::Ipv4(ip)) => self.permits(ip.into()),
            Some(Host::Ipv6(ip)) => self.permits(ip.into()),
            Some(Host::Domain(name)) => {
                let name = name.trim_end_matches('.');
                !name.is_empty()
                    && name != "localhost"
                    && !name.ends_with(".localhost")
                    && name != "metadata.google.internal"
            }
            None => false,
        };
        if !allowed {
            return Err(SourceError::Blocked);
        }
        Ok(())
    }

    pub(crate) fn check_answers(self, answers: &[SocketAddr]) -> Result<()> {
        if answers.is_empty() {
            return Err(SourceError::Resolve);
        }
        if answers.iter().any(|addr| !self.permits(addr.ip())) {
            return Err(SourceError::Blocked);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neither_policy_accepts_special_addresses_or_mixed_dns() {
        for policy in [AddressPolicy::PublicOnly, AddressPolicy::AllowLan] {
            for ip in [
                "0.0.0.0",
                "127.0.0.1",
                "169.254.169.254",
                "100.100.100.200",
                "168.63.129.16",
                "198.18.0.1",
                "224.0.0.1",
                "255.255.255.255",
                "::",
                "::1",
                "fe80::1",
                "fd00:ec2::254",
                "::ffff:127.0.0.1",
                "::ffff:8.8.8.8",
                "64:ff9b::1",
                "2002:7f00:1::",
                "ff02::1",
            ] {
                assert!(!policy.permits(ip.parse().unwrap()), "{ip}");
            }
            assert_eq!(
                policy.check_answers(&[
                    "8.8.8.8:443".parse().unwrap(),
                    "127.0.0.1:443".parse().unwrap()
                ]),
                Err(SourceError::Blocked)
            );
            assert!(policy.permits("2606:4700:4700::1111".parse().unwrap()));
        }
        for ip in ["10.0.0.1", "192.168.1.1", "172.16.1.1", "fd00::123"] {
            let ip = ip.parse().unwrap();
            assert!(!AddressPolicy::PublicOnly.permits(ip));
            assert!(AddressPolicy::AllowLan.permits(ip));
        }
    }
}
