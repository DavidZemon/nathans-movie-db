mod catalog;
#[cfg(all(feature = "omdb", not(feature = "tmdb")))]
mod omdb;
mod store;
#[cfg(feature = "tmdb")]
mod tmdb;
mod web;

use std::{env, path::PathBuf};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let data_dir = env::var_os("DATA_DIR").map_or_else(|| PathBuf::from("data"), PathBuf::from);
    let bind_addr = env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let store = store::Store::open(data_dir)?;
    let catalog = catalog::Catalog::new(env::var(catalog::KEY_ENV).ok())?;
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    log::info!("Listening on http://{}", listener.local_addr()?);
    axum::serve(listener, web::app(store, catalog))
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let interrupt = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = interrupt => {},
        () = terminate => {},
    }
    log::info!("Shutdown requested; finishing active requests");
}
