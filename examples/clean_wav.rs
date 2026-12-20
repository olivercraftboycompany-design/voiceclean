//! cargo run --release --example clean_wav -- in.wav out.wav
use voiceclean::{clean_file, Options};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: clean_wav <in.wav> <out.wav>");
        std::process::exit(2);
    }
    if let Err(e) = clean_file(&args[1], &args[2], &Options::default()) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
