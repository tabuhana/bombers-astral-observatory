use std::net::{Ipv4Addr, SocketAddr};

use anyhow::Result;
use astral::{Astral, Places, Settings, Source, Store, routes};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> Result<()> {
    let settings = Settings::read(|name| std::env::var(name).ok())?;
    let store = Store::open(&settings.data)?;
    let door = TcpListener::bind((Ipv4Addr::LOCALHOST, settings.port)).await?;
    println!("Astral is listening on {}", door.local_addr()?);
    let places = Places::new(settings.data.clone(), Source::default());
    tokio::spawn(places.clone().keep_fresh());
    let astral = Astral::new(store, places, settings.discord()?);
    let app = routes(astral).into_make_service_with_connect_info::<SocketAddr>();
    Ok(axum::serve(door, app).await?)
}
