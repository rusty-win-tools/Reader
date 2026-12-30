use crate::articles::{self, Batch, INPUT_LIMIT};
use anyhow::{Context, Result, ensure};
use reqwest::{Url, blocking::Client, header::ACCEPT, redirect::Policy};
use std::{
    net::{IpAddr, ToSocketAddrs},
    time::Duration,
};

pub fn public_url(raw: &str) -> Result<Url> {
    let raw = raw.trim();
    ensure!(
        raw.len() <= 2048 && !raw.contains(char::is_control),
        "Enter a public HTTPS feed address."
    );
    let url = Url::parse(raw).context("Use a complete address starting with https://")?;
    ensure!(
        url.scheme() == "https" && url.port_or_known_default() == Some(443),
        "Only public HTTPS feeds on port 443 are supported."
    );
    ensure!(
        url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "Use a public feed path without credentials, query parameters or a fragment."
    );
    let host = url
        .domain()
        .context("Enter a public DNS name, not an IP address.")?;
    ensure!(
        host.contains('.')
            && !host.ends_with('.')
            && ![
                ".localhost",
                ".local",
                ".internal",
                ".home",
                ".lan",
                ".arpa"
            ]
            .iter()
            .any(|suffix| host.ends_with(suffix)),
        "A public feed host is required."
    );
    Ok(url)
}

fn public_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..=127).contains(&b))
                || (a == 192 && ((b == 0 && c == 0) || (b == 88 && c == 99)))
                || (a == 198 && matches!(b, 18 | 19)))
        }
        IpAddr::V6(v6) => {
            let [a, b, ..] = v6.segments();
            (0x2000..=0x3fff).contains(&a)
                && !(a == 0x2001 && (b <= 0x01ff || b == 0x0db8))
                && a != 0x2002
                && !(a == 0x3fff && b < 0x1000)
        }
    }
}

pub fn fetch(address: &str) -> Result<Batch> {
    let url = public_url(address)?;
    let host = url.domain().context("Feed host missing")?;
    let endpoints: Vec<_> = (host, 443)
        .to_socket_addrs()
        .context("Could not resolve the feed host")?
        .collect();
    ensure!(
        !endpoints.is_empty() && endpoints.iter().all(|addr| public_address(addr.ip())),
        "The host did not resolve exclusively to public addresses."
    );
    // Use only the addresses checked above, with the original DNS name for TLS.
    let client = Client::builder()
        .https_only(true)
        .resolve_to_addrs(host, &endpoints)
        .no_proxy()
        .redirect(Policy::none())
        .referer(false)
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(20))
        .user_agent("Reader/1.0 (manual RSS and Atom refresh)")
        .build()?;
    let response = client
        .get(url.clone())
        .header(
            ACCEPT,
            "application/atom+xml, application/rss+xml, application/xml, text/xml",
        )
        .send()
        .context("HTTPS request failed. Check connectivity or import a local file.")?;
    ensure!(
        !response.status().is_redirection(),
        "Redirects are not followed. Enter the final public feed address."
    );
    ensure!(
        response.status().is_success(),
        "Feed request returned HTTP {}.",
        response.status()
    );
    ensure!(
        response.content_length().is_none_or(|n| n <= INPUT_LIMIT),
        "Feed exceeds 4 MiB."
    );
    let body = articles::read_text(response)?;
    let mut batch = articles::feed(&body, url.as_str())?;
    batch.address = Some(url.to_string());
    Ok(batch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_explicit_public_feed_paths() {
        let url = public_url(" https://NEWS.example.com/feed.atom ").unwrap();
        assert_eq!(url.as_str(), "https://news.example.com/feed.atom");
        for raw in [
            "http://news.example.com/rss",
            "file:///feed.xml",
            "https://127.0.0.1/rss",
            "https://[::1]/rss",
            "https://desk.local/rss",
            "https://user@example.com/feed",
            "https://example.com:8080/feed",
            "https://example.com/feed?key=value",
        ] {
            assert!(public_url(raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn rejects_nonpublic_dns_results_without_network_access() {
        for addr in [
            "0.0.0.0",
            "127.0.0.1",
            "10.4.3.2",
            "172.16.3.4",
            "192.168.0.1",
            "169.254.169.254",
            "100.70.0.1",
            "192.0.2.7",
            "224.1.0.1",
            "::1",
            "fe80::1",
            "fc00::1",
            "::ffff:127.0.0.1",
            "2001:db8::1",
            "2002:7f00:1::1",
        ] {
            assert!(!public_address(addr.parse().unwrap()), "{addr}");
        }
        assert!(public_address("93.184.216.34".parse().unwrap()));
        assert!(public_address("2606:4700::1".parse().unwrap()));
    }
}
