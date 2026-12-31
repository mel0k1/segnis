use std::time::{Duration, Instant, SystemTime};

fn main() {
    let start = Instant::now();
    std::thread::sleep(Duration::from_millis(120));
    let elapsed = start.elapsed();
    assert!(
        elapsed >= Duration::from_millis(120),
        "sleep too short {:?}",
        elapsed
    );
    assert!(elapsed < Duration::from_secs(3), "sleep too long {:?}", elapsed);
    let epoch = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap();
    assert!(
        epoch.as_secs() > 1_700_000_000,
        "bad epoch {}",
        epoch.as_secs()
    );
    println!(
        "time ok: epoch {} elapsed {}ms",
        epoch.as_secs(),
        elapsed.as_millis()
    );
    std::process::exit(6);
}
