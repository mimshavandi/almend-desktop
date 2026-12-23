import { en } from "./en";
import type { TourText } from "./types";

// Français, vouvoiement. Translated from the approved English in `en.ts`; for the native-speaker
// review. French spacing (a no-break space before « : ; ? ! » and inside « ») is added when the
// catalogue is built (see `index.ts`), so the text here is written with plain spaces.
export const fr: TourText = {
  // The app's own labels: nothing outside the tour is translated yet.
  controls: en.controls,
  steps: {
    "get-model": {
      label: "Obtenir un modèle",
      title: "Télécharger un modèle pour cet ordinateur",
      text: "Sélectionnez {downloadModel} sur le modèle recommandé. Il s'exécute sur cet appareil : rien de ce que vous saisissez ne le quitte. Le téléchargement contacte Hugging Face ; vos conversations n'y sont jamais envoyées. Ou ajoutez plutôt une clé de fournisseur.",
      waiting: "En attente que vous sélectionniez {downloadModel}.",
      where: "Afficher les modèles",
    },
    "choose-model": {
      label: "Le choisir pour le chat",
      title: "Le choisir pour le chat",
      text: "Votre modèle est prêt. Almend n'en choisit jamais un à votre place : définissez-le donc par défaut pour {chat} afin qu'il réponde aux conversations.",
      waiting: "En attente que vous le choisissiez.",
      where: "Afficher les modèles",
    },
    "first-message": {
      label: "Envoyer votre premier message",
      title: "Envoyer votre premier message",
      text: "Saisissez quelque chose, ou essayez « Crée une page web simple de liste de tâches où je peux ajouter des éléments et les cocher. » Appuyez sur Entrée pour envoyer. Le message part vers le modèle que vous avez choisi. Almend n'envoie jamais rien à votre place.",
      waiting: "En attente que vous l'envoyiez.",
      where: "Afficher la zone de message",
    },
    "open-artifact": {
      label: "Ouvrir l'artefact",
      title: "Ouvrir l'artefact",
      text: "Cette carte est un artefact : quelque chose que vous conservez, comme une page, un schéma ou un document. Sélectionnez {open} pour le voir à côté de la conversation. Il s'exécute dans un cadre isolé, et chaque modification que vous demandez est une version à laquelle vous pouvez revenir.",
      waiting: "En attente que vous l'ouvriez.",
      where: "Afficher la conversation",
    },
    projects: {
      label: "Conversations et projets",
      title: "Conversations et projets",
      text: "Un projet regroupe des conversations liées, avec des instructions et des fichiers qui s'appliquent à toutes. Chaque conversation est enregistrée sur cet ordinateur.",
      where: "Afficher les projets",
    },
    tools: {
      label: "Outils et autorisations",
      title: "Outils et autorisations",
      text: "Les outils permettent à un modèle de faire plus qu'écrire, par exemple lire un fichier. Almend demande avant qu'un outil n'agisse, et vous pouvez l'autoriser une fois ou le refuser. Ajoutez des serveurs d'outils ici.",
      where: "Afficher les outils",
    },
    approval: {
      label: "Voir une autorisation",
      title: "C'était une autorisation",
      text: "Almend a demandé avant que l'outil n'agisse, et votre choix est consigné sur cette carte.",
      where: "Afficher la conversation",
    },
    memory: {
      label: "Mémoire",
      title: "Mémoire",
      text: "Almend peut retenir ce qui compte pour vous, dans une courte liste que vous pouvez lire et modifier. Il n'enregistre jamais de données de santé, de questions d'argent, de numéros d'identité ni de mots de passe.",
      where: "Afficher la mémoire",
    },
    skills: {
      label: "Compétences",
      title: "Compétences",
      text: "Une compétence change la façon dont Almend travaille dans une conversation, comme {skillSummarize} ou {skillWriteEmail}. Gérez-les ici, puis choisissez-en une dans la zone de message.",
      where: "Afficher les compétences",
    },
    dictate: {
      label: "Dicter",
      title: "Dicter avec votre voix",
      text: "Sélectionnez le microphone, ou utilisez son raccourci, et parlez. Vos mots arrivent dans la zone de message et rien n'est envoyé : vous les relisez, les modifiez et appuyez sur Entrée. La parole est transcrite en texte sur cet ordinateur. La première fois, Almend vous demande de télécharger un modèle de reconnaissance vocale.",
      where: "Afficher la zone de message",
    },
    node: {
      label: "Votre Node",
      title: "Votre Node",
      text: "Un Node est Almend qui s'exécute sur une machine qui vous appartient. Il synchronise vos conversations entre vos appareils et exécute des tâches pendant que l'application est fermée. Il fait partie de « Pour les équipes », avec un essai de 14 jours. Almend fonctionne pleinement sans lui.",
      where: "Afficher les réglages des appareils",
    },
  },
  chooseModel: {
    button: "Votre modèle est prêt. Almend n'en choisit jamais un à votre place : sélectionnez donc <strong>{useForChat}</strong> pour qu'il réponde aux conversations.",
    menu: "Votre modèle est prêt. Almend n'en choisit jamais un à votre place : ouvrez donc <strong>{setAsDefault}</strong> et choisissez <strong>{chat}</strong> pour qu'il réponde aux conversations.",
  },
  start: {
    title: "Bienvenue dans Almend",
    body: "Almend est un espace de travail IA qui s'exécute sur votre ordinateur. Vos conversations, projets et fichiers restent ici : il n'y a ni compte Almend ni serveur Almend, et Almend ne collecte aucune donnée d'usage.",
    tour: "Faites une courte visite de la vraie application. Je montre une commande, vous l'essayez, et la visite continue quand vous avez fini. Elle prend quelques minutes, un téléchargement peut se poursuivre en arrière-plan, et vous pouvez arrêter à tout moment.",
    help: "Almend vous permet de discuter avec les modèles d'IA que vous choisissez : l'un qui s'exécute sur cet ordinateur, ou un fournisseur pour lequel vous ajoutez une clé. Leurs réponses peuvent être fausses ou inventées : vérifiez donc tout ce qui est important. Almend retient où vous en êtes de la visite, sur cet ordinateur uniquement.",
    take: "Suivre la visite",
    notNow: "Pas maintenant",
  },
  card: {
    heading: "Pour commencer",
    showChecklist: "Afficher la liste",
    collapseChecklist: "Réduire la liste",
    hide: "Masquer Pour commencer",
    progress: (done, of) => `${done} essentiels sur ${of} terminés`,
    allDone: "Les essentiels sont terminés.",
    essentials: "Essentiels",
    explore: "Explorer",
    startTour: "Démarrer la visite",
    done: "Terminé",
    next: "À suivre",
    later: (reason) => `Plus tard : ${reason}`,
    downloading: "Téléchargement",
    downloadingPercent: (percent) => `Téléchargement · ${percent} %`,
    forTeams: "Pour les équipes",
    reasons: { needsModel: "nécessite un modèle", needsArtifact: "nécessite un artefact", whenToolAsks: "quand un outil demande" },
  },
  coach: {
    step: (n, of) => `Étape ${n} sur ${of}`,
    back: "Retour",
    next: "Suivant",
    skipForNow: "Passer pour l'instant",
    skipTour: "Passer la visite",
  },
  toasts: {
    cantRead: "Impossible de lire où en est la visite.",
    cantSave: "Impossible d'enregistrer où en est la visite.",
    stopped: "Visite arrêtée. Revoyez-la dans {settingsPath}. Votre liste est dans la barre latérale.",
    hidden: "Pour commencer est masqué. Vous le retrouverez dans {settingsPath} si vous le voulez.",
    undo: "Annuler",
  },
  settings: {
    take: "Suivre la visite",
    replay: "Revoir la visite",
    about:
      "Un court parcours dans la vraie application : obtenir un modèle, envoyer un message, ouvrir un artefact. Rien ne change pour vous. Almend retient où vous en êtes, sur cet ordinateur uniquement.",
  },
};
