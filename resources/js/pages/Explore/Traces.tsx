import { useEffect, useState } from 'react';

import Layout from '../../components/Layout';
import { Button, EmptyState, ErrorBanner, Panel, SectionHeader, Select, cn, inputClass } from '../../components/ui';
import { api } from '../../lib/api';
import { useQueryHistory } from '../../lib/history';

interface TraceSummary {
    traceID: string;
    rootServiceName: string;
    rootTraceName: string;
    startTimeUnixNano: string;
    durationMs: number;
    spanCount: number;
    errorCount: number;
}

interface OtlpSpan {
    traceId: string;
    spanId: string;
    parentSpanId: string;
    name: string;
    kind: number;
    startTimeUnixNano: string;
    endTimeUnixNano: string;
    attributes: { key: string; value: unknown }[];
    status?: { code?: number; message?: string };
}

interface OtlpBatch {
    resource?: { attributes?: { key: string; value: unknown }[] };
    scopeSpans?: { scope?: { name?: string }; spans: OtlpSpan[] }[];
}

interface SpanView extends OtlpSpan {
    service: string;
    startNs: number;
    durationNs: number;
}

function attrValue(value: unknown): string {
    if (value && typeof value === 'object') {
        const record = value as Record<string, unknown>;
        for (const key of ['stringValue', 'intValue', 'doubleValue', 'boolValue']) {
            if (key in record) return String(record[key]);
        }
        return JSON.stringify(value);
    }
    return String(value);
}

function attrMap(attributes: { key: string; value: unknown }[] | undefined): Record<string, string> {
    const out: Record<string, string> = {};
    for (const attribute of attributes ?? []) {
        out[attribute.key] = attrValue(attribute.value);
    }
    return out;
}

function flatten(batches: OtlpBatch[]): (SpanView & { depth: number })[] {
    const raw: SpanView[] = [];
    for (const batch of batches) {
        const resource = attrMap(batch.resource?.attributes);
        const service = resource['service.name'] ?? 'unknown';
        for (const scope of batch.scopeSpans ?? []) {
            for (const span of scope.spans ?? []) {
                const startNs = Number(span.startTimeUnixNano);
                const endNs = Number(span.endTimeUnixNano);
                raw.push({ ...span, service, startNs, durationNs: Math.max(0, endNs - startNs) });
            }
        }
    }
    raw.sort((a, b) => a.startNs - b.startNs);
    const ids = new Set(raw.map((s) => s.spanId));
    const children = new Map<string, SpanView[]>();
    const roots: SpanView[] = [];
    for (const span of raw) {
        const parent = span.parentSpanId;
        if (parent && ids.has(parent)) {
            const list = children.get(parent) ?? [];
            list.push(span);
            children.set(parent, list);
        } else {
            roots.push(span);
        }
    }
    const ordered: (SpanView & { depth: number })[] = [];
    const visited = new Set<string>();
    function visit(span: SpanView, depth: number) {
        if (visited.has(span.spanId)) return;
        visited.add(span.spanId);
        ordered.push({ ...span, depth });
        for (const child of children.get(span.spanId) ?? []) {
            visit(child, depth + 1);
        }
    }
    for (const root of roots) {
        visit(root, 0);
    }
    for (const span of raw) {
        visit(span, 0);
    }
    return ordered;
}

