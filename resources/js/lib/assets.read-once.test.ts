import { describe, expect, test, vi } from 'vitest';
import { readFileSync } from 'fs';
import { join } from 'path';
import { fileURLToPath } from 'url';

// Wrap the real fs implementation so every read stays observable without
// stubbing out the actual file access.
vi.mock('fs', async (importOriginal) => {
    const actual = (await importOriginal()) as typeof import('fs');
    return {
        ...actual,
        readFileSync: vi.fn(actual.readFileSync.bind(actual)),
    };
});

const PUBLIC = join(fileURLToPath(new URL('../../../public', import.meta.url)));

const assets = [
    { path: 'apple-touch-icon.png' },
    { path: 'favicon.svg' },
    { path: 'icon-192.png' },
    { path: 'icon-512.png' },
    { path: 'logo.png' },
    { path: 'og-image.png' },
];

describe('brand assets read count', () => {
    test('reads each brand asset exactly once', () => {
        for (const { path } of assets) {
            const file = join(PUBLIC, path);
            expect(() => readFileSync(file)).not.toThrow();
        }
        expect(readFileSync).toHaveBeenCalledTimes(assets.length);
        for (const { path } of assets) {
            expect(readFileSync).toHaveBeenCalledWith(join(PUBLIC, path));
        }
    });
});
