## Settings › Devices: this computer's pairing with a Node, the Node's state and licence, the devices paired with it, the dialogs that pair a device, the add-ons on the Node, and a service on the Node.
## English is the source; every other language is translated from this file (ADR-0048).
## Read through useT("devices") by NodeSettings.tsx (with JoinNodeDialog), PairDeviceDialog.tsx, NodeAddons.tsx and ConnectOnNode.tsx.
## The Node is Almend running on a machine the person owns; keep one word for it everywhere. A device's name is set by the person who paired it: keep it as given.
## Security notices (what a Node keeps unencrypted, what removing a device does) must be read and approved by a person who reads that language before they are used, and must not soften, shorten or add to what is said.

### Pairing a device with your Node (the dialog on the Node's own computer)

# Title of the dialog that makes a code for a phone or another computer to join this Node.
pair-title = Pair a device

# Title of that dialog once a device has asked to join and the person must compare numbers.
pair-check-title = Check the numbers

# Heading of the choice between a phone and a computer. Read by screen readers as the group's name.
pair-choose-device = Choose a device

# Choice: the device to pair is a phone.
pair-device-phone = Phone

# Choice: the device to pair is a computer.
pair-device-computer = Computer

# Announced to screen readers while the code is being made.
pair-making = Making a code…

# Announced to screen readers while the code waits for the other device.
pair-waiting = Waiting for your device to connect…

# Spoken name of the picture of the code (a square code to scan).
pair-qr-label = Pairing code for your phone; the link is available under Can't scan?

# Instruction under the code for a phone.
pair-phone-instructions = Open Almend on your phone, choose Pair a Node, and scan this code.

# Small print under the code. { $time } is the time left written as minutes and seconds, such as 9:41.
pair-phone-expiry = The code works once and expires in 10 minutes. { $time } left.

# Button that shows the link as text, for a phone that can't scan.
pair-show-link = Can't scan? Show the link

# Button that copies the pairing link. Shown for a computer.
pair-copy-link = Copy link

# Instruction under the button, for another computer. The names of screens in it are the names the app shows.
pair-computer-instructions = On the other computer, open Settings › Devices, choose Pair a Node and paste it.

# Small print for a computer. { $command } is the command typed on a Node that has no app (set as code: do not translate it); { $time } is the time left as minutes and seconds, such as 9:41.
pair-computer-expiry = On a Node with no app, run { $command } there instead. The link works once and expires in 10 minutes. { $time } left.

# Notice after the link was copied.
pair-link-copied = Link copied.

# Notice when the link could not be copied. { $reason } is the cause, written by the system; it follows after a space.
pair-link-copy-failed = Couldn't copy the link. { $reason }

# Heading when a device asks to join. { $name } is the device's name, set in its own element: keep it where it is.
pair-wants-to-join = { $name } wants to join

# Spoken name of the group of numbers to compare.
pair-numbers-label = Check numbers

# Asks the person to compare the numbers. { $device } is phone, node or computer: the kind of device that asked.
pair-check-instructions =
    Check that your { $device ->
        [phone] phone
        [node] Node
       *[computer] computer
    } shows the same numbers. If they match, the device is added and can reach your chats, files and memory. If not, stop: someone may be between it and your Node.

# Button: the numbers are the same on both devices. This adds the device.
pair-match = They match

# Button: the numbers are not the same. This stops pairing.
pair-no-match = They don't match

# Button that closes the dialog without pairing.
pair-cancel = Cancel

# Button that makes a new code after an error.
pair-try-again = Try again

# Button that makes a new code after the old one ended.
pair-new-code = Show a new code

# Error when no code could be made. { $reason } is the cause, written by the Node; it follows after a space.
pair-make-failed = Couldn't make a code. { $reason }

# Error when the Node stopped answering while the dialog was open. { $reason } is the cause, written by the system; it follows after a space.
pair-lost-node = Couldn't reach your Node. { $reason }

