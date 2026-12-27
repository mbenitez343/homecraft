//! Install errors in plain words. The Homebrew Channel's service reports raw
//! Node.js and installer messages.

/// Which plain-words explanation (an `err.*` string) fits an install error.
pub(super) fn error_kind(raw: &str) -> Option<&'static str> {
    let low = raw.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
    if has(&["sha256", "checksum", "hash mismatch", "integrity"]) {
        Some("err.hash")
    } else if has(&["enospc", "no space"]) {
        Some("err.space")
    } else if has(&["has several builds"]) {
        Some("err.variant")
    } else if has(&[
        "enotfound",
        "eai_again",
        "econnrefused",
        "econnreset",
        "etimedout",
        "timed out",
        "getaddrinfo",
    ]) {
        Some("err.network")
    } else if has(&[
        "jwt",
        "http 4",
        "status 4",
        "status code 4",
        " 403",
        " 404",
        "forbidden",
        "not found",
    ]) {
        Some("err.download")
    } else if has(&["is not running", "service does not exist", "unknown method"]) {
        Some("err.service")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::error_kind;

    #[test]
    fn install_errors_get_a_plain_reason() {
        assert_eq!(
            error_kind("Error 618 jwt:jwt-not-provided"),
            Some("err.download")
        );
        assert_eq!(error_kind("Invalid SHA256 checksum"), Some("err.hash"));
        assert_eq!(
            error_kind("getaddrinfo ENOTFOUND github.com"),
            Some("err.network")
        );
        assert_eq!(
            error_kind("ENOSPC: no space left on device"),
            Some("err.space")
        );
        assert_eq!(
            error_kind("org.webosbrew.hbchannel.service is not running."),
            Some("err.service")
        );
        assert_eq!(error_kind("something else"), None);
        assert_eq!(error_kind("got 14038 bytes"), None);
    }
}
