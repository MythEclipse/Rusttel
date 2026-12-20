import { Head, Link, usePage } from '@inertiajs/react';
import { type ReactNode, useEffect, useState } from 'react';

import { currentTenant, setTenant, type SharedProps } from '../lib/api';
import { Badge, Select, cn } from './ui';

const NAV = [
    { href: '/', label: 'Overview' },
    { href: '/explore/metrics', label: 'Metrics' },
    { href: '/explore/logs', label: 'Logs' },
    { href: '/explore/traces', label: 'Traces' },
    { href: '/alerts', label: 'Alerts' },
    { href: '/dashboards', label: 'Dashboards' },
    { href: '/settings', label: 'Settings' },
];

function isActive(url: string, href: string): boolean {
    const path = url.split('?')[0] || '/';
    if (href === '/') return path === '/';
    return path === href || path.startsWith(`${href}/`);
}

function LogoMark({ className }: { className?: string }) {
    return (
        <svg viewBox="0 0 28 28" fill="none" aria-hidden="true" className={className}>
            <path
                d="M2 19h5l3-12 4 16 4-10 3 6h5"
                stroke="currentColor"
                strokeWidth="1.8"
                strokeLinecap="square"
                strokeLinejoin="miter"
            />
        </svg>
    );
}

function ThemeIcon({ light }: { light: boolean }) {
    return light ? (
        <svg viewBox="0 0 20 20" fill="none" aria-hidden="true" className="size-4">
            <path
                d="M15.5 12.2A6 6 0 0 1 7.8 4.5a6.2 6.2 0 1 0 7.7 7.7Z"
                stroke="currentColor"
                strokeWidth="1.5"
                strokeLinejoin="round"
            />
        </svg>
    ) : (
        <svg viewBox="0 0 20 20" fill="none" aria-hidden="true" className="size-4">
            <circle cx="10" cy="10" r="3.2" stroke="currentColor" strokeWidth="1.5" />
            <path
                d="M10 2v2M10 16v2M2 10h2M16 10h2M4.3 4.3l1.4 1.4M14.3 14.3l1.4 1.4M15.7 4.3l-1.4 1.4M5.7 14.3l-1.4 1.4"
                stroke="currentColor"
                strokeWidth="1.5"
            />
        </svg>
    );
}

function MenuIcon({ open }: { open: boolean }) {
    return (
        <svg viewBox="0 0 20 20" fill="none" aria-hidden="true" className="size-4">
            {open ? (
                <path d="M4 4l12 12M16 4L4 16" stroke="currentColor" strokeWidth="1.5" />
            ) : (
                <path d="M3 5h14M3 10h14M3 15h14" stroke="currentColor" strokeWidth="1.5" />
            )}
        </svg>
    );
}