# Announced to screen readers when one minute is left on the code.
pair-one-minute-left = One minute left on this code.

# Shown and announced when the code ran out.
pair-expired = This code expired.

# Shown when too many wrong numbers were tried on the code.
pair-locked = Too many wrong attempts. This code stopped working.

# Shown when the Node ended the code for another reason.
pair-stopped = This code stopped working.

# The licence has no room for another computer. { $count } is how many computers it allows, and { $shown } is that number written for this language.
pair-full-computer =
    There's no room for another computer. { $count ->
        [one] The licence allows { $shown }, and it is in use.
       *[other] The licence allows { $shown }, and all are in use.
    } Remove a device, then try again.

# The licence includes no computers, so none can be paired.
pair-full-computer-none = This licence doesn't include computers.

# The licence includes no phones, so none can be paired. Removing a device wouldn't help.
pair-full-phone-none = This licence doesn't include phones.

# The licence has no room for another phone. { $count } is how many phones it allows, and { $shown } is that number written for this language.
pair-full-phone =
    There's no room for another phone. { $count ->
        [one] The licence allows { $shown }, and it is in use.
       *[other] The licence allows { $shown }, and all are in use.
    } Remove a device, then try again.

# Shown when the Node answered with something this version of the app doesn't know.
pair-update-needed = This device needs an update to finish pairing. Update Almend, then try again.

# Shown when pairing was stopped: the other device said the numbers didn't match, or left.
pair-declined = Pairing stopped. Nothing was shared. Start again with a new code.

# Shown and announced when a device joined. { $name } is the device's name; it is set apart already.
pair-added = { $name } was added.

### Pairing this computer with a Node (the dialog that takes a link)

# Title of the dialog where the person pastes a link from a Node.
join-title = Pair a Node

# Title of that dialog once the numbers are shown.
join-check-title = Check the numbers

# Label of the field for the link.
join-link-label = Pairing link

# Help under the field. { $command } is the command typed on the Node (set as code: do not translate it).
join-link-help = On the Node, run { $command }. It shows a link that works for 10 minutes.

# Shown while this computer reaches the Node.
join-connecting = Connecting…

# Button that closes the dialog.
join-cancel = Cancel

# Button that sends the link to the Node.
join-connect = Connect

# Asks the person to compare the numbers with the Node's.
join-check-instructions = Your Node shows the same numbers. If they match, confirm on the Node. If not, stop: someone may be between this device and your Node.

# Shown while the Node waits for the person to confirm on it.
join-waiting = Waiting for you to confirm on the Node…

# Button: the numbers are not the same. This stops pairing.
join-no-match = They don't match

# Shown when pairing was stopped because the numbers didn't match.
join-mismatch = Pairing stopped. Nothing was shared. Start again with a new link.

### Settings › Devices: this computer

# Spoken name of the card while Devices loads.
devices-label = Devices

# Heading of the card about this computer.
this-computer = This computer

# Says this computer has a Node whose record can't be read.
this-paired-unreadable = This computer is paired with a Node

# Says which Node this computer is paired with. { $name } is the Node's name; it is set apart already.
this-paired-with = This computer is paired with { $name }

# Button that tries again after an error.
retry = Retry

# Notice when a web page could not be opened. { $reason } is the cause, written by the system; it follows after a space.
open-page-failed = Couldn't open the page. { $reason }

# Notice after a button opened the website in the web browser at once, without asking. It names no page.
link-opened = Opened in your browser

# Notice after this computer paired with a Node. { $name } is the Node's name.
joined-toast = Paired with { $name }.

# Notice after pairing when the Node gave no name.
joined-toast-unnamed = Paired with your Node.

# Notice after this computer was unpaired.
unpaired-toast = This computer is unpaired. Your data stays here.

# Notice after this computer forgot the Node.
forgot-toast = This computer forgot the Node. Your data stays here.

# Notice after another device was removed. { $name } is the device's name; it is set apart already.
removed-toast = { $name } removed. It can't connect or sync again.

