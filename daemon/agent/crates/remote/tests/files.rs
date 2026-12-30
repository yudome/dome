mod bench;

use bench::Bench;
use dome_remote::{files, rights::{Right, Rights}};
use std::path::Path;

fn made(p: &Path, n: usize) -> Vec<u8> { let b: Vec<u8> = (0..n).map(|i| (i * 7 + i / 251) as u8).collect(); std::fs::write(p, &b).unwrap(); b }
fn names(d: &Path) -> Vec<String> { let mut v: Vec<_> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect(); v.sort(); v }

#[tokio::test]
async fn a_copy_goes_on_after_three_cuts_both_ways() {
    let mut b = Bench::new().await;
    let (there, here) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let all = made(&there.path().join("big.bin"), 30 << 20);
    let from = there.path().join("big.bin");
    for up in [false, true] {
        let app = b.with(Rights::none().with(Right::ReadFiles, true).with(Right::ChangeFiles, true)).await;
        let line = &app.line.as_ref().unwrap().0;
        let back = tempfile::tempdir().unwrap();
        let mut starts = vec![];
        for cut in 1..=4u64 {
            let (mut w, r) = line.open_bi().await.unwrap();
            let mut first = None;
            let mut tell = |at: u64, _: u64| { first.get_or_insert(at); anyhow::ensure!(cut == 4 || at < cut * (7 << 20), "cut"); Ok(()) };
            let done = if up { files::give(r, &mut w, &from, back.path().to_str().unwrap(), &mut tell).await.map(|_| ()) } else { files::fetch(r, &mut w, from.to_str().unwrap(), here.path(), &mut tell).await.map(|_| ()) };
            assert_eq!(done.is_ok(), cut == 4, "{done:?}");
            starts.push(first.unwrap());
            let _ = w.reset(1u32.into());
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        }
        assert!(starts.windows(2).all(|s| s[0] < s[1]), "each try goes on where the last one ended: {starts:?}");
        let at = if up { back.path() } else { here.path() };
        assert_eq!(names(at), ["big.bin"]);
        assert!(std::fs::read(at.join("big.bin")).unwrap() == all);
    }
}

#[tokio::test]
async fn nothing_is_overwritten_and_names_stay_in_the_folder() {
    let mut b = Bench::new().await;
    let (there, here) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    made(&here.path().join("a.txt"), 100);
    std::fs::write(there.path().join("a.txt"), "keep").unwrap();
    let app = b.with(Rights::all()).await;
    let line = &app.line.as_ref().unwrap().0;
    let (mut w, r) = line.open_bi().await.unwrap();
    let e = files::give(r, &mut w, &here.path().join("a.txt"), there.path().to_str().unwrap(), |_, _| Ok(())).await.unwrap_err();
    assert_eq!(e.to_string(), "a.txt is already there");
    assert_eq!(std::fs::read(there.path().join("a.txt")).unwrap(), b"keep");
    for name in ["../x", "", "..", "a/b"] { assert!(files::Taking::new(there.path(), files::Item { name: name.into(), size: 1, changed: 0 }).await.is_err(), "{name}") }
}

#[tokio::test]
async fn a_damaged_copy_is_thrown_away() {
    let d = tempfile::tempdir().unwrap();
    let t = files::Taking::new(d.path(), files::Item { name: "x".into(), size: 4, changed: 0 }).await.unwrap();
    let mut wrong = b"abcd".to_vec();
    wrong.extend([0; 32]);
    assert!(t.take(&mut &wrong[..], |_| Ok(())).await.unwrap_err().to_string().contains("damaged"));
    assert!(names(d.path()).is_empty());
}

