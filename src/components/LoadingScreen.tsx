// SPDX-License-Identifier: GPL-3.0-or-later
import { t } from '../i18n';
import s from './LoadingScreen.module.css';

export default function LoadingScreen() {
  return (
    <div class={s.loadingScreen}>
      <div class={s.loadingTitle}>{t('loading.title')}</div>
      <div class={s.loadingSpinner} />
    </div>
  );
}
