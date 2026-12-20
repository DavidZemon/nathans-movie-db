mod store;
mod web;

use std::{env, path::PathBuf};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let data_dir = env::var_os("DATA_DIR").map_or_else(|| PathBuf::from("data"), PathBuf::from);
    let bind_addr = env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let store = store::Store::open(data_dir)?;
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    eprintln!("Listening on http://{}", listener.local_addr()?);
    axum::serve(listener, web::app(store)).await?;
    Ok(())
}
