//! Startet den Test-Server: `immich-mock [Anzahl] [Video-Datei]`.

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let count = args.next().and_then(|n| n.parse().ok()).unwrap_or(100_000);
    let mock = immich_mock::Mock::new(count, args.next().map(Into::into));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:2283").await?;
    println!("bereit: http://{}", listener.local_addr()?);
    mock.serve(listener).await
}
