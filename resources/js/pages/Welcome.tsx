import { Head, Link } from '@inertiajs/react';

import { BrandMark } from '../components/BrandMark';

interface Props {
    laravelVersion: string;
}

export default function Welcome({ laravelVersion }: Props) {
    return (
        <div className="relative flex min-h-dvh flex-col overflow-hidden bg-ground text-ink">
            <Head title="Rusttel — Self-Hosted Telemetry Console">
                <meta
                    head-key="description"
                    name="description"
                    content="Rusttel collects OTLP, Prometheus and Loki telemetry in one self-hosted observability console."
                />
                <meta head-key="og:title" property="og:title" content="Rusttel — Self-Hosted Telemetry Console" />
            </Head>
            <div aria-hidden="true" className="app-grid-bg pointer-events-none fixed inset-0 -z-10" />

            <main className="mx-auto flex w-full max-w-[1200px] flex-1 flex-col justify-center px-4 py-10 sm:px-6 lg:px-8">
                <div className="grid grid-cols-1 items-center gap-8 lg:grid-cols-[1.15fr_0.85fr] lg:gap-12">
                    <div>
                        <div className="flex items-center gap-3">
                            <BrandMark size="lg" className="pixel-frame" />
                            <span className="font-mono text-[11px] text-faint">Laravel Rust v{laravelVersion}</span>
                        </div>

                        <h1 className="mt-8 max-w-3xl text-balance font-serif text-6xl leading-[1.0] tracking-tight text-ink sm:text-7xl">
                            Rusttel is ready to collect your telemetry.
                        </h1>
                        <div className="title-rule mt-6 h-px w-full max-w-3xl" aria-hidden="true" />
                    </div>

                    <div className="pixel-frame overflow-hidden border border-line-strong bg-[#070b09]">
                        <img
                            src="/hero-console.webp"
                            alt="Pixel-art self-hosted telemetry oscilloscope desk and home-lab server"
                            width={1280}
                            height={720}
                            decoding="async"
                            className="pixelated block aspect-video w-full object-cover"
                        />
                    </div>
                </div>

                <div className="mt-8 grid grid-cols-1 gap-4 md:grid-cols-3">
                    <section className="border border-line bg-panel p-5">
                        <h2 className="font-serif text-2xl text-ink">Ingest</h2>
                        <ul className="mt-3 space-y-1.5 font-mono text-[11px] text-muted">
                            <li>POST /v1/metrics</li>
                            <li>POST /v1/logs</li>
                            <li>POST /v1/traces</li>
                        </ul>
                    </section>
                    <section className="border border-line bg-panel p-5">
                        <h2 className="font-serif text-2xl text-ink">Query</h2>
                        <ul className="mt-3 space-y-1.5 font-mono text-[11px] text-muted">
                            <li>GET /api/v1/query</li>
                            <li>GET /api/v1/query_range</li>
                            <li>GET /loki/api/v1/query_range</li>
                        </ul>
                    </section>
                    <section className="border border-line bg-panel p-5">
                        <h2 className="font-serif text-2xl text-ink">Explore</h2>
                        <p className="mt-3 text-xs leading-relaxed text-muted">
                            Open the console for metrics, logs, traces, alerts and auto-generated dashboards.
                        </p>
                        <Link
                            href="/"
                            className="mt-4 inline-flex h-9 items-center border border-accent bg-accent px-4 text-sm font-medium text-accent-ink transition-colors hover:bg-accent/90"
                        >
                            Open console
                        </Link>
                    </section>
                </div>
            </main>

            <footer className="border-t border-line">
                <div className="mx-auto flex max-w-[1200px] flex-wrap items-center justify-between gap-2 px-4 py-4 font-mono text-[10px] text-faint sm:px-6 lg:px-8">
                    <span>Rusttel · telemetry console</span>
                    <span>Laravel Rust v{laravelVersion}</span>
                </div>
            </footer>
        </div>
    );
}
