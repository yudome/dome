use crate::{Node, part::{Slot, el, part}};
use rune::{Player, PlayerState, SurfaceFit};
use std::{path::Path, sync::{Arc, Weak}, time::Duration};

const LOOK: Duration = Duration::from_millis(30);

pub struct Clip(Arc<Player>);

impl Clip {
    pub fn play(path: &Path, failed: impl FnOnce() + Send + 'static) -> Self {
        let player = Arc::new(Player::file(path));
        player.set_looping(true);
        player.play();
        let watched = Arc::downgrade(&player);
        std::thread::spawn(move || watch(&watched, failed));
        Self(player)
    }
}

fn watch(player: &Weak<Player>, failed: impl FnOnce()) {
    while let Some(p) = player.upgrade() {
        match p.state() {
            PlayerState::Failed(_) => return failed(),
            PlayerState::Playing => return,
            _ => {}
        }
        drop(p);
        std::thread::sleep(LOOK);
    }
}

pub struct Video { slot: Slot, player: Arc<Player> }
part!(Video);

impl Video {
    #[track_caller]
    pub fn new(clip: &Clip) -> Self { Self { slot: Slot::new("Video"), player: clip.0.clone() } }
}

impl<S> From<Video> for Node<S> {
    fn from(v: Video) -> Self { Node::new(v.slot.put(el().video(&*v.player, SurfaceFit::Fill).role("img"))) }
}
