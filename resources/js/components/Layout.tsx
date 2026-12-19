import { Head, Link, usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { currentTenant, setTenant, type SharedProps } from '../lib/api';

const NAV = [
    { href: '/', label: 'Overview' },
    { href: '/explore/metrics', label: 'Metrics' },
    { href: '/explore/logs', label: 'Logs' },
    { href: '/explore/traces', label: 'Traces' },
    { href: '/alerts', label: 'Alerts' },
    { href: '/dashboards', label: 'Dashboards' },
    { href: '/settings', label: 'Settings' },
];

export default function Layout({ title, children }: { title: string; children: ReactNode }) {
    const props = usePage<SharedProps>().props;
    const tenant = currentTenant();
    const tenantOptions = Array.from(
        new Set([
            ...(props.tenants ?? []).map((item) => item.slug),
            ...(props.projects ?? []).map((item) => item.slug),
            'default',
            tenant,
        ]),
    ).sort();

    return (
        <div className="flex min-h-screen bg-slate-950 text-slate-100">
            <Head title={`${title} · Rusttel`} />
            <aside className="flex w-56 shrink-0 flex-col border-r border-slate-800 bg-slate-900/60 p-4">
                <Link href="/" className="mb-6 block">
                    <span className="text-lg font-semibold tracking-tight text-white">Rusttel</span>
                    <span className="block text-xs text-slate-500">observability · v{props.version}</span>
                </Link>
                <nav className="flex flex-1 flex-col gap-1">
                    {NAV.map((item) => (
                        <Link
                            key={item.href}
                            href={item.href}
                            className="rounded-md px-3 py-1.5 text-sm text-slate-300 transition hover:bg-slate-800 hover:text-white"
                        >
                            {item.label}
                        </Link>
                    ))}
                </nav>
                <div className="mt-4 border-t border-slate-800 pt-3">
                    {props.auth?.user ? (
                        <div className="mb-3">
                            <p className="truncate text-sm text-slate-200">{props.auth.user.name}</p>
                            <p className="truncate text-[11px] text-slate-500">{props.auth.user.email}</p>
                            <Link
                                href="/logout"
                                method="post"
                                as="button"
                                className="mt-1 text-xs text-slate-400 transition hover:text-white"
                            >
                                Sign out
                            </Link>
                        </div>
                    ) : null}
                    <label className="block text-xs text-slate-500" htmlFor="tenant">
                        Tenant (X-Scope-OrgID)
                    </label>
                    <select
                        id="tenant"
                        value={tenant}
                        onChange={(event) => setTenant(event.target.value)}
                        className="mt-1 w-full rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm text-slate-200"
                    >
                        {tenantOptions.map((slug) => (
                            <option key={slug} value={slug}>
                                {slug}
                            </option>
                        ))}
                    </select>
                    <p className="mt-2 text-[11px] text-slate-500">
                        storage: <span className="text-slate-300">{props.storageMode}</span>
                    </p>
                </div>
            </aside>
            <main className="min-w-0 flex-1 p-6">
                <h1 className="mb-4 text-xl font-semibold text-white">{title}</h1>
                {children}
            </main>
        </div>
    );
}
