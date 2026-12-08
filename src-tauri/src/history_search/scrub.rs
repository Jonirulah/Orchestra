//! Removes secrets and e-mail addresses from transcript text BEFORE it is indexed (the index never holds them).
//!
//! Multi-line version of the rules in `mcp_manager` (`looks_like_token`): the text is split into words at
//! whitespace and JSON/shell punctuation; separators are kept so the text still reads the same. A word is masked when
//! - it looks like a key by itself (known prefixes `sk-`, `ghp_`, `AKIA`, `eyJ`… or a long letters+digits block),
//!   except UUIDs and git hashes (session ids and commits are useful to find);
//! - it is the value of a secret-looking name: `API_KEY=…`, `"token": "…"`, `--password …`, `Bearer …`;
//! - it is an e-mail address (`•••@•••`);
//! - it is a URL with a password or a secret-looking query parameter.
//!
//! Private key blocks (`-----BEGIN … PRIVATE KEY-----` … `-----END …-----`) are removed whole.

use crate::mcp_manager::{looks_like_token, mask_url, MASK};

const EMAIL_MASK: &str = "•••@•••";

/// Characters that split words (they are kept in the output).
fn is_sep(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | '|')
}

/// Name of a setting whose value is a secret (`api_key`, `GITHUB_TOKEN`, `--password`, `client_secret`…).
fn secret_name(k: &str) -> bool {
    let l = k.trim_start_matches('-').to_ascii_lowercase();
    if l.is_empty() || l.len() > 64 || l.contains(['/', '\\', ' ']) {
        return false;
    }
    ["token", "secret", "passw", "pwd", "apikey", "api_key", "api-key", "credential", "cookie", "authorization", "private_key", "access_key"]
        .iter()
        .any(|w| l.contains(w))
        || l.ends_with("_key")
        || l.ends_with("-key")
}

fn is_uuid(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.len() == 5
        && [8, 4, 4, 4, 12].iter().zip(&parts).all(|(n, p)| p.len() == *n && p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Commit hash or UUID: kept (looks like a token but is useful and not secret).
fn harmless_id(s: &str) -> bool {
    is_uuid(s) || ((7..=40).contains(&s.len()) && s.chars().all(|c| c.is_ascii_hexdigit()))
}

fn is_email(s: &str) -> bool {
    let Some((local, domain)) = s.split_once('@') else { return false };
    let domain = domain.trim_end_matches(['.', ':']);
    !local.is_empty()
        && local.len() <= 64
        && local.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-'))
        && domain.contains('.')
        && domain.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
        && domain.rsplit('.').next().is_some_and(|tld| tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()))
}

fn tokenish(s: &str) -> bool {
    looks_like_token(s) && !harmless_id(s)
}

/// URL with a password, or with a secret-looking query parameter.
fn secret_url(w: &str) -> Option<String> {
    let lower = w.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://") || lower.contains("://")) {
        return None;
    }
    let after = &w[w.find("://")? + 3..];
    let auth_end = after.find('/').unwrap_or(after.len());
    let has_pass = after[..auth_end].contains('@');
    let has_secret_q = w
        .split_once('?')
        .is_some_and(|(_, q)| q.split('&').any(|p| p.split_once('=').is_some_and(|(k, v)| (secret_name(k) || tokenish(v)) && !v.is_empty())));
    if has_pass || has_secret_q {
        Some(mask_url(w))
    } else {
        None
    }
}

#[derive(Default)]
struct St {
    /// The previous word asked to mask this one (`Bearer`, `--token`, `"api_key": `…).
    pending: bool,
    /// The previous word is a secret name (`"token"` followed by `:`).
    last_secret: bool,
}