export default function Layout({ title, children }: { title: string; children: ReactNode }) {
    const props = usePage<SharedProps>().props;
    const url = usePage().url;
    const tenant = currentTenant();
    const [menuOpen, setMenuOpen] = useState(false);
    const [light, setLight] = useState(false);
    const tenantOptions = Array.from(
        new Set([
            ...(props.tenants ?? []).map((item) => item.slug),
            ...(props.projects ?? []).map((item) => item.slug),
            'default',
            tenant,
        ]),
    ).sort();

    useEffect(() => {
        setLight(document.documentElement.classList.contains('light'));
    }, []);

    useEffect(() => {
        setMenuOpen(false);
    }, [url]);

    useEffect(() => {
        if (!menuOpen) return;
        function onKeyDown(event: KeyboardEvent) {
            if (event.key === 'Escape') setMenuOpen(false);
        }
        window.addEventListener('keydown', onKeyDown);
        return () => window.removeEventListener('keydown', onKeyDown);
    }, [menuOpen]);

    function toggleTheme() {
        const next = document.documentElement.classList.contains('light') ? 'dark' : 'light';
        document.documentElement.classList.toggle('light', next === 'light');
        try {
            localStorage.setItem('rusttel:theme', next);
        } catch {
            // theme preference is best-effort when storage is unavailable
        }
        setLight(next === 'light');
    }

    const user = props.auth?.user;

    return (
        <div className="relative min-h-dvh overflow-x-clip bg-ground text-ink">
            <Head title={`${title} · Rusttel`} />
            <div aria-hidden="true" className="app-grid-bg pointer-events-none fixed inset-0 -z-10" />

            <header className="sticky top-0 z-40 border-b border-line bg-ground">
                <div className="mx-auto flex h-16 max-w-[1440px] items-center gap-4 px-4 sm:px-6 lg:px-8">
                    <Link href="/" className="group flex min-w-0 items-center gap-3">
                        <span className="flex size-9 shrink-0 items-center justify-center border border-accent/60 bg-accent-soft text-accent transition-colors group-hover:bg-accent group-hover:text-accent-ink">
                            <LogoMark className="size-5" />
                        </span>
                        <span className="min-w-0">
                            <span className="block font-serif text-[28px] leading-none tracking-tight text-ink">
                                Rusttel
                            </span>
                            <span className="mt-0.5 block font-mono text-[10px] leading-none text-faint">
                                telemetry console · v{props.version}
                            </span>
                        </span>
                    </Link>

                    <div className="ml-auto flex items-center gap-2">
                        <Badge tone="neutral" className="hidden sm:inline-flex">
                            storage {props.storageMode}
                        </Badge>
                        <button
                            type="button"
                            onClick={toggleTheme}
                            aria-label={light ? 'Switch to dark theme' : 'Switch to light theme'}
                            title={light ? 'Switch to dark theme' : 'Switch to light theme'}
                            className="flex size-9 items-center justify-center border border-line text-muted transition-colors hover:border-line-strong hover:text-ink"
                        >
                            <ThemeIcon light={light} />
                        </button>
                        <button
                            type="button"
                            onClick={() => setMenuOpen((open) => !open)}
                            aria-label="Toggle navigation menu"
                            aria-expanded={menuOpen}
                            aria-controls="mobile-menu"
                            className="flex size-9 items-center justify-center border border-line text-muted transition-colors hover:border-line-strong hover:text-ink md:hidden"
                        >
                            <MenuIcon open={menuOpen} />
                        </button>
                    </div>
                </div>

                <div className="hidden border-t border-line md:block">
                    <div className="mx-auto flex max-w-[1440px] items-center gap-6 px-6 lg:px-8">
                        <nav className="flex flex-1 items-center gap-1" aria-label="Primary">
                            {NAV.map((item, index) => {
                                const active = isActive(url, item.href);
                                return (
                                    <Link
                                        key={item.href}
                                        href={item.href}
                                        className={cn(
                                            'flex items-center gap-2 border-b-2 px-2.5 py-2.5 text-sm transition-colors',
                                            active
                                                ? 'border-accent text-ink'
                                                : 'border-transparent text-muted hover:border-line-strong hover:text-ink',
                                        )}
                                    >
                                        <span className="font-mono text-[10px] text-faint">
                                            {String(index + 1).padStart(2, '0')}
                                        </span>
                                        {item.label}
                                    </Link>
                                );
                            })}
                        </nav>
                        <div className="flex items-center gap-4 py-1.5">
                            <label className="flex items-center gap-2 font-mono text-[10px] text-faint">
                                tenant
                                <Select
                                    aria-label="Tenant (X-Scope-OrgID)"
                                    value={tenant}
                                    onChange={(event) => setTenant(event.target.value)}
                                    className="w-32 border-b-0 py-0 font-sans text-xs"
                                >
                                    {tenantOptions.map((slug) => (
                                        <option key={slug} value={slug}>
                                            {slug}
                                        </option>
                                    ))}
                                </Select>
                            </label>
                            {user ? (
                                <div className="flex items-center gap-3 border-l border-line pl-4">
                                    <div className="text-right">
                                        <p className="text-xs leading-tight text-ink">{user.name}</p>
                                        <p className="font-mono text-[10px] leading-tight text-faint">{user.email}</p>
                                    </div>
                                    <Link
                                        href="/logout"
                                        method="post"
                                        as="button"
                                        className="font-mono text-[10px] text-muted transition-colors hover:text-ink"
                                    >
                                        Sign out
                                    </Link>
                                </div>
                            ) : null}
                        </div>
                    </div>
                </div>

                {menuOpen ? (
                    <div id="mobile-menu" className="border-t border-line bg-panel px-4 pb-4 pt-3 md:hidden">
                        <nav className="flex flex-col" aria-label="Mobile primary">
                            {NAV.map((item, index) => {
                                const active = isActive(url, item.href);
                                return (
                                    <Link
                                        key={item.href}
                                        href={item.href}
                                        onClick={() => setMenuOpen(false)}
                                        className={cn(
                                            'flex items-center gap-3 border-b border-line py-3 text-sm transition-colors',
                                            active ? 'text-accent' : 'text-muted hover:text-ink',
                                        )}
                                    >
                                        <span className="font-mono text-[10px] text-faint">
                                            {String(index + 1).padStart(2, '0')}
                                        </span>
                                        {item.label}
                                    </Link>
                                );
                            })}
                        </nav>
                        <div className="mt-4 flex flex-wrap items-end justify-between gap-4">
                            <label className="flex flex-col gap-1 font-mono text-[10px] text-faint">
                                tenant
                                <Select
                                    aria-label="Tenant (X-Scope-OrgID)"
                                    value={tenant}
                                    onChange={(event) => setTenant(event.target.value)}
                                    className="w-40 py-1 text-sm"
                                >
                                    {tenantOptions.map((slug) => (
                                        <option key={slug} value={slug}>
                                            {slug}
                                        </option>
                                    ))}
                                </Select>
                            </label>
                            {user ? (
                                <div className="text-right">
                                    <p className="text-xs text-ink">{user.name}</p>
                                    <p className="font-mono text-[10px] text-faint">{user.email}</p>
                                    <Link
                                        href="/logout"
                                        method="post"
                                        as="button"
                                        className="mt-1 font-mono text-[10px] text-muted underline decoration-line underline-offset-4 hover:text-ink"
                                    >
                                        Sign out
                                    </Link>
                                </div>
                            ) : null}
                        </div>
                    </div>
                ) : null}
            </header>

            <main className="relative mx-auto w-full max-w-[1440px] px-4 pb-16 pt-6 sm:px-6 lg:px-8 lg:pt-10">
                <div className="mb-6 sm:mb-8">
                    <h1 className="text-balance font-serif text-4xl leading-[1.02] tracking-tight text-ink sm:text-5xl lg:text-6xl">
                        {title}
                    </h1>
                    <div className="title-rule mt-4 h-px w-full" aria-hidden="true" />
                </div>
                {children}
            </main>

            <footer className="relative border-t border-line">
                <div className="mx-auto flex max-w-[1440px] flex-wrap items-center justify-between gap-2 px-4 py-4 font-mono text-[10px] text-faint sm:px-6 lg:px-8">
                    <span>
                        Rusttel v{props.version} · tenant {tenant} · storage {props.storageMode}
                    </span>
                    <span className="flex items-center gap-3">
                        <a href="/metrics" target="_blank" rel="noreferrer" className="hover:text-ink">
                            /metrics
                        </a>
                        <a href="/up" target="_blank" rel="noreferrer" className="hover:text-ink">
                            /up
                        </a>
                    </span>
                </div>
            </footer>
        </div>
    );
}