# Help under the buttons when the Node doesn't answer.
unpair-needs-node = Unpair needs your Node to answer. Until it does, you can forget it here; the Node keeps listing this computer until you remove it there.

# Button that unpairs this computer from the Node.
unpair-button = Unpair this device

# Button that makes this computer forget the Node without asking it.
forget-button = Forget this Node

### Settings › Devices: sync

# A device has never synced.
last-synced-never = Not synced yet

# A device synced less than a minute ago.
last-synced-now = Last synced just now

# A device synced { $count } minutes ago. { $shown } is the number, written for this language.
last-synced-minutes = Last synced { $shown } min ago

# A device synced earlier. { $when } is a date and time, written for this language.
last-synced-at = Last synced { $when }

# This computer is syncing.
sync-syncing = Syncing now

# This computer is up to date but has no sync time.
sync-up-to-date-never = Up to date · Not synced yet

# This computer is up to date; it synced less than a minute ago.
sync-up-to-date-now = Up to date · synced just now

# This computer is up to date; it synced { $count } minutes ago. { $shown } is the number, written for this language.
sync-up-to-date-minutes = Up to date · synced { $shown } min ago

# This computer is up to date; it synced earlier. { $when } is a date and time, written for this language.
sync-up-to-date-at = Up to date · synced { $when }

# This computer will try to sync again.
sync-retrying = Trying again soon

# Syncing has stopped on this computer.
sync-stopped = Sync stopped

# Warning while syncing is retried. { $reason } is the cause, written by the system; it is a sentence.
sync-error-retry = { $reason } Trying again soon.

# Warning: syncing stopped, with no reason known.
sync-stopped-plain = Sync stopped.

# Warning: syncing stopped. { $reason } is the cause, written by the system, starting with a lower-case letter.
sync-stopped-reason = Sync stopped: { $reason }

# Button that tries to sync now.
sync-now = Sync now

# Warning: sync waits for another device. { $name } is that device's name.
sync-paused-until = Sync is paused until { $name } is updated.

# Button: leave things as they are and stay paired.
sync-keep-paired = Keep paired

# Button that opens the question whether to remove the device that holds sync back. { $name } is its name.
sync-remove-device = Remove { $name }…

# Button that opens the question whether to forget the Node.
sync-forget = Forget this Node…

# Says what to do before sync can go on. { $name } is the device's name.
sync-update-first = Update { $name }, or remove it, first.

# Says why. { $name } is the device's name.
sync-update-why = This device keeps message versions, and { $name } can't show them yet.

### Settings › Devices: the Node

# Badge: the Node answers.
node-online = Online

# Badge: the Node doesn't answer.
node-offline = Offline

# Badge: the Node's licence has ended.
node-licence-ended = Licence ended

# Badge: the Node's licence can't be used.
node-licence-unusable = Licence can't be used

# Warning: the Node doesn't answer and has never been reached.
node-silent-never = Your Node isn't answering. Changes made here are kept and sync when it's back.

# Warning: the Node doesn't answer. { $when } is when it was last reached, written for this language.
node-silent-since = Your Node isn't answering. Last reached { $when }. Changes made here are kept and sync when it's back.

# Name of the line that shows the Node's version.
fact-version = Version

# Name of the line that shows the Node's licence.
fact-licence = Licence

# Name of the line that shows the address of the Node.
fact-reached-through = Reached through

# Name of the line that shows who can connect to the Node.
fact-who-connects = Who can connect

# Badge: the Node can be reached from outside its own network.
fact-outside-badge = Reachable from outside your network

# Help under that badge.
fact-outside-help = Anyone who can reach its port can try to connect. Only paired devices get in.

# Says the Node can only be reached from its own network.
fact-own-network = Devices on its network

# Name of the line that shows where the Node keeps its secrets.
fact-secrets = Secrets kept in

# Badge: the secrets are not protected at rest.
fact-unprotected = Unprotected

# Name of the line that shows the relay.
fact-relay = Relay

