//! Shared constraints for imported filenames, independent of the host OS.

pub fn hidden_control(ch: char) -> bool {
    ch.is_control()
        || matches!(ch,'\u{ad}'|'\u{61c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')
}

pub fn portable_segment(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 255
        && !name.ends_with([' ', '.'])
        && !name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        && !name.chars().any(hidden_control)
        && !is_windows_reserved_stem(name.split('.').next().unwrap_or(""))
}

pub fn is_windows_reserved_stem(stem: &str) -> bool {
    let cleaned = stem.trim_end_matches([' ', '.']).to_ascii_uppercase();
    if matches!(
        cleaned.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) {
        return true;
    }
    if let Some(rest) = cleaned
        .strip_prefix("COM")
        .or_else(|| cleaned.strip_prefix("LPT"))
    {
        let mut chars = rest.chars();
        return matches!(chars.next(), Some('0'..='9' | '¹' | '²' | '³')) && chars.next().is_none();
    }
    false
}
