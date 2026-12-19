import Layout from '../components/Layout';
import type { SharedProps } from '../lib/api';

export default function Overview(props: SharedProps & { alertRules: number; activeAlerts: number }) {
    const tenants = props.tenants ?? [];
    return (
        <Layout title="Overview">
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
                <Card label="Projects" value={props.projects?.length ?? 0} />
                <Card label="Tenants" value={tenants.length} />
                <Card label="Alert rules" value={props.alertRules} />
                <Card label="Active alerts" value={props.activeAlerts} />
            </div>

            <section className="mt-8">
                <h2 className="mb-2 text-sm font-medium text-slate-400">Tenants</h2>
                <div className="overflow-hidden rounded-lg border border-slate-800">
                    <table className="w-full text-left text-sm">
                        <thead className="bg-slate-900 text-xs uppercase text-slate-500">
                            <tr>
                                <th className="px-3 py-2">Slug</th>
                                <th className="px-3 py-2">Head series</th>
                                <th className="px-3 py-2">Head samples</th>
                            </tr>
                        </thead>
                        <tbody>
                            {tenants.length === 0 && (
                                <tr>
                                    <td className="px-3 py-3 text-slate-500" colSpan={3}>
                                        No telemetry yet. Send OTLP to /v1/metrics, /v1/logs or /v1/traces.
                                    </td>
                                </tr>
                            )}
                            {tenants.map((tenant) => (
                                <tr key={tenant.slug} className="border-t border-slate-800">
                                    <td className="px-3 py-2 font-mono text-slate-200">{tenant.slug}</td>
                                    <td className="px-3 py-2">{tenant.series}</td>
                                    <td className="px-3 py-2">{tenant.samples}</td>
                                </tr>
                            ))}
                        </tbody>
                    </table>
                </div>
            </section>

            <section className="mt-8 grid grid-cols-1 gap-4 md:grid-cols-3 text-sm">
                <div className="rounded-lg border border-slate-800 p-4">
                    <h3 className="font-medium text-white">Ingest endpoints</h3>
                    <ul className="mt-2 space-y-1 font-mono text-xs text-slate-400">
                        <li>POST /v1/metrics</li>
                        <li>POST /v1/logs</li>
                        <li>POST /v1/traces</li>
                        <li>POST /api/v1/write</li>
                        <li>POST /loki/api/v1/push</li>
                    </ul>
                </div>
                <div className="rounded-lg border border-slate-800 p-4">
                    <h3 className="font-medium text-white">Storage</h3>
                    <p className="mt-2 text-slate-400">
                        Mode: <span className="font-mono">{props.storageMode}</span>. Hot blocks stay local; cold blocks
                        are tiered to S3.
                    </p>
                </div>
                <div className="rounded-lg border border-slate-800 p-4">
                    <h3 className="font-medium text-white">Self metrics</h3>
                    <p className="mt-2 text-slate-400">
                        Scrape <span className="font-mono">/metrics</span> for Rusttel&apos;s own metrics.
                    </p>
                </div>
            </section>
        </Layout>
    );
}

function Card({ label, value }: { label: string; value: number }) {
    return (
        <div className="rounded-lg border border-slate-800 bg-slate-900/40 p-4">
            <div className="text-xs uppercase tracking-wide text-slate-500">{label}</div>
            <div className="mt-1 text-2xl font-semibold text-white">{value}</div>
        </div>
    );
}
