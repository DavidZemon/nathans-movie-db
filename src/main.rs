mod omdb;
mod store;
mod web;

use std::{env, path::PathBuf};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let data_dir = env::var_os("DATA_DIR").map_or_else(|| PathBuf::from("data"), PathBuf::from);
    let bind_addr = env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let store = store::Store::open(data_dir)?;
    let omdb = omdb::Omdb::new(env::var("OMDB_API_KEY").ok())?;
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    log::info!("Listening on http://{}", listener.local_addr()?);
    axum::serve(listener, web::app(store, omdb)).await?;
    Ok(())
}
