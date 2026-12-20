import { Link } from '@inertiajs/react';

import Layout from '../components/Layout';
import { Badge, Panel, SectionHeader } from '../components/ui';
import type { SharedProps } from '../lib/api';

export default function Overview(props: SharedProps & { alertRules: number; activeAlerts: number }) {
    const tenants = props.tenants ?? [];
    const stats = [
        { label: 'projects', value: props.projects?.length ?? 0, tone: 'neutral' as const },
        { label: 'tenants', value: tenants.length, tone: 'neutral' as const },
        { label: 'alert rules', value: props.alertRules, tone: 'neutral' as const },
        {
            label: 'active alerts',
            value: props.activeAlerts,
            tone: props.activeAlerts > 0 ? ('danger' as const) : ('ok' as const),
        },
    ];

    return (
        <Layout title="Overview">
            <Panel className="panel-enter grid grid-cols-2 divide-line lg:grid-cols-4 lg:divide-x">
                {stats.map((stat) => (
                    <div
                        key={stat.label}
                        className="border-b border-line p-5 last:border-b-0 even:border-l even:border-l-line lg:border-b-0 lg:border-l-0 lg:border-r lg:last:border-r-0"
                    >
                        <div className="flex items-center justify-between gap-2">
                            <span className="font-mono text-[10px] tracking-[0.04em] text-faint">{stat.label}</span>
                            <Badge tone={stat.tone}>{stat.tone === 'danger' ? 'firing' : 'live'}</Badge>
                        </div>
                        <div className="mt-3 font-serif text-5xl leading-none tabular-nums text-ink sm:text-6xl">
                            {stat.value}
                        </div>
                    </div>
                ))}
            </Panel>

            <section className="mt-8">
                <SectionHeader
                    title="Tenants"
                    meta={`${tenants.length} known`}
                    actions={
                        <Link
                            href="/settings"
                            className="font-mono text-[10px] text-muted underline decoration-line underline-offset-4 transition-colors hover:text-ink"
                        >
                            manage projects
                        </Link>
                    }
                />
                <Panel>
                    <div className="overflow-x-auto">
                        <table className="w-full min-w-[36rem] text-left text-sm">
                            <thead>
                                <tr className="border-b border-line font-mono text-[10px] text-faint">
                                    <th className="px-4 py-2.5 font-normal">#</th>
                                    <th className="px-4 py-2.5 font-normal">slug</th>
                                    <th className="px-4 py-2.5 text-right font-normal">head series</th>
                                    <th className="px-4 py-2.5 text-right font-normal">head samples</th>
                                </tr>
                            </thead>
                            <tbody>
                                {tenants.length === 0 ? (
                                    <tr>
                                        <td colSpan={4} className="px-4 py-8 text-center text-sm text-muted">
                                            No telemetry yet. Send OTLP to /v1/metrics, /v1/logs or /v1/traces.
                                        </td>
                                    </tr>
                                ) : (
                                    tenants.map((tenant, index) => (
                                        <tr
                                            key={tenant.slug}
                                            className="border-b border-line/70 last:border-b-0 hover:bg-raised/60"
                                        >
                                            <td className="px-4 py-2.5 font-mono text-[10px] text-faint">
                                                {String(index + 1).padStart(2, '0')}
                                            </td>
                                            <td className="px-4 py-2.5 font-mono text-xs text-ink">{tenant.slug}</td>
                                            <td className="px-4 py-2.5 text-right font-mono text-xs tabular-nums text-muted">
                                                {tenant.series}
                                            </td>
                                            <td className="px-4 py-2.5 text-right font-mono text-xs tabular-nums text-muted">
                                                {tenant.samples}
                                            </td>
                                        </tr>
                                    ))
                                )}
                            </tbody>
                        </table>
                    </div>
                </Panel>
            </section>

            <div className="mt-8 grid grid-cols-1 gap-4 lg:grid-cols-3">
                <Panel className="panel-enter p-5 lg:col-span-2">
                    <SectionHeader title="Ingest endpoints" meta="OTLP + native APIs" />
                    <ul className="grid grid-cols-1 gap-x-8 font-mono text-xs sm:grid-cols-2">
                        {[
                            ['POST', '/v1/metrics'],
                            ['POST', '/v1/logs'],
                            ['POST', '/v1/traces'],
                            ['POST', '/api/v1/write'],
                            ['POST', '/loki/api/v1/push'],
                            ['POST', '/api/v1/exposition'],
                        ].map(([method, path]) => (
                            <li
                                key={path}
                                className="flex items-center gap-3 border-b border-line/60 py-2.5 last:border-b-0"
                            >
                                <span className="w-10 shrink-0 text-accent">{method}</span>
                                <span className="min-w-0 break-all text-muted">{path}</span>
                            </li>
                        ))}
                    </ul>
                </Panel>

                <div className="grid grid-cols-1 gap-4">
                    <Panel className="panel-enter p-5">
                        <SectionHeader title="Storage" meta="tiered local / S3" />
                        <p className="font-serif text-4xl leading-none text-ink">{props.storageMode}</p>
                        <p className="mt-2 text-xs leading-relaxed text-muted">
                            Hot blocks stay local; cold blocks are tiered to S3.
                        </p>
                    </Panel>
                    <Panel className="panel-enter p-5">
                        <SectionHeader title="Self metrics" meta="prometheus" />
                        <p className="text-xs leading-relaxed text-muted">
                            Scrape <span className="font-mono text-ink">/metrics</span> for Rusttel&apos;s own
                            operational metrics.
                        </p>
                        <a
                            href="/metrics"
                            target="_blank"
                            rel="noreferrer"
                            className="mt-3 inline-flex items-center gap-2 border-b border-accent pb-0.5 font-mono text-[11px] text-accent"
                        >
                            open /metrics
                        </a>
                    </Panel>
                </div>
            </div>
        </Layout>
    );
}
