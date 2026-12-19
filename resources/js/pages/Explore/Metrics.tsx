import { useState } from 'react';

import Layout from '../../components/Layout';
import { api, formatNumber, formatTime } from '../../lib/api';
import { useQueryHistory } from '../../lib/history';

interface MatrixSeries {
    metric: Record<string, string>;
    values: [number, string][];
}

interface QueryResponse {
    status: string;
    data?: { resultType: string; result: MatrixSeries[] };
    error?: string;
}

function labelText(metric: Record<string, string>): string {
    const entries = Object.entries(metric).filter(([key]) => key !== '__name__');
    if (entries.length === 0) return metric.__name__ ?? '';
    return entries.map(([key, value]) => `${key}="${value}"`).join(', ');
}

export default function Metrics() {
    const [query, setQuery] = useState('up');
    const [minutes, setMinutes] = useState(60);
    const [series, setSeries] = useState<MatrixSeries[]>([]);
    const [error, setError] = useState<string | null>(null);
    const [loading, setLoading] = useState(false);
    const { history, remember, clear } = useQueryHistory('metrics');

    async function run() {
        remember(query);
        setLoading(true);
        setError(null);
        const end = Math.floor(Date.now() / 1000);
        const start = end - minutes * 60;
        const step = Math.max(15, Math.floor((minutes * 60) / 120));
        try {
            const response = await api<QueryResponse>(
                `/api/v1/query_range?query=${encodeURIComponent(query)}&start=${start}&end=${end}&step=${step}s`,
            );
            if (response.status !== 'success') {
                throw new Error(response.error ?? 'query failed');
            }
            setSeries(response.data?.result ?? []);
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
            setSeries([]);
        } finally {
            setLoading(false);
        }
    }

    return (
        <Layout title="Metrics">
            <div className="flex flex-wrap items-center gap-2">
                <input
                    value={query}
                    onChange={(event) => setQuery(event.target.value)}
                    onKeyDown={(event) => event.key === 'Enter' && run()}
                    placeholder="sum by (job) (rate(http_requests_total[5m]))"
                    className="min-w-80 flex-1 rounded-md border border-slate-700 bg-slate-900 px-3 py-1.5 font-mono text-sm"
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
                    {loading ? 'Running…' : 'Run'}
                </button>
            </div>

            {history.length > 0 && (
                <div className="mt-3 flex flex-wrap items-center gap-1 text-xs">
                    <span className="text-slate-500">History:</span>
                    {history.slice(0, 8).map((item) => (
                        <button
                            key={item}
                            onClick={() => {
                                setQuery(item);
                                setLoading(false);
                            }}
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

            {series.length > 0 && <Chart series={series} />}

            <div className="mt-6 overflow-hidden rounded-lg border border-slate-800">
                <table className="w-full text-left text-sm">
                    <thead className="bg-slate-900 text-xs uppercase text-slate-500">
                        <tr>
                            <th className="px-3 py-2">Series</th>
                            <th className="px-3 py-2">Points</th>
                            <th className="px-3 py-2">Last</th>
                        </tr>
                    </thead>
                    <tbody>
                        {series.map((item, index) => {
                            const last = item.values[item.values.length - 1];
                            return (
                                <tr key={index} className="border-t border-slate-800">
                                    <td className="px-3 py-2 font-mono text-xs text-slate-300">
                                        {item.metric.__name__} {labelText(item.metric) && `{${labelText(item.metric)}}`}
                                    </td>
                                    <td className="px-3 py-2">{item.values.length}</td>
                                    <td className="px-3 py-2 font-mono">
                                        {last ? formatNumber(Number(last[1])) : '—'}
                                    </td>
                                </tr>
                            );
                        })}
                        {series.length === 0 && !loading && (
                            <tr>
                                <td className="px-3 py-3 text-slate-500" colSpan={3}>
                                    No results.
                                </td>
                            </tr>
                        )}
                    </tbody>
                </table>
            </div>
        </Layout>
    );
}

const COLORS = ['#34d399', '#60a5fa', '#f59e0b', '#f472b6', '#a78bfa', '#f87171', '#2dd4bf'];

function Chart({ series }: { series: MatrixSeries[] }) {
    const width = 900;
    const height = 260;
    const padding = 36;
    const allTimes = series.flatMap((item) => item.values.map(([time]) => time));
    const allValues = series.flatMap((item) => item.values.map(([, value]) => Number(value)));
    if (allTimes.length === 0) return null;
    const minTime = Math.min(...allTimes);
    const maxTime = Math.max(...allTimes);
    const minValue = Math.min(...allValues);
    const maxValue = Math.max(...allValues);
    const spanTime = maxTime - minTime || 1;
    const spanValue = maxValue - minValue || 1;
    const x = (time: number) => padding + ((time - minTime) / spanTime) * (width - padding * 2);
    const y = (value: number) => height - padding - ((value - minValue) / spanValue) * (height - padding * 2);

    return (
        <div className="mt-4 overflow-x-auto rounded-lg border border-slate-800 bg-slate-900/40 p-3">
            <svg viewBox={`0 0 ${width} ${height}`} className="h-64 w-full">
                <line x1={padding} y1={height - padding} x2={width - padding} y2={height - padding} stroke="#334155" />
                <line x1={padding} y1={padding} x2={padding} y2={height - padding} stroke="#334155" />
                <text x={padding} y={height - 10} fill="#64748b" fontSize="10">
                    {formatTime(minTime * 1000)}
                </text>
                <text x={width - padding - 50} y={height - 10} fill="#64748b" fontSize="10">
                    {formatTime(maxTime * 1000)}
                </text>
                <text x={4} y={padding + 4} fill="#64748b" fontSize="10">
                    {formatNumber(maxValue)}
                </text>
                <text x={4} y={height - padding} fill="#64748b" fontSize="10">
                    {formatNumber(minValue)}
                </text>
                {series.slice(0, 20).map((item, index) => (
                    <polyline
                        key={index}
                        fill="none"
                        stroke={COLORS[index % COLORS.length]}
                        strokeWidth="1.5"
                        points={item.values.map(([time, value]) => `${x(time)},${y(Number(value))}`).join(' ')}
                    />
                ))}
            </svg>
            <div className="mt-2 flex flex-wrap gap-3 text-xs text-slate-400">
                {series.slice(0, 20).map((item, index) => (
                    <span key={index} className="flex items-center gap-1">
                        <span
                            className="inline-block h-2 w-2 rounded-full"
                            style={{ background: COLORS[index % COLORS.length] }}
                        />
                        {item.metric.__name__} {labelText(item.metric)}
                    </span>
                ))}
            </div>
        </div>
    );
}