# Says there is no relay.
fact-relay-none = None. Devices sync only when they reach the Node directly.

# Name of the line that shows phone wake-ups.
fact-wakeups = Phone wake-ups

# Says phone wake-ups are off.
fact-wakeups-off = Off

### Settings › Devices: the Node's licence

# Button that opens the page with the licences.
licence-see = See licences

# Help under a trial. { $date } is the day it ends, written for this language.
licence-trial-help = Ends { $date }. Get a licence to keep the Node running after that.

# Badge: the trial ends today.
licence-trial-ends-today = Trial ends today

# Badge: the trial ends in { $count } days. { $shown } is the number, written for this language.
licence-trial-ends-in =
    Trial ends in { $count ->
        [one] { $shown } day
       *[other] { $shown } days
    }

# The trial has { $count } days left. { $shown } is the number, written for this language.
licence-trial-left =
    Trial, { $count ->
        [one] { $shown } day
       *[other] { $shown } days
    } left

# A licence with no end. { $kind } is the kind of licence; { $plan } is the name of the paid plan.
licence-no-end =
    { $kind ->
        [pro] { $plan }
        [founding] Founding
        [alpha] Alpha
       *[trial] Trial
    } licence

# A licence with an end. { $kind } is the kind of licence; { $plan } is the name of the paid plan; { $date } is the day it ends.
licence-until =
    { $kind ->
        [pro] { $plan }
        [founding] Founding
        [alpha] Alpha
       *[trial] Trial
    } licence until { $date }

# A licence that has ended. { $kind } is the kind of licence; { $plan } is the name of the paid plan; { $date } is the day it ended.
licence-ended =
    { $kind ->
        [pro] { $plan }
        [founding] Founding
        [alpha] Alpha
       *[trial] Trial
    } licence, ended { $date }

# Under a licence: who it is for. { $licensee } is a name.
licence-licensed-to = Licensed to { $licensee }

# The Node has no licence.
licence-none = None

# The Node's licence can't be used.
licence-unusable = Can't be used

# Warning: the licence ended. { $date } is the day, written for this language.
licence-stopped-ended = Your Node's licence ended on { $date }. Sync and jobs on the Node have stopped. Everything stays on the Node and on your devices, and nothing was deleted.

# Warning: the licence can't be used. { $reason } is the cause, written by the system.
licence-stopped-unusable = Your Node's licence can't be used: { $reason }. Sync and jobs on the Node have stopped. Nothing was deleted.

# Warning: the Node has no licence.
licence-stopped-missing = Your Node has no licence. Sync and jobs on the Node have stopped. Nothing was deleted.

# Help under that warning. { $command } is the command typed on the Node (set as code: do not translate it).
licence-add-help = To add a new licence, run { $command } on the Node.

### Settings › Devices: paired devices

# Heading of the card with the other devices.
devices-title = Paired devices

# Shown when no other device is paired and the Node answers.
devices-none = No other devices paired yet. Choose Pair a device to add a phone or another computer.

# Shown when the Node doesn't answer.
devices-need-node = The device list shows when your Node answers.

# Badge: the device is a phone.
device-phone = Phone

# Badge: the device is a computer.
device-desktop = Desktop

# Spoken name of the menu button of a device. { $name } is the device's name; it is set apart already.
device-more = More for { $name }

# Menu item that removes a device.
device-remove = Remove device

# Start of the error when a device could not be removed; the cause follows it.
device-remove-failed = Couldn't remove the device

# Button that opens help for a computer that is lost or broken.
device-lost = Lost or broken computer?

# Heading of the card that starts pairing.
pair-card-title = Pair a new device

# Help in that card.
pair-card-help = Add a phone or another computer. You confirm the numbers on both devices.

# Help in that card when the Node doesn't answer.
pair-card-offline = Pairing needs your Node to answer.

# Help in that card when the licence can't be used.
pair-card-blocked = Pairing is off while the Node's licence can't be used.

# Button that opens the pairing dialog.
pair-card-button = Pair a device

