import { useEffect, useState } from 'react';

import Layout from '../../components/Layout';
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

function flatten(batches: OtlpBatch[]): SpanView[] {
    const spans: SpanView[] = [];
    for (const batch of batches) {
        const resource = attrMap(batch.resource?.attributes);
        const service = resource['service.name'] ?? 'unknown';
        for (const scope of batch.scopeSpans ?? []) {
            for (const span of scope.spans ?? []) {
                const startNs = Number(span.startTimeUnixNano);
                const endNs = Number(span.endTimeUnixNano);
                spans.push({ ...span, service, startNs, durationNs: Math.max(0, endNs - startNs) });
            }
        }
    }
    spans.sort((a, b) => a.startNs - b.startNs);
    return spans;
}

export default function Traces() {
    const [query, setQuery] = useState('');
    const [minutes, setMinutes] = useState(60);
    const [traces, setTraces] = useState<TraceSummary[]>([]);
    const [spans, setSpans] = useState<SpanView[]>([]);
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
            <div className="flex flex-wrap items-center gap-2">
                <input
                    value={query}
                    onChange={(event) => setQuery(event.target.value)}
                    onKeyDown={(event) => event.key === 'Enter' && search()}
                    placeholder='{resource.service.name="api" && status = error}'
                    className="min-w-96 flex-1 rounded-md border border-slate-700 bg-slate-900 px-3 py-1.5 font-mono text-sm"
                />
                <select
                    value={minutes}
                    onChange={(event) => setMinutes(Number(event.target.value))}
                    className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1.5 text-sm"
                >
                    <option value={15}>Last 15m</option>
                    <option value={60}>Last 1h</option>
                    <option value={360}>Last 6h</option>
                    <option value={1440}>Last 24h</option>
                </select>
                <button
                    onClick={search}
                    disabled={loading}
                    className="rounded-md bg-emerald-600 px-4 py-1.5 text-sm font-medium text-white hover:bg-emerald-500 disabled:opacity-50"
                >
                    {loading ? 'Searching…' : 'Search'}
                </button>
            </div>

            {history.length > 0 && (
                <div className="mt-3 flex flex-wrap items-center gap-1 text-xs">
                    <span className="text-slate-500">History:</span>
                    {history.slice(0, 8).map((item) => (
                        <button
                            key={item}
                            onClick={() => setQuery(item)}
                            className="max-w-64 truncate rounded border border-slate-800 px-2 py-0.5 font-mono text-slate-400 hover:bg-slate-800"
                            title={item}
                        >
                            {item}
                        </button>
                    ))}
                    <button onClick={clear} className="text-slate-600 hover:text-slate-400">
                        clear
                    </button>
                </div>
            )}
            {error && (
                <div className="mt-4 rounded-md border border-red-900 bg-red-950/50 px-3 py-2 text-sm text-red-300">
                    {error}
                </div>
            )}

            <div className="mt-6 grid grid-cols-1 gap-6 lg:grid-cols-5">
                <div className="overflow-hidden rounded-lg border border-slate-800 lg:col-span-2">
                    <table className="w-full text-left text-sm">
                        <thead className="bg-slate-900 text-xs uppercase text-slate-500">
                            <tr>
                                <th className="px-3 py-2">Service</th>
                                <th className="px-3 py-2">Root span</th>
                                <th className="px-3 py-2">Duration</th>
                                <th className="px-3 py-2">Spans</th>
                            </tr>
                        </thead>
                        <tbody>
                            {traces.map((trace) => (
                                <tr
                                    key={trace.traceID}
                                    onClick={() => void openTrace(trace.traceID)}
                                    className={`cursor-pointer border-t border-slate-800 hover:bg-slate-800/50 ${
                                        selected === trace.traceID ? 'bg-slate-800/70' : ''
                                    }`}
                                >
                                    <td className="px-3 py-2">{trace.rootServiceName}</td>
                                    <td className="px-3 py-2">{trace.rootTraceName}</td>
                                    <td className="px-3 py-2 font-mono">{trace.durationMs}ms</td>
                                    <td className="px-3 py-2">
                                        {trace.spanCount}
                                        {trace.errorCount > 0 && (
                                            <span className="ml-1 text-red-400">({trace.errorCount} err)</span>
                                        )}
                                    </td>
                                </tr>
                            ))}
                            {traces.length === 0 && !loading && (
                                <tr>
                                    <td className="px-3 py-3 text-slate-500" colSpan={4}>
                                        No traces.
                                    </td>
                                </tr>
                            )}
                        </tbody>
                    </table>
                </div>

                <div className="lg:col-span-3">
                    {spans.length > 0 ? (
                        <div className="space-y-1">
                            {spans.map((span) => {
                                const offset = ((span.startNs - traceStart) / traceDuration) * 100;
                                const width = Math.max(1, (span.durationNs / traceDuration) * 100);
                                const attributes = attrMap(span.attributes);
                                return (
                                    <div key={span.spanId} className="rounded border border-slate-800 px-2 py-1.5">
                                        <div className="flex items-center justify-between text-xs">
                                            <span className="font-medium text-slate-200">
                                                {span.service} · {span.name}
                                            </span>
                                            <span className="font-mono text-slate-400">
                                                {(span.durationNs / 1_000_000).toFixed(2)}ms
                                            </span>
                                        </div>
                                        <div className="mt-1 h-2 w-full rounded bg-slate-800">
                                            <div
                                                className={`h-2 rounded ${
                                                    span.status?.code === 2 ? 'bg-red-500' : 'bg-emerald-500'
                                                }`}
                                                style={{ marginLeft: `${offset}%`, width: `${width}%` }}
                                            />
                                        </div>
                                        {Object.keys(attributes).length > 0 && (
                                            <div className="mt-1 flex flex-wrap gap-1 text-[10px] text-slate-500">
                                                {Object.entries(attributes).map(([key, value]) => (
                                                    <span
                                                        key={key}
                                                        className="rounded bg-slate-800 px-1 py-0.5 font-mono"
                                                    >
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
                        <p className="text-sm text-slate-500">Select a trace to see its waterfall.</p>
                    )}
                </div>
            </div>
        </Layout>
    );
}
