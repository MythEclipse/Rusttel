import { useEffect, useMemo, useState } from 'react';
import { Link } from '@inertiajs/react';

import Layout from '../../components/Layout';
import {
    Badge,
    Button,
    CHART_COLORS,
    EmptyState,
    ErrorBanner,
    Field,
    Input,
    LoadingText,
    Panel as PanelBox,
    SectionHeader,
    Select,
    Textarea,
    cn,
} from '../../components/ui';
import {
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

const PANEL_TYPES = [
    'timeseries',
    'stat',
    'gauge',
    'table',
    'logs',
    'heatmap',
    'service-map',
    'trace-list',
    'text',
    'section',
];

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
    const [variableOptions, setVariableOptions] = useState<Record<string, string[]>>({});
    const [editing, setEditing] = useState(false);
    const [newPanel, setNewPanel] = useState<Panel>({ type: 'timeseries', title: '', query: '' });
    const [variablesText, setVariablesText] = useState('');
    const [importText, setImportText] = useState('');
    const [error, setError] = useState<string | null>(null);
    const [refreshTick, setRefreshTick] = useState(0);
    const [refreshSeconds, setRefreshSeconds] = useState(30);
    const [rangeSeconds, setRangeSeconds] = useState(3600);

    async function load() {
        setError(null);
        try {
            const response = await api<{ data: DashboardModel }>(`/api/dashboards/${uid}`);
            setDashboard(response.data);
            setVariablesText(JSON.stringify(response.data.variables ?? [], null, 2));
            const defaults: Record<string, string> = {};
            for (const variable of response.data.variables ?? []) {
                defaults[variable.name] = variable.default ?? variable.values?.[0] ?? '';
            }
            setVariables(defaults);
            setVariableOptions({});
        } catch (err) {
            setDashboard(null);
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    useEffect(() => {
        void load();
    }, [uid]);

    useEffect(() => {
        if (refreshSeconds <= 0) return;
        const interval = setInterval(() => {
            setRefreshTick((tick) => tick + 1);
        }, refreshSeconds * 1000);
        return () => clearInterval(interval);
    }, [refreshSeconds, uid]);

    useEffect(() => {
        if (!dashboard) return;
        let cancelled = false;
        const list = Array.isArray(dashboard.variables) ? dashboard.variables : [];
        async function resolveVariables() {
            const resolved: Record<string, string> = {};
            const optionsMap: Record<string, string[]> = {};
            for (const variable of list) {
                if (variable.type === 'query' && variable.query) {
                    const match = variable.query.match(/label_values\(([^,]+),\s*([^)]+)\)/);
                    try {
                        let values: string[] = [];
                        if (match) {
                            const label = match[2].trim();
                            const response = await api<{ data: string[] }>(
                                `/api/v1/label/${encodeURIComponent(label)}/values`,
                            );
                            values = response.data ?? [];
                        } else {
                            const response = await api<{
                                data?: { result: { metric: Record<string, string> }[] };
                            }>(`/api/v1/query?query=${encodeURIComponent(variable.query)}`);
                            values = Array.from(
                                new Set(
                                    (response.data?.result ?? []).map((item) =>
                                        variable.labelName
                                            ? (item.metric[variable.labelName] ?? '')
                                            : (item.metric.__name__ ?? ''),
                                    ),
                                ),
                            ).filter(Boolean);
                        }
                        optionsMap[variable.name] = values;
                        resolved[variable.name] = variable.default || values[0] || '';
                    } catch {
                        resolved[variable.name] = variable.default || '';
                    }
                }
            }
            if (!cancelled) {
                if (Object.keys(optionsMap).length > 0) {
                    setVariableOptions((current) => ({ ...current, ...optionsMap }));
                }
                if (Object.keys(resolved).length > 0) {
                    setVariables((current) => {
                        const next = { ...current };
                        for (const [key, fallback] of Object.entries(resolved)) {
                            if (!next[key]) next[key] = fallback;
                        }
                        return next;
                    });
                }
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
            const start = end - rangeSeconds;
            const endNs = Date.now() * 1_000_000;
            const startNs = endNs - rangeSeconds * 1_000_000_000;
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
                            const stepSeconds = Math.max(15, Math.floor(rangeSeconds / 120));
                            const response = await api<{
                                status: string;
                                data?: { result: MatrixSeries[] };
                                error?: string;
                            }>(
                                `/api/v1/query_range?query=${encodeURIComponent(query)}&start=${start}&end=${end}&step=${stepSeconds}s`,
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
    }, [dashboard, variables, refreshTick, rangeSeconds]);

    const variableNames = useMemo(() => Object.keys(variables), [variables]);

    async function save(panels: Panel[], extra: Partial<DashboardModel> = {}): Promise<boolean> {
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
            return true;
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
            return false;
        }
    }

    async function addPanel() {
        if (!dashboard) return;
        const panels = [...(Array.isArray(dashboard.panels) ? dashboard.panels : []), { ...newPanel }];
        if (await save(panels)) {
            setNewPanel({ type: 'timeseries', title: '', query: '' });
        }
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
            <ErrorBanner message={error} />

            <PanelBox className="p-3 sm:p-4">
                <div className="flex flex-wrap items-center gap-2">
                    <Button variant={editing ? 'primary' : 'secondary'} size="sm" onClick={() => setEditing(!editing)}>
                        {editing ? 'Done editing' : 'Edit panels'}
                    </Button>
                    <Button size="sm" onClick={exportJson}>
                        Export JSON
                    </Button>
                    <Button size="sm" onClick={() => setRefreshTick((tick) => tick + 1)}>
                        Refresh
                    </Button>
                    <label className="flex items-center gap-2 font-mono text-[10px] text-faint">
                        range
                        <Select
                            value={rangeSeconds}
                            onChange={(event) => setRangeSeconds(Number(event.target.value))}
                            className="w-24 py-1 font-sans text-xs"
                            title="Time range"
                        >
                            <option value={900}>15m</option>
                            <option value={3600}>1h</option>
                            <option value={21600}>6h</option>
                            <option value={86400}>24h</option>
                        </Select>
                    </label>
                    <label className="flex items-center gap-2 font-mono text-[10px] text-faint">
                        refresh
                        <Select
                            value={refreshSeconds}
                            onChange={(event) => setRefreshSeconds(Number(event.target.value))}
                            className="w-28 py-1 font-sans text-xs"
                            title="Auto refresh"
                        >
                            <option value={0}>Off</option>
                            <option value={15}>15s</option>
                            <option value={30}>30s</option>
                            <option value={60}>1m</option>
                        </Select>
                    </label>
                    <span className="ml-auto font-mono text-[10px] text-faint">
                        {uid} · v{dashboard?.version ?? 1} · {dashboard?.folder ?? 'General'}
                    </span>
                </div>
            </PanelBox>

            {dashboardVariables.length > 0 && (
                <PanelBox className="mt-4 flex flex-wrap items-end gap-x-5 gap-y-3 p-4">
                    {dashboardVariables.map((variable) => (
                        <VariableInput
                            key={variable.name}
                            variable={{
                                ...variable,
                                values: variableOptions[variable.name] ?? variable.values,
                            }}
                            value={variables[variable.name] ?? ''}
                            onChange={(value) => setVariables((current) => ({ ...current, [variable.name]: value }))}
                        />
                    ))}
                </PanelBox>
            )}

            {editing && (
                <PanelBox className="mt-4 space-y-4 p-4">
                    <SectionHeader title="Edit panels" meta="add, remove, variables, import" />
                    <div className="grid grid-cols-1 gap-x-4 gap-y-3 sm:grid-cols-2 lg:grid-cols-6">
                        <Field label="type">
                            <Select
                                value={newPanel.type}
                                onChange={(event) => setNewPanel({ ...newPanel, type: event.target.value })}
                            >
                                {PANEL_TYPES.map((type) => (
                                    <option key={type} value={type}>
                                        {type}
                                    </option>
                                ))}
                            </Select>
                        </Field>
                        <Field label="title" className="lg:col-span-2">
                            <Input
                                placeholder="Request rate"
                                value={newPanel.title ?? ''}
                                onChange={(event) => setNewPanel({ ...newPanel, title: event.target.value })}
                            />
                        </Field>
                        <Field label="query" className="sm:col-span-2 lg:col-span-2">
                            <Input
                                placeholder={newPanel.type === 'text' ? 'Text' : 'PromQL / LogQL / TraceQL query'}
                                value={newPanel.query ?? ''}
                                onChange={(event) => setNewPanel({ ...newPanel, query: event.target.value })}
                                className="font-mono"
                            />
                        </Field>
                        <div className="flex items-end">
                            <Button variant="primary" onClick={addPanel}>
                                Add panel
                            </Button>
                        </div>
                    </div>
                    <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
                        <div>
                            <Field label="variables (JSON)">
                                <Textarea
                                    value={variablesText}
                                    onChange={(event) => setVariablesText(event.target.value)}
                                    className="h-28"
                                />
                            </Field>
                            <Button size="sm" className="mt-2" onClick={() => void saveVariables()}>
                                Save variables
                            </Button>
                        </div>
                        <div>
                            <Field label="import dashboard JSON">
                                <Textarea
                                    placeholder="Paste dashboard JSON (Grafana-style uid/title/panels/variables)"
                                    value={importText}
                                    onChange={(event) => setImportText(event.target.value)}
                                    className="h-28"
                                />
                            </Field>
                            <Button size="sm" className="mt-2" onClick={() => void importJson()}>
                                Import JSON
                            </Button>
                        </div>
                    </div>
                </PanelBox>
            )}

            <div className="mt-5 grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-4">
                {panels.map((panel, index) => {
                    if (panel.type === 'section') {
                        return (
                            <div
                                key={index}
                                className="panel-enter mt-3 flex flex-wrap items-baseline justify-between gap-2 border-b border-line pb-2 md:col-span-2 xl:col-span-4"
                                style={{ animationDelay: `${Math.min(index, 10) * 25}ms` }}
                            >
                                <h2 className="font-serif text-3xl leading-none tracking-tight text-ink">
                                    {panel.title}
                                </h2>
                                <span className="font-mono text-[10px] text-faint">{panel.query}</span>
                            </div>
                        );
                    }
                    const span =
                        panel.type === 'text'
                            ? 'md:col-span-2 xl:col-span-4'
                            : panel.type === 'stat' || panel.type === 'gauge'
                              ? 'xl:col-span-1'
                              : 'md:col-span-1 xl:col-span-2';
                    return (
                        <PanelBox
                            key={index}
                            className={cn('panel-enter min-w-0 p-4 transition-colors hover:border-line-strong', span)}
                            style={{ animationDelay: `${Math.min(index, 10) * 25}ms` }}
                        >
                            <div className="mb-3 flex items-center justify-between gap-2 border-b border-line pb-2">
                                <div className="flex min-w-0 flex-wrap items-center gap-2">
                                    <h3 className="truncate text-sm font-medium text-ink">
                                        {panel.title || `Panel ${index + 1}`}
                                    </h3>
                                    <Badge>{panel.type}</Badge>
                                </div>
                                {editing && (
                                    <Button size="sm" variant="danger" onClick={() => removePanel(index)}>
                                        Remove
                                    </Button>
                                )}
                            </div>
                            <PanelView
                                panel={panel}
                                result={results[index]}
                                variables={variables}
                                variableNames={variableNames}
                            />
                        </PanelBox>
                    );
                })}
                {panels.length === 0 && (
                    <div className="md:col-span-2 xl:col-span-4">
                        <EmptyState title="No panels. Edit panels to add one." />
                    </div>
                )}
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
        <Field label={variable.label ?? variable.name} className="min-w-32">
            {variable.type === 'textbox' || options.length === 0 ? (
                <Input value={value} onChange={(event) => onChange(event.target.value)} className="font-mono" />
            ) : (
                <Select value={value} onChange={(event) => onChange(event.target.value)}>
                    {!options.includes(value) && value && <option value={value}>{value}</option>}
                    {options.map((option) => (
                        <option key={option} value={option}>
                            {option}
                        </option>
                    ))}
                </Select>
            )}
        </Field>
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
            <p className="whitespace-pre-wrap text-sm leading-relaxed text-muted">
                {substitute(panel.query ?? panel.text ?? '', variables)}
            </p>
        );
    }
    if (panel.type === 'service-map') {
        if (!result) return <LoadingText />;
        if (result.error) return <p className="font-mono text-[11px] text-danger">{result.error}</p>;
        if (!result.graph) return <LoadingText />;
        return (
            <div className="divide-y divide-line/60 text-xs">
                {(result.graph.edges ?? []).map((edge, index) => (
                    <div key={index} className="flex flex-wrap items-center gap-x-2 gap-y-1 py-1.5 font-mono">
                        <span className="text-accent">{edge.source}</span>
                        <span className="text-faint">→</span>
                        <span className="text-info">{edge.target}</span>
                        <span className="text-muted">{edge.count} req</span>
                        {edge.errorCount > 0 && <span className="text-danger">{edge.errorCount} err</span>}
                        <span className="text-faint">{edge.avgDurationMs.toFixed(1)}ms avg</span>
                    </div>
                ))}
                {(result.graph.edges ?? []).length === 0 && (
                    <p className="py-2 font-mono text-[11px] text-faint">No service edges in selected range.</p>
                )}
            </div>
        );
    }
    if (panel.type === 'trace-list') {
        if (!result) return <LoadingText />;
        if (result.error) return <p className="font-mono text-[11px] text-danger">{result.error}</p>;
        const traces = result.traces ?? [];
        return (
            <div className="overflow-x-auto">
                <table className="w-full min-w-[24rem] text-left text-xs">
                    <thead>
                        <tr className="border-b border-line font-mono text-[10px] text-faint">
                            <th className="py-1.5 pr-3 font-normal">service</th>
                            <th className="py-1.5 pr-3 font-normal">span</th>
                            <th className="py-1.5 text-right font-normal">duration</th>
                        </tr>
                    </thead>
                    <tbody>
                        {traces.map((trace) => (
                            <tr key={trace.traceID} className="border-b border-line/60 last:border-b-0">
                                <td className="py-1.5 pr-3 text-muted">{trace.rootServiceName}</td>
                                <td className="py-1.5 pr-3">
                                    <Link
                                        href={`/explore/traces?trace=${trace.traceID}`}
                                        className="text-accent underline decoration-accent/40 underline-offset-4"
                                    >
                                        {trace.rootTraceName}
                                    </Link>
                                </td>
                                <td className="py-1.5 text-right font-mono tabular-nums text-muted">
                                    {trace.durationMs}ms
                                </td>
                            </tr>
                        ))}
                        {traces.length === 0 && (
                            <tr>
                                <td colSpan={3} className="py-4 text-center text-muted">
                                    No traces.
                                </td>
                            </tr>
                        )}
                    </tbody>
                </table>
            </div>
        );
    }
    if (!result) {
        return <LoadingText />;
    }
    if (result.error) {
        return <p className="font-mono text-[11px] text-danger">{result.error}</p>;
    }
    if (panel.type === 'logs') {
        const lines = (result.logs ?? []).flatMap((stream) =>
            stream.values.map(([ts, line]) => ({ ts: Number(ts), line, labels: stream.stream })),
        );
        lines.sort((a, b) => b.ts - a.ts);
        return (
            <div className="max-h-64 divide-y divide-line/60 overflow-y-auto font-mono text-[11px]">
                {lines.slice(0, 50).map((line, index) => (
                    <div key={index} className="flex gap-2 py-1.5">
                        <span className="shrink-0 text-faint">
                            {new Date(line.ts / 1_000_000).toLocaleTimeString()}
                        </span>
                        <span className="min-w-0 flex-1 break-all text-muted">{line.line}</span>
                    </div>
                ))}
                {lines.length === 0 && <p className="py-2 text-faint">No log lines.</p>}
            </div>
        );
    }
    const series = applyTransformations(result.series ?? [], panel.transformations);
    if (panel.type === 'stat') {
        const last = series[0]?.values[series[0].values.length - 1];
        return (
            <div className="font-serif text-5xl leading-none tabular-nums text-ink">
                {last ? formatNumber(Number(last[1])) : '—'}
                {panel.unit && <span className="ml-1 font-sans text-sm text-muted">{panel.unit}</span>}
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
                <svg viewBox="0 0 120 120" className="size-32">
                    <circle
                        cx="60"
                        cy="60"
                        r={radius}
                        fill="none"
                        strokeWidth="10"
                        style={{ stroke: 'var(--color-line)' }}
                    />
                    <circle
                        cx="60"
                        cy="60"
                        r={radius}
                        fill="none"
                        strokeWidth="10"
                        strokeDasharray={`${circumference * fraction} ${circumference}`}
                        transform="rotate(-90 60 60)"
                        style={{ stroke: 'var(--color-accent)' }}
                    />
                    <text
                        x="60"
                        y="66"
                        textAnchor="middle"
                        fontSize="16"
                        className="font-mono"
                        style={{ fill: 'var(--color-ink)' }}
                    >
                        {formatNumber(last)}
                    </text>
                </svg>
                <span className="font-mono text-[11px] text-muted">{panel.unit ?? ''}</span>
            </div>
        );
    }
    if (panel.type === 'table') {
        return (
            <div className="overflow-x-auto">
                <table className="w-full min-w-[22rem] text-left text-xs">
                    <thead>
                        <tr className="border-b border-line font-mono text-[10px] text-faint">
                            <th className="py-1.5 pr-3 font-normal">series</th>
                            <th className="py-1.5 text-right font-normal">last</th>
                        </tr>
                    </thead>
                    <tbody>
                        {series.map((item, index) => (
                            <tr key={index} className="border-b border-line/60 last:border-b-0">
                                <td className="py-1.5 pr-3 font-mono text-muted">
                                    {item.metric.__name__} {labelText(item.metric)}
                                </td>
                                <td className="py-1.5 text-right font-mono tabular-nums text-ink">
                                    {formatNumber(Number(item.values[item.values.length - 1]?.[1] ?? NaN))}
                                </td>
                            </tr>
                        ))}
                    </tbody>
                </table>
            </div>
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
    if (allTimes.length === 0) return <p className="font-mono text-[11px] text-faint">No data.</p>;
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
                        className="flex-1"
                        style={{
                            background: 'var(--color-accent)',
                            opacity: 0.12 + (count / maxCount) * 0.88,
                        }}
                        title={`${count} samples`}
                    />
                ))}
            </div>
            <div className="mt-1.5 flex justify-between font-mono text-[10px] text-faint">
                <span>{new Date(minTime * 1000).toLocaleTimeString()}</span>
                <span>{new Date(maxTime * 1000).toLocaleTimeString()}</span>
                {series.length > 10 && <span className="text-faint">Showing 10 of {series.length} series</span>}
            </div>
        </div>
    );
}