# Small print in that card. { $command } is the command typed on the Node (set as code: do not translate it).
pair-card-command = Or run { $command } on the Node and open its link on the device.

### Settings › Devices: questions before removing

# Title of the question before this computer is unpaired.
unpair-title = Unpair this device?

# Button that confirms it.
unpair-confirm = Unpair this device

# What unpairing does.
unpair-body = This device stops syncing. Your data stays here.

# Title of the question before another device is removed. { $name } is the device's name; it is set apart already.
remove-title = Remove { $name }?

# Title of that question when no name is known.
remove-title-unnamed = Remove device?

# Button that confirms it.
remove-confirm = Remove device

# What removing does. It is a security notice: keep every part of it.
remove-body = It won't be able to connect or sync again. Its copy of your data stays on it, because it may be offline or lost. If you have it, use Delete all on it first.

# Title of the question before this computer forgets the Node. { $name } is the Node's name; it is set apart already.
forget-title = Forget { $name }?

# Button that confirms it.
forget-confirm = Forget this Node

# What forgetting does. { $command } is the command typed on the Node (set as code: do not translate it).
forget-body = This computer stops syncing with it, and your data stays here. The Node keeps its copy of your data, and still lists this computer until you run { $command } on the Node, or remove it from another paired device.

### Add-ons on the Node

# The word for the Node when its name isn't known yet.
addons-node-fallback = Your Node

# Heading of the card of add-ons on the Node. { $node } is the Node's name.
addons-title = On { $node }

# Help under that heading. { $node } is the Node's name.
addons-help = Add-ons that run on { $node }, also while this computer is off. What you allow here is signed by this computer and checked on { $node }.

# Button that loads the add-ons again.
addons-retry = Retry

# Error when the Node can't be reached. { $node } is the Node's name; { $reason } is the cause, written by the system.
addons-unreachable = { $node } isn't reachable right now, so its add-ons can't be shown or changed. { $reason }

# Label of the switch that pauses every job.
addons-pause = Pause all background jobs

# Spoken name of that switch. { $node } is the Node's name.
addons-pause-label = Pause all background jobs on { $node }

# Help under that switch. { $node } is the Node's name.
addons-pause-help = Stops every job on { $node } until you turn it back on.

# Announced after jobs were paused. { $node } is the Node's name.
addons-paused-announce = Background jobs on { $node } paused

# Announced after jobs were resumed. { $node } is the Node's name.
addons-resumed-announce = Background jobs on { $node } resumed

# Under an add-on: its version. { $version } is a number such as 1.2.0.
addon-version = Version { $version }

# Under an add-on: which device allowed it and when. { $device } is a name; { $date } is a day, written for this language.
addon-allowed-from = Allowed from { $device } on { $date }

# Under an add-on: the device that allowed it was removed. { $device } is a name.
addon-allowed-removed = Allowed from { $device }, which was removed. This no longer counts.

# Button that opens an add-on that needs the person's OK.
addon-review = Review

# Button that opens an add-on.
addon-open = Open

# Spoken name of that button. { $name } is the add-on's name; { $node } is the Node's name.
addon-review-label = Review { $name } on { $node }

# Spoken name of that button. { $name } is the add-on's name; { $node } is the Node's name.
addon-open-label = Open { $name } on { $node }

# Announced after the person answered. { $name } is the add-on's name; { $node } is the Node's name.
addon-saved-announce = { $name } on { $node } saved

# Badge: the add-on is not running.
addon-not-running = Not running

# Badge: the add-on is off.
addon-off = Off

# Badge: the add-on waits for the person's OK.
addon-needs-ok = Needs your OK

### A service on the Node

# Badge and title: the service is on the Node. { $node } is the Node's name.
connect-on = On { $node }

# Says the service is not on the Node. { $node } is the Node's name.
connect-not-on = Not on { $node }.

# Says a service can't be put on a Node.
connect-not-offered = Not on a Node yet: its content can't be kept off the Node's disk.