/// One word (no separators inside).
fn scrub_word(w: &str, st: &mut St) -> String {
    let last_secret = std::mem::replace(&mut st.last_secret, false);
    let pending = &mut st.pending;
    if *pending {
        // `Authorization: Bearer <token>`: the scheme stays, the token after it goes.
        if w.eq_ignore_ascii_case("bearer") || w.eq_ignore_ascii_case("basic") {
            return w.to_string();
        }
        *pending = false;
        if !matches!(w, ":" | "=" | "true" | "false" | "null") && !w.starts_with('-') {
            return MASK.to_string();
        }
    }
    if w == ":" || w == "=" {
        *pending = last_secret;
        return w.to_string();
    }
    if w.eq_ignore_ascii_case("bearer") || w.eq_ignore_ascii_case("basic") {
        *pending = true;
        return w.to_string();
    }
    if let Some(u) = secret_url(w) {
        return u;
    }
    // `name:` / `name=` followed by the value in the next word.
    if let Some(k) = w.strip_suffix(':').or_else(|| w.strip_suffix('=')) {
        if secret_name(k) {
            *pending = true;
        }
        return w.to_string();
    }
    // `--password value` (flag without value).
    if w.starts_with('-') && !w.contains('=') && secret_name(w) {
        *pending = true;
        return w.to_string();
    }
    // `name=value` / `name:value`.
    for sep in ['=', ':'] {
        if let Some((k, v)) = w.split_once(sep) {
            if !v.is_empty() && !v.starts_with("//") && !v.starts_with('\\') && (secret_name(k) || tokenish(v)) {
                return format!("{k}{sep}{MASK}");
            }
        }
    }
    if is_email(w) {
        return EMAIL_MASK.to_string();
    }
    // `user@example.com:path` (scp-style) or `mailto:user@x.org`.
    if let Some(at) = w.find('@') {
        let start = w[..at].rfind([':', '/', '=']).map(|i| i + 1).unwrap_or(0);
        let end = w[at..].find([':', '/', '?']).map(|i| at + i).unwrap_or(w.len());
        if start < at && is_email(&w[start..end]) {
            return format!("{}{EMAIL_MASK}{}", &w[..start], &w[end..]);
        }
    }
    if tokenish(w) {
        return MASK.to_string();
    }
    st.last_secret = secret_name(w);
    // Trailing punctuation (`sk-…abc.`): check the core too.
    let core = w.trim_end_matches(['.', ':', '!', '?']);
    if core.len() != w.len() && tokenish(core) {
        return format!("{MASK}{}", &w[core.len()..]);
    }
    w.to_string()
}

/// Removes `-----BEGIN … PRIVATE KEY-----` blocks (to their END line, or to the end of the text).
fn drop_private_keys(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains("PRIVATE KEY") {
        return s.into();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(b) = rest.find("-----BEGIN") {
        let head = &rest[b..];
        let line_end = head.find('\n').unwrap_or(head.len());
        if !head[..line_end].contains("PRIVATE KEY") {
            out.push_str(&rest[..b + 10]);
            rest = &rest[b + 10..];
            continue;
        }
        out.push_str(&rest[..b]);
        out.push_str("[private key removed]");
        let tail = &head[10..];
        rest = match tail.find("-----END") {
            Some(e) => {
                let after = &tail[e + 8..];
                match after.find("-----") {
                    Some(x) => &after[x + 5..],
                    None => "",
                }
            }
            None => "",
        };
    }
    out.push_str(rest);
    out.into()
}

/// Text without keys, tokens or e-mail addresses.
pub fn scrub(text: &str) -> String {
    let text = drop_private_keys(text);
    let mut out = String::with_capacity(text.len());
    let mut st = St::default();
    let mut word_start: Option<usize> = None;
    for (i, c) in text.char_indices() {
        if is_sep(c) {
            if let Some(s) = word_start.take() {
                out.push_str(&scrub_word(&text[s..i], &mut st));
            }
            out.push(c);
        } else if word_start.is_none() {
            word_start = Some(i);
        }
    }
    if let Some(s) = word_start {
        out.push_str(&scrub_word(&text[s..], &mut st));
    }
    out
}
