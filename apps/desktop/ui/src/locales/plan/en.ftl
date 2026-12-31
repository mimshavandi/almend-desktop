## Settings › Plan: waiting for a purchase made in the browser, and a purchase the licence service refused.
## English is the source; every other language is translated from this file (ADR-0048).
## Components/PurchaseWait.tsx reads these through useT("plan").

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
