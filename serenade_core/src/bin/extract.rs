//! Command-line: extract a guitar-tab note model from a PDF.
//!
//!   extract <song.pdf> [out.json]
//!
//! Writes the parsed `Song` as JSON (the same format the app opens via
//! "Open song file").  If `out.json` is omitted, the JSON is printed to stdout.

use std::path::Path;

use serenade_tutor::extract;

fn main() -> Result<(), anyhow::Error> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: extract <song.pdf> [out.json]");
        std::process::exit(2);
    }
    let path = Path::new(&args[1]);
    let song = extract::extract_from_file(path)?;
    let json = serde_json::to_string_pretty(&song)?;

    if let Some(out) = args.get(2) {
        std::fs::write(out, &json)?;
        println!(
            "wrote {} ({} measures, {} events)",
            out,
            song.measures.len(),
            song.measures.iter().map(|m| m.events.len()).sum::<usize>()
        );
    } else {
        println!("{}", json);
    }
    Ok(())
}
