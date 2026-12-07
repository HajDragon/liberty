//! Edit a .env file and leave everything that was not asked for exactly as it was.

pub struct Entry {
    pub key: String,
    /// "# KEY=value": not active, but the natural place to put the key.
    commented: bool,
    /// Byte offsets of the line and of the value (quotes included).
    line: usize,
    start: usize,
    end: usize,
}

fn entries(text: &str) -> Vec<Entry> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let eol = text[at..].find('\n').map_or(text.len(), |i| at + i);
        let line = &text[at..eol];
        let mut next = eol + 1;
        let mut rest = line.trim_start();
        let commented = rest.starts_with('#');
        if commented {
            rest = rest.trim_start_matches('#').trim_start();
        }
        rest = rest.strip_prefix("export ").map_or(rest, str::trim_start);
        let key_len = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.')).unwrap_or(rest.len());
        let (key, after) = rest.split_at(key_len);
        if let Some(value) = after.trim_start().strip_prefix('=').filter(|_| !key.is_empty()) {
            let value = value.trim_start_matches([' ', '\t']);
            let start = at + (value.as_ptr() as usize - line.as_ptr() as usize);
            let end = match value.chars().next() {
                // A quoted value may run over several lines; those are not keys.
                Some(q @ ('"' | '\'')) if !commented => closing(&text[start..], q).map_or(eol, |n| start + n),
                Some('#') => start,
                _ => {
                    let bare = value.trim_end_matches('\r');
                    let cut = bare.find(" #").or_else(|| bare.find("\t#")).unwrap_or(bare.len());
                    start + bare[..cut].trim_end().len()
                }
            };
            next = text[end..].find('\n').map_or(text.len(), |i| end + i + 1);
            found.push(Entry { key: key.to_string(), commented, line: at, start, end });
        }
        at = next;
    }
    found
}

/// Length of a quoted value, up to and including the closing quote.
fn closing(text: &str, quote: char) -> Option<usize> {
    let mut escaped = false;
    for (i, c) in text.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if c == '\\' && quote == '"' {
            escaped = true;
        } else if c == quote {
            return Some(i + 1);
        }
    }
    None
}

fn decode(raw: &str) -> String {
    if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
        return raw[1..raw.len() - 1].to_string();
    }
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        let mut out = String::new();
        let mut chars = raw[1..raw.len() - 1].chars();
        while let Some(c) = chars.next() {
            match (c, c == '\\') {
                (_, true) => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some(other @ ('\\' | '"' | '$')) => out.push(other),
                    Some(other) => out.extend(['\\', other]),
                    None => out.push('\\'),
                },
                _ => out.push(c),
            }
        }
        return out;
    }
    raw.to_string()
}

fn encode(value: &str) -> String {
    if value.chars().all(|c| c.is_ascii_alphanumeric() || "_-./:@,+=?".contains(c)) {
        value.to_string()
    } else if !value.contains(['\'', '\n', '\r']) {
        // Single quotes are literal: no escapes, no ${VAR} expansion.
        format!("'{value}'")
    } else {
        let escaped = value.replace('\\', "\\\\").replace('"', "\\\"").replace('$', "\\$");
        format!("\"{}\"", escaped.replace('\r', "").replace('\n', "\\n"))
    }
}

pub fn get(text: &str, key: &str) -> Option<String> {
    entries(text)
        .iter()
        .rev()
        .find(|e| !e.commented && e.key == key)
        .map(|e| decode(&text[e.start..e.end]))
}

pub fn keys(text: &str) -> Vec<String> {
    entries(text).into_iter().filter(|e| !e.commented).map(|e| e.key).collect()
}

/// `None` comments the key out.
pub fn set(text: &str, key: &str, value: Option<&str>) -> String {
    let mut out = text.to_string();
    let all = entries(text);
    let live: Vec<&Entry> = all.iter().filter(|e| !e.commented && e.key == key).collect();
    let Some(value) = value else {
        for e in live.iter().rev() {
            let commented: String = text[e.line..e.end].split_inclusive('\n').map(|l| format!("# {l}")).collect();
            out.replace_range(e.line..e.end, &commented);
        }
        return out;
    };
    let encoded = encode(value);
    if !live.is_empty() {
        // Every occurrence, last first so the earlier offsets stay valid.
        for e in live.iter().rev() {
            let gap = if text[e.end..].starts_with('#') { " " } else { "" };
            out.replace_range(e.start..e.end, &format!("{encoded}{gap}"));
        }
    } else if let Some(e) = all.iter().find(|e| e.key == key) {
        out.replace_range(e.line..e.end, &format!("{key}={encoded}"));
    } else {
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        if !out.is_empty() && !out.ends_with('\n') {
            out += newline;
        }
        out += &format!("{key}={encoded}{newline}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "# App\r\nAPP_NAME=\"My # Shop\"\r\nexport APP_URL=http://localhost # dev\r\nKEY=\"-----BEGIN\r\nDB_HOST=not-a-key\r\n-----END\"\r\n\r\n# DB_HOST=127.0.0.1\r\nMAIL_FROM=\"${APP_NAME}\"\r\nDUP=1\r\nDUP=2\r\nEMPTY=\r\n";

    #[test]
    fn reads_quotes_comments_and_multiline_values() {
        assert_eq!(get(FILE, "APP_NAME").unwrap(), "My # Shop");
        assert_eq!(get(FILE, "APP_URL").unwrap(), "http://localhost");
        assert_eq!(get(FILE, "DB_HOST"), None);
        assert_eq!(get(FILE, "DUP").unwrap(), "2");
        assert_eq!(get(FILE, "EMPTY").unwrap(), "");
        assert_eq!(get(FILE, "MAIL_FROM").unwrap(), "${APP_NAME}");
        assert!(!keys(FILE).contains(&"DB_HOST".to_string()));
    }

    #[test]
    fn changes_only_the_value() {
        let out = set(FILE, "APP_URL", Some("https://shop.test"));
        assert_eq!(out, FILE.replace("http://localhost", "https://shop.test"));
        let out = set(FILE, "DUP", Some("3"));
        assert_eq!(out, FILE.replace("DUP=1", "DUP=3").replace("DUP=2", "DUP=3"));
        // A commented key is filled in where it stands.
        let out = set(FILE, "DB_HOST", Some("localhost"));
        assert_eq!(out, FILE.replace("# DB_HOST=127.0.0.1", "DB_HOST=localhost"));
        let out = set(FILE, "NEW", Some("1"));
        assert_eq!(out, format!("{FILE}NEW=1\r\n"));
        assert_eq!(set("A=1", "B", Some("2")), "A=1\nB=2\n");
        assert_eq!(set("A= # why\n", "A", Some("2")), "A= 2 # why\n");
        assert_eq!(set("A=1\nB=2\n", "A", None), "# A=1\nB=2\n");
    }

    #[test]
    fn what_is_written_reads_back() {
        for value in ["", "plain-1.2", "has space", "p#ss$word", "it's \"x\" $y \\z", "a\\b"] {
            let out = set("P=old\n", "P", Some(value));
            assert_eq!(get(&out, "P").unwrap(), value, "{out}");
        }
    }
}
