// fake-openai: a standalone programmable openai-compatible mock for testing
// agent harnesses. see README.md and DESIGN.md.

mod admin;
mod audio_probe;
mod behavior;
mod cache;
mod capture;
mod config;
mod handlers;
mod llama;
mod response;
mod responses;
mod router;
mod server;
mod state;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{}", config::usage());
        return;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("fake-openai {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    match config::parse_args(args) {
        Ok(config) => server::serve(config),
        Err(e) => {
            eprintln!("fake-openai: {e}");
            std::process::exit(2);
        }
    }
}
