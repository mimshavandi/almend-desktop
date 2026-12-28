import { PLAN_NAME } from "../../plan";
import { en } from "./en";
import type { TourText } from "./types";

// Italiano, "tu". Translated from the approved English in `en.ts`; for the native-speaker review.
export const it: TourText = {
  // The app's own labels: nothing outside the tour is translated yet.
  controls: en.controls,
  steps: {
    "get-model": {
      label: "Ottieni un modello",
      title: "Scarica un modello per questo computer",
      text: "Seleziona {downloadModel} sul modello consigliato. Funziona su questo dispositivo: nulla di ciò che scrivi lo lascia. Il download contatta Hugging Face; le tue chat non vengono mai inviate lì. Oppure aggiungi invece la chiave di un provider.",
      waiting: "In attesa che tu selezioni {downloadModel}.",
      where: "Mostra i modelli",
    },
    "choose-model": {
      label: "Sceglilo per la chat",
      title: "Sceglilo per la chat",
      text: "Il tuo modello è pronto. Almend non ne sceglie mai uno al posto tuo, quindi impostalo come predefinito per {chat} perché risponda alle chat.",
      waiting: "In attesa che tu lo scelga.",
      where: "Mostra i modelli",
    },
    "first-message": {
      label: "Invia il tuo primo messaggio",
      title: "Invia il tuo primo messaggio",
      text: "Scrivi qualcosa, oppure prova “Crea una semplice pagina web con una lista di cose da fare, dove posso aggiungere voci e spuntarle.” Premi Invio per inviare. Il messaggio va al modello che hai scelto. Almend non invia mai nulla al posto tuo.",
      waiting: "In attesa che tu lo invii.",
      where: "Mostra la casella del messaggio",
    },
    "open-artifact": {
      label: "Apri l'artefatto",
      title: "Apri l'artefatto",
      text: "Quella scheda è un artefatto: qualcosa che conservi, come una pagina, un diagramma o un documento. Seleziona {open} per vederlo accanto alla chat. Gira in un riquadro isolato, e ogni modifica che chiedi è una versione a cui puoi tornare.",
      waiting: "In attesa che tu lo apra.",
      where: "Mostra la chat",
    },
    projects: {
      label: "Chat e progetti",
      title: "Chat e progetti",
      text: "Un progetto tiene insieme chat collegate, con istruzioni e file che valgono per tutte. Ogni chat viene salvata su questo computer.",
      where: "Mostra i progetti",
    },
    tools: {
      label: "Strumenti e approvazioni",
      title: "Strumenti e approvazioni",
      text: "Gli strumenti permettono a un modello di fare più che scrivere, come leggere un file. Almend chiede prima che uno strumento agisca, e puoi consentirlo una volta o negarlo. Aggiungi qui i server di strumenti.",
      where: "Mostra gli strumenti",
    },
    approval: {
      label: "Vedi un'approvazione",
      title: "Quella era un'approvazione",
      text: "Almend ha chiesto prima che lo strumento agisse, e la tua scelta è registrata su questa scheda.",
      where: "Mostra la chat",
    },
    memory: {
      label: "Memoria",
      title: "Memoria",
      text: "Almend può ricordare ciò che conta per te, in un breve elenco che puoi leggere e modificare. Non salva mai dati sulla salute, questioni di denaro, numeri di documenti d'identità o password.",
      where: "Mostra la memoria",
    },
    skills: {
      label: "Competenze",
      title: "Competenze",
      text: "Una competenza cambia il modo in cui Almend lavora in una chat, come {skillSummarize} o {skillWriteEmail}. Gestiscile qui, poi scegline una nella casella del messaggio.",
      where: "Mostra le competenze",
    },
    dictate: {
      label: "Detta",
      title: "Detta con la voce",
      text: "Seleziona il microfono, o usa la sua scorciatoia, e parla. Le tue parole vanno nella casella del messaggio e non viene inviato nulla: le leggi, le modifichi e premi Invio. Il parlato viene trasformato in testo su questo computer. La prima volta, Almend ti chiede di scaricare un modello vocale.",
      where: "Mostra la casella del messaggio",
    },
    node: {
      label: "Il tuo Node",
      title: "Il tuo Node",
      text: `Un Node è Almend in esecuzione su una macchina che possiedi. Mantiene le tue chat sincronizzate tra i tuoi dispositivi ed esegue attività mentre l'app è chiusa. Fa parte di ${PLAN_NAME}, con una prova di 14 giorni. Almend funziona del tutto anche senza.`,
      where: "Mostra le impostazioni dei dispositivi",
    },
  },
  chooseModel: {
    button: "Il tuo modello è pronto. Almend non ne sceglie mai uno al posto tuo, quindi seleziona <strong>{useForChat}</strong> perché risponda alle chat.",
    menu: "Il tuo modello è pronto. Almend non ne sceglie mai uno al posto tuo, quindi apri <strong>{setAsDefault}</strong> e scegli <strong>{chat}</strong> perché risponda alle chat.",
  },
  start: {
    title: "Ti diamo il benvenuto in Almend",
    body: "Almend è uno spazio di lavoro IA che gira sul tuo computer. Le tue chat, i progetti e i file restano qui: non c'è un account Almend né un server Almend, e Almend non raccoglie dati di utilizzo.",
    tour: "Fai un breve tour dell'app vera. Io indico un controllo, tu lo provi, e il tour prosegue quando lo fai. Richiede pochi minuti, un download può andare avanti in background e puoi fermarti quando vuoi.",
    help: "Almend ti permette di chattare con i modelli di IA che scegli: uno che gira su questo computer, oppure un provider per cui aggiungi una chiave. Le loro risposte possono essere sbagliate o inventate, quindi controlla tutto ciò che è importante. Almend ricorda a che punto sei del tour, solo su questo computer.",
    take: "Fai il tour",
    notNow: "Non ora",
  },
  card: {
    heading: "Per iniziare",
    showChecklist: "Mostra l'elenco",
    collapseChecklist: "Comprimi l'elenco",
    hide: "Nascondi Per iniziare",
    progress: (done, of) => `${done} di ${of} essenziali completati`,
    allDone: "Gli essenziali sono completati.",
    essentials: "Essenziali",
    explore: "Esplora",
    startTour: "Inizia il tour",
    done: "Fatto",
    next: "Prossimo",
    later: (reason) => `Più tardi: ${reason}`,
    downloading: "Download in corso",
    downloadingPercent: (percent) => `Download in corso · ${percent}%`,
    reasons: { needsModel: "serve un modello", needsArtifact: "serve un artefatto", whenToolAsks: "quando uno strumento lo chiede" },
  },
  coach: {
    step: (n, of) => `Passaggio ${n} di ${of}`,
    back: "Indietro",
    next: "Avanti",
    skipForNow: "Salta per ora",
    skipTour: "Salta il tour",
  },
  toasts: {
    cantRead: "Non è stato possibile leggere a che punto è il tour.",
    cantSave: "Non è stato possibile salvare a che punto è il tour.",
    stopped: "Tour interrotto. Ripetilo in {settingsPath}. Il tuo elenco è nella barra laterale.",
    hidden: "Per iniziare è nascosto. Lo trovi in {settingsPath} se lo rivuoi.",
    undo: "Annulla",
  },
  settings: {
    take: "Fai il tour",
    replay: "Ripeti il tour",
    about:
      "Una breve passeggiata nell'app vera: ottenere un modello, inviare un messaggio, aprire un artefatto. Non cambia nulla per te. Almend ricorda a che punto sei, solo su questo computer.",
  },
};