# Says why changes need to wait. { $node } is the Node's name.
connect-offline-why = { $node } is offline. Changes here need it online.

# Badge: the service on the Node needs a sign-in. { $node } is the Node's name.
connect-needs-signin = Needs sign-in on { $node }

# Button that puts the service on the Node. { $node } is the Node's name.
connect-add = Add to { $node }

# Button text while the service is being put on the Node.
connect-adding = Adding…

# Spoken name of that button. { $service } is the service's name; { $node } is the Node's name.
connect-add-label = Add { $service } to { $node }

# Button that signs in to the service on the Node. { $node } is the Node's name.
connect-signin = Sign in on { $node }

# Spoken name of that button. { $service } is the service's name; { $node } is the Node's name.
connect-signin-label = Sign in to { $service } on { $node }

# Shown while the person signs in in the browser. { $vendor } is the service's company; { $node } is the Node's name.
connect-signing-in = Finish signing in to { $vendor } in your browser. This sign-in is for { $node }, separate from this computer's.

# Button text while signing in.
connect-signing-in-button = Signing in…

# Spoken name of that button. { $service } is the service's name; { $node } is the Node's name.
connect-signing-in-label = Signing in to { $service } on { $node }

# Button that stops signing in.
connect-cancel = Cancel

# Spoken name of that button. { $service } is the service's name; { $node } is the Node's name.
connect-cancel-signin-label = Cancel signing in to { $service } on { $node }

# Button that removes the service from the Node, and its confirm button. { $node } is the Node's name.
connect-remove = Remove from { $node }

# Spoken name of that button. { $service } is the service's name; { $node } is the Node's name.
connect-remove-label = Remove { $service } from { $node }

# Title of the question before the service is removed. { $service } is the service's name; { $node } is the Node's name.
connect-remove-title = Remove { $service } from { $node }?

# What removing does. { $node } is the Node's name; { $vendor } is the service's company.
connect-remove-body = { $node } deletes its sign-in to { $vendor } and asks { $vendor } to cancel it. Jobs on it that use { $vendor } stop working. This computer's own connection isn't affected.

# Error when the Node was offline while removing. { $node } is the Node's name.
connect-remove-offline = { $node } is offline. Try again when { $node } is back.

# Error when the Node refused a change. { $node } is the Node's name; { $service } is the service's name; { $reason } is the cause, written by the Node.
connect-change-failed = { $node } didn't change { $service }: { $reason }

# Announced after the service was put on the Node. { $service } is the service's name; { $node } is the Node's name.
connect-added-announce = { $service } added to { $node }. It needs sign-in.

# Announced after signing in. { $service } is the service's name; { $node } is the Node's name.
connect-signed-in-announce = { $service } is signed in on { $node }.

# Announced after the service was removed. { $service } is the service's name; { $node } is the Node's name.
connect-removed-announce = { $service } removed from { $node }.

# Under this computer's name when it has no Node and no other device.
this-alone = Not paired with other devices

# Heading of the card that says what this computer could become.
free-title = Use Almend on your other devices

# Says what the paid plan adds. { $plan } is the name of the paid plan: do not translate it.
free-lead = With { $plan }, this computer becomes your Node: it keeps your chats and memory in step with your other devices and runs your scheduled jobs while Almend is open here.

# The same, in a build that has no paid features and so doesn't name the plan.
free-lead-neutral = With a paid plan, this computer becomes your Node: it keeps your chats and memory in step with your other devices and runs your scheduled jobs while Almend is open here.

# Reassures the person that nothing changes until they choose.
free-help = Almend works as it does now without it. Nothing on this computer changes until you start a trial or add a licence.

# Shown on Windows only: the Node can't be made there yet.
free-windows = The Node isn't available on Windows yet. Almend keeps working as it does now.

# Button that opens the page about the paid plan. { $plan } is its name: do not translate it.
free-button = See what { $plan } includes

# The same button in a build that has no paid features. It opens the website.
free-button-neutral = See what a paid plan includes

