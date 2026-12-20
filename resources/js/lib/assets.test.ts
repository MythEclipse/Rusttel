import { describe, expect, test } from 'vitest';
import { readFileSync } from 'fs';
import { join } from 'path';
import { fileURLToPath } from 'url';

const PUBLIC = join(fileURLToPath(new URL('../../../public', import.meta.url)));

const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

const assets = [
    { path: 'apple-touch-icon.png', type: 'png' },
    { path: 'favicon.svg', type: 'svg' },
    { path: 'icon-192.png', type: 'png' },
    { path: 'icon-512.png', type: 'png' },
    { path: 'logo.png', type: 'png' },
    { path: 'og-image.png', type: 'png' },
];

describe('brand assets', () => {
    test.each(assets)('the $path asset is present and valid', ({ path, type }) => {
        const file = join(PUBLIC, path);
        expect(() => readFileSync(file)).not.toThrow();
        const contents = readFileSync(file);
        expect(contents.length).toBeGreaterThan(0);
        if (type === 'png') {
            expect(contents.subarray(0, PNG_SIGNATURE.length)).toEqual(PNG_SIGNATURE);
        } else {
            const markup = contents.toString('utf8');
            expect(markup.startsWith('<svg')).toBe(true);
            expect(markup.includes('</svg>')).toBe(true);
        }
    });
});
