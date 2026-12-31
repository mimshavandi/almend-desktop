// What this build includes. A build without the paid features has no Node, no Settings › Plan
// and no Devices page: those are left out, never shown with an error.

import { useEffect, useState } from "react";
import type { Api } from "./ipc/commands";
import { errorCode } from "./ipc/types";

/**
 * Whether this build has the paid features. False until the app answers, and when it can't
 * say: a screen the build may lack is shown only once the build says it has it.
 */
export function useHasPaidFeatures(api: Api): boolean {
  const [paid, setPaid] = useState(false);
  useEffect(() => {
    let live = true;
    api
      .buildFeatures()
      .then((f) => live && setPaid(f.paid))
      .catch(() => live && setPaid(false));
    return () => {
      live = false;
    };
  }, [api]);
  return paid;
}

/** The code a build without the paid features answers a Node or Plan command with. */
export const NOT_IN_THIS_BUILD = "not_in_this_build";

/**
 * Whether `e` says this build has no paid features. Screens that ask about a paired Node
 * (Connect, Add-ons, Activity) then show nothing about Nodes, as when none is paired.
 */
export function notInThisBuild(e: unknown): boolean {
  return errorCode(e) === NOT_IN_THIS_BUILD;
}
