use std::process::ExitCode;

use cup::{Home, Stays, typed};

#[tokio::main]
async fn main() -> ExitCode {
    let program = match std::env::current_exe() {
        Ok(program) => program,
        Err(error) => {
            eprintln!("cup doesn't know where it is: {error}");
            return ExitCode::FAILURE;
        }
    };
    let words = std::env::args_os().skip(1);
    typed(words, Home::find, Stays::Behind(program)).await
}
