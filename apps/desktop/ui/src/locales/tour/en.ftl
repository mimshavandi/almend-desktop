# The first-run tour. English is the source: every other language is translated from this file.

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
    .label = Get a model
    .title = Download a model for this computer
    .text = Select { control-download-model } on the recommended model. It runs on this device: nothing you type leaves it. Downloading contacts Hugging Face; your chats are never sent there. Or add a provider key instead.
    .waiting = Waiting for you to select { control-download-model }.
    .where = Show models

step-choose-model =
    .label = Choose it for chat
    .title = Choose it for chat
    .text = Your model is ready. Almend never picks one for you, so set it as the default for { control-chat } to answer chats with it.
    .waiting = Waiting for you to choose it.
    .where = Show models

step-first-message =
    .label = Send your first message
    .title = Send your first message
    .text = Type something, or try “Make a simple to-do list web page where I can add items and tick them off.” Press Enter to send. It goes to the model you chose. Almend never sends anything for you.
    .waiting = Waiting for you to send it.
    .where = Show the message box

step-open-artifact =
    .label = Open the artifact
    .title = Open the artifact
    .text = That card is an artifact: something you keep, like a page, a diagram or a document. Select { control-open } to see it next to the chat. It runs in a sealed frame, and each change you ask for is a version you can go back to.
    .waiting = Waiting for you to open it.
    .where = Show the chat

step-projects =
    .label = Chats and projects
    .title = Chats and projects
    .text = A project keeps related chats together, with instructions and files that apply to all of them. Every chat is saved on this computer.
    .where = Show projects

step-tools =
    .label = Tools and approvals
    .title = Tools and approvals
    .text = Tools let a model do more than write, like reading a file. Almend asks before a tool acts, and you can allow it once or deny it. Add tool servers here.
    .where = Show Tools

step-approval =
    .label = See an approval
    .title = That was an approval
    .text = Almend asked before the tool acted, and your choice is logged on this card.
    .where = Show the chat

step-memory =
    .label = Memory
    .title = Memory
    .text = Almend can remember what matters to you, in a short list you can read and change. It never saves health details, money matters, ID numbers or passwords.
    .where = Show Memory

step-skills =
    .label = Skills
    .title = Skills
    .text = A skill changes how Almend works in one chat, such as { control-skill-summarize } or { control-skill-write-email }. Manage them here, then choose one in the message box.
    .where = Show Skills

step-dictate =
    .label = Dictate
    .title = Dictate with your voice
    .text = Select the microphone, or use its shortcut, and speak. Your words go into the message box and nothing is sent: you read them, change them and press Enter. Speech is turned into text on this computer. The first time, Almend asks you to download a speech model.
    .where = Show the message box

step-node =
    .label = Your Node
    .title = Your Node
    .text = A Node is Almend running on a machine you own. It keeps your chats in sync across your devices and runs jobs while the app is closed. It's part of { $plan }, with a 14-day trial. Almend works fully without it.
    .where = Show device settings

choose-model-button = Your model is ready. Almend never picks one for you, so select <strong>{ control-use-for-chat }</strong> to answer chats with it.
choose-model-menu = Your model is ready. Almend never picks one for you, so open <strong>{ control-set-as-default }</strong> and choose <strong>{ control-chat }</strong> to answer chats with it.

start-title = Welcome to Almend
start-body = Almend is an AI workspace that runs on your computer. Your chats, projects and files stay here: there's no Almend account and no Almend server, and Almend collects no usage data.
start-tour = Take a short tour of the real app. I'll point at a control, you try it, and the tour moves on when you do. It takes a few minutes, a download can run in the background, and you can stop any time.
start-help = Almend lets you chat with AI models you choose: one running on this computer, or a provider you add a key for. Their answers can be wrong or made up, so check anything important. Almend remembers how far you got in the tour, on this computer only.
start-take = Take the tour
start-not-now = Not now

card-heading = Getting started
card-show-checklist = Show checklist
card-collapse-checklist = Collapse checklist
card-hide = Hide Getting started
card-progress = { $done } of { $of } essentials done
card-all-done = The essentials are done.
card-essentials = Essentials
card-explore = Explore
card-start-tour = Start the tour
card-done = Done
card-next = Next up
card-later = Later: { $reason }
card-downloading = Downloading
card-downloading-percent = Downloading · { $percent }%
card-reason-needs-model = needs a model
card-reason-needs-artifact = needs an artifact
card-reason-when-tool-asks = when a tool asks

coach-step = Step { $n } of { $of }
coach-back = Back
coach-next = Next
coach-skip-for-now = Skip for now
coach-skip-tour = Skip tour

toast-cant-read = Couldn't read where the tour is.
toast-cant-save = Couldn't save where the tour is.
toast-stopped = Tour stopped. Replay it in { control-settings-path }. Your checklist is in the sidebar.
toast-hidden = Getting started hidden. It's in { control-settings-path } if you want it back.
toast-undo = Undo

settings-take = Take the tour
settings-replay = Replay the tour
settings-about = A short walk through the real app: get a model, send a message, open an artifact. It doesn't change anything for you. Almend remembers how far you got, on this computer only.
