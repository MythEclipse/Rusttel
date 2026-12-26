export const AUTO_DASHBOARD_UID = 'auto-all-stats';

export interface Project {
    id: number;
    name: string;
    slug: string;
    description: string | null;
}

export interface TenantInfo {
    slug: string;
    series: number;
    samples: number;
}

export interface DashboardVariable {
    name: string;
    type: string;
    query?: string;
    values?: string[];
    default?: string;
    label?: string;
    labelName?: string;
}

export interface Transformation {
    type: string;
    label?: string;
    value?: string;
    regex?: string;
    replace?: string;
}

export interface DashboardModel {
    id: number;
    project_id: number;
    uid: string;
    title: string;
    panels: Panel[];
    variables: DashboardVariable[] | null;
    folder: string;
    version: number;
    tags: string[] | null;
}

export interface Panel {
    type: string;
    title?: string;
    query?: string;
    text?: string;
    unit?: string;
    transformations?: Transformation[];
    options?: Record<string, unknown>;
    [key: string]: unknown;
}

export interface AlertRule {
    id: number;
    name: string;
    query: string;
    for_seconds: number;
    keep_firing_for_seconds: number;
    labels: Record<string, string>;
    annotations: Record<string, string>;
    enabled: boolean;
    kind: string;
    record: string | null;
    group_name: string;
}

export interface ActiveAlert {
    labels: Record<string, string>;
    annotations: Record<string, string>;
    startsAt: string;
    endsAt: string;
    status: { state: string; silencedBy: number[]; inhibitedBy: number[] };
    value: string;
}

export interface Silence {
    id: number;
    matchers: { name: string; value: string; is_regex?: boolean; isRegex?: boolean }[];
    starts_at: number;
    ends_at: number;
    created_by: string;
    comment: string;
}

export interface AuthUser {
    id: number;
    name: string;
    email: string;
    avatar: string | null;
}

export interface AuthState {
    user: AuthUser | null;
    googleEnabled: boolean;
}

export interface SharedProps {
    projects: Project[];
    tenants: TenantInfo[];
    storageMode: string;
    version: string;
    status?: string | null;
    auth?: AuthState;
    [key: string]: unknown;
}

const TENANT_KEY = 'rusttel:tenant';

export function currentTenant(): string {
    if (typeof window === 'undefined') return 'default';
    try {
        return window.localStorage.getItem(TENANT_KEY) || 'default';
    } catch {
        return 'default';
    }
}

export function setTenant(slug: string): void {
    try {
        window.localStorage.setItem(TENANT_KEY, slug);
    } catch {
        // ignore storage access errors
    }
    window.location.reload();
}

export function tenantHeaders(extra: Record<string, string> = {}): Record<string, string> {
    return {
        Accept: 'application/json',
        'X-Scope-OrgID': currentTenant(),
        ...extra,
    };
}

export async function api<T>(path: string, init: RequestInit = {}): Promise<T> {
    const headers = tenantHeaders((init.headers as Record<string, string> | undefined) ?? {});
    const response = await fetch(path, { ...init, headers });
    if (response.status === 204) {
        return undefined as T;
    }
    const text = await response.text();
    let body: unknown = undefined;
    try {
        body = text ? JSON.parse(text) : undefined;
    } catch {
        body = text;
    }
    if (!response.ok) {
        if (response.status === 401 && typeof window !== 'undefined' && window.location.pathname !== '/login') {
            window.location.assign('/login');
        }
        const message =
            body && typeof body === 'object' && 'error' in body
                ? String((body as { error: unknown }).error)
                : body && typeof body === 'object' && 'message' in body
                  ? String((body as { message: unknown }).message)
                  : `HTTP ${response.status}`;
        throw new Error(message);
    }
    return body as T;
}

export function formatTime(ms: number): string {
    return new Date(ms).toLocaleTimeString();
}

export function formatNumber(value: number): string {
    if (!Number.isFinite(value)) return String(value);
    const abs = Math.abs(value);
    if (abs >= 1_000_000) return `${(value / 1_000_000).toFixed(2)}M`;
    if (abs >= 1_000) return `${(value / 1_000).toFixed(2)}k`;
    if (abs > 0 && abs < 0.001) return value.toExponential(2);
    return Number(value.toFixed(4)).toString();
}
