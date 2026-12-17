mod common;

use lupa_eyes::{cosine, EmbedModel, EmbedPaths, Embedder, Ep};

const ICONS: &[(&str, &str)] = &[
    ("edit-delete", "delete"),
    ("edit-cut", "cut"),
    ("edit-paste", "paste"),
    ("system-search", "search"),
    ("document-print", "print"),
    ("list-add", "add"),
    ("dialog-warning", "warning"),
    ("emblem-important", "important"),
    ("media-playback-start", "play"),
    ("media-playback-pause", "pause"),
    ("media-playback-stop", "stop"),
    ("emblem-downloads", "downloads"),
    ("emblem-photos", "photos"),
    ("insert-link", "link"),
    ("insert-text", "text"),
    ("mail-reply-sender", "reply"),
    ("mail-unread", "unread"),
    ("network-vpn", "vpn"),
    ("network-wired", "wired"),
    ("network-wireless", "wireless"),
    ("audio-volume-high", "volume"),
    ("battery-full", "battery"),
    ("camera-photo", "camera"),
    ("go-up", "up"),
    ("go-down", "down"),
    ("go-home", "home"),
    ("format-text-italic", "italic"),
    ("help-faq", "faq"),
    ("dialog-password", "password"),
    ("help-contents", "help"),
    ("emblem-favorite", "favorite"),
    ("edit-copy", "copy"),
];

#[test]
fn icon_top1_accuracy() {
    let ep = Ep::from_env();
    let model = EmbedModel::from_env();
    let dir = "/usr/share/icons/AdwaitaLegacy/48x48/legacy";
    let mut names = Vec::new();
    let mut words = Vec::new();
    let mut crops = Vec::new();
    for &(name, word) in ICONS {
        let path = format!("{dir}/{name}.png");
        if !std::path::Path::new(&path).exists() {
            continue;
        }
        names.push(name);
        words.push(word);
        crops.push(common::load_png_composited(&path, [246, 245, 244, 255]));
    }
    let mut emb = Embedder::new(&EmbedPaths::for_model(model), ep).unwrap();
    let texts = emb.text(&words).unwrap();
    let images = emb.image(&crops).unwrap();
    let ranked = emb.icon_for_word("delete", &crops[..4]).unwrap();
    assert_eq!(ranked[0].0, 0);
    let mut hit = 0usize;
    for (i, word) in words.iter().enumerate() {
        let mut best = (0usize, f32::NEG_INFINITY);
        for (j, img) in images.iter().enumerate() {
            let s = cosine(&texts[i], img);
            if s > best.1 {
                best = (j, s);
            }
        }
        let ok = best.0 == i;
        if ok {
            hit += 1;
        } else {
            println!(
                "miss {word} ({}) -> {} ({}) cos={:.3}",
                names[i], names[best.0], words[best.0], best.1
            );
        }
    }
    let acc = hit as f32 / words.len() as f32;
    println!(
        "model={} ep={} icons={} top1={:.3} ({}/{})",
        emb.model(),
        emb.ep(),
        words.len(),
        acc,
        hit,
        words.len()
    );
    assert!(words.len() >= 30);
    assert!(acc >= 0.70, "top1 {acc}");
}
