// happy-dom + vitest setup. Two things happen here:
//
// 1. Register `@testing-library/jest-dom`'s custom matchers (`toBeInTheDocument`,
//    `toHaveAttribute`, …). Without this, component tests that import any of
//    those matchers from `@testing-library/jest-dom` fail with a TypeError on
//    first use.
// 2. Ensure localStorage exists at module load - `src/i18n/index.ts` reads
//    the saved locale before any component renders. happy-dom ships a
//    localStorage shim, but make doubly sure it can write the key our tests
//    sometimes set during `setLocale` exercises.
import '@testing-library/jest-dom/vitest';

if (typeof window !== 'undefined' && !window.localStorage) {
  (window as unknown as { localStorage: Storage }).localStorage = {
    _store: new Map<string, string>(),
    getItem(k: string) {
      return (this._store as Map<string, string>).get(k) ?? null;
    },
    setItem(k: string, v: string) {
      (this._store as Map<string, string>).set(k, v);
    },
    removeItem(k: string) {
      (this._store as Map<string, string>).delete(k);
    },
    clear() {
      (this._store as Map<string, string>).clear();
    },
    key() {
      return null;
    },
    get length() {
      return (this._store as Map<string, string>).size;
    },
  } as unknown as Storage;
}
