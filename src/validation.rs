use crate::error::{AppError, AppResult};

pub fn validate_domain(domain: &str) -> AppResult<String> {
    let d = domain.trim().to_ascii_lowercase();
    if d.is_empty() || d.len() > 253 {
        return Err(AppError::bad_request("Invalid domain length"));
    }
    if d.starts_with('-') || d.ends_with('-') || d.starts_with('.') || d.ends_with('.') || d.contains("..") {
        return Err(AppError::bad_request("Invalid domain format"));
    }
    if !d.contains('.') {
        return Err(AppError::bad_request("Domain must contain at least one dot"));
    }
    for label in d.split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err(AppError::bad_request("Invalid domain label"));
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Err(AppError::bad_request("Domain label cannot start or end with '-'"));
        }
        if !label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
            return Err(AppError::bad_request("Domain contains invalid characters"));
        }
    }
    Ok(d)
}

pub fn validate_pm2_name(name: &str) -> AppResult<String> {
    let n = name.trim();
    if n.is_empty() || n.len() > 64 {
        return Err(AppError::bad_request("App name must be 1-64 characters"));
    }
    if n.starts_with('-') || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.') {
        return Err(AppError::bad_request("Invalid app name characters"));
    }
    Ok(n.to_string())
}

pub fn validate_pm2_section(section: &str) -> AppResult<String> {
    let s = section.trim();
    if s.is_empty() {
        return Ok(String::new());
    }
    if s.len() > 48 {
        return Err(AppError::bad_request("Section name must be at most 48 characters"));
    }
    if s.starts_with('-')
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'-' | b'_' | b'.' | b'/'))
    {
        return Err(AppError::bad_request("Section name contains invalid characters"));
    }
    Ok(s.to_string())
}

pub fn validate_db_ident(name: &str) -> AppResult<String> {
    let n = name.trim();
    if n.is_empty() || n.len() > 64 {
        return Err(AppError::bad_request("Identifier must be 1-64 characters"));
    }
    let bytes = n.as_bytes();
    if !bytes[0].is_ascii_alphabetic() {
        return Err(AppError::bad_request("Identifier must start with an ASCII letter"));
    }
    if !bytes.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_') {
        return Err(AppError::bad_request("Identifier may only contain letters, numbers, and underscores"));
    }
    Ok(n.to_string())
}

pub fn validate_git_ref(git_ref: &str) -> AppResult<String> {
    let r = git_ref.trim();
    if r.is_empty() || r.len() > 128 {
        return Err(AppError::bad_request("Git ref must be 1-128 characters"));
    }
    // Prevent git flag injection (--upload-pack, -c, etc.) and path traversal
    if r.starts_with('-') || r.contains("..") || r.contains("//") || r.ends_with('/') || r.ends_with(".lock") {
        return Err(AppError::bad_request("Unsafe or invalid git ref"));
    }
    if !r.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/')) {
        return Err(AppError::bad_request("Git ref contains disallowed characters"));
    }
    Ok(r.to_string())
}

pub fn validate_git_url(url: &str) -> AppResult<String> {
    let u = url.trim();
    if u.is_empty() || u.len() > 512 {
        return Err(AppError::bad_request("Invalid repository URL length"));
    }
    if u.starts_with('-') || u.bytes().any(|b| b.is_ascii_whitespace() || b.is_ascii_control()) {
        return Err(AppError::bad_request("Repository URL contains invalid characters"));
    }
    let allowed_scheme = u.starts_with("https://")
        || u.starts_with("http://")
        || u.starts_with("ssh://")
        || u.starts_with("git@");
    if !allowed_scheme {
        return Err(AppError::bad_request("Repository URL must start with https://, http://, ssh://, or git@"));
    }
    Ok(u.to_string())
}

pub fn validate_port(port: u16) -> AppResult<u16> {
    if port == 0 {
        return Err(AppError::bad_request("Port must be between 1 and 65535"));
    }
    Ok(port)
}

pub fn validate_env_key(key: &str) -> AppResult<String> {
    let k = key.trim();
    if k.is_empty() || k.len() > 128 {
        return Err(AppError::bad_request("Env key must be 1-128 characters"));
    }
    let bytes = k.as_bytes();
    if !(bytes[0].is_ascii_alphabetic() || bytes[0] == b'_') {
        return Err(AppError::bad_request("Env key must start with a letter or underscore"));
    }
    if !bytes.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_') {
        return Err(AppError::bad_request("Env key may only contain alphanumeric characters and underscores"));
    }
    Ok(k.to_string())
}

pub fn validate_relative_subpath(subpath: &str) -> AppResult<String> {
    let s = subpath.trim().replace('\\', "/");
    if s.is_empty() || s == "." || s == "./" {
        return Ok(".".to_string());
    }
    let stripped = s.strip_prefix("./").unwrap_or(&s);
    if stripped.starts_with('/') {
        return Err(AppError::bad_request("Subpath must be relative"));
    }
    for part in stripped.split('/') {
        if part == ".." || part.is_empty() {
            return Err(AppError::bad_request("Invalid relative subpath"));
        }
    }
    Ok(stripped.to_string())
}

pub fn validate_octal_mode(mode: &str) -> AppResult<u32> {
    let m = mode.trim();
    if m.len() < 3 || m.len() > 4 || !m.bytes().all(|b| matches!(b, b'0'..=b'7')) {
        return Err(AppError::bad_request("Permission mode must be 3 or 4 octal digits (e.g. 0755)"));
    }
    u32::from_str_radix(m, 8).map_err(|_| AppError::bad_request("Invalid octal permission"))
}

pub fn is_port_in_use(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_err()
        || std::net::TcpListener::bind(("0.0.0.0", port)).is_err()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_git_flag_injection() {
        assert!(validate_git_ref("--upload-pack=evil").is_err());
        assert!(validate_git_ref("main;id").is_err());
        assert!(validate_git_ref("v1.2.3").is_ok());
        assert!(validate_git_ref("feature/auth-v2").is_ok());
    }

    #[test]
    fn validates_domains_strictly() {
        assert!(validate_domain("api.lonecloud.id").is_ok());
        assert!(validate_domain("-evil.com").is_err());
        assert!(validate_domain("localhost").is_err());
        assert!(validate_domain("a..b.com").is_err());
    }

    #[test]
    fn validates_relative_subpath() {
        assert_eq!(validate_relative_subpath("./apps/api").unwrap(), "apps/api");
        assert!(validate_relative_subpath("../etc").is_err());
        assert!(validate_relative_subpath("/etc/passwd").is_err());
    }

    #[test]
    fn validates_pm2_section() {
        assert_eq!(validate_pm2_section("  Ainz Core ").unwrap(), "Ainz Core");
        assert_eq!(validate_pm2_section("").unwrap(), "");
        assert!(validate_pm2_section("-bad").is_err());
        assert!(validate_pm2_section("bad;cmd").is_err());
    }
}
