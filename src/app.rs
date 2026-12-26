use laravel::foundation::ApplicationBuilder;
use laravel::time::ToSpan;
use laravel::{Application, inertia, model};

use crate::http::middleware::HandleInertiaRequests;
use crate::models::User;
use crate::routes;

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_schema(laravel::db::schema!("database/schema"))
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .api(routes::api::routes)
                .channels(routes::channels::routes)
                .routes(routes::telemetry::routes)
                .health("/up");
        })
        .with_middleware(|middleware, _| {
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests));
            });
        })
        .with_ticks(|ticks, _| {
            ticks
                .every(5.seconds(), || async {
                    let result = if crate::http::handlers::tiering::storage_mode() == "s3-only" {
                        crate::console::telemetry::flush_all().await
                    } else {
                        crate::console::telemetry::flush_local_all().await
                    };
                    if let Err(error) = result {
                        eprintln!("periodic flush failed: {error}");
                    }
                })
                .name("telemetry-flush-in-process")
                .when(laravel::foundation::Host::is_server);

            ticks
                .every(1.hour(), || async {
                    let result = if crate::http::handlers::tiering::storage_mode() == "s3-only" {
                        crate::console::telemetry::flush_all().await
                    } else {
                        crate::console::telemetry::flush_local_all().await
                    };
                    match result {
                        Ok((blocks, logs, traces)) => {
                            eprintln!("graceful shutdown: flushed {blocks} metric blocks, {logs} log chunks, {traces} trace blocks");
                        }
                        Err(error) => eprintln!("graceful shutdown flush failed: {error}"),
                    }
                })
                .name("telemetry-flush-shutdown")
                .when(laravel::foundation::Host::is_server)
                .run_on_shutdown();
        })
        .booted(|_app| async move {
            if let Ok(addr) = std::env::var("OTLP_GRPC_ADDR") {
                let addr = addr.trim().to_string();
                if !addr.is_empty() {
                    laravel::task::spawn(async move {
                        if let Err(error) = crate::otlp_grpc::serve(addr.clone()).await {
                            eprintln!("OTLP gRPC collector stopped: {error}");
                        }
                    });
                }
            }
        })
}

pub fn create() -> Application {
    configure().create()
}
