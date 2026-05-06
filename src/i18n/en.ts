// SPDX-License-Identifier: GPL-3.0-or-later
import countries from './countries-en';

const en = {
  menu: {
    title: 'Menu',
    help: 'Help',
    about: 'About',
    settings: 'Settings',
    restart: 'Restart',
    restartLauncher: 'Restart launcher',
    shutdown: 'Shutdown',
  },
  playing: {
    playingTitle: 'Playing {{ title }}',
    resumeGame: 'Resume game',
    returnToMenu: 'Return to menu',
    aboutGame: 'About game',
    exitTitle: 'Exit game?',
    releasedIn: 'Released in {{ year }}',
    players: 'Players: {{ players }}',
    sessionPlaytime: 'Played: {{ duration }}',
    /** Lifetime total — persistent across launcher sessions. */
    totalPlaytime: 'Total: {{ duration }}',
    /** This session — resets when the game process exits. */
    thisSessionPlaytime: 'This session: {{ duration }}',
  },
  about: {
    title: 'About',
    heading: 'SideLauncher',
    version: 'Version {{ version }}',
    description:
      'A customisable, controller-friendly game launcher for arcade cabinets, kiosk environments, and living room setups.',
    credit: 'Made by Rafael Keramidas for SideQuest Bar, Budapest.',
    licenseText: 'Distributed under the GNU General Public License v3.0 (GPL-3.0) on GitHub:',
    licenses: 'Licenses',
  },
  help: {
    title: 'Help',
  },
  settings: {
    title: 'Settings',
    language: 'Language',
    volume: 'Volume',
    volumeValue: '{{ value }}%',
    vibration: 'Vibration',
    on: 'On',
    off: 'Off',
  },
  confirm: {
    shutdownTitle: 'Confirm Shutdown',
    restartTitle: 'Confirm Restart',
    restartLauncherTitle: 'Confirm Launcher Restart',
    shutdownQuestion: 'Are you sure you want to shut down the machine?',
    restartQuestion: 'Are you sure you want to restart the machine?',
    restartLauncherQuestion: 'Are you sure you want to restart the launcher?',
    yes: 'Yes',
    no: 'No',
  },
  hints: {
    navigate: 'Navigate',
    select: 'Select',
    close: 'Close',
    back: 'Back',
    scroll: 'Scroll',
    adjust: 'Adjust',
    confirm: 'Confirm',
    cancel: 'Cancel',
    licenses: 'Licenses',
    launch: 'Launch',
    videoScreenshots: 'Video / Screenshots',
    category: 'Category',
    help: 'Help',
    returnToGame: 'Return to game',
    closeGame: 'Close game',
  },
  game: {
    currentlyPlaying: 'Currently playing',
    pressGuideToOpenMenu: 'Press the Guide button to open this menu',
    pressGuideToExit: 'Press the Guide button at any time to exit the game',
    launching: 'Launching {{ title }}…',
    closing: 'Closing {{ title }}…',
    unsavedWarning: 'Any unsaved progress will be lost.',
    closeGameButton: 'Close Game',
    fallbackTitle: 'Game',
    trailerTitle: '{{ title }} trailer',
    trailer: 'Trailer',
    developedBy: 'Developed by {{ developer }}',
    developedByPublished: 'Developed by {{ developer }}, published by {{ publisher }}',
    playtimeMinutesShort: '<1m played',
    playtimeMinutes: '{{ minutes }}m played',
    playtimeHoursMinutes: '{{ hours }}h {{ minutes }}m played',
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
    dismissAria: 'Dismiss idle slideshow',
    noGames: 'No games configured',
    stillThere: 'Still there?',
    autoClosingIn: 'Auto closing in {{ secs }}…',
    closeGame: 'Close Game',
    returnToGame: 'Return to Game',
  },
  countries,
} as const;

export default en;
