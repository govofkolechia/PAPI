fn main() {
    if let Err(error) = papi_core::interface::launch() {
        eprintln!("Interface error: {error}");
    }
}
