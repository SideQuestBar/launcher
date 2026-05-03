// SPDX-License-Identifier: GPL-3.0-or-later
import { QrCode } from '@ark-ui/solid/qr-code';
import { invoke } from '@tauri-apps/api/core';
import { createSignal, Match, onCleanup, onMount, Show, Switch } from 'solid-js';
import { t } from '../i18n';
import { logError } from '../lib/log';
import { useLauncherStore } from '../store';
import type { PlayerInfo, PlayerLogin, PlayerLoginStatus } from '../types';
import s from './AccountPanel.module.css';
import ControlHint from './ControlHint';
import PlayerAvatar from './PlayerAvatar';

/** Retry delay after the platform couldn't be reached. */
const RETRY_MS = 5000;

type Phase =
  | { kind: 'starting' }
  | { kind: 'waiting'; login: PlayerLogin; declined: boolean }
  | { kind: 'error' };

/** `https://host/link?code=…` → `host/link`, for typing the code in by hand. */
function linkPage(url: string): string {
  try {
    const u = new URL(url);
    return `${u.host}${u.pathname}`;
  } catch {
    return url;
  }
}

/**
 * The QR sign-in: asks the backend for a login, shows it, polls it until the
 * player approved it on their phone, and starts a new one when it expires.
 */
function SignIn(props: { onSignedIn: () => void }) {
  const [phase, setPhase] = createSignal<Phase>({ kind: 'starting' });
  const waiting = () => {
    const p = phase();
    return p.kind === 'waiting' ? p : null;
  };
  let disposed = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const later = (fn: () => void, ms: number) => {
    if (!disposed) timer = setTimeout(fn, ms);
  };

  async function start(declined = false) {
    try {
      const login = await invoke<PlayerLogin>('player_login_start');
      if (disposed) return;
      setPhase({ kind: 'waiting', login, declined });
      later(() => void poll(login), login.pollIntervalSecs * 1000);
    } catch (err) {
      logError('player_login_start failed', err);
      setPhase({ kind: 'error' });
      later(() => void start(), RETRY_MS);
    }
  }

  async function poll(login: PlayerLogin) {
    let status: PlayerLoginStatus;
    try {
      status = await invoke<PlayerLoginStatus>('player_login_poll', { id: login.id });
    } catch (err) {
      logError('player_login_poll failed', err);
      later(() => void poll(login), RETRY_MS);
      return;
    }
    if (disposed) return;
    switch (status) {
      case 'pending':
        later(() => void poll(login), login.pollIntervalSecs * 1000);
        break;
      case 'approved':
        props.onSignedIn();
        break;
      case 'cancelled':
        void start(true);
        break;
      default:
        void start();
    }
  }

  onMount(() => void start());
  onCleanup(() => {
    disposed = true;
    if (timer !== undefined) clearTimeout(timer);
  });

  return (
    <>
      <h2 class={s.title}>{t('player.login.title')}</h2>
      <Switch>
        <Match when={phase().kind === 'starting'}>
          <div class={s.qrPlaceholder} data-testid="login-starting" />
        </Match>
        <Match when={phase().kind === 'error'}>
          <div class={s.qrPlaceholder} />
          <p class={s.error}>{t('player.login.unreachable')}</p>
        </Match>
        <Match when={waiting()}>
          {(w) => (
            <>
              <QrCode.Root value={w().login.url} class={s.qrCode}>
                <QrCode.Frame>
                  <QrCode.Pattern />
                </QrCode.Frame>
              </QrCode.Root>
              <p class={s.text}>{t('player.login.scan')}</p>
              <p class={s.manual}>
                {t('player.login.manual', { page: linkPage(w().login.url) })}{' '}
                <span class={s.code}>{w().login.code}</span>
              </p>
              <Show when={w().declined}>
                <p class={s.error}>{t('player.login.declined')}</p>
              </Show>
            </>
          )}
        </Match>
      </Switch>
    </>
  );
}

function SignedIn(props: { player: PlayerInfo; onSignOut: () => void }) {
  return (
    <>
      <PlayerAvatar player={props.player} size="large" />
      <h2 class={s.title}>{props.player.name}</h2>
      <p class={s.text}>{t('player.signedIn.explain')}</p>
      <button type="button" class={s.signOut} onClick={() => props.onSignOut()}>
        <ControlHint controls="a" label={t('player.signOut')} />
      </button>
    </>
  );
}

/** The player panel (View button): QR sign-in, or who is signed in. */
export default function AccountPanel(props: { onSignOut: () => void }) {
  const [state, actions] = useLauncherStore();
  return (
    <div class={s.overlay} data-testid="account-panel">
      <div class={s.panel}>
        <Show
          when={state.player.info}
          fallback={<SignIn onSignedIn={() => actions.setView('main')} />}
        >
          {(player) => <SignedIn player={player()} onSignOut={props.onSignOut} />}
        </Show>
        <button type="button" class={s.back} onClick={() => actions.setView('main')}>
          <ControlHint controls={['b', 'view']} label={t('hints.back')} />
        </button>
      </div>
    </div>
  );
}
