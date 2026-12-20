import { useEffect, useMemo, useState } from 'react';

import Layout from '../../components/Layout';
import {
    AUTO_DASHBOARD_UID,
    api,
    formatNumber,
    type DashboardModel,
    type DashboardVariable,
    type Panel,
    type Transformation,
} from '../../lib/api';

interface MatrixSeries {
    metric: Record<string, string>;
    values: [number, string][];
}

interface PanelResult {
    series?: MatrixSeries[];
    logs?: { stream: Record<string, string>; values: [string, string][] }[];
    traces?: {
        traceID: string;
        rootServiceName: string;
        rootTraceName: string;
        durationMs: number;
        spanCount: number;
        errorCount: number;
    }[];
    graph?: {
        nodes: { id: string }[];
        edges: { source: string; target: string; count: number; errorCount: number; avgDurationMs: number }[];
    };
    error?: string;
}

const PANEL_TYPES = ['timeseries', 'stat', 'gauge', 'table', 'logs', 'heatmap', 'service-map', 'trace-list', 'text'];

function labelText(metric: Record<string, string>): string {
    return Object.entries(metric)
        .filter(([key]) => key !== '__name__')
        .map(([key, value]) => `${key}="${value}"`)
        .join(', ');
}

function substitute(query: string, variables: Record<string, string>): string {
    return query
        .replace(/\$\{(\w+)\}/g, (_, name) => variables[name] ?? '')
        .replace(/\$(\w+)/g, (_, name) => variables[name] ?? `$${name}`);
}

function applyTransformations(series: MatrixSeries[], transformations: Transformation[] | undefined): MatrixSeries[] {
    let out = series;
    for (const transformation of transformations ?? []) {
        if (transformation.type === 'filterByLabel') {
            out = out.filter((item) => item.metric[transformation.label ?? ''] !== transformation.value);
        } else if (transformation.type === 'sortByValue') {
            out = [...out].sort((a, b) => {
                const av = Number(a.values[a.values.length - 1]?.[1] ?? 0);
                const bv = Number(b.values[b.values.length - 1]?.[1] ?? 0);
                return bv - av;
            });
        } else if (transformation.type === 'renameByRegex' && transformation.regex) {
            try {
                const regex = new RegExp(transformation.regex, 'g');
                out = out.map((item) => ({
                    ...item,
                    metric: Object.fromEntries(
                        Object.entries(item.metric).map(([key, value]) => [
                            key,
                            value.replace(regex, transformation.replace ?? ''),
                        ]),
                    ),
                }));
            } catch {
                // ignore invalid regex
            }
        }
    }
    return out;
}

