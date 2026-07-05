// SPDX-License-Identifier: GPL-3.0-or-later
// UNIT-F-33 - EasterEggOverlay. The component is mostly imperative Three.js
// animation that can't run under happy-dom (no WebGL), so the 3D stack is
// stubbed. What's worth pinning is the observable contract: the overlay
// suppresses controller rumble on mount and restores it on cleanup.

import { render } from '@solidjs/testing-library';
import { invoke } from '@tauri-apps/api/core';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import EasterEggOverlay from './EasterEggOverlay';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(undefined) }));
vi.mock('../lib/log', () => ({
  log: { info: vi.fn(), warn: vi.fn(), error: vi.fn(), debug: vi.fn() },
  logError: vi.fn(),
}));

// Minimal Three.js doubles - just enough surface for the mount path to run
// without a real WebGL context.
vi.mock('three', () => {
  class Vec3 {
    x = 0;
    y = 0;
    z = 0;
    set() {
      return this;
    }
    sub() {
      return this;
    }
    multiplyScalar() {
      return this;
    }
    getSize() {
      return new Vec3();
    }
    getCenter() {
      return new Vec3();
    }
  }
  return {
    Scene: class {
      background: unknown = null;
      add() {}
      traverse() {}
    },
    Color: class {},
    PerspectiveCamera: class {
      aspect = 1;
      position = new Vec3();
      updateProjectionMatrix() {}
      lookAt() {}
    },
    WebGLRenderer: class {
      domElement = document.createElement('canvas');
      setPixelRatio() {}
      setSize() {}
      render() {}
      dispose() {}
    },
    AmbientLight: class {},
    DirectionalLight: class {
      position = new Vec3();
    },
    Group: class {
      rotation = { y: 0 };
      add() {}
    },
    Box3: class {
      setFromObject() {
        return this;
      }
      getSize() {
        return new Vec3();
      }
      getCenter() {
        return new Vec3();
      }
    },
    Vector3: Vec3,
  };
});

vi.mock('three/examples/jsm/loaders/GLTFLoader.js', () => ({
  GLTFLoader: class {
    // Never resolves a model - the tick loop's `model === null` branch is fine.
    load() {}
  },
}));

beforeEach(() => vi.mocked(invoke).mockClear());
afterEach(() => vi.clearAllMocks());

describe('EasterEggOverlay', () => {
  it('renders the overlay stage', () => {
    const { container } = render(() => <EasterEggOverlay />);
    expect(container.querySelector('div > div')).not.toBeNull();
  });

  it('suppresses controller rumble on mount', () => {
    render(() => <EasterEggOverlay />);
    expect(invoke).toHaveBeenCalledWith('set_vibration_suppressed', { suppressed: true });
  });

  it('restores controller rumble on cleanup', () => {
    const { unmount } = render(() => <EasterEggOverlay />);
    vi.mocked(invoke).mockClear();
    unmount();
    expect(invoke).toHaveBeenCalledWith('set_vibration_suppressed', { suppressed: false });
  });
});
