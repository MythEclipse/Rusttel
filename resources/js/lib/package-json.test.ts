import { describe, expect, test } from 'vitest';

import packageJson from '../../../package.json' with { type: 'json' };

describe('package.json overrides', () => {
    test('overrides keys are sorted alphabetically', () => {
        const overrides = packageJson.overrides as Record<string, string>;
        const keys = Object.keys(overrides);
        expect(keys).toEqual([...keys].sort());
    });

    test('minimatch is pinned to 11.0.21', () => {
        const overrides = packageJson.overrides as Record<string, string>;
        expect(overrides.minimatch).toBe('11.0.21');
    });
});
