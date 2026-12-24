// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from '@tauri-apps/api/core';
import { onCleanup, onMount } from 'solid-js';
import * as THREE from 'three';
import { GLTFLoader } from 'three/examples/jsm/loaders/GLTFLoader.js';
import modelUrl from '../assets/maxwell_the_cat_dingus.glb?url';
import { logError } from '../lib/log';
import s from './EasterEggOverlay.module.css';

const STICK_DEADZONE = 0.15;
// Top angular speed in rad/s (~3.2 rev/sec). Reached at full deflection
// after the spin-up ramp completes.
const MAX_SPIN_SPEED = 20;
// Seconds the stick must be held fully deflected for the ramp to hit max.
// Partial deflection caps proportionally lower but takes the same time.
const SPIN_RAMP_DURATION = 6.0;
// Exponent of the hold-time → target-speed curve. `> 1` means slow start,
// accelerating finish. Quadratic feels like a measured wind-up; 3+ feels
// almost stationary at first and is reserved for stronger easter eggs.
const SPIN_RAMP_POWER = 2.0;
// Time constant for decay back to zero once the stick is released, so the
// model keeps spinning briefly after the user lets go.
const SPIN_DECAY_TAU = 1.8;
// Time constant for active braking: when the stick is pushed opposite to
// the current spin we want the model to stop noticeably faster than a
// passive release, then build up in the new direction via the ramp.
const SPIN_BRAKE_TAU = 0.3;
// Once |yawVel| falls below this floor while braking, switch to the
// ramp-up branch so the new direction starts cleanly from zero rather
// than chasing the exponential decay's long tail.
const SPIN_BRAKE_FLOOR = 0.5;
// Distance from the camera to the model origin. Kept constant - vertical
// stick input orbits the camera along an arc at this radius.
const CAMERA_DISTANCE = 3;
// Maximum camera elevation in radians (~32° up and down). Bounded so the
// view never flips, but generous enough to peek over and under the model.
const MAX_PITCH = 0.55;
// Smoothing time constant for pitch follow. Short enough to feel direct
// (no coast), long enough to avoid jitter from noisy stick centres.
const PITCH_TAU = 0.15;

function applyDeadzone(v: number): number {
  if (Math.abs(v) < STICK_DEADZONE) return 0;
  const sign = Math.sign(v);
  return sign * ((Math.abs(v) - STICK_DEADZONE) / (1 - STICK_DEADZONE));
}

function readStickYaw(): number {
  const pads = navigator.getGamepads?.() ?? [];
  let yaw = 0;
  for (const pad of pads) {
    if (!pad) continue;
    // Sum both sticks' horizontal axis so either one rotates the model.
    // Standard mapping: axes[0] = left stick X, axes[2] = right stick X.
    yaw += applyDeadzone(pad.axes[0] ?? 0) + applyDeadzone(pad.axes[2] ?? 0);
  }
  return Math.max(-1, Math.min(1, yaw));
}

function readStickPitch(): number {
  const pads = navigator.getGamepads?.() ?? [];
  let pitch = 0;
  for (const pad of pads) {
    if (!pad) continue;
    // Standard mapping: axes[1] = left stick Y, axes[3] = right stick Y.
    // Browsers report Y down-positive; negate so pushing up raises the camera.
    pitch += -(applyDeadzone(pad.axes[1] ?? 0) + applyDeadzone(pad.axes[3] ?? 0));
  }
  return Math.max(-1, Math.min(1, pitch));
}

/**
 * `Material.dispose()` only frees the material's own GPU program - the
 * textures it references (`map`, `normalMap`, …) keep their VRAM until they
 * are disposed individually. Every konami open/close would otherwise leak the
 * GLB's textures, which adds up on a launcher that runs for weeks. Texture
 * slots are plain own properties on the material, so walking its values and
 * disposing everything flagged `isTexture` covers all of them without
 * hardcoding a slot list.
 */
function disposeMaterial(material: THREE.Material) {
  for (const value of Object.values(material as unknown as Record<string, unknown>)) {
    const texture = value as THREE.Texture | null;
    if (texture?.isTexture) texture.dispose();
  }
  material.dispose();
}

function disposeObject(root: THREE.Object3D) {
  root.traverse((obj) => {
    const mesh = obj as THREE.Mesh;
    if (mesh.geometry) mesh.geometry.dispose();
    const material = mesh.material;
    if (Array.isArray(material)) {
      for (const m of material) disposeMaterial(m);
    } else if (material) {
      disposeMaterial(material);
    }
  });
}

