use std::{ffi::{CStr, CString}, mem::MaybeUninit, time::{Duration, SystemTime, UNIX_EPOCH}};

const SHORT: [(&str, &str); 24] = [("dddd", "%A"), ("ddd", "%a"), ("dd", "%d"), ("d", "%-d"), ("MMMM", "%B"), ("MMM", "%b"), ("MM", "%m"), ("M", "%-m"), ("yyyy", "%Y"), ("yy", "%y"), ("HH", "%H"), ("H", "%-H"), ("mm", "%M"), ("m", "%-M"), ("ss", "%S"), ("s", "%-S"), ("AP", "%p"), ("A", "%p"), ("ap", "%P"), ("a", "%P"), ("hh", "%H"), ("h", "%-H"), ("t", "%Z"), ("%", "%%")];

fn halves(format: &str) -> bool { format.split('\'').step_by(2).any(|part| part.contains(['a', 'A'])) }

fn translated(format: &str, half: bool) -> String {
    let (mut out, mut rest, mut quoted) = (String::new(), format, false);
    while let Some(c) = rest.chars().next() {
        if c == '\'' { quoted = !quoted; rest = &rest[1..]; continue }
        if !quoted && let Some((word, code)) = SHORT.iter().find(|(word, _)| rest.starts_with(word)) {
            out.push_str(match *word { "hh" if half => "%I", "h" if half => "%-I", _ => code });
            rest = &rest[word.len()..];
            continue
        }
        if c == '%' { out.push('%') }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

fn written(format: &str, at: i64) -> String {
    let Ok(format) = CString::new(format) else { return String::new() };
    let mut parts = MaybeUninit::<libc::tm>::uninit();
    let mut room = [0; 256];
    #[allow(unsafe_code)]
    unsafe {
        if libc::localtime_r(&at, parts.as_mut_ptr()).is_null() || libc::strftime(room.as_mut_ptr(), room.len(), format.as_ptr(), parts.as_ptr()) == 0 { return String::new() }
        CStr::from_ptr(room.as_ptr()).to_string_lossy().into_owned()
    }
}

fn now() -> Duration { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default() }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Face { pub hour: String, pub minute: String, pub day: String }

pub fn face(s: &crate::data::Settings) -> Face {
    let at = now().as_secs() as i64;
    let half = halves(&s.lock_meridiem_format) || halves(&s.lock_hour_format);
    let day = |f: &str| written(&translated(f, false), at).to_uppercase();
    Face { hour: written(&translated(&s.lock_hour_format, half), at), minute: written(&translated(&s.lock_minute_format, false), at), day: format!("{} {}", day(&s.lock_weekday_format), day(&s.lock_month_format)) }
}

pub fn rest(s: &crate::data::Settings) -> Duration {
    let every = if s.lock_hour_format.contains('s') || s.lock_minute_format.contains('s') { 1000 } else { 60_000 };
    Duration::from_millis(every - now().as_millis() as u64 % every + 5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_read_like_the_settings_write_them() {
        assert_eq!(translated("hh", true), "%I");
        assert_eq!(translated("h:mm AP", halves("h:mm AP")), "%-I:%M %p");
        assert_eq!(translated("ddd d MMMM 'at' HH", false), "%a %-d %B at %H");
        assert_eq!(translated("100%", false), "100%%");
        assert_eq!(written(&translated("yyyy-MM", false), 86_400 * 40), "1970-02");
    }
}
