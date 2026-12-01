//! Credential redaction helpers.
//!
//! URIs that leave the VFS (UI display, AI bridge payloads, logs) must never
//! contain raw passwords.

/// Redacts the password portion of a URI userinfo component.
///
/// `ftps://user:secret@host:21/dir` becomes `ftps://user:***@host:21/dir`.
/// URIs without a userinfo section are returned unchanged.
pub fn redact_uri(uri: &str) -> String {
    let Some(scheme_end) = uri.find("://") else {
        return uri.to_string();
    };
    let scheme = &uri[..scheme_end];
    let rest = &uri[scheme_end + 3..];
    // Only treat `@` as a userinfo separator if it appears before any `/`.
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let Some(at) = authority.rfind('@') else {
        return uri.to_string();
    };
    if at == 0 {
        // Malformed `://@host` — leave untouched.
        return uri.to_string();
    }
    let userinfo = &authority[..at];
    // The user name ends at the first `:`; everything after it is the secret.
    let user = match userinfo.find(':') {
        Some(colon) => &userinfo[..colon],
        None => userinfo,
    };
    let host = &authority[at + 1..];
    let path = &rest[authority_end..];
    format!("{scheme}://{user}:***@{host}{path}")
}

#[cfg(test)]
mod tests {
    use super::redact_uri;

    #[test]
    fn redacts_password_but_keeps_user_and_path() {
        assert_eq!(
            redact_uri("ftps://user:secret@host:2121/pub/files"),
            "ftps://user:***@host:2121/pub/files"
        );
    }

    #[test]
    fn leaves_uris_without_userinfo_unchanged() {
        assert_eq!(redact_uri("file:///C:/data"), "file:///C:/data");
        assert_eq!(redact_uri("ftps://host:990/dir"), "ftps://host:990/dir");
    }

    #[test]
    fn redacts_password_containing_at_sign() {
        // `rfind('@')` splits on the LAST `@` of the authority.
        assert_eq!(
            redact_uri("ftps://user:p@ss!word@host/dir"),
            "ftps://user:***@host/dir"
        );
    }

    #[test]
    fn adds_placeholder_for_user_without_password() {
        assert_eq!(
            redact_uri("ftps://user@host/dir"),
            "ftps://user:***@host/dir"
        );
    }

    #[test]
    fn handles_missing_scheme_and_malformed_userinfo() {
        assert_eq!(redact_uri("/plain/path"), "/plain/path");
        assert_eq!(redact_uri("ftps://@host/dir"), "ftps://@host/dir");
    }
}
