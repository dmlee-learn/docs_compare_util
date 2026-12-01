fn main() {
    if let Err(error) = compare_ui::run() {
        eprintln!("RustCompare terminated with an error: {error}");
        std::process::exit(1);
    }
}
