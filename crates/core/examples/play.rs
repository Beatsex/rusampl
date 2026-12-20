//! Hörtest auf echter Hardware: `cargo run -p rusampl-core --example play -- <datei>`
use rusampl_core::engine::{Player, Trim};
use std::time::Duration;

fn main() {
    let path = std::env::args().nth(1).expect("Pfad zur Audiodatei");
    let p = Player::with_idle(Duration::from_secs(2));
    p.play(path.clone().into(), Trim::default());
    std::thread::sleep(Duration::from_secs(3));
    p.play(path.into(), Trim { start: 0.0, end: 0.5, gain: 0.5 }); // zweites Abspielen bricht das erste ab
    std::thread::sleep(Duration::from_secs(6)); // >2 s Stille: Device wird freigegeben
    p.play(std::env::args().nth(1).unwrap().into(), Trim::default()); // öffnet das Device neu
    std::thread::sleep(Duration::from_secs(3));
}
