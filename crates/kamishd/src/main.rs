use kamishd::build_app;
use kamishd::config::Config;
use std::fmt;
use tokio_util::sync::CancellationToken;
use tracing::{info, Event, Subscriber};
use tracing_subscriber::fmt::format::{self, FormatEvent, FormatFields};
use tracing_subscriber::fmt::FmtContext;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;

struct KamishLogFormat {
    in_journald: bool,
}

impl<S, N> FormatEvent<S, N> for KamishLogFormat
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: format::Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        let meta = event.metadata();
        if !self.in_journald {
            write!(
                writer,
                "{} ",
                chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z")
            )?;
        }
        write!(writer, "[{}] {}: ", meta.level(), meta.target())?;
        ctx.field_format().format_fields(writer.by_ref(), event)?;
        writeln!(writer)
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("kamishd=info,tower_http=warn"));
    let (filter_layer, reload_handle) = tracing_subscriber::reload::Layer::new(filter);
    let in_journald = std::env::var_os("JOURNAL_STREAM").is_some();
    tracing_subscriber::registry()
        .with(filter_layer)
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .event_format(KamishLogFormat { in_journald }),
        )
        .init();
    kamishd::system::register_log_reloader(move |spec| {
        let new_filter = EnvFilter::try_new(spec).map_err(|e| e.to_string())?;
        reload_handle.reload(new_filter).map_err(|e| e.to_string())
    });

    let cfg = Config::from_env();
    let bind = cfg.bind_addr.clone();
    let cancel = CancellationToken::new();

    let (router, _state) = build_app(cfg, cancel.clone()).await?;
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    info!("kamishd listening on http://{bind}");

    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            info!("Shutdown signal received");
            cancel.cancel();
        })
        .await?;

    Ok(())
}
