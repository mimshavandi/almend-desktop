# The first-run tour in Italian (Italiano, "tu"), translated from en.ftl.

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
    .label = Ottieni un modello
    .title = Scarica un modello per questo computer
    .text = Seleziona { control-download-model } sul modello consigliato. Funziona su questo dispositivo: nulla di ciò che scrivi lo lascia. Il download contatta Hugging Face; le tue chat non vengono mai inviate lì. Oppure aggiungi invece la chiave di un provider.
    .waiting = In attesa che tu selezioni { control-download-model }.
    .where = Mostra i modelli

step-choose-model =
    .label = Sceglilo per la chat
    .title = Sceglilo per la chat
    .text = Il tuo modello è pronto. Almend non ne sceglie mai uno al posto tuo, quindi impostalo come predefinito per { control-chat } perché risponda alle chat.
    .waiting = In attesa che tu lo scelga.
    .where = Mostra i modelli

step-first-message =
    .label = Invia il tuo primo messaggio
    .title = Invia il tuo primo messaggio
    .text = Scrivi qualcosa, oppure prova “Crea una semplice pagina web con una lista di cose da fare, dove posso aggiungere voci e spuntarle.” Premi Invio per inviare. Il messaggio va al modello che hai scelto. Almend non invia mai nulla al posto tuo.
    .waiting = In attesa che tu lo invii.
    .where = Mostra la casella del messaggio

step-open-artifact =
    .label = Apri l'artefatto
    .title = Apri l'artefatto
    .text = Quella scheda è un artefatto: qualcosa che conservi, come una pagina, un diagramma o un documento. Seleziona { control-open } per vederlo accanto alla chat. Gira in un riquadro isolato, e ogni modifica che chiedi è una versione a cui puoi tornare.
    .waiting = In attesa che tu lo apra.
    .where = Mostra la chat

step-projects =
    .label = Chat e progetti
    .title = Chat e progetti
    .text = Un progetto tiene insieme chat collegate, con istruzioni e file che valgono per tutte. Ogni chat viene salvata su questo computer.
    .where = Mostra i progetti

step-tools =
    .label = Strumenti e approvazioni
    .title = Strumenti e approvazioni
    .text = Gli strumenti permettono a un modello di fare più che scrivere, come leggere un file. Almend chiede prima che uno strumento agisca, e puoi consentirlo una volta o negarlo. Aggiungi qui i server di strumenti.
    .where = Mostra gli strumenti

step-approval =
    .label = Vedi un'approvazione
    .title = Quella era un'approvazione
    .text = Almend ha chiesto prima che lo strumento agisse, e la tua scelta è registrata su questa scheda.
    .where = Mostra la chat

step-memory =
    .label = Memoria
    .title = Memoria
    .text = Almend può ricordare ciò che conta per te, in un breve elenco che puoi leggere e modificare. Non salva mai dati sulla salute, questioni di denaro, numeri di documenti d'identità o password.
    .where = Mostra la memoria

step-skills =
    .label = Competenze
    .title = Competenze
    .text = Una competenza cambia il modo in cui Almend lavora in una chat, come { control-skill-summarize } o { control-skill-write-email }. Gestiscile qui, poi scegline una nella casella del messaggio.
    .where = Mostra le competenze

step-dictate =
    .label = Detta
    .title = Detta con la voce
    .text = Seleziona il microfono, o usa la sua scorciatoia, e parla. Le tue parole vanno nella casella del messaggio e non viene inviato nulla: le leggi, le modifichi e premi Invio. Il parlato viene trasformato in testo su questo computer. La prima volta, Almend ti chiede di scaricare un modello vocale.
    .where = Mostra la casella del messaggio

step-node =
    .label = Il tuo Node
    .title = Il tuo Node
    .text = Un Node è Almend in esecuzione su una macchina che possiedi. Mantiene le tue chat sincronizzate tra i tuoi dispositivi ed esegue attività mentre l'app è chiusa. Fa parte di { $plan }, con una prova di 14 giorni. Almend funziona del tutto anche senza.
    .where = Mostra le impostazioni dei dispositivi

choose-model-button = Il tuo modello è pronto. Almend non ne sceglie mai uno al posto tuo, quindi seleziona <strong>{ control-use-for-chat }</strong> perché risponda alle chat.
choose-model-menu = Il tuo modello è pronto. Almend non ne sceglie mai uno al posto tuo, quindi apri <strong>{ control-set-as-default }</strong> e scegli <strong>{ control-chat }</strong> perché risponda alle chat.

start-title = Ti diamo il benvenuto in Almend
start-body = Almend è uno spazio di lavoro IA che gira sul tuo computer. Le tue chat, i progetti e i file restano qui: non c'è un account Almend né un server Almend, e Almend non raccoglie dati di utilizzo.
start-tour = Fai un breve tour dell'app vera. Io indico un controllo, tu lo provi, e il tour prosegue quando lo fai. Richiede pochi minuti, un download può andare avanti in background e puoi fermarti quando vuoi.
start-help = Almend ti permette di chattare con i modelli di IA che scegli: uno che gira su questo computer, oppure un provider per cui aggiungi una chiave. Le loro risposte possono essere sbagliate o inventate, quindi controlla tutto ciò che è importante. Almend ricorda a che punto sei del tour, solo su questo computer.
start-take = Fai il tour
start-not-now = Non ora

card-heading = Per iniziare
card-show-checklist = Mostra l'elenco
card-collapse-checklist = Comprimi l'elenco
card-hide = Nascondi Per iniziare
card-progress = { $done } di { $of } essenziali completati
card-all-done = Gli essenziali sono completati.
card-essentials = Essenziali
card-explore = Esplora
card-start-tour = Inizia il tour
card-done = Fatto
card-next = Prossimo
card-later = Più tardi: { $reason }
card-downloading = Download in corso
card-downloading-percent = Download in corso · { $percent }%
card-reason-needs-model = serve un modello
card-reason-needs-artifact = serve un artefatto
card-reason-when-tool-asks = quando uno strumento lo chiede

coach-step = Passaggio { $n } di { $of }
coach-back = Indietro
coach-next = Avanti
coach-skip-for-now = Salta per ora
coach-skip-tour = Salta il tour

toast-cant-read = Non è stato possibile leggere a che punto è il tour.
toast-cant-save = Non è stato possibile salvare a che punto è il tour.
toast-stopped = Tour interrotto. Ripetilo in { control-settings-path }. Il tuo elenco è nella barra laterale.
toast-hidden = Per iniziare è nascosto. Lo trovi in { control-settings-path } se lo rivuoi.
toast-undo = Annulla

settings-take = Fai il tour
settings-replay = Ripeti il tour
settings-about = Una breve passeggiata nell'app vera: ottenere un modello, inviare un messaggio, aprire un artefatto. Non cambia nulla per te. Almend ricorda a che punto sei, solo su questo computer.
