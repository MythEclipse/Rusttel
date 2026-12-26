import { useEffect, useState } from 'react';
import { router } from '@inertiajs/react';

import Layout from '../components/Layout';
import { Badge, Button, EmptyState, ErrorBanner, Field, Input, Panel, SectionHeader } from '../components/ui';
import { api, currentTenant, setTenant, type Project } from '../lib/api';

interface ApiToken {
    id: number;
    project_id: number;
    name: string;
    token_prefix: string;
    last_used_at: string | null;
}

export default function Settings() {
    const [projects, setProjects] = useState<Project[]>([]);
    const [tokens, setTokens] = useState<ApiToken[]>([]);
    const [name, setName] = useState('');
    const [slug, setSlug] = useState('');
    const [description, setDescription] = useState('');
    const [tokenName, setTokenName] = useState('default');
    const [newToken, setNewToken] = useState<string | null>(null);
    const [copied, setCopied] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const tenant = currentTenant();

    async function refresh() {
        try {
            const [projectResponse, tokenResponse] = await Promise.all([
                api<{ data: Project[] }>('/api/projects'),
                api<{ data: ApiToken[] }>('/api/tokens'),
            ]);
            setProjects(projectResponse.data ?? []);
            setTokens(tokenResponse.data ?? []);
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    useEffect(() => {
        void refresh();
    }, []);

    async function createProject() {
        if (!name.trim()) {
            setError('Project name is required.');
            return;
        }
        setError(null);
        try {
            await api('/api/projects', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({
                    name: name.trim(),
                    slug: slug.trim() || undefined,
                    description: description.trim() || undefined,
                }),
            });
            setName('');
            setSlug('');
            setDescription('');
            await refresh();
            router.reload({ only: ['projects', 'tenants'] });
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    async function deleteProject(id: number) {
        if (!window.confirm('Delete this project?')) return;
        setError(null);
        try {
            await api(`/api/projects/${id}`, { method: 'DELETE' });
            await refresh();
            router.reload({ only: ['projects', 'tenants'] });
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    async function createToken() {
        if (!tokenName.trim()) {
            setError('Token name is required.');
            return;
        }
        setError(null);
        setNewToken(null);
        setCopied(false);
        try {
            const response = await api<{ token: string }>('/api/tokens', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ name: tokenName.trim() }),
            });
            setNewToken(response.token);
            await refresh();
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    async function deleteToken(id: number) {
        if (!window.confirm('Revoke this API token?')) return;
        setError(null);
        try {
            await api(`/api/tokens/${id}`, { method: 'DELETE' });
            await refresh();
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    return (
        <Layout title="Settings">
            <ErrorBanner message={error} />

            <section>
                <SectionHeader title="Projects" meta="tenants and isolation boundaries" />
                <Panel>
                    <div className="overflow-x-auto">
                        <table className="w-full min-w-[40rem] text-left text-sm">
                            <thead>
                                <tr className="border-b border-line font-mono text-[10px] text-faint">
                                    <th className="px-4 py-2.5 font-normal">name</th>
                                    <th className="px-4 py-2.5 font-normal">slug</th>
                                    <th className="px-4 py-2.5 font-normal">description</th>
                                    <th className="px-4 py-2.5" />
                                </tr>
                            </thead>
                            <tbody>
                                {projects.map((project) => (
                                    <tr
                                        key={project.id}
                                        className="border-b border-line/70 last:border-b-0 hover:bg-raised/60"
                                    >
                                        <td className="px-4 py-2.5 text-xs text-ink">{project.name}</td>
                                        <td className="px-4 py-2.5 font-mono text-xs text-muted">
                                            {project.slug}
                                            {project.slug === tenant && (
                                                <Badge tone="accent" className="ml-2">
                                                    current
                                                </Badge>
                                            )}
                                        </td>
                                        <td className="px-4 py-2.5 text-xs text-muted">{project.description ?? '—'}</td>
                                        <td className="px-4 py-2.5 text-right">
                                            <div className="flex justify-end gap-1">
                                                <Button
                                                    size="sm"
                                                    variant="ghost"
                                                    onClick={() => setTenant(project.slug)}
                                                >
                                                    Switch
                                                </Button>
                                                <Button
                                                    size="sm"
                                                    variant="danger"
                                                    onClick={() => void deleteProject(project.id)}
                                                >
                                                    Delete
                                                </Button>
                                            </div>
                                        </td>
                                    </tr>
                                ))}
                                {projects.length === 0 && (
                                    <tr>
                                        <td colSpan={4} className="px-4 py-8 text-center text-sm text-muted">
                                            No projects yet. Create the first tenant below.
                                        </td>
                                    </tr>
                                )}
                            </tbody>
                        </table>
                    </div>
                    <div className="grid grid-cols-1 gap-x-4 gap-y-3 border-t border-line p-4 sm:grid-cols-2 lg:grid-cols-4">
                        <Field label="name">
                            <Input
                                placeholder="Production"
                                value={name}
                                onChange={(event) => setName(event.target.value)}
                            />
                        </Field>
                        <Field label="slug (optional)">
                            <Input
                                placeholder="production"
                                value={slug}
                                onChange={(event) => setSlug(event.target.value)}
                                className="font-mono"
                            />
                        </Field>
                        <Field label="description" className="sm:col-span-2">
                            <Input
                                placeholder="Telemetry from production services"
                                value={description}
                                onChange={(event) => setDescription(event.target.value)}
                            />
                        </Field>
                        <div className="flex items-end lg:col-span-4">
                            <Button variant="primary" onClick={() => void createProject()}>
                                Create project
                            </Button>
                        </div>
                    </div>
                </Panel>
            </section>

            <section className="mt-8">
                <SectionHeader title="API tokens" meta={`tenant ${tenant}`} />
                <Panel>
                    <div className="overflow-x-auto">
                        <table className="w-full min-w-[36rem] text-left text-sm">
                            <thead>
                                <tr className="border-b border-line font-mono text-[10px] text-faint">
                                    <th className="px-4 py-2.5 font-normal">name</th>
                                    <th className="px-4 py-2.5 font-normal">prefix</th>
                                    <th className="px-4 py-2.5 font-normal">last used</th>
                                    <th className="px-4 py-2.5" />
                                </tr>
                            </thead>
                            <tbody>
                                {tokens.map((token) => (
                                    <tr
                                        key={token.id}
                                        className="border-b border-line/70 last:border-b-0 hover:bg-raised/60"
                                    >
                                        <td className="px-4 py-2.5 text-xs text-ink">{token.name}</td>
                                        <td className="px-4 py-2.5 font-mono text-xs text-muted">
                                            {token.token_prefix}…
                                        </td>
                                        <td className="px-4 py-2.5 font-mono text-[11px] text-faint">
                                            {token.last_used_at ?? 'never'}
                                        </td>
                                        <td className="px-4 py-2.5 text-right">
                                            <Button
                                                size="sm"
                                                variant="danger"
                                                onClick={() => void deleteToken(token.id)}
                                            >
                                                Revoke
                                            </Button>
                                        </td>
                                    </tr>
                                ))}
                                {tokens.length === 0 && (
                                    <tr>
                                        <td colSpan={4} className="px-4 py-8">
                                            <EmptyState title="No tokens.">
                                                Issue a token for scripts that write to this tenant.
                                            </EmptyState>
                                        </td>
                                    </tr>
                                )}
                            </tbody>
                        </table>
                    </div>
                    <div className="flex flex-col gap-3 border-t border-line p-4 sm:flex-row sm:items-end">
                        <Field label="token name" className="w-full sm:max-w-xs">
                            <Input
                                placeholder="default"
                                value={tokenName}
                                onChange={(event) => setTokenName(event.target.value)}
                                className="font-mono"
                            />
                        </Field>
                        <Button onClick={() => void createToken()}>Issue token</Button>
                    </div>
                </Panel>
                {newToken && (
                    <div className="mt-3 border border-warn/40 bg-warn/10 px-4 py-3 text-sm">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                            <p className="text-xs text-warn">Copy this token now — it is shown only once.</p>
                            <div className="flex gap-2">
                                <Button
                                    size="sm"
                                    onClick={() => {
                                        if (!navigator.clipboard) {
                                            setError('Clipboard API unavailable in this browser context.');
                                            return;
                                        }
                                        navigator.clipboard.writeText(newToken).then(
                                            () => setCopied(true),
                                            () => setError('Failed to copy token to clipboard.'),
                                        );
                                    }}
                                >
                                    {copied ? 'Copied' : 'Copy'}
                                </Button>
                                <Button size="sm" variant="ghost" onClick={() => setNewToken(null)}>
                                    Dismiss
                                </Button>
                            </div>
                        </div>
                        <code className="mt-2 block break-all font-mono text-xs text-ink">{newToken}</code>
                    </div>
                )}
            </section>
        </Layout>
    );
}
