// SPDX-License-Identifier: GPL-3.0-or-later
import countries from './countries-de';

const de = {
  menu: {
    title: 'Menü',
    help: 'Hilfe',
    about: 'Über',
    settings: 'Einstellungen',
    restart: 'Neustart',
    restartLauncher: 'Launcher neu starten',
    shutdown: 'Herunterfahren',
  },
  playing: {
    playingTitle: 'Spielt {{ title }}',
    resumeGame: 'Spiel fortsetzen',
    returnToMenu: 'Zurück zum Menü',
    aboutGame: 'Über das Spiel',
    exitTitle: 'Spiel beenden?',
    releasedIn: 'Erschienen {{ year }}',
    players: 'Spieler: {{ players }}',
    sessionPlaytime: 'Gespielt: {{ duration }}',
    totalPlaytime: 'Gesamt: {{ duration }}',
    thisSessionPlaytime: 'Diese Sitzung: {{ duration }}',
  },
  about: {
    title: 'Über',
    heading: 'SideLauncher',
    version: 'Version {{ version }}',
    description:
      'Ein anpassbarer, Controller-freundlicher Spielstarter für Arcade-Automaten, Kiosk-Umgebungen und Wohnzimmer-Setups.',
    credit: 'Erstellt von Rafael Keramidas für SideQuest Bar, Budapest.',
    licenseText:
      'Veröffentlicht unter der GNU General Public License v3.0 (GPL-3.0) auf GitHub:',
    licenses: 'Lizenzen',
  },
  help: {
    title: 'Hilfe',
  },
  settings: {
    title: 'Einstellungen',
    language: 'Sprache',
    volume: 'Lautstärke',
    volumeValue: '{{ value }}%',
  },
  confirm: {
    shutdownTitle: 'Herunterfahren bestätigen',
    restartTitle: 'Neustart bestätigen',
    restartLauncherTitle: 'Launcher-Neustart bestätigen',
    shutdownQuestion: 'Möchten Sie das Gerät wirklich herunterfahren?',
    restartQuestion: 'Möchten Sie das Gerät wirklich neu starten?',
    restartLauncherQuestion: 'Möchten Sie den Launcher wirklich neu starten?',
    yes: 'Ja',
    no: 'Nein',
  },
  hints: {
    navigate: 'Navigieren',
    select: 'Auswählen',
    close: 'Schließen',
    back: 'Zurück',
    scroll: 'Scrollen',
    adjust: 'Anpassen',
    confirm: 'Bestätigen',
    cancel: 'Abbrechen',
    licenses: 'Lizenzen',
    launch: 'Starten',
    videoScreenshots: 'Video / Screenshots',
    category: 'Kategorie',
    help: 'Hilfe',
    returnToGame: 'Zurück zum Spiel',
    closeGame: 'Spiel beenden',
  },
  game: {
    currentlyPlaying: 'Wird gespielt',
    pressGuideToOpenMenu: 'Guide-Taste drücken, um dieses Menü zu öffnen',
    pressGuideToExit: 'Guide-Taste jederzeit drücken, um das Spiel zu beenden',
    launching: '{{ title }} wird gestartet…',
    closing: '{{ title }} wird beendet…',
    unsavedWarning: 'Nicht gespeicherter Fortschritt geht verloren.',
    closeGameButton: 'Spiel beenden',
    fallbackTitle: 'Spiel',
    trailerTitle: '{{ title }}-Trailer',
    trailer: 'Trailer',
    developedBy: 'Entwickelt von {{ developer }}',
    developedByPublished:
      'Entwickelt von {{ developer }}, veröffentlicht von {{ publisher }}',
    playtimeMinutesShort: 'unter 1 Min. gespielt',
    playtimeMinutes: '{{ minutes }} Min. gespielt',
    playtimeHoursMinutes: '{{ hours }} Std. {{ minutes }} Min. gespielt',
  },
  loading: {
    title: 'SideQuest',
  },
  screenshot: {
    alt: 'Screenshot {{ n }}',
  },
  gamepad: {
    alt: 'Gamepad {{ n }}',
  },
  idle: {
    dismissAria: 'Diashow beenden',
    noGames: 'Keine Spiele konfiguriert',
    stillThere: 'Noch da?',
    autoClosingIn: 'Automatisches Schließen in {{ secs }}…',
    closeGame: 'Spiel beenden',
    returnToGame: 'Zurück zum Spiel',
  },
  countries,
} as const;

export default de;
