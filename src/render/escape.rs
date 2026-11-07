//! HTML escaping and entity decoding.

const fn escape_table() -> [u8; 256] {
    let mut t = [0u8; 256];
    t[b'&' as usize] = 1;
    t[b'<' as usize] = 2;
    t[b'>' as usize] = 3;
    t[b'"' as usize] = 4;
    t[b'\'' as usize] = 5;
    t
}

pub(crate) static ESCAPE: [u8; 256] = escape_table();
pub(crate) const ESCAPES: [&str; 6] = ["", "&amp;", "&lt;", "&gt;", "&quot;", "&#x27;"];

pub fn escape_into(out: &mut String, s: &str) {
    let bytes = s.as_bytes();
    let mut last = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let k = ESCAPE[b as usize];
        if k == 0 {
            continue;
        }
        out.push_str(&s[last..i]);
        out.push_str(ESCAPES[k as usize]);
        last = i + 1;
    }
    out.push_str(&s[last..]);
}

pub(crate) fn decode_entity(name: &str) -> Option<char> {
    if let Some(num) = name.strip_prefix('#') {
        let code = if let Some(hex) = num.strip_prefix(['x', 'X']) {
            if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            u32::from_str_radix(hex, 16).ok()?
        } else {
            if num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            num.parse::<u32>().ok()?
        };
        if code == 0 {
            return None;
        }
        return char::from_u32(code);
    }
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{a0}'),
        _ => None,
    }
}

pub(crate) fn decode_entities(s: &str) -> String {
    let mut r = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        r.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let semi = after.bytes().take(33).position(|b| b == b';');
        match semi.and_then(|p| decode_entity(&after[..p]).map(|c| (p, c))) {
            Some((p, c)) => {
                r.push(c);
                rest = &after[p + 1..];
            }
            None => {
                r.push('&');
                rest = after;
            }
        }
    }
    r.push_str(rest);
    r
}
