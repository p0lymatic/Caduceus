//! Display-only filesystem path formatting that collapses home prefixes to `~`.

fn is_win_drive_root(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() == 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/'
}

fn is_win_drive_prefix(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// Normalize path separators to `/`, collapse repeated slashes (preserving a
/// leading UNC `//` prefix), and trim trailing slashes except `/` or `C:/`.
pub fn normalize_display_path(raw: &str) -> String {
    let normalized = raw.trim().replace('\\', "/");
    if normalized.is_empty() {
        return String::new();
    }
    let (prefix, rest) = if let Some(stripped) = normalized.strip_prefix("//") {
        ("//", stripped)
    } else {
        ("", normalized.as_str())
    };
    let mut collapsed = String::with_capacity(normalized.len());
    collapsed.push_str(prefix);
    let mut prev_slash = false;
    for ch in rest.chars() {
        if ch == '/' {
            if !prev_slash {
                collapsed.push('/');
            }
            prev_slash = true;
        } else {
            collapsed.push(ch);
            prev_slash = false;
        }
    }
    while collapsed.len() > 1 && collapsed.ends_with('/') && !is_win_drive_root(&collapsed) {
        collapsed.pop();
    }
    collapsed
}

fn inferred_home_prefix(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').collect();
    // macOS `/Users/<name>` or Linux `/home/<name>`
    if parts.len() >= 3
        && parts[0].is_empty()
        && matches!(parts[1], "Users" | "home")
        && !parts[2].is_empty()
    {
        return Some(format!("/{}/{}", parts[1], parts[2]));
    }
    // Windows `<Drive>:/Users/<name>`
    if parts.len() >= 3
        && is_win_drive_prefix(parts[0])
        && parts[0].len() == 2
        && parts[1].eq_ignore_ascii_case("Users")
        && !parts[2].is_empty()
    {
        return Some(format!("{}/{}/{}", parts[0], parts[1], parts[2]));
    }
    None
}

fn segments_match(a: &str, b: &str, case_insensitive: bool) -> bool {
    if case_insensitive {
        a.to_lowercase() == b.to_lowercase()
    } else {
        a == b
    }
}

/// Format a filesystem path for UI display by collapsing an explicit or
/// inferred home directory prefix to `~`.
pub fn display_path(raw: &str, home: Option<&str>) -> String {
    let path = normalize_display_path(raw);
    if path.is_empty() || path == "~" || path.starts_with("~/") {
        return path;
    }
    let explicit_home = home
        .map(normalize_display_path)
        .map(|h| h.trim_end_matches('/').to_string())
        .filter(|h| !h.is_empty());
    let (home_prefix, explicit) = match explicit_home {
        Some(h) => (h, true),
        None => match inferred_home_prefix(&path) {
            Some(h) => (h, false),
            None => return path,
        },
    };
    let case_insensitive =
        !explicit || is_win_drive_prefix(&home_prefix) || home_prefix.starts_with("/Users/");
    let path_parts: Vec<&str> = path.split('/').collect();
    let home_parts: Vec<&str> = home_prefix.split('/').collect();
    if path_parts.len() < home_parts.len() {
        return path;
    }
    let matched = home_parts
        .iter()
        .zip(path_parts.iter())
        .all(|(h, p)| segments_match(h, p, case_insensitive));
    if !matched {
        return path;
    }
    if path_parts.len() == home_parts.len() {
        "~".to_string()
    } else {
        format!("~/{}", path_parts[home_parts.len()..].join("/"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapses_inferred_and_explicit_home_prefixes() {
        assert_eq!(
            display_path("/home/alice/projects/caduceus", None),
            "~/projects/caduceus"
        );
        assert_eq!(display_path("/home/alice", None), "~");
        assert_eq!(display_path("/home", None), "/home");
        assert_eq!(display_path("/Users", None), "/Users");
        assert_eq!(display_path("/Users/Bob/src/", None), "~/src");
        assert_eq!(display_path(r"C:\Users\Bob\repo\", None), "~/repo");
        assert_eq!(display_path("/var/log/syslog", None), "/var/log/syslog");
        assert_eq!(display_path("relative/dir", None), "relative/dir");
        assert_eq!(display_path("~/already", None), "~/already");
        assert_eq!(
            display_path("//server/share//sub/", None),
            "//server/share/sub"
        );
        assert_eq!(
            display_path("/srv/custom/app", Some("/srv/custom")),
            "~/app"
        );
        assert_eq!(
            display_path("/SRV/custom/app", Some("/srv/custom")),
            "/SRV/custom/app"
        );
        assert_eq!(display_path("/home/Иван/код", None), "~/код");
    }
}
