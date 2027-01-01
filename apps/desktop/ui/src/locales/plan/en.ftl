## Settings › Plan: waiting for a purchase made in the browser, and a purchase the licence service refused.
## English is the source; every other language is translated from this file (ADR-0048).
## Components/PurchaseWait.tsx and components/PlanCheck.tsx read these through useT("plan").

# Message while the checkout is open in the browser, just after the person chose to upgrade.
wait-in-browser = Finish in your browser. This page updates by itself when the payment is done.

# Button next to wait-in-browser: stops waiting for the payment. Short.
wait-cancel = Cancel

# Message when the payment hasn't arrived after two minutes, or when the screen opens with a purchase still waiting. "Restore a purchase" is a button on the same screen; keep its name as written there.
wait-slow = Still waiting for the payment. If you paid, it can take a minute to arrive. Stop waiting checks once more before it stops, and a payment made later still arrives by email, where Restore a purchase finds it.

# The same message, after the person pressed Check now and the payment still wasn't there.
wait-slow-not-yet = Not there yet. If you paid, it can take a minute to arrive. Stop waiting checks once more before it stops, and a payment made later still arrives by email, where Restore a purchase finds it.

# Message when the licence service can't be reached while a purchase is waiting. It must never suggest paying again. "Check now" is the button next to it; keep its name as written there.
wait-offline = Can't reach almend.ai to check your purchase. If you paid, there's nothing more to pay: the purchase is kept on this computer and checked again when you press Check now.

# Button: asks the licence service now whether the payment arrived. Short.
check-now = Check now

# Button: stops waiting for the payment, after one more check. Short.
stop-waiting = Stop waiting

# Button next to a refusal from the licence service (this Node already has the plan): fetches this computer's licence again. Short.
refused-check = Check now

# Button next to the same refusal: opens the dialog that finds purchases by the email they were made with. Keep the name as written elsewhere on the screen.
refused-restore = Restore a purchase

# Button: closes the refusal message. Short.
refused-close = Close

## The check line under "Your plan" and the renewal row (PlanCheck.tsx, #2034).

# The check line when nothing is happening, for a licence bought through Almend: when almend.ai last answered, today. $time is a time of day, such as 14:02.
checked-today = Checked today at { $time }

# The same, on an earlier day. $date is a short day and month, such as 3 Jan; $time a time of day.
checked-on = Checked { $date } at { $time }

# The check line when nothing is happening, for any other plan: it was read on this computer within the last minute.
checked-here-now = Checked on this computer just now

# The same, later today. $time is a time of day.
checked-here-today = Checked on this computer today at { $time }

# The same, on an earlier day. $date is a short day and month; $time a time of day.
checked-here-on = Checked on this computer { $date } at { $time }

# The check line while Check now runs.
checking = Checking…

# Result of Check now when nothing changed: a short title, shown in bold, then check-same-detail.
check-same = Up to date.

# Follows check-same.
check-same-detail = Checked just now.

# Result of a check when the plan is different from before; the card above already shows the new plan. Shown in bold.
check-changed = Your plan changed.

# Result when almend.ai can't be reached. The plan stays as it was. Followed by check-last when the time of the last answer is known.
check-offline = Couldn't reach almend.ai, so your plan stays as it was.

# Follows check-offline: when almend.ai last answered. $when is checked-today's or checked-on's time, such as "today at 14:02" or "3 Jan at 09:15".
check-last = Checked { $when }.

# The same moment, as used in check-last: today. $time is a time of day.
when-today = today at { $time }

# The same moment, on an earlier day. $date is a short day and month; $time a time of day.
when-on = { $date } at { $time }

# Result when a paired device asked its Node and the Node didn't answer.
check-node-away = Couldn't check: your Node didn't answer. Your plan stays as it was.

# Result when the check failed for another reason. $reason is the app's or the licence service's own sentence, without its final full stop.
check-failed = Couldn't check: { $reason }. Your plan stays as it was.

# Label of the first row of the plan's facts: when the subscription renews or ends.
renewal = Renewal

# The renewal row while the subscription renews. $date is a long date, such as 12 March 2027.
renews-on = Renews on { $date }

# The renewal row after the subscription was cancelled (it wasn't refunded). $date is a long date.
ends-on-cancelled = Ends on { $date }, won't renew

# Help under ends-on-cancelled. $plan is the paid plan's short name; "Manage subscription" is a button on the same screen, keep its name as written there.
ends-help-cancelled = After that, Almend goes back to Free. Nothing is deleted. To keep { $plan }, turn renewal back on in Manage subscription.

# The renewal row when the subscription has ended but the licence still runs until its date. $date is a long date.
ends-on = Ends on { $date }

# Help under ends-on.
ends-help = After that, Almend goes back to Free. Nothing is deleted.

# Label of the same row for a licence not bought through Almend: the date it runs until.
until = Until
