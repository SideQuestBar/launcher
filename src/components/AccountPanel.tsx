// SPDX-License-Identifier: GPL-3.0-or-later
import { QrCode } from '@ark-ui/solid/qr-code';
import { invoke } from '@tauri-apps/api/core';
import { Camera, Clock, Save, Star } from 'lucide-solid';
import {
  type Component,
  createEffect,
  createSignal,
  For,
  Match,
  on,
  onCleanup,
  onMount,
  Show,
  Switch,
} from 'solid-js';
import { locale, t } from '../i18n';
import { formatDuration } from '../lib/formatDuration';
import { logError } from '../lib/log';
import { signInFunnel } from '../lib/signInFunnel';
import { countUsage } from '../lib/usage';
import type { SignInLaunch } from '../store';
import { useLauncherStore } from '../store';
import type { Game, PlayerInfo, PlayerLogin, PlayerLoginStatus, PlayerStats } from '../types';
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
function SignIn(props: { onSignedIn: () => void; personalSaves: boolean; reason: string | null }) {
  const [state] = useLauncherStore();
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
      signInFunnel.codeShown();
      setPhase({ kind: 'waiting', login, declined });
      later(() => void poll(login), login.pollIntervalSecs * 1000);
    } catch (err) {
      logError('player_login_start failed', err);
      signInFunnel.unreachable();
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
        signInFunnel.approved();
        props.onSignedIn();
        break;
      case 'cancelled':
        signInFunnel.declined();
        void start(true);
        break;
      default:
        if (status === 'expired') signInFunnel.expired();
        void start();
    }
  }

  onMount(() => {
    signInFunnel.opened(props.reason !== null);
    void start();
  });
  onCleanup(() => {
    disposed = true;
    if (timer !== undefined) clearTimeout(timer);
    // `player_changed` may beat the poll's answer: signed in all the same.
    if (state.player.info) signInFunnel.approved();
    signInFunnel.closed();
  });

  return (
    <div class={s.columns}>
      <div class={s.column}>
        <h2 class={s.title}>{t('player.login.title')}</h2>
        <Show when={props.reason}>
          {(reason) => (
            <p class={s.reason} data-testid="login-reason">
              {reason()}
            </p>
          )}
        </Show>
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
              <div class={s.login}>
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
              </div>
            )}
          </Match>
        </Switch>
      </div>
      <Benefits personalSaves={props.personalSaves} />
    </div>
  );
}

type BenefitId = 'saves' | 'screenshots' | 'playtime' | 'favorites';

const BENEFITS: { id: BenefitId; icon: Component<{ size?: number }> }[] = [
  { id: 'saves', icon: Save },
  { id: 'screenshots', icon: Camera },
  { id: 'playtime', icon: Clock },
  { id: 'favorites', icon: Star },
];

/** What signing in is good for. Cloud saves are only promised where they work. */
function Benefits(props: { personalSaves: boolean }) {
  const shown = () => BENEFITS.filter((b) => b.id !== 'saves' || props.personalSaves);
  return (
    <div class={s.side} data-testid="account-benefits">
      <h3 class={s.sideTitle}>{t('player.benefits.title')}</h3>
      <ul class={s.benefits}>
        <For each={shown()}>
          {(b) => (
            <li class={s.benefit} data-benefit={b.id}>
              <span class={s.benefitIcon}>
                <b.icon size={22} />
              </span>
              <span class={s.benefitBody}>
                <span class={s.benefitTitle}>{t(`player.benefits.${b.id}.title`)}</span>
                <span class={s.benefitText}>{t(`player.benefits.${b.id}.text`)}</span>
              </span>
            </li>
          )}
        </For>
      </ul>
    </div>
  );
}

function playedOn(iso: string | null): string | null {
  const date = iso ? new Date(iso) : null;
  if (!date || Number.isNaN(date.getTime())) return null;
  return date.toLocaleDateString(locale(), { day: 'numeric', month: 'short', year: 'numeric' });
}

