//! Rules for a source link to any website. Sources are published, so this
//! decides what may be saved from a site ndisc has no rule of its own for
//! (those are in `parse_link_input`). It tidies the address, and refuses ones
//! that look private: orders, downloads, accounts, anything with a key in it.
//! No list catches every private link, so the link box also shows the tidied
//! address before saving it.

use reqwest::Url;

/// Query parameters that only say how someone got to the page. Dropped, as is
/// anything starting `utm_`. `ref` and `source` are left alone: some shops use
/// them to pick the product.
const TRACKING: &[&str] = &[
    "fbclid", "gclid", "gbraid", "wbraid", "dclid", "msclkid", "yclid", "twclid", "ttclid",
    "igshid", "srsltid", "mc_cid", "mc_eid", "_ga", "_gl", "ref_src", "aff_id", "affid",
    "affiliate_id",
];

/// Query parameters that can give access to something private, or say who
/// bought it. Refused, not dropped: the page may be private without them too.
const PRIVATE_PARAMS: &[&str] = &[
    "access_token", "api_key", "apikey", "auth", "auth_token", "customer", "customer_id", "download",
    "email", "expires", "invoice", "key", "order", "order_id", "order_key", "orderid", "password",
    "payment_id", "receipt", "session", "session_id", "sessionid", "sid", "sig", "signature",
    "token", "user", "user_id", "userid",
];

/// Path segments of pages that belong to one person or one purchase.
const PRIVATE_PATHS: &[&str] = &[
    "account", "accounts", "basket", "cart", "checkout", "download", "downloads", "invoice",
    "invoices", "login", "my-account", "myaccount", "order", "order-received", "orders",
    "purchase", "purchases", "receipt", "receipts", "sign-in", "signin",
];

/// A link to a file is a download, not a page about the release.
const FILE_ENDINGS: &[&str] = &[
    ".7z", ".aac", ".aif", ".aiff", ".alac", ".flac", ".m4a", ".mp3", ".ogg", ".opus", ".pdf",
    ".rar", ".torrent", ".wav", ".zip",
];

/// Sites that hold people's files, mail or payments.
const PRIVATE_SITES: &[&str] = &[
    "1drv.ms", "amazonaws.com", "docs.google.com", "drive.google.com", "dropbox.com",
    "dropboxusercontent.com", "icloud.com", "mail.google.com", "mega.nz", "onedrive.live.com",
    "paypal.com", "proton.me", "sharepoint.com", "stripe.com", "we.tl", "wetransfer.com",
];

/// Short links hide the page they lead to.
const SHORTENERS: &[&str] = &[
    "bit.ly", "buff.ly", "cutt.ly", "goo.gl", "is.gd", "ow.ly", "rb.gy", "spoti.fi",
    "spotify.link", "t.co", "tinyurl.com",
];

const PRIVATE: &str = "That looks like a private link!";

/// True when `host` is `domain` or one of its subdomains.
pub fn on_domain(host: &str, domain: &str) -> bool {
    host == domain || host.strip_suffix(domain).is_some_and(|rest| rest.ends_with('.'))
}

/// Tidies a release page's address, or says why it can't be a source.
pub fn clean_page_url(raw: &str) -> Result<String, String> {
    let mut url = Url::parse(raw.trim()).map_err(|_| "Not a supported release URL!".to_string())?;
    match url.scheme() {
        "https" => {}
        "http" => return Err("Only https links can be saved!".into()),
        _ => return Err("Not a supported release URL!".into()),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(PRIVATE.into());
    }
    // A public site has a name with a dot in it, on the usual port.
    let host = match url.domain() {
        Some(d) => d.trim_end_matches('.').to_ascii_lowercase(),
        None => return Err(PRIVATE.into()),
    };
    let local = [".local", ".internal", ".lan", ".home", ".localhost", ".onion", ".test"];
    if !host.contains('.') || url.port().is_some() || local.iter().any(|s| host.ends_with(s)) {
        return Err(PRIVATE.into());
    }
    if SHORTENERS.iter().any(|d| on_domain(&host, d)) {
        return Err("Use the full page address!".into());
    }
    if PRIVATE_SITES.iter().any(|d| on_domain(&host, d)) {
        return Err(PRIVATE.into());
    }

    let path = decode(url.path()).to_ascii_lowercase();
    if path.split('/').any(|seg| PRIVATE_PATHS.contains(&seg) || has_email(seg))
        || FILE_ENDINGS.iter().any(|e| path.trim_end_matches('/').ends_with(e))
    {
        return Err(PRIVATE.into());
    }

    let mut kept: Vec<(String, String)> = Vec::new();
    for (name, value) in url.query_pairs() {
        let key = name.to_ascii_lowercase();
        if key.starts_with("utm_") || TRACKING.contains(&key.as_str()) {
            continue;
        }
        if PRIVATE_PARAMS.contains(&key.as_str())
            || key.starts_with("x-amz-")
            || has_email(&value)
            || has_email(&name)
        {
            return Err(PRIVATE.into());
        }
        kept.push((name.into_owned(), value.into_owned()));
    }
    // Rewritten only when something was dropped, so a query we keep whole stays
    // exactly as the site wrote it.
    if kept.len() != url.query_pairs().count() {
        url.set_query(None);
        if !kept.is_empty() {
            url.query_pairs_mut().extend_pairs(&kept);
        }
    } else if kept.is_empty() {
        url.set_query(None);
    }
    url.set_fragment(None);

    // Some sites keep the page in the query (/?p=123).
    if url.path() == "/" && url.query().is_none() {
        return Err("That's a home page, not a release page!".into());
    }
    Ok(url.to_string())
}

