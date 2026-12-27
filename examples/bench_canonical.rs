use amath::Parser;
use std::time::Instant;

fn main() {
    let parser = Parser::new().unwrap();
    for n in [25usize, 50, 100, 200, 400, 1000, 2000] {
        let input = format!("1{}", "+1".repeat(n - 1));
        let t0 = Instant::now();
        let parsed = parser.parse_with_decimal(&input, ".").unwrap();
        let t1 = Instant::now();
        let c = parsed.canonical();
        let t2 = Instant::now();
        println!(
            "{n:5} terms  parse {:9.4}s  canonical {:9.4}s  json {} bytes",
            (t1 - t0).as_secs_f64(),
            (t2 - t1).as_secs_f64(),
            c.to_string().len()
        );
    }
}
