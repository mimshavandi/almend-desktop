## The permission for the sandbox: the card in Settings › Tools and the dialog that asks the person to let the sandbox give tool servers their own network (on Ubuntu, where the system restricts it).
## English is the source; every other language is translated from this file (ADR-0048).
## Read through useT("sandbox") by SandboxPermission.tsx.
## The dialog is a consent: the system asks for the person's password after it. A translation of it must be read and approved by a person who reads that language before it is used, and must not soften, shorten or add to what is said.

### The card in Settings

# Heading of the card in Settings › Tools. It is shown only on a computer where the system restricts what the sandbox may do.
sandbox-card-title = Sandbox on this computer

# Name of the setting in the card: whether the sandbox may give tool servers a network of their own.
sandbox-network-title = Network for tool servers

# What the card says when Almend was not installed from its .deb package. ".deb" is the name of a kind of file: do not translate it.
sandbox-no-package = Tool servers that need the internet need Almend's .deb on this system.

# What the card says when the person has not allowed it yet.
sandbox-not-allowed-line = Tool servers that need the internet can't run here until you allow it.

# What the card says when it is allowed. { $date } is the day the person allowed it, written for their region (for example 29 Nov 2026).
sandbox-allowed-line = Tool servers get their own private network. Added on { $date }.

# What the card says when a new version of Almend changes the rule and the person must look at it again. "It's off" means the permission does not apply until then.
sandbox-needs-review-line = This version of Almend changes the sandbox's rule. It's off until you review it.

# Badge: the permission is not given.
sandbox-badge-not-allowed = Not allowed

# Badge: the permission is given.
sandbox-badge-allowed = Allowed

# Badge: a new version changed the rule and it is off until the person reviews it.
sandbox-badge-review = Needs your review

# Button that opens the dialog to allow it. The three dots mean that a dialog opens.
sandbox-button-allow = Allow…

# Button that opens the dialog to look at the changed rule. The three dots mean that a dialog opens.
sandbox-button-review = Review…

# Button that takes the permission away. It has no question of its own: the system asks for the password.
sandbox-button-remove = Remove permission

# A notice that appears for a moment after the permission was taken away.
sandbox-removed-toast = Removed. Tool servers that need the internet stop and can't start until you allow it again.

### The dialog

# Title of the dialog when the person is asked for the first time. A yes or no question.
sandbox-title = Let the sandbox give tool servers their own network?

# Title of the dialog when a new version of Almend changes the rule that was allowed before.
sandbox-title-review = Almend changes the sandbox's rule

# Description under the title, read out with it. "On this Ubuntu" is Ubuntu, the operating system.
sandbox-description = On this Ubuntu, a program can make the private network a sandboxed tool server needs only if the system allows it for that program. Almend can add that rule for its sandbox program, and nothing else.

# Heading of the list that says what the rule changes.
sandbox-what-changes = What changes

# First item of that list. { $path } is the place of Almend's sandbox program, shown in code type: do not translate it, and keep it in the sentence.
sandbox-change-program = Almend's sandbox program, { $path }, may create a private network for each tool server.

# Second item of that list.
sandbox-change-hosts = Each tool server in it can still reach only its allowed hosts, through Almend.

# Third item of that list.
sandbox-change-others = Your other programs stay as they are.

# Heading of the paragraph that says what the person should know.
sandbox-what-know = What to know

# The risk, in one paragraph. "Flaws" means errors in the software. It is followed by the button "About the sandbox".
sandbox-know = Ubuntu restricts this because flaws in this part of Linux have been used to break out of other sandboxes. With the rule, any program already running as you could use Almend's sandbox program to get past Ubuntu's restriction. Tool servers inside the sandbox can't.

# Button that opens the page of the user guide about the sandbox, in the browser.
sandbox-about = About the sandbox

# Line under the paragraph. "Settings › Tools" is the place in the app where the card above is: write it as the screen's title is written.
sandbox-foot = Adding the rule needs your password once. You can remove it in Settings › Tools.

# Button that closes the dialog without changing anything.
sandbox-not-now = Not now

# Button that asks the system to add the rule. The system then asks for the person's password.
sandbox-allow = Allow

# The same button while the system waits for the password.
sandbox-waiting-button = Waiting…

# The same button after it failed, to try again.
sandbox-try-again = Try again

# Read out (not shown) while the system waits for the password.
sandbox-waiting-status = Waiting for your password

# Notice in the dialog after the person cancelled the system's password question.
sandbox-password-cancelled = Password cancelled. Nothing was changed.

# A notice that appears for a moment after the rule was added.
sandbox-allowed-toast = The sandbox can now give tool servers their own network.
