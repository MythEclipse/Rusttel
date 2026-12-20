import { useEffect, useState } from 'react';
import { Link, router } from '@inertiajs/react';

import Layout from '../../components/Layout';
import { AUTO_DASHBOARD_UID, api, type DashboardModel } from '../../lib/api';

export default function DashboardsIndex() {
    const [dashboards, setDashboards] = useState<DashboardModel[]>([]);
    const [title, setTitle] = useState('');
    const [error, setError] = useState<string | null>(null);

    async function refresh() {
        try {
            const response = await api<{ data: DashboardModel[] }>('/api/dashboards');
            setDashboards(response.data ?? []);
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    useEffect(() => {
        let cancelled = false;
        async function loadAll() {
            try {
                await api('/api/dashboards/auto', { method: 'POST' });
            } catch (err) {
                if (!cancelled) setError(err instanceof Error ? err.message : String(err));
            }
            if (!cancelled) await refresh();
        }
        void loadAll();
        return () => {
            cancelled = true;
        };
    }, []);

    async function create() {
        setError(null);
        try {
            const response = await api<{ data: DashboardModel }>('/api/dashboards', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ title, panels: [] }),
            });
            router.visit(`/dashboards/${response.data.uid}`);
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    async function autoGenerate() {
        setError(null);
        try {
            const response = await api<{ data: DashboardModel }>('/api/dashboards/auto', { method: 'POST' });
            router.visit(`/dashboards/${response.data.uid}`);
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    async function remove(uid: string) {
        await api(`/api/dashboards/${uid}`, { method: 'DELETE' });
        await refresh();
    }

    return (
        <Layout title="Dashboards">
            {error && (
                <div className="mb-4 rounded-md border border-red-900 bg-red-950/50 px-3 py-2 text-sm text-red-300">
                    {error}
                </div>
            )}
            <div className="flex flex-wrap gap-2">
                <input
                    placeholder="New dashboard title"
                    value={title}
                    onChange={(event) => setTitle(event.target.value)}
                    onKeyDown={(event) => event.key === 'Enter' && void create()}
                    className="w-80 rounded-md border border-slate-700 bg-slate-900 px-3 py-1.5 text-sm"
                />
                <button
                    onClick={() => void create()}
                    className="rounded-md bg-emerald-600 px-4 py-1.5 text-sm font-medium text-white hover:bg-emerald-500"
                >
                    Create
                </button>
                <button
                    onClick={() => void autoGenerate()}
                    className="rounded-md border border-emerald-700 px-4 py-1.5 text-sm font-medium text-emerald-300 hover:bg-emerald-950"
                >
                    Auto-generate all stats
                </button>
            </div>

            <div className="mt-6 grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
                {dashboards.map((dashboard) => (
                    <div key={dashboard.uid} className="rounded-lg border border-slate-800 p-4">
                        <div className="flex items-start justify-between">
                            <Link
                                href={`/dashboards/${dashboard.uid}`}
                                className="font-medium text-white hover:underline"
                            >
                                {dashboard.title}
                            </Link>
                            <button
                                onClick={() => void remove(dashboard.uid)}
                                className="text-xs text-red-400 hover:text-red-300"
                            >
                                Delete
                            </button>
                        </div>
                        <div className="mt-1 font-mono text-xs text-slate-500">{dashboard.uid}</div>
                        <div className="mt-2 text-xs text-slate-400">
                            {Array.isArray(dashboard.panels) ? dashboard.panels.length : 0} panel(s)
                            {dashboard.uid === AUTO_DASHBOARD_UID && (
                                <span className="ml-2 rounded bg-emerald-950 px-1.5 py-0.5 text-[10px] text-emerald-300">
                                    auto
                                </span>
                            )}
                        </div>
                    </div>
                ))}
                {dashboards.length === 0 && <p className="text-sm text-slate-500">No dashboards yet.</p>}
            </div>
        </Layout>
    );
}