export default function DashboardShow({ uid }: { uid: string }) {
    const [dashboard, setDashboard] = useState<DashboardModel | null>(null);
    const [results, setResults] = useState<Record<number, PanelResult>>({});
    const [variables, setVariables] = useState<Record<string, string>>({});
    const [editing, setEditing] = useState(false);
    const [newPanel, setNewPanel] = useState<Panel>({ type: 'timeseries', title: '', query: '' });
    const [variablesText, setVariablesText] = useState('');
    const [importText, setImportText] = useState('');
    const [error, setError] = useState<string | null>(null);
    const [refreshTick, setRefreshTick] = useState(0);
    const [refreshSeconds, setRefreshSeconds] = useState(30);

    async function load() {
        try {
            const response =
                uid === AUTO_DASHBOARD_UID
                    ? await api<{ data: DashboardModel }>('/api/dashboards/auto', { method: 'POST' })
                    : await api<{ data: DashboardModel }>(`/api/dashboards/${uid}`);
            setDashboard(response.data);
            setVariablesText(JSON.stringify(response.data.variables ?? [], null, 2));
            const defaults: Record<string, string> = {};
            for (const variable of response.data.variables ?? []) {
                defaults[variable.name] = variable.default ?? variable.values?.[0] ?? '';
            }
            setVariables((current) => ({ ...defaults, ...current }));
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    useEffect(() => {
        void load();
    }, [uid]);

    useEffect(() => {
        if (refreshSeconds <= 0) return;
        const interval = setInterval(() => {
            if (uid === AUTO_DASHBOARD_UID) {
                void load();
            } else {
                setRefreshTick((tick) => tick + 1);
            }
        }, refreshSeconds * 1000);
        return () => clearInterval(interval);
    }, [refreshSeconds, uid]);

    useEffect(() => {
        if (!dashboard) return;
        let cancelled = false;
        const list = Array.isArray(dashboard.variables) ? dashboard.variables : [];
        async function resolveVariables() {
            const resolved: Record<string, string> = {};
            for (const variable of list) {
                if (variable.type === 'query' && variable.query) {
                    const match = variable.query.match(/label_values\(([^,]+),\s*([^)]+)\)/);
                    try {
                        if (match) {
                            const label = match[2].trim();
                            const response = await api<{ data: string[] }>(
                                `/api/v1/label/${encodeURIComponent(label)}/values`,
                            );
                            resolved[variable.name] =
                                variables[variable.name] || variable.default || response.data?.[0] || '';
                        } else {
                            const response = await api<{
                                data?: { result: { metric: Record<string, string> }[] };
                            }>(`/api/v1/query?query=${encodeURIComponent(variable.query)}`);
                            const values = Array.from(
                                new Set(
                                    (response.data?.result ?? []).map((item) =>
                                        variable.labelName
                                            ? (item.metric[variable.labelName] ?? '')
                                            : (item.metric.__name__ ?? ''),
                                    ),
                                ),
                            ).filter(Boolean);
                            resolved[variable.name] = variables[variable.name] || variable.default || values[0] || '';
                        }
                    } catch {
                        resolved[variable.name] = variables[variable.name] || variable.default || '';
                    }
                }
            }
            if (!cancelled && Object.keys(resolved).length > 0) {
                setVariables((current) => ({ ...current, ...resolved }));
            }
        }
        void resolveVariables();
        return () => {
            cancelled = true;
        };
    }, [dashboard]);

    useEffect(() => {
        if (!dashboard) return;
        let cancelled = false;
        async function runAll() {
            const panels = Array.isArray(dashboard?.panels) ? dashboard.panels : [];
            const next: Record<number, PanelResult> = {};
            const end = Math.floor(Date.now() / 1000);
            const start = end - 3600;
            const endNs = Date.now() * 1_000_000;
            const startNs = endNs - 3600 * 1_000_000_000;
            await Promise.all(
                panels.map(async (panel, index) => {
                    const query = panel.query ? substitute(panel.query, variables) : '';
                    try {
                        if (panel.type === 'text' || panel.type === 'service-map' || panel.type === 'trace-list') {
                            if (panel.type === 'text') return;
                            if (panel.type === 'service-map') {
                                const response = await api<PanelResult['graph']>(
                                    `/api/service-graph?start=${startNs}&end=${endNs}`,
                                );
                                next[index] = { graph: response };
                            } else {
                                const response = await api<{ traces: NonNullable<PanelResult['traces']> }>(
                                    `/api/search?q=${encodeURIComponent(query)}&start=${startNs}&end=${endNs}&limit=20`,
                                );
                                next[index] = { traces: response.traces ?? [] };
                            }
                        } else if (!query) {
                            return;
                        } else if (panel.type === 'logs') {
                            const response = await api<{
                                status: string;
                                data?: { result: { stream: Record<string, string>; values: [string, string][] }[] };
                            }>(
                                `/loki/api/v1/query_range?query=${encodeURIComponent(query)}&start=${startNs}&end=${endNs}&limit=100`,
                            );
                            next[index] = { logs: response.data?.result ?? [] };
                        } else {
                            const response = await api<{
                                status: string;
                                data?: { result: MatrixSeries[] };
                                error?: string;
                            }>(
                                `/api/v1/query_range?query=${encodeURIComponent(query)}&start=${start}&end=${end}&step=30s`,
                            );
                            next[index] = response.data ? { series: response.data.result } : { error: response.error };
                        }
                    } catch (err) {
                        next[index] = { error: err instanceof Error ? err.message : String(err) };
                    }
                }),
            );
            if (!cancelled) setResults(next);
        }
        void runAll();
        return () => {
            cancelled = true;
        };
    }, [dashboard, variables, refreshTick]);

    const variableNames = useMemo(() => Object.keys(variables), [variables]);

    async function save(panels: Panel[], extra: Partial<DashboardModel> = {}) {
        setError(null);
        try {
            let parsedVariables = dashboard?.variables ?? null;
            if (extra.variables !== undefined) parsedVariables = extra.variables;
            const response = await api<{ data: DashboardModel }>(`/api/dashboards/${uid}`, {
                method: 'PUT',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({
                    title: extra.title ?? dashboard?.title,
                    panels,
                    variables: parsedVariables,
                    folder: extra.folder ?? dashboard?.folder,
                    tags: extra.tags ?? dashboard?.tags,
                }),
            });
            setDashboard(response.data);
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    function addPanel() {
        if (!dashboard) return;
        const panels = [...(Array.isArray(dashboard.panels) ? dashboard.panels : []), { ...newPanel }];
        setNewPanel({ type: 'timeseries', title: '', query: '' });
        void save(panels);
    }

    function removePanel(index: number) {
        if (!dashboard) return;
        const panels = (Array.isArray(dashboard.panels) ? dashboard.panels : []).filter(
            (_, panelIndex) => panelIndex !== index,
        );
        void save(panels);
    }

    function exportJson() {
        if (!dashboard) return;
        const blob = new Blob(
            [
                JSON.stringify(
                    {
                        uid: dashboard.uid,
                        title: dashboard.title,
                        folder: dashboard.folder,
                        tags: dashboard.tags,
                        variables: dashboard.variables,
                        panels: dashboard.panels,
                    },
                    null,
                    2,
                ),
            ],
            { type: 'application/json' },
        );
        const url = URL.createObjectURL(blob);
        const link = document.createElement('a');
        link.href = url;
        link.download = `${dashboard.uid}.json`;
        link.click();
        URL.revokeObjectURL(url);
    }

    async function importJson() {
        if (!dashboard) return;
        try {
            const parsed = JSON.parse(importText) as {
                title?: string;
                panels?: Panel[];
                variables?: DashboardVariable[];
                folder?: string;
                tags?: string[];
            };
            await save(Array.isArray(parsed.panels) ? parsed.panels : [], {
                title: parsed.title ?? dashboard.title,
                variables: parsed.variables ?? dashboard.variables,
                folder: parsed.folder ?? dashboard.folder,
                tags: parsed.tags ?? dashboard.tags,
            });
            setImportText('');
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    async function saveVariables() {
        try {
            const parsed = JSON.parse(variablesText) as DashboardVariable[];
            await save(Array.isArray(dashboard?.panels) ? dashboard!.panels : [], { variables: parsed });
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    const panels = Array.isArray(dashboard?.panels) ? dashboard.panels : [];
    const dashboardVariables = Array.isArray(dashboard?.variables) ? dashboard.variables : [];

    return (
        <Layout title={dashboard?.title ?? 'Dashboard'}>
            {error && (
                <div className="mb-4 rounded-md border border-red-900 bg-red-950/50 px-3 py-2 text-sm text-red-300">
                    {error}
                </div>
            )}
            <div className="mb-4 flex flex-wrap items-center gap-2">
                <button
                    onClick={() => setEditing(!editing)}
                    className="rounded-md border border-slate-700 px-3 py-1 text-sm hover:bg-slate-800"
                >
                    {editing ? 'Done editing' : 'Edit panels'}
                </button>
                <button
                    onClick={exportJson}
                    className="rounded-md border border-slate-700 px-3 py-1 text-sm hover:bg-slate-800"
                >
                    Export JSON
                </button>
                <button
                    onClick={() => {
                        if (uid === AUTO_DASHBOARD_UID) {
                            void load();
                        } else {
                            setRefreshTick((tick) => tick + 1);
                        }
                    }}
                    className="rounded-md border border-slate-700 px-3 py-1 text-sm hover:bg-slate-800"
                >
                    Refresh
                </button>
                <select
                    value={refreshSeconds}
                    onChange={(event) => setRefreshSeconds(Number(event.target.value))}
                    className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm"
                    title="Auto refresh"
                >
                    <option value={0}>Auto refresh: off</option>
                    <option value={15}>Auto refresh: 15s</option>
                    <option value={30}>Auto refresh: 30s</option>
                    <option value={60}>Auto refresh: 1m</option>
                </select>
                <span className="font-mono text-xs text-slate-500">
                    {uid} · v{dashboard?.version ?? 1} · {dashboard?.folder ?? 'General'}
                </span>
            </div>

            {dashboardVariables.length > 0 && (
                <div className="mb-4 flex flex-wrap items-end gap-3 rounded-lg border border-slate-800 p-3">
                    {dashboardVariables.map((variable) => (
                        <VariableInput
                            key={variable.name}
                            variable={variable}
                            value={variables[variable.name] ?? ''}
                            onChange={(value) => setVariables((current) => ({ ...current, [variable.name]: value }))}
                        />
                    ))}
                </div>
            )}

            {editing && (
                <div className="mb-6 space-y-3 rounded-lg border border-slate-800 p-4">
                    <div className="flex flex-wrap gap-2">
                        <select
                            value={newPanel.type}
                            onChange={(event) => setNewPanel({ ...newPanel, type: event.target.value })}
                            className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm"
                        >
                            {PANEL_TYPES.map((type) => (
                                <option key={type} value={type}>
                                    {type}
                                </option>
                            ))}
                        </select>
                        <input
                            placeholder="Title"
                            value={newPanel.title ?? ''}
                            onChange={(event) => setNewPanel({ ...newPanel, title: event.target.value })}
                            className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm"
                        />
                        <input
                            placeholder={newPanel.type === 'text' ? 'Text' : 'PromQL / LogQL / TraceQL query'}
                            value={newPanel.query ?? ''}
                            onChange={(event) => setNewPanel({ ...newPanel, query: event.target.value })}
                            className="min-w-80 flex-1 rounded-md border border-slate-700 bg-slate-900 px-2 py-1 font-mono text-sm"
                        />
                        <button
                            onClick={addPanel}
                            className="rounded-md bg-emerald-600 px-3 py-1 text-sm font-medium text-white hover:bg-emerald-500"
                        >
                            Add panel
                        </button>
                    </div>
                    <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                        <div>
                            <label className="mb-1 block text-xs text-slate-500">Variables (JSON)</label>
                            <textarea
                                value={variablesText}
                                onChange={(event) => setVariablesText(event.target.value)}
                                className="h-28 w-full rounded-md border border-slate-700 bg-slate-900 px-2 py-1 font-mono text-xs"
                            />
                            <button
                                onClick={() => void saveVariables()}
                                className="mt-1 rounded-md border border-slate-700 px-3 py-1 text-xs hover:bg-slate-800"
                            >
                                Save variables
                            </button>
                        </div>
                        <div>
                            <label className="mb-1 block text-xs text-slate-500">Import dashboard JSON</label>
                            <textarea
                                placeholder="Paste dashboard JSON (Grafana-style uid/title/panels/variables)"
                                value={importText}
                                onChange={(event) => setImportText(event.target.value)}
                                className="h-28 w-full rounded-md border border-slate-700 bg-slate-900 px-2 py-1 font-mono text-xs"
                            />
                            <button
                                onClick={() => void importJson()}
                                className="mt-1 rounded-md border border-slate-700 px-3 py-1 text-xs hover:bg-slate-800"
                            >
                                Import JSON
                            </button>
                        </div>
                    </div>
                </div>
            )}

            <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
                {panels.map((panel, index) => (
                    <div key={index} className="rounded-lg border border-slate-800 bg-slate-900/40 p-4">
                        <div className="mb-2 flex items-center justify-between">
                            <h3 className="text-sm font-medium text-slate-200">
                                {panel.title || `Panel ${index + 1}`}
                            </h3>
                            {editing && (
                                <button
                                    onClick={() => removePanel(index)}
                                    className="text-xs text-red-400 hover:text-red-300"
                                >
                                    Remove
                                </button>
                            )}
                        </div>
                        <PanelView
                            panel={panel}
                            result={results[index]}
                            variables={variables}
                            variableNames={variableNames}
                        />
                    </div>
                ))}
                {panels.length === 0 && <p className="text-sm text-slate-500">No panels. Edit panels to add one.</p>}
            </div>
        </Layout>
    );
}

function VariableInput({
    variable,
    value,
    onChange,
}: {
    variable: DashboardVariable;
    value: string;
    onChange: (value: string) => void;
}) {
    const options = variable.values ?? [];
    return (
        <label className="text-xs text-slate-400">
            {variable.label ?? variable.name}
            {variable.type === 'textbox' || options.length === 0 ? (
                <input
                    value={value}
                    onChange={(event) => onChange(event.target.value)}
                    className="mt-1 block rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm text-slate-100"
                />
            ) : (
                <select
                    value={value}
                    onChange={(event) => onChange(event.target.value)}
                    className="mt-1 block rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm text-slate-100"
                >
                    {!options.includes(value) && value && <option value={value}>{value}</option>}
                    {options.map((option) => (
                        <option key={option} value={option}>
                            {option}
                        </option>
                    ))}
                </select>
            )}
        </label>
    );
}

function PanelView({
    panel,
    result,
    variables,
    variableNames,
}: {
    panel: Panel;
    result?: PanelResult;
    variables: Record<string, string>;
    variableNames: string[];
}) {
    if (panel.type === 'text') {
        return (
            <p className="whitespace-pre-wrap text-sm text-slate-300">
                {substitute(panel.query ?? panel.text ?? '', variables)}
            </p>
        );
    }
    if (panel.type === 'service-map') {
        if (!result?.graph) return <p className="text-xs text-slate-500">Loading…</p>;
        return (
            <div className="space-y-1 text-xs">
                {(result.graph.edges ?? []).map((edge, index) => (
                    <div key={index} className="flex items-center gap-2 font-mono">
                        <span className="text-emerald-300">{edge.source}</span>
                        <span className="text-slate-500">→</span>
                        <span className="text-sky-300">{edge.target}</span>
                        <span className="text-slate-400">{edge.count} req</span>
                        {edge.errorCount > 0 && <span className="text-red-400">{edge.errorCount} err</span>}
                        <span className="text-slate-500">{edge.avgDurationMs.toFixed(1)}ms avg</span>
                    </div>
                ))}
                {(result.graph.edges ?? []).length === 0 && (
                    <p className="text-slate-500">No service edges in the last hour.</p>
                )}
            </div>
        );
    }
    if (panel.type === 'trace-list') {
        if (!result) return <p className="text-xs text-slate-500">Loading…</p>;
        const traces = result.traces ?? [];
        return (
            <table className="w-full text-left text-xs">
                <thead className="text-slate-500">
                    <tr>
                        <th className="py-1">Service</th>
                        <th className="py-1">Span</th>
                        <th className="py-1">Duration</th>
                    </tr>
                </thead>
                <tbody>
                    {traces.map((trace) => (
                        <tr key={trace.traceID} className="border-t border-slate-800">
                            <td className="py-1">{trace.rootServiceName}</td>
                            <td className="py-1">
                                <a
                                    href={`/explore/traces?trace=${trace.traceID}`}
                                    className="text-emerald-400 hover:underline"
                                >
                                    {trace.rootTraceName}
                                </a>
                            </td>
                            <td className="py-1 font-mono">{trace.durationMs}ms</td>
                        </tr>
                    ))}
                    {traces.length === 0 && (
                        <tr>
                            <td className="py-1 text-slate-500" colSpan={3}>
                                No traces.
                            </td>
                        </tr>
                    )}
                </tbody>
            </table>
        );
    }
    if (!result) {
        return <p className="text-xs text-slate-500">Loading…</p>;
    }
    if (result.error) {
        return <p className="text-xs text-red-400">{result.error}</p>;
    }
    if (panel.type === 'logs') {
        const lines = (result.logs ?? []).flatMap((stream) =>
            stream.values.map(([ts, line]) => ({ ts: Number(ts), line, labels: stream.stream })),
        );
        lines.sort((a, b) => b.ts - a.ts);
        return (
            <div className="max-h-64 space-y-1 overflow-y-auto font-mono text-[11px]">
                {lines.slice(0, 50).map((line, index) => (
                    <div key={index} className="flex gap-2">
                        <span className="shrink-0 text-slate-500">
                            {new Date(line.ts / 1_000_000).toLocaleTimeString()}
                        </span>
                        <span className="min-w-0 flex-1 break-all text-slate-300">{line.line}</span>
                    </div>
                ))}
                {lines.length === 0 && <p className="text-slate-500">No log lines.</p>}
            </div>
        );
    }
    const series = applyTransformations(result.series ?? [], panel.transformations);
    if (panel.type === 'stat') {
        const last = series[0]?.values[series[0].values.length - 1];
        return (
            <div className="text-3xl font-semibold text-white">
                {last ? formatNumber(Number(last[1])) : '—'}
                {panel.unit && <span className="ml-1 text-sm text-slate-400">{panel.unit}</span>}
            </div>
        );
    }
    if (panel.type === 'gauge') {
        const last = Number(series[0]?.values[series[0].values.length - 1]?.[1] ?? 0);
        const max = Number(panel.options?.max ?? 100);
        const min = Number(panel.options?.min ?? 0);
        const fraction = Math.max(0, Math.min(1, (last - min) / (max - min || 1)));
        const radius = 48;
        const circumference = 2 * Math.PI * radius;
        return (
            <div className="flex items-center gap-4">
                <svg viewBox="0 0 120 120" className="h-32 w-32">
                    <circle cx="60" cy="60" r={radius} fill="none" stroke="#1e293b" strokeWidth="10" />
                    <circle
                        cx="60"
                        cy="60"
                        r={radius}
                        fill="none"
                        stroke="#34d399"
                        strokeWidth="10"
                        strokeDasharray={`${circumference * fraction} ${circumference}`}
                        transform="rotate(-90 60 60)"
                    />
                    <text x="60" y="66" textAnchor="middle" fill="#e2e8f0" fontSize="16">
                        {formatNumber(last)}
                    </text>
                </svg>
                <span className="text-xs text-slate-400">{panel.unit ?? ''}</span>
            </div>
        );
    }
    if (panel.type === 'table') {
        return (
            <table className="w-full text-left text-xs">
                <thead className="text-slate-500">
                    <tr>
                        <th className="py-1">Series</th>
                        <th className="py-1">Last</th>
                    </tr>
                </thead>
                <tbody>
                    {series.map((item, index) => (
                        <tr key={index} className="border-t border-slate-800">
                            <td className="py-1 font-mono text-slate-300">
                                {item.metric.__name__} {labelText(item.metric)}
                            </td>
                            <td className="py-1 font-mono">
                                {formatNumber(Number(item.values[item.values.length - 1]?.[1] ?? NaN))}
                            </td>
                        </tr>
                    ))}
                </tbody>
            </table>
        );
    }
    if (panel.type === 'heatmap') {
        return <Heatmap series={series} />;
    }
    return <Sparkline series={series} variableNames={variableNames} />;
}

function Heatmap({ series }: { series: MatrixSeries[] }) {
    const buckets = 24;
    const counts: number[] = Array.from({ length: buckets }, () => 0);
    const allTimes = series.flatMap((item) => item.values.map(([time]) => time));
    if (allTimes.length === 0) return <p className="text-xs text-slate-500">No data.</p>;
    const minTime = Math.min(...allTimes);
    const maxTime = Math.max(...allTimes);
    const span = maxTime - minTime || 1;
    for (const item of series) {
        for (const [time] of item.values) {
            const index = Math.min(buckets - 1, Math.floor(((time - minTime) / span) * buckets));
            counts[index] += 1;
        }
    }
    const maxCount = Math.max(...counts, 1);
    return (
        <div>
            <div className="flex h-24 gap-0.5">
                {counts.map((count, index) => (
                    <div
                        key={index}
                        className="flex-1 rounded-sm"
                        style={{
                            background: `rgba(52, 211, 153, ${0.1 + (count / maxCount) * 0.9})`,
                        }}
                        title={`${count} samples`}
                    />
                ))}
            </div>
            <div className="mt-1 flex justify-between text-[10px] text-slate-500">
                <span>{new Date(minTime * 1000).toLocaleTimeString()}</span>
                <span>{new Date(maxTime * 1000).toLocaleTimeString()}</span>
            </div>
        </div>
    );
}

function Sparkline({ series, variableNames }: { series: MatrixSeries[]; variableNames: string[] }) {
    void variableNames;
    if (series.length === 0) return <p className="text-xs text-slate-500">No data.</p>;
    const width = 480;
    const height = 140;
    const padding = 8;
    const allTimes = series.flatMap((item) => item.values.map(([time]) => time));
    const allValues = series.flatMap((item) => item.values.map(([, value]) => Number(value)));
    const minTime = Math.min(...allTimes);
    const maxTime = Math.max(...allTimes);
    const minValue = Math.min(...allValues);
    const maxValue = Math.max(...allValues);
    const spanTime = maxTime - minTime || 1;
    const spanValue = maxValue - minValue || 1;
    const colors = ['#34d399', '#60a5fa', '#f59e0b', '#f472b6', '#a78bfa'];
    return (
        <div>
            <svg viewBox={`0 0 ${width} ${height}`} className="h-36 w-full">
                {series.slice(0, 10).map((item, index) => (
                    <polyline
                        key={index}
                        fill="none"
                        stroke={colors[index % colors.length]}
                        strokeWidth="1.5"
                        points={item.values
                            .map(([time, value]) => {
                                const x = padding + ((time - minTime) / spanTime) * (width - padding * 2);
                                const y =
                                    height -
                                    padding -
                                    ((Number(value) - minValue) / spanValue) * (height - padding * 2);
                                return `${x},${y}`;
                            })
                            .join(' ')}
                    />
                ))}
            </svg>
            <div className="mt-1 flex flex-wrap gap-2 text-[10px] text-slate-400">
                {series.slice(0, 10).map((item, index) => (
                    <span key={index}>
                        <span
                            className="mr-1 inline-block h-2 w-2 rounded-full"
                            style={{ background: colors[index % colors.length] }}
                        />
                        {item.metric.__name__} {labelText(item.metric)}
                    </span>
                ))}
            </div>
        </div>
    );
}
