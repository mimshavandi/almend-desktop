/** The personal plan's name (ADR-0041): the Node and sync across your own devices. It is a
 * name: every language keeps it as it is. Licence files keep the kind `pro`. */
export const PLAN_NAME = "Almend Pro";

/** The plan's short name, for buttons and headings ("Upgrade to Pro", "Pro includes"). */
export const PLAN_SHORT = "Pro";

/**
 * Whether the app offers a purchase. Closed for now (#2006): the Plan screen has no Upgrade or
 * Renew button and the end-of-trial reminder offers none. A trial, entering a licence, restoring
 * a purchase, checking one already made and managing a subscription all keep working.
 */
export const BUY_OPEN: boolean = false;