function Sparkline({ series, variableNames: _variableNames }: { series: MatrixSeries[]; variableNames: string[] }) {
    if (series.length === 0) return <p className="font-mono text-[11px] text-faint">No data.</p>;
    const width = 480;
    const height = 140;
    const padding = 8;
    const allTimes = series.flatMap((item) => item.values.map(([time]) => time)).filter(Number.isFinite);
    const allValues = series.flatMap((item) => item.values.map(([, value]) => Number(value))).filter(Number.isFinite);
    if (allTimes.length === 0 || allValues.length === 0) {
        return <p className="font-mono text-[11px] text-faint">No finite data.</p>;
    }
    const minTime = Math.min(...allTimes);
    const maxTime = Math.max(...allTimes);
    const minValue = Math.min(...allValues);
    const maxValue = Math.max(...allValues);
    const spanTime = maxTime - minTime || 1;
    const spanValue = maxValue - minValue || 1;
    const flat = maxValue === minValue;
    const x = (time: number) => padding + ((time - minTime) / spanTime) * (width - padding * 2);
    const y = (value: number) =>
        flat ? height / 2 : height - padding - ((value - minValue) / spanValue) * (height - padding * 2);
    const firstPoints = series[0].values
        .filter(([time, value]) => Number.isFinite(time) && Number.isFinite(Number(value)))
        .map(([time, value]) => [x(time), y(Number(value))] as const);
    const areaPoints =
        firstPoints.length > 1
            ? [
                  `${firstPoints[0][0]},${height - padding}`,
                  ...firstPoints.map(([px, py]) => `${px},${py}`),
                  `${firstPoints[firstPoints.length - 1][0]},${height - padding}`,
              ].join(' ')
            : '';
    return (
        <div>
            <svg viewBox={`0 0 ${width} ${height}`} className="h-36 w-full" role="img" aria-label="Panel chart">
                {[0.25, 0.5, 0.75].map((fraction) => (
                    <line
                        key={fraction}
                        x1={padding}
                        y1={padding + fraction * (height - padding * 2)}
                        x2={width - padding}
                        y2={padding + fraction * (height - padding * 2)}
                        style={{ stroke: 'var(--color-line)', strokeDasharray: '2 5' }}
                    />
                ))}
                {areaPoints && <polygon points={areaPoints} style={{ fill: CHART_COLORS[0], opacity: 0.09 }} />}
                {series.slice(0, 10).map((item, index) => (
                    <polyline
                        key={index}
                        fill="none"
                        strokeWidth="1.5"
                        style={{ stroke: CHART_COLORS[index % CHART_COLORS.length] }}
                        points={item.values
                            .filter(([time, value]) => Number.isFinite(time) && Number.isFinite(Number(value)))
                            .map(([time, value]) => `${x(time)},${y(Number(value))}`)
                            .join(' ')}
                    />
                ))}
            </svg>
            <div className="mt-1.5 flex flex-wrap gap-x-3 gap-y-1 font-mono text-[10px] text-muted">
                {series.slice(0, 10).map((item, index) => (
                    <span key={index} className="flex min-w-0 items-center gap-1.5">
                        <span
                            className="inline-block size-2 shrink-0"
                            style={{ background: CHART_COLORS[index % CHART_COLORS.length] }}
                        />
                        <span className="truncate">
                            {item.metric.__name__ ? `${item.metric.__name__} ` : ''}
                            {labelText(item.metric)}
                        </span>
                    </span>
                ))}
                {series.length > 10 && <span className="text-faint">Showing 10 of {series.length} series</span>}
            </div>
        </div>
    );
}
