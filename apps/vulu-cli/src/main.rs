//! vulu-cli — başlıksız araç (launch/verify/publish F1'de gelecek).

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--version" | "-V") => println!("vulu-cli {}", vulu_core::VERSION),
        _ => {
            eprintln!("kullanım: vulu-cli --version  (diğer komutlar F1'de)");
            std::process::exit(2);
        }
    }
}
