# The first-run tour in French (Français, vouvoiement), translated from en.ftl.
# A no-break space (U+00A0) goes before : ; ? ! » and after «, as French sets them.

# What the controls the tour points at are called on screen. The rest of the app is not
# translated yet, so these are the app's own labels in every language.
control-download-model = Download model
control-open = Open
control-use-for-chat = Use for new chats
control-set-as-default = Set as default
control-chat = New chats
control-settings-path = Settings › About › Help and legal
control-skill-summarize = Summarize
control-skill-write-email = Write email

step-get-model =
    .label = Obtenir un modèle
    .title = Télécharger un modèle pour cet ordinateur
    .text = Sélectionnez { control-download-model } sur le modèle recommandé. Il s'exécute sur cet appareil : rien de ce que vous saisissez ne le quitte. Le téléchargement contacte Hugging Face ; vos conversations n'y sont jamais envoyées. Ou ajoutez plutôt une clé de fournisseur.
    .waiting = En attente que vous sélectionniez { control-download-model }.
    .where = Afficher les modèles

step-choose-model =
    .label = Le choisir pour le chat
    .title = Le choisir pour le chat
    .text = Votre modèle est prêt. Almend n'en choisit jamais un à votre place : définissez-le donc par défaut pour { control-chat } afin qu'il réponde aux conversations.
    .waiting = En attente que vous le choisissiez.
    .where = Afficher les modèles

step-first-message =
    .label = Envoyer votre premier message
    .title = Envoyer votre premier message
    .text = Saisissez quelque chose, ou essayez « Crée une page web simple de liste de tâches où je peux ajouter des éléments et les cocher. » Appuyez sur Entrée pour envoyer. Le message part vers le modèle que vous avez choisi. Almend n'envoie jamais rien à votre place.
    .waiting = En attente que vous l'envoyiez.
    .where = Afficher la zone de message

step-open-artifact =
    .label = Ouvrir l'artefact
    .title = Ouvrir l'artefact
    .text = Cette carte est un artefact : quelque chose que vous conservez, comme une page, un schéma ou un document. Sélectionnez { control-open } pour le voir à côté de la conversation. Il s'exécute dans un cadre isolé, et chaque modification que vous demandez est une version à laquelle vous pouvez revenir.
    .waiting = En attente que vous l'ouvriez.
    .where = Afficher la conversation

step-projects =
    .label = Conversations et projets
    .title = Conversations et projets
    .text = Un projet regroupe des conversations liées, avec des instructions et des fichiers qui s'appliquent à toutes. Chaque conversation est enregistrée sur cet ordinateur.
    .where = Afficher les projets

step-tools =
    .label = Outils et autorisations
    .title = Outils et autorisations
    .text = Les outils permettent à un modèle de faire plus qu'écrire, par exemple lire un fichier. Almend demande avant qu'un outil n'agisse, et vous pouvez l'autoriser une fois ou le refuser. Ajoutez des serveurs d'outils ici.
    .where = Afficher les outils

step-approval =
    .label = Voir une autorisation
    .title = C'était une autorisation
    .text = Almend a demandé avant que l'outil n'agisse, et votre choix est consigné sur cette carte.
    .where = Afficher la conversation

step-memory =
    .label = Mémoire
    .title = Mémoire
    .text = Almend peut retenir ce qui compte pour vous, dans une courte liste que vous pouvez lire et modifier. Il n'enregistre jamais de données de santé, de questions d'argent, de numéros d'identité ni de mots de passe.
    .where = Afficher la mémoire

step-skills =
    .label = Compétences
    .title = Compétences
    .text = Une compétence change la façon dont Almend travaille dans une conversation, comme { control-skill-summarize } ou { control-skill-write-email }. Gérez-les ici, puis choisissez-en une dans la zone de message.
    .where = Afficher les compétences

step-dictate =
    .label = Dicter
    .title = Dicter avec votre voix
    .text = Sélectionnez le microphone, ou utilisez son raccourci, et parlez. Vos mots arrivent dans la zone de message et rien n'est envoyé : vous les relisez, les modifiez et appuyez sur Entrée. La parole est transcrite en texte sur cet ordinateur. La première fois, Almend vous demande de télécharger un modèle de reconnaissance vocale.
    .where = Afficher la zone de message

step-node =
    .label = Votre Node
    .title = Votre Node
    .text = Un Node est Almend qui s'exécute sur une machine qui vous appartient. Il synchronise vos conversations entre vos appareils et exécute des tâches pendant que l'application est fermée. Il fait partie d'{ $plan }, avec un essai de 14 jours. Almend fonctionne pleinement sans lui.
    .where = Afficher les réglages des appareils

choose-model-button = Votre modèle est prêt. Almend n'en choisit jamais un à votre place : sélectionnez donc <strong>{ control-use-for-chat }</strong> pour qu'il réponde aux conversations.
choose-model-menu = Votre modèle est prêt. Almend n'en choisit jamais un à votre place : ouvrez donc <strong>{ control-set-as-default }</strong> et choisissez <strong>{ control-chat }</strong> pour qu'il réponde aux conversations.

start-title = Bienvenue dans Almend
start-body = Almend est un espace de travail IA qui s'exécute sur votre ordinateur. Vos conversations, projets et fichiers restent ici : il n'y a ni compte Almend ni serveur Almend, et Almend ne collecte aucune donnée d'usage.
start-tour = Faites une courte visite de la vraie application. Je montre une commande, vous l'essayez, et la visite continue quand vous avez fini. Elle prend quelques minutes, un téléchargement peut se poursuivre en arrière-plan, et vous pouvez arrêter à tout moment.
start-help = Almend vous permet de discuter avec les modèles d'IA que vous choisissez : l'un qui s'exécute sur cet ordinateur, ou un fournisseur pour lequel vous ajoutez une clé. Leurs réponses peuvent être fausses ou inventées : vérifiez donc tout ce qui est important. Almend retient où vous en êtes de la visite, sur cet ordinateur uniquement.
start-take = Suivre la visite
start-not-now = Pas maintenant

card-heading = Pour commencer
card-show-checklist = Afficher la liste
card-collapse-checklist = Réduire la liste
card-hide = Masquer Pour commencer
card-progress = { $done } essentiels sur { $of } terminés
card-all-done = Les essentiels sont terminés.
card-essentials = Essentiels
card-explore = Explorer
card-start-tour = Démarrer la visite
card-done = Terminé
card-next = À suivre
card-later = Plus tard : { $reason }
card-downloading = Téléchargement
card-downloading-percent = Téléchargement · { $percent } %
card-reason-needs-model = nécessite un modèle
card-reason-needs-artifact = nécessite un artefact
card-reason-when-tool-asks = quand un outil demande

coach-step = Étape { $n } sur { $of }
coach-back = Retour
coach-next = Suivant
coach-skip-for-now = Passer pour l'instant
coach-skip-tour = Passer la visite

toast-cant-read = Impossible de lire où en est la visite.
toast-cant-save = Impossible d'enregistrer où en est la visite.
toast-stopped = Visite arrêtée. Revoyez-la dans { control-settings-path }. Votre liste est dans la barre latérale.
toast-hidden = Pour commencer est masqué. Vous le retrouverez dans { control-settings-path } si vous le voulez.
toast-undo = Annuler

settings-take = Suivre la visite
settings-replay = Revoir la visite
settings-about = Un court parcours dans la vraie application : obtenir un modèle, envoyer un message, ouvrir un artefact. Rien ne change pour vous. Almend retient où vous en êtes, sur cet ordinateur uniquement.
