import { useEffect, useRef, useState } from 'react';
import { Link } from '@inertiajs/react';

import Layout from '../../components/Layout';
import { Button, EmptyState, ErrorBanner, Panel, SectionHeader, Select, cn, inputClass } from '../../components/ui';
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
    const match = line.match(/(?:trace_id|traceId)["']?\s*[:=]\s*["']?([0-9a-f]{32})/i);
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
    const [limit, setLimit] = useState(200);
    const inFlight = useRef(false);
    const { history, remember, clear } = useQueryHistory('logs');

    useEffect(() => {
        if (!live) return;
        const timer = window.setInterval(() => {
            void run(true);
        }, 5000);
        return () => window.clearInterval(timer);
    }, [live, query, minutes, limit]);

    async function run(quiet = false) {
        if (inFlight.current) return;
        inFlight.current = true;
        if (!quiet) {
            remember(query);
            setLoading(true);
        }
        setError(null);
        setMatrix(null);
        const end = Date.now() * 1_000_000;
        const start = end - minutes * 60 * 1_000_000_000;
        try {
            const response = await api<LokiResponse>(
                `/loki/api/v1/query_range?query=${encodeURIComponent(query)}&start=${start}&end=${end}&limit=${limit}&direction=backward`,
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
            inFlight.current = false;
            if (!quiet) setLoading(false);
        }
    }

    return (
        <Layout title="Logs">
            <Panel className="p-4 sm:p-5">
                <div className="flex flex-col gap-3 lg:flex-row lg:items-end">
                    <label className="min-w-0 flex-1">
                        <span className="mb-1 block font-mono text-[10px] tracking-[0.04em] text-faint">logql</span>
                        <input
                            value={query}
                            onChange={(event) => setQuery(event.target.value)}
                            onKeyDown={(event) => event.key === 'Enter' && void run()}
                            placeholder='{job="api"} |= "error" | json | level="error"'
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
                        <label className="w-24">
                            <span className="mb-1 block font-mono text-[10px] tracking-[0.04em] text-faint">limit</span>
                            <Select value={limit} onChange={(event) => setLimit(Number(event.target.value))}>
                                <option value={100}>100</option>
                                <option value={200}>200</option>
                                <option value={500}>500</option>
                                <option value={1000}>1000</option>
                            </Select>
                        </label>
                        <Button variant="primary" onClick={() => void run()} disabled={loading}>
                            {loading ? 'Querying…' : 'Run query'}
                        </Button>
                        <Button
                            variant="secondary"
                            onClick={() => setLive(!live)}
                            className={live ? 'border-accent/60 bg-accent-soft text-accent' : ''}
                        >
                            <span
                                className={cn(
                                    'inline-block size-1.5 rounded-full',
                                    live ? 'live-dot bg-accent' : 'bg-faint',
                                )}
                            />
                            {live ? 'Live tail on' : 'Live tail'}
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

            {matrix && (
                <Panel className="mt-5">
                    <div className="px-4 pt-4 sm:px-5">
                        <SectionHeader title="Query result" meta={`${matrix.length} series`} />
                    </div>
                    <div className="overflow-x-auto">
                        <table className="w-full min-w-[32rem] text-left text-sm">
                            <thead>
                                <tr className="border-b border-line font-mono text-[10px] text-faint">
                                    <th className="px-4 py-2.5 font-normal">metric</th>
                                    <th className="px-4 py-2.5 text-right font-normal">points</th>
                                    <th className="px-4 py-2.5 text-right font-normal">last</th>
                                </tr>
                            </thead>
                            <tbody>
                                {matrix.map((item, index) => (
                                    <tr
                                        key={index}
                                        className="border-b border-line/70 last:border-b-0 hover:bg-raised/60"
                                    >
                                        <td className="px-4 py-2.5 font-mono text-xs text-muted">
                                            {labelText(item.metric)}
                                        </td>
                                        <td className="px-4 py-2.5 text-right font-mono text-xs tabular-nums text-muted">
                                            {item.values.length}
                                        </td>
                                        <td className="px-4 py-2.5 text-right font-mono text-xs tabular-nums text-ink">
                                            {item.values[item.values.length - 1]?.[1] ?? '—'}
                                        </td>
                                    </tr>
                                ))}
                            </tbody>
                        </table>
                    </div>
                </Panel>
            )}

            <Panel className="mt-5">
                <div className="px-4 pt-4 sm:px-5">
                    <SectionHeader title="Stream" meta={`${lines.length} lines`} />
                </div>
                <div className="divide-y divide-line/70 font-mono text-xs">
                    {lines.map((line, index) => {
                        const traceId = traceIdOf(line.line);
                        return (
                            <div
                                key={index}
                                className="flex flex-wrap gap-x-3 gap-y-1 px-4 py-2 hover:bg-raised/60 sm:flex-nowrap sm:px-5"
                            >
                                <span className="shrink-0 text-faint">
                                    {new Date(line.ts / 1_000_000).toLocaleTimeString()}
                                </span>
                                <span className="min-w-0 max-w-full shrink-0 break-all text-info sm:max-w-xs sm:truncate">
                                    {labelText(line.labels)}
                                </span>
                                <span className="min-w-0 flex-1 whitespace-pre-wrap break-all text-ink">
                                    {line.line}
                                </span>
                                {traceId && (
                                    <Link
                                        href={`/explore/traces?trace=${traceId}`}
                                        className="shrink-0 text-accent underline decoration-accent/50 underline-offset-4"
                                    >
                                        trace
                                    </Link>
                                )}
                            </div>
                        );
                    })}
                    {lines.length === 0 && !loading && !error && !matrix && (
                        <div className="p-4 sm:p-5">
                            <EmptyState title="No log lines.">
                                Run a LogQL query or turn on live tail to stream new lines.
                            </EmptyState>
                        </div>
                    )}
                </div>
            </Panel>
        </Layout>
    );
}
