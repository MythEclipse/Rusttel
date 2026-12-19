import { describe, expect, test } from 'vitest';

import { formatNumber, tenantHeaders } from './api';

describe('formatNumber', () => {
    test('returns the input unchanged for small finite numbers', () => {
        expect(formatNumber(5)).toBe('5');
        expect(formatNumber(0)).toBe('0');
        expect(formatNumber(-3)).toBe('-3');
    });

    test('formats thousands with a k suffix', () => {
        expect(formatNumber(999)).toBe('999');
        expect(formatNumber(1_500)).toBe('1.50k');
    });

    test('formats millions with an M suffix', () => {
        expect(formatNumber(1_500_000)).toBe('1.50M');
    });

    test('returns the string form for non-finite values', () => {
        expect(formatNumber(NaN)).toBe('NaN');
        expect(formatNumber(Infinity)).toBe('Infinity');
    });
});

describe('tenantHeaders', () => {
    test('defaults to the default tenant outside a browser', () => {
        expect(tenantHeaders()).toEqual({
            Accept: 'application/json',
            'X-Scope-OrgID': 'default',
        });
    });

    test('merges extra headers into the defaults', () => {
        expect(tenantHeaders({ Authorization: 'Bearer x' })).toEqual({
            Accept: 'application/json',
            'X-Scope-OrgID': 'default',
            Authorization: 'Bearer x',
        });
    });
});
