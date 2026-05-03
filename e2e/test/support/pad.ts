// SPDX-License-Identifier: GPL-3.0-or-later
//
// Thin JS-side wrapper around the python-evdev virtual pad daemon.
// One Pad instance per test session; spec files import the global `pad`
// from the wdio.conf.ts onPrepare hook.

import { type ChildProcessWithoutNullStreams, spawn } from 'node:child_process';
import { setTimeout as sleep } from 'node:timers/promises';

export type Button =
  | 'a'
  | 'b'
  | 'x'
  | 'y'
  | 'lb'
  | 'rb'
  | 'select'
  | 'start'
  | 'mode'
  | 'home'
  | 'guide'
  | 'thumb_l'
  | 'thumb_r'
  | 'dpad_left'
  | 'dpad_right'
  | 'dpad_up'
  | 'dpad_down'
  | 'nav_left'
  | 'nav_right'
  | 'nav_up'
  | 'nav_down';

type Resp = { ok: boolean; ready?: boolean; error?: string; [k: string]: unknown };

export class Pad {
  private readonly proc: ChildProcessWithoutNullStreams;
  private buffer = '';
  private pending: Array<(r: Resp) => void> = [];
  private ready: Promise<void>;

  constructor(scriptPath: string) {
    this.proc = spawn('python3', [scriptPath], {
      stdio: ['pipe', 'pipe', 'pipe'],
    });

    this.proc.stdout.setEncoding('utf8');
    this.proc.stdout.on('data', (chunk: string) => {
      this.buffer += chunk;
      let nl: number;
      while ((nl = this.buffer.indexOf('\n')) !== -1) {
        const line = this.buffer.slice(0, nl);
        this.buffer = this.buffer.slice(nl + 1);
        if (!line.trim()) continue;
        try {
          const resp = JSON.parse(line) as Resp;
          const next = this.pending.shift();
          if (next) next(resp);
        } catch {
          /* ignore non-JSON stderr-like lines */
        }
      }
    });

    this.proc.stderr.setEncoding('utf8');
    this.proc.stderr.on('data', (chunk: string) => {
      process.stderr.write(`[pad] ${chunk}`);
    });

    this.proc.on('error', (err) => {
      console.error('[pad] daemon error:', err);
    });

    this.ready = new Promise<void>((resolve, reject) => {
      this.pending.push((r) => {
        if (r.ok && r.ready) resolve();
        else reject(new Error(`pad init failed: ${JSON.stringify(r)}`));
      });
    });
  }

  async waitReady(timeoutMs = 5000): Promise<void> {
    let timer: NodeJS.Timeout | undefined;
    const timeout = new Promise<never>((_, reject) => {
      timer = setTimeout(
        () => reject(new Error(`pad daemon did not become ready within ${timeoutMs}ms`)),
        timeoutMs,
      );
    });
    try {
      await Promise.race([this.ready, timeout]);
    } finally {
      if (timer) clearTimeout(timer);
    }
  }

  private send(payload: Record<string, unknown>): Promise<Resp> {
    return new Promise((resolve, reject) => {
      const line = `${JSON.stringify(payload)}\n`;
      this.pending.push((r) => {
        if (r.ok) resolve(r);
        else reject(new Error(`pad ${payload.op} failed: ${r.error ?? 'unknown'}`));
      });
      this.proc.stdin.write(line);
    });
  }

  async press(button: Button, ms = 80): Promise<void> {
    await this.send({ op: 'press', button, ms });
  }

  async hold(button: Button, ms = 400): Promise<void> {
    await this.send({ op: 'hold', button, ms });
  }

  async down(button: Button): Promise<void> {
    await this.send({ op: 'down', button });
  }

  async up(button: Button): Promise<void> {
    await this.send({ op: 'up', button });
  }

  async stick(side: 'left' | 'right', x: number, y: number): Promise<void> {
    await this.send({ op: 'stick', side, x, y });
  }

  async trigger(side: 'left' | 'right', value: number): Promise<void> {
    await this.send({ op: 'trigger', side, value });
  }

  async reset(): Promise<void> {
    await this.send({ op: 'reset' });
  }

  async ping(): Promise<void> {
    await this.send({ op: 'ping' });
  }

  /** Sleep helper so specs don't need to import setTimeout themselves. */
  async wait(ms: number): Promise<void> {
    await sleep(ms);
  }

  kill(): void {
    this.proc.kill('SIGTERM');
  }
}

// Single shared instance per test session - populated by wdio.conf.ts
// `onPrepare` and torn down in `onComplete`.
let _pad: Pad | undefined;

export function setPad(p: Pad): void {
  _pad = p;
}

export function pad(): Pad {
  if (!_pad) throw new Error('pad not initialised - wdio.conf.ts must call setPad()');
  return _pad;
}
