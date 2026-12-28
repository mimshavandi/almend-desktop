// What this build includes. A build without the paid features has no Node, no Settings › Plan
// and no Devices page: those are left out, never shown with an error.

import { useEffect, useState } from "react";
import type { Api } from "./ipc/commands";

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
