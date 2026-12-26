import { useEffect, useState } from 'react';

import Layout from '../components/Layout';
import { Badge, Button, EmptyState, ErrorBanner, Field, Input, Panel, SectionHeader, Select } from '../components/ui';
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

function alertTone(state: string): 'danger' | 'warn' | 'neutral' {
    if (state === 'active') return 'danger';
    if (state === 'pending') return 'warn';
    return 'neutral';
}

export default function Alerts() {
    const [rules, setRules] = useState<AlertRule[]>([]);
    const [active, setActive] = useState<ActiveAlert[]>([]);
    const [silences, setSilences] = useState<Silence[]>([]);
    const [form, setForm] = useState<RuleForm>(EMPTY_FORM);
    const [silenceName, setSilenceName] = useState('alertname');
    const [silenceValue, setSilenceValue] = useState('');
    const [silenceMinutes, setSilenceMinutes] = useState(60);
    const [silenceComment, setSilenceComment] = useState('');
    const [silenceRegex, setSilenceRegex] = useState(false);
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
        if (!form.name.trim() || !form.query.trim()) {
            setError('Rule name and PromQL query are required.');
            return;
        }
        setError(null);
        try {
            await api('/api/alert-rules', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({
                    name: form.name.trim(),
                    query: form.query.trim(),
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
        if (!window.confirm('Delete this alert rule?')) return;
        setError(null);
        try {
            await api(`/api/alert-rules/${id}`, { method: 'DELETE' });
            await refresh();
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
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
        if (!silenceName.trim() || !silenceValue.trim()) {
            setError('Silence label name and value are required.');
            return;
        }
        setError(null);
        const now = Date.now();
        try {
            await api('/api/v2/silences', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({
                    matchers: [{ name: silenceName.trim(), value: silenceValue.trim(), isRegex: silenceRegex }],
                    startsAt: now,
                    endsAt: now + silenceMinutes * 60_000,
                    createdBy: 'ui',
                    comment: silenceComment.trim() || 'created from UI',
                }),
            });
            setSilenceValue('');
            setSilenceComment('');
            setSilenceRegex(false);
            await refresh();
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    async function deleteSilence(id: number) {
        if (!window.confirm('Delete this silence?')) return;
        setError(null);
        try {
            await api(`/api/v2/silences/${id}`, { method: 'DELETE' });
            await refresh();
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        }
    }

    return (
        <Layout title="Alerts">
            <ErrorBanner message={error} />

            <section>
                <SectionHeader
                    title="Active alerts"
                    meta={`${active.length} firing`}
                    actions={
                        <Button size="sm" onClick={() => void evaluate()}>
                            Evaluate now
                        </Button>
                    }
                />
                <Panel>
                    <div className="overflow-x-auto">
                        <table className="w-full min-w-[42rem] text-left text-sm">
                            <thead>
                                <tr className="border-b border-line font-mono text-[10px] text-faint">
                                    <th className="px-4 py-2.5 font-normal">alert</th>
                                    <th className="px-4 py-2.5 font-normal">labels</th>
                                    <th className="px-4 py-2.5 font-normal">state</th>
                                    <th className="px-4 py-2.5 font-normal">since</th>
                                    <th className="px-4 py-2.5 text-right font-normal">value</th>
                                </tr>
                            </thead>
                            <tbody>
                                {active.map((alert) => (
                                    <tr
                                        key={`${alert.labels.alertname ?? 'alert'}-${alert.startsAt}-${JSON.stringify(alert.labels)}`}
                                        className="border-b border-line/70 last:border-b-0 hover:bg-raised/60"
                                    >
                                        <td className="px-4 py-2.5 text-xs text-ink">{alert.labels.alertname}</td>
                                        <td className="px-4 py-2.5 font-mono text-[11px] text-muted">
                                            {Object.entries(alert.labels)
                                                .filter(([key]) => key !== 'alertname')
                                                .map(([key, value]) => `${key}=${value}`)
                                                .join(' ')}
                                        </td>
                                        <td className="px-4 py-2.5">
                                            <Badge tone={alertTone(alert.status.state)}>{alert.status.state}</Badge>
                                        </td>
                                        <td className="px-4 py-2.5 font-mono text-[11px] text-faint">
                                            {alert.startsAt ? new Date(alert.startsAt).toLocaleString() : '—'}
                                        </td>
                                        <td className="px-4 py-2.5 text-right font-mono text-xs tabular-nums text-ink">
                                            {alert.value}
                                        </td>
                                    </tr>
                                ))}
                                {active.length === 0 && (
                                    <tr>
                                        <td colSpan={5} className="px-4 py-8 text-center text-sm text-muted">
                                            No active alerts. Rules are evaluated on a schedule.
                                        </td>
                                    </tr>
                                )}
                            </tbody>
                        </table>
                    </div>
                </Panel>
            </section>

            <section className="mt-8">
                <SectionHeader title="Rules" meta={`${rules.length} configured`} />
                <Panel>
                    <div className="overflow-x-auto">
                        <table className="w-full min-w-[44rem] text-left text-sm">
                            <thead>
                                <tr className="border-b border-line font-mono text-[10px] text-faint">
                                    <th className="px-4 py-2.5 font-normal">name</th>
                                    <th className="px-4 py-2.5 font-normal">kind</th>
                                    <th className="px-4 py-2.5 font-normal">query</th>
                                    <th className="px-4 py-2.5 text-right font-normal">for</th>
                                    <th className="px-4 py-2.5 text-right font-normal">keep firing</th>
                                    <th className="px-4 py-2.5" />
                                </tr>
                            </thead>
                            <tbody>
                                {rules.map((rule) => (
                                    <tr
                                        key={rule.id}
                                        className="border-b border-line/70 last:border-b-0 hover:bg-raised/60"
                                    >
                                        <td className="px-4 py-2.5 text-xs text-ink">{rule.name}</td>
                                        <td className="px-4 py-2.5">
                                            <Badge tone={rule.kind === 'record' ? 'info' : 'neutral'}>
                                                {rule.kind}
                                            </Badge>
                                        </td>
                                        <td className="max-w-md truncate px-4 py-2.5 font-mono text-[11px] text-muted">
                                            {rule.query}
                                        </td>
                                        <td className="px-4 py-2.5 text-right font-mono text-xs tabular-nums text-muted">
                                            {rule.for_seconds}s
                                        </td>
                                        <td className="px-4 py-2.5 text-right font-mono text-xs tabular-nums text-muted">
                                            {rule.keep_firing_for_seconds}s
                                        </td>
                                        <td className="px-4 py-2.5 text-right">
                                            <Button size="sm" variant="danger" onClick={() => void deleteRule(rule.id)}>
                                                Delete
                                            </Button>
                                        </td>
                                    </tr>
                                ))}
                                {rules.length === 0 && (
                                    <tr>
                                        <td colSpan={6} className="px-4 py-8 text-center text-sm text-muted">
                                            No rules yet. Create an alert or recording rule below.
                                        </td>
                                    </tr>
                                )}
                            </tbody>
                        </table>
                    </div>
                    <div className="grid grid-cols-1 gap-x-4 gap-y-3 border-t border-line p-4 sm:grid-cols-2 lg:grid-cols-4">
                        <Field label="name">
                            <Input
                                placeholder="high-error-rate"
                                value={form.name}
                                onChange={(event) => setForm({ ...form, name: event.target.value })}
                            />
                        </Field>
                        <Field label="query" className="lg:col-span-2">
                            <Input
                                placeholder="sum(rate(http_requests_total[5m])) > 10"
                                value={form.query}
                                onChange={(event) => setForm({ ...form, query: event.target.value })}
                                className="font-mono"
                            />
                        </Field>
                        <Field label="kind">
                            <Select
                                value={form.kind}
                                onChange={(event) => setForm({ ...form, kind: event.target.value })}
                            >
                                <option value="alert">alert</option>
                                <option value="record">record</option>
                            </Select>
                        </Field>
                        {form.kind === 'record' && (
                            <Field label="recorded metric name">
                                <Input
                                    placeholder="job:requests:rate5m"
                                    value={form.record}
                                    onChange={(event) => setForm({ ...form, record: event.target.value })}
                                    className="font-mono"
                                />
                            </Field>
                        )}
                        <Field label="for (seconds)">
                            <Input
                                type="number"
                                min={0}
                                value={form.for_seconds}
                                onChange={(event) =>
                                    setForm({ ...form, for_seconds: Math.max(0, Number(event.target.value) || 0) })
                                }
                            />
                        </Field>
                        <Field label="keep firing for (seconds)">
                            <Input
                                type="number"
                                min={0}
                                value={form.keep_firing_for_seconds}
                                onChange={(event) =>
                                    setForm({
                                        ...form,
                                        keep_firing_for_seconds: Math.max(0, Number(event.target.value) || 0),
                                    })
                                }
                            />
                        </Field>
                        <Field label="group">
                            <Input
                                placeholder="default"
                                value={form.group_name}
                                onChange={(event) => setForm({ ...form, group_name: event.target.value })}
                                className="font-mono"
                            />
                        </Field>
                        <Field label="severity label">
                            <Input
                                placeholder="warning"
                                value={form.severity}
                                onChange={(event) => setForm({ ...form, severity: event.target.value })}
                            />
                        </Field>
                        <Field label="summary annotation">
                            <Input
                                placeholder="Error rate is elevated"
                                value={form.summary}
                                onChange={(event) => setForm({ ...form, summary: event.target.value })}
                            />
                        </Field>
                        <div className="flex items-end lg:col-span-4">
                            <Button variant="primary" onClick={() => void createRule()}>
                                Create rule
                            </Button>
                        </div>
                    </div>
                </Panel>
            </section>

            <section className="mt-8">
                <SectionHeader title="Silences" meta={`${silences.length} active`} />
                <Panel>
                    <div className="overflow-x-auto">
                        <table className="w-full min-w-[40rem] text-left text-sm">
                            <thead>
                                <tr className="border-b border-line font-mono text-[10px] text-faint">
                                    <th className="px-4 py-2.5 font-normal">matchers</th>
                                    <th className="px-4 py-2.5 font-normal">starts</th>
                                    <th className="px-4 py-2.5 font-normal">ends</th>
                                    <th className="px-4 py-2.5 font-normal">comment</th>
                                    <th className="px-4 py-2.5" />
                                </tr>
                            </thead>
                            <tbody>
                                {silences.map((silence) => (
                                    <tr
                                        key={silence.id}
                                        className="border-b border-line/70 last:border-b-0 hover:bg-raised/60"
                                    >
                                        <td className="px-4 py-2.5 font-mono text-[11px] text-ink">
                                            {silence.matchers
                                                .map((matcher) => {
                                                    const op = matcher.is_regex || matcher.isRegex ? '=~' : '=';
                                                    return `${matcher.name}${op}${matcher.value}`;
                                                })
                                                .join(', ')}
                                        </td>
                                        <td className="px-4 py-2.5 font-mono text-[11px] text-muted">
                                            {new Date(silence.starts_at).toLocaleString()}
                                        </td>
                                        <td className="px-4 py-2.5 font-mono text-[11px] text-muted">
                                            {new Date(silence.ends_at).toLocaleString()}
                                        </td>
                                        <td className="px-4 py-2.5 text-xs text-muted">{silence.comment}</td>
                                        <td className="px-4 py-2.5 text-right">
                                            <Button
                                                size="sm"
                                                variant="danger"
                                                onClick={() => void deleteSilence(silence.id)}
                                            >
                                                Delete
                                            </Button>
                                        </td>
                                    </tr>
                                ))}
                                {silences.length === 0 && (
                                    <tr>
                                        <td colSpan={5} className="px-4 py-8">
                                            <EmptyState title="No silences.">
                                                Silence matching alerts temporarily without deleting the rule.
                                            </EmptyState>
                                        </td>
                                    </tr>
                                )}
                            </tbody>
                        </table>
                    </div>
                    <div className="grid grid-cols-1 gap-x-4 gap-y-3 border-t border-line p-4 sm:grid-cols-2 lg:grid-cols-4">
                        <Field label="label">
                            <Input
                                placeholder="alertname"
                                value={silenceName}
                                onChange={(event) => setSilenceName(event.target.value)}
                                className="font-mono"
                            />
                        </Field>
                        <Field label="value">
                            <Input
                                placeholder="HighErrorRate"
                                value={silenceValue}
                                onChange={(event) => setSilenceValue(event.target.value)}
                                className="font-mono"
                            />
                        </Field>
                        <Field label="duration">
                            <Select
                                value={silenceMinutes}
                                onChange={(event) => setSilenceMinutes(Number(event.target.value))}
                            >
                                <option value={15}>15m</option>
                                <option value={60}>1h</option>
                                <option value={240}>4h</option>
                                <option value={1440}>1d</option>
                            </Select>
                        </Field>
                        <Field label="comment">
                            <Input
                                placeholder="Maintenance window"
                                value={silenceComment}
                                onChange={(event) => setSilenceComment(event.target.value)}
                            />
                        </Field>
                        <div className="flex items-end gap-3">
                            <label className="flex items-center gap-1.5 font-mono text-xs text-muted">
                                <input
                                    type="checkbox"
                                    checked={silenceRegex}
                                    onChange={(event) => setSilenceRegex(event.target.checked)}
                                />
                                regex
                            </label>
                            <Button onClick={() => void createSilence()}>Create silence</Button>
                        </div>
                    </div>
                </Panel>
            </section>
        </Layout>
    );
}
