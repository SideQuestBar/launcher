import countries from './countries-fr';

const fr = {
  menu: {
    title: 'Menu',
    help: 'Aide',
    about: 'À propos',
    settings: 'Paramètres',
    restart: 'Redémarrer',
    shutdown: 'Éteindre',
  },
  about: {
    title: 'À propos',
    heading: 'SideLauncher',
    version: 'Version {{ version }}',
    description: `Un lanceur de jeux personnalisable et compatible manette pour bornes d'arcade, environnements kiosque et salons.`,
    credit: 'Créé par {{ author }} pour {{ venue }}, {{ city }}.',
    licenseText:
      'Distribué sous la GNU General Public License v3.0 (GPL-3.0) sur GitHub :',
    licenses: 'Licences',
  },
  help: {
    title: 'Aide',
  },
  settings: {
    title: 'Paramètres',
    language: 'Langue',
    volume: 'Volume',
    volumeValue: '{{ value }}%',
  },
  confirm: {
    shutdownTitle: "Confirmer l'extinction",
    restartTitle: 'Confirmer le redémarrage',
    shutdownQuestion: 'Voulez-vous vraiment éteindre la machine ?',
    restartQuestion: 'Voulez-vous vraiment redémarrer la machine ?',
    yes: 'Oui',
    no: 'Non',
  },
  hints: {
    navigate: 'Naviguer',
    select: 'Sélectionner',
    close: 'Fermer',
    back: 'Retour',
    scroll: 'Défiler',
    adjust: 'Ajuster',
    confirm: 'Confirmer',
    cancel: 'Annuler',
    licenses: 'Licences',
    launch: 'Lancer',
    videoScreenshots: 'Vidéo / Captures',
    category: 'Catégorie',
    returnToGame: 'Retour au jeu',
    closeGame: 'Fermer le jeu',
  },
  game: {
    currentlyPlaying: 'En train de jouer',
    pressGuideToOpenMenu: 'Appuyez sur le bouton Guide pour ouvrir ce menu',
    pressGuideToExit:
      'Appuyez sur le bouton Guide à tout moment pour quitter le jeu',
    launching: 'Lancement de {{ title }}…',
    closing: 'Fermeture de {{ title }}…',
    unsavedWarning: 'La progression non sauvegardée sera perdue.',
    closeGameButton: 'Fermer le jeu',
    fallbackTitle: 'Jeu',
    trailerTitle: 'Bande-annonce de {{ title }}',
    trailer: 'Bande-annonce',
    developedBy: 'Développé par {{ developer }}',
    developedByPublished:
      'Développé par {{ developer }}, publié par {{ publisher }}',
    playtimeMinutesShort: 'Moins d’1 min jouée',
    playtimeMinutes: '{{ minutes }} min jouées',
    playtimeHoursMinutes: '{{ hours }} h {{ minutes }} min jouées',
  },
  loading: {
    title: 'SideQuest',
  },
  screenshot: {
    alt: 'Capture {{ n }}',
  },
  gamepad: {
    alt: 'Manette {{ n }}',
  },
  countries,
} as const;

export default fr;
