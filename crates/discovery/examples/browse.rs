//! Print the Reelhouse servers visible from this machine.
//! `cargo run -p discovery --example browse`

fn main() {
    let servers = discovery::browse(std::time::Duration::from_secs(3));
    if servers.is_empty() {
        println!("no servers found");
    }
    for s in servers {
        println!(
            "{} ({}) v{}: {}",
            s.name,
            s.id,
            s.version,
            s.urls.join(", ")
        );
    }
}
