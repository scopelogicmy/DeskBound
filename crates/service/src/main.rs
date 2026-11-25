use deskbound_service::{Failure, Service, serve};
use std::path::PathBuf;

#[tokio::main]
async fn main() -> Result<(), Failure> {
    let arguments: Vec<_> = std::env::args().collect();
    let value = |name: &str| {
        arguments
            .iter()
            .position(|argument| argument == name)
            .and_then(|index| arguments.get(index + 1))
    };
    let directory = value("--data-dir")
        .map(PathBuf::from)
        .ok_or("--data-dir is required")?;
    let port = value("--port")
        .map(|value| value.parse::<u16>())
        .transpose()?
        .unwrap_or(4379);
    let token = std::env::var("DESKBOUND_TOKEN").map_err(|_| "DESKBOUND_TOKEN is required")?;
    let service = Service::open(&directory, token)?;
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
    println!(
        "DeskBound service ready at http://{}",
        listener.local_addr()?
    );
    serve(listener, service).await
}
