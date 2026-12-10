use vulu_update::feed::{Channel, Feed, Os, feed_name};
use vulu_update::verify::verify;
use vulu_update::version::is_newer;

const JSON: &[u8] = include_bytes!("data/release-linux.json");
const SIG: &str = include_str!("data/release-linux.json.sig");

#[test]
fn golden_csharp_signature_verifies() {
    assert!(verify(JSON, SIG.trim()));
    let mut bozuk = JSON.to_vec();
    bozuk[10] ^= 1;
    assert!(!verify(&bozuk, SIG.trim()));
    assert!(!verify(JSON, "###bozuk-base64###"));
    assert!(!verify(JSON, ""));
    assert!(!verify(JSON, "AAAA"));
}

#[test]
fn version_order() {
    assert!(is_newer("0.31", "0.30.2"));
    assert!(!is_newer("0.31", "0.31.0"));
    assert!(is_newer("0.32.0", "0.32.0-beta.2"));
    assert!(is_newer("0.32.0-beta.3", "0.32.0-beta.2"));
    assert!(!is_newer("abc", "0.30"));
    assert!(!is_newer("0.31", "abc"));
    assert!(is_newer("v0.31.1+abc", "0.31.0"));
    assert!(is_newer("0.32.0-beta.10", "0.32.0-beta.9"));
}

#[test]
fn feed_names() {
    assert_eq!(feed_name(Os::Linux, Channel::Beta), "vulu-linux-beta.json");
    assert_eq!(feed_name(Os::Windows, Channel::Stable), "vulu-windows.json");
    assert_eq!(feed_name(Os::Linux, Channel::Stable), "vulu-linux.json");
    assert_eq!(
        feed_name(Os::Windows, Channel::Beta),
        "vulu-windows-beta.json"
    );
}

#[test]
fn feed_parses_camel_case() {
    let f: Feed = serde_json::from_str(
        r#"{"version":"0.31.0","notes":"n","publishedAt":"2026-12-10T00:00:00Z","asset":"vulu-0.31.0-x86_64","sha256":"abcd","size":5}"#,
    )
    .unwrap();
    assert_eq!(f.version, "0.31.0");
    assert_eq!(f.published_at, "2026-12-10T00:00:00Z");
    assert_eq!(f.size, 5);
}
