import { Head, usePage } from '@inertiajs/react';

import type { SharedProps } from '../../lib/api';

export default function Login() {
    const props = usePage<SharedProps>().props;
    const googleEnabled = props.auth?.googleEnabled ?? false;

    return (
        <div className="flex min-h-screen items-center justify-center bg-slate-950 px-4 text-slate-100">
            <Head title="Sign in · Rusttel" />
            <div className="w-full max-w-sm rounded-xl border border-slate-800 bg-slate-900/70 p-6 shadow-xl">
                <div className="mb-6">
                    <span className="text-xl font-semibold tracking-tight text-white">Rusttel</span>
                    <p className="mt-1 text-sm text-slate-400">
                        Sign in to access metrics, logs, traces, alerts and dashboards.
                    </p>
                </div>

                {props.status ? (
                    <div className="mb-4 rounded-md border border-amber-700/60 bg-amber-950/40 px-3 py-2 text-sm text-amber-200">
                        {props.status}
                    </div>
                ) : null}

                {googleEnabled ? (
                    <a
                        href="/auth/google/redirect"
                        className="flex w-full items-center justify-center gap-2 rounded-md bg-white px-4 py-2 text-sm font-medium text-slate-900 transition hover:bg-slate-200"
                    >
                        Continue with Google
                    </a>
                ) : (
                    <div className="rounded-md border border-slate-700 bg-slate-950/60 px-3 py-3 text-sm text-slate-400">
                        Google sign-in is not configured. Set <code className="text-slate-200">GOOGLE_CLIENT_ID</code>,{' '}
                        <code className="text-slate-200">GOOGLE_CLIENT_SECRET</code> and{' '}
                        <code className="text-slate-200">GOOGLE_ALLOWED_EMAILS</code> in <code>.env</code> to enable it.
                    </div>
                )}

                <p className="mt-4 text-[11px] text-slate-500">
                    Only Google accounts listed in <code>GOOGLE_ALLOWED_EMAILS</code> may sign in.
                </p>
            </div>
        </div>
    );
}
