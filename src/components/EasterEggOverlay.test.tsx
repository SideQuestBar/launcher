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

const { webgl } = vi.hoisted(() => ({ webgl: { missing: false } }));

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
      constructor() {
        if (webgl.missing) throw new Error('Error creating WebGL context.');
      }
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

// Captures the loader's success callbacks so a case can decide when (and
// with what) the GLB "arrives". Left uncalled, the tick loop's
// `model === null` branch is exercised, which is what most cases want.
const { loadCallbacks } = vi.hoisted(() => ({
  loadCallbacks: [] as Array<(gltf: { scene: unknown }) => void>,
}));

vi.mock('three/examples/jsm/loaders/GLTFLoader.js', () => ({
  GLTFLoader: class {
    load(_url: string, onLoad: (gltf: { scene: unknown }) => void) {
      loadCallbacks.push(onLoad);
    }
  },
}));

function fakeMesh() {
  const texture = { isTexture: true, dispose: vi.fn() };
  const extraTexture = { isTexture: true, dispose: vi.fn() };
  const material = { map: texture, normalMap: extraTexture, dispose: vi.fn() };
  const geometry = { dispose: vi.fn() };
  return { texture, extraTexture, material, geometry, mesh: { geometry, material } };
}

beforeEach(() => {
  vi.mocked(invoke).mockClear();
  loadCallbacks.length = 0;
});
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

  it('restores it where nothing can be drawn in 3D, too', () => {
    webgl.missing = true;
    try {
      const { container, unmount } = render(() => <EasterEggOverlay />);
      expect(container.querySelector('div > div')).not.toBeNull();
      expect(container.querySelector('canvas')).toBeNull();
      unmount();
      expect(invoke).toHaveBeenLastCalledWith('set_vibration_suppressed', { suppressed: false });
    } finally {
      webgl.missing = false;
    }
  });

  it('disposes geometry, material AND every texture the material references', () => {
    // Material.dispose() does not free the textures a material points at, so
    // without an explicit texture pass every open/close leaks their VRAM.
    const { unmount } = render(() => <EasterEggOverlay />);
    const onLoad = loadCallbacks[0];
    expect(onLoad).toBeDefined();

    // Unmount first so the late-arrival branch runs disposeObject on the GLB.
    unmount();
    const f = fakeMesh();
    onLoad?.({ scene: { traverse: (cb: (o: unknown) => void) => cb(f.mesh) } });

    expect(f.geometry.dispose).toHaveBeenCalled();
    expect(f.material.dispose).toHaveBeenCalled();
    expect(f.texture.dispose).toHaveBeenCalled();
    expect(f.extraTexture.dispose).toHaveBeenCalled();
  });

  it('disposes textures for multi-material meshes too', () => {
    const { unmount } = render(() => <EasterEggOverlay />);
    const onLoad = loadCallbacks[0];
    unmount();

    const a = fakeMesh();
    const b = fakeMesh();
    const mesh = { geometry: a.geometry, material: [a.material, b.material] };
    onLoad?.({ scene: { traverse: (cb: (o: unknown) => void) => cb(mesh) } });

    expect(a.texture.dispose).toHaveBeenCalled();
    expect(b.texture.dispose).toHaveBeenCalled();
  });
});
