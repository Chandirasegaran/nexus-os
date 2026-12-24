//! The user's weather service: fetches what is stale and ends. Its timer and
//! the programs that show weather start it; nothing stays running.
#![forbid(unsafe_code)]

fn main() -> std::process::ExitCode {
    match nexus_forecast::update() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nexus-weather-service: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