# Heading of the card for someone who already has a Node on another computer.
other-title = Have a Node on another computer?

# Help in that card.
other-help = Pair this computer with it instead. You need that Node's pairing code.

# Button that opens the dialog to pair with that Node.
other-button = Pair with a Node on another computer

# Bold start of the warning when a licence arrived but this computer could not become the Node.
failed-title = Your licence is kept, but this computer isn't your Node yet.

# Rest of that warning.
failed-body = Almend couldn't set up the Node, so it set up nothing. Nothing else on this computer changed.

# Rest of that warning when the licence has an end. { $date } is a day, written for this language.
failed-body-ends = Almend couldn't set up the Node, so it set up nothing. Your licence is kept and runs until { $date }. Nothing else on this computer changed.

# Button that shows the cause of the failure.
failed-details = See the details

# Button that tries again.
role-retry = Try again

# Button that gives up on the kept licence and forgets it.
role-discard = Discard

# Notice when trying again failed. { $reason } is the cause, written by the system; it follows after a space.
role-retry-failed = Couldn't set up the Node. { $reason }

# Bold start of the error when this computer's Node couldn't be read.
role-error-title = Couldn't read this computer's Node.

# Follows the cause in that error.
role-error-unchanged = Nothing was changed.

# Help under that error.
role-error-help = Your chats and files on this computer are not affected. Pairing and sync wait until this is fixed.

# Bold start of the notice when this computer has just become the Node.
made-title = This computer is now your Node.

# Rest of that notice. { $how } is trial, licence or restore: what made it the Node. { $plan } is the short name of the paid plan: do not translate it.
made-body =
    { $how ->
        [trial] Your { $plan } trial started here, so this computer became your Node and your licence is linked to it.
        [restore] Your purchase was restored here, so this computer became your Node and your licence is linked to it.
       *[licence] Your licence was added here, so this computer became your Node and your licence is linked to it.
    }

# Button that closes that notice.
made-close = Close

# Heading of the card about this computer when it is the Node.
ready-title = Your Node

# Badge: the Node is set up.
ready-badge = Ready

# Says this computer is the Node.
ready-lead = This computer is your Node.

# The computer's name, marked as this one. { $name } is the name; keep it as given.
ready-computer = { $name } (this computer)

# Name of the line that shows the Node's computer.
fact-computer = Computer

# Name of the line that says whether the Node listens for other devices.
fact-network = Network

# Says the Node is not listening yet.
network-off = Off. Nothing is listening yet.

# Says when the Node turns on.
network-off-help = It listens only while Almend is open, and only once devices are paired with it or while you pair one.

# Says the Node is listening for the person's devices.
network-on = On. This computer is listening for your devices.

# Says how long the Node runs.
network-on-help = It runs only while Almend is open. The first time, macOS may ask whether Almend may accept incoming connections.

# Name of the line that says where the Node's data is kept.
fact-data = Your data

# Says the chats kept for other devices are sealed, on a Mac.
data-mac = Chats kept for your other devices are sealed on this Mac

# Says where the keys are, on a Mac.
data-mac-help = Their key is in the macOS Keychain.

# Says the chats kept for other devices are sealed, on another kind of computer.
data-other = Chats kept for your other devices are sealed on this computer

# Says where the keys are, on another kind of computer.
data-other-help = Their key is in the system keychain.

# The Node's licence is a trial. { $plan } is the name of the paid plan: do not translate it; { $count } is the days left and { $shown } the same number written for this language.
licence-trial-named =
    { $plan } trial, { $count ->
        [one] { $shown } day
       *[other] { $shown } days
    } left

# Security notice in the dialog that pairs with a Node: what a Node keeps. Keep every part of it.
join-explain = A Node is Almend running on a machine you own, such as a home PC, a Mac mini or a server. It runs your jobs while this app is closed. It keeps your chats, keys and memory on that machine, unencrypted, so it can work while this app is closed. Only pair one you control.
