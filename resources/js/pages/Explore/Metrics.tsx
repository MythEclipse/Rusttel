import { useState } from 'react';

import Layout from '../../components/Layout';
import { CHART_COLORS, Button, ErrorBanner, Panel, SectionHeader, Select, cn, inputClass } from '../../components/ui';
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
            <Panel className="p-4 sm:p-5">
                <div className="flex flex-col gap-3 lg:flex-row lg:items-end">
                    <label className="min-w-0 flex-1">
                        <span className="mb-1 block font-mono text-[10px] tracking-[0.04em] text-faint">promql</span>
                        <input
                            value={query}
                            onChange={(event) => setQuery(event.target.value)}
                            onKeyDown={(event) => event.key === 'Enter' && run()}
                            placeholder="sum by (job) (rate(http_requests_total[5m]))"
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
                        <Button variant="primary" onClick={run} disabled={loading}>
                            {loading ? 'Running…' : 'Run query'}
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

            {series.length > 0 && (
                <Panel className="panel-enter mt-5">
                    <div className="px-4 pt-4 sm:px-5">
                        <SectionHeader title="Time series" meta={`${series.length} series · last ${minutes}m`} />
                    </div>
                    <div className="overflow-x-auto px-4 pb-4 sm:px-5 sm:pb-5">
                        <Chart series={series} />
                    </div>
                </Panel>
            )}

            <Panel className="mt-5">
                <div className="px-4 pt-4 sm:px-5">
                    <SectionHeader title="Series" meta={`${series.length} result${series.length === 1 ? '' : 's'}`} />
                </div>
                <div className="overflow-x-auto">
                    <table className="w-full min-w-[36rem] text-left text-sm">
                        <thead>
                            <tr className="border-b border-line font-mono text-[10px] text-faint">
                                <th className="px-4 py-2.5 font-normal">series</th>
                                <th className="px-4 py-2.5 text-right font-normal">points</th>
                                <th className="px-4 py-2.5 text-right font-normal">last</th>
                            </tr>
                        </thead>
                        <tbody>
                            {series.map((item, index) => {
                                const last = item.values[item.values.length - 1];
                                return (
                                    <tr
                                        key={index}
                                        className="border-b border-line/70 last:border-b-0 hover:bg-raised/60"
                                    >
                                        <td className="px-4 py-2.5 font-mono text-xs text-muted">
                                            <span className="text-ink">{item.metric.__name__}</span>{' '}
                                            {labelText(item.metric) && `{${labelText(item.metric)}}`}
                                        </td>
                                        <td className="px-4 py-2.5 text-right font-mono text-xs tabular-nums text-muted">
                                            {item.values.length}
                                        </td>
                                        <td className="px-4 py-2.5 text-right font-mono text-xs tabular-nums text-ink">
                                            {last ? formatNumber(Number(last[1])) : '—'}
                                        </td>
                                    </tr>
                                );
                            })}
                            {series.length === 0 && !loading && (
                                <tr>
                                    <td colSpan={3} className="px-4 py-8 text-center text-sm text-muted">
                                        No results. Run a query to inspect metrics in this tenant.
                                    </td>
                                </tr>
                            )}
                        </tbody>
                    </table>
                </div>
            </Panel>
        </Layout>
    );
}

function Chart({ series }: { series: MatrixSeries[] }) {
    const width = 900;
    const height = 260;
    const paddingLeft = 64;
    const padding = 36;
    const allTimes = series.flatMap((item) => item.values.map(([time]) => time)).filter(Number.isFinite);
    const allValues = series.flatMap((item) => item.values.map(([, value]) => Number(value))).filter(Number.isFinite);
    if (allTimes.length === 0 || allValues.length === 0) return null;
    const minTime = Math.min(...allTimes);
    const maxTime = Math.max(...allTimes);
    const minValue = Math.min(...allValues);
    const maxValue = Math.max(...allValues);
    const spanTime = maxTime - minTime || 1;
    const spanValue = maxValue - minValue || 1;
    const flat = maxValue === minValue;
    const x = (time: number) => paddingLeft + ((time - minTime) / spanTime) * (width - paddingLeft - padding);
    const y = (value: number) =>
        flat ? height / 2 : height - padding - ((value - minValue) / spanValue) * (height - padding * 2);

    return (
        <div>
            <svg viewBox={`0 0 ${width} ${height}`} className="h-64 w-full" role="img" aria-label="Metric chart">
                <line
                    x1={paddingLeft}
                    y1={height - padding}
                    x2={width - padding}
                    y2={height - padding}
                    style={{ stroke: 'var(--color-line-strong)' }}
                />
                <line
                    x1={paddingLeft}
                    y1={padding}
                    x2={paddingLeft}
                    y2={height - padding}
                    style={{ stroke: 'var(--color-line-strong)' }}
                />
                {[0.25, 0.5, 0.75].map((fraction) => (
                    <line
                        key={fraction}
                        x1={paddingLeft}
                        y1={padding + fraction * (height - padding * 2)}
                        x2={width - padding}
                        y2={padding + fraction * (height - padding * 2)}
                        style={{ stroke: 'var(--color-line)', strokeDasharray: '2 5' }}
                    />
                ))}
                <text
                    x={paddingLeft}
                    y={height - 10}
                    fontSize="10"
                    className="font-mono"
                    style={{ fill: 'var(--color-faint)' }}
                >
                    {formatTime(minTime * 1000)}
                </text>
                <text
                    x={width - padding}
                    y={height - 10}
                    textAnchor="end"
                    fontSize="10"
                    className="font-mono"
                    style={{ fill: 'var(--color-faint)' }}
                >
                    {formatTime(maxTime * 1000)}
                </text>
                <text
                    x={paddingLeft - 6}
                    y={padding + 4}
                    textAnchor="end"
                    fontSize="10"
                    className="font-mono"
                    style={{ fill: 'var(--color-faint)' }}
                >
                    {formatNumber(maxValue)}
                </text>
                <text
                    x={paddingLeft - 6}
                    y={height - padding}
                    textAnchor="end"
                    fontSize="10"
                    className="font-mono"
                    style={{ fill: 'var(--color-faint)' }}
                >
                    {formatNumber(minValue)}
                </text>
                {series.slice(0, 20).map((item, index) => (
                    <polyline
                        key={index}
                        fill="none"
                        strokeWidth="1.6"
                        style={{ stroke: CHART_COLORS[index % CHART_COLORS.length] }}
                        points={item.values
                            .filter(([time, value]) => Number.isFinite(time) && Number.isFinite(Number(value)))
                            .map(([time, value]) => `${x(time)},${y(Number(value))}`)
                            .join(' ')}
                    />
                ))}
            </svg>
            <div className="mt-2 flex flex-wrap gap-x-4 gap-y-1 font-mono text-[10px] text-muted">
                {series.slice(0, 20).map((item, index) => (
                    <span key={index} className="flex min-w-0 items-center gap-1.5">
                        <span
                            className="inline-block size-2 shrink-0"
                            style={{ background: CHART_COLORS[index % CHART_COLORS.length] }}
                        />
                        <span className="truncate">
                            {item.metric.__name__} {labelText(item.metric)}
                        </span>
                    </span>
                ))}
                {series.length > 20 && (
                    <span className="text-faint">Showing 20 of {series.length} series</span>
                )}
            </div>
        </div>
    );
}