function Stats(props: { stats: PlayerStats | null; favorites: number }) {
  return (
    <div class={s.side} data-testid="account-stats">
      <h3 class={s.sideTitle}>{t('player.stats.title')}</h3>
      <Show when={props.stats} fallback={<p class={s.sideText}>{t('player.signedIn.explain')}</p>}>
        {(stats) => (
          <div class={s.stats}>
            <dl class={s.tiles}>
              <div class={s.tile}>
                <dt>{t('player.stats.playtime')}</dt>
                <dd>{stats().sessions > 0 ? formatDuration(stats().playtimeSecs) : '0'}</dd>
              </div>
              <div class={s.tile}>
                <dt>{t('player.stats.games')}</dt>
                <dd>{stats().games}</dd>
              </div>
              <div class={s.tile}>
                <dt>{t('player.stats.favorites')}</dt>
                <dd>{props.favorites}</dd>
              </div>
            </dl>
            <Show
              when={stats().lastPlayed}
              fallback={<p class={s.sideText}>{t('player.stats.empty')}</p>}
            >
              {(last) => (
                <dl class={s.rows}>
                  <div class={s.row}>
                    <dt>{t('player.stats.lastPlayed')}</dt>
                    <dd>
                      <span class={s.rowGame}>{last().title}</span>
                      <Show when={playedOn(last().endedAt)}>
                        {(date) => <span class={s.rowDetail}>{date()}</span>}
                      </Show>
                    </dd>
                  </div>
                  <Show when={stats().mostPlayed}>
                    {(most) => (
                      <div class={s.row}>
                        <dt>{t('player.stats.mostPlayed')}</dt>
                        <dd>
                          <span class={s.rowGame}>{most().title}</span>
                          <span class={s.rowDetail}>{formatDuration(most().playtimeSecs)}</span>
                        </dd>
                      </div>
                    )}
                  </Show>
                </dl>
              )}
            </Show>
          </div>
        )}
      </Show>
    </div>
  );
}

function SignedIn(props: {
  player: PlayerInfo;
  stats: PlayerStats | null;
  favorites: number;
  onSignOut: () => void;
}) {
  return (
    <div class={s.columns}>
      <div class={s.column}>
        <PlayerAvatar player={props.player} size="large" />
        <h2 class={s.title}>{props.player.name}</h2>
        <button type="button" class={s.signOut} onClick={() => props.onSignOut()}>
          <ControlHint controls="a" label={t('player.signOut')} />
        </button>
      </div>
      <Stats stats={props.stats} favorites={props.favorites} />
    </div>
  );
}

/** Why the panel asks to sign in before a launch (the option's `signIn`). */
export function signInReason(launch: SignInLaunch, games: Game[]): string {
  const option = games.find((g) => g.id === launch.gameId)?.launchOptions[launch.optionIndex];
  const leaderboard = !!option?.leaderboard;
  if (launch.guest)
    return leaderboard ? t('player.login.forLeaderboard') : t('player.login.suggested');
  return leaderboard ? t('player.login.requiredLeaderboard') : t('player.login.required');
}

/**
 * The player panel (View button): QR sign-in, or who is signed in. Opened
 * before a launch (`signInToLaunch`), it says why, `onSignedIn` starts the
 * game, and a guest may play anyway where the option allows it (`onGuest`).
 */
export default function AccountPanel(props: {
  onSignOut: () => void;
  onSignedIn?: () => void;
  onGuest?: () => void;
}) {
  const [state, actions] = useLauncherStore();
  const launch = () => (state.player.info ? null : state.signInToLaunch);
  const reason = () => {
    const l = launch();
    return l ? signInReason(l, state.games) : null;
  };
  onMount(() => {
    if (state.player.info) countUsage('screen_open', 'account');
  });
  // `player_changed` may beat the poll's answer, which then never comes.
  createEffect(
    on(
      () => state.player.info !== null,
      (signedIn, was) => {
        if (signedIn && was === false && state.signInToLaunch) props.onSignedIn?.();
      },
    ),
  );
  return (
    <div class={s.overlay} data-testid="account-panel">
      <div class={s.panel}>
        <Show
          when={state.player.info}
          fallback={
            <SignIn
              onSignedIn={() => (props.onSignedIn ? props.onSignedIn() : actions.setView('main'))}
              personalSaves={state.player.personalSaves}
              reason={reason()}
            />
          }
        >
          {(player) => (
            <SignedIn
              player={player()}
              stats={state.player.stats}
              favorites={state.player.favorites.length}
              onSignOut={props.onSignOut}
            />
          )}
        </Show>
        <div class={s.footer}>
          <Show when={launch()?.guest}>
            <button type="button" class={s.guest} onClick={() => props.onGuest?.()}>
              <ControlHint controls="x" label={t('player.login.playAsGuest')} />
            </button>
          </Show>
          <button type="button" class={s.back} onClick={() => actions.setView('main')}>
            <ControlHint controls={['b', 'view']} label={t('hints.back')} />
          </button>
        </div>
      </div>
    </div>
  );
}