/// The name to show for a source link. Worked out from the link each time, so
/// it is never saved or published.
pub fn site_name(link: &str) -> String {
    let Ok(url) = Url::parse(link.trim()) else {
        return link.trim().to_string();
    };
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    let has = |seg: &str| url.path().split('/').any(|s| s.eq_ignore_ascii_case(seg));
    let known = [
        ("newreleases.discogs.com", "Discogs shop"),
        ("bandcamp.com", "Bandcamp"),
        ("music.apple.com", "Apple Music"),
        ("open.spotify.com", "Spotify"),
        ("tidal.com", "Tidal"),
        ("shop.cpurecords.net", "CPU Records"),
    ];
    if host == "discogs.com" || host == "www.discogs.com" {
        return if has("master") { "Discogs master" } else { "Discogs" }.into();
    }
    if on_domain(&host, "musicbrainz.org") {
        return if has("release-group") { "MusicBrainz release group" } else { "MusicBrainz" }.into();
    }
    if let Some((_, name)) = known.iter().find(|(d, _)| on_domain(&host, d)) {
        return (*name).into();
    }
    host.strip_prefix("www.").unwrap_or(&host).to_string()
}

/// Undoes %XX escapes, so an escaped word or @ can't hide from the checks.
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(hi), Some(lo)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// An email address: text, an @, then a name with a dot. A handle like
/// `@artist` is not one.
fn has_email(s: &str) -> bool {
    s.split(|c: char| c.is_whitespace() || ",;:<>()".contains(c)).any(|word| {
        word.split_once('@').is_some_and(|(who, host)| {
            !who.is_empty()
                && host.split_once('.').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{clean_page_url, on_domain, site_name};

    fn ok(s: &str) -> String {
        clean_page_url(s).unwrap_or_else(|e| panic!("{s} refused: {e}"))
    }

    #[test]
    fn keeps_release_pages() {
        for s in [
            "https://tidal.com/album/123456",
            "https://label.example.com/releases/some-record",
            "https://shop.example.com/product.php?id=42&format=lp",
            "https://example.com/?p=123",
            "https://example.com/@artist/record",
            // Words that only contain a private one.
            "https://example.com/releases/law-and-order",
            "https://example.com/music/download-ep",
            "https://example.com/albums/keys?ref=LP001",
        ] {
            assert_eq!(ok(s), s);
        }
    }

    #[test]
    fn tidies_the_address() {
        assert_eq!(
            ok(" https://Example.com/record?utm_source=x&UTM_Medium=y&fbclid=1#buy "),
            "https://example.com/record"
        );
        // Only the tracking goes.
        assert_eq!(ok("https://example.com/p?id=42&gclid=z"), "https://example.com/p?id=42");
        assert_eq!(ok("https://example.com/record?"), "https://example.com/record");
        // A query with nothing to drop isn't re-encoded.
        assert_eq!(ok("https://example.com/p?q=a%20b"), "https://example.com/p?q=a%20b");
    }

    #[test]
    fn refuses_private_links() {
        for s in [
            "https://example.com/checkout/order-received/991/?key=wc_order_x",
            "https://example.com/my-account/downloads",
            "https://example.com/Orders/12",
            "https://example.com/%6Frders/12",
            "https://example.com/record?token=abc",
            "https://example.com/record?Signature=abc&Expires=1",
            "https://example.com/record?X-Amz-Credential=abc",
            "https://example.com/record?to=me%40example.org",
            "https://example.com/u/me%40example.org/record",
            "https://example.com/files/record.flac",
            "https://example.com/files/record.ZIP?id=1",
            "https://me:secret@example.com/record",
            "https://example.com:8443/record",
            "https://192.168.1.2/record",
            "https://[::1]/record",
            "https://localhost/record",
            "https://nas.local/record",
            "https://www.dropbox.com/s/abc/record",
            "https://bucket.s3.amazonaws.com/record",
        ] {
            assert_eq!(clean_page_url(s), Err("That looks like a private link!".into()), "{s}");
        }
    }

    #[test]
    fn refuses_what_isnt_a_release_page() {
        let err = |s: &str| clean_page_url(s).unwrap_err();
        assert_eq!(err("https://example.com"), "That's a home page, not a release page!");
        assert_eq!(err("https://example.com/?utm_source=x#top"), "That's a home page, not a release page!");
        assert_eq!(err("http://example.com/record"), "Only https links can be saved!");
        assert_eq!(err("https://bit.ly/abc"), "Use the full page address!");
        assert_eq!(err("ftp://example.com/record"), "Not a supported release URL!");
        assert_eq!(err("javascript:alert(1)"), "Not a supported release URL!");
        assert_eq!(err("example.com/record"), "Not a supported release URL!");
    }

    #[test]
    fn names_the_site() {
        assert_eq!(site_name("https://www.discogs.com/master/5"), "Discogs master");
        assert_eq!(site_name("https://www.discogs.com/release/5"), "Discogs");
        assert_eq!(site_name("https://newreleases.discogs.com/release/5"), "Discogs shop");
        assert_eq!(site_name("https://musicbrainz.org/release-group/x"), "MusicBrainz release group");
        assert_eq!(site_name("https://x.bandcamp.com/album/y"), "Bandcamp");
        assert_eq!(site_name("https://music.apple.com/album/1"), "Apple Music");
        assert_eq!(site_name("https://www.example.com/record"), "example.com");
        // A lookalike isn't the site.
        assert_eq!(site_name("https://notbandcamp.com/album/y"), "notbandcamp.com");
        assert!(!on_domain("notbandcamp.com", "bandcamp.com"));
    }
}
