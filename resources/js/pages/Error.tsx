import { Head, Link } from '@inertiajs/react';

import { BrandMark } from '../components/BrandMark';

interface Props {
    error: {
        status: number;
        message: string;
    };
}

export default function Error({ error }: Props) {
    return (
        <div className="relative flex min-h-dvh items-center justify-center overflow-hidden bg-ground px-6 text-ink">
            <Head title={`${error.status} · Rusttel`} />
            <div aria-hidden="true" className="app-grid-bg pointer-events-none fixed inset-0 -z-10" />
            <main className="w-full max-w-xl border border-line bg-panel p-8 sm:p-10">
                <div className="flex items-baseline justify-between gap-4 border-b border-line pb-4">
                    <span className="font-serif text-6xl leading-none tabular-nums text-accent">{error.status}</span>
                    <span className="flex items-center gap-2 font-mono text-[10px] text-faint">
                        <BrandMark size="sm" className="size-5" />
                        rusttel error
                    </span>
                </div>
                <p className="mt-5 text-pretty text-sm leading-relaxed text-muted">{error.message}</p>
                <Link
                    href="/"
                    className="mt-6 inline-flex items-center border-b border-accent pb-0.5 font-mono text-[11px] text-accent"
                >
                    back to overview
                </Link>
            </main>
        </div>
    );
}