#[tokio::test]
async fn files_need_their_rights() {
    let mut b = Bench::new().await;
    let d = tempfile::tempdir().unwrap();
    made(&d.path().join("a"), 10);
    for (rights, read, change) in [(Rights::all().with(Right::ReadFiles, false), false, true), (Rights::all().with(Right::ChangeFiles, false), true, false)] {
        let app = b.with(rights).await;
        let line = &app.line.as_ref().unwrap().0;
        let (into, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (mut w, r) = line.open_bi().await.unwrap();
        let got = files::fetch(r, &mut w, d.path().join("a").to_str().unwrap(), into.path(), |_, _| Ok(())).await;
        assert_eq!(got.map(|_| ()).map_err(|e| e.to_string()), if read { Ok(()) } else { Err(dome_remote::FORBIDDEN.into()) });
        let (mut w, r) = line.open_bi().await.unwrap();
        let gave = files::give(r, &mut w, &d.path().join("a"), to.path().to_str().unwrap(), |_, _| Ok(())).await;
        assert_eq!(gave.map_err(|e| e.to_string()), if change { Ok(()) } else { Err(dome_remote::FORBIDDEN.into()) });
        assert_eq!((names(into.path()).len(), names(to.path()).len()), (read as usize, change as usize));
    }
}

#[tokio::test]
async fn private_places_are_refused_both_ways() {
    let mut b = Bench::new().await;
    let (secret, here) = (tempfile::Builder::new().prefix("private").tempdir().unwrap(), tempfile::tempdir().unwrap());
    made(&secret.path().join("key"), 10);
    made(&here.path().join("a"), 10);
    let app = b.with(Rights::all()).await;
    let line = &app.line.as_ref().unwrap().0;
    let (mut w, r) = line.open_bi().await.unwrap();
    assert!(files::fetch(r, &mut w, secret.path().join("key").to_str().unwrap(), here.path(), |_, _| Ok(())).await.unwrap_err().to_string().contains("Protected"));
    let (mut w, r) = line.open_bi().await.unwrap();
    assert!(files::give(r, &mut w, &here.path().join("a"), secret.path().to_str().unwrap(), |_, _| Ok(())).await.unwrap_err().to_string().contains("Protected"));
    assert_eq!((names(secret.path()), names(here.path())), (vec!["key".into()], vec!["a".into()]));
}

fn most_memory() -> u64 { std::fs::read_to_string("/proc/self/status").unwrap().lines().find_map(|l| l.strip_prefix("VmHWM:")?.trim().strip_suffix(" kB")?.trim().parse().ok()).unwrap() }

async fn slowest(app: &mut bench::App, times: usize) -> (std::time::Duration, std::time::Duration) {
    let mut all = vec![];
    for _ in 0..times {
        let t = std::time::Instant::now();
        app.send(serde_json::json!({"ping": true})).await;
        while app.next().await.unwrap().get("pong").is_none() {}
        all.push(t.elapsed());
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    all.sort();
    (all[times / 2], all[times * 95 / 100])
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs DOME_BIG, a folder with 20 GB to spare"]
async fn ten_gigabytes_survive_three_cut_connections() {
    use std::io::Write;
    const SIZE: u64 = 10 << 30;
    let place = tempfile::tempdir_in(std::env::var("DOME_BIG").unwrap()).unwrap();
    let (from, here) = (place.path().join("big.bin"), place.path().join("here"));
    std::fs::create_dir(&here).unwrap();
    let mut f = std::fs::File::create(&from).unwrap();
    let mut block: Vec<u8> = (0..1usize << 20).map(|i| (i * 7 + i / 251) as u8).collect();
    for i in 0..SIZE >> 20 { block[..8].copy_from_slice(&i.to_le_bytes()); f.write_all(&block).unwrap() }
    f.sync_all().unwrap();
    let mut b = Bench::new().await;
    let only = Rights::none().with(Right::ReadFiles, true);
    let before = most_memory();
    let mut quiet = b.with(only).await;
    println!("answers without a copy: {:?}", slowest(&mut quiet, 40).await);
    drop(quiet);
    let began = std::time::Instant::now();
    for cut in 1..=4u64 {
        let mut app = b.with(only).await;
        let line = app.line.as_ref().unwrap().0.clone();
        let (source, to) = (from.clone(), here.clone());
        let copy = tokio::spawn(async move {
            let (mut w, r) = line.open_bi().await.unwrap();
            let end = line.clone();
            files::fetch(r, &mut w, source.to_str().unwrap(), &to, |at, _| { if cut < 4 && at >= cut * (SIZE / 4) { end.close(0u32.into(), b"cut") } Ok(()) }).await.map(|_| ())
        });
        if cut == 1 { println!("answers during it: {:?}", slowest(&mut app, 40).await) }
        assert_eq!(copy.await.unwrap().is_ok(), cut == 4, "try {cut}");
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    println!("copied in {:?}, memory {} MB before, {} MB at most", began.elapsed(), before / 1024, most_memory() / 1024);
    assert!(std::process::Command::new("cmp").arg(&from).arg(here.join("big.bin")).status().unwrap().success());
}

#[tokio::test]
async fn a_big_copy_waits_for_a_direct_line_and_a_small_one_does_not() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    let mut b = Bench::new().await;
    let there = tempfile::tempdir().unwrap();
    let all = made(&there.path().join("big.bin"), 30 << 20);
    let small = made(&there.path().join("small.bin"), 1 << 20);
    let app = b.with(Rights::all()).await;
    let line = &app.line.as_ref().unwrap().0;
    for up in [false, true] {
        let to = tempfile::tempdir().unwrap();
        let (direct, waited) = (AtomicBool::new(false), std::cell::RefCell::new(vec![]));
        let go = async |name: &str| {
            let at = std::cell::Cell::new(0);
            files::copy(line, up, there.path().join(name).to_str().unwrap(), to.path().to_str().unwrap(), || direct.load(SeqCst), |now| match now {
                Some((n, _)) => { if at.replace(n) < 12 << 20 && n >= 12 << 20 { direct.store(false, SeqCst) } }
                None => { waited.borrow_mut().push(at.get()); }
            }).await
        };
        go("small.bin").await.unwrap();
        assert!(waited.borrow().is_empty() && std::fs::read(to.path().join("small.bin")).unwrap() == small);
        let open = async { for n in 1..=2 { while waited.borrow().len() < n { tokio::time::sleep(std::time::Duration::from_millis(10)).await } direct.store(true, SeqCst) } };
        let (done, ()) = tokio::join!(go("big.bin"), open);
        done.unwrap();
        assert!(waited.borrow().len() == 2 && waited.borrow()[0] == 0 && waited.borrow()[1] >= 12 << 20, "{waited:?}");
        assert!(std::fs::read(to.path().join("big.bin")).unwrap() == all);
        assert_eq!(names(to.path()), ["big.bin", "small.bin"]);
    }
}

#[tokio::test]
async fn a_whole_folder_arrives_both_ways_and_nothing_leaves_it() {
    let mut b = Bench::new().await;
    let there = tempfile::tempdir().unwrap();
    let top = there.path().join("trip");
    std::fs::create_dir_all(top.join("day 1/raw")).unwrap();
    std::fs::create_dir_all(top.join("empty")).unwrap();
    let (one, two) = (made(&top.join("notes.txt"), 100), made(&top.join("day 1/raw/a.bin"), 3 << 20));
    std::os::unix::fs::symlink("/etc/passwd", top.join("link")).unwrap();
    std::os::unix::fs::symlink("/etc", top.join("day 1/etc")).unwrap();
    let app = b.with(Rights::none().with(Right::ReadFiles, true).with(Right::ChangeFiles, true)).await;
    let line = &app.line.as_ref().unwrap().0;
    for up in [false, true] {
        let to = tempfile::tempdir().unwrap();
        let mut last = (0, 0);
        let go = async |tell: &mut dyn FnMut(Option<(u64, u64)>)| files::copy_folder(line, up, top.to_str().unwrap(), to.path().to_str().unwrap(), || true, tell).await;
        let kept = go(&mut |now| if let Some(n) = now { assert!(n.0 >= last.0 && n.0 <= n.1); last = n }).await.unwrap();
        assert_eq!((kept, last), (0, (100 + (3 << 20), 100 + (3 << 20))));
        let got = to.path().join("trip");
        assert_eq!(names(&got), ["day 1", "empty", "notes.txt"]);
        assert_eq!(names(&got.join("day 1")), ["raw"]);
        assert!(std::fs::read(got.join("notes.txt")).unwrap() == one && std::fs::read(got.join("day 1/raw/a.bin")).unwrap() == two);
        std::fs::remove_file(got.join("day 1/raw/a.bin")).unwrap();
        std::fs::write(got.join("notes.txt"), "mine").unwrap();
        assert_eq!(go(&mut |_| {}).await.unwrap(), 1, "what is there stays and is counted");
        assert!(std::fs::read(got.join("notes.txt")).unwrap() == b"mine" && std::fs::read(got.join("day 1/raw/a.bin")).unwrap() == two);
        std::fs::remove_dir_all(got.join("day 1")).unwrap();
        let away = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(away.path(), got.join("day 1")).unwrap();
        if !up { assert!(go(&mut |_| {}).await.is_err()); assert!(names(away.path()).is_empty(), "a link in the way is not followed") }
    }
    let app = b.with(Rights::none().with(Right::ReadFiles, true)).await;
    let line = &app.line.as_ref().unwrap().0;
    let to = tempfile::tempdir().unwrap();
    assert!(files::copy_folder(line, true, top.to_str().unwrap(), to.path().to_str().unwrap(), || true, |_| {}).await.is_err());
    assert!(names(to.path()).is_empty(), "a folder is a change too");
}
