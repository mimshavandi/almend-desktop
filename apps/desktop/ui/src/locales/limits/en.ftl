## The two size limits a person sets: the most tokens one answer may use (Settings › General › Limits) and how much a model reads at once (the field under a model in Settings › Models).
## English is the source; every other language is translated from this file (ADR-0048).
## Read through useT("limits") by AnswerLimit.tsx and ContextSize.tsx.
## A "token" is the unit a model reads and writes in: roughly three quarters of an English word. Keep one word for it everywhere.

### Limit for one answer

# Heading of the card in Settings › General.
limits-title = Limits

# Shown in place of the field when the saved limit could not be read. { $reason } is the cause, written by the system; it follows after a space.
limits-load-error = Couldn't read the limit. { $reason }

# Label of the field: the most tokens one answer may use.
limits-answer-label = Tokens for one answer

# Help under the field. { $words } is a whole number of words, already written with thousands separators.
limits-answer-help = About { $words } words. Answers that reach it stop and keep what they wrote.

# Button that puts the limit back to the one the app starts with.
limits-reset = Reset to default

# A notice that appears for a moment after the limit was saved.
limits-saved-toast = Limit saved. It applies from the next answer.

### Context size of a model

# Shown under the field when the text is not a whole number in range. { $min } and { $max } are numbers already written with thousands separators.
limits-invalid = Enter a whole number of tokens, from { $min } to { $max }.

# Under a model: how much it reads at once. { $tokens } is a number already written with thousands separators. The words in brackets say where the number comes from: "you set this", Almend's own list, or the provider named in { $provider } (a company or a server's name: do not translate it).
limits-context-reads =
    Reads up to { $tokens } tokens at once ({ $source ->
        [user] you set this
        [published] from Almend's list of published sizes
       *[provider] from { $provider }
    }).

# Button beside that line, for a size the person set. The name of the model is read out with it for screen readers: { $name } is the model's name, do not translate it.
limits-context-change = Change

# Name read out for the button above. { $name } is the model's name, do not translate it.
limits-context-change-label = Change context size for { $name }

# Badge shown when nobody knows how much the model reads, so the person must enter it.
limits-context-needed = Context size needed

# Label of the field for the size.
limits-context-label = Context size

# Help under the field.
limits-context-help = In tokens. Find it in the provider's documentation for this model. Almend uses it to fit long chats into what the model can read.

# The unit written beside the field.
limits-context-unit = tokens

# Button that saves the size.
limits-context-save = Save
