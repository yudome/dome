use std::io;
use std::process;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = io::stdout();
    if let Err(error) = lupa_cli::run(args, &mut out) {
        eprintln!("lupa: {error}");
        process::exit(1);
    }
}
