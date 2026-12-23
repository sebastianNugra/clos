//! What individual programs may do beyond the general policy.
//!
//! The policy lets programs use the network and credentials in principle. This
//! table narrows it down to one server and one key for each program that needs
//! them. Everything else, including programs that do not exist yet, gets nothing.

use alloc::string::{String, ToString};
use core::net::Ipv4Addr;

/// A key that the operator gave to CLOS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Credential {
    Anthropic,
    OpenAi,
}

impl Credential {
    pub const ALL: [Credential; 2] = [Credential::Anthropic, Credential::OpenAi];

    /// Name of the file that passes it to the virtual machine.
    pub const fn file(self) -> &'static str {
        match self {
            Credential::Anthropic => "opt/org.clos/anthropic-key",
            Credential::OpenAi => "opt/org.clos/openai-key",
        }
    }
}

/// The only port that programs can connect to: HTTPS.
pub const PORT: u16 = 443;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grants {
    /// The only server that the program can connect to.
    pub host: Option<String>,
    pub credential: Option<Credential>,
}

/// The table. `argument` is what the operator typed after the program's name.
pub fn grants(program: &str, argument: &str) -> Grants {
    let only = |host: &str, credential| Grants {
        host: Some(host.to_string()),
        credential: Some(credential),
    };
    match program {
        "claude" => only("api.anthropic.com", Credential::Anthropic),
        "chatgpt" => only("api.openai.com", Credential::OpenAi),
        // The operator names the server. It never gets a key.
        "fetch" => Grants {
            host: argument
                .split_ascii_whitespace()
                .next()
                .map(|address| address.strip_prefix("https://").unwrap_or(address))
                .map(|address| address.split('/').next().unwrap_or(""))
                .filter(|host| is_host_name(host))
                .map(str::to_ascii_lowercase),
            credential: None,
        },
        _ => Grants::default(),
    }
}

/// Whether this is a name in the public domain name system. Addresses in numbers
/// do not count: certificates are issued for names.
pub fn is_host_name(name: &str) -> bool {
    let is_label = |label: &str| {
        (1..=63).contains(&label.len())
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    };
    let top = name.rsplit('.').next().unwrap_or("");
    name.len() <= 253
        && name.contains('.')
        && name.split('.').all(is_label)
        && !top.bytes().all(|byte| byte.is_ascii_digit())
}

/// Whether an address belongs to the Internet. The others are this machine, its
/// host and the local network, which programs have no business with, even if a
/// name server says that a public name leads there.
pub fn is_public(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_multicast()
        || address.is_documentation()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (18..20).contains(&b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_program_gets_its_own_server_and_key_only() {
        let claude = grants("claude", "example.com");
        assert_eq!(claude.host.as_deref(), Some("api.anthropic.com"));
        assert_eq!(claude.credential, Some(Credential::Anthropic));
        let chatgpt = grants("chatgpt", "");
        assert_eq!(chatgpt.host.as_deref(), Some("api.openai.com"));
        assert_eq!(chatgpt.credential, Some(Credential::OpenAi));
        for program in ["hello", "probe", "Claude", "claude2", ""] {
            assert_eq!(grants(program, "example.com"), Grants::default());
        }
    }

    #[test]
    fn fetch_goes_where_the_operator_says_without_a_key() {
        let host = |argument| grants("fetch", argument).host;
        assert_eq!(host("https://a.example/b").as_deref(), Some("a.example"));
        assert_eq!(host("Example.com/a/b?c").as_deref(), Some("example.com"));
        assert_eq!(
            host("example.com other.com").as_deref(),
            Some("example.com")
        );
        for argument in [
            "",
            "/",
            "localhost",
            "10.0.2.2",
            "http://example.com",
            "a..b",
        ] {
            assert_eq!(host(argument), None, "{argument}");
        }
        assert_eq!(grants("fetch", "example.com").credential, None);
    }

    #[test]
    fn host_names() {
        let long = format!("{}.com", "x".repeat(64));
        for name in [
            "-a.com", "a-.com", "a b.com", "ñ.com", "a.com.", "1.2.3.4", &long,
        ] {
            assert!(!is_host_name(name), "{name}");
        }
        for name in ["a.b", "xn--bcher-kva.example", "1.1.1.one"] {
            assert!(is_host_name(name), "{name}");
        }
    }

    #[test]
    fn local_addresses_are_not_public() {
        for address in [
            "0.0.0.0",
            "10.0.2.2",
            "10.0.2.3",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "192.0.0.1",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
        ] {
            assert!(!is_public(address.parse().unwrap()), "{address}");
        }
        for address in [
            "1.1.1.1",
            "160.79.104.10",
            "172.32.0.1",
            "100.128.0.1",
            "198.20.0.1",
        ] {
            assert!(is_public(address.parse().unwrap()), "{address}");
        }
    }
}
