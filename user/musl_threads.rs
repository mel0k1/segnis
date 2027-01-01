use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn main() {
    let shared: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
    let handles: Vec<_> = (0..2)
        .map(|index| {
            let shared = Arc::clone(&shared);
            thread::spawn(move || {
                println!("thread {} start", index);
                for _ in 0..25 {
                    shared.fetch_add(1, Ordering::SeqCst);
                    COUNTER.fetch_add(1, Ordering::SeqCst);
                }
                index
            })
        })
        .collect();
    let joined: Vec<usize> = handles
        .into_iter()
        .map(|handle| handle.join().unwrap_or(99))
        .collect();
    let shared_total = shared.load(Ordering::SeqCst);
    let counter_total = COUNTER.load(Ordering::SeqCst);
    println!(
        "threads ok: joined {:?} shared {} counter {}",
        joined, shared_total, counter_total
    );
    println!(
        "threads ok: joined {:?} shared {} counter {}",
        joined, shared_total, counter_total
    );
    std::process::exit(6);
}
