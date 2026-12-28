import { PLAN_NAME } from "../../plan";
import { en } from "./en";
import type { TourText } from "./types";

// Deutsch, Sie-Form. Translated from the approved English in `en.ts`; for the native-speaker review.
export const de: TourText = {
  // The app's own labels: nothing outside the tour is translated yet.
  controls: en.controls,
  steps: {
    "get-model": {
      label: "Modell holen",
      title: "Ein Modell für diesen Computer herunterladen",
      text: "Wählen Sie beim empfohlenen Modell {downloadModel}. Es läuft auf diesem Gerät: Nichts, was Sie eingeben, verlässt es. Beim Herunterladen wird Hugging Face kontaktiert; Ihre Chats werden dorthin nie gesendet. Oder fügen Sie stattdessen einen Anbieterschlüssel hinzu.",
      waiting: "Wartet darauf, dass Sie {downloadModel} wählen.",
      where: "Modelle anzeigen",
    },
    "choose-model": {
      label: "Für den Chat wählen",
      title: "Für den Chat wählen",
      text: "Ihr Modell ist bereit. Almend wählt nie selbst eines für Sie aus. Legen Sie es daher als Standard für {chat} fest, damit es Chats beantwortet.",
      waiting: "Wartet darauf, dass Sie es wählen.",
      where: "Modelle anzeigen",
    },
    "first-message": {
      label: "Erste Nachricht senden",
      title: "Erste Nachricht senden",
      text: "Tippen Sie etwas oder probieren Sie „Erstelle eine einfache Webseite mit einer To-do-Liste, in der ich Einträge hinzufügen und abhaken kann.“ Drücken Sie zum Senden die Eingabetaste. Die Nachricht geht an das Modell, das Sie gewählt haben. Almend sendet nie etwas für Sie.",
      waiting: "Wartet darauf, dass Sie sie senden.",
      where: "Nachrichtenfeld anzeigen",
    },
    "open-artifact": {
      label: "Das Artefakt öffnen",
      title: "Das Artefakt öffnen",
      text: "Diese Karte ist ein Artefakt: etwas, das Sie behalten, etwa eine Seite, ein Diagramm oder ein Dokument. Wählen Sie {open}, um es neben dem Chat zu sehen. Es läuft in einem abgeschotteten Rahmen, und jede Änderung, um die Sie bitten, ist eine Version, zu der Sie zurückkehren können.",
      waiting: "Wartet darauf, dass Sie es öffnen.",
      where: "Chat anzeigen",
    },
    projects: {
      label: "Chats und Projekte",
      title: "Chats und Projekte",
      text: "Ein Projekt hält zusammengehörige Chats beisammen, mit Anweisungen und Dateien, die für alle gelten. Jeder Chat wird auf diesem Computer gespeichert.",
      where: "Projekte anzeigen",
    },
    tools: {
      label: "Tools und Freigaben",
      title: "Tools und Freigaben",
      text: "Mit Tools kann ein Modell mehr als schreiben, zum Beispiel eine Datei lesen. Almend fragt nach, bevor ein Tool etwas tut, und Sie können es einmal erlauben oder ablehnen. Tool-Server fügen Sie hier hinzu.",
      where: "Tools anzeigen",
    },
    approval: {
      label: "Eine Freigabe sehen",
      title: "Das war eine Freigabe",
      text: "Almend hat nachgefragt, bevor das Tool etwas getan hat, und Ihre Entscheidung ist auf dieser Karte protokolliert.",
      where: "Chat anzeigen",
    },
    memory: {
      label: "Gedächtnis",
      title: "Gedächtnis",
      text: "Almend kann sich merken, was Ihnen wichtig ist, in einer kurzen Liste, die Sie lesen und ändern können. Es speichert nie Gesundheitsdaten, Geldangelegenheiten, Ausweisnummern oder Passwörter.",
      where: "Gedächtnis anzeigen",
    },
    skills: {
      label: "Fähigkeiten",
      title: "Fähigkeiten",
      text: "Eine Fähigkeit ändert, wie Almend in einem Chat arbeitet, etwa {skillSummarize} oder {skillWriteEmail}. Verwalten Sie sie hier und wählen Sie dann eine im Nachrichtenfeld.",
      where: "Fähigkeiten anzeigen",
    },
    dictate: {
      label: "Diktieren",
      title: "Mit der Stimme diktieren",
      text: "Wählen Sie das Mikrofon oder nutzen Sie sein Tastenkürzel und sprechen Sie. Ihre Worte landen im Nachrichtenfeld und es wird nichts gesendet: Sie lesen sie, ändern sie und drücken die Eingabetaste. Sprache wird auf diesem Computer in Text umgewandelt. Beim ersten Mal bittet Almend Sie, ein Sprachmodell herunterzuladen.",
      where: "Nachrichtenfeld anzeigen",
    },
    node: {
      label: "Ihr Node",
      title: "Ihr Node",
      text: `Ein Node ist Almend, das auf einem Rechner läuft, der Ihnen gehört. Er hält Ihre Chats auf Ihren Geräten synchron und führt Aufgaben aus, während die App geschlossen ist. Er ist Teil von ${PLAN_NAME}, mit 14 Tagen Testzeit. Almend funktioniert auch ohne ihn vollständig.`,
      where: "Geräte-Einstellungen anzeigen",
    },
  },
  chooseModel: {
    button: "Ihr Modell ist bereit. Almend wählt nie selbst eines für Sie aus. Wählen Sie daher <strong>{useForChat}</strong>, damit es Chats beantwortet.",
    menu: "Ihr Modell ist bereit. Almend wählt nie selbst eines für Sie aus. Öffnen Sie daher <strong>{setAsDefault}</strong> und wählen Sie <strong>{chat}</strong>, damit es Chats beantwortet.",
  },
  start: {
    title: "Willkommen bei Almend",
    body: "Almend ist ein KI-Arbeitsbereich, der auf Ihrem Computer läuft. Ihre Chats, Projekte und Dateien bleiben hier: Es gibt kein Almend-Konto und keinen Almend-Server, und Almend erhebt keine Nutzungsdaten.",
    tour: "Machen Sie eine kurze Tour durch die echte App. Ich zeige auf ein Bedienelement, Sie probieren es aus, und die Tour geht weiter, sobald Sie fertig sind. Sie dauert ein paar Minuten, ein Download kann im Hintergrund laufen, und Sie können jederzeit aufhören.",
    help: "Almend lässt Sie mit KI-Modellen chatten, die Sie auswählen: einem, das auf diesem Computer läuft, oder einem Anbieter, für den Sie einen Schlüssel hinzufügen. Die Antworten der Modelle können falsch oder erfunden sein, prüfen Sie daher alles Wichtige. Almend merkt sich, wie weit Sie in der Tour gekommen sind, nur auf diesem Computer.",
    take: "Die Tour machen",
    notNow: "Jetzt nicht",
  },
  card: {
    heading: "Erste Schritte",
    showChecklist: "Checkliste anzeigen",
    collapseChecklist: "Checkliste einklappen",
    hide: "Erste Schritte ausblenden",
    progress: (done, of) => `${done} von ${of} Grundlagen erledigt`,
    allDone: "Die Grundlagen sind erledigt.",
    essentials: "Grundlagen",
    explore: "Entdecken",
    startTour: "Tour starten",
    done: "Erledigt",
    next: "Als Nächstes",
    later: (reason) => `Später: ${reason}`,
    downloading: "Wird heruntergeladen",
    downloadingPercent: (percent) => `Wird heruntergeladen · ${percent} %`,
    reasons: { needsModel: "braucht ein Modell", needsArtifact: "braucht ein Artefakt", whenToolAsks: "wenn ein Tool nachfragt" },
  },
  coach: {
    step: (n, of) => `Schritt ${n} von ${of}`,
    back: "Zurück",
    next: "Weiter",
    skipForNow: "Vorerst überspringen",
    skipTour: "Tour überspringen",
  },
  toasts: {
    cantRead: "Der Stand der Tour konnte nicht gelesen werden.",
    cantSave: "Der Stand der Tour konnte nicht gespeichert werden.",
    stopped: "Tour beendet. Sie können sie unter {settingsPath} wiederholen. Ihre Checkliste ist in der Seitenleiste.",
    hidden: "Erste Schritte ausgeblendet. Sie finden sie unter {settingsPath}, falls Sie sie zurückhaben möchten.",
    undo: "Rückgängig",
  },
  settings: {
    take: "Die Tour machen",
    replay: "Tour wiederholen",
    about:
      "Ein kurzer Gang durch die echte App: ein Modell holen, eine Nachricht senden, ein Artefakt öffnen. Für Sie ändert sich dabei nichts. Almend merkt sich, wie weit Sie gekommen sind, nur auf diesem Computer.",
  },
};