export default function EasterEggOverlay() {
  let container: HTMLDivElement | undefined;

  onMount(() => {
    if (!container) return;

    // Suppress controller rumble while the overlay is up. The controller
    // thread still emits nav events for left-stick deflection (gilrs maps
    // LeftStickX/Y → nav_*); without this the pad buzzes on every micro-
    // adjustment while spinning. Restored in onCleanup.
    invoke('set_vibration_suppressed', { suppressed: true }).catch((err) =>
      logError('set_vibration_suppressed(true) failed', err),
    );
    onCleanup(() => {
      invoke('set_vibration_suppressed', { suppressed: false }).catch((err) =>
        logError('set_vibration_suppressed(false) failed', err),
      );
    });

    // Throws where there is no WebGL, for example with `ui.softwareRendering`:
    // the stage stays empty then, and B still leaves it.
    let renderer: THREE.WebGLRenderer;
    try {
      renderer = new THREE.WebGLRenderer({ antialias: true, alpha: false });
    } catch (err) {
      logError('EasterEggOverlay: cannot draw in 3D', err);
      return;
    }

    const scene = new THREE.Scene();
    scene.background = new THREE.Color(0x000000);

    const camera = new THREE.PerspectiveCamera(
      45,
      container.clientWidth / container.clientHeight,
      0.1,
      100,
    );
    camera.position.set(0, 0, CAMERA_DISTANCE);

    renderer.setPixelRatio(window.devicePixelRatio);
    renderer.setSize(container.clientWidth, container.clientHeight);
    container.appendChild(renderer.domElement);

    const ambient = new THREE.AmbientLight(0xffffff, 0.8);
    scene.add(ambient);
    const key = new THREE.DirectionalLight(0xffffff, 1.2);
    key.position.set(2, 3, 4);
    scene.add(key);
    const fill = new THREE.DirectionalLight(0xffffff, 0.4);
    fill.position.set(-3, -1, 2);
    scene.add(fill);

    const pivot = new THREE.Group();
    scene.add(pivot);

    let model: THREE.Object3D | null = null;
    let disposed = false;
    const loader = new GLTFLoader();
    loader.load(
      modelUrl,
      (gltf) => {
        // The overlay may unmount before the GLB arrives; the cleanup's
        // disposeObject(scene) has already run by then, so free the model
        // here instead of leaking its GPU resources.
        if (disposed) {
          disposeObject(gltf.scene);
          return;
        }
        const root = gltf.scene;
        const box = new THREE.Box3().setFromObject(root);
        const size = box.getSize(new THREE.Vector3());
        const center = box.getCenter(new THREE.Vector3());
        const maxDim = Math.max(size.x, size.y, size.z) || 1;
        const scale = 1.6 / maxDim;
        root.scale.setScalar(scale);
        root.position.sub(center.multiplyScalar(scale));
        pivot.add(root);
        model = root;
      },
      undefined,
      (err) => {
        logError('EasterEggOverlay: failed to load GLB', err);
      },
    );

    const handleResize = () => {
      if (!container) return;
      const w = container.clientWidth;
      const h = container.clientHeight;
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
      renderer.setSize(w, h);
    };
    window.addEventListener('resize', handleResize);

    let rafId = 0;
    let lastTs = performance.now();
    let yawVel = 0;
    let yawHoldDir = 0;
    let yawHoldTime = 0;
    let pitch = 0;
    const tick = (ts: number) => {
      const dt = Math.min(0.1, (ts - lastTs) / 1000);
      lastTs = ts;

      if (model) {
        const yawInput = readStickYaw();
        const inputDir = Math.sign(yawInput);
        const braking =
          inputDir !== 0 && yawInput * yawVel < 0 && Math.abs(yawVel) > SPIN_BRAKE_FLOOR;

        if (inputDir === 0) {
          yawHoldDir = 0;
          yawHoldTime = 0;
          const blend = 1 - Math.exp(-dt / SPIN_DECAY_TAU);
          yawVel += -yawVel * blend;
        } else if (braking) {
          // Stick opposes current spin - brake hard. Hold time stays
          // pinned at 0 so the new direction's ramp restarts from rest
          // once we cross the brake floor.
          yawHoldDir = inputDir;
          yawHoldTime = 0;
          const blend = 1 - Math.exp(-dt / SPIN_BRAKE_TAU);
          yawVel += -yawVel * blend;
        } else {
          // Power-curve ramp on hold time: slow start, accelerating finish.
          // Velocity tracks the ramped target directly so the felt shape of
          // the wind-up matches SPIN_RAMP_POWER exactly.
          if (inputDir !== yawHoldDir) {
            yawHoldDir = inputDir;
            yawHoldTime = dt;
          } else {
            yawHoldTime += dt;
          }
          const ramp = Math.min(1, (yawHoldTime / SPIN_RAMP_DURATION) ** SPIN_RAMP_POWER);
          yawVel = yawInput * MAX_SPIN_SPEED * ramp;
        }
        pivot.rotation.y += yawVel * dt;
      }

      // Vertical stick → camera elevation. No momentum: pitch follows the
      // stick directly (small lerp for smoothness) and snaps back to level
      // when released, keeping the model framed head-on most of the time.
      const pitchTarget = readStickPitch() * MAX_PITCH;
      const pitchBlend = 1 - Math.exp(-dt / PITCH_TAU);
      pitch += (pitchTarget - pitch) * pitchBlend;
      camera.position.y = CAMERA_DISTANCE * Math.sin(pitch);
      camera.position.z = CAMERA_DISTANCE * Math.cos(pitch);
      camera.lookAt(0, 0, 0);

      renderer.render(scene, camera);
      rafId = requestAnimationFrame(tick);
    };
    rafId = requestAnimationFrame(tick);

    onCleanup(() => {
      disposed = true;
      cancelAnimationFrame(rafId);
      window.removeEventListener('resize', handleResize);
      disposeObject(scene);
      renderer.dispose();
      if (renderer.domElement.parentNode) {
        renderer.domElement.parentNode.removeChild(renderer.domElement);
      }
    });
  });

  return (
    <div class={s.overlay}>
      <div
        class={s.stage}
        ref={(el) => {
          container = el;
        }}
      />
    </div>
  );
}
