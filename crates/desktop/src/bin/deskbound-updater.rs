use deskbound_desktop::updater::run_update_helper;
use std::path::Path;

fn main() {
    let mut arguments = std::env::args_os();
    let _program = arguments.next();
    let descriptor = match (arguments.next(), arguments.next(), arguments.next()) {
        (Some(flag), Some(path), None) if flag == "--install-descriptor" => path,
        _ => {
            eprintln!("Expected --install-descriptor PATH");
            std::process::exit(2);
        }
    };
    if let Err(error) = run_update_helper(Path::new(&descriptor)) {
        eprintln!("Update installation failed: {error}");
        std::process::exit(1);
    }
}
