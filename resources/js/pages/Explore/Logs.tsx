import { useEffect, useState } from 'react';

import Layout from '../../components/Layout';
import { api } from '../../lib/api';
import { useQueryHistory } from '../../lib/history';

interface LogStream {
    stream: Record<string, string>;
    values: [string, string][];
}

interface LokiResponse {
    status: string;
    data?: {
        resultType: string;
        result: LogStream[] | { metric: Record<string, string>; values: [number, string][] }[];
    };
}

interface LogLine {
    ts: number;
    labels: Record<string, string>;
    line: string;
}

function labelText(labels: Record<string, string>): string {
    return Object.entries(labels)
        .filter(([key]) => key !== '__name__')
        .map(([key, value]) => `${key}="${value}"`)
        .join(', ');
}

function traceIdOf(line: string): string | null {
    const match = line.match(/trace_id["']?\s*[:=]\s*["']?([0-9a-f]{32})/i);
    return match ? match[1] : null;
}

export default function Logs() {
    const [query, setQuery] = useState('{job="api"}');
    const [minutes, setMinutes] = useState(60);
    const [lines, setLines] = useState<LogLine[]>([]);
    const [error, setError] = useState<string | null>(null);
    const [loading, setLoading] = useState(false);
    const [matrix, setMatrix] = useState<{ metric: Record<string, string>; values: [number, string][] }[] | null>(null);
    const [live, setLive] = useState(false);
    const { history, remember, clear } = useQueryHistory('logs');

    useEffect(() => {
        if (!live) return;
        const timer = window.setInterval(() => {
            void run();
        }, 5000);
        return () => window.clearInterval(timer);
    }, [live, query, minutes]);

    async function run() {
        remember(query);
        setLoading(true);
        setError(null);
        setMatrix(null);
        const end = Date.now() * 1_000_000;
        const start = end - minutes * 60 * 1_000_000_000;
        try {
            const response = await api<LokiResponse>(
                `/loki/api/v1/query_range?query=${encodeURIComponent(query)}&start=${start}&end=${end}&limit=200&direction=backward`,
            );
            if (response.status !== 'success') {
                throw new Error('query failed');
            }
            const result = response.data?.result ?? [];
            if (!query.trimStart().startsWith('{')) {
                setMatrix(result as { metric: Record<string, string>; values: [number, string][] }[]);
                setLines([]);
                return;
            }
            const collected: LogLine[] = [];
            for (const stream of result as LogStream[]) {
                for (const [ts, line] of stream.values) {
                    collected.push({ ts: Number(ts), labels: stream.stream, line });
                }
            }
            collected.sort((a, b) => b.ts - a.ts);
            setLines(collected);
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
            setLines([]);
        } finally {
            setLoading(false);
        }
    }

    return (
        <Layout title="Logs">
            <div className="flex flex-wrap items-center gap-2">
                <input
                    value={query}
                    onChange={(event) => setQuery(event.target.value)}
                    onKeyDown={(event) => event.key === 'Enter' && run()}
                    placeholder='{job="api"} |= "error" | json | level="error"'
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
                    onClick={run}
                    disabled={loading}
                    className="rounded-md bg-emerald-600 px-4 py-1.5 text-sm font-medium text-white hover:bg-emerald-500 disabled:opacity-50"
                >
                    {loading ? 'Querying…' : 'Run'}
                </button>
                <button
                    onClick={() => setLive(!live)}
                    className={`rounded-md border px-3 py-1.5 text-sm ${
                        live
                            ? 'border-emerald-600 bg-emerald-950 text-emerald-300'
                            : 'border-slate-700 text-slate-300 hover:bg-slate-800'
                    }`}
                >
                    {live ? 'Live tail: on' : 'Live tail'}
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

            {matrix && (
                <div className="mt-6 overflow-hidden rounded-lg border border-slate-800">
                    <table className="w-full text-left text-sm">
                        <thead className="bg-slate-900 text-xs uppercase text-slate-500">
                            <tr>
                                <th className="px-3 py-2">Metric</th>
                                <th className="px-3 py-2">Points</th>
                                <th className="px-3 py-2">Last</th>
                            </tr>
                        </thead>
                        <tbody>
                            {matrix.map((item, index) => (
                                <tr key={index} className="border-t border-slate-800">
                                    <td className="px-3 py-2 font-mono text-xs">{labelText(item.metric)}</td>
                                    <td className="px-3 py-2">{item.values.length}</td>
                                    <td className="px-3 py-2 font-mono">
                                        {item.values[item.values.length - 1]?.[1] ?? '—'}
                                    </td>
                                </tr>
                            ))}
                        </tbody>
                    </table>
                </div>
            )}

            <div className="mt-6 space-y-1 font-mono text-xs">
                {lines.map((line, index) => {
                    const traceId = traceIdOf(line.line);
                    return (
                        <div
                            key={index}
                            className="flex gap-3 rounded border border-slate-800/70 bg-slate-900/40 px-2 py-1.5"
                        >
                            <span className="shrink-0 text-slate-500">
                                {new Date(line.ts / 1_000_000).toLocaleTimeString()}
                            </span>
                            <span className="shrink-0 text-sky-400">{labelText(line.labels)}</span>
                            <span className="min-w-0 flex-1 whitespace-pre-wrap break-all text-slate-200">
                                {line.line}
                            </span>
                            {traceId && (
                                <a
                                    href={`/explore/traces?trace=${traceId}`}
                                    className="shrink-0 text-emerald-400 underline"
                                >
                                    trace
                                </a>
                            )}
                        </div>
                    );
                })}
                {lines.length === 0 && !loading && !error && !matrix && <p className="text-slate-500">No log lines.</p>}
            </div>
        </Layout>
    );
}
