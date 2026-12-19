import { useEffect, useState } from 'react';

import Layout from '../components/Layout';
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
        setError(null);
        try {
            await api('/api/projects', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ name, slug: slug || undefined, description: description || undefined }),
            });
            setName('');
            setSlug('');
            setDescription('');
            await refresh();
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    async function deleteProject(id: number) {
        await api(`/api/projects/${id}`, { method: 'DELETE' });
        await refresh();
    }

    async function createToken() {
        setError(null);
        setNewToken(null);
        try {
            const response = await api<{ token: string }>('/api/tokens', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ name: tokenName }),
            });
            setNewToken(response.token);
            await refresh();
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    async function deleteToken(id: number) {
        await api(`/api/tokens/${id}`, { method: 'DELETE' });
        await refresh();
    }

    return (
        <Layout title="Settings">
            {error && (
                <div className="mb-4 rounded-md border border-red-900 bg-red-950/50 px-3 py-2 text-sm text-red-300">
                    {error}
                </div>
            )}

            <section>
                <h2 className="mb-2 text-sm font-medium text-slate-400">Projects (tenants)</h2>
                <div className="overflow-hidden rounded-lg border border-slate-800">
                    <table className="w-full text-left text-sm">
                        <thead className="bg-slate-900 text-xs uppercase text-slate-500">
                            <tr>
                                <th className="px-3 py-2">Name</th>
                                <th className="px-3 py-2">Slug</th>
                                <th className="px-3 py-2">Description</th>
                                <th className="px-3 py-2" />
                            </tr>
                        </thead>
                        <tbody>
                            {projects.map((project) => (
                                <tr key={project.id} className="border-t border-slate-800">
                                    <td className="px-3 py-2">{project.name}</td>
                                    <td className="px-3 py-2 font-mono text-xs">
                                        {project.slug}
                                        {project.slug === tenant && (
                                            <span className="ml-2 rounded bg-emerald-900 px-1 text-emerald-300">
                                                current
                                            </span>
                                        )}
                                    </td>
                                    <td className="px-3 py-2 text-slate-400">{project.description ?? '—'}</td>
                                    <td className="px-3 py-2 text-right">
                                        <button
                                            onClick={() => setTenant(project.slug)}
                                            className="mr-2 text-xs text-emerald-400 hover:text-emerald-300"
                                        >
                                            Switch
                                        </button>
                                        <button
                                            onClick={() => void deleteProject(project.id)}
                                            className="text-xs text-red-400 hover:text-red-300"
                                        >
                                            Delete
                                        </button>
                                    </td>
                                </tr>
                            ))}
                            {projects.length === 0 && (
                                <tr>
                                    <td className="px-3 py-3 text-slate-500" colSpan={4}>
                                        No projects yet.
                                    </td>
                                </tr>
                            )}
                        </tbody>
                    </table>
                </div>
                <div className="mt-3 flex flex-wrap gap-2">
                    <input
                        placeholder="Name"
                        value={name}
                        onChange={(event) => setName(event.target.value)}
                        className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm"
                    />
                    <input
                        placeholder="Slug (optional)"
                        value={slug}
                        onChange={(event) => setSlug(event.target.value)}
                        className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 font-mono text-sm"
                    />
                    <input
                        placeholder="Description"
                        value={description}
                        onChange={(event) => setDescription(event.target.value)}
                        className="min-w-60 flex-1 rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm"
                    />
                    <button
                        onClick={() => void createProject()}
                        className="rounded-md bg-emerald-600 px-3 py-1 text-sm font-medium text-white hover:bg-emerald-500"
                    >
                        Create project
                    </button>
                </div>
            </section>

            <section className="mt-8">
                <h2 className="mb-2 text-sm font-medium text-slate-400">
                    API tokens for <span className="font-mono text-slate-300">{tenant}</span>
                </h2>
                <div className="overflow-hidden rounded-lg border border-slate-800">
                    <table className="w-full text-left text-sm">
                        <thead className="bg-slate-900 text-xs uppercase text-slate-500">
                            <tr>
                                <th className="px-3 py-2">Name</th>
                                <th className="px-3 py-2">Prefix</th>
                                <th className="px-3 py-2">Last used</th>
                                <th className="px-3 py-2" />
                            </tr>
                        </thead>
                        <tbody>
                            {tokens.map((token) => (
                                <tr key={token.id} className="border-t border-slate-800">
                                    <td className="px-3 py-2">{token.name}</td>
                                    <td className="px-3 py-2 font-mono text-xs">{token.token_prefix}…</td>
                                    <td className="px-3 py-2 text-slate-400">{token.last_used_at ?? 'never'}</td>
                                    <td className="px-3 py-2 text-right">
                                        <button
                                            onClick={() => void deleteToken(token.id)}
                                            className="text-xs text-red-400 hover:text-red-300"
                                        >
                                            Revoke
                                        </button>
                                    </td>
                                </tr>
                            ))}
                            {tokens.length === 0 && (
                                <tr>
                                    <td className="px-3 py-3 text-slate-500" colSpan={4}>
                                        No tokens.
                                    </td>
                                </tr>
                            )}
                        </tbody>
                    </table>
                </div>
                <div className="mt-3 flex flex-wrap items-center gap-2">
                    <input
                        placeholder="Token name"
                        value={tokenName}
                        onChange={(event) => setTokenName(event.target.value)}
                        className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm"
                    />
                    <button
                        onClick={() => void createToken()}
                        className="rounded-md bg-emerald-600 px-3 py-1 text-sm font-medium text-white hover:bg-emerald-500"
                    >
                        Issue token
                    </button>
                </div>
                {newToken && (
                    <div className="mt-3 rounded-md border border-amber-800 bg-amber-950/40 px-3 py-2 text-sm">
                        <p className="text-amber-300">Copy this token now — it is shown only once:</p>
                        <code className="mt-1 block break-all font-mono text-amber-100">{newToken}</code>
                    </div>
                )}
            </section>
        </Layout>
    );
}
