import { useCallback, useState } from 'react';

const MAX_HISTORY = 20;

function storageKey(namespace: string): string {
    return `rusttel:history:${namespace}`;
}

export function readHistory(namespace: string): string[] {
    if (typeof window === 'undefined') return [];
    try {
        const raw = window.localStorage.getItem(storageKey(namespace));
        const parsed = raw ? (JSON.parse(raw) as unknown) : [];
        return Array.isArray(parsed) ? parsed.filter((item): item is string => typeof item === 'string') : [];
    } catch {
        return [];
    }
}

export function useQueryHistory(namespace: string): {
    history: string[];
    remember: (query: string) => void;
    clear: () => void;
} {
    const [history, setHistory] = useState<string[]>(() => readHistory(namespace));

    const remember = useCallback(
        (query: string) => {
            const trimmed = query.trim();
            if (!trimmed) return;
            setHistory((current) => {
                const next = [trimmed, ...current.filter((item) => item !== trimmed)].slice(0, MAX_HISTORY);
                try {
                    window.localStorage.setItem(storageKey(namespace), JSON.stringify(next));
                } catch {
                    // ignore storage quota/access errors
                }
                return next;
            });
        },
        [namespace],
    );

    const clear = useCallback(() => {
        try {
            window.localStorage.removeItem(storageKey(namespace));
        } catch {
            // ignore storage access errors
        }
        setHistory([]);
    }, [namespace]);

    return { history, remember, clear };
}
