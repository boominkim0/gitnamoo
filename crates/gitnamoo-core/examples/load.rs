//! `cargo run --release -p gitnamoo-core --example load -- <repo>`: time a full history load.
fn main() -> anyhow::Result<()> {
    let path = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let t = std::time::Instant::now();
    let repo = gitnamoo_core::Repo::open(&path)?;
    let refs = repo.refs()?;
    let h = repo.load_history(&refs, &[])?;
    println!("{} commits, {} refs, {} lanes, {:?}", h.len(), refs.len(), h.max_lanes, t.elapsed());
    let t = std::time::Instant::now();
    let rows = h.graph_rows(h.len().saturating_sub(60)..h.len());
    println!("worst-case visible rows ({}) rebuilt in {:?}", rows.len(), t.elapsed());
    Ok(())
}
