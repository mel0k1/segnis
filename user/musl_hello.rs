fn main() {
    let args: Vec<String> = std::env::args().collect();
    println!(
        "musl hello: {} args, arg1 = {}",
        args.len(),
        args.get(1).map_or("-", |s| s.as_str())
    );
    let mut sum = 0u64;
    for i in 0..100u64 {
        sum += i;
    }
    println!("sum {}", sum);
    std::process::exit(6);
}
