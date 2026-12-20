import { useEffect, useState } from 'react';
import { Link, router } from '@inertiajs/react';

import Layout from '../../components/Layout';
import { Badge, Button, EmptyState, ErrorBanner, Field, Input, Panel } from '../../components/ui';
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
            <ErrorBanner message={error} />

            <Panel className="p-4 sm:p-5">
                <div className="flex flex-col gap-3 lg:flex-row lg:items-end">
                    <Field label="new dashboard" className="min-w-0 flex-1">
                        <Input
                            placeholder="Service overview"
                            value={title}
                            onChange={(event) => setTitle(event.target.value)}
                            onKeyDown={(event) => event.key === 'Enter' && void create()}
                        />
                    </Field>
                    <div className="flex flex-wrap gap-2">
                        <Button onClick={() => void create()}>Create</Button>
                        <Button variant="primary" onClick={() => void autoGenerate()}>
                            Auto-generate all stats
                        </Button>
                    </div>
                </div>
            </Panel>

            <Panel className="mt-5">
                <div className="flex items-baseline justify-between border-b border-line px-4 py-3 sm:px-5">
                    <h2 className="font-serif text-2xl leading-none text-ink">Saved dashboards</h2>
                    <span className="font-mono text-[10px] text-faint">{dashboards.length} total</span>
                </div>
                <div className="divide-y divide-line">
                    {dashboards.map((dashboard, index) => (
                        <div
                            key={dashboard.uid}
                            className="group flex flex-wrap items-start gap-4 px-4 py-4 transition-colors hover:bg-raised/60 sm:px-5"
                        >
                            <span className="mt-1 font-mono text-[10px] text-faint">
                                {String(index + 1).padStart(2, '0')}
                            </span>
                            <Link href={`/dashboards/${dashboard.uid}`} className="min-w-0 flex-1">
                                <div className="flex flex-wrap items-baseline gap-2">
                                    <span className="font-serif text-2xl leading-none tracking-tight text-ink transition-colors group-hover:text-accent">
                                        {dashboard.title}
                                    </span>
                                    {dashboard.uid === AUTO_DASHBOARD_UID && <Badge tone="accent">auto</Badge>}
                                    {dashboard.tags?.map((tag) => (
                                        <Badge key={tag}>{tag}</Badge>
                                    ))}
                                </div>
                                <div className="mt-1.5 flex flex-wrap gap-x-4 gap-y-1 font-mono text-[10px] text-faint">
                                    <span>{dashboard.uid}</span>
                                    <span>{dashboard.folder ?? 'General'}</span>
                                    <span>
                                        {Array.isArray(dashboard.panels) ? dashboard.panels.length : 0} panel
                                        {(Array.isArray(dashboard.panels) ? dashboard.panels.length : 0) === 1
                                            ? ''
                                            : 's'}
                                    </span>
                                    <span>v{dashboard.version}</span>
                                </div>
                            </Link>
                            <Button size="sm" variant="danger" onClick={() => void remove(dashboard.uid)}>
                                Delete
                            </Button>
                        </div>
                    ))}
                    {dashboards.length === 0 && (
                        <div className="p-4 sm:p-5">
                            <EmptyState title="No dashboards yet.">
                                Create one above or let Rusttel generate a dashboard from every metric.
                            </EmptyState>
                        </div>
                    )}
                </div>
            </Panel>
        </Layout>
    );
}
