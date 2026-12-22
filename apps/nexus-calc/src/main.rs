use nexus_calc::eval;
use shell_core::OS_NAME;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let expr = if args.is_empty() { "sqrt(144) + 2^5".into() } else { args.join(" ") };
    match eval(&expr) {
        Ok(v) => println!("{OS_NAME} Calc: {expr} = {v}"),
        Err(e) => eprintln!("Error: {e}"),
    }
}
