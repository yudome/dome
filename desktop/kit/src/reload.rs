use crate::{BASE, Remote, Source, theme};
use rune_fs_watch::{RecursiveMode, Watcher};
use std::{path::Path, sync::mpsc::channel, thread, time::Duration};

const QUIET: Duration = Duration::from_millis(60);

fn counts(path: &Path) -> bool { path.extension().is_some_and(|e| e == "toml" || e == "svg" || e == "wgsl") }

pub(crate) fn watch<S: 'static>(remote: Remote<S>, own: Option<&'static Source>) {
    let (tell, news) = channel();
    let mut watcher = match Watcher::new(move |event: rune_fs_watch::Result<rune_fs_watch::WatchEvent>| if event.is_ok_and(|e| e.need_rescan() || e.paths.iter().any(|p| counts(p))) { let _ = tell.send(()); }) {
        Ok(w) => w,
        Err(e) => return eprintln!("theme changes are not followed: {e:?}"),
    };
    let folders = [Some(&BASE), own].into_iter().flatten().filter_map(|s| Path::new(s.path).parent()).filter(|d| d.is_dir());
    for dir in folders { if let Err(e) = watcher.watch(dir, RecursiveMode::Recursive) { eprintln!("{}: {e:?}", dir.display()) } }
    thread::spawn(move || {
        let _watcher = watcher;
        while news.recv().is_ok() {
            while news.recv_timeout(QUIET).is_ok() {}
            remote.change(move |_, _| match theme::refresh(own) { Ok(()) => eprintln!("theme reloaded"), Err(e) => eprintln!("the old theme stays: {e}") });
        }
    });
}
