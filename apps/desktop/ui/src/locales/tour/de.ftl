# The first-run tour in German (Deutsch, Sie-Form), translated from en.ftl.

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
    .label = Modell holen
    .title = Ein Modell für diesen Computer herunterladen
    .text = Wählen Sie beim empfohlenen Modell { control-download-model }. Es läuft auf diesem Gerät: Nichts, was Sie eingeben, verlässt es. Beim Herunterladen wird Hugging Face kontaktiert; Ihre Chats werden dorthin nie gesendet. Oder fügen Sie stattdessen einen Anbieterschlüssel hinzu.
    .waiting = Wartet darauf, dass Sie { control-download-model } wählen.
    .where = Modelle anzeigen

step-choose-model =
    .label = Für den Chat wählen
    .title = Für den Chat wählen
    .text = Ihr Modell ist bereit. Almend wählt nie selbst eines für Sie aus. Legen Sie es daher als Standard für { control-chat } fest, damit es Chats beantwortet.
    .waiting = Wartet darauf, dass Sie es wählen.
    .where = Modelle anzeigen

step-first-message =
    .label = Erste Nachricht senden
    .title = Erste Nachricht senden
    .text = Tippen Sie etwas oder probieren Sie „Erstelle eine einfache Webseite mit einer To-do-Liste, in der ich Einträge hinzufügen und abhaken kann.“ Drücken Sie zum Senden die Eingabetaste. Die Nachricht geht an das Modell, das Sie gewählt haben. Almend sendet nie etwas für Sie.
    .waiting = Wartet darauf, dass Sie sie senden.
    .where = Nachrichtenfeld anzeigen

step-open-artifact =
    .label = Das Artefakt öffnen
    .title = Das Artefakt öffnen
    .text = Diese Karte ist ein Artefakt: etwas, das Sie behalten, etwa eine Seite, ein Diagramm oder ein Dokument. Wählen Sie { control-open }, um es neben dem Chat zu sehen. Es läuft in einem abgeschotteten Rahmen, und jede Änderung, um die Sie bitten, ist eine Version, zu der Sie zurückkehren können.
    .waiting = Wartet darauf, dass Sie es öffnen.
    .where = Chat anzeigen

step-projects =
    .label = Chats und Projekte
    .title = Chats und Projekte
    .text = Ein Projekt hält zusammengehörige Chats beisammen, mit Anweisungen und Dateien, die für alle gelten. Jeder Chat wird auf diesem Computer gespeichert.
    .where = Projekte anzeigen

step-tools =
    .label = Tools und Freigaben
    .title = Tools und Freigaben
    .text = Mit Tools kann ein Modell mehr als schreiben, zum Beispiel eine Datei lesen. Almend fragt nach, bevor ein Tool etwas tut, und Sie können es einmal erlauben oder ablehnen. Tool-Server fügen Sie hier hinzu.
    .where = Tools anzeigen

step-approval =
    .label = Eine Freigabe sehen
    .title = Das war eine Freigabe
    .text = Almend hat nachgefragt, bevor das Tool etwas getan hat, und Ihre Entscheidung ist auf dieser Karte protokolliert.
    .where = Chat anzeigen

step-memory =
    .label = Gedächtnis
    .title = Gedächtnis
    .text = Almend kann sich merken, was Ihnen wichtig ist, in einer kurzen Liste, die Sie lesen und ändern können. Es speichert nie Gesundheitsdaten, Geldangelegenheiten, Ausweisnummern oder Passwörter.
    .where = Gedächtnis anzeigen

step-skills =
    .label = Fähigkeiten
    .title = Fähigkeiten
    .text = Eine Fähigkeit ändert, wie Almend in einem Chat arbeitet, etwa { control-skill-summarize } oder { control-skill-write-email }. Verwalten Sie sie hier und wählen Sie dann eine im Nachrichtenfeld.
    .where = Fähigkeiten anzeigen

