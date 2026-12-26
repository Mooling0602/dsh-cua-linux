//! Independent indicator process started on a best-effort basis.
use dsh_cua_linux_driver::ui::indicator::Indicator;
use std::{
    path::Path,
    sync::{atomic::AtomicBool, Arc},
};

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let stop = Arc::new(AtomicBool::new(false));
    signal_hook::flag::register(signal_hook::consts::SIGTERM, stop.clone())?;
    signal_hook::flag::register(signal_hook::consts::SIGINT, stop.clone())?;
    match args.first().map(String::as_str) {
        Some("indicator") if args.len() == 2 => {
            let mut indicator = Indicator::new(Path::new(&args[1]))?;
            indicator.run(&stop);
            indicator.close();
            Ok(())
        }
        _ => Err("usage: dsh-cua-ui indicator SOCKET".into()),
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("dsh-cua-ui: {error}");
        std::process::exit(1);
    }
}
