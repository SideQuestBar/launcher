import countries from './countries-en';

const en = {
  menu: {
    title: 'Menu',
    help: 'Help',
    about: 'About',
    settings: 'Settings',
    restart: 'Restart',
    shutdown: 'Shutdown',
  },
  about: {
    title: 'About',
    heading: 'SideLauncher',
    version: 'Version {{ version }}',
    description:
      'A customisable, controller-friendly game launcher for arcade cabinets, kiosk environments, and living room setups.',
    credit: 'Made by {{ author }} for {{ venue }}, {{ city }}.',
    licenseText:
      'Distributed under the GNU General Public License v3.0 (GPL-3.0) on GitHub:',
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
  },
  confirm: {
    shutdownTitle: 'Confirm Shutdown',
    restartTitle: 'Confirm Restart',
    shutdownQuestion: 'Are you sure you want to shut down the machine?',
    restartQuestion: 'Are you sure you want to restart the machine?',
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
    developedByPublished:
      'Developed by {{ developer }}, published by {{ publisher }}',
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
  countries,
} as const;

export default en;