export default function Traces() {
    const [query, setQuery] = useState('');
    const [minutes, setMinutes] = useState(60);
    const [traces, setTraces] = useState<TraceSummary[]>([]);
    const [spans, setSpans] = useState<(SpanView & { depth: number })[]>([]);
    const [selected, setSelected] = useState<string | null>(null);
    const [error, setError] = useState<string | null>(null);
    const [loading, setLoading] = useState(false);
    const { history, remember, clear } = useQueryHistory('traces');

    async function search() {
        remember(query);
        setLoading(true);
        setError(null);
        setSpans([]);
        setSelected(null);
        const end = Date.now() * 1_000_000;
        const start = end - minutes * 60 * 1_000_000_000;
        try {
            const response = await api<{ traces: TraceSummary[] }>(
                `/api/search?q=${encodeURIComponent(query)}&start=${start}&end=${end}&limit=50`,
            );
            setTraces(response.traces ?? []);
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
            setTraces([]);
        } finally {
            setLoading(false);
        }
    }

    async function openTrace(traceId: string) {
        setSelected(traceId);
        setError(null);
        try {
            const response = await api<{ batches: OtlpBatch[] }>(`/api/traces/${traceId}`);
            setSpans(flatten(response.batches ?? []));
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
            setSpans([]);
        }
    }

    useEffect(() => {
        const trace = new URLSearchParams(window.location.search).get('trace');
        if (trace) {
            void openTrace(trace);
        }
    }, []);

    const traceStart = spans.length > 0 ? Math.min(...spans.map((span) => span.startNs)) : 0;
    const traceEnd = spans.length > 0 ? Math.max(...spans.map((span) => span.startNs + span.durationNs)) : 0;
    const traceDuration = Math.max(1, traceEnd - traceStart);

    return (
        <Layout title="Traces">
            <Panel className="p-4 sm:p-5">
                <div className="flex flex-col gap-3 lg:flex-row lg:items-end">
                    <label className="min-w-0 flex-1">
                        <span className="mb-1 block font-mono text-[10px] tracking-[0.04em] text-faint">traceql</span>
                        <input
                            value={query}
                            onChange={(event) => setQuery(event.target.value)}
                            onKeyDown={(event) => event.key === 'Enter' && search()}
                            placeholder='{resource.service.name="api" && status = error}'
                            className={cn(inputClass, 'font-mono')}
                        />
                    </label>
                    <div className="flex flex-wrap items-end gap-3">
                        <label className="w-32">
                            <span className="mb-1 block font-mono text-[10px] tracking-[0.04em] text-faint">range</span>
                            <Select value={minutes} onChange={(event) => setMinutes(Number(event.target.value))}>
                                <option value={15}>Last 15m</option>
                                <option value={60}>Last 1h</option>
                                <option value={360}>Last 6h</option>
                                <option value={1440}>Last 24h</option>
                            </Select>
                        </label>
                        <Button variant="primary" onClick={search} disabled={loading}>
                            {loading ? 'Searching…' : 'Search traces'}
                        </Button>
                    </div>
                </div>
                {history.length > 0 && (
                    <div className="mt-3 flex flex-wrap items-center gap-1.5 border-t border-line pt-3 font-mono text-[10px]">
                        <span className="mr-1 text-faint">history</span>
                        {history.slice(0, 8).map((item) => (
                            <button
                                key={item}
                                type="button"
                                onClick={() => setQuery(item)}
                                className="max-w-64 truncate border border-line px-2 py-0.5 text-muted transition-colors hover:border-line-strong hover:text-ink"
                                title={item}
                            >
                                {item}
                            </button>
                        ))}
                        <button
                            type="button"
                            onClick={clear}
                            className="ml-1 text-faint transition-colors hover:text-ink"
                        >
                            clear
                        </button>
                    </div>
                )}
            </Panel>

            <ErrorBanner message={error} />

            <div className="mt-5 grid grid-cols-1 gap-5 lg:grid-cols-5">
                <Panel className="panel-enter min-w-0 lg:col-span-2">
                    <div className="px-4 pt-4">
                        <SectionHeader title="Traces" meta={`${traces.length} found`} />
                    </div>
                    <div className="overflow-x-auto">
                        <table className="w-full min-w-[30rem] text-left text-sm">
                            <thead>
                                <tr className="border-b border-line font-mono text-[10px] text-faint">
                                    <th className="px-4 py-2.5 font-normal">service</th>
                                    <th className="px-4 py-2.5 font-normal">root span</th>
                                    <th className="px-4 py-2.5 text-right font-normal">duration</th>
                                    <th className="px-4 py-2.5 text-right font-normal">spans</th>
                                </tr>
                            </thead>
                            <tbody>
                                {traces.map((trace) => (
                                    <tr
                                        key={trace.traceID}
                                        onClick={() => void openTrace(trace.traceID)}
                                        className={cn(
                                            'cursor-pointer border-b border-line/70 last:border-b-0 hover:bg-raised/70',
                                            selected === trace.traceID && 'bg-raised',
                                        )}
                                    >
                                        <td
                                            className={cn(
                                                'border-l-2 px-4 py-2.5 text-xs',
                                                selected === trace.traceID
                                                    ? 'border-l-accent text-ink'
                                                    : 'border-l-transparent text-muted',
                                            )}
                                        >
                                            {trace.rootServiceName}
                                        </td>
                                        <td className="px-4 py-2.5 text-xs text-ink">{trace.rootTraceName}</td>
                                        <td className="px-4 py-2.5 text-right font-mono text-xs tabular-nums text-muted">
                                            {trace.durationMs}ms
                                        </td>
                                        <td className="px-4 py-2.5 text-right font-mono text-xs tabular-nums text-muted">
                                            {trace.spanCount}
                                            {trace.errorCount > 0 && (
                                                <span className="ml-1 text-danger">({trace.errorCount} err)</span>
                                            )}
                                        </td>
                                    </tr>
                                ))}
                                {traces.length === 0 && !loading && (
                                    <tr>
                                        <td colSpan={4} className="px-4 py-8 text-center text-sm text-muted">
                                            No traces. Search by service or trace attributes.
                                        </td>
                                    </tr>
                                )}
                            </tbody>
                        </table>
                    </div>
                </Panel>

                <Panel className="panel-enter min-w-0 lg:col-span-3">
                    <div className="px-4 pt-4">
                        <SectionHeader
                            title="Waterfall"
                            meta={selected ? selected.slice(0, 16) : `${spans.length} spans`}
                        />
                    </div>
                    <div className="p-4 pt-0">
                        {spans.length > 0 ? (
                            <div className="space-y-1.5">
                                {spans.map((span) => {
                                    const rawOffset = ((span.startNs - traceStart) / traceDuration) * 100;
                                    const offset = Math.max(0, Math.min(99, rawOffset));
                                    const rawWidth = Math.max(1, (span.durationNs / traceDuration) * 100);
                                    const width = Math.min(100 - offset, rawWidth);
                                    const attributes = attrMap(span.attributes);
                                    return (
                                        <div
                                            key={span.spanId}
                                            className="border border-line px-3 py-2"
                                            style={{ marginLeft: `${Math.min(span.depth * 14, 84)}px` }}
                                        >
                                            <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                                                <span className="min-w-0 text-ink">
                                                    <span className="text-muted">{span.service}</span> · {span.name}
                                                </span>
                                                <span className="font-mono text-[11px] tabular-nums text-muted">
                                                    {(span.durationNs / 1_000_000).toFixed(2)}ms
                                                </span>
                                            </div>
                                            {span.status?.message && (
                                                <p className="mt-1 font-mono text-[10px] text-danger">
                                                    {span.status.message}
                                                </p>
                                            )}
                                            <div className="mt-2 h-1.5 w-full bg-sunken">
                                                <div
                                                    className={cn(
                                                        'h-1.5',
                                                        span.status?.code === 2 ? 'bg-danger' : 'bg-accent',
                                                    )}
                                                    style={{ marginLeft: `${offset}%`, width: `${width}%` }}
                                                />
                                            </div>
                                            {Object.keys(attributes).length > 0 && (
                                                <div className="mt-2 flex flex-wrap gap-1 font-mono text-[10px] text-faint">
                                                    {Object.entries(attributes).map(([key, value]) => (
                                                        <span key={key} className="border border-line px-1.5 py-0.5">
                                                            {key}={value}
                                                        </span>
                                                    ))}
                                                </div>
                                            )}
                                        </div>
                                    );
                                })}
                            </div>
                        ) : (
                            <EmptyState title="Select a trace to see its waterfall." />
                        )}
                    </div>
                </Panel>
            </div>
        </Layout>
    );
}
