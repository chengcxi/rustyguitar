//! Load a song JSON and print a summary (used to verify the Open-JSON path).

use serenade_tutor::model::Song;

fn main() -> Result<(), anyhow::Error> {
    let path = std::env::args().nth(1).expect("usage: checkjson <song.json>");
    let json = std::fs::read_to_string(&path)?;
    let song = Song::from_json(&json)?;
    let events: usize = song.measures.iter().map(|m| m.events.len()).sum();
    println!(
        "{} by {} — {} measures, {} events, {} beats, {}",
        song.title, song.composer, song.measures.len(), events,
        song.total_beats(), song.time_signature
    );
    // show the opening beat
    if let Some(m) = song.measures.first() {
        if let Some(e) = m.events.first() {
            println!("first event: {} (target midi {})", e.howto, e.target_pitch());
        }
    }
    Ok(())
}
