// SPDX-License-Identifier: GPL-3.0-or-later
// Pulls @testing-library/jest-dom's custom matchers into Vitest's `expect`
// type surface so component tests can use `toBeInTheDocument`,
// `toHaveAttribute`, … without TypeScript errors. The matchers are registered
// at runtime by `test-setup.ts`; this file is the compile-time counterpart.
import '@testing-library/jest-dom/vitest';
