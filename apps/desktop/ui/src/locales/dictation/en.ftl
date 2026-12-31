## Dictation: the microphone button in the composer, what it says while it listens and turns speech into text, and the card that offers a speech model to download.
## English is the source; every other language is translated from this file (ADR-0048).
## Read through useT("dictation") by Dictation.tsx.

### The microphone button and its pill

# Name (and tooltip) of the microphone button in the message box. Pressing it starts dictating: speech is turned into text in the message box. Nothing is sent.
dictation-button = Dictate

# Shown in the pill while the microphone is open. It tells the person that the sound stays on this computer.
dictation-where = On this device

# Name of the square button in the pill that ends dictating and turns what was said into text.
dictation-stop = Stop dictation

# Shown in the pill while the speech is being turned into text.
dictation-transcribing = Turning speech into text…

# Button in that pill that gives up on the text. It does not close the app or end the chat.
dictation-cancel = Cancel

# Shown in the pill, and read out, when the microphone is about to close because the longest dictation time is nearly reached. { $shown } is the number of seconds left. "s" is the short form of seconds.
dictation-closing = Closing mic in { $shown } s

### What is read out to screen readers

# Read out when the microphone is open and listening.
dictation-announce-on = Microphone on

# Read out when the sound has been sent to be turned into text.
dictation-announce-transcribing = Turning speech into text

# Read out when the text has been put into the message box. The person should read it before they send the message.
dictation-announce-done = Microphone off. Text added, check it before sending

# Read out when dictating was stopped by the person (the Esc key) and nothing was added.
dictation-announce-cancelled = Dictation cancelled

### Short notices

# A grey notice under the message box after dictating when no speech was found. It goes away by itself.
dictation-nothing-heard = Didn't catch anything. Try again closer to the microphone

# A notice that appears for a moment at the corner of the window when the microphone was closed because the person switched to another window.
dictation-blur = Microphone off: window lost focus

# A notice that appears at the corner of the window when a speech model has finished downloading. { $shortcut } is the keyboard shortcut for dictating, as it is written on the keyboard (for example Ctrl+Shift+Space): leave it as it is.
dictation-ready = Ready to dictate. Press the mic or { $shortcut }

# Button on a notice about the microphone. It tries to open the microphone again.
dictation-retry = Try again

### Why the microphone did not open

# The computer does not let the app use the microphone. { $platform } is mac, windows or elsewhere: the text says where to allow it. The names after "Allow it in" are the names of the computer's own settings screens, as shown there (translate them as that system's language does), joined by ›.
dictation-problem-refused = { $platform ->
    [mac] Almend can't use the microphone. Allow it in System Settings › Privacy & Security › Microphone
    [windows] Almend can't use the microphone. Allow it in Settings › Privacy › Microphone
   *[elsewhere] Almend can't use the microphone. Allow it in your system's sound or privacy settings
  }

# No microphone is connected to the computer.
dictation-problem-missing = No microphone found. Connect one, then try again

# Another app is using the microphone.
dictation-problem-busy = Microphone in use by another app. Close it there, then try again

# The microphone failed to open for a reason the app does not know.
dictation-problem-other = Couldn't turn speech into text. The microphone didn't open.

### The card that offers a speech model

# Title of the card, also read out when dictating needs a speech model that has not been downloaded yet.
dictation-needs-model = Download a speech model to dictate

# Name of the group of choices (one for each speech model), read out by screen readers.
speech-model-label = Speech model

# One speech model in the list: its name, its size on disk and whether it fits this computer. { $name } is the model's name (do not translate it), { $size } its size, { $fit } one of the three texts that follow.
speech-row = { $name } · { $size } · { $fit }

# The same line for the speech model the app recommends.
speech-row-recommended = { $name } · { $size } · { $fit } (recommended)

# The speech model will run well on this computer.
speech-fit-ready = Ready on this computer

# The speech model will run, but takes a large part of this computer's memory. { $gb } is the number of gigabytes.
speech-fit-caution = Caution: uses { $gb } GB memory

# The speech model needs more memory than this computer has and can't be chosen.
speech-fit-wont-fit = Won't fit: needs more memory than this computer has

# First part of a line under the list. { $licence } is the licence of the speech model, as its authors name it (for example MIT).
speech-licence = Licence: { $licence }

# Link after the licence. It opens the page where the model's authors describe it.
speech-model-card = Model card

# Last part of that line. It tells the person that the model works on this computer, with nothing sent anywhere.
speech-runs-here = Runs on this device

# Shown while the model downloads. { $done } of { $total } are sizes with their unit (for example 120 MB).
speech-downloading = Downloading { $done } of { $total }

# Shown while the downloaded file is being checked against its checksum.
speech-verifying = Checking the download

# Button that closes the card without downloading.
speech-not-now = Not now

# Button that downloads the chosen speech model.
speech-download = Download model

# Same button after the download failed. It tries again.
speech-retry = Retry
