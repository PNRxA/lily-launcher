//! Asks Lilypad, the service behind online play in the games, whether it is there.
//!
//! How it is addressed and spoken to is all in this file; the rest only knows `Service`.

use std::{
    net::{Ipv4Addr, Ipv6Addr},
    time::Duration,
};

use serde::Deserialize;
use ureq::{
    Agent,
    http::StatusCode,
    tls::{RootCerts, TlsConfig},
};

use crate::{REPO, VERSION};

const PORT: u16 = 5459;

/// Where the service is, as `HOST[:PORT][/PIN]`. The games know it by the pin, a hash of its key;
/// only without one does it have a certificate of the ordinary kind.
#[derive(Clone, Debug, PartialEq)]
pub struct Service {
    /// With brackets around an IPv6 address.
    host: String,
    port: u16,
    pinned: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    Available,
    Unavailable,
    /// We have asked too often, which says nothing about the service.
    TooOften,
}

impl Service {
    /// The address comes from the network, so nothing unexpected gets through.
    pub fn parse(address: &str) -> Option<Self> {
        let (place, pin) = address.split_once('/').map_or((address, None), |(place, pin)| (place, Some(pin)));
        let base32 = |b: u8| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b);
        if pin.is_some_and(|pin| pin.len() != 52 || !pin.bytes().all(base32)) {
            return None;
        }
        // An IPv6 address has colons of its own.
        let (host, rest) =
            place.split_at(place.find(']').map_or_else(|| place.find(':').unwrap_or(place.len()), |i| i + 1));
        let port = match rest.strip_prefix(':') {
            Some(port) if port.bytes().all(|b| b.is_ascii_digit()) => port.parse().ok().filter(|port| *port > 0)?,
            None if rest.is_empty() => PORT,
            _ => return None,
        };
        host_ok(host).then(|| Self { host: host.to_owned(), port, pinned: pin.is_some() })
    }

    /// The answer is no secret and nothing depends on it, so where the ordinary certificate checks
    /// cannot work, it is read without encryption.
    fn url(&self) -> String {
        format!("{}://{}:{}/status", if self.pinned { "http" } else { "https" }, self.host, self.port)
    }

    /// Whether games can be hosted and joined through it right now.
    pub fn ask(&self, timeout: Duration) -> Answer {
        #[derive(Deserialize)]
        struct Status {
            service: String,
            status: String,
        }
        // An agent of its own, so that the exception in `url` stays one.
        let agent: Agent = Agent::config_builder()
            .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
            .https_only(!self.pinned)
            .user_agent(format!("{REPO}/{VERSION}"))
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .timeout_global(Some(timeout))
            .build()
            .into();
        let Ok(mut response) = agent.get(self.url()).call() else { return Answer::Unavailable };
        match response.status() {
            StatusCode::TOO_MANY_REQUESTS => Answer::TooOften,
            StatusCode::OK => {
                let text = response.body_mut().with_config().limit(4096).read_to_string().unwrap_or_default();
                let good =
                    serde_json::from_str(&text).is_ok_and(|s: Status| s.service == "lilypad" && s.status == "ok");
                if good { Answer::Available } else { Answer::Unavailable }
            }
            _ => Answer::Unavailable,
        }
    }
}

fn host_ok(host: &str) -> bool {
    if let Some(ip) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return ip.parse::<Ipv6Addr>().is_ok();
    }
    let label = |l: &str| {
        (1..=63).contains(&l.len())
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    let numeric = host.rsplit('.').next().is_some_and(|l| l.bytes().all(|b| b.is_ascii_digit()));
    if numeric { host.parse::<Ipv4Addr>().is_ok() } else { host.len() <= 253 && host.split('.').all(label) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIN: &str = "abcdefghijklmnopqrstuvwxyz234567abcdefghijklmnopqrst";

    #[test]
    fn addresses_and_what_is_asked() {
        let url = |address: &str| Service::parse(address).map(|s| s.url());
        for (address, expected) in [
            ("play.example.org", "https://play.example.org:5459/status"),
            ("play.example.org:443", "https://play.example.org:443/status"),
            ("192.0.2.7", "https://192.0.2.7:5459/status"),
            ("[2001:db8::7]", "https://[2001:db8::7]:5459/status"),
            ("[2001:db8::7]:80", "https://[2001:db8::7]:80/status"),
            ("play.example.org/PIN", "http://play.example.org:5459/status"),
            ("192.0.2.7:7000/PIN", "http://192.0.2.7:7000/status"),
            ("[::1]:7000/PIN", "http://[::1]:7000/status"),
        ] {
            assert_eq!(url(&address.replace("PIN", PIN)).as_deref(), Some(expected), "{address}");
        }
        for bad in [
            "",
            "/PIN",
            ":5459",
            "http://a.org",
            "https://a.org",
            "a.org/",
            "a.org/PINa",
            "a.org/PIN/",
            "a.org/PIN?x",
            "a.org/path",
            "a.org?x",
            "a.org#x",
            "user@a.org",
            "a..org",
            "a.org.",
            "-a.org",
            "a_b.org",
            "a b.org",
            "a.org\r\nX: y",
            "é.org",
            "a.org:",
            "a.org:0",
            "a.org:+80",
            "a.org:65536",
            "a.org:80:80",
            "999.1.1.1",
            "1.2.3",
            "2001:db8::7",
            "[2001:db8::7",
            "2001:db8::7]",
            "[2001:db8::7]80",
            "[fe80::1%eth0]",
            "[a.org]",
        ] {
            assert_eq!(Service::parse(&bad.replace("PIN", PIN)), None, "{bad:?}");
        }
        for pin in [&PIN[1..], &PIN.to_uppercase(), &PIN.replace('a', "1"), &PIN.replace('a', "8")] {
            assert_eq!(Service::parse(&format!("a.org/{pin}")), None, "{pin}");
        }
    }
}
