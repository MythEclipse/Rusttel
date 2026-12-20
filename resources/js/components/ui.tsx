import type {
    ButtonHTMLAttributes,
    CSSProperties,
    InputHTMLAttributes,
    ReactNode,
    SelectHTMLAttributes,
    TextareaHTMLAttributes,
} from 'react';

export function cn(...classes: Array<string | false | null | undefined>): string {
    return classes.filter(Boolean).join(' ');
}

export const CHART_COLORS = [
    'var(--color-chart-1)',
    'var(--color-chart-2)',
    'var(--color-chart-3)',
    'var(--color-chart-4)',
    'var(--color-chart-5)',
    'var(--color-chart-6)',
];

export const inputClass =
    'w-full border-0 border-b border-line bg-transparent px-0 py-2 text-sm text-ink placeholder:text-faint transition-colors focus:border-accent focus:outline-none';

export const selectClass =
    'w-full border-0 border-b border-line bg-transparent px-0 py-2 text-sm text-ink transition-colors focus:border-accent focus:outline-none';

export const textareaClass =
    'w-full border border-line bg-sunken/60 px-3 py-2 font-mono text-xs text-ink placeholder:text-faint transition-colors focus:border-accent focus:outline-none';

export function Input({ className, ...props }: InputHTMLAttributes<HTMLInputElement>) {
    return <input className={cn(inputClass, className)} {...props} />;
}

export function Select({ className, ...props }: SelectHTMLAttributes<HTMLSelectElement>) {
    return <select className={cn(selectClass, className)} {...props} />;
}

export function Textarea({ className, ...props }: TextareaHTMLAttributes<HTMLTextAreaElement>) {
    return <textarea className={cn(textareaClass, className)} {...props} />;
}

type ButtonVariant = 'primary' | 'secondary' | 'ghost' | 'danger';
type ButtonSize = 'sm' | 'md';

const buttonVariants: Record<ButtonVariant, string> = {
    primary: 'border border-accent bg-accent text-accent-ink hover:bg-accent/90',
    secondary: 'border border-line bg-transparent text-ink hover:border-line-strong hover:bg-panel',
    ghost: 'border border-transparent text-muted hover:border-line hover:text-ink',
    danger: 'border border-transparent text-danger hover:border-danger/40 hover:bg-danger/10',
};

const buttonSizes: Record<ButtonSize, string> = {
    sm: 'h-8 px-3 text-xs',
    md: 'h-9 px-4 text-sm',
};

export function Button({
    variant = 'secondary',
    size = 'md',
    className,
    type = 'button',
    ...props
}: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: ButtonVariant; size?: ButtonSize }) {
    return (
        <button
            type={type}
            className={cn(
                'inline-flex shrink-0 items-center justify-center gap-2 rounded-[2px] font-medium transition-[background-color,border-color,color,transform] duration-150 ease-out active:scale-[0.98] disabled:pointer-events-none disabled:opacity-45',
                buttonVariants[variant],
                buttonSizes[size],
                className,
            )}
            {...props}
        />
    );
}

type Tone = 'neutral' | 'accent' | 'ok' | 'warn' | 'danger' | 'info';

const badgeTones: Record<Tone, string> = {
    neutral: 'border-line text-muted',
    accent: 'border-accent/40 bg-accent-soft text-accent',
    ok: 'border-ok/35 bg-ok/10 text-ok',
    warn: 'border-warn/35 bg-warn/10 text-warn',
    danger: 'border-danger/35 bg-danger/10 text-danger',
    info: 'border-info/35 bg-info/10 text-info',
};

export function Badge({
    tone = 'neutral',
    children,
    className,
}: {
    tone?: Tone;
    children: ReactNode;
    className?: string;
}) {
    return (
        <span
            className={cn(
                'inline-flex items-center gap-1.5 rounded-full border px-2 py-0.5 font-mono text-[10px] leading-4 tracking-[0.02em]',
                badgeTones[tone],
                className,
            )}
        >
            {children}
        </span>
    );
}

export function Panel({
    children,
    className,
    style,
}: {
    children: ReactNode;
    className?: string;
    style?: CSSProperties;
}) {
    return (
        <section className={cn('relative border border-line bg-panel', className)} style={style}>
            {children}
        </section>
    );
}

export function SectionHeader({ title, meta, actions }: { title: ReactNode; meta?: ReactNode; actions?: ReactNode }) {
    return (
        <div className="mb-3 flex flex-wrap items-end justify-between gap-3 border-b border-line pb-2">
            <div className="flex flex-wrap items-baseline gap-3">
                <h2 className="font-serif text-2xl leading-none tracking-tight text-ink">{title}</h2>
                {meta ? <span className="font-mono text-[11px] text-faint">{meta}</span> : null}
            </div>
            {actions ? <div className="flex flex-wrap items-center gap-2">{actions}</div> : null}
        </div>
    );
}

export function ErrorBanner({ message }: { message: string | null }) {
    if (!message) return null;
    return (
        <div className="my-4 border border-danger/40 bg-danger/10 px-3 py-2 text-sm text-danger" role="alert">
            {message}
        </div>
    );
}

export function EmptyState({ title, children }: { title: string; children?: ReactNode }) {
    return (
        <div className="border border-dashed border-line px-4 py-8 text-center">
            <p className="text-sm text-muted">{title}</p>
            {children ? <div className="mt-2 text-xs text-faint">{children}</div> : null}
        </div>
    );
}

export function Field({
    label,
    htmlFor,
    hint,
    children,
    className,
}: {
    label: string;
    htmlFor?: string;
    hint?: string;
    children: ReactNode;
    className?: string;
}) {
    return (
        <label className={cn('block', className)} htmlFor={htmlFor}>
            <span className="mb-1 block font-mono text-[10px] tracking-[0.04em] text-faint">{label}</span>
            {children}
            {hint ? <span className="mt-1 block text-[11px] text-faint">{hint}</span> : null}
        </label>
    );
}

export function LoadingText() {
    return <p className="font-mono text-[11px] text-faint">Loading…</p>;
}
