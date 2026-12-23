//! `nexus-comp [-- command args...]`

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,smithay=warn".into()),
        )
        .with_ansi(false)
        .init();

    let mut args = std::env::args().skip(1).peekable();
    if args.peek().is_some_and(|a| a == "--") {
        args.next();
    }
    if let Err(err) = nexus_comp::run(args.collect()) {
        tracing::error!("{err}");
        std::process::exit(1);
    }
}
