use std::{io::{BufRead, BufReader, Read, Write}, os::unix::net::{UnixListener, UnixStream}, path::Path, time::Duration};

const LONGEST: u64 = 4096;

pub fn pass_on(at: &Path, link: &str, token: &str) -> bool {
    UnixStream::connect(at).and_then(|mut s| writeln!(s, "{link}\n{token}")).is_ok()
}

pub fn listen(at: &Path, heard: impl Fn(String, String) + Send + 'static) {
    let _ = std::fs::remove_file(at);
    let Ok(door) = UnixListener::bind(at) else { return };
    std::thread::spawn(move || for s in door.incoming().flatten() {
        let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
        let mut lines = BufReader::new(s.take(LONGEST)).lines().map_while(Result::ok);
        if let (Some(link), Some(token)) = (lines.next(), lines.next()) { heard(link, token) }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_start_hands_its_link_to_the_first() {
        let d = tempfile::tempdir().unwrap();
        let at = d.path().join("app.sock");
        assert!(!pass_on(&at, "dome://a", ""), "nobody is there");
        std::fs::write(&at, "").unwrap();
        assert!(!pass_on(&at, "dome://a", ""), "a leftover is nobody");
        let (tx, rx) = std::sync::mpsc::channel();
        listen(&at, move |link, token| tx.send((link, token)).unwrap());
        assert!(pass_on(&at, "dome://a/b", "t1") && pass_on(&at, "", ""));
        let next = || rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!([next(), next()], [("dome://a/b".into(), "t1".into()), (String::new(), String::new())]);
    }
}