step-dictate =
    .label = Diktieren
    .title = Mit der Stimme diktieren
    .text = Wählen Sie das Mikrofon oder nutzen Sie sein Tastenkürzel und sprechen Sie. Ihre Worte landen im Nachrichtenfeld und es wird nichts gesendet: Sie lesen sie, ändern sie und drücken die Eingabetaste. Sprache wird auf diesem Computer in Text umgewandelt. Beim ersten Mal bittet Almend Sie, ein Sprachmodell herunterzuladen.
    .where = Nachrichtenfeld anzeigen

step-node =
    .label = Ihr Node
    .title = Ihr Node
    .text = Ein Node ist Almend, das auf einem Rechner läuft, der Ihnen gehört. Er hält Ihre Chats auf Ihren Geräten synchron und führt Aufgaben aus, während die App geschlossen ist. Er ist Teil von { $plan }, mit 14 Tagen Testzeit. Almend funktioniert auch ohne ihn vollständig.
    .where = Geräte-Einstellungen anzeigen

choose-model-button = Ihr Modell ist bereit. Almend wählt nie selbst eines für Sie aus. Wählen Sie daher <strong>{ control-use-for-chat }</strong>, damit es Chats beantwortet.
choose-model-menu = Ihr Modell ist bereit. Almend wählt nie selbst eines für Sie aus. Öffnen Sie daher <strong>{ control-set-as-default }</strong> und wählen Sie <strong>{ control-chat }</strong>, damit es Chats beantwortet.

start-title = Willkommen bei Almend
start-body = Almend ist ein KI-Arbeitsbereich, der auf Ihrem Computer läuft. Ihre Chats, Projekte und Dateien bleiben hier: Es gibt kein Almend-Konto und keinen Almend-Server, und Almend erhebt keine Nutzungsdaten.
start-tour = Machen Sie eine kurze Tour durch die echte App. Ich zeige auf ein Bedienelement, Sie probieren es aus, und die Tour geht weiter, sobald Sie fertig sind. Sie dauert ein paar Minuten, ein Download kann im Hintergrund laufen, und Sie können jederzeit aufhören.
start-help = Almend lässt Sie mit KI-Modellen chatten, die Sie auswählen: einem, das auf diesem Computer läuft, oder einem Anbieter, für den Sie einen Schlüssel hinzufügen. Die Antworten der Modelle können falsch oder erfunden sein, prüfen Sie daher alles Wichtige. Almend merkt sich, wie weit Sie in der Tour gekommen sind, nur auf diesem Computer.
start-take = Die Tour machen
start-not-now = Jetzt nicht

card-heading = Erste Schritte
card-show-checklist = Checkliste anzeigen
card-collapse-checklist = Checkliste einklappen
card-hide = Erste Schritte ausblenden
card-progress = { $done } von { $of } Grundlagen erledigt
card-all-done = Die Grundlagen sind erledigt.
card-essentials = Grundlagen
card-explore = Entdecken
card-start-tour = Tour starten
card-done = Erledigt
card-next = Als Nächstes
card-later = Später: { $reason }
card-downloading = Wird heruntergeladen
card-downloading-percent = Wird heruntergeladen · { $percent } %
card-reason-needs-model = braucht ein Modell
card-reason-needs-artifact = braucht ein Artefakt
card-reason-when-tool-asks = wenn ein Tool nachfragt

coach-step = Schritt { $n } von { $of }
coach-back = Zurück
coach-next = Weiter
coach-skip-for-now = Vorerst überspringen
coach-skip-tour = Tour überspringen

toast-cant-read = Der Stand der Tour konnte nicht gelesen werden.
toast-cant-save = Der Stand der Tour konnte nicht gespeichert werden.
toast-stopped = Tour beendet. Sie können sie unter { control-settings-path } wiederholen. Ihre Checkliste ist in der Seitenleiste.
toast-hidden = Erste Schritte ausgeblendet. Sie finden sie unter { control-settings-path }, falls Sie sie zurückhaben möchten.
toast-undo = Rückgängig

settings-take = Die Tour machen
settings-replay = Tour wiederholen
settings-about = Ein kurzer Gang durch die echte App: ein Modell holen, eine Nachricht senden, ein Artefakt öffnen. Für Sie ändert sich dabei nichts. Almend merkt sich, wie weit Sie gekommen sind, nur auf diesem Computer.
