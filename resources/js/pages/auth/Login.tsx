import { Head, usePage } from '@inertiajs/react';

import { BrandMark } from '../../components/BrandMark';
import type { SharedProps } from '../../lib/api';

export default function Login() {
    const props = usePage<SharedProps>().props;
    const googleEnabled = props.auth?.googleEnabled ?? false;

    return (
        <div className="relative flex min-h-dvh overflow-hidden bg-ground text-ink">
            <Head title="Sign in · Rusttel">
                <meta
                    head-key="description"
                    name="description"
                    content="Sign in to Rusttel — self-hosted observability console for metrics, logs, traces and alerts."
                />
                <meta head-key="og:title" property="og:title" content="Sign in · Rusttel" />
            </Head>
            <div aria-hidden="true" className="app-grid-bg pointer-events-none fixed inset-0 -z-10" />

            <div className="relative mx-auto grid w-full max-w-[1280px] grid-cols-1 items-stretch px-4 py-8 sm:px-6 lg:grid-cols-[1.15fr_0.85fr] lg:gap-12 lg:px-8 lg:py-12">
                <div className="flex min-w-0 flex-col justify-between gap-10">
                    <div className="flex items-center gap-3">
                        <BrandMark size="lg" className="pixel-frame" />
                        <span className="font-mono text-[11px] text-faint">telemetry console · v{props.version}</span>
                    </div>

                    <div className="max-w-2xl">
                        <h1 className="text-balance font-serif text-5xl leading-[1.0] tracking-tight text-ink sm:text-6xl lg:text-7xl">
                            Metrics, logs and traces in one quiet console.
                        </h1>
                        <p className="mt-5 max-w-xl text-pretty text-sm leading-relaxed text-muted sm:text-base">
                            Rusttel ingests OTLP, Prometheus and Loki data into a local hot store and tiers cold blocks
                            to S3. Dashboards, queries and alerts live behind one Google account allowlist.
                        </p>
                        <div className="mt-6 grid grid-cols-2 gap-x-4 gap-y-1.5 font-mono text-[11px] text-faint sm:flex sm:flex-wrap sm:gap-x-6">
                            <span>POST /v1/metrics</span>
                            <span>POST /v1/logs</span>
                            <span>POST /v1/traces</span>
                            <span>GET /metrics</span>
                        </div>

                        <div className="pixel-frame mt-8 max-w-lg overflow-hidden border border-line-strong bg-[#070b09]">
                            <img
                                src="/hero-console.webp"
                                alt="Pixel-art self-hosted telemetry console desk with waveform monitor and server cube"
                                width={1280}
                                height={720}
                                decoding="async"
                                className="pixelated block aspect-video w-full object-cover"
                            />
                        </div>
                    </div>

                    <div className="hidden items-center gap-3 border-t border-line pt-4 font-mono text-[10px] text-faint lg:flex">
                        <span className="inline-block size-1.5 rounded-full bg-accent" />
                        storage {props.storageMode}
                    </div>
                </div>

                <div className="flex min-w-0 items-center justify-center lg:items-center">
                    <div className="mt-10 w-full max-w-md border border-line bg-panel p-6 sm:p-8 lg:mt-0">
                        <div className="flex items-baseline justify-between gap-4 border-b border-line pb-4">
                            <h2 className="font-serif text-3xl leading-none tracking-tight text-ink">Sign in</h2>
                            <span className="font-mono text-[10px] text-faint">restricted access</span>
                        </div>

                        {props.status ? (
                            <div className="mt-4 border border-warn/40 bg-warn/10 px-3 py-2 text-sm text-warn">
                                {props.status}
                            </div>
                        ) : null}

                        <div className="mt-5">
                            {googleEnabled ? (
                                <a
                                    href="/auth/google/redirect"
                                    className="flex h-11 w-full items-center justify-center gap-2 border border-accent bg-accent px-4 text-sm font-medium text-accent-ink transition-colors hover:bg-accent/90 active:scale-[0.98]"
                                >
                                    Continue with Google
                                </a>
                            ) : (
                                <div className="border border-line bg-sunken/60 px-3 py-3 text-sm leading-relaxed text-muted">
                                    Google sign-in is not configured. Set{' '}
                                    <code className="font-mono text-xs text-ink">GOOGLE_CLIENT_ID</code>,{' '}
                                    <code className="font-mono text-xs text-ink">GOOGLE_CLIENT_SECRET</code> and{' '}
                                    <code className="font-mono text-xs text-ink">GOOGLE_ALLOWED_EMAILS</code> in{' '}
                                    <code className="font-mono text-xs text-ink">.env</code> to enable it.
                                </div>
                            )}
                        </div>

                        <p className="mt-5 text-xs leading-relaxed text-faint">
                            Only Google accounts listed in{' '}
                            <code className="font-mono text-[11px] text-muted">GOOGLE_ALLOWED_EMAILS</code> may sign in.
                        </p>
                    </div>
                </div>
            </div>
        </div>
    );
}
