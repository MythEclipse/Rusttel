import { describe, expect, test } from 'vitest';
import { readFileSync } from 'fs';
import { join } from 'path';
import { fileURLToPath } from 'url';

const PUBLIC = join(fileURLToPath(new URL('../../../public', import.meta.url)));

const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

// An SVG may legitimately begin with an XML declaration (e.g. `<?xml ... ?>`);
// strip it before asserting the document root so the check stays robust.
function svgRoot(markup: string): string {
    return markup.replace(/^\s*<\?xml[^>]*\?>\s*/u, '');
}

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
        let contents!: Buffer;
        expect(() => {
            contents = readFileSync(file);
        }).not.toThrow();
        expect(contents.length).toBeGreaterThan(0);
        if (type === 'png') {
            expect(contents.subarray(0, PNG_SIGNATURE.length)).toEqual(PNG_SIGNATURE);
        } else {
            const markup = contents.toString('utf8');
            expect(svgRoot(markup).startsWith('<svg')).toBe(true);
            expect(markup.includes('</svg>')).toBe(true);
        }
    });
});

describe('svgRoot', () => {
    test('strips an xml declaration before the svg root element', () => {
        expect(svgRoot('<?xml version="1.0" encoding="UTF-8"?><svg></svg>').startsWith('<svg')).toBe(true);
    });
    test('treats svg without a declaration unchanged', () => {
        expect(svgRoot('<svg></svg>').startsWith('<svg')).toBe(true);
    });
    test('ignores leading whitespace before the declaration', () => {
        expect(svgRoot('\n<?xml version="1.0"?><svg></svg>').startsWith('<svg')).toBe(true);
    });
});
