import { useEffect, useState } from 'react';

import Layout from '../components/Layout';
import { api, type ActiveAlert, type AlertRule, type Silence } from '../lib/api';

interface RuleForm {
    name: string;
    query: string;
    for_seconds: number;
    keep_firing_for_seconds: number;
    kind: string;
    record: string;
    group_name: string;
    severity: string;
    summary: string;
}

const EMPTY_FORM: RuleForm = {
    name: '',
    query: '',
    for_seconds: 0,
    keep_firing_for_seconds: 0,
    kind: 'alert',
    record: '',
    group_name: 'default',
    severity: 'warning',
    summary: '',
};

export default function Alerts() {
    const [rules, setRules] = useState<AlertRule[]>([]);
    const [active, setActive] = useState<ActiveAlert[]>([]);
    const [silences, setSilences] = useState<Silence[]>([]);
    const [form, setForm] = useState<RuleForm>(EMPTY_FORM);
    const [silenceName, setSilenceName] = useState('alertname');
    const [silenceValue, setSilenceValue] = useState('');
    const [silenceMinutes, setSilenceMinutes] = useState(60);
    const [error, setError] = useState<string | null>(null);

    async function refresh() {
        try {
            const [ruleResponse, alertResponse, silenceResponse] = await Promise.all([
                api<{ data: AlertRule[] }>('/api/alert-rules'),
                api<ActiveAlert[]>('/api/alerts'),
                api<{ data: Silence[] }>('/api/v2/silences'),
            ]);
            setRules(ruleResponse.data ?? []);
            setActive(Array.isArray(alertResponse) ? alertResponse : []);
            setSilences(silenceResponse.data ?? []);
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    useEffect(() => {
        void refresh();
    }, []);

    async function createRule() {
        setError(null);
        try {
            await api('/api/alert-rules', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({
                    name: form.name,
                    query: form.query,
                    for_seconds: form.for_seconds,
                    keep_firing_for_seconds: form.keep_firing_for_seconds,
                    kind: form.kind,
                    record: form.kind === 'record' ? form.record : null,
                    group_name: form.group_name,
                    labels: { severity: form.severity },
                    annotations: { summary: form.summary },
                }),
            });
            setForm(EMPTY_FORM);
            await refresh();
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    async function deleteRule(id: number) {
        await api(`/api/alert-rules/${id}`, { method: 'DELETE' });
        await refresh();
    }

    async function evaluate() {
        setError(null);
        try {
            await api('/api/alert-rules/evaluate', { method: 'POST' });
            await refresh();
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    async function createSilence() {
        setError(null);
        const now = Date.now();
        try {
            await api('/api/v2/silences', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({
                    matchers: [{ name: silenceName, value: silenceValue, isRegex: false }],
                    startsAt: now,
                    endsAt: now + silenceMinutes * 60_000,
                    createdBy: 'ui',
                    comment: 'created from UI',
                }),
            });
            setSilenceValue('');
            await refresh();
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    async function deleteSilence(id: number) {
        await api(`/api/v2/silences/${id}`, { method: 'DELETE' });
        await refresh();
    }

    return (
        <Layout title="Alerts">
            {error && (
                <div className="mb-4 rounded-md border border-red-900 bg-red-950/50 px-3 py-2 text-sm text-red-300">
                    {error}
                </div>
            )}

            <section>
                <div className="mb-2 flex items-center justify-between">
                    <h2 className="text-sm font-medium text-slate-400">Active alerts</h2>
                    <button
                        onClick={evaluate}
                        className="rounded-md border border-slate-700 px-3 py-1 text-xs hover:bg-slate-800"
                    >
                        Evaluate now
                    </button>
                </div>
                <div className="overflow-hidden rounded-lg border border-slate-800">
                    <table className="w-full text-left text-sm">
                        <thead className="bg-slate-900 text-xs uppercase text-slate-500">
                            <tr>
                                <th className="px-3 py-2">Alert</th>
                                <th className="px-3 py-2">Labels</th>
                                <th className="px-3 py-2">State</th>
                                <th className="px-3 py-2">Since</th>
                                <th className="px-3 py-2">Value</th>
                            </tr>
                        </thead>
                        <tbody>
                            {active.map((alert, index) => (
                                <tr key={index} className="border-t border-slate-800">
                                    <td className="px-3 py-2">{alert.labels.alertname}</td>
                                    <td className="px-3 py-2 font-mono text-xs text-slate-400">
                                        {Object.entries(alert.labels)
                                            .filter(([key]) => key !== 'alertname')
                                            .map(([key, value]) => `${key}=${value}`)
                                            .join(' ')}
                                    </td>
                                    <td className="px-3 py-2">
                                        <span
                                            className={
                                                alert.status.state === 'active'
                                                    ? 'text-red-400'
                                                    : alert.status.state === 'pending'
                                                      ? 'text-amber-400'
                                                      : 'text-slate-400'
                                            }
                                        >
                                            {alert.status.state}
                                        </span>
                                    </td>
                                    <td className="px-3 py-2 text-xs text-slate-400">{alert.startsAt}</td>
                                    <td className="px-3 py-2 font-mono">{alert.value}</td>
                                </tr>
                            ))}
                            {active.length === 0 && (
                                <tr>
                                    <td className="px-3 py-3 text-slate-500" colSpan={5}>
                                        No active alerts.
                                    </td>
                                </tr>
                            )}
                        </tbody>
                    </table>
                </div>
            </section>

            <section className="mt-8">
                <h2 className="mb-2 text-sm font-medium text-slate-400">Rules</h2>
                <div className="overflow-hidden rounded-lg border border-slate-800">
                    <table className="w-full text-left text-sm">
                        <thead className="bg-slate-900 text-xs uppercase text-slate-500">
                            <tr>
                                <th className="px-3 py-2">Name</th>
                                <th className="px-3 py-2">Kind</th>
                                <th className="px-3 py-2">Query</th>
                                <th className="px-3 py-2">For</th>
                                <th className="px-3 py-2">Keep firing</th>
                                <th className="px-3 py-2" />
                            </tr>
                        </thead>
                        <tbody>
                            {rules.map((rule) => (
                                <tr key={rule.id} className="border-t border-slate-800">
                                    <td className="px-3 py-2">{rule.name}</td>
                                    <td className="px-3 py-2 text-slate-400">{rule.kind}</td>
                                    <td className="px-3 py-2 font-mono text-xs">{rule.query}</td>
                                    <td className="px-3 py-2">{rule.for_seconds}s</td>
                                    <td className="px-3 py-2">{rule.keep_firing_for_seconds}s</td>
                                    <td className="px-3 py-2 text-right">
                                        <button
                                            onClick={() => void deleteRule(rule.id)}
                                            className="text-xs text-red-400 hover:text-red-300"
                                        >
                                            Delete
                                        </button>
                                    </td>
                                </tr>
                            ))}
                            {rules.length === 0 && (
                                <tr>
                                    <td className="px-3 py-3 text-slate-500" colSpan={6}>
                                        No rules yet.
                                    </td>
                                </tr>
                            )}
                        </tbody>
                    </table>
                </div>

                <div className="mt-4 grid grid-cols-1 gap-3 rounded-lg border border-slate-800 p-4 md:grid-cols-4">
                    <input
                        placeholder="Name"
                        value={form.name}
                        onChange={(event) => setForm({ ...form, name: event.target.value })}
                        className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm"
                    />
                    <input
                        placeholder="PromQL query"
                        value={form.query}
                        onChange={(event) => setForm({ ...form, query: event.target.value })}
                        className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 font-mono text-sm md:col-span-2"
                    />
                    <select
                        value={form.kind}
                        onChange={(event) => setForm({ ...form, kind: event.target.value })}
                        className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm"
                    >
                        <option value="alert">alert</option>
                        <option value="record">record</option>
                    </select>
                    {form.kind === 'record' && (
                        <input
                            placeholder="Recorded metric name"
                            value={form.record}
                            onChange={(event) => setForm({ ...form, record: event.target.value })}
                            className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 font-mono text-sm"
                        />
                    )}
                    <label className="text-xs text-slate-400">
                        for (s)
                        <input
                            type="number"
                            value={form.for_seconds}
                            onChange={(event) => setForm({ ...form, for_seconds: Number(event.target.value) })}
                            className="mt-1 w-full rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm text-slate-100"
                        />
                    </label>
                    <label className="text-xs text-slate-400">
                        keep firing for (s)
                        <input
                            type="number"
                            value={form.keep_firing_for_seconds}
                            onChange={(event) =>
                                setForm({ ...form, keep_firing_for_seconds: Number(event.target.value) })
                            }
                            className="mt-1 w-full rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm text-slate-100"
                        />
                    </label>
                    <input
                        placeholder="Severity label"
                        value={form.severity}
                        onChange={(event) => setForm({ ...form, severity: event.target.value })}
                        className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm"
                    />
                    <input
                        placeholder="Summary annotation"
                        value={form.summary}
                        onChange={(event) => setForm({ ...form, summary: event.target.value })}
                        className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm"
                    />
                    <button
                        onClick={() => void createRule()}
                        className="rounded-md bg-emerald-600 px-3 py-1.5 text-sm font-medium text-white hover:bg-emerald-500"
                    >
                        Create rule
                    </button>
                </div>
            </section>

            <section className="mt-8">
                <h2 className="mb-2 text-sm font-medium text-slate-400">Silences</h2>
                <div className="overflow-hidden rounded-lg border border-slate-800">
                    <table className="w-full text-left text-sm">
                        <thead className="bg-slate-900 text-xs uppercase text-slate-500">
                            <tr>
                                <th className="px-3 py-2">Matchers</th>
                                <th className="px-3 py-2">Starts</th>
                                <th className="px-3 py-2">Ends</th>
                                <th className="px-3 py-2">Comment</th>
                                <th className="px-3 py-2" />
                            </tr>
                        </thead>
                        <tbody>
                            {silences.map((silence) => (
                                <tr key={silence.id} className="border-t border-slate-800">
                                    <td className="px-3 py-2 font-mono text-xs">
                                        {silence.matchers
                                            .map((matcher) => `${matcher.name}=${matcher.value}`)
                                            .join(', ')}
                                    </td>
                                    <td className="px-3 py-2 text-xs">
                                        {new Date(silence.starts_at).toLocaleString()}
                                    </td>
                                    <td className="px-3 py-2 text-xs">{new Date(silence.ends_at).toLocaleString()}</td>
                                    <td className="px-3 py-2 text-slate-400">{silence.comment}</td>
                                    <td className="px-3 py-2 text-right">
                                        <button
                                            onClick={() => void deleteSilence(silence.id)}
                                            className="text-xs text-red-400 hover:text-red-300"
                                        >
                                            Delete
                                        </button>
                                    </td>
                                </tr>
                            ))}
                            {silences.length === 0 && (
                                <tr>
                                    <td className="px-3 py-3 text-slate-500" colSpan={5}>
                                        No silences.
                                    </td>
                                </tr>
                            )}
                        </tbody>
                    </table>
                </div>
                <div className="mt-3 flex flex-wrap items-end gap-2">
                    <input
                        placeholder="Label"
                        value={silenceName}
                        onChange={(event) => setSilenceName(event.target.value)}
                        className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm"
                    />
                    <input
                        placeholder="Value"
                        value={silenceValue}
                        onChange={(event) => setSilenceValue(event.target.value)}
                        className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm"
                    />
                    <select
                        value={silenceMinutes}
                        onChange={(event) => setSilenceMinutes(Number(event.target.value))}
                        className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-sm"
                    >
                        <option value={15}>15m</option>
                        <option value={60}>1h</option>
                        <option value={240}>4h</option>
                        <option value={1440}>1d</option>
                    </select>
                    <button
                        onClick={() => void createSilence()}
                        className="rounded-md border border-slate-700 px-3 py-1 text-sm hover:bg-slate-800"
                    >
                        Silence
                    </button>
                </div>
            </section>
        </Layout>
    );
}
